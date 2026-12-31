//! Per-connection outbound queue, bounded (rule 7).
//!
//! Producers (room and space actors) push already-encoded frames without awaiting: a push takes a short,
//! uncontended lock and never blocks on the network. The connection's writer task drains it.
//!
//! Backpressure policy, in this order:
//! 1. a position update replaces the not-yet-sent one of the same user (it is superseded anyway);
//! 2. a queue over its frame or byte limit whose writer is overdue belongs to a consumer that is too slow: the
//!    outbox closes, every later push is refused, and the writer ends the session;
//! 3. when all the outboxes together hold more than the shared budget, an overdue consumer that is lagging (more
//!    than LAGGING_BYTES queued) is closed too.
//!
//! Size alone never closes a queue. The writer holds updates back until the batch deadline, so what was pushed
//! since says how much the room produced, not how fast the client reads: a large broadcast (an uploaded entity
//! carries the file) or a burst must not close every session of the room. Lag is the time the oldest frame has
//! waited past that deadline.
//!
//! A replaced move only ever jumps over moves of *other* users, which commute: any other frame is a barrier
//! that stops coalescing, so a move can never overtake the join or leave of the same user.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use tokio::sync::Notify;

use crate::budget::{Budget, SharedPayload};

/// Above this, a queue is behind.
pub const LAGGING_BYTES: usize = 64 * 1024;

/// How long past the batch deadline a writer may leave its queue before memory pressure or the frame limit
/// closes it. A healthy writer drains within milliseconds.
const OVERDUE_AFTER: Duration = Duration::from_secs(1);

/// How long past the batch deadline a queue may stay over its own byte limit: as long as one blocked write,
/// so that a slow link can finish a large frame.
const STALLED_AFTER: Duration = crate::session::SEND_TIMEOUT;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatchTiming {
    interval_ms: u64,
    early_flush_ms: u64,
}

impl BatchTiming {
    pub const DEFAULT: Self = Self { interval_ms: 100, early_flush_ms: 0 };

    pub fn new(interval_ms: u64, early_flush_ms: u64) -> Self {
        let interval_ms = interval_ms.max(1);
        Self { interval_ms, early_flush_ms: early_flush_ms.min(interval_ms) }
    }

    pub fn interval_ms(self) -> u64 {
        self.interval_ms
    }

    pub fn early_flush_ms(self) -> u64 {
        self.early_flush_ms
    }

    pub fn interval(self) -> Duration {
        Duration::from_millis(self.interval_ms)
    }

    pub fn early_flush(self) -> Option<Duration> {
        (self.early_flush_ms > 0).then(|| Duration::from_millis(self.early_flush_ms))
    }

    pub fn min_gap_ms(self) -> u64 {
        self.early_flush_ms.max(self.interval_ms / 2 + self.interval_ms % 2)
    }
}

impl Default for BatchTiming {
    fn default() -> Self {
        Self::DEFAULT
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubCue {
    Plain,
    Urgent,
    GroupUpdate(i32),
    GroupBoundary(i32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sub {
    pub(crate) bytes: Bytes,
    pub(crate) kind: &'static str,
    pub(crate) cue: SubCue,
}

impl Sub {
    pub(crate) fn new(bytes: Bytes, kind: &'static str, cue: SubCue) -> Self {
        Self { bytes, kind, cue }
    }

    fn urgent(&self) -> bool {
        self.cue == SubCue::Urgent
    }
}

/// A frame waiting to be written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// One `SubMessage`, encoded once and shared by every recipient. The writer groups consecutive ones into a
    /// `BatchMessage`.
    Sub(Sub),
    /// A whole `ServerToClientMessage`, sent as is, right away.
    Direct(Bytes),
    /// Initial state is charged globally but does not imply a slow writer.
    RoomSnapshot(Bytes),
}

impl Frame {
    fn len(&self) -> usize {
        match self {
            Frame::Sub(sub) => sub.bytes.len(),
            Frame::Direct(bytes) | Frame::RoomSnapshot(bytes) => bytes.len(),
        }
    }
}

fn deadline_after(now: Instant, delay: Duration) -> Option<Instant> {
    now.checked_add(delay)
}

#[derive(Debug, Default)]
struct BatchSchedule {
    open: bool,
    deadline: Option<Instant>,
    last_flush_at: Option<Instant>,
}

impl BatchSchedule {
    fn push(&mut self, timing: BatchTiming, now: Instant, urgent: bool) {
        if !self.open {
            self.open = true;
            self.deadline = self.opening_deadline(timing, now);
            return;
        }
        if timing.early_flush_ms == 0 || !urgent {
            return;
        }

        let Some(candidate) = self.urgent_deadline(timing, now) else { return };
        if self.deadline.is_none_or(|deadline| candidate < deadline) {
            self.deadline = Some(candidate);
        }
    }

    fn opening_deadline(&self, timing: BatchTiming, now: Instant) -> Option<Instant> {
        let delay = match (timing.early_flush(), self.last_flush_at) {
            (Some(_), Some(last)) if now.saturating_duration_since(last) < timing.interval() => timing.interval(),
            (Some(early), _) => early,
            (None, _) => timing.interval(),
        };
        deadline_after(now, delay)
    }

    fn urgent_deadline(&self, timing: BatchTiming, now: Instant) -> Option<Instant> {
        let early = deadline_after(now, timing.early_flush()?)?;
        let gap = Duration::from_millis(timing.min_gap_ms());
        let quiet = self.last_flush_at.map_or(Some(early), |last| deadline_after(last, gap))?;
        Some(early.max(quiet))
    }

    fn flushed(&mut self, timing: BatchTiming, now: Instant, has_subs: bool) {
        self.open = false;
        self.deadline = None;
        if has_subs && timing.early_flush_ms > 0 {
            self.last_flush_at = Some(now);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseReason {
    /// The consumer did not keep up: frames were lost, the session cannot be resumed.
    SlowConsumer,
    /// A new connection from the same browser tab superseded this session.
    Replaced,
    /// The session ended for another reason (left, kicked...).
    Ended,
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_frames: usize,
    pub max_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_frames: 4096, max_bytes: 2 * 1024 * 1024 }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Closed;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Seq(u64);

impl Seq {
    fn advance(self, frames: usize) -> Self {
        Self(self.0 + frames as u64)
    }

    fn offset_from(self, head: Self) -> Option<usize> {
        usize::try_from(self.0.checked_sub(head.0)?).ok()
    }
}

#[derive(Default)]
struct State {
    frames: VecDeque<Frame>,
    bytes: usize,
    snapshot_bytes: usize,
    shared: Vec<SharedPayload>,
    /// When `frames[0]` was queued.
    oldest_at: Option<Instant>,
    /// Sequence number of `frames[0]`.
    head_seq: Seq,
    /// Pending position update of each mover since the last barrier, by sequence number.
    moves: FxHashMap<i32, Seq>,
    groups: FxHashMap<i32, Seq>,
    schedule: BatchSchedule,
    has_direct: bool,
    closed: Option<CloseReason>,
}

pub struct Outbox {
    state: Mutex<State>,
    notify: Notify,
    limits: Limits,
    budget: Arc<Budget>,
    timing: BatchTiming,
}

/// What the writer took out of the outbox.
pub struct Drained {
    pub frames: VecDeque<Frame>,
    pub closed: Option<CloseReason>,
}

impl Drop for Outbox {
    fn drop(&mut self) {
        // A cancelled writer can leave before draining the last batch.
        let st = self.state.get_mut();
        self.budget.release(st.bytes, &mut st.shared);
    }
}

impl Outbox {
    pub fn new(limits: Limits, budget: Arc<Budget>, timing: BatchTiming) -> Self {
        Self { state: Mutex::new(State::default()), notify: Notify::new(), limits, budget, timing }
    }

    pub fn push(&self, frame: Frame) -> Result<(), Closed> {
        self.push_at(frame, Instant::now())
    }

    fn push_at(&self, frame: Frame, now: Instant) -> Result<(), Closed> {
        let mut st = self.state.lock();
        if st.closed.is_some() {
            return Err(Closed);
        }
        st.moves.clear();
        let direct = !matches!(&frame, Frame::Sub(_));
        if direct {
            st.groups.clear();
        }
        let old_deadline = st.schedule.deadline;
        if let Frame::Sub(sub) = &frame {
            match sub.cue {
                SubCue::GroupBoundary(group) => {
                    st.groups.remove(&group);
                }
                SubCue::GroupUpdate(group) => {
                    if let Some(&seq) = st.groups.get(&group)
                        && let Some(idx) = seq.offset_from(st.head_seq)
                        && st.frames.get(idx).is_some()
                    {
                        self.replace_pending(&mut st, idx, frame, now)?;
                        return Ok(());
                    }
                }
                SubCue::Plain | SubCue::Urgent => {}
            }
            st.schedule.push(self.timing, now, sub.urgent());
        }
        st.has_direct |= direct;
        let wake = direct || st.frames.is_empty();
        self.append(&mut st, frame, now, false)?;
        let earlier_deadline = match (old_deadline, st.schedule.deadline) {
            (Some(old), Some(new)) => new < old,
            (None, Some(_)) => true,
            _ => false,
        };
        drop(st);
        if wake || earlier_deadline {
            self.notify.notify_one();
        }
        Ok(())
    }

    /// Pushes the position update of `mover`, replacing its previous one if it is still queued.
    pub fn push_move(&self, mover: i32, sub: Sub) -> Result<(), Closed> {
        self.push_move_at(mover, sub, Instant::now())
    }

    fn push_move_at(&self, mover: i32, sub: Sub, now: Instant) -> Result<(), Closed> {
        let mut st = self.state.lock();
        if st.closed.is_some() {
            return Err(Closed);
        }
        let old_deadline = st.schedule.deadline;
        if let Some(&seq) = st.moves.get(&mover)
            && let Some(idx) = seq.offset_from(st.head_seq)
            && st.frames.get(idx).is_some()
        {
            self.replace_pending(&mut st, idx, Frame::Sub(sub.clone()), now)?;
            st.schedule.push(self.timing, now, sub.urgent());
            let earlier_deadline = match (old_deadline, st.schedule.deadline) {
                (Some(old), Some(new)) => new < old,
                (None, Some(_)) => true,
                _ => false,
            };
            drop(st);
            if earlier_deadline {
                self.notify.notify_one();
            }
            return Ok(());
        }
        let wake = st.frames.is_empty();
        let seq = st.head_seq.advance(st.frames.len());
        st.schedule.push(self.timing, now, sub.urgent());
        self.append(&mut st, Frame::Sub(sub), now, true)?;
        st.moves.insert(mover, seq);
        let earlier_deadline = match (old_deadline, st.schedule.deadline) {
            (Some(old), Some(new)) => new < old,
            (None, Some(_)) => true,
            _ => false,
        };
        drop(st);
        if wake || earlier_deadline {
            self.notify.notify_one();
        }
        Ok(())
    }

    /// How long the oldest frame has waited past the deadline of its batch.
    fn overdue(&self, st: &State, now: Instant) -> Duration {
        st.oldest_at
            .map_or(Duration::ZERO, |at| now.saturating_duration_since(at))
            .saturating_sub(self.timing.interval())
    }

    fn reserve_growth(
        &self,
        st: &mut State,
        growth: usize,
        now: Instant,
        shared: Option<&Bytes>,
    ) -> Result<(), Closed> {
        let backlog = st.bytes - st.snapshot_bytes;
        let overdue = self.overdue(st, now);
        if overdue >= STALLED_AFTER && backlog.saturating_add(growth) > self.limits.max_bytes {
            return self.reject_slow(st);
        }
        let limited = overdue >= OVERDUE_AFTER && backlog > LAGGING_BYTES;
        if let Some(bytes) = shared {
            let Some(payload) = self.budget.reserve_shared(bytes, limited) else {
                return self.reject_slow(st);
            };
            st.shared.push(payload);
        } else if !limited {
            self.budget.add(growth);
        } else if !self.budget.try_add(growth) {
            return self.reject_slow(st);
        }
        Ok(())
    }

    fn reject_slow(&self, st: &mut State) -> Result<(), Closed> {
        self.close_locked(st, CloseReason::SlowConsumer);
        self.notify.notify_one();
        Err(Closed)
    }

    fn replace_pending(&self, st: &mut State, idx: usize, frame: Frame, now: Instant) -> Result<(), Closed> {
        let old_len = st.frames.get(idx).ok_or(Closed)?.len();
        let new_len = frame.len();
        if new_len > old_len {
            self.reserve_growth(st, new_len - old_len, now, None)?;
        } else if old_len > new_len {
            self.budget.sub(old_len - new_len);
        }
        st.bytes = st.bytes - old_len + new_len;
        st.frames[idx] = frame;
        Ok(())
    }

    fn append(&self, st: &mut State, frame: Frame, now: Instant, is_move: bool) -> Result<(), Closed> {
        let len = frame.len();
        if st.frames.len() >= self.limits.max_frames && self.overdue(st, now) >= OVERDUE_AFTER {
            return self.reject_slow(st);
        }
        if matches!(frame, Frame::RoomSnapshot(_)) && st.snapshot_bytes == 0 {
            st.snapshot_bytes = len;
            self.budget.add(len);
        } else {
            // A shared payload must stay in the queue until drain or close. Moves and group
            // updates can be replaced in place. Small messages stay on the atomic fast path.
            let shared = match &frame {
                Frame::Direct(bytes) if len > LAGGING_BYTES => Some(bytes),
                Frame::Sub(sub) if len > LAGGING_BYTES && !is_move && !matches!(sub.cue, SubCue::GroupUpdate(_)) => {
                    Some(&sub.bytes)
                }
                _ => None,
            };
            self.reserve_growth(st, len, now, shared)?;
        }
        let group_update = match &frame {
            Frame::Sub(sub) => match sub.cue {
                SubCue::GroupUpdate(group) => Some(group),
                SubCue::Plain | SubCue::Urgent | SubCue::GroupBoundary(_) => None,
            },
            Frame::Direct(_) | Frame::RoomSnapshot(_) => None,
        };
        let seq = st.head_seq.advance(st.frames.len());
        st.bytes += len;
        st.oldest_at.get_or_insert(now);
        st.frames.push_back(frame);
        if let Some(group) = group_update {
            st.groups.insert(group, seq);
        }
        Ok(())
    }

    fn close_locked(&self, st: &mut State, reason: CloseReason) {
        if st.closed.is_none() {
            st.closed = Some(reason);
        }
        // Whatever is queued will never be written: free it now.
        st.head_seq = st.head_seq.advance(st.frames.len());
        self.budget.release(st.bytes, &mut st.shared);
        st.frames = VecDeque::new();
        st.bytes = 0;
        st.snapshot_bytes = 0;
        st.oldest_at = None;
        st.moves.clear();
        st.groups.clear();
        st.schedule.flushed(self.timing, Instant::now(), false);
    }

    pub fn close(&self, reason: CloseReason) {
        self.close_locked(&mut self.state.lock(), reason);
        self.notify.notify_one();
    }

    /// Closes once what is already queued is written: a last word before the close (deleteMapMessage).
    pub fn close_after_queued(&self, reason: CloseReason) {
        let mut st = self.state.lock();
        if st.closed.is_none() {
            st.closed = Some(reason);
        }
        drop(st);
        self.notify.notify_one();
    }

    pub fn is_closed(&self) -> bool {
        self.state.lock().closed.is_some()
    }

    /// True when a frame that must go out immediately is waiting.
    pub fn has_direct(&self) -> bool {
        self.state.lock().has_direct
    }

    /// Waits until something was pushed (or the outbox closed). Does not take anything.
    pub async fn wait(&self) {
        self.notify.notified().await;
    }

    /// Takes everything queued so far.
    pub fn drain(&self) -> Drained {
        self.drain_at(Instant::now())
    }

    fn drain_at(&self, now: Instant) -> Drained {
        let mut st = self.state.lock();
        let has_subs = st.frames.iter().any(|frame| matches!(frame, Frame::Sub(_)));
        st.head_seq = st.head_seq.advance(st.frames.len());
        self.budget.release(st.bytes, &mut st.shared);
        st.bytes = 0;
        st.snapshot_bytes = 0;
        st.oldest_at = None;
        st.moves.clear();
        st.groups.clear();
        st.has_direct = false;
        st.schedule.flushed(self.timing, now, has_subs);
        Drained { frames: std::mem::take(&mut st.frames), closed: st.closed }
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.state.lock().schedule.deadline
    }

    pub fn queued(&self) -> usize {
        self.state.lock().frames.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(s: &'static str) -> Bytes {
        Bytes::from_static(s.as_bytes())
    }

    fn entry(s: &'static str) -> Sub {
        Sub::new(b(s), "test", SubCue::Plain)
    }

    fn urgent_entry(s: &'static str) -> Sub {
        Sub::new(b(s), "userMovedMessage", SubCue::Urgent)
    }

    fn group_update(group: i32, bytes: &'static str) -> Sub {
        Sub::new(b(bytes), "groupUpdateMessage", SubCue::GroupUpdate(group))
    }

    fn group_boundary(group: i32, bytes: &'static str) -> Sub {
        Sub::new(b(bytes), "groupDeleteMessage", SubCue::GroupBoundary(group))
    }

    fn raw_entry(bytes: Bytes) -> Sub {
        Sub::new(bytes, "test", SubCue::Plain)
    }

    fn outbox(limits: Limits) -> Outbox {
        outbox_with_timing(limits, BatchTiming::DEFAULT)
    }

    fn outbox_with_timing(limits: Limits, timing: BatchTiming) -> Outbox {
        Outbox::new(limits, Arc::new(Budget::new(usize::MAX)), timing)
    }

    #[test]
    fn batch_timing_clamps_interval_and_early_flush() {
        assert_eq!(BatchTiming::default(), BatchTiming::DEFAULT);

        let zero = BatchTiming::new(0, 0);
        assert_eq!(zero.interval_ms(), 1);
        assert_eq!(zero.early_flush_ms(), 0);
        assert_eq!(zero.early_flush(), None);

        let clamped = BatchTiming::new(100, 500);
        assert_eq!(clamped.interval_ms(), 100);
        assert_eq!(clamped.early_flush_ms(), 100);
        assert_eq!(clamped.early_flush(), Some(Duration::from_millis(100)));
    }

    #[test]
    fn batch_minimum_gap_rounds_half_intervals_up() {
        assert_eq!(BatchTiming::new(100, 20).min_gap_ms(), 50);
        assert_eq!(BatchTiming::new(101, 20).min_gap_ms(), 51);
        assert_eq!(BatchTiming::new(100, 80).min_gap_ms(), 80);
    }

    #[test]
    fn batch_deadlines_start_once_and_early_flush_obeys_quiet_time() {
        let start = Instant::now();
        let interval_only = BatchTiming::new(100, 0);
        let mut schedule = BatchSchedule::default();
        schedule.push(interval_only, start, false);
        let deadline = start + Duration::from_millis(100);
        assert_eq!(schedule.deadline, Some(deadline));
        schedule.push(interval_only, start + Duration::from_millis(50), false);
        assert_eq!(schedule.deadline, Some(deadline), "later messages do not reset the interval");

        let early = BatchTiming::new(100, 20);
        let mut schedule = BatchSchedule::default();
        schedule.push(early, start, false);
        assert_eq!(schedule.deadline, Some(start + Duration::from_millis(20)));
        schedule.flushed(early, start, true);
        schedule.push(early, start + Duration::from_millis(50), false);
        assert_eq!(schedule.deadline, Some(start + Duration::from_millis(150)));

        let mut quiet = BatchSchedule::default();
        quiet.flushed(early, start, true);
        quiet.push(early, start + Duration::from_millis(100), false);
        assert_eq!(quiet.deadline, Some(start + Duration::from_millis(120)));
    }

    #[test]
    fn only_urgent_messages_move_an_open_early_flush_deadline_forward() {
        let start = Instant::now();
        let timing = BatchTiming::new(100, 20);
        let mut schedule = BatchSchedule::default();
        schedule.flushed(timing, start, true);
        schedule.push(timing, start + Duration::from_millis(10), false);
        let initial = start + Duration::from_millis(110);
        assert_eq!(schedule.deadline, Some(initial));

        schedule.push(timing, start + Duration::from_millis(30), true);
        let urgent = start + Duration::from_millis(50);
        assert_eq!(schedule.deadline, Some(urgent));
        schedule.push(timing, start + Duration::from_millis(40), true);
        assert_eq!(schedule.deadline, Some(urgent), "an urgent event cannot break the minimum flush gap");
    }

    #[test]
    fn a_queued_stop_shortens_the_deadline_when_it_replaces_a_move() {
        let now = Instant::now();
        let timing = BatchTiming::new(100, 20);
        let o = outbox_with_timing(Limits::default(), timing);
        o.push_at(Frame::Sub(entry("first batch")), now).unwrap();
        o.drain_at(now);

        o.push_move_at(9, entry("walking"), now + Duration::from_millis(10)).unwrap();
        let ordinary = o.deadline().unwrap();
        assert_eq!(ordinary, now + Duration::from_millis(110));

        o.push_move_at(9, urgent_entry("stop"), now + Duration::from_millis(30)).unwrap();
        assert_eq!(o.deadline(), Some(now + Duration::from_millis(50)));
        assert_eq!(o.drain_at(now + Duration::from_millis(50)).frames, vec![Frame::Sub(urgent_entry("stop"))]);
    }

    #[test]
    fn deadline_arithmetic_returns_none_when_the_instant_cannot_represent_it() {
        assert_eq!(deadline_after(Instant::now(), Duration::MAX), None);
    }

    #[test]
    fn group_updates_replace_in_place_until_a_state_boundary() {
        let o = outbox(Limits::default());
        o.push(Frame::Sub(group_update(1, "group one old"))).unwrap();
        o.push(Frame::Sub(entry("unrelated"))).unwrap();
        o.push(Frame::Sub(group_update(2, "group two"))).unwrap();
        o.push(Frame::Sub(group_update(1, "group one new"))).unwrap();
        assert_eq!(
            o.drain().frames,
            vec![
                Frame::Sub(group_update(1, "group one new")),
                Frame::Sub(entry("unrelated")),
                Frame::Sub(group_update(2, "group two")),
            ]
        );

        o.push(Frame::Sub(group_update(1, "before delete"))).unwrap();
        o.push(Frame::Sub(group_boundary(1, "delete"))).unwrap();
        o.push(Frame::Sub(group_update(1, "after delete old"))).unwrap();
        o.push(Frame::Sub(group_update(1, "after delete new"))).unwrap();
        assert_eq!(
            o.drain().frames,
            vec![
                Frame::Sub(group_update(1, "before delete")),
                Frame::Sub(group_boundary(1, "delete")),
                Frame::Sub(group_update(1, "after delete new")),
            ]
        );
    }

    #[test]
    fn a_direct_frame_clears_pending_group_update_indexes() {
        let o = outbox(Limits::default());
        o.push(Frame::Sub(group_update(7, "before direct"))).unwrap();
        o.push(Frame::Direct(b("direct"))).unwrap();
        o.push(Frame::Sub(group_update(7, "after direct old"))).unwrap();
        o.push(Frame::Sub(group_update(7, "after direct new"))).unwrap();
        assert_eq!(
            o.drain().frames,
            vec![
                Frame::Sub(group_update(7, "before direct")),
                Frame::Direct(b("direct")),
                Frame::Sub(group_update(7, "after direct new")),
            ]
        );
    }

    #[test]
    fn a_newer_move_replaces_the_queued_one_in_place() {
        let o = outbox(Limits::default());
        o.push_move(1, entry("u1@a")).unwrap();
        o.push_move(2, entry("u2@a")).unwrap();
        o.push_move(1, entry("u1@b")).unwrap();
        let d = o.drain();
        assert_eq!(d.frames, vec![Frame::Sub(entry("u1@b")), Frame::Sub(entry("u2@a"))]);
    }

    #[test]
    fn a_move_never_jumps_over_another_frame() {
        let o = outbox(Limits::default());
        o.push_move(1, entry("u1@a")).unwrap();
        o.push(Frame::Sub(entry("u1 left"))).unwrap();
        o.push_move(1, entry("u1@b")).unwrap();
        let d = o.drain();
        assert_eq!(d.frames, vec![Frame::Sub(entry("u1@a")), Frame::Sub(entry("u1 left")), Frame::Sub(entry("u1@b"))]);
    }

    #[test]
    fn coalescing_restarts_after_a_drain() {
        let o = outbox(Limits::default());
        o.push_move(1, entry("u1@a")).unwrap();
        assert_eq!(o.drain().frames.len(), 1);
        o.push_move(1, entry("u1@b")).unwrap();
        o.push_move(1, entry("u1@c")).unwrap();
        assert_eq!(o.drain().frames, vec![Frame::Sub(entry("u1@c"))]);
    }

    #[test]
    fn a_slow_consumer_is_closed_and_its_queue_freed() {
        let o = outbox(Limits { max_frames: 3, max_bytes: 1 << 20 });
        let now = Instant::now();
        for _ in 0..3 {
            o.push_at(Frame::Sub(entry("x")), now).unwrap();
        }
        let overdue = now + BatchTiming::DEFAULT.interval() + OVERDUE_AFTER;
        // The next frame overflows: the session is closed, not the frame dropped.
        for _ in 0..100 {
            o.push_move_at(7, entry("m"), overdue).unwrap_err();
        }
        assert!(o.is_closed());
        assert_eq!(o.queued(), 0);
        assert_eq!(o.push(Frame::Direct(b("late"))), Err(Closed));
        assert_eq!(o.drain().closed, Some(CloseReason::SlowConsumer));
    }

    #[test]
    fn coalesced_moves_do_not_count_against_the_budget() {
        let o = outbox(Limits { max_frames: 2, max_bytes: 1 << 20 });
        o.push(Frame::Sub(entry("x"))).unwrap();
        for _ in 0..1000 {
            o.push_move(7, entry("m")).unwrap();
        }
        assert!(!o.is_closed());
        assert_eq!(o.queued(), 2);
    }

    #[test]
    fn the_byte_limit_closes_only_a_stalled_writer() {
        let o = outbox(Limits { max_frames: 100, max_bytes: 10 });
        let now = Instant::now();
        let stalled = now + BatchTiming::DEFAULT.interval() + STALLED_AFTER;
        o.push_at(Frame::Direct(Bytes::from(vec![0; 50])), now).unwrap();
        o.push_at(Frame::Sub(entry("on time")), stalled - Duration::from_millis(1)).unwrap();
        o.drain_at(stalled);
        o.push_at(Frame::Sub(entry("a drain restarts the clock")), stalled).unwrap();
        o.drain_at(stalled);
        o.push_at(Frame::Direct(Bytes::from(vec![0; 50])), now).unwrap();
        assert_eq!(o.push_at(Frame::Sub(entry("late")), stalled), Err(Closed));
        assert!(o.is_closed());
    }

    #[test]
    fn a_burst_within_one_batch_never_closes_the_queue() {
        let budget = Arc::new(Budget::new(LAGGING_BYTES));
        let now = Instant::now();
        for (frames, len) in [(4 * Limits::default().max_frames, 1), (5, 1024 * 1024), (2, 3 * 1024 * 1024)] {
            let o = Outbox::new(Limits::default(), budget.clone(), BatchTiming::DEFAULT);
            for sent in 0..frames {
                let pushed = o.push_at(Frame::Sub(raw_entry(Bytes::from(vec![0; len]))), now);
                assert!(pushed.is_ok(), "closed after {sent} frames of {len} bytes");
            }
            assert_eq!(o.drain_at(now + BatchTiming::DEFAULT.interval()).frames.len(), frames);
            assert_eq!(budget.used(), 0);
        }
    }

    #[test]
    fn a_large_broadcast_counts_once_until_the_last_recipient_releases_it() {
        let size = LAGGING_BYTES + 1;
        for frame in [Frame::Direct(Bytes::from(vec![1; size])), Frame::Sub(raw_entry(Bytes::from(vec![2; size])))] {
            let budget = Arc::new(Budget::new(size));
            let queue = || Outbox::new(Limits::default(), budget.clone(), BatchTiming::DEFAULT);
            let (first, second, third) = (queue(), queue(), queue());
            for recipient in [&first, &second, &third] {
                recipient.push(frame.clone()).unwrap();
            }
            assert_eq!(budget.used(), size);
            assert_eq!(first.drain().frames, [frame]);
            second.close(CloseReason::Ended);
            assert_eq!(budget.used(), size);
            first.push(Frame::Direct(Bytes::from(vec![1; size]))).unwrap();
            assert_eq!(budget.used(), 2 * size, "an independent allocation costs another frame");
            drop(third);
            assert_eq!(budget.used(), size);
            drop(first);
            assert_eq!(budget.used(), 0);
        }
    }

    #[test]
    fn a_shared_broadcast_still_counts_towards_each_stalled_writers_limit() {
        let size = LAGGING_BYTES + 1;
        let budget = Arc::new(Budget::new(size));
        let queue = || Outbox::new(Limits { max_bytes: size, max_frames: 10 }, budget.clone(), BatchTiming::DEFAULT);
        let (first, second) = (queue(), queue());
        let now = Instant::now();
        let frame = Frame::Sub(raw_entry(Bytes::from(vec![1; size])));
        first.push_at(frame.clone(), now).unwrap();
        second.push_at(frame, now).unwrap();
        let stalled = now + BatchTiming::DEFAULT.interval() + STALLED_AFTER;
        assert_eq!(second.push_at(Frame::Sub(entry("late")), stalled), Err(Closed));
        assert_eq!(budget.used(), size);
        assert_eq!(first.drain().frames.len(), 1);
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn cancelled_writers_return_only_their_own_bytes_under_sustained_pressure() {
        let budget = Arc::new(Budget::new(2 * LAGGING_BYTES));
        let queue = || Outbox::new(Limits::default(), budget.clone(), BatchTiming::DEFAULT);
        let chunk = Bytes::from(vec![0; LAGGING_BYTES + 1]);
        let active = queue();
        active.push(Frame::Direct(chunk.clone())).unwrap();

        for round in 0..256 {
            let abandoned = queue();
            abandoned.push_move(1, raw_entry(chunk.clone())).unwrap();
            abandoned.push_move(1, raw_entry(chunk.clone())).unwrap();
            assert!(budget.exceeded());
            match round % 4 {
                0 => abandoned.close_after_queued(CloseReason::Ended),
                1 => abandoned.close(CloseReason::Replaced),
                2 => assert_eq!(abandoned.drain().frames.len(), 1),
                _ => {}
            }
            drop(abandoned);
            assert_eq!(budget.used(), chunk.len());
        }
        active.push(Frame::Direct(b("next"))).unwrap();
        assert_eq!(active.drain().frames.len(), 2);
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn a_large_join_snapshot_leaves_room_for_the_viewport_only_until_drain() {
        let budget = Arc::new(Budget::new(LAGGING_BYTES));
        let queue = Outbox::new(Limits { max_bytes: 10, max_frames: 4 }, budget.clone(), BatchTiming::DEFAULT);
        let snapshot = Frame::RoomSnapshot(Bytes::from(vec![0; 2 * 1024 * 1024 + 1]));
        let peer = Frame::Sub(entry("peer"));
        queue.push(snapshot.clone()).unwrap();
        queue.push(peer.clone()).unwrap();
        assert_eq!(budget.used(), snapshot.len() + peer.len());
        assert_eq!(queue.drain().frames, [snapshot, peer]);
        assert_eq!(budget.used(), 0);
        let now = Instant::now();
        let stalled = now + BatchTiming::DEFAULT.interval() + STALLED_AFTER;
        queue.push_at(Frame::Direct(b("1234567890")), now).unwrap();
        assert_eq!(queue.push_at(Frame::Sub(entry("x")), stalled), Err(Closed));
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn a_lagging_queue_can_shrink_but_cannot_grow_a_pending_frame_over_budget() {
        let budget = Arc::new(Budget::new(LAGGING_BYTES + 1));
        let queue = Outbox::new(Limits::default(), budget.clone(), BatchTiming::DEFAULT);
        let now = Instant::now();
        let overdue = now + BatchTiming::DEFAULT.interval() + OVERDUE_AFTER;
        let update = |len, at| queue.push_move_at(1, raw_entry(Bytes::from(vec![0; len])), at);
        update(LAGGING_BYTES + 2, now).unwrap();
        update(LAGGING_BYTES + 1, overdue).unwrap();
        assert_eq!(budget.used(), LAGGING_BYTES + 1);
        assert_eq!(update(LAGGING_BYTES + 2, overdue), Err(Closed));
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn the_shared_budget_closes_lagging_consumers_only() {
        let budget = Arc::new(Budget::new(LAGGING_BYTES * 2));
        let limits = Limits { max_frames: 1 << 20, max_bytes: 1 << 30 };
        let lagging = Outbox::new(limits, budget.clone(), BatchTiming::DEFAULT);
        let fresh = Outbox::new(limits, budget.clone(), BatchTiming::DEFAULT);
        let chunk = || Frame::Sub(raw_entry(Bytes::from(vec![0; 1024])));
        let now = Instant::now();
        while !budget.exceeded() {
            lagging.push_at(chunk(), now).unwrap();
        }
        let overdue = now + BatchTiming::DEFAULT.interval() + OVERDUE_AFTER;
        assert_eq!(lagging.push_at(chunk(), overdue), Err(Closed));
        assert_eq!(budget.used(), 0, "a closed outbox gives its bytes back");
        // A consumer that keeps up always gets the next frames, even when the others fill the budget.
        budget.add(LAGGING_BYTES * 2);
        for _ in 0..10 {
            fresh.push(chunk()).unwrap();
            fresh.drain();
        }
        assert!(!fresh.is_closed());
    }
}
