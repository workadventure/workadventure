//! Prometheus metrics. Names, labels and help strings are those of the pusher and back `GaugeManager`, so the
//! existing dashboards keep working. `process_*` metrics come from the process collector (Linux only), like
//! prom-client's default metrics; the `nodejs_*` ones have no equivalent.

use std::collections::HashMap;
use std::sync::LazyLock;

use prometheus::{Encoder, IntCounter, IntCounterVec, IntGauge, IntGaugeVec, Opts, Registry, TextEncoder};

use crate::outbox::Sub;

pub struct Metrics {
    pub registry: Registry,
    pub nb_sockets: IntGauge,
    pub nb_clients_per_room: IntGaugeVec,
    pub counter_groups_per_room: IntCounterVec,
    pub nb_groups_per_room: IntGaugeVec,
    pub nb_spaces: IntGauge,
    publishers: IntGaugeVec,
    watchers: IntGaugeVec,
    world_update: parking_lot::Mutex<()>,
    room_update: parking_lot::Mutex<()>,
    pub nb_rooms: IntGauge,
    pub counter_dropped_moves: IntCounter,
    pub pusher_moving_sockets: IntGauge,
    pub pusher_sub_messages_total: IntCounterVec,
    pub pusher_sub_message_bytes_total: IntCounterVec,
    // New in the Rust server.
    pub worker_threads: IntGauge,
    pub slow_consumers: IntCounter,
    pub ws_messages_received: IntCounter,
    pub ws_frames_sent: IntCounter,
}

fn gauge(registry: &Registry, name: &str, help: &str) -> IntGauge {
    let g = IntGauge::new(name, help).expect("valid metric");
    registry.register(Box::new(g.clone())).expect("unique metric");
    g
}

fn counter(registry: &Registry, name: &str, help: &str) -> IntCounter {
    let c = IntCounter::new(name, help).expect("valid metric");
    registry.register(Box::new(c.clone())).expect("unique metric");
    c
}

fn gauge_vec(registry: &Registry, name: &str, help: &str, label: &str) -> IntGaugeVec {
    let g = IntGaugeVec::new(Opts::new(name, help), &[label]).expect("valid metric");
    registry.register(Box::new(g.clone())).expect("unique metric");
    g
}

impl Metrics {
    fn new() -> Self {
        let registry = Registry::new();
        #[cfg(target_os = "linux")]
        registry
            .register(Box::new(prometheus::process_collector::ProcessCollector::for_self()))
            .expect("process collector");
        let counter_groups_per_room = IntCounterVec::new(
            Opts::new("workadventure_counter_groups_per_room", "Counter of groups per room"),
            &["room"],
        )
        .expect("valid metric");
        registry.register(Box::new(counter_groups_per_room.clone())).expect("unique metric");
        let pusher_sub_messages_total = IntCounterVec::new(
            Opts::new("workadventure_pusher_sub_messages_total", "Sub-messages sent in batch frames by protobuf type"),
            &["type"],
        )
        .expect("valid metric");
        registry.register(Box::new(pusher_sub_messages_total.clone())).expect("unique metric");
        let pusher_sub_message_bytes_total = IntCounterVec::new(
            Opts::new(
                "workadventure_pusher_sub_messages_bytes_total",
                "Encoded sub-message entry bytes sent in batch frames by protobuf type",
            ),
            &["type"],
        )
        .expect("valid metric");
        registry.register(Box::new(pusher_sub_message_bytes_total.clone())).expect("unique metric");
        Metrics {
            room_update: parking_lot::Mutex::new(()),
            nb_sockets: gauge(&registry, "workadventure_nb_sockets", "Number of connected clients"),
            nb_clients_per_room: gauge_vec(
                &registry,
                "workadventure_nb_clients_per_room",
                "Number of clients per room",
                "room",
            ),
            counter_groups_per_room,
            nb_groups_per_room: gauge_vec(
                &registry,
                "workadventure_nb_groups_per_room",
                "Number of groups per room",
                "room",
            ),
            nb_spaces: gauge(&registry, "workadventure_nb_spaces", "Number of active spaces"),
            publishers: gauge_vec(
                &registry,
                "workadventure_nb_publishers_per_space",
                "Number of publishers per world",
                "world",
            ),
            watchers: gauge_vec(
                &registry,
                "workadventure_nb_watchers_per_world",
                "Number of watchers per world",
                "world",
            ),
            world_update: parking_lot::Mutex::new(()),
            nb_rooms: gauge(&registry, "workadventure_nb_rooms", "Number of active rooms"),
            counter_dropped_moves: counter(
                &registry,
                "workadventure_counter_dropped_moves",
                "Number of non-stop moves denied by the rate limiter",
            ),
            pusher_moving_sockets: gauge(
                &registry,
                "workadventure_pusher_moving_sockets",
                "Number of sockets whose last movement state is moving",
            ),
            pusher_sub_messages_total,
            pusher_sub_message_bytes_total,
            worker_threads: gauge(
                &registry,
                "workadventure_server_worker_threads",
                "Number of async runtime worker threads",
            ),
            slow_consumers: counter(
                &registry,
                "workadventure_server_slow_consumers_total",
                "Sessions closed because their outbound queue overflowed",
            ),
            ws_messages_received: counter(
                &registry,
                "workadventure_server_ws_messages_received_total",
                "WebSocket messages received from clients",
            ),
            ws_frames_sent: counter(
                &registry,
                "workadventure_server_ws_frames_sent_total",
                "WebSocket frames sent to clients",
            ),
            registry,
        }
    }

    pub(crate) fn track_space<'a>(&'a self, world: &'a str) -> SpaceMetrics<'a> {
        self.nb_spaces.inc();
        SpaceMetrics { metrics: self, world, counts: (0, 0) }
    }

    pub(crate) fn track_room<'a>(&'a self, room: &'a str) -> RoomMetrics<'a> {
        self.nb_rooms.inc();
        RoomMetrics { metrics: self, room, clients: 0, groups: 0, created: 0 }
    }

    pub fn moving_socket_changed(&self, moving: bool) {
        if moving {
            self.pusher_moving_sockets.inc();
        } else {
            self.pusher_moving_sockets.dec();
        }
    }

    pub fn move_denied(&self) {
        self.counter_dropped_moves.inc();
    }

    pub fn record_sub_messages(&self, entries: &[Sub]) {
        let mut totals: HashMap<&'static str, (u64, u64)> = HashMap::new();
        for entry in entries {
            let total = totals.entry(entry.kind).or_default();
            total.0 = total.0.saturating_add(1);
            total.1 = total.1.saturating_add(u64::try_from(entry.bytes.len()).unwrap_or(u64::MAX));
        }
        for (kind, (count, bytes)) in totals {
            self.pusher_sub_messages_total.with_label_values(&[kind]).inc_by(count);
            self.pusher_sub_message_bytes_total.with_label_values(&[kind]).inc_by(bytes);
        }
    }
}

/// Each actor contributes only its own changes to the two shared world gauges.
pub(crate) struct SpaceMetrics<'a> {
    metrics: &'a Metrics,
    world: &'a str,
    counts: (usize, usize),
}

impl SpaceMetrics<'_> {
    pub(crate) fn update(&mut self, counts: (usize, usize)) {
        if self.counts == counts {
            return;
        }
        // Serialize removal of the last label with joins in sibling spaces.
        let _guard = self.metrics.world_update.lock();
        let labels = &[self.world];
        let publishers = self.metrics.publishers.with_label_values(labels);
        let watchers = self.metrics.watchers.with_label_values(labels);
        publishers.add(counts.0 as i64 - self.counts.0 as i64);
        watchers.add(counts.1 as i64 - self.counts.1 as i64);
        self.counts = counts;
        if publishers.get() == 0 {
            let _ = self.metrics.publishers.remove_label_values(labels);
            let _ = self.metrics.watchers.remove_label_values(labels);
        }
    }
}

impl Drop for SpaceMetrics<'_> {
    fn drop(&mut self) {
        self.update((0, 0));
        self.metrics.nb_spaces.dec();
    }
}

pub static METRICS: LazyLock<Metrics> = LazyLock::new(Metrics::new);

/// A retiring actor can overlap its successor while draining. Apply only
/// this actor's contribution and remove a label only when their sum is zero.
pub(crate) struct RoomMetrics<'a> {
    metrics: &'a Metrics,
    room: &'a str,
    clients: usize,
    groups: usize,
    created: u64,
}

impl RoomMetrics<'_> {
    pub(crate) fn update(&mut self, clients: usize, groups: usize, created: u64) {
        if created > self.created {
            self.metrics.counter_groups_per_room.with_label_values(&[self.room]).inc_by(created - self.created);
            self.created = created;
        }
        if (clients, groups) == (self.clients, self.groups) {
            return;
        }
        let _guard = self.metrics.room_update.lock();
        let adjust = |gauge: &IntGaugeVec, delta: i64| {
            if delta == 0 {
                return;
            }
            let value = gauge.with_label_values(&[self.room]);
            value.add(delta);
            if value.get() == 0 {
                let _ = gauge.remove_label_values(&[self.room]);
            }
        };
        let delta = clients as i64 - self.clients as i64;
        self.metrics.nb_sockets.add(delta);
        adjust(&self.metrics.nb_clients_per_room, delta);
        adjust(&self.metrics.nb_groups_per_room, groups as i64 - self.groups as i64);
        self.clients = clients;
        self.groups = groups;
    }
}

impl Drop for RoomMetrics<'_> {
    fn drop(&mut self) {
        self.update(0, 0, self.created);
        self.metrics.nb_rooms.dec();
    }
}

pub fn render() -> (String, String) {
    let encoder = TextEncoder::new();
    let mut buf = Vec::new();
    encoder.encode(&METRICS.registry.gather(), &mut buf).expect("text encoding cannot fail");
    (encoder.format_type().to_owned(), String::from_utf8(buf).expect("prometheus text is utf-8"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use prometheus::proto::MetricType;
    use wa_proto::messages as pb;

    #[test]
    fn registers_all_slice_a_metrics_with_expected_types_and_labels() {
        let metrics = Metrics::new();
        metrics.nb_clients_per_room.with_label_values(&["r"]);
        metrics.counter_groups_per_room.with_label_values(&["r"]);
        metrics.nb_groups_per_room.with_label_values(&["r"]);
        metrics.pusher_sub_messages_total.with_label_values(&["type"]);
        metrics.pusher_sub_message_bytes_total.with_label_values(&["type"]);
        let mut space = metrics.track_space("w");
        space.update((1, 2));
        let families = metrics.registry.gather();
        let expected = [
            ("workadventure_nb_sockets", MetricType::GAUGE, None),
            ("workadventure_nb_clients_per_room", MetricType::GAUGE, Some("room")),
            ("workadventure_counter_groups_per_room", MetricType::COUNTER, Some("room")),
            ("workadventure_nb_groups_per_room", MetricType::GAUGE, Some("room")),
            ("workadventure_nb_spaces", MetricType::GAUGE, None),
            ("workadventure_nb_publishers_per_space", MetricType::GAUGE, Some("world")),
            ("workadventure_nb_watchers_per_world", MetricType::GAUGE, Some("world")),
            ("workadventure_counter_dropped_moves", MetricType::COUNTER, None),
            ("workadventure_pusher_moving_sockets", MetricType::GAUGE, None),
            ("workadventure_pusher_sub_messages_total", MetricType::COUNTER, Some("type")),
            ("workadventure_pusher_sub_messages_bytes_total", MetricType::COUNTER, Some("type")),
        ];

        for (name, metric_type, label_name) in expected {
            let family =
                families.iter().find(|family| family.name() == name).unwrap_or_else(|| panic!("{name} missing"));
            assert_eq!(family.type_(), metric_type, "wrong type for {name}");
            if let Some(label_name) = label_name {
                assert_eq!(family.metric[0].label[0].name(), label_name, "wrong label for {name}");
            }
        }
    }

    #[test]
    fn sibling_spaces_share_world_totals_until_the_last_publisher_leaves() {
        let metrics = Metrics::new();
        let mut a = metrics.track_space("world");
        let mut b = metrics.track_space("world");
        let mut other = metrics.track_space("other");
        other.update((1, 9));
        a.update((1, 2));
        b.update((2, 3));
        b.update((2, 3));
        assert_eq!(metrics.publishers.with_label_values(&["world"]).get(), 3);
        assert_eq!(metrics.watchers.with_label_values(&["world"]).get(), 5);
        drop(a);
        assert_eq!(metrics.publishers.with_label_values(&["world"]).get(), 2);
        assert_eq!(metrics.watchers.with_label_values(&["world"]).get(), 3);
        b.update((0, 0));
        for family in metrics
            .registry
            .gather()
            .iter()
            .filter(|f| f.name().contains("_per_world") || f.name().contains("_per_space"))
        {
            assert_eq!(family.metric.len(), 1);
            assert_eq!(family.metric[0].label[0].value(), "other");
        }
        drop(other);
        assert_eq!(metrics.nb_spaces.get(), 1);
        assert!(
            !metrics
                .registry
                .gather()
                .iter()
                .any(|f| f.name().contains("_per_world") || f.name().contains("_per_space"))
        );
    }

    #[test]
    fn retiring_room_preserves_successor_gauges_and_cumulative_groups() {
        let metrics = Metrics::new();
        let mut first = metrics.track_room("r");
        first.update(5, 2, 3);
        let mut next = metrics.track_room("r");
        next.update(2, 1, 1);
        drop(first);
        assert_eq!(metrics.nb_rooms.get(), 1);
        assert_eq!(metrics.nb_sockets.get(), 2);
        assert_eq!(metrics.nb_clients_per_room.with_label_values(&["r"]).get(), 2);
        assert_eq!(metrics.nb_groups_per_room.with_label_values(&["r"]).get(), 1);
        drop(next);
        assert_eq!(metrics.nb_rooms.get(), 0);
        assert_eq!(metrics.nb_sockets.get(), 0);
        assert_eq!(metrics.counter_groups_per_room.with_label_values(&["r"]).get(), 4);
        assert!(
            !metrics
                .registry
                .gather()
                .iter()
                .any(|f| matches!(f.name(), "workadventure_nb_clients_per_room" | "workadventure_nb_groups_per_room"))
        );
    }

    #[test]
    fn updates_room_move_and_batch_metrics_at_their_boundaries() {
        let metrics = Metrics::new();
        let mut room = metrics.track_room("r");
        room.update(2, 0, 0);
        room.update(1, 0, 0);
        metrics.moving_socket_changed(true);
        metrics.moving_socket_changed(false);
        metrics.move_denied();

        let left =
            crate::wire::sub_entry(pb::sub_message::Message::UserLeftMessage(pb::UserLeftMessage { user_id: 7 }));
        let ping = crate::wire::sub_entry(pb::sub_message::Message::PingMessage(pb::PingMessage {}));
        let encoded_left_len = left.bytes.len() as u64;
        let encoded_ping_len = ping.bytes.len() as u64;
        metrics.record_sub_messages(&[left.clone(), left, ping]);

        let families = metrics.registry.gather();
        let family = |name: &str| families.iter().find(|family| family.name() == name).unwrap();
        let sample = |name: &str, label: Option<(&str, &str)>| {
            family(name)
                .metric
                .iter()
                .find(|metric| {
                    label.is_none_or(|(label_name, value)| {
                        metric.label.iter().any(|label| label.name() == label_name && label.value() == value)
                    })
                })
                .unwrap()
        };

        assert_eq!(sample("workadventure_nb_sockets", None).gauge.value(), 1.0);
        assert_eq!(sample("workadventure_nb_clients_per_room", Some(("room", "r"))).gauge.value(), 1.0);
        assert_eq!(sample("workadventure_pusher_moving_sockets", None).gauge.value(), 0.0);
        assert_eq!(sample("workadventure_counter_dropped_moves", None).counter.value(), 1.0);
        assert_eq!(
            sample("workadventure_pusher_sub_messages_total", Some(("type", "userLeftMessage"))).counter.value(),
            2.0
        );
        assert_eq!(
            sample("workadventure_pusher_sub_messages_bytes_total", Some(("type", "userLeftMessage"))).counter.value(),
            (encoded_left_len * 2) as f64
        );
        assert_eq!(
            sample("workadventure_pusher_sub_messages_bytes_total", Some(("type", "pingMessage"))).counter.value(),
            encoded_ping_len as f64
        );

        room.update(0, 0, 0);
        assert_eq!(metrics.nb_sockets.get(), 0);
        let families = metrics.registry.gather();
        assert!(
            !families.iter().any(|family| family.name() == "workadventure_nb_clients_per_room"),
            "zero room labels must be removed"
        );
    }
}
