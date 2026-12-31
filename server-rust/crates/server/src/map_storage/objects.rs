//! Map storage uses its own S3 bucket and concurrency limits, independent of recordings.
#[cfg(test)]
mod live;
mod publish;

use std::sync::atomic::{AtomicU64, Ordering};
use std::{io, sync::Arc, time::Duration};

use aws_sdk_s3::Client;
use aws_sdk_s3::config::{BehaviorVersion, Builder, Credentials, Region, timeout::TimeoutConfig};
use aws_sdk_s3::operation::get_object::GetObjectOutput;
use aws_sdk_s3::operation::head_object::HeadObjectOutput;
use axum::http::StatusCode;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::timeout;

use crate::config::Config;

pub(crate) struct Objects {
    client: Client,
    writer: Client,
    builder: Builder,
    bucket: String,
    coordinated: bool,
    writes: AtomicU64,
    requests: Arc<Semaphore>,
    /// The part of `requests` that HTTP clients can hold: they, not S3, set the pace of a download.
    downloads: Arc<Semaphore>,
    uploads: Semaphore,
    pub(super) request_timeout: Duration,
}

/// The request slot is given back first, so that the next download finds one.
pub(super) struct DownloadSlot {
    _request: OwnedSemaphorePermit,
    _download: OwnedSemaphorePermit,
}

/// Keep a quarter of the slots for room loads, saves, listings and health checks. A single slot has to be shared.
fn download_slots(requests: usize) -> usize {
    (requests - requests.div_ceil(4)).max(1)
}

pub(super) fn key(path: &str) -> io::Result<String> {
    let mut key = String::new();
    for part in path.split('/') {
        match part {
            "" | "." => continue,
            ".." => return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid map path")),
            name if name.starts_with(publish::BACKUP_PREFIX) => return Err(io::ErrorKind::InvalidInput.into()),
            _ => {}
        }
        if !key.is_empty() {
            key.push('/');
        }
        key.push_str(part);
    }
    if !key.is_empty() && path.ends_with('/') {
        key.push('/');
    }
    Ok(key)
}

fn timeouts(connect: Duration, request: Duration) -> TimeoutConfig {
    TimeoutConfig::builder().connect_timeout(connect).operation_timeout(request).read_timeout(request).build()
}

/// Bound each read after S3 sends the headers. A slow consumer does not spend the next read's timeout.
pub(super) async fn next_chunk(
    body: &mut aws_sdk_s3::primitives::ByteStream,
    wait: Duration,
) -> io::Result<Option<axum::body::Bytes>> {
    timeout(wait, body.next()).await.map_err(|_| io::ErrorKind::TimedOut)?.transpose().map_err(io::Error::other)
}

fn read_status(code: Option<u16>) -> StatusCode {
    match code {
        Some(code @ (304 | 404 | 416 | 500..=599)) => StatusCode::from_u16(code).unwrap_or(StatusCode::BAD_GATEWAY),
        _ => StatusCode::BAD_GATEWAY,
    }
}

impl Objects {
    pub(super) fn from_config(config: &Config) -> Option<Self> {
        let get = |name: &str| config.raw.get(name).map(String::as_str).filter(|v| !v.is_empty());
        let number =
            |name, default| get(name).and_then(|v| v.parse::<u64>().ok()).filter(|n| *n > 0).unwrap_or(default);
        let bucket = get("AWS_BUCKET")?.to_owned();
        let credentials = Credentials::new(
            get("AWS_ACCESS_KEY_ID")?,
            get("AWS_SECRET_ACCESS_KEY")?,
            get("AWS_SESSION_TOKEN").map(str::to_owned),
            None,
            "map-storage",
        );
        let region = get("AWS_DEFAULT_REGION").or_else(|| get("AWS_REGION")).unwrap_or("us-east-1");
        let mut builder = aws_sdk_s3::Config::builder()
            .behavior_version(BehaviorVersion::latest())
            .credentials_provider(credentials)
            .region(Region::new(region.to_owned()));
        if let Some(endpoint) = get("AWS_URL") {
            builder = builder.endpoint_url(endpoint.trim_end_matches('/')).force_path_style(true);
        }
        let connect = Duration::from_millis(number("S3_CONNECTION_TIMEOUT", 5_000));
        let request_timeout = Duration::from_millis(number("S3_REQUEST_TIMEOUT", 60_000));
        let client = Client::from_conf(builder.clone().timeout_config(timeouts(connect, request_timeout)).build());
        let coordinated = config.moderation.as_ref().is_some_and(crate::moderation_peers::Settings::coordinates_maps);
        // A retry after a lost success response can turn an applied write into a misleading 412.
        let writer = if coordinated {
            Client::from_conf(
                builder
                    .clone()
                    .timeout_config(timeouts(connect, request_timeout))
                    .retry_config(aws_sdk_s3::config::retry::RetryConfig::disabled())
                    .build(),
            )
        } else {
            client.clone()
        };
        Some(Self {
            client,
            writer,
            builder,
            bucket,
            coordinated,
            request_timeout,
            writes: AtomicU64::new(0),
            requests: Arc::new(Semaphore::new(config.s3_max_parallel_requests)),
            downloads: Arc::new(Semaphore::new(download_slots(config.s3_max_parallel_requests))),
            uploads: Semaphore::new(config.s3_upload_concurrency_limit),
        })
    }

    async fn read_permit(&self, path: &str) -> Result<(String, OwnedSemaphorePermit), StatusCode> {
        let key = key(path).map_err(|_| StatusCode::BAD_REQUEST)?;
        if key.is_empty() || key.ends_with('/') {
            return Err(StatusCode::NOT_FOUND);
        }
        let permit = self.requests.clone().acquire_owned().await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        Ok((key, permit))
    }

    pub(super) async fn head(&self, path: &str) -> Result<HeadObjectOutput, StatusCode> {
        let (key, _permit) = self.read_permit(path).await?;
        self.client
            .head_object()
            .bucket(&self.bucket)
            .key(key)
            .send()
            .await
            .map_err(|e| read_status(e.raw_response().map(|r| r.status().as_u16())))
    }

    /// The reader must hold the permit until the body is consumed or dropped.
    pub(super) async fn fetch(
        &self,
        path: &str,
        range: Option<&str>,
        if_none_match: Option<&str>,
    ) -> Result<(GetObjectOutput, OwnedSemaphorePermit), StatusCode> {
        let (key, permit) = self.read_permit(path).await?;
        let response = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(key)
            .set_range(range.map(str::to_owned))
            .set_if_none_match(if_none_match.map(str::to_owned))
            .send()
            .await
            .map_err(|e| read_status(e.raw_response().map(|r| r.status().as_u16())))?;
        Ok((response, permit))
    }

    /// A fetch whose body goes to an HTTP client, which must keep the slot until it is done with the body.
    pub(super) async fn download(
        &self,
        path: &str,
        range: Option<&str>,
        if_none_match: Option<&str>,
    ) -> Result<(GetObjectOutput, DownloadSlot), StatusCode> {
        let download = self.downloads.clone().acquire_owned().await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        let (object, request) = self.fetch(path, range, if_none_match).await?;
        Ok((object, DownloadSlot { _request: request, _download: download }))
    }

    pub(super) async fn exists(&self, path: &str) -> bool {
        let Ok(key) = key(path) else { return false };
        let Ok(_permit) = self.requests.acquire().await else { return false };
        self.client.head_object().bucket(&self.bucket).key(key).send().await.is_ok()
    }

    pub(super) async fn get(&self, path: &str) -> io::Result<Vec<u8>> {
        self.get_versioned(path, None).await.map(|(bytes, _)| bytes)
    }

    pub(super) async fn get_versioned(
        &self,
        path: &str,
        limit: Option<usize>,
    ) -> io::Result<(Vec<u8>, Option<String>)> {
        let (object, _permit) = self.fetch(path, None, None).await.map_err(|status| {
            if status == StatusCode::NOT_FOUND {
                io::Error::from(io::ErrorKind::NotFound)
            } else {
                io::Error::other(format!("S3 GetObject: {status}"))
            }
        })?;
        let tag = object.e_tag;
        if let Some(limit) = limit {
            let bytes =
                timeout(self.request_timeout, super::attachments::read_bounded(object.body.into_async_read(), limit))
                    .await
                    .map_err(|_| io::ErrorKind::TimedOut)??
                    .ok_or(io::ErrorKind::InvalidData)?;
            return Ok((bytes, tag));
        }
        let data = timeout(self.request_timeout, object.body.collect())
            .await
            .map_err(|_| io::ErrorKind::TimedOut)?
            .map_err(io::Error::other)?;
        Ok((data.into_bytes().to_vec(), tag))
    }

    /// Incremented before dispatch, since the bucket can commit a write even when its reply is lost.
    pub(super) fn writes(&self) -> u64 {
        self.writes.load(Ordering::Relaxed)
    }

    pub(super) async fn put(&self, path: &str, bytes: impl Into<axum::body::Bytes>) -> io::Result<()> {
        self.put_key(&key(path)?, bytes).await
    }

    async fn put_key(&self, key: &str, bytes: impl Into<axum::body::Bytes>) -> io::Result<()> {
        self.write_object(key, bytes.into(), None, None).await.map(drop)
    }

    pub(super) async fn replace(
        &self,
        path: &str,
        bytes: axum::body::Bytes,
        etag: String,
    ) -> io::Result<Option<String>> {
        self.write_object(&key(path)?, bytes, Some(etag), None).await
    }

    pub(super) async fn create(&self, path: &str, bytes: axum::body::Bytes) -> io::Result<()> {
        self.write_object(&key(path)?, bytes, None, Some("*")).await.map(drop)
    }

    async fn write_object(
        &self,
        key: &str,
        bytes: axum::body::Bytes,
        etag: Option<String>,
        if_none_match: Option<&str>,
    ) -> io::Result<Option<String>> {
        let _upload = self.uploads.acquire().await.map_err(io::Error::other)?;
        let _request = self.requests.acquire().await.map_err(io::Error::other)?;
        self.writes.fetch_add(1, Ordering::Relaxed);
        self.writer
            .put_object()
            .bucket(&self.bucket)
            .content_type(super::read::content_type(key))
            .key(key)
            .set_if_match(etag)
            .set_if_none_match(if_none_match.map(str::to_owned))
            .body(aws_sdk_s3::primitives::ByteStream::from(bytes))
            .send()
            .await
            .map(|output| output.e_tag)
            .map_err(|error| match error.raw_response().map(|r| r.status().as_u16()) {
                Some(409 | 412) => io::Error::from(io::ErrorKind::ResourceBusy),
                _ => io::Error::other(error),
            })
    }

    pub(super) async fn delete(&self, path: &str) -> io::Result<()> {
        self.delete_key(&key(path)?).await
    }

    async fn delete_key(&self, key: &str) -> io::Result<()> {
        self.delete_version(key, None).await
    }

    pub(super) async fn delete_matching(&self, path: &str, etag: String) -> io::Result<()> {
        self.delete_version(&key(path)?, Some(etag)).await
    }

    async fn delete_version(&self, key: &str, etag: Option<String>) -> io::Result<()> {
        let _request = self.requests.acquire().await.map_err(io::Error::other)?;
        self.writes.fetch_add(1, Ordering::Relaxed);
        self.writer.delete_object().bucket(&self.bucket).key(key).set_if_match(etag).send().await.map(drop).map_err(
            |error| match error.raw_response().map(|r| r.status().as_u16()) {
                Some(409 | 412) => io::Error::from(io::ErrorKind::ResourceBusy),
                _ => io::Error::other(error),
            },
        )
    }

    pub(super) fn verified_tag(&self, tag: Option<String>) -> io::Result<Option<String>> {
        if self.coordinated && tag.as_deref().is_none_or(str::is_empty) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "missing S3 object ETag"));
        }
        Ok(tag.filter(|_| self.coordinated))
    }

    async fn copy_keys(
        &self,
        from: &str,
        destination: &str,
        source_tag: Option<String>,
        destination_tag: Option<String>,
    ) -> io::Result<Option<String>> {
        let source = format!("{}/{}", self.bucket, super::encode_path(from));
        let _request = self.requests.acquire().await.map_err(io::Error::other)?;
        self.writes.fetch_add(1, Ordering::Relaxed);
        self.writer
            .copy_object()
            .bucket(&self.bucket)
            .copy_source(source)
            .set_copy_source_if_match(source_tag)
            .set_if_none_match((self.coordinated && destination_tag.is_none()).then(|| "*".into()))
            .set_if_match(destination_tag)
            .key(destination)
            .send()
            .await
            .map_err(|error| match error.raw_response().map(|r| r.status().as_u16()) {
                Some(409 | 412) => io::Error::from(io::ErrorKind::ResourceBusy),
                _ => io::Error::other(error),
            })
            .and_then(|output| self.verified_tag(output.copy_object_result.and_then(|r| r.e_tag)))
    }

    pub(super) async fn list(&self, prefix: &str) -> io::Result<Vec<String>> {
        Ok(self.list_versions(prefix).await?.into_iter().map(|(name, _)| name).collect())
    }

    pub(super) async fn list_versions(&self, prefix: &str) -> io::Result<Vec<(String, Option<String>)>> {
        let prefix = key(prefix)?;
        let mut seen = std::collections::HashSet::new();
        let mut token = None;
        let mut keys = Vec::new();
        loop {
            let _request = self.requests.acquire().await.map_err(io::Error::other)?;
            let page = self
                .client
                .list_objects_v2()
                .bucket(&self.bucket)
                .prefix(&prefix)
                .max_keys(1000)
                .set_continuation_token(token.clone())
                .send()
                .await
                .map_err(io::Error::other)?;
            // Only manage keys that round-trip through the HTTP namespace. Pruning a literal
            // "a//b" through delete() would otherwise remove the distinct object "a/b".
            for object in page.contents() {
                let Some(name) = object.key() else { continue };
                if name.starts_with(&prefix) && key(name).as_deref().is_ok_and(|normalized| normalized == name) {
                    keys.push((name.to_owned(), object.e_tag.clone()));
                }
            }
            if !page.is_truncated().unwrap_or(false) {
                return Ok(keys);
            }
            let Some(next) = page.next_continuation_token().filter(|t| !t.is_empty() && seen.insert(t.to_string()))
            else {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid S3 continuation token"));
            };
            token = Some(next.to_owned());
        }
    }

    async fn probe(&self, client: &Client) -> bool {
        client.list_objects_v2().bucket(&self.bucket).max_keys(1).send().await.is_ok()
    }

    pub(super) async fn health(&self) -> bool {
        timeout(self.request_timeout, async {
            let Ok(_permit) = self.requests.acquire().await else { return false };
            self.probe(&self.client).await
        })
        .await
        .unwrap_or(false)
    }

    /// Restart only when a fresh connection pool can reach S3 and the shared one cannot.
    pub(super) async fn live(&self) -> bool {
        if self.health().await {
            return true;
        }
        let probe = self.builder.clone().timeout_config(timeouts(Duration::from_secs(3), Duration::from_secs(5)));
        !self.probe(&Client::from_conf(probe.build())).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Request;
    use axum::http::{Method, header};
    use axum::response::{IntoResponse, Response};

    fn config(endpoint: &str) -> Config {
        let vars = [
            ("SECRET_KEY", "test"),
            ("AWS_ACCESS_KEY_ID", "example"),
            ("AWS_SECRET_ACCESS_KEY", "example"),
            ("AWS_BUCKET", "maps"),
            ("AWS_URL", endpoint),
            ("S3_MAX_PARALLEL_REQUESTS", "1"),
            ("S3_UPLOAD_CONCURRENCY_LIMIT", "2"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        Config::load(crate::config::Env::new(vars)).unwrap()
    }

    #[tokio::test]
    async fn attachment_checks_read_each_map_once_per_edit_and_see_external_changes() {
        use super::super::{MapFiles, Storage};
        use wa_core::wam::FileAccess;

        let reads = Arc::new(AtomicU64::new(0));
        let other = reads.clone();
        let app = axum::Router::new().fallback(move |request: Request| async move {
            if request.method() == Method::HEAD {
                return StatusCode::OK.into_response();
            }
            if request.uri().path().ends_with("other.wam") {
                if other.fetch_add(1, Ordering::Relaxed) == 0 {
                    return "{}".into_response();
                }
                return r#"{"areas":[{"properties":[{"type":"openFile","link":"/private/files/b.pdf"}]}]}"#
                    .into_response();
            }
            "<ListBucketResult><Contents><Key>other.wam</Key></Contents></ListBucketResult>".into_response()
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut config = config(&format!("http://{}", listener.local_addr().unwrap()));
        config.use_domain_name_in_path = false;
        tokio::spawn(async move { axum::serve(listener, app).await });
        let storage = Storage::from_config(&config);
        let scope = MapFiles::new(&config, "http://maps.test/current.wam", "current.wam");
        let files = ["private/files/a.pdf".into(), "private/files/b.pdf".into()];
        storage.check_other_maps(&scope, "alice", FileAccess::Read, &files).await.unwrap();
        assert_eq!(reads.load(Ordering::Relaxed), 1);
        let result = storage.check_other_maps(&scope, "alice", FileAccess::Read, &files).await;
        assert!(result.unwrap_err().ends_with("private/files/b.pdf"));
        assert_eq!(reads.load(Ordering::Relaxed), 2);
    }

    #[tokio::test]
    async fn storage_pools_use_defaults_for_missing_or_empty_limits() {
        for value in [None, Some(""), Some("002")] {
            let mut vars = config("http://storage.invalid").raw;
            for name in ["S3_MAX_PARALLEL_REQUESTS", "S3_UPLOAD_CONCURRENCY_LIMIT"] {
                vars.remove(name);
                if let Some(value) = value {
                    vars.insert(name.into(), value.into());
                }
            }
            let config = Config::load(crate::config::Env::new(vars)).unwrap();
            let pools = Objects::from_config(&config).unwrap();
            let expected = if value == Some("002") { (2, 2) } else { (50, 100) };
            assert_eq!((pools.requests.available_permits(), pools.uploads.available_permits()), expected);
        }
    }

    #[test]
    fn directory_keys_preserve_the_prefix_boundary() {
        assert_eq!(key("//domain/.//maps/").unwrap(), "domain/maps/");
        assert_eq!(key("/").unwrap(), "");
        assert_eq!(key("").unwrap(), "");
        assert!(key("/domain/../other").is_err());
    }

    #[test]
    fn missing_or_empty_bucket_credentials_keep_disk_storage() {
        let mut config = config("http://storage.invalid");
        config.raw.insert("AWS_SECRET_ACCESS_KEY".into(), String::new());
        assert!(Objects::from_config(&config).is_none());
    }

    async fn mock_s3(request: Request) -> Response {
        let path = request.uri().path().trim_end_matches('/');
        let query = request.uri().query().unwrap_or_default();
        let headers = request.headers();
        match (request.method(), path) {
            (&Method::GET, "/maps") if query.contains("list-type=2") => {
                let body = if query.contains("prefix=cycle") {
                    if query.contains("continuation-token=first") {
                        "<IsTruncated>true</IsTruncated><NextContinuationToken>second</NextContinuationToken>"
                    } else {
                        "<IsTruncated>true</IsTruncated><NextContinuationToken>first</NextContinuationToken>"
                    }
                } else if query.contains("continuation-token=second") {
                    "<IsTruncated>false</IsTruncated><Contents><Key>a/b.tmj</Key></Contents>"
                } else if query.contains("max-keys=1000") {
                    "<IsTruncated>true</IsTruncated><NextContinuationToken>second</NextContinuationToken><Contents><Key>a/a.tmj</Key></Contents>"
                } else {
                    "<IsTruncated>false</IsTruncated>"
                };
                format!("<ListBucketResult>{body}</ListBucketResult>").into_response()
            }
            (&Method::GET, "/maps/a/a.tmj") => {
                if headers.contains_key(header::IF_NONE_MATCH) {
                    return StatusCode::NOT_MODIFIED.into_response();
                }
                match headers.get(header::RANGE).and_then(|h| h.to_str().ok()) {
                    None => "abc".into_response(),
                    Some("bytes=1-2") => {
                        (StatusCode::PARTIAL_CONTENT, [(header::CONTENT_RANGE, "bytes 1-2/3")], "bc").into_response()
                    }
                    _ => StatusCode::RANGE_NOT_SATISFIABLE.into_response(),
                }
            }
            (&Method::PUT, "/maps/a/b.tmj")
                if headers
                    .get(header::CONTENT_TYPE)
                    .is_some_and(|v| v.to_str().unwrap_or_default().starts_with("application/json")) =>
            {
                StatusCode::OK.into_response()
            }
            (&Method::PUT, "/maps/a/c.tmj")
                if headers.get("x-amz-copy-source").is_some_and(|v| v == "maps/a/with%20space.tmj") =>
            {
                "<CopyObjectResult><ETag>test</ETag></CopyObjectResult>".into_response()
            }
            (&Method::DELETE, "/maps/a/c.tmj") => StatusCode::NO_CONTENT.into_response(),
            _ => (StatusCode::NOT_FOUND, "<Error><Code>NoSuchKey</Code></Error>").into_response(),
        }
    }

    async fn storage() -> Objects {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, axum::Router::new().fallback(mock_s3)).await });
        Objects::from_config(&config(&endpoint)).unwrap()
    }

    #[tokio::test]
    async fn interrupted_bucket_changes_invalidate_pending_room_saves_only_after_dispatch() {
        let store = super::super::Storage { objects: Some(storage().await), ..super::super::Storage::new(".") };
        let before = store.generation("a/b.wam");
        let other = store.generation("ab/b.wam");
        let refused =
            store.change_objects(&["a"], async { Err::<(), _>((StatusCode::CONFLICT, "exists".into())) }).await;
        assert!(refused.is_err());
        assert_eq!(store.generation("a/b.wam"), before);

        let (sent, dispatched) = tokio::sync::oneshot::channel();
        let request = store.change_objects(&["a"], async {
            store.store("a/b.tmj", b"{}".to_vec()).await.unwrap();
            sent.send(()).unwrap();
            std::future::pending::<Result<(), super::super::Refusal>>().await
        });
        tokio::select! {
            _ = request => panic!("expected an in-flight request"),
            signal = dispatched => signal.unwrap(),
        }
        assert_eq!(store.generation("a/b.wam"), before + 1);
        assert_eq!(store.generation("ab/b.wam"), other);
    }

    #[tokio::test]
    async fn liveness_distinguishes_a_stuck_pool_from_a_bucket_outage() {
        let mut shared = storage().await;
        shared.request_timeout = Duration::from_millis(50);
        let held = shared.requests.acquire().await.unwrap();
        assert!(!shared.health().await);
        assert!(!shared.live().await);
        drop(held);
        assert!(shared.live().await);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let unavailable = axum::Router::new().fallback(|| async { StatusCode::FORBIDDEN });
        tokio::spawn(async move { axum::serve(listener, unavailable).await });
        let offline = Objects::from_config(&config(&endpoint)).unwrap();
        assert!(!offline.health().await);
        assert!(offline.live().await);
    }

    #[tokio::test]
    async fn rejects_pagination_cycles_and_counts_only_dispatched_writes() {
        let storage = storage().await;
        let err = timeout(Duration::from_secs(3), storage.list("cycle")).await.unwrap().unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(storage.relocate_keys(&[("a".into(), "../b".into())], true, &Default::default()).await.is_err());
        assert!(storage.delete("../b").await.is_err());
        assert_eq!(storage.writes(), 0);
    }

    #[tokio::test]
    async fn lists_full_keys_across_pages_and_writes_with_path_style_requests() {
        let storage = storage().await;
        assert!(storage.health().await);
        assert!(storage.live().await);
        assert_eq!(storage.list("/a/").await.unwrap(), ["a/a.tmj", "a/b.tmj"]);
        assert_eq!(storage.uploads.available_permits(), 2);
        storage.put("/a/b.tmj", b"{}".to_vec()).await.unwrap();
        storage
            .relocate_keys(&[("/a/with space.tmj".into(), "/a/c.tmj".into())], true, &Default::default())
            .await
            .unwrap();
        storage.delete("/a/c.tmj").await.unwrap();
    }

    #[tokio::test]
    async fn streaming_fetch_retains_capacity_and_forwards_range_and_cache_headers() {
        let storage = storage().await;
        assert_eq!(storage.get("missing").await.unwrap_err().kind(), io::ErrorKind::NotFound);
        assert_eq!(storage.get("//a/./a.tmj").await.unwrap(), b"abc");
        let (file, permit) = storage.fetch("/a/a.tmj", Some("bytes=1-2"), None).await.unwrap();
        assert_eq!(storage.requests.available_permits(), 0);
        assert_eq!(file.content_range(), Some("bytes 1-2/3"));
        assert_eq!(file.body.collect().await.unwrap().into_bytes().as_ref(), b"bc");
        drop(permit);
        assert_eq!(storage.requests.available_permits(), 1);
        assert!(matches!(storage.fetch("/a/a.tmj", None, Some("*")).await, Err(StatusCode::NOT_MODIFIED)));
        assert!(matches!(
            storage.fetch("/a/a.tmj", Some("bytes=4-"), None).await,
            Err(StatusCode::RANGE_NOT_SATISFIABLE)
        ));
    }
}
