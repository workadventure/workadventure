//! Stream a ZIP from a blocking compressor. The HTTP reader owns cancellation.
use std::cell::Cell;
use std::io::{self, BufWriter, Read, Write};
use std::path::PathBuf;
use std::sync::Arc;

use axum::body::{Body, Bytes};
use futures_util::stream::{self, StreamExt, TryStreamExt};
use tokio::sync::{Semaphore, mpsc};
use zip::write::{SimpleFileOptions, StreamWriter, ZipWriter};

use super::{Storage, archive_name, object_prefix};

// Slow readers can hold a blocking thread. Keep capacity available for other filesystem work.
static COMPRESSORS: Semaphore = Semaphore::const_new(4);
const CHUNK: usize = 64 * 1024;
type Archive<'a> = ZipWriter<StreamWriter<BufWriter<&'a Output>>>;

struct Output {
    tx: mpsc::Sender<Bytes>,
    discard: Cell<bool>,
}

impl Write for &Output {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.discard.get() || std::thread::panicking() {
            return Ok(bytes.len());
        }
        let n = bytes.len().min(CHUNK);
        if n != 0 {
            self.tx.blocking_send(Bytes::copy_from_slice(&bytes[..n])).map_err(|_| io::ErrorKind::BrokenPipe)?;
        }
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Output {
    fn check_open(&self) -> io::Result<()> {
        if self.tx.is_closed() {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        Ok(())
    }

    // Only called on the blocking worker. Dropping the response also drops any pending SDK read.
    fn wait<T>(&self, read: impl Future<Output = io::Result<T>>) -> io::Result<T> {
        tokio::runtime::Handle::current().block_on(async {
            tokio::select! {
                biased;
                _ = self.tx.closed() => Err(io::ErrorKind::BrokenPipe.into()),
                result = read => result,
            }
        })
    }
}

async fn stream_zip(
    write: impl FnOnce(&mut Archive<'_>, &Output) -> io::Result<()> + Send + 'static,
) -> io::Result<Body> {
    let slot = COMPRESSORS.acquire().await.map_err(io::Error::other)?;
    let (tx, rx) = mpsc::channel(2);
    let worker = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        let output = Output { tx, discard: Cell::new(false) };
        let mut zip = ZipWriter::new_stream(BufWriter::with_capacity(CHUNK, &output));
        if let Err(error) = write(&mut zip, &output) {
            // ZipWriter finalizes on drop. Never publish a footer for an incomplete archive.
            output.discard.set(true);
            return Err(error);
        }
        zip.finish()?.flush()
    });
    let chunks = stream::try_unfold((rx, worker), |(mut rx, worker)| async move {
        if let Some(bytes) = rx.recv().await {
            return Ok::<_, io::Error>(Some((bytes, (rx, worker))));
        }
        worker.await.map_err(io::Error::other)??;
        Ok(None)
    });
    // Keep HTTP 500 for early failures. Later failures terminate the body with an error.
    let mut chunks = Box::pin(chunks);
    let first = chunks.try_next().await?.ok_or(io::ErrorKind::UnexpectedEof)?;
    Ok(Body::from_stream(stream::once(async move { Ok(first) }).chain(chunks)))
}

pub(super) async fn objects(storage: Arc<Storage>, directory: &str) -> io::Result<Body> {
    let prefix = object_prefix(directory);
    stream_zip(move |zip, output| {
        let objects = storage.objects.as_ref().ok_or(io::ErrorKind::NotConnected)?;
        let keys = output.wait(objects.list(&prefix))?;
        for key in keys {
            let Some(name) = archive_name(&prefix, &key) else { continue };
            let (mut object, permit) = output.wait(async {
                objects
                    .fetch(&key, None, None)
                    .await
                    .map_err(|status| io::Error::other(format!("S3 GetObject: {status}")))
            })?;
            let large = object.content_length().is_some_and(|n| n >= i64::from(u32::MAX));
            zip.start_file(name, SimpleFileOptions::default().large_file(large))?;
            while let Some(bytes) = output.wait(async {
                tokio::time::timeout(objects.request_timeout, object.body.next())
                    .await
                    .map_err(|_| io::ErrorKind::TimedOut)?
                    .transpose()
                    .map_err(io::Error::other)
            })? {
                zip.write_all(&bytes)?;
            }
            drop(permit);
            zip.flush()?;
        }
        Ok(())
    })
    .await
}

pub(super) async fn directory(dir: PathBuf) -> io::Result<Body> {
    stream_zip(move |zip, output| {
        let mut stack = vec![dir.clone()];
        let mut buffer = vec![0; CHUNK];
        while let Some(d) = stack.pop() {
            output.check_open()?;
            for entry in std::fs::read_dir(d)? {
                output.check_open()?;
                let entry = entry?;
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') || name == "__cache.json" || name.ends_with(".tmp") {
                    continue;
                }
                let kind = entry.file_type()?;
                if kind.is_dir() {
                    stack.push(path);
                    continue;
                }
                if !kind.is_file() {
                    continue;
                }
                let rel = path.strip_prefix(&dir).unwrap_or(&path).to_string_lossy().replace('\\', "/");
                let mut file = std::fs::File::open(path)?;
                let large = file.metadata()?.len() >= u64::from(u32::MAX);
                zip.start_file(rel, SimpleFileOptions::default().large_file(large))?;
                loop {
                    output.check_open()?;
                    let n = file.read(&mut buffer)?;
                    if n == 0 {
                        break;
                    }
                    zip.write_all(&buffer[..n])?;
                }
                zip.flush()?;
            }
        }
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_full_output_queue_releases_the_s3_permit_at_eof() {
        use crate::config::{Config, Env};
        use std::time::Duration;

        let last_read = Arc::new(tokio::sync::Notify::new());
        let started = last_read.clone();
        let bucket = axum::Router::new().fallback(move |uri: axum::http::Uri| {
            let started = started.clone();
            async move {
                match uri.path().trim_end_matches('/') {
                    "/maps" => {
                        "<ListBucketResult><IsTruncated>false</IsTruncated>\
                        <Contents><Key>a</Key></Contents><Contents><Key>b</Key></Contents>\
                        <Contents><Key>c</Key></Contents><Contents><Key>d</Key></Contents></ListBucketResult>"
                    }
                    "/maps/d" => {
                        started.notify_one();
                        "last"
                    }
                    _ => "data",
                }
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, bucket).await });
        let vars = [
            ("SECRET_KEY", "test"),
            ("AWS_BUCKET", "maps"),
            ("AWS_URL", &endpoint),
            ("AWS_ACCESS_KEY_ID", "test"),
            ("AWS_SECRET_ACCESS_KEY", "test"),
            ("S3_MAX_PARALLEL_REQUESTS", "1"),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect();
        let storage = Arc::new(Storage::from_config(&Config::load(Env::new(vars)).unwrap()));
        // The first chunk is ready for HTTP, two are queued and the fourth flush has to wait.
        let body = objects(storage.clone(), "").await.unwrap();
        let wait = Duration::from_secs(5);
        tokio::time::timeout(wait, last_read.notified()).await.unwrap();
        let other = tokio::time::timeout(wait, storage.read("other")).await.unwrap().unwrap();
        assert_eq!(other, b"data");
        drop(body);
        server.abort();
        let _ = server.await;
    }

    #[tokio::test]
    async fn failed_reads_before_and_after_the_first_chunk_never_finish_a_partial_archive() {
        for started in [false, true] {
            let result = stream_zip(move |zip, _| {
                zip.start_file("map.wam", SimpleFileOptions::default())?;
                if started {
                    zip.write_all(b"one chunk")?;
                    zip.flush()?;
                }
                Err(io::ErrorKind::NotFound.into())
            })
            .await;
            if started {
                let mut body = result.unwrap().into_data_stream();
                assert!(body.next().await.unwrap().unwrap().starts_with(b"PK"));
                assert!(body.next().await.unwrap().is_err());
            } else {
                assert_eq!(result.unwrap_err().kind(), io::ErrorKind::NotFound);
            }
        }
    }
}
