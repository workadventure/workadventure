use super::*;

#[tokio::test]
async fn s3_stream_holds_the_permit_until_consumed_or_dropped() {
    let capacity = std::sync::Arc::new(tokio::sync::Semaphore::new(1));
    let file = || {
        GetObjectOutput::builder()
            .body(vec![1u8, 2, 3].into())
            .content_type("audio/example")
            .content_length(3)
            .content_range("bytes 2-4/10")
            .build()
    };
    let permit = capacity.clone().try_acquire_owned().unwrap();
    let response = object_response("/audio.custom", &HeaderMap::new(), file(), permit, Duration::from_secs(1));
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "audio/example");
    assert_eq!(response.headers()[header::CONTENT_RANGE], "bytes 2-4/10");
    assert_eq!(response.headers()[header::CONTENT_LENGTH], "3");
    assert_eq!(capacity.available_permits(), 0);
    let bytes = axum::body::to_bytes(response.into_body(), 3).await.unwrap();
    assert_eq!(&bytes[..], &[1, 2, 3]);
    let permit = capacity.clone().try_acquire_owned().unwrap();
    let response = object_response("/scene.tmj", &HeaderMap::new(), file(), permit, Duration::from_secs(1));
    assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json; charset=utf-8");
    drop(response);
    assert_eq!(capacity.available_permits(), 1);
}

#[tokio::test]
async fn s3_weak_etag_lists_are_forwarded_and_checked_when_the_provider_ignores_them() {
    let mut headers = HeaderMap::new();
    headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static(r#"W/"old", W/"current""#));
    let tags = request_tags(&headers);
    assert_eq!(tags.as_deref(), Some(r#""old", "current""#));
    let capacity = std::sync::Arc::new(tokio::sync::Semaphore::new(1));
    let object = GetObjectOutput::builder().e_tag(r#""current""#).content_length(12).build();
    let permit = capacity.clone().try_acquire_owned().unwrap();
    let response = object_response("/scene.tmj", &headers, object, permit, Duration::from_secs(1));
    assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(response.headers()[header::ETAG], r#""current""#);
    assert!(!response.headers().contains_key(header::CONTENT_LENGTH));
    assert_eq!(capacity.available_permits(), 1);
    assert!(axum::body::to_bytes(response.into_body(), 0).await.unwrap().is_empty());
}

#[tokio::test]
async fn stalled_s3_download_fails_and_releases_capacity_for_the_next_request() {
    use futures_util::StreamExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let mock = axum::Router::new()
        .route(
            "/maps/stalled",
            axum::routing::get(|| async {
                let first = stream::once(async { Ok::<_, std::io::Error>("a") });
                ([(header::CONTENT_LENGTH, "2")], Body::from_stream(first.chain(stream::pending())))
            }),
        )
        .route("/maps/next", axum::routing::get(|| async { "ok" }));
    let server = tokio::spawn(async move { axum::serve(listener, mock).await });
    let vars = [
        ("SECRET_KEY", "test"),
        ("AWS_ACCESS_KEY_ID", "example"),
        ("AWS_SECRET_ACCESS_KEY", "example"),
        ("AWS_BUCKET", "maps"),
        ("AWS_URL", &endpoint),
        ("S3_MAX_PARALLEL_REQUESTS", "1"),
        ("S3_REQUEST_TIMEOUT", "500"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect();
    let config = crate::config::Config::load(crate::config::Env::new(vars)).unwrap();
    let storage = super::super::objects::Objects::from_config(&config).unwrap();
    let headers = HeaderMap::new();
    let response = serve_object(&storage, "stalled", &Method::GET, &headers).await.unwrap();
    let mut chunks = response.into_body().into_data_stream();
    assert_eq!(chunks.next().await.unwrap().unwrap(), "a");
    let error = tokio::time::timeout(Duration::from_secs(3), chunks.next()).await.unwrap().unwrap().unwrap_err();
    assert!(error.to_string().contains("timed out"), "{error}");
    // Keep the failed body alive. A new request must already be able to take the only slot.
    let next = tokio::time::timeout(Duration::from_secs(3), storage.get("next")).await.unwrap().unwrap();
    assert_eq!(next, b"ok");
    server.abort();
}

async fn bucket_with_a_large_file(
    parallel_requests: &str,
    request_timeout: &str,
) -> super::super::objects::Objects {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let mock = axum::Router::new()
        .route("/maps/large", axum::routing::get(|| async { vec![0_u8; 8 * 1024 * 1024] }))
        .route("/maps/next", axum::routing::get(|| async { "ok" }))
        .fallback(|| async { "<ListBucketResult><IsTruncated>false</IsTruncated></ListBucketResult>" });
    tokio::spawn(async move { axum::serve(listener, mock).await });
    let vars = [
        ("SECRET_KEY", "test"),
        ("AWS_ACCESS_KEY_ID", "example"),
        ("AWS_SECRET_ACCESS_KEY", "example"),
        ("AWS_BUCKET", "maps"),
        ("AWS_URL", &endpoint),
        ("S3_MAX_PARALLEL_REQUESTS", parallel_requests),
        ("S3_REQUEST_TIMEOUT", request_timeout),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect();
    let config = crate::config::Config::load(crate::config::Env::new(vars)).unwrap();
    super::super::objects::Objects::from_config(&config).unwrap()
}

#[tokio::test]
async fn a_client_that_stops_reading_gives_its_s3_slot_back() {
    use futures_util::StreamExt;
    let storage = bucket_with_a_large_file("1", "500").await;
    let response = serve_object(&storage, "large", &Method::GET, &HeaderMap::new()).await.unwrap();
    let mut chunks = response.into_body().into_data_stream();
    chunks.next().await.unwrap().unwrap();
    let next = tokio::time::timeout(Duration::from_secs(3), storage.get("next")).await;
    assert_eq!(next.expect("the idle download still holds the only slot").unwrap(), b"ok");
    // The client learns that its file is incomplete.
    assert!(chunks.next().await.unwrap().is_err());

    // A client that reads slowly, but does read, gets the whole file.
    let response = serve_object(&storage, "large", &Method::GET, &HeaderMap::new()).await.unwrap();
    let mut chunks = response.into_body().into_data_stream();
    let mut size = 0;
    for pause in (0..4).map(|_| 200).chain(std::iter::repeat(0)) {
        tokio::time::sleep(Duration::from_millis(pause)).await;
        let Some(chunk) = chunks.next().await else { break };
        size += chunk.unwrap().len();
    }
    assert_eq!(size, 8 * 1024 * 1024);
}

#[tokio::test]
async fn downloads_leave_s3_slots_for_rooms_saves_and_health_checks() {
    let storage = bucket_with_a_large_file("4", "60000").await;
    let headers = HeaderMap::new();
    let mut open = Vec::new();
    while let Ok(response) =
        tokio::time::timeout(Duration::from_secs(1), serve_object(&storage, "large", &Method::GET, &headers)).await
    {
        open.push(response.unwrap());
    }
    assert!(open.len() >= 2, "only {} downloads at once", open.len());
    let next = tokio::time::timeout(Duration::from_secs(3), storage.get("next")).await;
    assert_eq!(next.expect("downloads hold every slot").unwrap(), b"ok");
    assert!(tokio::time::timeout(Duration::from_secs(3), storage.health()).await.unwrap());
    // A finished download makes room for the next one.
    open.pop();
    let next = serve_object(&storage, "next", &Method::GET, &headers);
    assert!(tokio::time::timeout(Duration::from_secs(3), next).await.unwrap().is_ok());
}

#[tokio::test]
async fn s3_missing_assets_are_not_cached_and_failed_listings_do_not_report_empty_maps() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let mock =
        axum::Router::new().fallback(|| async { (StatusCode::NOT_FOUND, "<Error><Code>NoSuchKey</Code></Error>") });
    let server = tokio::spawn(async move { axum::serve(listener, mock).await });
    let vars = [
        ("SECRET_KEY", "test"),
        ("AWS_ACCESS_KEY_ID", "example"),
        ("AWS_SECRET_ACCESS_KEY", "example"),
        ("AWS_BUCKET", "maps"),
        ("AWS_URL", &endpoint),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect();
    let state = AppState::new(crate::config::Config::load(crate::config::Env::new(vars)).unwrap());
    let path = "/image-12345678.png";
    let response = serve(&state, path, path, &Method::GET, &HeaderMap::new()).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let response = maps(State(state), HeaderMap::new()).await;
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    server.abort();
}

#[test]
fn a_multibyte_name_is_not_mistaken_for_a_hash_and_does_not_panic() {
    assert!(!immutable("aé0123456.png"));
    assert!(!immutable("ééééé.png"));
    assert!(immutable("tiles-0123abcd.png"));
}

#[test]
fn uploaded_documents_sounds_and_static_assets_have_their_mime_types() {
    assert_eq!(content_type("private/files/document.BMP"), "image/bmp");
    assert_eq!(content_type("assets/sounds/music.m4a"), "audio/mp4");
    assert_eq!(content_type("assets/sounds/music.flac"), "audio/x-flac");
    assert_eq!(content_type("favicon.ico"), "image/vnd.microsoft.icon");
    assert_eq!(content_type("assets/Module.WASM"), "application/wasm");
    assert_eq!(content_type("captions.vtt"), "text/vtt");
    assert_eq!(content_type("asset.unknown-format"), "application/octet-stream");
    assert_eq!(content_type("index.htm"), "text/html; charset=utf-8");
}

#[tokio::test]
async fn map_ui_serves_the_normalized_root_assets_and_prefixed_deep_links() {
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    tokio::fs::create_dir(&root).await.unwrap();
    tokio::fs::write(root.join("index.html"), "<head></head>").await.unwrap();
    tokio::fs::write(root.join("app.js"), "export {}").await.unwrap();
    for path in ["/ui", "/ui/index.html", "/ui/maps/edit"] {
        let response = ui(&root, path, "/map-storage").await.unwrap();
        assert_eq!(response.headers()[header::CONTENT_TYPE], "text/html; charset=utf-8");
        let html = axum::body::to_bytes(response.into_body(), 256).await.unwrap();
        assert_eq!(html, r#"<head><base href="&#x2F;map-storage/ui/"></head>"#);
    }
    let js = ui(&root, "/ui/app.js", "").await.unwrap();
    assert_eq!(js.headers()[header::CONTENT_TYPE], "application/javascript; charset=utf-8");
    assert_eq!(axum::body::to_bytes(js.into_body(), 256).await.unwrap(), "export {}");
    assert!(ui(&root, "/ui-other", "").await.is_none());
    assert!(ui(&root, "/ui/../outside", "").await.is_none());
    tokio::fs::remove_dir_all(root).await.unwrap();
}

#[test]
fn tsj_tilesets_are_served_as_json() {
    assert_eq!(content_type("maps/tiles.tsj"), "application/json; charset=utf-8");
}

#[test]
fn overlapping_adjacent_and_unsatisfiable_ranges_combine_before_selection() {
    assert_eq!(byte_range("bytes=6-7,0-1, 2-4,4-5,1-3", 10), Ranged::Part(0, 7));
    assert_eq!(byte_range("bytes=10-,4-6,5-5,-3", 10), Ranged::Part(4, 9));
    assert_eq!(byte_range("bytes=0-2,4-8,2-2", 10), Ranged::Whole);
    assert_eq!(byte_range("bytes=10-,9-2,-0", 10), Ranged::Unsatisfiable);
    assert_eq!(byte_range("bytes=0-,-2", 0), Ranged::Unsatisfiable);
}

#[tokio::test]
async fn disk_downloads_stream_the_selected_version_in_bounded_chunks() {
    use futures_util::StreamExt;
    let dir = tempfile::tempdir().unwrap();
    let vars = [("SECRET_KEY", "test"), ("STORAGE_DIRECTORY", dir.path().to_str().unwrap())]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
    let state = AppState::new(crate::config::Config::load(crate::config::Env::new(vars)).unwrap());
    let name = "clip.mp4";
    let path = dir.path().join(name);
    let data: Vec<u8> = (0..300_000).map(|i| (i % 251) as u8).collect();
    for (range, expected) in [(None, &data[..]), (Some("bytes=121-230000"), &data[121..=230000])] {
        tokio::fs::write(&path, &data).await.unwrap();
        let mut headers = HeaderMap::new();
        if let Some(range) = range {
            headers.insert(header::RANGE, HeaderValue::from_static(range));
        }
        let response = serve(&state, name, name, &Method::GET, &headers).await;
        assert_eq!(response.headers()[header::CONTENT_LENGTH], expected.len().to_string());
        let replacement = dir.path().join("replacement");
        tokio::fs::write(&replacement, "new").await.unwrap();
        tokio::fs::rename(replacement, &path).await.unwrap();
        let mut received = Vec::new();
        let mut body = response.into_body().into_data_stream();
        while let Some(chunk) = body.next().await {
            let chunk = chunk.unwrap();
            assert!(chunk.len() <= 64 * 1024, "buffered {} bytes", chunk.len());
            received.extend_from_slice(&chunk);
        }
        assert_eq!(received.len(), expected.len());
        assert!(received == expected);
    }
}

#[tokio::test]
async fn if_range_requires_an_exact_verifiable_date_before_sending_any_partial_response() {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    tokio::fs::create_dir(&dir).await.unwrap();
    tokio::fs::write(dir.join("clip.mp4"), b"0123456789").await.unwrap();
    let vars = [("SECRET_KEY", "test"), ("STORAGE_DIRECTORY", dir.to_str().unwrap())]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
    let state = AppState::new(crate::config::Config::load(crate::config::Env::new(vars)).unwrap());
    let path = "clip.mp4";
    let mut headers = HeaderMap::new();
    let response = serve(&state, path, path, &Method::GET, &headers).await;
    let current = response.headers()[header::LAST_MODIFIED].clone();
    let weak = response.headers()[header::ETAG].clone();
    headers.insert(header::RANGE, HeaderValue::from_static("bytes=2-6"));
    assert_eq!(requested_range(&headers, &HeaderMap::new()), Some("bytes=2-6"));
    headers.insert(header::IF_RANGE, current);
    assert_eq!(requested_range(&headers, &HeaderMap::new()), None);
    headers.insert(header::RANGE, HeaderValue::from_static("bytes=-4096"));
    let suffix = serve(&state, path, path, &Method::GET, &headers).await;
    assert_eq!(suffix.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(suffix.headers()[header::CONTENT_RANGE], "bytes 0-9/10");
    assert_eq!(axum::body::to_bytes(suffix.into_body(), 10).await.unwrap(), "0123456789");
    headers.insert(header::RANGE, HeaderValue::from_static("bytes=4-6,2-3"));
    let partial = serve(&state, path, path, &Method::GET, &headers).await;
    assert_eq!(partial.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(partial.headers()[header::CONTENT_RANGE], "bytes 2-6/10");
    assert_eq!(axum::body::to_bytes(partial.into_body(), 10).await.unwrap(), "23456");
    for validator in [
        weak,
        HeaderValue::from_static("Thu, 01 Jan 1970 00:00:00 GMT"),
        HeaderValue::from_static("Fri, 01 Jan 2100 00:00:00 GMT"),
        HeaderValue::from_static("unknown"),
    ] {
        headers.insert(header::IF_RANGE, validator);
        let whole = serve(&state, path, path, &Method::GET, &headers).await;
        assert_eq!(whole.status(), StatusCode::OK);
        assert!(!whole.headers().contains_key(header::CONTENT_RANGE));
        assert_eq!(axum::body::to_bytes(whole.into_body(), 10).await.unwrap(), "0123456789");
    }
    headers.insert(header::RANGE, HeaderValue::from_static("bytes=999-"));
    assert_eq!(serve(&state, path, path, &Method::GET, &headers).await.status(), StatusCode::OK);
    tokio::fs::remove_dir_all(dir).await.unwrap();
}

#[test]
fn a_single_byte_range_is_bounded_by_the_file_size() {
    assert_eq!(byte_range("bytes=0-", 10), Ranged::Part(0, 9));
    assert_eq!(byte_range("bytes=2-4", 10), Ranged::Part(2, 4));
    assert_eq!(byte_range("bytes=5-100", 10), Ranged::Part(5, 9));
    assert_eq!(byte_range("bytes=-3", 10), Ranged::Part(7, 9));
    assert_eq!(byte_range("bytes=10-", 10), Ranged::Unsatisfiable);
    assert_eq!(byte_range("bytes=4-2", 10), Ranged::Unsatisfiable);
    assert_eq!(byte_range("bytes=-20", 10), Ranged::Part(0, 9));
    assert_eq!(byte_range("bytes=-0", 10), Ranged::Unsatisfiable);
    assert_eq!(byte_range("bytes=-20", 0), Ranged::Unsatisfiable);
    assert_eq!(byte_range("bytes=-99999999999999999999999", 10), Ranged::Part(0, 9));
    assert_eq!(byte_range("bytes=3-99999999999999999999999", 10), Ranged::Part(3, 9));
    assert_eq!(byte_range("bytes=0-1,5-6", 10), Ranged::Whole);
    assert_eq!(byte_range("items=0-1", 10), Ranged::Whole);
}

#[tokio::test]
async fn range_reads_only_the_requested_bytes() {
    use std::io::{Seek, Write};
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(b"0123456789").unwrap();
    let reader = tokio::fs::File::from_std(file.try_clone().unwrap());
    let body = disk_body(reader, Ranged::Part(2, 4), 3).await.unwrap();
    assert_eq!(file.stream_position().unwrap(), 2);
    assert_eq!(axum::body::to_bytes(body, 3).await.unwrap(), "234");
    assert_eq!(file.stream_position().unwrap(), 5);
}

#[tokio::test]
async fn dropping_a_disk_response_stops_reads_and_truncation_fails_the_body() {
    use futures_util::StreamExt;
    use std::io::Seek;
    let mut file = tempfile::tempfile().unwrap();
    file.set_len(3 * DISK_CHUNK as u64).unwrap();
    let reader = tokio::fs::File::from_std(file.try_clone().unwrap());
    let mut chunks = disk_body(reader, Ranged::Whole, 3 * DISK_CHUNK).await.unwrap().into_data_stream();
    assert_eq!(chunks.next().await.unwrap().unwrap().len(), DISK_CHUNK);
    drop(chunks);
    assert_eq!(file.stream_position().unwrap(), DISK_CHUNK as u64);

    let reader = tokio::fs::File::from_std(file.try_clone().unwrap());
    let body = disk_body(reader, Ranged::Part(0, 9), 10).await.unwrap();
    file.set_len(4).unwrap();
    assert!(axum::body::to_bytes(body, 10).await.is_err());
}

#[test]
fn only_static_assets_with_hashes_or_uuids_are_immutable() {
    assert!(immutable("immutable.a45b7e8f.js"));
    assert!(immutable("x-0123abcd.png"));
    assert!(immutable("img-123e4567-e89b-12d3-a456-426614174000.png"));
    assert!(!immutable("scene-0123abcd.tmj"));
    assert!(!immutable("doc-123e4567-e89b-12d3-a456-426614174000.pdf"));
    assert!(!immutable("music-123e4567-e89b-12d3-a456-426614174000.mp3"));
    assert!(!immutable("normal-file.js"));
    assert!(!immutable("a45b7e8f.js"));
}

#[test]
fn a_private_file_is_found_with_the_read_tags_of_its_area() {
    let wam = json!({"areas": [{"properties": [
        {"type": "openFile", "link": "http://maps.test:8880/private/files/a%20b-1.pdf"},
        {"type": "restrictedRightsPropertyData", "readTags": ["admin"], "writeTags": []}
    ]}], "entities": {"e": {"properties": [{"type": "openFile", "link": "http://maps.test/private/files/c.pdf"}]}}});
    let origin = reqwest::Url::parse("http://maps.test:8880/main.wam").unwrap();
    assert_eq!(find_file(&wam, &origin, "/private/files/c.pdf"), None);
    assert_eq!(find_file(&wam, &origin, "/private/files/a b-1.pdf"), Some(vec!["admin".to_owned()]));
    let origin = reqwest::Url::parse("http://maps.test/main.wam").unwrap();
    assert_eq!(find_file(&wam, &origin, "/private/files/c.pdf"), Some(vec![]));
    assert_eq!(find_file(&wam, &origin, "/private/files/x.pdf"), None);
}

#[tokio::test]
async fn missing_file_returns_404_with_no_store_cache_control() {
    let dir = std::env::temp_dir().join(format!("wa-rust-404-nostore-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let vars: std::collections::HashMap<String, String> =
        [("SECRET_KEY", "test"), ("STORAGE_DIRECTORY", dir.to_str().unwrap())]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
    let state = AppState::new(crate::config::Config::load(crate::config::Env::new(vars)).unwrap());
    let resp = serve(
        &state,
        "/img-123e4567-e89b-12d3-a456-426614174000.png",
        "/img-123e4567-e89b-12d3-a456-426614174000.png",
        &Method::GET,
        &HeaderMap::new(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    assert_eq!(resp.headers().get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()), Some("no-store"));
    let _ = std::fs::remove_dir_all(&dir);
}
