//! Optional installation statistics, separate from per-request observability.
use std::sync::Arc;
use std::time::Duration;

use crate::{AppState, config::Config, error::ErrorReport, observability::Observability};
use reqwest::{Client, StatusCode, Url};
use serde_json::{Value, json};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

fn http_endpoint(value: &str) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    (matches!(url.scheme(), "https" | "http") && url.username().is_empty() && url.password().is_none()).then_some(url)
}

fn report(config: &Config) -> Option<(Url, Value)> {
    let setting = |key: &str| config.raw.get(key).map(String::as_str).filter(|s| !s.is_empty());
    if !matches!(setting("ENABLE_TELEMETRY"), Some("true" | "1")) {
        return None;
    }
    let play = setting("PLAY_URL")?;
    let url = http_endpoint(play)?;
    let host = url.host_str()?.trim_end_matches('.');
    if play.contains("localhost")
        || host == "localhost"
        || host.ends_with(".localhost")
        || host.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok_and(|ip| ip.to_canonical().is_loopback())
    {
        return None;
    }
    // An explicit empty override must never redirect a private deployment to the default collector.
    let destination = config.raw.get("TELEMETRY_URL").map_or("https://stats.workadventu.re", String::as_str);
    let target = http_endpoint(destination)?.join("/api/telemetry").ok()?;
    let mut body = json!({"version":option_env!("WA_RELEASE_VERSION").unwrap_or("dev"),"play_url":play});
    for (field, key) in [("admin_url", "ADMIN_API_URL"), ("security_email", "SECURITY_EMAIL")] {
        if let Some(value) = setting(key) {
            body[field] = value.into();
        }
    }
    Some((target, body))
}

async fn deliver(http: &Client, target: &Url, body: &Value, observability: &Arc<Observability>) {
    let message = match http.post(target.clone()).json(body).send().await {
        Ok(response) if response.status() == StatusCode::CREATED => return,
        Ok(response) => format!("Installation statistics rejected with HTTP {}", response.status().as_u16()),
        Err(_) => "Could not deliver installation statistics".into(),
    };
    tracing::warn!("{message}");
    observability.capture_back_error(ErrorReport::new("InstallationStatisticsError", message, "back.telemetry"));
}

impl AppState {
    pub fn start_installation_statistics(&self) {
        let Some((target, body)) = report(&self.config) else { return };
        let observability = self.observability.clone();
        let mut shutdown = self.shutdown.subscribe();
        tokio::spawn(async move {
            let Ok(http) =
                Client::builder().redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(10)).build()
            else {
                tracing::warn!("Could not initialize installation statistics");
                return;
            };
            let mut daily = tokio::time::interval(DAY);
            daily.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let send = async {
                loop {
                    daily.tick().await;
                    deliver(&http, &target, &body, &observability).await;
                }
            };
            tokio::select! {
                _ = shutdown.wait_for(|stopping| *stopping) => {},
                _ = send => {},
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Env;

    fn config(play: &str, enabled: &str) -> Config {
        Config::load(Env::new(
            [("SECRET_KEY", "test"), ("PLAY_URL", play), ("ENABLE_TELEMETRY", enabled)]
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        ))
        .unwrap()
    }

    #[test]
    fn installation_statistics_require_consent_and_a_public_play_url() {
        for (play, enabled) in [
            ("https://play.test", ""),
            ("https://play.test", "false"),
            ("http://localhost:3000", "true"),
            ("http://LOCALHOST:3000", "true"),
            ("http://127.0.0.1", "true"),
            ("http://[::1]", "true"),
            ("http://[::ffff:127.0.0.1]", "true"),
            ("http://DEV.LOCALHOST.", "true"),
        ] {
            assert!(report(&config(play, enabled)).is_none());
        }
        let mut cfg = config("https://play.test", "true");
        let (url, body) = report(&cfg).unwrap();
        cfg.raw.insert("PLAY_URL".into(), "https://user:private@play.test".into());
        assert!(report(&cfg).is_none());
        assert_eq!(url.as_str(), "https://stats.workadventu.re/api/telemetry");
        assert_eq!(
            body,
            json!({"play_url":"https://play.test","version":option_env!("WA_RELEASE_VERSION").unwrap_or("dev")})
        );
    }

    #[test]
    fn invalid_collector_overrides_do_not_send_to_the_default_host() {
        let mut cfg = config("https://play.test", "true");
        for target in ["", "not a URL", "ftp://stats.test", "https://user:private@stats.test"] {
            cfg.raw.insert("TELEMETRY_URL".into(), target.into());
            assert!(report(&cfg).is_none());
        }
    }

    #[tokio::test]
    async fn rejected_statistics_report_only_the_status_to_backend_sentry() {
        use axum::routing::post;
        let (sent, mut received) = tokio::sync::mpsc::unbounded_channel();
        let app = axum::Router::new()
            .route("/private-collector", post(|| async { (StatusCode::OK, "private-response") }))
            .route("/created", post(|| async { StatusCode::CREATED }))
            .route(
                "/api/73/envelope/",
                post(move |body: String| async move {
                    sent.send(body).unwrap();
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let mut cfg = config("https://play.test", "true");
        cfg.raw.insert("SENTRY_DSN".into(), format!("http://test@{addr}/73"));
        cfg.raw.insert("SECURITY_EMAIL".into(), "ops@example.test".into());
        let (_, body) = report(&cfg).unwrap();
        let state = AppState::new(cfg);
        for path in ["created", "private-collector"] {
            let target = Url::parse(&format!("http://{addr}/{path}")).unwrap();
            deliver(&state.http, &target, &body, &state.observability).await;
        }
        state.observability.flush().await;
        let envelope = received.try_recv().unwrap();
        assert!(received.try_recv().is_err());
        let event: Value = serde_json::from_str(envelope.lines().nth(2).unwrap()).unwrap();
        assert_eq!(event["tags"]["service"], "back");
        assert_eq!(event["tags"]["entryPoint"], "back.telemetry");
        assert_eq!(event["message"]["formatted"], "Installation statistics rejected with HTTP 200");
        for private in ["private-response", "play.test", "ops@example.test", "private-collector"] {
            assert!(!envelope.contains(private));
        }
    }

    #[tokio::test]
    async fn installation_statistics_post_only_configured_fields_at_startup() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let app = axum::Router::new().route(
            "/api/telemetry",
            axum::routing::post(move |axum::Json(body): axum::Json<Value>| async move {
                tx.send(body).await.unwrap();
                StatusCode::CREATED
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut cfg = config("https://play.test", "true");
        cfg.raw.insert("TELEMETRY_URL".into(), format!("http://{}/base", listener.local_addr().unwrap()));
        cfg.raw.insert("ADMIN_API_URL".into(), "https://admin.test".into());
        cfg.raw.insert("SECURITY_EMAIL".into(), "ops@example.test".into());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let state = AppState::new(cfg);
        state.start_installation_statistics();
        let body = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.unwrap().unwrap();
        state.shutdown.send_replace(true);
        assert_eq!(
            body,
            json!({"version":option_env!("WA_RELEASE_VERSION").unwrap_or("dev"),"play_url":"https://play.test","admin_url":"https://admin.test","security_email":"ops@example.test"})
        );
    }
}
