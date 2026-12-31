use std::collections::{HashMap, VecDeque};

use serde_json::{Value, json};

use crate::error::ErrorReport;

use super::redact::redact_diagnostic;

#[derive(Clone, Debug)]
pub(super) struct SentryConfig {
    pub(super) envelope_url: reqwest::Url,
    pub(super) service: &'static str,
    pub(super) environment: Option<String>,
    pub(super) release: Option<String>,
}

impl SentryConfig {
    pub(super) fn from_raw(raw: &HashMap<String, String>, key: &str, service: &'static str) -> Option<Self> {
        let value = raw.get(key)?.trim();
        if value.is_empty() {
            return None;
        }
        let Some(envelope_url) = Self::envelope_url(value) else {
            tracing::warn!(service, "Sentry error capture disabled because its configuration is invalid");
            return None;
        };
        Some(Self {
            envelope_url,
            service,
            environment: super::nonempty(raw, "SENTRY_ENVIRONMENT"),
            release: super::nonempty(raw, "SENTRY_RELEASE"),
        })
    }

    fn envelope_url(value: &str) -> Option<reqwest::Url> {
        let mut dsn = reqwest::Url::parse(value).ok()?;
        if !matches!(dsn.scheme(), "http" | "https") || dsn.host_str().is_none() {
            return None;
        }
        let public_key = dsn.username().to_owned();
        if public_key.is_empty() {
            return None;
        }
        let mut segments =
            dsn.path_segments()?.filter(|segment| !segment.is_empty()).map(str::to_owned).collect::<Vec<_>>();
        let project_id = segments.pop()?;
        let prefix = if segments.is_empty() { String::new() } else { format!("/{}/", segments.join("/")) };
        // Older Sentry servers issue `public:secret`. Like the Sentry SDK, send only the public key.
        dsn.set_username("").ok()?;
        dsn.set_password(None).ok()?;
        dsn.set_fragment(None);
        dsn.set_path(&format!("{prefix}api/{project_id}/envelope/"));
        dsn.set_query(None);
        dsn.query_pairs_mut()
            .append_pair("sentry_key", &public_key)
            .append_pair("sentry_version", "7")
            .append_pair("sentry_client", "workadventure-rust/0.1.0");
        Some(dsn)
    }
}

#[derive(Clone, Debug)]
pub struct PostHogConfig {
    api_key: String,
    base_url: reqwest::Url,
    pub(super) capture_mode: CaptureMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CaptureMode {
    V0,
    V1,
}

impl PostHogConfig {
    pub fn from_raw(raw: &HashMap<String, String>) -> Option<Self> {
        let api_key = raw.get("POSTHOG_API_KEY")?.trim();
        if api_key.is_empty() || api_key.starts_with("phx_") {
            return None;
        }
        let mut base_url = parse_http_url(raw.get("POSTHOG_URL")?.trim())?;
        trim_one_trailing_slash(&mut base_url);
        let capture_mode = if raw.get("POSTHOG_CAPTURE_MODE").is_some_and(|mode| mode == "v1") {
            CaptureMode::V1
        } else {
            CaptureMode::V0
        };
        Some(Self { api_key: api_key.to_owned(), base_url, capture_mode })
    }

    pub fn api_key(&self) -> &str {
        &self.api_key
    }

    pub fn capture_url(&self) -> reqwest::Url {
        match self.capture_mode {
            CaptureMode::V0 => append_path(&self.base_url, "/batch/"),
            CaptureMode::V1 => append_path(&self.base_url, "/i/v1/analytics/events"),
        }
    }
}

pub(super) fn posthog_batch(config: &PostHogConfig, batch: Vec<Value>, timestamp: &str) -> Value {
    match config.capture_mode {
        CaptureMode::V0 => json!({ "api_key": config.api_key, "batch": batch, "sent_at": timestamp }),
        CaptureMode::V1 => json!({ "batch": batch, "created_at": timestamp }),
    }
}

pub(super) fn otlp_logs(reports: &VecDeque<ErrorReport>, environment: &str, release: &str) -> Value {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let time_unix_nano = now.as_nanos().min(u64::MAX as u128).to_string();
    let attribute =
        |key: &str, value: &str| json!({ "key": key, "value": { "stringValue": redact_diagnostic(value) } });
    json!({
        "resourceLogs": [{
            "resource": {"attributes": [
                attribute("service.name", "pusher"),
                attribute("deployment.environment", environment),
                attribute("service.version", release),
            ]},
            "scopeLogs": [{
                "scope": {"name": "workadventure-rust"},
                "logRecords": reports.iter().map(|report| json!({
                    "timeUnixNano": time_unix_nano,
                    "severityNumber": 17,
                    "severityText": "ERROR",
                    "body": {"stringValue": redact_diagnostic(&report.message)},
                    "attributes": [
                        attribute("exception.type", &report.kind),
                        attribute("entryPoint", &report.entry_point),
                    ],
                })).collect::<Vec<_>>(),
            }],
        }],
    })
}

#[derive(Clone, Copy, Debug)]
pub enum OtlpSignal {
    Traces,
    Logs,
    Metrics,
}

impl OtlpSignal {
    fn path(self) -> &'static str {
        match self {
            Self::Traces => "traces",
            Self::Logs => "logs",
            Self::Metrics => "metrics",
        }
    }
}

#[derive(Clone)]
pub enum OtlpTarget {
    Custom(reqwest::Url),
    PostHog { base_url: reqwest::Url, api_key: String },
}

impl OtlpTarget {
    pub fn from_raw(raw: &HashMap<String, String>, posthog: Option<&PostHogConfig>) -> Option<Self> {
        if let Some(configured) = raw.get("OTEL_EXPORTER_OTLP_ENDPOINT") {
            let mut endpoint = parse_http_url(configured.trim())?;
            trim_one_trailing_slash(&mut endpoint);
            return Some(Self::Custom(endpoint));
        }
        let posthog = posthog?;
        Some(Self::PostHog { base_url: append_path(&posthog.base_url, "/i"), api_key: posthog.api_key.clone() })
    }

    pub fn endpoint(&self, signal: OtlpSignal) -> reqwest::Url {
        let base = match self {
            Self::Custom(url) => url,
            Self::PostHog { base_url, .. } => base_url,
        };
        append_path(base, &format!("/v1/{}", signal.path()))
    }

    pub(super) fn api_key(&self) -> Option<&str> {
        match self {
            Self::Custom(_) => None,
            Self::PostHog { api_key, .. } => Some(api_key),
        }
    }
}

fn parse_http_url(raw: &str) -> Option<reqwest::Url> {
    let url = reqwest::Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    Some(url)
}

fn trim_one_trailing_slash(url: &mut reqwest::Url) {
    if url.path().ends_with('/') && url.path() != "/" {
        let mut path = url.path().to_owned();
        path.pop();
        url.set_path(&path);
    }
}

fn append_path(base: &reqwest::Url, suffix: &str) -> reqwest::Url {
    let mut url = base.clone();
    let path = url.path().trim_end_matches('/');
    url.set_path(&format!("{path}{suffix}"));
    url
}

#[cfg(test)]
mod tests {
    use super::{OtlpSignal, OtlpTarget, PostHogConfig, posthog_batch};
    use serde_json::json;
    use std::collections::HashMap;

    fn raw(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect()
    }

    #[test]
    fn posthog_configuration_requires_a_valid_key_and_http_url() {
        let missing_key = raw(&[("POSTHOG_URL", "https://eu.i.posthog.com")]);
        assert!(PostHogConfig::from_raw(&missing_key).is_none());

        let unsupported_key =
            raw(&[("POSTHOG_API_KEY", "phx_project_key"), ("POSTHOG_URL", "https://eu.i.posthog.com")]);
        assert!(PostHogConfig::from_raw(&unsupported_key).is_none());

        let invalid_url = raw(&[
            ("POSTHOG_API_KEY", "phc_project_key"),
            ("POSTHOG_URL", "https://user:password@eu.i.posthog.com/path?token=secret"),
        ]);
        assert!(PostHogConfig::from_raw(&invalid_url).is_none());

        let valid = raw(&[
            ("POSTHOG_API_KEY", "phc_project_key"),
            ("POSTHOG_URL", "https://eu.i.posthog.com/"),
            ("POSTHOG_CAPTURE_MODE", "v1"),
        ]);
        let config = PostHogConfig::from_raw(&valid).expect("valid PostHog config");
        assert_eq!(config.api_key(), "phc_project_key");
        assert_eq!(config.capture_url().as_str(), "https://eu.i.posthog.com/i/v1/analytics/events");
    }

    #[test]
    fn invalid_posthog_capture_mode_uses_v0() {
        let valid = raw(&[
            ("POSTHOG_API_KEY", "phc_project_key"),
            ("POSTHOG_URL", "https://eu.i.posthog.com"),
            ("POSTHOG_CAPTURE_MODE", "unexpected"),
        ]);
        let config = PostHogConfig::from_raw(&valid).expect("valid PostHog config");
        assert_eq!(config.capture_url().as_str(), "https://eu.i.posthog.com/batch/");
    }

    #[test]
    fn capture_modes_use_their_distinct_batch_timestamp_fields() {
        let v0 = PostHogConfig::from_raw(&raw(&[
            ("POSTHOG_API_KEY", "phc_project_key"),
            ("POSTHOG_URL", "https://eu.i.posthog.com"),
        ]))
        .unwrap();
        let v0_body = posthog_batch(&v0, vec![json!({"event": "$exception"})], "sent-time");
        assert_eq!(v0_body["sent_at"], "sent-time");
        assert!(v0_body.get("created_at").is_none());
        assert_eq!(v0_body.as_object().unwrap().len(), 3);

        let v1 = PostHogConfig::from_raw(&raw(&[
            ("POSTHOG_API_KEY", "phc_project_key"),
            ("POSTHOG_URL", "https://eu.i.posthog.com"),
            ("POSTHOG_CAPTURE_MODE", "v1"),
        ]))
        .unwrap();
        let v1_body = posthog_batch(&v1, vec![json!({"event": "$exception"})], "created-time");
        assert_eq!(v1_body["created_at"], "created-time");
        assert!(v1_body.get("sent_at").is_none());
        assert!(v1_body.get("api_key").is_none());
        assert_eq!(v1_body.as_object().unwrap().len(), 2);
    }

    #[test]
    fn custom_otlp_target_never_contains_the_posthog_api_key() {
        let vars = raw(&[
            ("POSTHOG_API_KEY", "phc_do_not_forward_this"),
            ("POSTHOG_URL", "https://eu.i.posthog.com/"),
            ("OTEL_EXPORTER_OTLP_ENDPOINT", "https://collector.example/v1/"),
        ]);
        let posthog = PostHogConfig::from_raw(&vars);
        let target = OtlpTarget::from_raw(&vars, posthog.as_ref()).expect("custom OTLP target");
        assert_eq!(target.endpoint(OtlpSignal::Traces).as_str(), "https://collector.example/v1/v1/traces");
        assert!(!target.endpoint(OtlpSignal::Traces).as_str().contains("phc_do_not_forward_this"));
    }

    #[test]
    fn posthog_otlp_fallback_uses_the_i_prefix() {
        let vars = raw(&[("POSTHOG_API_KEY", "phc_project_key"), ("POSTHOG_URL", "https://eu.i.posthog.com/")]);
        let posthog = PostHogConfig::from_raw(&vars);
        let target = OtlpTarget::from_raw(&vars, posthog.as_ref()).expect("PostHog OTLP fallback");
        assert_eq!(target.endpoint(OtlpSignal::Traces).as_str(), "https://eu.i.posthog.com/i/v1/traces");
        assert_eq!(target.endpoint(OtlpSignal::Logs).as_str(), "https://eu.i.posthog.com/i/v1/logs");
        assert_eq!(target.endpoint(OtlpSignal::Metrics).as_str(), "https://eu.i.posthog.com/i/v1/metrics");
    }
}
