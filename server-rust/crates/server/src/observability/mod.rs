use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::sync::watch;
use uuid::Uuid;

use crate::AppState;
use crate::error::ErrorReport;

mod redact;
mod sanitize;
mod sinks;
mod transactions;
pub(crate) use transactions::MapTransaction;

pub use sanitize::sanitize_posthog_exception;
pub use sinks::{OtlpSignal, OtlpTarget, PostHogConfig};

use sinks::{CaptureMode, SentryConfig, otlp_logs, posthog_batch};

const MAX_PENDING_REPORTS: usize = 100;
const FLUSH_AT: usize = 20;

enum Service {
    Pusher,
    Back,
    MapStorage,
}

#[derive(Clone, Copy)]
enum Batch {
    Errors,
    Transactions,
}

struct QueueState {
    pending: VecDeque<(Service, ErrorReport)>,
    map_transactions: Vec<Value>,
    seen: HashSet<Uuid>,
    seen_order: VecDeque<Uuid>,
    dropped: u64,
    error_flusher: Option<tokio::task::JoinHandle<()>>,
    transaction_flusher: Option<tokio::task::JoinHandle<()>>,
}

impl QueueState {
    fn ready(&self, batch: Batch) -> bool {
        match batch {
            Batch::Errors => self.pending.len() >= FLUSH_AT,
            Batch::Transactions => self.map_transactions.len() >= FLUSH_AT,
        }
    }

    fn flusher(&mut self, batch: Batch) -> &mut Option<tokio::task::JoinHandle<()>> {
        match batch {
            Batch::Errors => &mut self.error_flusher,
            Batch::Transactions => &mut self.transaction_flusher,
        }
    }
}

#[derive(Clone, Copy)]
struct IntentionalRefusal;

/// Marks a 5xx that the server chose to answer, so `capture_errors` does not report it as a fault.
pub(crate) fn intentional_refusal(response: impl axum::response::IntoResponse) -> axum::response::Response {
    let mut response = response.into_response();
    response.extensions_mut().insert(IntentionalRefusal);
    response
}

pub struct Observability {
    posthog: Option<PostHogConfig>,
    sentry: Option<SentryConfig>,
    back_sentry: Option<SentryConfig>,
    map_sentry: Option<SentryConfig>,
    pub(crate) map_trace_rate: f64,
    pub otlp: Option<OtlpTarget>,
    http: reqwest::Client,
    environment: String,
    release: String,
    pub enabled: bool,
    pub sample_rate: f64,
    queue: Mutex<QueueState>,
    error_flush_lock: tokio::sync::Mutex<()>,
    transaction_flush_lock: tokio::sync::Mutex<()>,
}

impl Observability {
    pub fn new(raw: &HashMap<String, String>, http: reqwest::Client) -> Self {
        let posthog = PostHogConfig::from_raw(raw);
        if (raw.contains_key("POSTHOG_API_KEY") || raw.contains_key("POSTHOG_URL")) && posthog.is_none() {
            tracing::warn!("PostHog exception capture disabled because its configuration is invalid");
        }
        let sentry = SentryConfig::from_raw(raw, "SENTRY_DSN_PUSHER", "pusher");
        let map_sentry = SentryConfig::from_raw(raw, "SENTRY_DSN", "map-storage");
        let map_trace_rate = crate::config::sentry_traces_sample_rate(raw);
        let otlp = OtlpTarget::from_raw(raw, posthog.as_ref());
        if raw.contains_key("OTEL_EXPORTER_OTLP_ENDPOINT") && otlp.is_none() {
            tracing::warn!("OTLP export target disabled because its configuration is invalid");
        }
        let environment = nonempty(raw, "OBSERVABILITY_ENVIRONMENT")
            .or_else(|| nonempty(raw, "NODE_ENV"))
            .unwrap_or_else(|| "development".into());
        let release = nonempty(raw, "OBSERVABILITY_RELEASE").unwrap_or_else(|| "unknown".into());
        let configured_sample_rate = nonempty(raw, "OBSERVABILITY_SAMPLE_RATE");
        let parsed_sample_rate = configured_sample_rate.as_deref().map(crate::config::js_number).unwrap_or(0.1);
        let valid_sample_rate = parsed_sample_rate.is_finite() && (0.0..=1.0).contains(&parsed_sample_rate);
        if configured_sample_rate.is_some() && !valid_sample_rate {
            tracing::warn!("observability telemetry disabled because its sample rate is invalid");
        }
        let sample_rate = if valid_sample_rate { parsed_sample_rate } else { 0.1 };
        let enabled = raw.get("OBSERVABILITY_ENABLED").is_some_and(|value| value == "true") && valid_sample_rate;
        Self {
            posthog,
            sentry,
            // The back and map-storage services share SENTRY_DSN but have different service tags.
            back_sentry: map_sentry.clone().map(|config| SentryConfig { service: "back", ..config }),
            map_sentry,
            map_trace_rate,
            otlp,
            http,
            environment,
            release,
            enabled,
            sample_rate,
            queue: Mutex::new(QueueState {
                pending: VecDeque::new(),
                map_transactions: Vec::new(),
                seen: HashSet::new(),
                seen_order: VecDeque::new(),
                dropped: 0,
                error_flusher: None,
                transaction_flusher: None,
            }),
            error_flush_lock: tokio::sync::Mutex::new(()),
            transaction_flush_lock: tokio::sync::Mutex::new(()),
        }
    }

    pub fn capture(self: &Arc<Self>, report: ErrorReport) {
        if self.posthog.is_none() && self.sentry.is_none() && !(self.enabled && self.otlp.is_some()) {
            return;
        }
        self.enqueue(Service::Pusher, report);
    }

    pub(crate) fn capture_back_error(self: &Arc<Self>, report: ErrorReport) {
        if self.back_sentry.is_some() {
            self.enqueue(Service::Back, report);
        }
    }

    pub(crate) fn captures_map_errors(&self) -> bool {
        self.map_sentry.is_some()
    }

    pub(crate) fn capture_map_error(self: &Arc<Self>, report: ErrorReport) {
        if self.captures_map_errors() {
            self.enqueue(Service::MapStorage, report);
        }
    }

    pub(crate) fn capture_map_transaction(self: &Arc<Self>, event: Value) {
        let mut queue = self.queue.lock();
        // A burst of sampled requests must never evict error reports.
        if queue.map_transactions.len() == MAX_PENDING_REPORTS {
            queue.dropped = queue.dropped.saturating_add(1);
            return;
        }
        queue.map_transactions.push(event);
        self.schedule_flush(&mut queue, Batch::Transactions);
    }

    fn enqueue(self: &Arc<Self>, service: Service, report: ErrorReport) {
        let mut queue = self.queue.lock();
        if !queue.seen.insert(report.id()) {
            return;
        }
        queue.seen_order.push_back(report.id());
        if queue.seen_order.len() > 4096
            && let Some(expired) = queue.seen_order.pop_front()
        {
            queue.seen.remove(&expired);
        }
        if queue.pending.len() == MAX_PENDING_REPORTS {
            queue.pending.pop_front();
            queue.dropped = queue.dropped.saturating_add(1);
        }
        queue.pending.push_back((service, report));
        self.schedule_flush(&mut queue, Batch::Errors);
    }

    fn schedule_flush(self: &Arc<Self>, queue: &mut QueueState, batch: Batch) {
        if queue.ready(batch)
            && queue.flusher(batch).is_none()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let observability = Arc::clone(self);
            *queue.flusher(batch) = Some(runtime.spawn(async move { observability.flush_backlog(batch).await }));
        }
    }

    async fn flush_backlog(self: Arc<Self>, batch: Batch) {
        loop {
            self.flush_batch(batch).await;
            let mut queue = self.queue.lock();
            if queue.ready(batch) {
                continue;
            }
            *queue.flusher(batch) = None;
            break;
        }
    }

    pub async fn cancel_backlog_flush(&self) {
        let flushers = {
            let mut queue = self.queue.lock();
            [queue.error_flusher.take(), queue.transaction_flusher.take()]
        };
        for backlog_flusher in flushers.into_iter().flatten() {
            backlog_flusher.abort();
            if let Err(error) = backlog_flusher.await
                && !error.is_cancelled()
            {
                tracing::warn!(%error, "telemetry backlog flusher failed while stopping");
            }
        }
    }

    pub fn spawn(self: Arc<Self>, shutdown: watch::Receiver<bool>) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            tokio::join!(
                self.run_timer(Batch::Errors, shutdown.clone()),
                self.run_timer(Batch::Transactions, shutdown)
            );
        })
    }

    async fn run_timer(&self, batch: Batch, mut shutdown: watch::Receiver<bool>) {
        let interval = Duration::from_secs(10);
        let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + interval, interval);
        loop {
            tokio::select! {
                _ = ticker.tick() => self.flush_batch(batch).await,
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        self.flush_batch(batch).await;
                        break;
                    }
                }
            }
        }
    }

    pub async fn flush(&self) {
        tokio::join!(self.flush_errors(), self.flush_transactions());
    }

    async fn flush_batch(&self, batch: Batch) {
        match batch {
            Batch::Errors => self.flush_errors().await,
            Batch::Transactions => self.flush_transactions().await,
        }
    }

    async fn flush_errors(&self) {
        let _single_flight = self.error_flush_lock.lock().await;
        let (reports, dropped) = {
            let mut queue = self.queue.lock();
            let reports = std::mem::take(&mut queue.pending);
            (reports, std::mem::take(&mut queue.dropped))
        };
        if dropped > 0 {
            tracing::warn!(dropped, "telemetry reports were dropped after reaching the queue limit");
        }
        let mut pusher = VecDeque::new();
        let mut back = VecDeque::new();
        let mut maps = VecDeque::new();
        for (service, report) in reports {
            match service {
                Service::Pusher => pusher.push_back(report),
                Service::Back => back.push_back(report),
                Service::MapStorage => maps.push_back(report),
            }
        }
        tokio::join!(
            self.flush_pusher(pusher),
            self.flush_sentry(self.back_sentry.as_ref(), &back),
            self.flush_sentry(self.map_sentry.as_ref(), &maps)
        );
    }

    async fn flush_transactions(&self) {
        use futures_util::StreamExt;
        let Some(sentry) = &self.map_sentry else { return };
        let _single_flight = self.transaction_flush_lock.lock().await;
        let transactions = std::mem::take(&mut self.queue.lock().map_transactions);
        futures_util::stream::iter(transactions)
            .for_each_concurrent(8, |event| self.send_envelope(sentry, "transaction", event))
            .await;
    }

    async fn flush_pusher(&self, reports: VecDeque<ErrorReport>) {
        if reports.is_empty() {
            return;
        }
        if let Some(config) = &self.posthog {
            let events = reports.iter().map(|report| self.posthog_event(report)).collect::<Vec<_>>();
            let body = posthog_batch(config, events, &crate::clock::iso_now());
            let mut request = self.http.post(config.capture_url()).timeout(Duration::from_secs(3)).json(&body);
            if config.capture_mode == CaptureMode::V1 {
                request = request.bearer_auth(config.api_key());
            }
            let result = request.send().await;
            match result {
                Ok(response) if response.status().is_success() => {}
                Ok(response) => tracing::warn!(status = response.status().as_u16(), "PostHog exception capture failed"),
                Err(error) => tracing::warn!(%error, "PostHog exception capture failed"),
            }
        }
        self.flush_sentry(self.sentry.as_ref(), &reports).await;
        if self.enabled
            && let Some(target) = &self.otlp
        {
            self.send_otlp(target, &reports).await;
        }
    }

    fn posthog_event(&self, report: &ErrorReport) -> Value {
        let event = json!({
            "distinct_id": Uuid::new_v4().to_string(),
            "event": "$exception",
            "timestamp": crate::clock::iso_now(),
            "uuid": Uuid::now_v7().to_string(),
            "properties": {
                "$exception_level": "error",
                "$process_person_profile": false,
                "service": "pusher",
                "environment": self.environment,
                "release": self.release,
                "entryPoint": report.entry_point,
                "$exception_list": [{
                    "type": report.kind,
                    "value": report.message,
                    "mechanism": {"type": "generic", "handled": true}
                }]
            }
        });
        let mut event = sanitize_posthog_exception(&event);
        if let Some(properties) = event.get_mut("properties").and_then(Value::as_object_mut) {
            properties.insert("$lib".into(), Value::String("posthog-node".into()));
            properties.insert("$lib_version".into(), Value::String("5.70.0".into()));
            properties.insert("$geoip_disable".into(), Value::Bool(true));
        }
        event
    }

    async fn flush_sentry(&self, sentry: Option<&SentryConfig>, reports: &VecDeque<ErrorReport>) {
        let Some(sentry) = sentry else { return };
        for report in reports {
            self.send_sentry(sentry, report).await;
        }
    }

    async fn send_sentry(&self, sentry: &SentryConfig, report: &ErrorReport) {
        let event_id = Uuid::new_v4().simple().to_string();
        let timestamp = crate::clock::iso_now();
        let kind = redact::redact_diagnostic(&report.kind);
        let message = redact::redact_diagnostic(&report.message);
        let event = json!({
            "event_id": event_id,
            "timestamp": timestamp,
            "platform": "rust",
            "level": "error",
            "logger": "workadventure",
            "message": {"formatted": message},
            "exception": {"values": [{"type": kind, "value": message, "mechanism": {"type": "generic", "handled": true}}]},
            "tags": {"service": sentry.service, "entryPoint": report.entry_point}
        });
        self.send_envelope(sentry, "event", event).await;
    }

    async fn send_envelope(&self, sentry: &SentryConfig, kind: &str, mut event: Value) {
        if let Some(environment) = &sentry.environment {
            event["environment"] = environment.as_str().into();
        }
        if let Some(release) = &sentry.release {
            event["release"] = release.as_str().into();
        }
        let header = json!({"event_id":event["event_id"], "sent_at":crate::clock::iso_now()});
        let event = match serde_json::to_vec(&event) {
            Ok(event) => event,
            Err(error) => {
                tracing::warn!(%error, "Sentry event serialization failed");
                return;
            }
        };
        let item = json!({"type":kind,"content_type":"application/json","length":event.len()});
        let mut envelope = format!("{header}\n{item}\n").into_bytes();
        envelope.extend_from_slice(&event);
        let result = self
            .http
            .post(sentry.envelope_url.clone())
            .timeout(Duration::from_secs(3))
            .header("Content-Type", "application/x-sentry-envelope")
            .body(envelope)
            .send()
            .await;
        match result {
            Ok(response) if response.status().is_success() => {}
            Ok(response) => tracing::warn!(status = response.status().as_u16(), "Sentry error capture failed"),
            Err(error) => tracing::warn!(error = %error.without_url(), "Sentry error capture failed"),
        }
    }

    async fn send_otlp(&self, target: &OtlpTarget, reports: &VecDeque<ErrorReport>) {
        let body = otlp_logs(reports, &self.environment, &self.release);
        let mut request = self.http.post(target.endpoint(OtlpSignal::Logs)).timeout(Duration::from_secs(3)).json(&body);
        if let Some(api_key) = target.api_key() {
            request = request.bearer_auth(api_key);
        }
        match request.send().await {
            Ok(response) if response.status().is_success() => {}
            Ok(response) => tracing::warn!(status = response.status().as_u16(), "OTLP log export failed"),
            Err(error) => tracing::warn!(%error, "OTLP log export failed"),
        }
    }
}

pub async fn capture_errors(
    axum::extract::State(state): axum::extract::State<AppState>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let mut response = next.run(request).await;
    if response.extensions_mut().remove::<IntentionalRefusal>().is_none() {
        let report = response.extensions_mut().remove::<ErrorReport>().or_else(|| {
            response.status().is_server_error().then(|| {
                ErrorReport::new("HttpError", format!("HTTP {} response", response.status().as_u16()), "pusher.error")
            })
        });
        if let Some(report) = report {
            state.observability.capture(report);
        }
    }
    response
}

pub fn install_panic_hook(observability: Arc<Observability>) {
    static INSTALLED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    INSTALLED.get_or_init(|| {
        let previous = std::panic::take_hook();
        let observability = Arc::downgrade(&observability);
        std::panic::set_hook(Box::new(move |info| {
            if let Some(observability) = observability.upgrade() {
                observability.capture(ErrorReport::panic(info));
            }
            previous(info);
        }));
    });
}

fn nonempty(raw: &HashMap<String, String>, name: &str) -> Option<String> {
    raw.get(name).filter(|value| !value.is_empty()).cloned()
}

#[cfg(test)]
mod tests {
    use super::Observability;
    use std::collections::HashMap;

    fn raw(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect()
    }

    #[test]
    fn page_and_map_storage_use_the_same_sentry_sampling_rate() {
        use crate::config::{Config, Env};

        for (value, expected) in [
            ("", 0.1),
            (" 0.25 ", 0.25),
            ("0x1", 1.0),
            ("   ", 0.0),
            ("1e-2", 0.01),
            ("invalid", 0.0),
            ("NaN", 0.0),
            ("Infinity", 0.0),
            ("-1", 0.0),
            ("2", 0.0),
        ] {
            let vars = raw(&[("SECRET_KEY", "test"), ("SENTRY_TRACES_SAMPLE_RATE", value)]);
            let telemetry = Observability::new(&vars, reqwest::Client::new());
            let config = Config::load(Env::new(vars)).unwrap();
            assert_eq!(telemetry.map_trace_rate, expected, "{value}");
            assert_eq!(
                crate::front::front_env(&config)["SENTRY_TRACES_SAMPLE_RATE"].as_f64(),
                Some(expected),
                "{value}"
            );
        }
    }

    #[test]
    fn sampled_map_traffic_cannot_evict_errors() {
        let config = raw(&[("SENTRY_DSN", "http://maps@localhost/73")]);
        let telemetry = std::sync::Arc::new(Observability::new(&config, reqwest::Client::new()));
        assert_eq!(telemetry.map_trace_rate, 0.1);
        telemetry.capture_map_error(super::ErrorReport::new("HttpError", "HTTP 500 response", "map-storage.http"));
        for _ in 0..=super::MAX_PENDING_REPORTS {
            telemetry.capture_map_transaction(serde_json::json!({}));
        }
        let queue = telemetry.queue.lock();
        assert_eq!(queue.pending.len(), 1);
        assert_eq!(queue.map_transactions.len(), super::MAX_PENDING_REPORTS);
        assert_eq!(queue.dropped, 1);
    }

    #[tokio::test]
    async fn slow_transactions_do_not_hold_up_new_error_reports() {
        use axum::{Router, routing::post};
        use std::sync::Arc;
        use std::time::Duration;
        use tokio::sync::Notify;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let reported = Arc::new(Notify::new());
        let sink = Router::new().route(
            "/api/73/envelope/",
            post({
                let (started, release, reported) = (started.clone(), release.clone(), reported.clone());
                move |body: String| {
                    let (started, release, reported) = (started.clone(), release.clone(), reported.clone());
                    async move {
                        let item: serde_json::Value = serde_json::from_str(body.lines().nth(1).unwrap()).unwrap();
                        match item["type"].as_str().unwrap() {
                            "transaction" => {
                                started.notify_one();
                                release.notified().await;
                            }
                            "event" => reported.notify_one(),
                            _ => unreachable!(),
                        }
                    }
                }
            }),
        );
        tokio::spawn(async move { axum::serve(listener, sink).await.unwrap() });
        let config = raw(&[("SENTRY_DSN", &format!("http://maps@{address}/73"))]);
        let telemetry = Arc::new(Observability::new(&config, reqwest::Client::new()));
        telemetry.capture_map_transaction(serde_json::json!({"event_id":uuid::Uuid::new_v4().simple().to_string()}));
        let flushing = telemetry.clone();
        let first = tokio::spawn(async move { flushing.flush().await });
        tokio::time::timeout(Duration::from_secs(2), started.notified()).await.unwrap();
        telemetry.capture_map_error(super::ErrorReport::new("HttpError", "HTTP 500 response", "map-storage.http"));
        let second = tokio::spawn(async move { telemetry.flush().await });
        let delivered = tokio::time::timeout(Duration::from_secs(1), reported.notified()).await;
        release.notify_one();
        first.await.unwrap();
        second.await.unwrap();
        delivered.expect("errors must reach Sentry before the slow transaction returns");
    }

    #[test]
    fn observability_flags_and_invalid_sample_rate_follow_nonfatal_defaults() {
        let disabled = Observability::new(
            &raw(&[("OBSERVABILITY_ENABLED", "True"), ("OBSERVABILITY_SAMPLE_RATE", "1.5")]),
            reqwest::Client::new(),
        );
        assert!(!disabled.enabled);
        assert_eq!(disabled.sample_rate, 0.1);

        let enabled = Observability::new(
            &raw(&[("OBSERVABILITY_ENABLED", "true"), ("OBSERVABILITY_SAMPLE_RATE", "0.75")]),
            reqwest::Client::new(),
        );
        assert!(enabled.enabled);
        assert_eq!(enabled.sample_rate, 0.75);

        let invalid_rate = Observability::new(
            &raw(&[("OBSERVABILITY_ENABLED", "true"), ("OBSERVABILITY_SAMPLE_RATE", "1.5")]),
            reqwest::Client::new(),
        );
        assert!(!invalid_rate.enabled);
        assert_eq!(invalid_rate.sample_rate, 0.1);

        let whitespace = Observability::new(
            &raw(&[("OBSERVABILITY_ENABLED", "true"), ("OBSERVABILITY_SAMPLE_RATE", " ")]),
            reqwest::Client::new(),
        );
        assert!(whitespace.enabled);
        assert_eq!(whitespace.sample_rate, 0.0);
    }
}
