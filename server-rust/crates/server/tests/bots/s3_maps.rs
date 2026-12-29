//! Map HTTP routes and editor storage against an isolated path-style S3 endpoint.
use std::collections::BTreeMap;
use std::io::Cursor;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use parking_lot::Mutex;
use serde_json::{Value, json};

use crate::harness::{EMPTY_WASM, TILED_MAP, WAIT, start_state, zip_of};

type Bucket = Arc<Mutex<BTreeMap<String, Vec<u8>>>>;

// AWS SDK uploads can carry a checksum trailer in aws-chunked framing.
fn payload(headers: &HeaderMap, mut body: &[u8]) -> Vec<u8> {
    if headers.get(header::CONTENT_ENCODING).is_none_or(|v| v != "aws-chunked") {
        return body.to_vec();
    }
    let mut data = Vec::new();
    loop {
        let end = body.windows(2).position(|w| w == b"\r\n").unwrap();
        let size = std::str::from_utf8(&body[..end]).unwrap().split(';').next().unwrap();
        let size = usize::from_str_radix(size, 16).unwrap();
        if size == 0 {
            return data;
        }
        body = &body[end + 2..];
        data.extend_from_slice(&body[..size]);
        body = &body[size + 2..];
    }
}

async fn s3(State(bucket): State<Bucket>, method: Method, uri: Uri, headers: HeaderMap, body: Bytes) -> Response {
    let mut objects = bucket.lock();
    if method == Method::GET && uri.path().trim_end_matches('/') == "/maps" {
        let prefix = form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
            .find(|(name, _)| name == "prefix")
            .map(|(_, value)| value.into_owned())
            .unwrap_or_default();
        let mut xml = String::from("<ListBucketResult><IsTruncated>false</IsTruncated>");
        for key in objects.keys().filter(|key| key.starts_with(&prefix)) {
            let key = key.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
            xml.push_str(&format!("<Contents><Key>{key}</Key></Contents>"));
        }
        xml.push_str("</ListBucketResult>");
        return xml.into_response();
    }
    let decoded = percent_encoding::percent_decode_str(uri.path()).decode_utf8().unwrap();
    let key = decoded.strip_prefix("/maps/").unwrap();
    if key.len() > 1024 {
        return (StatusCode::BAD_REQUEST, "<Error><Code>KeyTooLongError</Code></Error>").into_response();
    }
    match method {
        Method::PUT if key == "read-only.wam" => {
            (StatusCode::FORBIDDEN, "<Error><Code>AccessDenied</Code></Error>").into_response()
        }
        Method::PUT => {
            if let Some(source) = headers.get("x-amz-copy-source") {
                let from = source.to_str().unwrap().strip_prefix("maps/").unwrap();
                let from = percent_encoding::percent_decode_str(from).decode_utf8().unwrap();
                let data = objects[from.as_ref()].clone();
                objects.insert(key.into(), data);
                return "<CopyObjectResult><ETag>copied</ETag></CopyObjectResult>".into_response();
            }
            if key.ends_with(".wasm") && headers.get(header::CONTENT_TYPE).is_none_or(|v| v != "application/wasm") {
                return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
            }
            if key.starts_with("assets/entities/") {
                let expected = if objects.contains_key(key) {
                    key.ends_with("/entities.json") && headers.get(header::IF_MATCH).is_some_and(|v| v == "\"fixture\"")
                } else {
                    headers.get(header::IF_NONE_MATCH).is_some_and(|v| v == "*")
                };
                if !expected {
                    return (StatusCode::PRECONDITION_FAILED, "<Error><Code>PreconditionFailed</Code></Error>")
                        .into_response();
                }
            }
            objects.insert(key.into(), payload(&headers, &body));
            StatusCode::OK.into_response()
        }
        Method::GET | Method::HEAD if matches!(key, "denied.wam" | "world/denied.wam") => {
            (StatusCode::FORBIDDEN, "<Error><Code>AccessDenied</Code></Error>").into_response()
        }
        Method::HEAD | Method::GET => {
            let Some(bytes) = objects.get(key) else {
                return (StatusCode::NOT_FOUND, "<Error><Code>NoSuchKey</Code></Error>").into_response();
            };
            if key == "head-only.mp4" && method == Method::GET {
                return StatusCode::FORBIDDEN.into_response();
            }
            if headers.get(header::IF_NONE_MATCH).is_some_and(|v| v == "\"fixture\"") {
                return StatusCode::NOT_MODIFIED.into_response();
            }
            let metadata = [
                (header::ETAG, "\"fixture\""),
                (header::LAST_MODIFIED, "Wed, 21 Oct 2015 07:28:00 GMT"),
                (header::CONTENT_TYPE, "application/json"),
            ];
            if method == Method::GET && headers.get(header::RANGE).is_some_and(|v| v == "bytes=1-2") {
                return (StatusCode::PARTIAL_CONTENT, metadata, [(header::CONTENT_RANGE, "bytes 1-2/4")], "bc")
                    .into_response();
            }
            (metadata, bytes.clone()).into_response()
        }
        Method::DELETE if key == "partial/lost.wam" => {
            objects.remove(key);
            (StatusCode::BAD_REQUEST, "<Error><Code>InvalidRequest</Code></Error>").into_response()
        }
        Method::DELETE if key == "partial/z.wam" => StatusCode::FORBIDDEN.into_response(),
        Method::DELETE => {
            objects.remove(key);
            StatusCode::NO_CONTENT.into_response()
        }
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

async fn setup() -> (String, wa_server::AppState, Bucket) {
    setup_scoped(false).await
}

async fn setup_scoped(scoped: bool) -> (String, wa_server::AppState, Bucket) {
    let (endpoint, bucket) = serve_bucket().await;
    let (maps, state) = map_server(&endpoint, scoped).await;
    (maps, state, bucket)
}

async fn map_server(endpoint: &str, scoped: bool) -> (String, wa_server::AppState) {
    let (_, maps, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "token"),
        ("USE_DOMAIN_NAME_IN_PATH", if scoped { "true" } else { "false" }),
        ("AWS_BUCKET", "maps"),
        ("AWS_ACCESS_KEY_ID", "fixture"),
        ("AWS_SECRET_ACCESS_KEY", "fixture"),
        ("AWS_URL", endpoint),
        ("S3_MAX_PARALLEL_REQUESTS", "1"),
        ("S3_REQUEST_TIMEOUT", "2000"),
    ])
    .await;
    (maps, state)
}

const WAM: &str = r#"{"version":"2.1.0","mapUrl":"./a.tmj","areas":[],"entities":{},"entityCollections":[],"metadata":{"name":"Office"}}"#;

#[tokio::test]
async fn relocating_a_directory_never_moves_the_same_named_object() {
    let (maps, state, bucket) = setup().await;
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    for key in ["office", "office/a.wam", "office2/b.wam"] {
        bucket.lock().insert(key.into(), WAM.as_bytes().to_vec());
    }
    let original = state.storage.generation("office");
    for (operation, status) in [("copy", 201), ("move", 200)] {
        let response = http
            .post(format!("{maps}/{operation}"))
            .bearer_auth("token")
            .json(&serde_json::json!({"source": "/office/", "destination": operation}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), status);
        let objects = bucket.lock();
        assert!(objects.contains_key("office"));
        assert!(objects.contains_key("office2/b.wam"));
        assert!(objects.contains_key(&format!("{operation}/a.wam")));
        assert!(!objects.contains_key(operation));
        assert_eq!(objects.contains_key("office/a.wam"), operation == "copy");
        assert_eq!(state.storage.generation("office"), original);
    }
}

#[tokio::test]
async fn delete_with_trailing_slash_preserves_the_same_named_s3_object() {
    let (maps, state, bucket) = setup().await;
    let file = state.storage.generation("office");
    let child = state.storage.generation("office/a.wam");
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    for key in ["office", "office/a.wam", "office2/b.wam"] {
        bucket.lock().insert(key.into(), WAM.as_bytes().to_vec());
    }
    let delete = |name: &str| http.delete(format!("{maps}/{name}")).bearer_auth("token");
    assert_eq!(delete("office/").send().await.unwrap().status(), 204);
    assert!(bucket.lock().contains_key("office"));
    assert_eq!(state.storage.generation("office"), file);
    assert!(state.storage.generation("office/a.wam") > child);
    assert!(!bucket.lock().contains_key("office/a.wam"));
    assert!(bucket.lock().contains_key("office2/b.wam"));

    bucket.lock().insert("office/a.wam".into(), WAM.as_bytes().to_vec());
    assert_eq!(delete("office").send().await.unwrap().status(), 204);
    assert!(!bucket.lock().contains_key("office"));
    assert!(bucket.lock().contains_key("office/a.wam"));
}

#[tokio::test]
async fn s3_deletion_releases_matrix_and_external_resources_once_per_tenant() {
    let (endpoint, bucket) = serve_bucket().await;
    let (tx, mut calls) = tokio::sync::mpsc::unbounded_channel();
    let hook = axum::Router::new().route(
        "/hook",
        axum::routing::delete(move |axum::Json(property): axum::Json<Value>| {
            let resource =
                property["serverData"]["matrixRoomId"].as_str().unwrap_or_else(|| property["id"].as_str().unwrap());
            tx.send(resource.to_owned()).unwrap();
            async { StatusCode::NO_CONTENT }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, hook).await.unwrap() });
    let (_, maps, _) = start_state(&[
        ("SECRET_KEY", "test"),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "token"),
        ("USE_DOMAIN_NAME_IN_PATH", "true"),
        ("AWS_BUCKET", "maps"),
        ("AWS_ACCESS_KEY_ID", "fixture"),
        ("AWS_SECRET_ACCESS_KEY", "fixture"),
        ("AWS_URL", &endpoint),
        ("WHITELISTED_RESOURCE_URLS", &origin),
    ])
    .await;
    let mut wam: Value = serde_json::from_str(WAM).unwrap();
    for (key, id) in [
        ("a.test/dir/a.wam", "!a:d"),
        ("a.test/dir/b.wam", "!a:d"),
        ("a.test/dir/c.wam", "!shared:d"),
        ("a.test/copy.wam", "!shared:d"),
        ("b.test/dir/a.wam", "!other:d"),
    ] {
        wam["areas"] = json!([{"id":"area","properties":[{
            "type":"matrixRoomPropertyData","id":"chat","serverData":{"matrixRoomId":id},
            "resourceUrl":format!("{origin}/hook")
        }, {"type":"silent","id":"shared-hook","resourceUrl":format!("{origin}/hook")}]}]);
        bucket.lock().insert(key.into(), serde_json::to_vec(&wam).unwrap());
    }
    let delete = |path: &str| {
        reqwest::Client::new()
            .delete(format!("{maps}/{path}"))
            .header("x-map-storage-host", "a.test")
            .bearer_auth("token")
    };
    assert_eq!(delete("dir").send().await.unwrap().status(), 204);
    assert_eq!(calls.try_recv().unwrap(), "!a:d");
    assert!(calls.try_recv().is_err());
    assert_eq!(delete("copy.wam").send().await.unwrap().status(), 204);
    let mut released = [calls.try_recv().unwrap(), calls.try_recv().unwrap()];
    released.sort();
    assert_eq!(released, ["!shared:d", "shared-hook"]);
    assert!(calls.try_recv().is_err());
    assert!(bucket.lock().contains_key("b.test/dir/a.wam"));
}

#[tokio::test]
async fn shared_deletion_rejects_stale_maps_and_assets() {
    let (sent, mut calls) = tokio::sync::mpsc::unbounded_channel();
    let app = axum::Router::new().fallback(move |method: Method, uri: Uri, headers: HeaderMap| {
        let sent = sent.clone();
        async move {
            match method {
                Method::GET if uri.path().trim_end_matches('/') == "/maps" => {
                    let key = if uri.query().unwrap_or_default().contains("folder") { "folder/a.wam" } else { "image.png" };
                    format!(r#"<ListBucketResult><Contents><Key>{key}</Key><ETag>"listed"</ETag></Contents></ListBucketResult>"#).into_response()
                }
                Method::GET => ([(header::ETAG, r#""read""#)], WAM).into_response(),
                Method::DELETE => {
                    sent.send((uri.path().to_owned(),headers.get(header::IF_MATCH).cloned())).unwrap();
                    (StatusCode::PRECONDITION_FAILED, "<Error><Code>PreconditionFailed</Code></Error>").into_response()
                }
                _ => StatusCode::BAD_REQUEST.into_response(),
            }
        }
    });
    let endpoint = serve_test_app(app).await;
    let (_, maps, _) = start_state(&[
        ("SECRET_KEY", "test"),
        ("SERVER_MODERATION_TOKEN", "reader"),
        ("SERVER_MAP_CHANGE_TOKEN", "maps"),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "token"),
        ("USE_DOMAIN_NAME_IN_PATH", "false"),
        ("AWS_BUCKET", "maps"),
        ("AWS_ACCESS_KEY_ID", "fixture"),
        ("AWS_SECRET_ACCESS_KEY", "fixture"),
        ("AWS_URL", &endpoint),
    ])
    .await;
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    for name in ["office.wam", "image.png", "folder/"] {
        let response = http.delete(format!("{maps}/{name}")).bearer_auth("token").send().await.unwrap();
        assert_eq!(response.status(), 409, "{name}");
    }
    for (key, tag) in [("/maps/office.wam", r#""read""#), ("/maps/image.png", r#""listed""#)] {
        let (path, observed) = calls.try_recv().unwrap();
        assert_eq!(path, key);
        assert_eq!(observed.unwrap(), tag);
    }
    // The folder entry changed between LIST and GET. No DELETE should be sent.
    assert!(calls.try_recv().is_err());
}

async fn room_and_map_server() -> (String, String, wa_server::AppState, Bucket) {
    let (endpoint, bucket) = serve_bucket().await;
    let (server, maps, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "token"),
        ("AWS_BUCKET", "maps"),
        ("AWS_ACCESS_KEY_ID", "fixture"),
        ("AWS_SECRET_ACCESS_KEY", "fixture"),
        ("AWS_URL", &endpoint),
    ])
    .await;
    (server, maps, state, bucket)
}

#[tokio::test]
async fn partial_directory_deletion_only_closes_removed_s3_rooms() {
    use crate::harness::bot;
    use wa_bot::{Incoming, Top};
    let (server, maps, state, bucket) = room_and_map_server().await;
    for key in ["partial/a.wam", "partial/z.wam", "partial/zz.wam"] {
        bucket.lock().insert(key.into(), WAM.as_bytes().to_vec());
    }
    bucket.lock().insert("partial/a.tmj".into(), TILED_MAP.as_bytes().to_vec());
    let (_bot, mut inbox) = bot(&server, "http://play.test/~/partial/a.wam", "Alice", 100, 100).await;
    bucket.lock().insert("partial/alias".into(), WAM.as_bytes().to_vec());
    let alias = state.storage.generation("partial/alias");
    let untouched = state.storage.generation("partial/zz.wam");
    let result = reqwest::Client::new().delete(format!("{maps}/partial")).bearer_auth("token").send().await.unwrap();
    assert_eq!(result.status(), 500);
    assert!(!bucket.lock().contains_key("partial/a.wam"));
    assert!(bucket.lock().contains_key("partial/z.wam"));
    assert!(!bucket.lock().contains_key("partial/alias"));
    assert!(state.storage.generation("partial/alias") > alias);
    assert_eq!(state.storage.generation("partial/zz.wam"), untouched);
    inbox.expect(WAIT, |m| matches!(m, Incoming::Top(Top::DeleteMapMessage(_))).then_some(())).await.unwrap();
}

#[tokio::test]
async fn committed_deletion_with_an_error_reply_still_closes_the_room() {
    use crate::harness::bot;
    use wa_bot::{Incoming, Top};
    let (server, maps, _, bucket) = room_and_map_server().await;
    bucket.lock().insert("partial/lost.wam".into(), WAM.as_bytes().to_vec());
    bucket.lock().insert("partial/a.tmj".into(), TILED_MAP.as_bytes().to_vec());
    let (_bot, mut inbox) = bot(&server, "http://play.test/~/partial/lost.wam", "Alice", 100, 100).await;
    let result =
        reqwest::Client::new().delete(format!("{maps}/partial/lost.wam")).bearer_auth("token").send().await.unwrap();
    assert_eq!(result.status(), 500);
    assert!(!bucket.lock().contains_key("partial/lost.wam"));
    inbox.expect(WAIT, |m| matches!(m, Incoming::Top(Top::DeleteMapMessage(_))).then_some(())).await.unwrap();
}

#[tokio::test]
async fn s3_map_list_keeps_readable_maps_when_one_object_is_denied() {
    use crate::harness::{answer_to, bot};
    use wa_proto::messages::{RoomsFromSameWorldQuery, answer_message::Answer, query_message::Query};

    let (server, maps, _, bucket) = room_and_map_server().await;
    for key in ["denied.wam", "office.wam", "office/main.wam", "lobby.json"] {
        bucket.lock().insert(key.into(), WAM.as_bytes().to_vec());
    }
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    let response = http.get(format!("{maps}/maps")).send().await.unwrap();
    assert_eq!(response.status(), 200);
    let list: Value = response.json().await.unwrap();
    let keys: Vec<_> = list["maps"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["office/main.wam", "office.wam"]);
    assert_eq!(list["maps"]["office.wam"]["metadata"]["name"], "Office");

    let (mut client, mut inbox) = bot(&server, "http://play.test/~/lobby.json", "Alice", 100, 100).await;
    let id = client.query(Query::RoomsFromSameWorldQuery(RoomsFromSameWorldQuery {})).await.unwrap();
    let Answer::RoomsFromSameWorldAnswer(answer) = inbox.expect(WAIT, answer_to(id)).await.unwrap() else {
        panic!("expected local room list")
    };
    let urls: Vec<_> = answer.room_descriptions.iter().map(|entry| entry.room_url.as_str()).collect();
    assert_eq!(urls, ["/~/office/main.wam", "/~/office.wam"]);
}

#[tokio::test]
async fn s3_head_reads_only_metadata_and_applies_conditions_before_ranges() {
    let (maps, _, bucket) = setup().await;
    bucket.lock().insert("head-only.mp4".into(), b"abcd".to_vec());
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    let url = format!("{maps}/head-only.mp4");
    let head = http.head(&url).header(header::RANGE, "bytes=1-2").send().await.unwrap();
    assert_eq!(head.status(), 206);
    assert_eq!(head.headers()[header::CONTENT_RANGE], "bytes 1-2/4");
    assert_eq!(head.headers()[header::CONTENT_LENGTH], "2");
    assert_eq!(head.headers()[header::CONTENT_TYPE], "video/mp4");
    let date = head.headers()[header::LAST_MODIFIED].clone();
    assert!(head.bytes().await.unwrap().is_empty());
    let stale = http.head(&url).header(header::RANGE, "bytes=10-").send().await.unwrap();
    assert_eq!(stale.status(), 416);
    assert_eq!(stale.headers()[header::CONTENT_RANGE], "bytes */4");
    assert_eq!(stale.headers()[header::CACHE_CONTROL], "no-store");
    let cached = http
        .head(&url)
        .header(header::RANGE, "bytes=10-")
        .header(header::IF_MODIFIED_SINCE, date)
        .send()
        .await
        .unwrap();
    assert_eq!(cached.status(), 304);
    assert_eq!(cached.headers()[header::ETAG], "\"fixture\"");
}

#[tokio::test]
async fn s3_preconditions_take_priority_over_cache_hits_and_byte_ranges() {
    let (maps, _, bucket) = setup().await;
    bucket.lock().insert("clip.mp4".into(), b"abcd".to_vec());
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    let url = format!("{maps}/clip.mp4");
    for method in [Method::GET, Method::HEAD] {
        for (name, value) in [
            (header::IF_MATCH, r#"W/"fixture""#),
            (header::IF_MATCH, r#""stale""#),
            (header::IF_UNMODIFIED_SINCE, "Wed, 21 Oct 2015 07:27:59 GMT"),
        ] {
            let failed = http
                .request(method.clone(), &url)
                .header(name, value)
                .header(header::IF_NONE_MATCH, r#""fixture""#)
                .header(header::RANGE, "bytes=1-2")
                .send()
                .await
                .unwrap();
            assert_eq!(failed.status(), 412);
            assert_eq!(failed.headers()[header::CACHE_CONTROL], "no-store");
            assert!(!failed.headers().contains_key(header::CONTENT_RANGE));
            assert!(failed.bytes().await.unwrap().is_empty());
        }
        let ok = http
            .request(method, &url)
            .header(header::IF_MATCH, r#""old", "fixture""#)
            .header(header::IF_UNMODIFIED_SINCE, "Wed, 21 Oct 2015 07:27:59 GMT")
            .header(header::RANGE, "bytes=1-2")
            .send()
            .await
            .unwrap();
        assert_eq!(ok.status(), 206);
        assert_eq!(ok.headers()[header::CONTENT_RANGE], "bytes 1-2/4");
    }
}

#[tokio::test]
async fn s3_merges_adjacent_ranges_but_serves_disjoint_ranges_in_full() {
    let (maps, _, bucket) = setup().await;
    bucket.lock().insert("movie.mp4".into(), b"abcd".to_vec());
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    let url = format!("{maps}/movie.mp4");
    for method in [Method::HEAD, Method::GET] {
        let response = http.request(method.clone(), &url).header(header::RANGE, "bytes=2-2,1-1").send().await.unwrap();
        assert_eq!(response.status(), 206);
        assert_eq!(response.headers()[header::CONTENT_RANGE], "bytes 1-2/4");
        if method == Method::GET {
            assert_eq!(response.bytes().await.unwrap(), "bc");
        }
    }
    let response = http.get(&url).header(header::RANGE, "bytes=0-0,3-3").send().await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.bytes().await.unwrap(), "abcd");
}

#[tokio::test]
async fn s3_resumes_only_the_matching_version_and_returns_the_whole_replacement() {
    let (maps, _, bucket) = setup().await;
    bucket.lock().insert("movie.mp4".into(), b"abcd".to_vec());
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    let url = format!("{maps}/movie.mp4");
    let date = "Wed, 21 Oct 2015 07:28:00 GMT";
    for validator in ["\"fixture\"", date] {
        let response =
            http.get(&url).header(header::RANGE, "bytes=1-2").header(header::IF_RANGE, validator).send().await.unwrap();
        assert_eq!(response.status(), 206);
        assert_eq!(response.headers()[header::LAST_MODIFIED], date);
        assert_eq!(response.bytes().await.unwrap(), "bc");
    }
    for validator in ["W/\"fixture\"", "\"old\"", "Wed, 21 Oct 2015 07:27:59 GMT"] {
        let response =
            http.get(&url).header(header::RANGE, "bytes=1-2").header(header::IF_RANGE, validator).send().await.unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.bytes().await.unwrap(), "abcd");
    }
    assert_eq!(http.get(&url).header(header::IF_MODIFIED_SINCE, date).send().await.unwrap().status(), 304);
    let response = http
        .get(&url)
        .header(header::IF_MODIFIED_SINCE, date)
        .header(header::IF_NONE_MATCH, "\"old\"")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
}

#[tokio::test]
async fn s3_asset_names_can_contain_consecutive_dots() {
    let (maps, _, bucket) = setup().await;
    bucket.lock().insert("assets/office..v2.png".into(), b"map".to_vec());
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    for name in ["office..v2.png", "office%2E%2Ev2.png"] {
        let url = format!("{maps}/assets/{name}");
        let response = http.get(&url).send().await.unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.bytes().await.unwrap().as_ref(), b"map");
        let head = http.head(&url).send().await.unwrap();
        assert_eq!(head.status(), 200);
        assert!(head.bytes().await.unwrap().is_empty());
        let mut map: Value = serde_json::from_str(TILED_MAP).unwrap();
        map["tilesets"] = json!([{"name":"background","image":format!("../assets/{name}")}]);
        let put = http.put(format!("{maps}/world/main.tmj")).bearer_auth("token").json(&map).send().await.unwrap();
        assert_eq!(put.status(), 200, "{name}: {}", put.text().await.unwrap());
    }
}

#[tokio::test]
async fn patch_distinguishes_storage_failures_from_missing_maps_without_changing_the_file() {
    let (maps, _, bucket) = setup().await;
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    for (key, message) in [("denied.wam", "Could not read the file"), ("read-only.wam", "Could not write the file")] {
        bucket.lock().insert(key.into(), WAM.as_bytes().to_vec());
        let response = http
            .patch(format!("{maps}/{key}"))
            .bearer_auth("token")
            .json(&json!([{"op":"replace","path":"/metadata/name","value":"Changed"}]))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 500, "{key}");
        assert_eq!(response.text().await.unwrap(), message);
        assert_eq!(bucket.lock()[key], WAM.as_bytes());
    }
}

#[tokio::test]
async fn s3_http_mutations_are_visible_in_map_lists_and_conditional_reads() {
    let (maps, state, bucket) = setup().await;
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    let path = format!("{maps}/world/a.wam");
    let generation = state.storage.generation("world/a.wam");
    for request in [http.patch(&path).json(&json!([])), http.delete(&path)] {
        let missing = request.bearer_auth("token").send().await.unwrap();
        assert_eq!(missing.status(), 404);
        assert_eq!(missing.headers()["cache-control"], "no-store");
        assert_eq!(state.storage.generation("world/a.wam"), generation);
    }
    http.put(&path)
        .bearer_auth("token")
        .header("content-type", "application/octet-stream")
        .body(WAM)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert!(state.storage.generation("world/a.wam") > generation);
    assert!(bucket.lock().contains_key("world/a.wam"));
    let response = http.get(&path).send().await.unwrap().error_for_status().unwrap();
    let etag = response.headers()[header::ETAG].clone();
    assert_eq!(response.json::<Value>().await.unwrap()["metadata"]["name"], "Office");
    assert_eq!(http.get(&path).header(header::IF_NONE_MATCH, etag).send().await.unwrap().status(), 304);
    http.patch(&path)
        .bearer_auth("token")
        .json(&json!([{"op":"replace","path":"/metadata/name","value":"Edited"}]))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    bucket.lock().insert("missing-areas.wam".into(), WAM.replace(r#""areas":[],"#, "").into_bytes());
    let list: Value = http.get(format!("{maps}/maps")).send().await.unwrap().json().await.unwrap();
    assert!(list["maps"].get("missing-areas.wam").is_none());
    bucket.lock().remove("missing-areas.wam");
    assert_eq!(list["maps"]["world/a.wam"]["metadata"]["name"], "Edited");
    for (operation, source, destination) in [("copy", "world/a.wam", "copy/a.wam"), ("move", "copy", "moved")] {
        http.post(format!("{maps}/{operation}"))
            .bearer_auth("token")
            .json(&json!({"source":source,"destination":destination}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
    }
    assert!(!bucket.lock().contains_key("copy/a.wam"));
    let original = state.storage.read("world/a.wam").await.unwrap();
    assert_eq!(bucket.lock()["moved/a.wam"], original);
    http.delete(format!("{maps}/moved")).bearer_auth("token").send().await.unwrap().error_for_status().unwrap();
    assert!(!bucket.lock().contains_key("moved/a.wam"));
    assert!(bucket.lock().contains_key("world/a.wam"));
}

#[tokio::test]
async fn undo_restores_an_entity_sound_after_s3_deletion() {
    use crate::harness::{bot, edit, edit_echo};
    use wa_proto::messages::{CreateEntityMessage, ModifyEntityMessage, edit_map_message::Message};

    let (endpoint, bucket) = serve_bucket().await;
    let (server, _, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("ENABLE_MAP_EDITOR", "true"),
        ("AWS_BUCKET", "maps"),
        ("AWS_ACCESS_KEY_ID", "fixture"),
        ("AWS_SECRET_ACCESS_KEY", "fixture"),
        ("AWS_URL", &endpoint),
    ])
    .await;
    let path = "assets/sounds/bell-p.ogg";
    bucket.lock().insert("a.wam".into(), WAM.as_bytes().to_vec());
    bucket.lock().insert("a.tmj".into(), TILED_MAP.as_bytes().to_vec());
    bucket.lock().insert(path.into(), b"bell".to_vec());
    let (mut editor, mut inbox) = bot(&server, "http://play.test/~/a.wam", "Alice", 100, 100).await;
    let sound = wa_server::wire::json_to(&json!({"id":"p","type":"playAudio","audioName":"bell.ogg",
        "audioLink":format!("http://maps.test/{path}")}));
    let entity = CreateEntityMessage {
        id: "desk".into(),
        prefab_id: "desk".into(),
        collection_name: "office".into(),
        properties: vec![sound.clone()],
        ..Default::default()
    };
    let update = |properties| {
        Message::ModifyEntityMessage(ModifyEntityMessage {
            id: "desk".into(),
            modify_properties: Some(true),
            properties,
            ..Default::default()
        })
    };
    for (id, command) in
        [("create", Message::CreateEntityMessage(entity)), ("remove", update(vec![])), ("restore", update(vec![sound]))]
    {
        editor.send(edit(id, command)).await.unwrap();
        inbox
            .expect(WAIT, |message| {
                let echo = edit_echo(message).filter(|cmd| cmd.id == id)?;
                assert!(!matches!(echo.edit_map_message.as_ref()?.message.as_ref()?, Message::ErrorCommandMessage(_)));
                Some(())
            })
            .await
            .unwrap();
        tokio::time::timeout(WAIT, async {
            loop {
                let guard = state.storage.hold_writes().await;
                let wam: Value = serde_json::from_slice(&bucket.lock()["a.wam"]).unwrap();
                if wam["lastCommandId"] == id {
                    break;
                }
                drop(guard);
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        if id == "remove" {
            assert!(!bucket.lock().contains_key(path));
        } else {
            assert_eq!(bucket.lock()[path], b"bell");
        }
    }
}

#[tokio::test]
async fn s3_editor_assets_and_json_survive_updates_and_refuse_corrupt_input() {
    let (_, state, bucket) = setup().await;
    let storage = &state.storage;
    storage.put_asset("assets/image.png".into(), vec![1, 2, 3]).await.unwrap();
    assert_eq!(bucket.lock()["assets/image.png"], [1, 2, 3]);
    storage.update_json("assets/index.json", json!({}), |_| Ok(None::<()>)).await.unwrap();
    assert!(!bucket.lock().contains_key("assets/index.json"));
    for _ in 0..2 {
        storage
            .update_json("assets/index.json", json!({"count":0}), |index| {
                index["count"] = json!(index["count"].as_u64().unwrap() + 1);
                Ok(Some(()))
            })
            .await
            .unwrap();
    }
    let index: Value = serde_json::from_slice(&bucket.lock()["assets/index.json"]).unwrap();
    assert_eq!(index["count"], 2);
    assert!(storage.update_json("assets/image.png", json!({}), |_| Ok(Some(()))).await.is_err());
    assert_eq!(bucket.lock()["assets/image.png"], [1, 2, 3]);
    storage.remove_asset("assets/image.png").await;
    assert!(!bucket.lock().contains_key("assets/image.png"));
}

#[tokio::test]
async fn a_tmj_update_preserves_a_listed_wam_without_reading_it_or_requesting_a_template() {
    let (endpoint, bucket) = serve_bucket().await;
    bucket.lock().insert("world/denied.wam".into(), WAM.as_bytes().to_vec());
    let templates = serve_test_app(axum::Router::new().fallback(|| async { StatusCode::SERVICE_UNAVAILABLE })).await;
    let (_, maps, _) = start_state(&[
        ("SECRET_KEY", "test"),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "token"),
        ("AWS_BUCKET", "maps"),
        ("AWS_ACCESS_KEY_ID", "fixture"),
        ("AWS_SECRET_ACCESS_KEY", "fixture"),
        ("AWS_URL", &endpoint),
        ("WAM_TEMPLATE_URL", &templates),
    ])
    .await;

    let response = upload_files(&maps, &[("denied.tmj", TILED_MAP)]).await;
    assert_eq!(response.status(), 200, "{}", response.text().await.unwrap());
    let files = bucket.lock();
    assert_eq!(files["world/denied.wam"], WAM.as_bytes());
    assert_eq!(files["world/denied.tmj"], TILED_MAP.as_bytes());
}

async fn upload_world(maps: &str) -> reqwest::Response {
    upload_files(maps, &[("scene.wam", WAM), ("new.png", "created")]).await
}

async fn upload_files(maps: &str, files: &[(&str, &str)]) -> reqwest::Response {
    let mut body = b"--XyZ\r\nContent-Disposition: form-data; name=\"directory\"\r\n\r\nworld\r\n--XyZ\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.zip\"\r\n\r\n".to_vec();
    body.extend(zip_of(files));
    body.extend_from_slice(b"\r\n--XyZ--\r\n");
    reqwest::Client::new()
        .post(format!("{maps}/upload"))
        .bearer_auth("token")
        .header("content-type", "multipart/form-data; boundary=XyZ")
        .body(body)
        .timeout(WAIT)
        .send()
        .await
        .unwrap()
}

async fn failing_upload_server(fail: fn(&axum::extract::Request) -> bool) -> (String, wa_server::AppState, Bucket) {
    let bucket = Bucket::default();
    for name in ["world/scene.wam", "world/old.wam", "other/scene.wam"] {
        bucket.lock().insert(name.into(), WAM.replace("Office", "Edits").into_bytes());
    }
    let app = axum::Router::new().fallback(s3).with_state(bucket.clone()).layer(axum::middleware::from_fn(
        move |request: axum::extract::Request, next: axum::middleware::Next| async move {
            let lose_reply = fail(&request);
            let response = next.run(request).await;
            if lose_reply {
                return (StatusCode::BAD_REQUEST, "<Error><Code>InvalidRequest</Code></Error>").into_response();
            }
            response
        },
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let (maps, state) = map_server(&endpoint, false).await;
    (maps, state, bucket)
}

#[tokio::test]
async fn failed_s3_relocations_restore_the_original_keys_and_leave_the_destination_reusable() {
    for operation in ["copy", "move"] {
        let (maps, _, bucket) = if operation == "copy" {
            failing_upload_server(|r| r.method() == Method::PUT && r.uri().path() == "/maps/new/scene.wam").await
        } else {
            failing_upload_server(|r| r.method() == Method::DELETE && r.uri().path() == "/maps/world/scene.wam").await
        };
        bucket.lock().insert("world2/other.wam".into(), b"unrelated".to_vec());
        let original = bucket.lock().clone();
        let client = reqwest::Client::builder().timeout(WAIT).build().unwrap();
        let request = |op: &str| {
            client
                .post(format!("{maps}/{op}"))
                .bearer_auth("token")
                .json(&json!({"source":"world", "destination":"new"}))
        };
        assert_eq!(request(operation).send().await.unwrap().status(), 500);
        assert_eq!(*bucket.lock(), original, "{operation}");
        if operation == "move" {
            assert_eq!(request("copy").send().await.unwrap().status(), 201);
        }
    }
}

fn long_asset_name() -> String {
    let name = format!("{}photo.png", format!("{}/", "é".repeat(50)).repeat(9));
    format!("{}{}", "x".repeat(1024 - "world/".len() - name.len()), name)
}

#[tokio::test]
async fn s3_zip_keeps_the_original_key_mapping_when_a_long_backup_cannot_be_restored() {
    let name = long_asset_name();
    let key = format!("world/{name}");
    // Lose the replies to both the replacement and the restore.
    let (maps, _, bucket) =
        failing_upload_server(|r| r.method() == Method::PUT && r.uri().path().ends_with("/photo.png")).await;
    bucket.lock().insert(key.clone(), b"one".to_vec());
    assert_eq!(upload_files(&maps, &[(&name, "two")]).await.status(), 500);
    let objects = bucket.lock();
    let (manifest, bytes) = objects.iter().find(|(path, _)| path.ends_with("/manifest.json")).unwrap();
    let names: Vec<String> = serde_json::from_slice(bytes).unwrap();
    let index = names.iter().position(|name| name == &key).unwrap();
    let folder = manifest.strip_suffix("manifest.json").unwrap();
    assert_eq!(objects[&format!("{folder}{index}")], b"one");
}

#[tokio::test]
async fn s3_zip_replaces_restores_and_deletes_keys_at_the_bucket_byte_limit() {
    let name = long_asset_name();
    let key = format!("world/{name}");
    assert_eq!(key.len(), 1024);
    let (maps, _, bucket) =
        failing_upload_server(|r| r.method() == Method::PUT && r.uri().path() == "/maps/world/fail.png").await;
    upload_files(&maps, &[(&name, "one")]).await.error_for_status().unwrap();
    upload_files(&maps, &[(&name, "two")]).await.error_for_status().unwrap();
    assert_eq!(bucket.lock()[&key], b"two");
    let before = bucket.lock().clone();
    assert_eq!(upload_files(&maps, &[(&name, "three"), ("fail.png", "new")]).await.status(), 500);
    assert_eq!(*bucket.lock(), before);
    upload_world(&maps).await.error_for_status().unwrap();
    assert!(!bucket.lock().contains_key(&key));
    assert!(!bucket.lock().keys().any(|key| key.contains(".wa-upload-backup-")));
}

#[tokio::test]
async fn s3_zip_replacement_undoes_committed_writes_and_deletes_after_an_error() {
    for failure in ["creation", "deletion"] {
        let (maps, state, bucket) = if failure == "creation" {
            failing_upload_server(|r| r.method() == Method::PUT && r.uri().path() == "/maps/world/new.png").await
        } else {
            failing_upload_server(|r| r.method() == Method::DELETE && r.uri().path() == "/maps/world/old.wam").await
        };
        let before = bucket.lock().clone();
        let scene = state.storage.generation("world/scene.wam");
        let old = state.storage.generation("world/old.wam");
        assert_eq!(upload_world(&maps).await.status(), 500);
        assert_eq!(*bucket.lock(), before, "{failure}");
        assert_eq!(state.storage.generation("world/scene.wam"), scene);
        assert_eq!(state.storage.generation("world/old.wam"), old);
    }
}

#[tokio::test]
async fn a_late_s3_delete_cannot_destroy_the_only_recovery_copy() {
    let bucket = Bucket::default();
    bucket.lock().insert("world/old.wam".into(), WAM.as_bytes().to_vec());
    let pending = Arc::new(tokio::sync::Notify::new());
    let resume = pending.clone();
    let app = axum::Router::new().fallback(s3).with_state(bucket.clone()).layer(axum::middleware::from_fn(
        move |request: axum::extract::Request, next: axum::middleware::Next| {
            let resume = resume.clone();
            async move {
                if request.method() == Method::DELETE && request.uri().path() == "/maps/world/old.wam" {
                    // The bucket can finish the request after the client times out and rolls back.
                    tokio::spawn(async move {
                        resume.notified().await;
                        next.run(request).await
                    });
                    return std::future::pending().await;
                }
                next.run(request).await
            }
        },
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let (maps, state) = map_server(&endpoint, false).await;
    let generation = state.storage.generation("world/old.wam");
    assert_eq!(upload_world(&maps).await.status(), 500);
    assert_eq!(bucket.lock()["world/old.wam"], WAM.as_bytes());
    pending.notify_one();
    tokio::time::timeout(WAIT, async {
        while bucket.lock().contains_key("world/old.wam") {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(bucket.lock().iter().any(|(key, bytes)| key.contains(".wa-upload-backup-") && bytes == WAM.as_bytes()));
    assert_ne!(state.storage.generation("world/old.wam"), generation);
}

#[tokio::test]
async fn s3_zip_replacement_stops_before_writes_when_a_backup_fails() {
    let (maps, state, bucket) = failing_upload_server(|r| {
        r.method() == Method::PUT
            && r.uri().path().contains(".wa-upload-backup-")
            && r.uri().path().ends_with("/old.wam")
    })
    .await;
    let before = bucket.lock().clone();
    let generation = state.storage.generation("world/scene.wam");
    assert_eq!(upload_world(&maps).await.status(), 500);
    assert_eq!(*bucket.lock(), before);
    assert_eq!(state.storage.generation("world/scene.wam"), generation);
}

#[tokio::test]
async fn s3_zip_replacement_keeps_recovery_copies_private_after_a_restore_error() {
    let (maps, state, bucket) = failing_upload_server(|r| {
        (r.method() == Method::DELETE && r.uri().path() == "/maps/world/old.wam")
            || (r.method() == Method::PUT && r.uri().path() == "/maps/world/old.wam")
    })
    .await;
    let generation = state.storage.generation("world/scene.wam");
    assert_eq!(upload_world(&maps).await.status(), 500);
    assert_ne!(state.storage.generation("world/scene.wam"), generation);
    let backup = {
        let objects = bucket.lock();
        assert_eq!(objects["world/scene.wam"], WAM.replace("Office", "Edits").as_bytes());
        assert!(!objects.contains_key("world/new.png"));
        let key = objects.keys().find(|key| key.contains(".wa-upload-backup-") && key.ends_with("/old.wam")).unwrap();
        assert_eq!(objects[key], WAM.replace("Office", "Edits").as_bytes());
        key.clone()
    };
    assert_eq!(state.storage.wam_list("world/").await.unwrap().len(), 2);
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    let response = http.get(format!("{maps}/{backup}")).bearer_auth("token").send().await.unwrap();
    assert!(response.status().is_client_error());
    let body = http
        .get(format!("{maps}/download?directory=world"))
        .bearer_auth("token")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .await
        .unwrap();
    let archive = zip::ZipArchive::new(Cursor::new(body)).unwrap();
    assert_eq!(archive.len(), 2);
}

#[tokio::test]
async fn s3_zip_replacement_rejects_file_directory_conflicts_before_writing() {
    let (maps, _, bucket) = setup().await;
    bucket.lock().insert("a.wam".into(), WAM.as_bytes().to_vec());
    bucket.lock().insert("old.png".into(), vec![1]);
    let before = bucket.lock().clone();
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    for conflict in ["a.wam/image.png", "b.wam/image.png", "a.tmj/image.png"] {
        let mut body = b"--XyZ\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.zip\"\r\n\r\n".to_vec();
        body.extend(zip_of(&[("a.tmj", TILED_MAP), ("b.tmj", TILED_MAP), (conflict, "image")]));
        body.extend_from_slice(b"\r\n--XyZ--\r\n");
        let response = http
            .post(format!("{maps}/upload"))
            .bearer_auth("token")
            .header("content-type", "multipart/form-data; boundary=XyZ")
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400, "{conflict}");
        assert_eq!(*bucket.lock(), before);
    }
}

#[tokio::test]
async fn zip_streams_before_the_next_object_and_cancels_a_stalled_read_on_disconnect() {
    let bucket = Bucket::default();
    for key in ["world/a.txt", "world/b.txt", "world/c.txt"] {
        bucket.lock().insert(key.into(), key.as_bytes().to_vec());
    }
    let (requested, mut reads) = tokio::sync::mpsc::unbounded_channel();
    let app = axum::Router::new().fallback(s3).with_state(bucket).layer(axum::middleware::from_fn(
        move |request: axum::extract::Request, next: axum::middleware::Next| {
            let requested = requested.clone();
            async move {
                if let Some(name) = request.uri().path().strip_prefix("/maps/world/") {
                    requested.send(name.to_owned()).unwrap();
                    if name == "b.txt" {
                        let stalled = futures_util::stream::pending::<Result<Bytes, std::io::Error>>();
                        return Response::new(axum::body::Body::from_stream(stalled));
                    }
                }
                next.run(request).await
            }
        },
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let (maps, _) = map_server(&endpoint, false).await;
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    let mut download = http.get(format!("{maps}/download?directory=world")).bearer_auth("token").send().await.unwrap();
    assert_eq!(download.status(), 200);
    let first = download.chunk().await.unwrap().unwrap();
    assert!(first.starts_with(b"PK\x03\x04"));
    assert!(first.windows(5).any(|name| name == b"a.txt"));
    for name in ["a.txt", "b.txt"] {
        assert_eq!(tokio::time::timeout(WAIT, reads.recv()).await.unwrap().as_deref(), Some(name));
    }
    drop(download);

    // This GET needs the only S3 permit, well before the stalled request's two-second timeout.
    let probe = http
        .get(format!("{maps}/world/a.txt"))
        .bearer_auth("token")
        .timeout(std::time::Duration::from_secs(1))
        .send()
        .await
        .unwrap();
    assert_eq!(probe.text().await.unwrap(), "world/a.txt");
    assert_eq!(reads.recv().await.as_deref(), Some("a.txt"));
    assert!(reads.try_recv().is_err());
}

#[tokio::test]
async fn s3_zip_replacement_keeps_edits_and_downloads_relative_names() {
    let (maps, _, bucket) = setup().await;
    bucket.lock().insert("world/a.wam".into(), WAM.as_bytes().to_vec());
    bucket.lock().insert("world//a.tmj".into(), b"legacy".to_vec());
    bucket.lock().insert("world/old.png".into(), vec![1]);
    bucket.lock().insert("world2/other.png".into(), vec![2]);
    let mut body = b"--XyZ\r\nContent-Disposition: form-data; name=\"directory\"\r\n\r\nworld\r\n--XyZ\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.zip\"\r\n\r\n".to_vec();
    body.extend(zip_of(&[("a.tmj", TILED_MAP), ("nested//b.tmj", TILED_MAP), ("assets/module.wasm", EMPTY_WASM)]));
    body.extend_from_slice(b"\r\n--XyZ--\r\n");
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    http.post(format!("{maps}/upload"))
        .bearer_auth("token")
        .header("content-type", "multipart/form-data; boundary=XyZ")
        .body(body)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert!(!bucket.lock().keys().any(|key| key.contains(".wa-upload-backup-")));
    assert_eq!(bucket.lock()["world/a.wam"], WAM.as_bytes());
    assert_eq!(bucket.lock()["world//a.tmj"], b"legacy");
    assert!(bucket.lock().contains_key("world/a.tmj"));
    assert_eq!(bucket.lock()["world/assets/module.wasm"], EMPTY_WASM.as_bytes());
    assert!(!bucket.lock().contains_key("world/old.png"));
    assert!(bucket.lock().contains_key("world2/other.png"));
    let body = http
        .get(format!("{maps}/download?directory=world"))
        .bearer_auth("token")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .await
        .unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(body)).unwrap();
    let mut names: Vec<String> =
        (0..archive.len()).map(|i| archive.by_index(i).unwrap().name().unwrap().to_string()).collect();
    names.sort_unstable();
    assert_eq!(names, ["a.tmj", "a.wam", "assets/module.wasm", "nested/b.tmj", "nested/b.wam"]);
}

#[tokio::test]
async fn tenant_writes_invalidate_only_their_own_room_and_never_list_another_domain() {
    let (maps, state, bucket) = setup_scoped(true).await;
    let client = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    let path = "office.wam";
    let a = "a.test/office.wam";
    let b = "b.test/office.wam";
    let generation = state.storage.generation(a);
    let other = state.storage.generation(b);
    bucket.lock().insert(b.into(), WAM.replace("Office", "Other").into_bytes());
    client
        .put(format!("{maps}/{path}"))
        .bearer_auth("token")
        .header("x-map-storage-host", "A.test:1234")
        .header("content-type", "application/octet-stream")
        .body(WAM)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert!(state.storage.generation(a) > generation);
    assert_eq!(state.storage.generation(b), other);
    let index = |domain| client.get(format!("{maps}/maps")).header("x-forwarded-host", domain);
    for (domain, expected) in [("a.test", "Office"), ("b.test", "Other")] {
        let list = index(domain).send().await.unwrap().error_for_status().unwrap().json::<Value>().await.unwrap();
        assert_eq!(list["maps"].as_object().unwrap().len(), 1);
        assert_eq!(list["maps"][path]["metadata"]["name"], expected);
    }
    assert_eq!(index(".").send().await.unwrap().status(), StatusCode::BAD_REQUEST);
    client
        .delete(format!("{maps}/"))
        .header("x-map-storage-host", "a.test")
        .bearer_auth("token")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert!(!bucket.lock().contains_key(a));
    assert!(bucket.lock().contains_key(b));
}

#[tokio::test]
async fn copy_uses_literal_keys_and_missing_sources_do_not_invalidate_maps() {
    let (maps, state, bucket) = setup().await;
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    let source = "world/Résumé + 100% #1 %20 &.txt";
    let path = format!("{maps}/world/R%C3%A9sum%C3%A9%20%2B%20100%25%20%231%20%2520%20%26.txt");
    http.put(path)
        .bearer_auth("token")
        .header("content-type", "application/octet-stream")
        .body("fixture")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(bucket.lock()[source], b"fixture");
    for (op, from, to, status) in [
        ("copy", source, "copy/a.txt", 201),
        ("move", "copy", "moved", 200),
        ("copy", "missing", "new.wam", 404),
        ("move", "missing", "new.wam", 404),
    ] {
        let before = state.storage.generation(to);
        let response = http
            .post(format!("{maps}/{op}"))
            .bearer_auth("token")
            .json(&json!({"source":from, "destination":to}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), status, "{op} {from}");
        if status == 404 {
            assert_eq!(state.storage.generation(to), before);
        }
    }
    assert_eq!(bucket.lock()["moved/a.txt"], b"fixture");
}

#[cfg(unix)]
#[tokio::test]
async fn sigterm_drains_pending_wam_writes() {
    use crate::harness::{bot, edit, edit_echo};
    use std::process::{Child, Command};
    use std::time::Duration;
    use tokio::sync::Notify;
    use tokio::time::{sleep, timeout};
    use wa_proto::messages::{CreateAreaMessage, edit_map_message::Message};

    struct Server(Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let bucket = Bucket::default();
    bucket.lock().insert("a.wam".into(), WAM.as_bytes().to_vec());
    bucket.lock().insert("a.tmj".into(), TILED_MAP.as_bytes().to_vec());
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let (entered, resume) = (started.clone(), release.clone());
    let app = axum::Router::new().fallback(s3).with_state(bucket.clone()).layer(axum::middleware::from_fn(
        move |request: axum::extract::Request, next: axum::middleware::Next| {
            let (entered, resume) = (entered.clone(), resume.clone());
            async move {
                if request.method() == Method::PUT {
                    entered.notify_one();
                    resume.notified().await;
                }
                next.run(request).await
            }
        },
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let backend = tokio::spawn(async move { axum::serve(listener, app).await });
    // Let the child bind its own ephemeral port. A probe listener would race other tests.
    let log = tempfile::NamedTempFile::new().unwrap();
    let mut server = Server(
        Command::new(env!("CARGO_BIN_EXE_workadventure-server"))
            .env_clear()
            .stdout(log.reopen().unwrap())
            .env("SERVER_HTTP_PORT", "0")
            .env("PUSHER_WS_PORT", "0")
            .env("SERVER_MAP_STORAGE_PORT", "0")
            .env("SECRET_KEY", "test")
            .env("ENABLE_MAP_EDITOR", "true")
            .env("AWS_BUCKET", "maps")
            .env("AWS_URL", endpoint)
            .env("AWS_ACCESS_KEY_ID", "fixture")
            .env("AWS_SECRET_ACCESS_KEY", "fixture")
            .env("DRAIN_TIMEOUT_MS", "5000")
            .env("TOKIO_WORKER_THREADS", "2")
            .spawn()
            .unwrap(),
    );
    let port = timeout(WAIT, async {
        loop {
            let output = std::fs::read_to_string(log.path()).unwrap();
            if let Some(port) = output
                .lines()
                .find(|line| line.contains("HTTP and WebSocket server listening"))
                .and_then(|line| line.split_once("0.0.0.0:"))
                .and_then(|(_, tail)| tail.split(|c: char| !c.is_ascii_digit()).next())
                .and_then(|digits| digits.parse::<u16>().ok())
            {
                assert_ne!(port, 0);
                break port;
            }
            assert!(server.0.try_wait().unwrap().is_none(), "{output}");
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("server did not report its HTTP address");
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let url = format!("http://{addr}");
    timeout(WAIT, async {
        while reqwest::get(format!("{url}/ping")).await.is_err() {
            assert!(server.0.try_wait().unwrap().is_none());
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let (mut editor, mut inbox) = bot(&url, "http://play.test/~/a.wam", "Alice", 100, 100).await;
    for id in ["first", "second"] {
        let area = CreateAreaMessage { id: id.into(), width: 32, height: 32, ..Default::default() };
        editor.send(edit(id, Message::CreateAreaMessage(area))).await.unwrap();
        inbox
            .expect(WAIT, |message| {
                let echo = edit_echo(message).filter(|cmd| cmd.id == id)?;
                assert!(matches!(echo.edit_map_message.as_ref()?.message.as_ref()?, Message::CreateAreaMessage(_)));
                Some(())
            })
            .await
            .unwrap();
        if id == "first" {
            timeout(WAIT, started.notified()).await.unwrap();
        }
    }
    editor.close().await;
    assert!(
        Command::new("sh")
            .args(["-c", r#"kill -TERM "$1""#, "sh", &server.0.id().to_string()])
            .status()
            .unwrap()
            .success()
    );
    timeout(WAIT, async {
        while tokio::net::TcpStream::connect(addr).await.is_ok() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    // The second PUT cannot start until the first has finished after SIGTERM.
    release.notify_one();
    timeout(WAIT, started.notified()).await.expect("shutdown lost the queued WAM revision");
    release.notify_one();
    let status = timeout(WAIT, async {
        loop {
            if let Some(status) = server.0.try_wait().unwrap() {
                break status;
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(status.success());
    let saved: Value = serde_json::from_slice(&bucket.lock()["a.wam"]).unwrap();
    assert_eq!(saved["lastCommandId"], "second");
    assert_eq!(saved["areas"].as_array().unwrap().len(), 2);
    backend.abort();
}

async fn serve_bucket() -> (String, Bucket) {
    let bucket = Bucket::default();
    let app = axum::Router::new().fallback(s3).with_state(bucket.clone());
    (serve_test_app(app).await, bucket)
}

async fn serve_test_app(app: axum::Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    endpoint
}

fn recording_config(endpoint: &str) -> wa_server::config::Config {
    use wa_server::config::{Config, Env};
    Config::load(Env::new(
        [
            ("SECRET_KEY", "test"),
            ("LIVEKIT_RECORDING_S3_BUCKET", "maps"),
            ("LIVEKIT_RECORDING_S3_ENDPOINT", endpoint),
            ("LIVEKIT_RECORDING_S3_REGION", "us-east-1"),
            ("LIVEKIT_RECORDING_S3_ACCESS_KEY", "fixture"),
            ("LIVEKIT_RECORDING_S3_SECRET_KEY", "fixture"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect(),
    ))
    .unwrap()
}

#[tokio::test]
async fn recording_signing_errors_reach_callers_without_breaking_storage() {
    use wa_server::recordings;

    let (endpoint, bucket) = serve_bucket().await;
    let mut config = recording_config(&endpoint);
    config.raw.insert("LIVEKIT_RECORDING_S3_CDN_ENDPOINT".into(), "https://[invalid".into());
    let user = "owner";
    let time = "2026-10-17T09:15:11";
    let base = format!("recording-{time}");
    let filename = format!("{base}.mp4");
    let video = format!("{user}/{filename}");
    bucket.lock().insert(video.clone(), vec![1]);
    let list = recordings::list(&config, user).await.unwrap();
    assert_eq!(list.len(), 1);
    assert!(list[0].poster_url.is_empty());
    assert!(recordings::thumbnails(&config, user, &base).await.unwrap().is_empty());
    bucket.lock().insert(format!("{user}/thumbnail-{time}_1.jpg"), vec![2]);
    let failure = "Could not sign recording URL";
    assert_eq!(recordings::list(&config, user).await.unwrap_err(), failure);
    assert_eq!(recordings::thumbnails(&config, user, &base).await.unwrap_err(), failure);
    assert_eq!(recordings::signed_url(&config, user, &video).await.unwrap_err(), failure);
    assert!(recordings::delete(&config, user, &filename).await);
    assert!(bucket.lock().is_empty());
}

#[tokio::test]
async fn recording_lists_reject_missing_or_repeated_markers_and_follow_the_last_key() {
    use wa_server::recordings;

    let app = axum::Router::new().fallback(axum::routing::get(
        |axum::extract::Query(query): axum::extract::Query<BTreeMap<String, String>>| async move {
            let prefix = &query["prefix"];
            let first = format!("{prefix}recording-2026-10-17T09:15:11.mp4");
            let page = match (prefix.as_str(), query.get("marker")) {
                ("empty/", _) => "<IsTruncated>true</IsTruncated>".to_owned(),
                (_, None) => format!("<IsTruncated>true</IsTruncated><Contents><Key>{first}</Key></Contents>"),
                ("stuck/", Some(_)) => format!("<IsTruncated>true</IsTruncated><NextMarker>{first}</NextMarker>"),
                (_, Some(marker)) if marker == &first => format!(
                    "<IsTruncated>false</IsTruncated><Contents><Key>{prefix}recording-2026-10-18T09:15:11.mp4</Key></Contents>"
                ),
                _ => return StatusCode::BAD_REQUEST.into_response(),
            };
            format!("<ListBucketResult>{page}</ListBucketResult>").into_response()
        },
    ));
    let config = recording_config(&serve_test_app(app).await);
    let list = recordings::list(&config, "paged").await.unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].timestamp, "2026-10-18T09:15:11");
    assert!(recordings::list(&config, "empty").await.is_err());
    assert!(tokio::time::timeout(WAIT, recordings::list(&config, "stuck")).await.unwrap().is_err());
}

async fn recording_session(storage: axum::Router) -> (wa_server::AppState, wa_bot::Bot, wa_bot::Inbox) {
    use crate::harness::bot_with_ids;
    let state = wa_server::AppState::new(recording_config(&serve_test_app(storage).await));
    let play = serve_test_app(wa_server::router(state.clone())).await;
    let token =
        wa_server::jwt::create("test", wa_server::jwt::Claims { identifier: "alice".into(), ..Default::default() });
    let (client, inbox) =
        bot_with_ids(&play, "http://play.test/@/acme/world/lobby", "Alice", 100, 100, token, "tab", "connection").await;
    (state, client, inbox)
}

#[tokio::test]
async fn recording_deletion_rejected_by_the_session_limit_never_reaches_s3() {
    use crate::harness::answer_to;
    use wa_proto::messages::{DeleteRecordingQuery, answer_message::Answer, query_message::Query};

    let bucket = Bucket::default();
    let filename = "recording-2026-10-17T09:15:11.mp4";
    let video = format!("alice/{filename}");
    bucket.lock().insert(video.clone(), vec![1]);
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let blocked = gate.clone();
    let storage = axum::Router::new().fallback(s3).with_state(bucket.clone()).layer(axum::middleware::from_fn(
        move |request: axum::extract::Request, next: axum::middleware::Next| {
            let blocked = blocked.clone();
            async move {
                let _permit = blocked.acquire().await.unwrap();
                next.run(request).await
            }
        },
    ));
    let (state, mut client, mut inbox) = recording_session(storage).await;
    for _ in 0..32 {
        client.query(Query::GetRecordingsQuery(Default::default())).await.unwrap();
    }
    let id = client
        .query(Query::DeleteRecordingQuery(DeleteRecordingQuery { recording_id: filename.into() }))
        .await
        .unwrap();
    let answer = inbox.expect(WAIT, answer_to(id)).await.unwrap();
    assert!(matches!(answer, Answer::Error(e) if e.message == "Too many concurrent queries"));
    gate.add_permits(32);
    tokio::time::timeout(WAIT, state.drain_recordings()).await.unwrap();
    assert!(bucket.lock().contains_key(&video));
    client.close().await;
}

#[tokio::test]
async fn recording_deletion_survives_disconnect_and_finishes_before_shutdown() {
    use futures_util::FutureExt;
    use tokio::sync::Notify;
    use wa_proto::messages::{DeleteRecordingQuery, query_message::Query};

    let bucket = Bucket::default();
    let filename = "recording-2026-10-17T09:15:11.mp4";
    let video = format!("alice/{filename}");
    bucket.lock().insert(video.clone(), vec![1]);
    bucket.lock().insert("alice/thumbnail-2026-10-17T09:15:11_1.jpg".into(), vec![2]);
    let removed = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let gate = axum::middleware::from_fn({
        let (removed, release) = (removed.clone(), release.clone());
        move |request: axum::extract::Request, next: axum::middleware::Next| {
            let (removed, release) = (removed.clone(), release.clone());
            async move {
                let thumbnail = request.method() == Method::DELETE && request.uri().path().ends_with(".jpg");
                let response = next.run(request).await;
                if thumbnail {
                    removed.notify_one();
                    release.notified().await;
                }
                response
            }
        }
    });
    let storage = axum::Router::new().fallback(s3).with_state(bucket.clone()).layer(gate);
    let (state, mut client, _inbox) = recording_session(storage).await;
    client.query(Query::DeleteRecordingQuery(DeleteRecordingQuery { recording_id: filename.into() })).await.unwrap();
    tokio::time::timeout(WAIT, removed.notified()).await.unwrap();
    assert!(state.sessions.contains_key("connection"));
    client.close().await;
    tokio::time::timeout(WAIT, async {
        while state.sessions.contains_key("connection") {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("a pending deletion must not retain the session");
    assert!(bucket.lock().contains_key(&video));
    let mut drain = std::pin::pin!(state.drain_recordings());
    assert!(drain.as_mut().now_or_never().is_none(), "shutdown must wait for the accepted deletion");
    release.notify_one();
    tokio::time::timeout(WAIT, drain).await.unwrap();
    assert!(bucket.lock().is_empty());
}

#[tokio::test]
async fn recording_deletion_keeps_the_video_available_for_retry_after_a_thumbnail_failure() {
    use wa_server::recordings;

    let bucket = Bucket::default();
    let filename = "recording-2026-10-17T09:15:11.mp4";
    bucket.lock().insert(format!("user/{filename}"), vec![1]);
    for frame in 1..=20 {
        bucket.lock().insert(format!("user/thumbnail-2026-10-17T09:15:11_{frame}.jpg"), vec![2]);
    }
    let app = axum::Router::new().fallback(s3).with_state(bucket.clone());
    let denied = app.clone().layer(axum::middleware::from_fn(
        |request: axum::extract::Request, next: axum::middleware::Next| async move {
            if request.method() == Method::DELETE && request.uri().path().ends_with("_1.jpg") {
                return StatusCode::FORBIDDEN.into_response();
            }
            next.run(request).await
        },
    ));
    let config = recording_config(&serve_test_app(denied).await);
    assert!(!recordings::delete(&config, "user", filename).await);
    assert_eq!(recordings::list(&config, "user").await.unwrap().len(), 1);
    let retry = recording_config(&serve_test_app(app).await);
    assert!(recordings::delete(&retry, "user", filename).await);
    assert!(bucket.lock().is_empty());
}

#[tokio::test]
async fn simultaneous_recordings_keep_separate_videos_and_frames_alongside_legacy_files() {
    use wa_server::recordings;
    let (endpoint, bucket) = serve_bucket().await;
    let config = recording_config(&endpoint);
    let time = "2026-10-17T09:15:11";
    let first = format!("{time}-{}", uuid::Uuid::new_v4());
    let second = format!("{time}-{}", uuid::Uuid::new_v4());
    for id in [time, &first, &second] {
        bucket.lock().insert(format!("user/recording-{id}.mp4"), vec![1]);
        bucket.lock().insert(format!("user/thumbnail-{id}_1.jpg"), vec![2]);
    }
    let list = recordings::list(&config, "user").await.unwrap();
    assert_eq!(list.len(), 3);
    for id in [time, &first, &second] {
        let base = format!("recording-{id}");
        let recording = list.iter().find(|item| item.base_filename == base).unwrap();
        assert_eq!(recording.timestamp, time);
        let video = recording.video_file.as_ref().unwrap();
        assert_eq!(video.filename, format!("{base}.mp4"));
        assert!(recordings::signed_url(&config, "user", &video.key).await.is_ok());
        let frames = recordings::thumbnails(&config, "user", &base).await.unwrap();
        assert_eq!(frames.len(), 1);
        let expected = format!("thumbnail-{id}_1.jpg").replace(':', "%3A");
        assert!(frames[0].contains(&expected) && recording.poster_url.contains(&expected));
    }
    assert!(recordings::delete(&config, "user", &format!("recording-{first}.mp4")).await);
    let remaining = bucket.lock();
    assert_eq!(remaining.len(), 4);
    assert!(remaining.keys().all(|key| !key.contains(&first)));
}

#[tokio::test]
async fn recording_keys_are_parsed_relative_to_their_owner() {
    use wa_server::recordings;

    let (endpoint, bucket) = serve_bucket().await;
    let config = recording_config(&endpoint);
    let user = "recording-team@example.org";
    let time = "2026-10-17T09:15:11";
    let filename = format!("recording-{time}.mp4");
    let video = format!("{user}/{filename}");
    let other = format!("other/{filename}");
    for key in [
        video.clone(),
        other.clone(),
        format!("{user}/thumbnail-{time}_1.jpg"),
        format!("{user}/thumbnail-{time}_2.jpg"),
        format!("{user}/thumbnail-{time}_10.jpg"),
    ] {
        bucket.lock().insert(key, vec![1]);
    }
    let auxiliary = [
        format!("{video}.json"),
        format!("{user}/archive/{filename}"),
        format!("{user}/thumbnail-{time}_3.json"),
        format!("{user}/thumbnail-{time}_poster.jpg"),
        format!("{user}/recording-2026-10-18T09:15:11.mp4.partial"),
    ];
    for key in &auxiliary {
        bucket.lock().insert(key.clone(), vec![2]);
    }
    let list = recordings::list(&config, user).await.unwrap();
    assert_eq!(list.len(), 1);
    let recording = &list[0];
    let file = recording.video_file.as_ref().unwrap();
    assert_eq!(file.key, video);
    assert_eq!(file.filename, filename);
    assert!(recording.poster_url.contains("_2.jpg?"));
    let previews = recordings::thumbnails(&config, user, &recording.base_filename).await.unwrap();
    assert_eq!(previews.len(), 2);
    assert!(previews[0].contains("_2.jpg?") && previews[1].contains("_10.jpg?"));
    for key in &auxiliary {
        let name = key.strip_prefix(&format!("{user}/")).unwrap();
        assert!(!recordings::delete(&config, user, name).await);
        assert!(recordings::signed_url(&config, user, key).await.is_err());
    }
    assert!(!recordings::delete(&config, user, &recording.base_filename).await);
    assert!(recordings::delete(&config, user, &filename).await);
    assert!(!recordings::delete(&config, user, &filename).await);
    let remaining = bucket.lock();
    assert!(remaining.contains_key(&other));
    assert!(auxiliary.iter().all(|key| remaining.contains_key(key)));
    assert_eq!(remaining.len(), auxiliary.len() + 1);
}

#[tokio::test]
async fn concurrent_s3_patches_never_replace_a_newer_version() {
    let snapshot = Arc::new(tokio::sync::Barrier::new(2));
    let stored = Arc::new(Mutex::new((1u32, WAM.as_bytes().to_vec())));
    let bucket = stored.clone();
    let endpoint =
        serve_test_app(axum::Router::new().fallback(move |method: Method, headers: HeaderMap, body: Bytes| {
            let snapshot = snapshot.clone();
            let stored = stored.clone();
            async move {
                if method == Method::GET {
                    let (revision, data) = stored.lock().clone();
                    if revision == 1 {
                        snapshot.wait().await;
                    }
                    return ([(header::ETAG, format!("\"{revision}\""))], data).into_response();
                }
                assert_eq!(method, Method::PUT);
                let mut current = stored.lock();
                if headers
                    .get(header::IF_MATCH)
                    .is_some_and(|tag| tag.to_str().unwrap() != format!("\"{}\"", current.0))
                {
                    return (StatusCode::PRECONDITION_FAILED, "<Error><Code>PreconditionFailed</Code></Error>")
                        .into_response();
                }
                current.0 += 1;
                current.1 = payload(&headers, &body);
                ([(header::ETAG, format!("\"{}\"", current.0))], "").into_response()
            }
        }))
        .await;
    let (left, _) = map_server(&endpoint, false).await;
    let (right, _) = map_server(&endpoint, false).await;
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    let patch = |server: &str, name: &str| {
        http.patch(format!("{server}/shared.wam"))
            .bearer_auth("token")
            .json(&json!([{"op":"add","path":format!("/metadata/{name}"),"value":true}]))
            .send()
    };
    let (a, b) = tokio::join!(patch(&left, "left"), patch(&right, "right"));
    let (a, b) = (a.unwrap().status(), b.unwrap().status());
    let (retry, field) = match (a, b) {
        (StatusCode::OK, StatusCode::CONFLICT) => (&right, "right"),
        (StatusCode::CONFLICT, StatusCode::OK) => (&left, "left"),
        _ => panic!("expected a conflict between concurrent writes, received {a} and {b}"),
    };
    assert_eq!(patch(retry, field).await.unwrap().status(), 200);
    let saved: Value = serde_json::from_slice(&bucket.lock().1).unwrap();
    assert_eq!(saved["metadata"]["left"], true);
    assert_eq!(saved["metadata"]["right"], true);
}

#[tokio::test]
async fn s3_custom_entities_create_images_once_and_update_the_observed_collection() {
    use wa_proto::messages::UploadEntityMessage;
    use wa_server::custom_entities::upload;
    let (_, state, bucket) = setup().await;
    let lamp = UploadEntityMessage {
        id: "lamp".into(),
        name: "Lamp".into(),
        owner_id: Some("alice".into()),
        image_path: "lamp.png".into(),
        file: vec![1, 2].into(),
        ..Default::default()
    };
    let desk = UploadEntityMessage {
        id: "desk".into(),
        name: "Desk".into(),
        owner_id: Some("bob".into()),
        image_path: "desk.png".into(),
        file: vec![3].into(),
        ..Default::default()
    };
    let storage = &state.storage;
    upload(storage, "", &lamp).await.unwrap();
    upload(storage, "", &lamp).await.unwrap();
    let collision = UploadEntityMessage { id: lamp.id.clone(), ..desk.clone() };
    assert!(upload(storage, "", &collision).await.is_err());
    assert!(!bucket.lock().contains_key("assets/entities/desk.png"));
    upload(storage, "", &desk).await.unwrap();
    let objects = bucket.lock();
    assert_eq!(objects["assets/entities/lamp.png"], [1, 2]);
    assert_eq!(objects["assets/entities/desk.png"], [3]);
    let index: Value = serde_json::from_slice(&objects["assets/entities/entities.json"]).unwrap();
    assert_eq!(index["collection"].as_array().unwrap().len(), 2);
    assert_eq!(index["collection"][0]["ownerId"], "alice");
    assert_eq!(index["collection"][1]["ownerId"], "bob");
}

#[tokio::test]
async fn simultaneous_s3_custom_entity_uploads_merge_distinct_entries() {
    use wa_proto::messages::UploadEntityMessage;
    use wa_server::custom_entities::upload;
    let bucket = Bucket::default();
    let both_missing = Arc::new(tokio::sync::Barrier::new(2));
    let app = axum::Router::new()
        .fallback(move |state: State<Bucket>, method: Method, uri: Uri, headers: HeaderMap, body: Bytes| {
            let barrier = both_missing.clone();
            async move {
                let reading = method == Method::GET && uri.path().ends_with("/entities.json");
                let response = s3(state, method, uri, headers, body).await;
                if reading && response.status() == StatusCode::NOT_FOUND {
                    barrier.wait().await;
                }
                response
            }
        })
        .with_state(bucket.clone());
    let endpoint = serve_test_app(app).await;
    let (_, a) = map_server(&endpoint, false).await;
    let (_, b) = map_server(&endpoint, false).await;
    let item = |name: &str| UploadEntityMessage {
        id: name.into(),
        owner_id: Some(name.into()),
        image_path: format!("{name}.png"),
        file: name.as_bytes().to_vec().into(),
        ..Default::default()
    };
    let (lamp, desk) = (item("lamp"), item("desk"));
    let (left, right) = tokio::join!(upload(&a.storage, "", &lamp), upload(&b.storage, "", &desk));
    left.unwrap();
    right.unwrap();
    let objects = bucket.lock();
    let index: Value = serde_json::from_slice(&objects["assets/entities/entities.json"]).unwrap();
    let entries = index["collection"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    for name in ["lamp", "desk"] {
        assert!(entries.iter().any(|e| e["id"] == name && e["ownerId"] == name));
        assert_eq!(objects[&format!("assets/entities/{name}.png")], name.as_bytes());
    }
}

#[tokio::test]
async fn public_map_list_excludes_private_and_unaddressable_s3_keys_within_each_tenant() {
    let (maps, _, bucket) = setup_scoped(true).await;
    for key in [
        "a.test/PRIVATE/draft.wam",
        "a.test/office/private/ok.wam",
        "a.test/private.wam",
        "a.test/.wa-upload-test/draft.wam",
        r"a.test/bad\slash.wam",
        "b.test/office.wam",
    ] {
        bucket.lock().insert(key.into(), WAM.as_bytes().to_vec());
    }
    let list: Value = reqwest::Client::new()
        .get(format!("{maps}/maps"))
        .header("host", "a.test:8443")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let maps = list["maps"].as_object().unwrap();
    assert_eq!(maps.len(), 2, "{maps:?}");
    assert!(maps.contains_key("office/private/ok.wam"));
    assert!(maps.contains_key("private.wam"));
}

#[tokio::test]
async fn a_failed_bucket_listing_fails_the_probe_and_the_map_list_until_it_recovers() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let outage = std::sync::Arc::new(AtomicBool::new(true));
    let down = outage.clone();
    let bucket = Bucket::default();
    bucket.lock().insert("office.wam".into(), WAM.as_bytes().to_vec());
    let app = axum::Router::new().fallback(s3).with_state(bucket).layer(axum::middleware::from_fn(
        move |request: axum::extract::Request, next: axum::middleware::Next| {
            let down = down.load(Ordering::SeqCst);
            async move {
                if down {
                    return (StatusCode::FORBIDDEN, "<Error><Code>AccessDenied</Code></Error>").into_response();
                }
                next.run(request).await
            }
        },
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let (maps, _) = map_server(&endpoint, false).await;
    let get = async |path: &str| {
        let response = reqwest::get(format!("{maps}{path}")).await.unwrap();
        (response.status().as_u16(), response.text().await.unwrap())
    };
    assert_eq!(get("/ping").await, (503, "S3 unreachable".into()));
    assert_eq!(get("/maps").await, (502, String::new()));
    outage.store(false, Ordering::SeqCst);
    assert_eq!(get("/ping").await, (200, "pong".into()));
    let (status, list) = get("/maps").await;
    assert_eq!(status, 200);
    assert!(serde_json::from_str::<Value>(&list).unwrap()["maps"]["office.wam"].is_object());
}

#[tokio::test]
async fn a_desk_owner_cannot_use_the_files_of_another_map_in_the_bucket() {
    use crate::harness::{bot_with_ids, edit, edit_echo};
    use pb::edit_map_message::Message as E;
    use wa_proto::messages as pb;
    use wa_server::jwt::{Claims, create};
    use wa_server::wire::json_to;

    let (endpoint, bucket) = serve_bucket().await;
    let map = |properties: Value| {
        let mut map: Value = serde_json::from_str(WAM).unwrap();
        map["areas"] = json!([{"id":"area","name":"area","x":0,"y":0,"width":100,"height":100,"visible":true,
            "properties":properties}]);
        map.to_string().into_bytes()
    };
    let plans = json!({"id":"vault","type":"openFile","name":"plans.pdf",
        "link":"http://maps.test/private/files/plans-vault.pdf"});
    let desk = json!({"id":"desk","type":"personalAreaPropertyData","accessClaimMode":"static","allowedTags":[],
        "ownerId":"alice"});
    bucket.lock().extend([
        ("office.wam".to_owned(), map(json!([desk]))),
        ("annex.wam".to_owned(), map(json!([plans]))),
        ("private/files/plans-vault.pdf".to_owned(), b"original".to_vec()),
    ]);
    let (server, _, _state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("ENABLE_MAP_EDITOR", "true"),
        ("MAP_EDITOR_ALLOW_ALL_USERS", "false"),
        ("AWS_BUCKET", "maps"),
        ("AWS_ACCESS_KEY_ID", "fixture"),
        ("AWS_SECRET_ACCESS_KEY", "fixture"),
        ("AWS_URL", &endpoint),
    ])
    .await;
    let token = create("test", Claims { identifier: "alice".into(), ..Default::default() });
    let room = "http://play.test/~/office.wam";
    let (mut alice, mut inbox) = bot_with_ids(&server, room, "Alice", 50, 50, token, "desk", "first").await;
    let upload = |property: &str| {
        E::UploadFileMessage(pb::UploadFileMessage {
            name: "plans.pdf".into(),
            property_id: property.into(),
            file: b"mine".to_vec().into(),
            ..Default::default()
        })
    };
    let attach = E::CreateEntityMessage(pb::CreateEntityMessage {
        id: "chair".into(),
        x: 20,
        y: 20,
        prefab_id: "chair".into(),
        collection_name: "office".into(),
        properties: vec![json_to(&plans)],
        ..Default::default()
    });
    for (id, message, accepted) in
        [("replace", upload("vault"), false), ("attach", attach, false), ("add", upload("new"), true)]
    {
        alice.send(edit(id, message)).await.unwrap();
        let echo = inbox.expect(WAIT, |m| edit_echo(m).filter(|c| c.id == id).cloned()).await.unwrap();
        let reply = echo.edit_map_message.unwrap().message.unwrap();
        assert_eq!(!matches!(reply, E::ErrorCommandMessage(_)), accepted, "{id}");
    }
    let objects = bucket.lock();
    assert_eq!(objects["private/files/plans-vault.pdf"], b"original");
    assert_eq!(objects["private/files/plans-new.pdf"], b"mine");
}
