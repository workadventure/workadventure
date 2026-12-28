//! Optional installation statistics, separate from per-request observability.
use std::time::Duration;

use reqwest::{Client, StatusCode, Url};
use serde_json::{Value, json};
use tokio::sync::watch;
use wa_server::config::Config;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

fn report(config: &Config) -> Option<(Url, Value)> {
    let setting = |key: &str| config.raw.get(key).map(String::as_str).filter(|s| !s.is_empty());
    if !matches!(setting("ENABLE_TELEMETRY"), Some("true" | "1")) {
        return None;
    }
    let play = setting("PLAY_URL")?;
    let host = Url::parse(play).ok()?;
    if !matches!(host.scheme(), "https" | "http")
        || play.contains("localhost")
        || host
            .host_str()
            .is_some_and(|h| h.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback()))
    {
        return None;
    }
    let target = Url::parse(setting("TELEMETRY_URL").unwrap_or("https://stats.workadventu.re"))
        .and_then(|url| url.join("/api/telemetry"))
        .ok()?;
    if !matches!(target.scheme(), "https" | "http") {
        return None;
    }
    let mut body = json!({"version":option_env!("WA_RELEASE_VERSION").unwrap_or("dev"),"play_url":play});
    for (field, key) in [("admin_url", "ADMIN_API_URL"), ("security_email", "SECURITY_EMAIL")] {
        if let Some(value) = setting(key) {
            body[field] = value.into();
        }
    }
    Some((target, body))
}

pub fn start(config: &Config, mut shutdown: watch::Receiver<bool>) {
    let Some((target, body)) = report(config) else { return };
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
                match http.post(target.clone()).json(&body).send().await {
                    Ok(response) if response.status() == StatusCode::CREATED => {}
                    Ok(response) => tracing::warn!(status = %response.status(), "Installation statistics rejected"),
                    Err(_) => tracing::warn!("Could not deliver installation statistics"),
                }
            }
        };
        tokio::select! {
            _ = shutdown.wait_for(|stopping| *stopping) => {},
            _ = send => {},
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use wa_server::config::Env;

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
            ("http://127.0.0.1", "true"),
            ("http://[::1]", "true"),
        ] {
            assert!(report(&config(play, enabled)).is_none());
        }
        let (url, body) = report(&config("https://play.test", "true")).unwrap();
        assert_eq!(url.as_str(), "https://stats.workadventu.re/api/telemetry");
        assert_eq!(
            body,
            json!({"play_url":"https://play.test","version":option_env!("WA_RELEASE_VERSION").unwrap_or("dev")})
        );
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
        let (stop, shutdown) = watch::channel(false);
        start(&cfg, shutdown);
        let body = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.unwrap().unwrap();
        stop.send_replace(true);
        assert_eq!(
            body,
            json!({"version":option_env!("WA_RELEASE_VERSION").unwrap_or("dev"),"play_url":"https://play.test","admin_url":"https://admin.test","security_email":"ops@example.test"})
        );
    }
}
