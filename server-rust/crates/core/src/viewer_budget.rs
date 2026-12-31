use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

const RERANK_INTERVAL_MS: u64 = 500;
const CONFLATED_INTERVAL_MS: u64 = 1000;
const RETAIN_EXIT_RATIO: f64 = 1.2;
const RETAIN_COOLDOWN_MS: i64 = 1750;
const SEAT_MARGIN_PX: f64 = 64.0;
const GOLDEN_RATIO_STEP: f64 = 0.6180339887498949;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewerLimits {
    full_rate_peers: usize,
    max_peers: usize,
}

impl ViewerLimits {
    pub fn new(full_rate_peers: u64, max_peers: u64) -> Self {
        let max_peers = usize::try_from(max_peers).unwrap_or(usize::MAX);
        let full_rate_peers = usize::try_from(full_rate_peers).unwrap_or(usize::MAX).min(max_peers);
        Self { full_rate_peers, max_peers }
    }

    pub fn full_rate_peers(self) -> usize {
        self.full_rate_peers
    }

    pub fn max_peers(self) -> usize {
        self.max_peers
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Thresholds {
    pub scene_enter: usize,
    pub scene_exit: usize,
    pub full_enter: usize,
    pub full_exit: usize,
    pub scene_claim: usize,
    pub full_claim: usize,
}

impl Thresholds {
    pub fn new(limits: ViewerLimits, exit_ratio: f64) -> Self {
        let ratio = if exit_ratio.is_finite() { exit_ratio.max(1.0) } else { RETAIN_EXIT_RATIO };
        let scene_enter = limits.max_peers;
        let scene_exit = scene_enter.max(ceil_rank(scene_enter as f64 * ratio - 1e-9));
        let full_enter = limits.full_rate_peers.min(scene_enter);
        let full_exit = full_enter.max(ceil_rank(full_enter as f64 * ratio - 1e-9)).min(scene_enter);
        let scene_claim = full_exit.max(scene_enter.saturating_sub(scene_exit - scene_enter));
        let full_claim = full_enter.saturating_sub(full_exit - full_enter);
        Self { scene_enter, scene_exit, full_enter, full_exit, scene_claim, full_claim }
    }
}

fn ceil_rank(value: f64) -> usize {
    if value <= 0.0 {
        0
    } else if !value.is_finite() || value >= usize::MAX as f64 {
        usize::MAX
    } else {
        value.ceil() as usize
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seat {
    Out,
    Reduced,
    Full,
}

impl Seat {
    pub fn in_scene(self) -> bool {
        self != Self::Out
    }

    fn full_rate(self) -> bool {
        self == Self::Full
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PeerSnapshot {
    pub user_id: i32,
    pub x: f64,
    pub y: f64,
    pub moving: bool,
    pub move_version: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeatChange {
    pub user_id: i32,
    pub from: Seat,
    pub to: Seat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveDelivery {
    Immediate,
    Conflated,
    Drop,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct BudgetTick {
    pub seat_changes: Vec<SeatChange>,
    pub moves: Vec<(i32, u64)>,
}

#[derive(Debug, Clone, Copy)]
struct PeerState {
    seat: Seat,
    scene_changed_at: Option<u64>,
    full_changed_at: Option<u64>,
}

#[derive(Debug, Clone, Copy)]
struct RankedPeer {
    user_id: i32,
    adjusted_distance: f64,
    rank: usize,
}

#[derive(Clone, Copy)]
enum Tier {
    Scene,
    Full,
}

impl Tier {
    fn limits(self, t: &Thresholds) -> (usize, usize, usize) {
        match self {
            Self::Scene => (t.scene_enter, t.scene_exit, t.scene_claim),
            Self::Full => (t.full_enter, t.full_exit, t.full_claim),
        }
    }

    fn is_member(self, seat: Seat) -> bool {
        match self {
            Self::Scene => seat.in_scene(),
            Self::Full => seat == Seat::Full,
        }
    }

    fn is_candidate(self, seat: Seat) -> bool {
        match self {
            Self::Scene => seat == Seat::Out,
            Self::Full => seat == Seat::Reduced,
        }
    }

    fn exit_seat(self) -> Seat {
        match self {
            Self::Scene => Seat::Out,
            Self::Full => Seat::Reduced,
        }
    }

    fn enter_seat(self, budget: &ViewerBudget, user_id: i32, rank: usize, now_ms: u64) -> Seat {
        match self {
            Self::Scene => budget.initial_seat(user_id, rank, now_ms),
            Self::Full => Seat::Full,
        }
    }

    fn changed_at(self, state: PeerState) -> Option<u64> {
        match self {
            Self::Scene => state.scene_changed_at,
            Self::Full => state.full_changed_at,
        }
    }

    fn count(self, budget: &ViewerBudget) -> usize {
        match self {
            Self::Scene => budget.scene_count(),
            Self::Full => budget.full_count(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Stagger {
    phase: Arc<Mutex<f64>>,
}

impl Default for Stagger {
    fn default() -> Self {
        Self::with_phase(0.0)
    }
}

impl Stagger {
    pub fn with_phase(phase: f64) -> Self {
        Self { phase: Arc::new(Mutex::new(phase.rem_euclid(1.0))) }
    }

    pub fn next_offset_ms(&self, interval_ms: u64) -> u64 {
        let mut phase = self.phase.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *phase = (*phase + GOLDEN_RATIO_STEP) % 1.0;
        let spread = interval_ms.saturating_sub(1).max(1);
        1 + (*phase * spread as f64).floor() as u64
    }
}

fn module_stagger() -> Stagger {
    static STAGGER: OnceLock<Stagger> = OnceLock::new();
    STAGGER.get_or_init(Stagger::default).clone()
}

fn cooled(now_ms: u64, changed_at_ms: Option<u64>, cooldown_ms: u64) -> bool {
    changed_at_ms.is_none_or(|at| now_ms.saturating_sub(at) >= cooldown_ms)
}

struct ViewerBudget {
    limits: ViewerLimits,
    thresholds: Thresholds,
    cooldown_ms: u64,
    admit_by_distance: bool,
    stagger_offset_ms: u64,
    peers: HashMap<i32, PeerState>,
    pending_moves: HashMap<i32, u64>,
    direct_stop_versions: HashMap<i32, u64>,
    origin: Option<(f64, f64)>,
    viewport_center: Option<(f64, f64)>,
    immediate_at: Option<u64>,
    next_rank_at: Option<u64>,
    rank_ticks_since_flush: u64,
}

impl ViewerBudget {
    fn new(limits: ViewerLimits, cooldown_ms: i64, admit_by_distance: bool, stagger_offset_ms: u64) -> Self {
        let cooldown_ms = cooldown_ms.max(0) as u64;
        Self {
            limits,
            thresholds: Thresholds::new(limits, RETAIN_EXIT_RATIO),
            cooldown_ms,
            admit_by_distance,
            stagger_offset_ms: stagger_offset_ms.max(1),
            peers: HashMap::new(),
            pending_moves: HashMap::new(),
            direct_stop_versions: HashMap::new(),
            origin: None,
            viewport_center: None,
            immediate_at: None,
            next_rank_at: None,
            rank_ticks_since_flush: 0,
        }
    }

    fn deadline(&self) -> Option<u64> {
        match (self.immediate_at, self.next_rank_at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) | (None, Some(a)) => Some(a),
            (None, None) => None,
        }
    }

    fn add_peer(&mut self, peer: i32, now_ms: u64) -> Option<SeatChange> {
        if self.peers.contains_key(&peer) {
            return None;
        }
        self.peers.insert(peer, PeerState { seat: Seat::Out, scene_changed_at: None, full_changed_at: None });
        if self.admit_by_distance {
            if self.next_rank_at.is_none() && self.immediate_at.is_none() {
                self.immediate_at = Some(now_ms);
            }
            None
        } else {
            let seat = if self.scene_count() < self.thresholds.scene_enter {
                self.initial_seat(peer, 1, now_ms)
            } else {
                Seat::Out
            };
            let change = self.transition(peer, seat, now_ms).filter(|change| change.to.in_scene());
            if self.needs_rank_timer() && self.next_rank_at.is_none() {
                self.next_rank_at = Some(now_ms.saturating_add(self.stagger_offset_ms));
            }
            change
        }
    }

    fn remove_peer(&mut self, peer: i32, now_ms: u64) -> Option<SeatChange> {
        let state = self.peers.remove(&peer)?;
        self.pending_moves.remove(&peer);
        self.direct_stop_versions.remove(&peer);
        if self.admit_by_distance
            && self.needs_rank_timer()
            && self.next_rank_at.is_none()
            && self.immediate_at.is_none()
        {
            self.immediate_at = Some(now_ms);
        }
        state.seat.in_scene().then_some(SeatChange { user_id: peer, from: state.seat, to: Seat::Out })
    }

    fn move_peer(&mut self, peer: i32, version: u64, moving: bool) -> MoveDelivery {
        let Some(state) = self.peers.get(&peer) else { return MoveDelivery::Drop };
        if !state.seat.in_scene() {
            return MoveDelivery::Drop;
        }
        if !moving {
            self.pending_moves.remove(&peer);
            self.direct_stop_versions.insert(peer, version);
            return MoveDelivery::Immediate;
        }
        if state.seat.full_rate() {
            MoveDelivery::Immediate
        } else {
            self.pending_moves.insert(peer, version);
            MoveDelivery::Conflated
        }
    }

    fn set_origin(&mut self, point: (i32, i32), now_ms: u64) {
        let first_origin = self.origin.is_none();
        self.origin = Some((f64::from(point.0), f64::from(point.1)));
        if first_origin && self.admit_by_distance {
            self.immediate_at = Some(self.immediate_at.map_or(now_ms, |at| at.min(now_ms)));
        }
    }

    fn set_viewport_center(&mut self, viewport: (i32, i32, i32, i32), now_ms: u64) {
        self.viewport_center = Some((
            (f64::from(viewport.0) + f64::from(viewport.2)) / 2.0,
            (f64::from(viewport.1) + f64::from(viewport.3)) / 2.0,
        ));
        if self.origin.is_none() && self.admit_by_distance {
            self.immediate_at = Some(self.immediate_at.map_or(now_ms, |at| at.min(now_ms)));
        }
    }

    fn seat(&self, peer: i32) -> Seat {
        self.peers.get(&peer).map_or(Seat::Out, |state| state.seat)
    }

    fn peer_ids(&self) -> Vec<i32> {
        let mut ids: Vec<_> = self.peers.keys().copied().collect();
        ids.sort_unstable();
        ids
    }

    fn tick(&mut self, peers: &[PeerSnapshot], now_ms: u64) -> BudgetTick {
        let immediate_due = self.immediate_at.is_some_and(|at| at <= now_ms);
        let periodic_due = self.next_rank_at.is_some_and(|at| at <= now_ms);
        if !immediate_due && !periodic_due {
            return BudgetTick::default();
        }
        if immediate_due {
            self.immediate_at = None;
        }
        if periodic_due {
            self.next_rank_at = None;
            self.rank_ticks_since_flush += 1;
        }

        let mut result = BudgetTick { seat_changes: self.rebalance(peers, now_ms), moves: Vec::new() };
        let promoted: HashSet<i32> = result
            .seat_changes
            .iter()
            .filter(|change| change.from == Seat::Reduced && change.to == Seat::Full)
            .map(|change| change.user_id)
            .collect();
        let flush_due = periodic_due && self.rank_ticks_since_flush >= flush_ticks();
        if flush_due {
            self.rank_ticks_since_flush = 0;
        }
        if flush_due || !promoted.is_empty() {
            let mut ids: Vec<_> = self.pending_moves.keys().copied().collect();
            ids.sort_unstable();
            for id in ids {
                let Some(&version) = self.pending_moves.get(&id) else { continue };
                let is_promoted = promoted.contains(&id);
                let is_conflated = flush_due && self.seat(id) == Seat::Reduced;
                let stopped = self.direct_stop_versions.get(&id) == Some(&version);
                if !stopped && (is_promoted || is_conflated) {
                    result.moves.push((id, version));
                    self.pending_moves.remove(&id);
                }
            }
        }

        if self.needs_rank_timer() {
            if self.next_rank_at.is_none() {
                let delay = if periodic_due { RERANK_INTERVAL_MS } else { self.stagger_offset_ms };
                self.next_rank_at = Some(now_ms.saturating_add(delay));
            }
        } else {
            self.next_rank_at = None;
            self.rank_ticks_since_flush = 0;
        }
        result
    }

    fn rebalance(&mut self, snapshots: &[PeerSnapshot], now_ms: u64) -> Vec<SeatChange> {
        let current: HashSet<_> = snapshots.iter().map(|peer| peer.user_id).collect();
        let mut changes = Vec::new();
        let stale: Vec<_> = self.peers.keys().filter(|id| !current.contains(id)).copied().collect();
        for id in stale {
            if let Some(change) = self.remove_peer(id, now_ms) {
                changes.push(change);
            }
        }
        for peer in snapshots {
            self.peers.entry(peer.user_id).or_insert(PeerState {
                seat: Seat::Out,
                scene_changed_at: None,
                full_changed_at: None,
            });
        }
        let origin = self.origin.or(self.viewport_center).unwrap_or((0.0, 0.0));
        let ranked = self.rank(snapshots, origin);

        self.rebalance_tier(Tier::Scene, &ranked, now_ms, &mut changes);
        self.rebalance_tier(Tier::Full, &ranked, now_ms, &mut changes);
        changes
    }

    fn rebalance_tier(&mut self, tier: Tier, ranked: &[RankedPeer], now_ms: u64, changes: &mut Vec<SeatChange>) {
        let (enter_limit, exit_limit, claim_limit) = tier.limits(&self.thresholds);

        let beyond_exit: Vec<_> = ranked
            .iter()
            .filter(|peer| {
                let state = self.peers[&peer.user_id];
                tier.is_member(state.seat)
                    && peer.rank > exit_limit
                    && cooled(now_ms, tier.changed_at(state), self.cooldown_ms)
            })
            .map(|peer| peer.user_id)
            .collect();
        for id in beyond_exit {
            if let Some(change) = self.transition(id, tier.exit_seat(), now_ms) {
                changes.push(change);
            }
        }

        for peer in ranked {
            if tier.count(self) >= enter_limit {
                break;
            }
            let state = self.peers[&peer.user_id];
            if !tier.is_candidate(state.seat)
                || peer.rank > enter_limit
                || !cooled(now_ms, tier.changed_at(state), self.cooldown_ms)
            {
                continue;
            }
            let seat = tier.enter_seat(self, peer.user_id, peer.rank, now_ms);
            if let Some(change) = self.transition(peer.user_id, seat, now_ms) {
                changes.push(change);
            }
        }

        let mut victims: Vec<_> = ranked
            .iter()
            .filter(|peer| {
                let state = self.peers[&peer.user_id];
                tier.is_member(state.seat)
                    && peer.rank > enter_limit
                    && peer.rank <= exit_limit
                    && cooled(now_ms, tier.changed_at(state), self.cooldown_ms)
            })
            .copied()
            .collect();
        victims.sort_by_key(|peer| std::cmp::Reverse(peer.rank));
        let challengers: Vec<_> = ranked
            .iter()
            .filter(|peer| {
                let state = self.peers[&peer.user_id];
                tier.is_candidate(state.seat)
                    && peer.rank <= claim_limit
                    && cooled(now_ms, tier.changed_at(state), self.cooldown_ms)
            })
            .copied()
            .collect();
        for (victim, challenger) in victims.into_iter().zip(challengers) {
            if let Some(change) = self.transition(victim.user_id, tier.exit_seat(), now_ms) {
                changes.push(change);
            }
            let seat = tier.enter_seat(self, challenger.user_id, challenger.rank, now_ms);
            if let Some(change) = self.transition(challenger.user_id, seat, now_ms) {
                changes.push(change);
            }
        }
    }

    fn rank(&self, peers: &[PeerSnapshot], origin: (f64, f64)) -> Vec<RankedPeer> {
        let mut ranked: Vec<_> = peers
            .iter()
            .map(|peer| {
                let seated = self.peers.get(&peer.user_id).is_some_and(|state| state.seat.in_scene());
                let dx = peer.x - origin.0;
                let dy = peer.y - origin.1;
                RankedPeer {
                    user_id: peer.user_id,
                    adjusted_distance: (dx * dx + dy * dy).sqrt() - if seated { SEAT_MARGIN_PX } else { 0.0 },
                    rank: 0,
                }
            })
            .collect();
        ranked.sort_by(|a, b| a.adjusted_distance.total_cmp(&b.adjusted_distance).then(a.user_id.cmp(&b.user_id)));
        for (index, peer) in ranked.iter_mut().enumerate() {
            peer.rank = index + 1;
        }
        ranked
    }

    fn initial_seat(&self, peer: i32, rank: usize, now_ms: u64) -> Seat {
        let state = self.peers[&peer];
        if self.full_count() < self.thresholds.full_enter
            && rank <= self.thresholds.full_enter
            && cooled(now_ms, state.full_changed_at, self.cooldown_ms)
        {
            Seat::Full
        } else {
            Seat::Reduced
        }
    }

    fn transition(&mut self, peer: i32, to: Seat, now_ms: u64) -> Option<SeatChange> {
        let state = self.peers.get_mut(&peer)?;
        let from = state.seat;
        if from == to {
            return None;
        }
        if from.in_scene() != to.in_scene() {
            state.scene_changed_at = Some(now_ms);
        }
        if from.full_rate() != to.full_rate() {
            state.full_changed_at = Some(now_ms);
        }
        state.seat = to;
        if to == Seat::Out {
            self.pending_moves.remove(&peer);
        }
        Some(SeatChange { user_id: peer, from, to })
    }

    fn scene_count(&self) -> usize {
        self.peers.values().filter(|state| state.seat.in_scene()).count()
    }

    fn full_count(&self) -> usize {
        self.peers.values().filter(|state| state.seat.full_rate()).count()
    }

    fn needs_rank_timer(&self) -> bool {
        !self.peers.is_empty()
            && (self.peers.len() > self.limits.full_rate_peers
                || self.peers.values().any(|state| state.seat != Seat::Full))
    }
}

fn flush_ticks() -> u64 {
    ((CONFLATED_INTERVAL_MS + RERANK_INTERVAL_MS / 2) / RERANK_INTERVAL_MS).max(1)
}

pub struct ViewerBudgets {
    limits: ViewerLimits,
    cooldown_ms: i64,
    admit_by_distance: bool,
    stagger: Stagger,
    budgets: HashMap<i32, ViewerBudget>,
    deadlines: BTreeSet<(u64, i32)>,
    scheduled: HashMap<i32, u64>,
}

impl ViewerBudgets {
    pub fn new(limits: ViewerLimits) -> Self {
        Self::with_stagger(limits, RETAIN_COOLDOWN_MS, true, module_stagger())
    }

    fn with_stagger(limits: ViewerLimits, cooldown_ms: i64, admit_by_distance: bool, stagger: Stagger) -> Self {
        Self {
            limits,
            cooldown_ms,
            admit_by_distance,
            stagger,
            budgets: HashMap::new(),
            deadlines: BTreeSet::new(),
            scheduled: HashMap::new(),
        }
    }

    pub fn add_viewer(&mut self, viewer: i32) {
        self.remove_viewer(viewer);
        let offset = self.stagger.next_offset_ms(RERANK_INTERVAL_MS);
        self.budgets.insert(viewer, ViewerBudget::new(self.limits, self.cooldown_ms, self.admit_by_distance, offset));
        self.reindex(viewer);
    }

    pub fn remove_viewer(&mut self, viewer: i32) {
        if let Some(deadline) = self.scheduled.remove(&viewer) {
            self.deadlines.remove(&(deadline, viewer));
        }
        self.budgets.remove(&viewer);
    }

    pub fn enter_peer(&mut self, viewer: i32, peer: i32, now_ms: u64) -> Option<SeatChange> {
        let change = self.budgets.get_mut(&viewer)?.add_peer(peer, now_ms);
        self.reindex(viewer);
        change
    }

    pub fn leave_peer(&mut self, viewer: i32, peer: i32, now_ms: u64) -> Option<SeatChange> {
        let change = self.budgets.get_mut(&viewer)?.remove_peer(peer, now_ms);
        self.reindex(viewer);
        change
    }

    pub fn move_peer(&mut self, viewer: i32, peer: i32, version: u64, moving: bool) -> MoveDelivery {
        let Some(budget) = self.budgets.get_mut(&viewer) else { return MoveDelivery::Drop };
        let delivery = budget.move_peer(peer, version, moving);
        self.reindex(viewer);
        delivery
    }

    pub fn set_origin(&mut self, viewer: i32, point: (i32, i32), now_ms: u64) {
        if let Some(budget) = self.budgets.get_mut(&viewer) {
            budget.set_origin(point, now_ms);
            self.reindex(viewer);
        }
    }

    pub fn set_viewport_center(&mut self, viewer: i32, viewport: (i32, i32, i32, i32), now_ms: u64) {
        if let Some(budget) = self.budgets.get_mut(&viewer) {
            budget.set_viewport_center(viewport, now_ms);
            self.reindex(viewer);
        }
    }

    pub fn peer_ids(&self, viewer: i32) -> Vec<i32> {
        self.budgets.get(&viewer).map_or_else(Vec::new, ViewerBudget::peer_ids)
    }

    pub fn seat(&self, viewer: i32, peer: i32) -> Option<Seat> {
        self.budgets.get(&viewer).map(|budget| budget.seat(peer))
    }

    pub fn knows(&self, viewer: i32, peer: i32) -> bool {
        self.seat(viewer, peer).is_some_and(Seat::in_scene)
    }

    pub fn next_deadline(&self) -> Option<u64> {
        self.deadlines.first().map(|(deadline, _)| *deadline)
    }

    pub fn due_viewers(&mut self, now_ms: u64) -> Vec<i32> {
        let due: Vec<_> = self.deadlines.iter().take_while(|(at, _)| *at <= now_ms).copied().collect();
        let mut viewers = Vec::with_capacity(due.len());
        for (deadline, viewer) in due {
            self.deadlines.remove(&(deadline, viewer));
            self.scheduled.remove(&viewer);
            viewers.push(viewer);
        }
        viewers
    }

    pub fn tick(&mut self, viewer: i32, peers: &[PeerSnapshot], now_ms: u64) -> BudgetTick {
        let result =
            self.budgets.get_mut(&viewer).map_or_else(BudgetTick::default, |budget| budget.tick(peers, now_ms));
        self.reindex(viewer);
        result
    }

    fn reindex(&mut self, viewer: i32) {
        if let Some(old) = self.scheduled.remove(&viewer) {
            self.deadlines.remove(&(old, viewer));
        }
        if let Some(deadline) = self.budgets.get(&viewer).and_then(ViewerBudget::deadline) {
            self.deadlines.insert((deadline, viewer));
            self.scheduled.insert(viewer, deadline);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(full: u64, scene: u64) -> ViewerLimits {
        ViewerLimits::new(full, scene)
    }

    fn peer(user_id: i32, x: f64, y: f64) -> PeerSnapshot {
        PeerSnapshot { user_id, x, y, moving: true, move_version: 1 }
    }

    fn make_budget(full: u64, scene: u64) -> ViewerBudget {
        ViewerBudget::new(limits(full, scene), RETAIN_COOLDOWN_MS, true, 1)
    }

    #[test]
    fn default_thresholds_match_the_configured_capacities() {
        assert_eq!(
            Thresholds::new(limits(150, 400), 1.2),
            Thresholds {
                scene_enter: 400,
                scene_exit: 480,
                full_enter: 150,
                full_exit: 180,
                scene_claim: 320,
                full_claim: 120
            }
        );
    }

    #[test]
    fn stagger_uses_the_shared_golden_ratio_sequence() {
        let stagger = Stagger::default();
        assert_eq!(stagger.next_offset_ms(500), 309);
        assert_eq!(stagger.next_offset_ms(500), 118);
        assert_eq!(stagger.next_offset_ms(500), 427);
        assert_eq!(Stagger::default().next_offset_ms(1), 1);
    }

    #[test]
    fn ranking_uses_seat_margin_then_user_id_for_equal_distances() {
        let mut budget = make_budget(2, 3);
        budget.add_peer(1, 0);
        budget.add_peer(2, 0);
        budget.transition(2, Seat::Reduced, 0);
        let ranked = budget.rank(&[peer(1, 100.0, 0.0), peer(2, 0.0, 100.0)], (0.0, 0.0));
        assert_eq!(ranked.iter().map(|peer| peer.user_id).collect::<Vec<_>>(), vec![2, 1]);

        let mut tie_budget = make_budget(2, 3);
        tie_budget.add_peer(1, 0);
        tie_budget.add_peer(2, 0);
        let tie = tie_budget.rank(&[peer(2, 100.0, 0.0), peer(1, 100.0, 0.0)], (0.0, 0.0));
        assert_eq!(tie.iter().map(|peer| peer.user_id).collect::<Vec<_>>(), vec![1, 2]);
    }

    #[test]
    fn initial_distance_admission_obeys_both_hard_capacities() {
        let mut budget = make_budget(1, 2);
        for id in [3, 2, 1] {
            budget.add_peer(id, 0);
        }
        let tick = budget.tick(&[peer(3, 300.0, 0.0), peer(2, 200.0, 0.0), peer(1, 100.0, 0.0)], 0);
        assert_eq!(budget.seat(1), Seat::Full);
        assert_eq!(budget.seat(2), Seat::Reduced);
        assert_eq!(budget.seat(3), Seat::Out);
        assert_eq!(budget.scene_count(), 2);
        assert_eq!(budget.full_count(), 1);
        assert_eq!(tick.seat_changes.iter().filter(|change| change.to.in_scene()).count(), 2);
    }

    #[test]
    fn a_free_scene_seat_goes_to_the_closest_cooled_candidate() {
        let mut budget = make_budget(1, 2);
        budget.add_peer(1, 0);
        budget.tick(&[peer(1, 100.0, 0.0)], 0);
        budget.add_peer(2, 1);
        budget.add_peer(3, 1);
        let changes = budget.rebalance(&[peer(1, 100.0, 0.0), peer(2, 300.0, 0.0), peer(3, 150.0, 0.0)], 1);
        assert!(changes.iter().any(|change| change.user_id == 3 && change.to.in_scene()));
        assert_eq!(budget.seat(3), Seat::Reduced);
        assert_eq!(budget.seat(2), Seat::Out);
        assert_eq!(budget.scene_count(), 2);
    }

    #[test]
    fn a_challenger_replaces_an_exit_band_victim_after_the_inclusive_cooldown() {
        let mut budget = ViewerBudget::new(limits(1, 1), 100, true, 1);
        budget.add_peer(1, 0);
        budget.add_peer(2, 0);
        budget.tick(&[peer(1, 100.0, 0.0), peer(2, 0.0, 0.0)], 0);
        budget.rebalance(&[peer(1, 0.0, 0.0), peer(2, 100.0, 0.0)], 99);
        assert_eq!(budget.seat(2), Seat::Full, "cooldown has not elapsed at 99 ms");
        budget.rebalance(&[peer(1, 0.0, 0.0), peer(2, 100.0, 0.0)], 100);
        assert_eq!(budget.seat(1), Seat::Full);
        assert_eq!(budget.seat(2), Seat::Out);
    }

    #[test]
    fn negative_cooldown_clamps_to_zero_and_cooldown_boundary_is_inclusive() {
        let budget = ViewerBudget::new(limits(1, 1), -10, true, 1);
        assert_eq!(budget.cooldown_ms, 0);
        assert!(cooled(1750, Some(0), 1750));
        assert!(!cooled(1749, Some(0), 1750));
        assert!(cooled(0, None, 1750), "a peer with no prior seat change is ready");
    }

    #[test]
    fn stops_are_immediate_and_reduced_moves_keep_only_the_latest_version() {
        let mut budget = make_budget(1, 2);
        budget.add_peer(1, 0);
        budget.add_peer(2, 0);
        budget.tick(&[peer(1, 0.0, 0.0), peer(2, 200.0, 0.0)], 0);
        assert_eq!(budget.move_peer(1, 2, true), MoveDelivery::Immediate);
        assert_eq!(budget.move_peer(2, 3, true), MoveDelivery::Conflated);
        assert_eq!(budget.move_peer(2, 9, true), MoveDelivery::Conflated);
        assert_eq!(budget.move_peer(2, 10, false), MoveDelivery::Immediate);
        let tick = budget.tick(&[peer(1, 0.0, 0.0), peer(2, 200.0, 0.0)], 1);
        assert!(tick.moves.is_empty(), "a stop removes the pending version");
        assert_eq!(budget.move_peer(99, 1, true), MoveDelivery::Drop);
    }

    #[test]
    fn reduced_moves_flush_on_every_second_periodic_rank_tick() {
        let mut budget = make_budget(1, 2);
        budget.add_peer(1, 0);
        budget.add_peer(2, 0);
        budget.tick(&[peer(1, 0.0, 0.0), peer(2, 200.0, 0.0)], 0);
        budget.move_peer(2, 3, true);
        budget.move_peer(2, 9, true);
        assert!(budget.tick(&[peer(1, 0.0, 0.0), peer(2, 200.0, 0.0)], 1).moves.is_empty());
        assert_eq!(budget.tick(&[peer(1, 0.0, 0.0), peer(2, 200.0, 0.0)], 501).moves, vec![(2, 9)]);
    }

    #[test]
    fn a_viewer_without_reduced_or_waiting_peers_has_no_rank_timer() {
        let mut budget = make_budget(2, 3);
        budget.add_peer(1, 0);
        budget.tick(&[peer(1, 10.0, 0.0)], 0);
        assert_eq!(budget.deadline(), None);
    }

    #[test]
    fn viewer_deadline_index_tracks_zero_delay_admission_and_removal() {
        let mut budgets = ViewerBudgets::with_stagger(limits(1, 1), 1750, true, Stagger::default());
        budgets.add_viewer(7);
        budgets.enter_peer(7, 9, 10);
        assert_eq!(budgets.next_deadline(), Some(10));
        assert!(budgets.due_viewers(9).is_empty());
        assert_eq!(budgets.due_viewers(10), vec![7]);
        budgets.tick(7, &[peer(9, 0.0, 0.0)], 10);
        assert_eq!(budgets.next_deadline(), None);
        budgets.remove_viewer(7);
        assert_eq!(budgets.next_deadline(), None);
    }

    #[test]
    fn later_origin_moves_wait_for_the_rank_cadence() {
        let stagger_ms = Stagger::default().next_offset_ms(RERANK_INTERVAL_MS);
        let mut budgets = ViewerBudgets::with_stagger(limits(2, 4), 0, true, Stagger::default());
        budgets.add_viewer(7);
        for id in 1..=4 {
            budgets.enter_peer(7, id, 0);
        }
        let peers = [peer(1, 0.0, 0.0), peer(2, 100.0, 0.0), peer(3, 200.0, 0.0), peer(4, 300.0, 0.0)];

        budgets.set_origin(7, (0, 0), 0);
        assert_eq!(budgets.next_deadline(), Some(0), "the first explicit origin schedules an immediate admission");
        assert_eq!(budgets.due_viewers(0), vec![7]);
        budgets.tick(7, &peers, 0);
        assert_eq!(budgets.seat(7, 1), Some(Seat::Full));
        assert_eq!(budgets.seat(7, 2), Some(Seat::Full));
        assert_eq!(budgets.next_deadline(), Some(stagger_ms));

        budgets.set_origin(7, (300, 0), 1);
        budgets.set_origin(7, (200, 0), 2);
        budgets.set_origin(7, (300, 0), 10);
        assert_eq!(
            budgets.next_deadline(),
            Some(stagger_ms),
            "later origins must not schedule immediate rebalance ticks"
        );
        assert!(budgets.due_viewers(stagger_ms - 1).is_empty());
        assert!(budgets.tick(7, &peers, stagger_ms - 1).seat_changes.is_empty());
        assert_eq!(budgets.seat(7, 1), Some(Seat::Full));
        assert_eq!(budgets.seat(7, 2), Some(Seat::Full));

        assert_eq!(budgets.due_viewers(stagger_ms), vec![7]);
        budgets.tick(7, &peers, stagger_ms);
        assert_eq!(budgets.seat(7, 4), Some(Seat::Full), "the rank tick uses the most recent origin");
    }

    #[test]
    fn viewport_center_is_the_fallback_when_no_origin_was_set() {
        let mut budget = make_budget(1, 1);
        budget.set_viewport_center((100, 100, 300, 300), 0);
        budget.add_peer(1, 0);
        budget.add_peer(2, 0);
        budget.tick(&[peer(1, 0.0, 0.0), peer(2, 200.0, 200.0)], 0);
        assert_eq!(budget.seat(2), Seat::Full);
    }

    #[test]
    fn peer_enter_and_leave_respect_an_already_armed_rank_timer() {
        let stagger_ms = Stagger::default().next_offset_ms(RERANK_INTERVAL_MS);
        let mut budgets = ViewerBudgets::with_stagger(limits(1, 3), 0, true, Stagger::default());
        budgets.add_viewer(7);
        budgets.set_origin(7, (0, 0), 0);
        budgets.enter_peer(7, 1, 0);
        budgets.enter_peer(7, 2, 0);
        budgets.tick(7, &[peer(1, 0.0, 0.0), peer(2, 100.0, 0.0)], 0);
        assert_eq!(budgets.next_deadline(), Some(stagger_ms));

        budgets.enter_peer(7, 3, 10);
        budgets.leave_peer(7, 2, 11);
        assert_eq!(
            budgets.next_deadline(),
            Some(stagger_ms),
            "peer churn must not cancel the staggered rank cadence for an immediate rebalance"
        );
    }
}
