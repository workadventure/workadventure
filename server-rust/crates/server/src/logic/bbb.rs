//! BigBlueButton's create and join calls, in bigbluebutton-js parameter order.

use std::time::Duration;

use hmac::{Hmac, KeyInit, Mac};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use sha1::{Digest, Sha1};
use sha2::Sha256;
use wa_proto::messages::{JoinBbbMeetingAnswer, JoinBbbMeetingQuery};

use super::meetings::Settings;
use crate::AppState;

fn password(secret: &str, role: &str, meeting_id: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length");
    mac.update(format!("{role}-{meeting_id}").as_bytes());
    mac.finalize().into_bytes()[..25].iter().map(|byte| format!("{byte:02x}")).collect()
}

fn api_url(settings: &Settings<'_>, action: &str, params: &[(&str, &str)]) -> String {
    // Node querystring uses %20 for spaces. Escape apostrophes before signing because HTTP URLs encode them.
    const ESCAPE: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'!')
        .remove(b'~')
        .remove(b'*')
        .remove(b'(')
        .remove(b')');
    let query = params
        .iter()
        .map(|(key, value)| format!("{key}={}", utf8_percent_encode(value, ESCAPE)))
        .collect::<Vec<_>>()
        .join("&");
    let mut hash = Sha1::new();
    hash.update(action);
    hash.update(&query);
    hash.update(settings.secret);
    let checksum: String = hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{}/api/{action}?{query}&checksum={checksum}", settings.url.trim_end_matches('/'))
}

// A failed create can still return HTTP 200. Only the provider's status belongs in this decision.
fn create_succeeded(body: &[u8]) -> bool {
    let Ok(xml) = std::str::from_utf8(body) else { return false };
    let Ok(doc) = roxmltree::Document::parse(xml) else { return false };
    let root = doc.root_element();
    let mut codes = root.children().filter(|node| node.has_tag_name("returncode"));
    let Some(code) = codes.next() else { return false };
    root.has_tag_name("response")
        && codes.next().is_none()
        && code.children().count() == 1
        && code.text().map(str::trim) == Some("SUCCESS")
}

async fn check_creation(mut response: reqwest::Response) -> Result<(), &'static str> {
    const FAILED: &str = "Unable to create BigBlueButton meeting";
    const MAX_BYTES: usize = 256 * 1024;
    if !response.status().is_success() {
        return Err(FAILED);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| FAILED)? {
        if chunk.len() > MAX_BYTES - body.len() {
            return Err(FAILED);
        }
        body.extend_from_slice(&chunk);
    }
    create_succeeded(&body).then_some(()).ok_or(FAILED)
}

pub(super) async fn join(
    app: &AppState,
    settings: &Settings<'_>,
    query: &JoinBbbMeetingQuery,
    participant_id: &str,
    name: &str,
    room: &str,
    moderator: bool,
) -> Result<JoinBbbMeetingAnswer, &'static str> {
    let attendee_pw = password(settings.secret, "attendee", &query.meeting_id);
    let moderator_pw = password(settings.secret, "moderator", &query.meeting_id);
    // Tiled maps may omit meetingName. Proto3 sends an empty string in that case.
    let name_for_create = if query.meeting_name.is_empty() { &query.meeting_id } else { &query.meeting_name };
    let create = api_url(
        settings,
        "create",
        &[
            ("attendeePW", &attendee_pw),
            ("moderatorPW", &moderator_pw),
            ("record", "true"),
            ("meta_worka-room-url", room),
            ("name", name_for_create),
            ("meetingID", &query.meeting_id),
        ],
    );
    // Creation is idempotent. Never expose the request URL in an error: it includes both passwords.
    let created = app
        .http
        .get(create)
        .header(reqwest::header::ACCEPT, "text/xml, application/json, text/plain, */*")
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|_| "Unable to reach BigBlueButton")?;
    check_creation(created).await?;
    let client_url = api_url(
        settings,
        "join",
        &[
            ("userID", participant_id),
            ("joinViaHtml5", "true"),
            ("fullName", name),
            ("meetingID", &query.meeting_id),
            ("password", if moderator { &moderator_pw } else { &attendee_pw }),
        ],
    );
    Ok(JoinBbbMeetingAnswer { meeting_id: query.meeting_id.clone(), client_url })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, Env};
    use axum::{
        Router,
        http::{StatusCode, Uri},
        routing::get,
    };

    #[test]
    fn only_a_single_success_code_on_the_create_response_allows_join() {
        assert!(create_succeeded(
            b"<response><returncode> SUCCESS </returncode><messageKey>duplicateWarning</messageKey></response>"
        ));
        for xml in [
            "<html>SUCCESS</html>",
            "<response>",
            "<response><returncode>SUCCESS<extra/>FAILED</returncode></response>",
            "<response><message><returncode>SUCCESS</returncode></message></response>",
            "<response><returncode>SUCCESS</returncode><returncode>FAILED</returncode></response>",
        ] {
            assert!(!create_succeeded(xml.as_bytes()));
        }
    }

    #[tokio::test]
    async fn creates_before_joining_and_signs_each_role_like_bigbluebutton_js() {
        // Fixed checksums from Node querystring.encode and crypto, using synthetic meeting data.
        let api = Router::new().route(
            "/bbb/api/create",
            get(|uri: Uri| async move {
                if uri.query().unwrap_or_default().ends_with("&checksum=87654dd9f2667b7068942d2f58190a2bbfbbf170") {
                    (StatusCode::OK, "<response><returncode>SUCCESS</returncode></response>")
                } else {
                    (StatusCode::BAD_REQUEST, "")
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/bbb/", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, api).await });
        let vars = [("SECRET_KEY".to_owned(), "test".to_owned())].into_iter().collect();
        let app = AppState::new(Config::load(Env::new(vars)).unwrap());
        let settings = Settings { url: &url, secret: "example", issuer: None };
        let mut query =
            JoinBbbMeetingQuery { meeting_id: "abc".into(), meeting_name: "Café & tea".into(), ..Default::default() };
        for (moderator, checksum) in
            [(false, "a33dd74c61ce10e4d734316423b8785a954ab7f8"), (true, "17dcd0bcd93a8de2d1736f36fc6ae34ee65cdbec")]
        {
            let answer =
                join(&app, &settings, &query, "7", "Ana + Lee!", "https://room.invalid/a+b", moderator).await.unwrap();
            assert_eq!(answer.meeting_id, "abc");
            assert!(
                answer
                    .client_url
                    .starts_with(&format!("{url}api/join?userID=7&joinViaHtml5=true&fullName=Ana%20%2B%20Lee!&"))
            );
            assert!(answer.client_url.ends_with(&format!("&checksum={checksum}")));
        }
        query.meeting_name = "rejected".into();
        let result = join(&app, &settings, &query, "7", "Ana", "https://room.invalid/a+b", false).await;
        assert!(matches!(result, Err("Unable to create BigBlueButton meeting")));
        server.abort();
    }
}
