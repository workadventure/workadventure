//! Bytes each connection hands to the network. The WebSocket stack reports only whole frames, so a
//! writer needs this count to tell a slow peer from one that stopped reading.

use std::io::{self, IoSlice};
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};

use axum::extract::connect_info::Connected;
use axum::serve::{IncomingStream, Listener};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};

/// The write progress of one connection. The default never advances: every write then has a fixed time limit.
#[derive(Debug, Clone, Default)]
pub struct WriteProgress(Arc<Counters>);

#[derive(Debug, Default)]
struct Counters {
    written: AtomicU64,
    slow_windows: AtomicU64,
}

impl WriteProgress {
    pub(crate) fn add(&self, bytes: usize) {
        self.0.written.fetch_add(bytes as u64, Ordering::Relaxed);
    }

    /// Bytes the kernel has accepted so far.
    pub fn written(&self) -> u64 {
        self.0.written.load(Ordering::Relaxed)
    }

    /// Records that a blocked write advanced during its time limit.
    pub fn record_slow_window(&self) {
        self.0.slow_windows.fetch_add(1, Ordering::Relaxed);
    }

    /// How many time limits a blocked write has outlived by advancing. Unlike `written`, small writes
    /// that a dead peer's socket buffer absorbs do not change it.
    pub fn slow_windows(&self) -> u64 {
        self.0.slow_windows.load(Ordering::Relaxed)
    }
}

/// A TCP listener whose connections expose their `WriteProgress` through `ConnectInfo`.
pub struct TrackedListener(pub TcpListener);

impl Listener for TrackedListener {
    type Io = TrackedStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        let (stream, address) = Listener::accept(&mut self.0).await;
        (TrackedStream { stream, progress: WriteProgress::default() }, address)
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.0.local_addr()
    }
}

impl Connected<IncomingStream<'_, TrackedListener>> for WriteProgress {
    fn connect_info(stream: IncomingStream<'_, TrackedListener>) -> Self {
        stream.io().progress.clone()
    }
}

pub struct TrackedStream {
    stream: TcpStream,
    progress: WriteProgress,
}

impl TrackedStream {
    fn record(&self, result: Poll<io::Result<usize>>) -> Poll<io::Result<usize>> {
        if let Poll::Ready(Ok(bytes)) = &result {
            self.progress.add(*bytes);
        }
        result
    }
}

impl AsyncRead for TrackedStream {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl AsyncWrite for TrackedStream {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.stream).poll_write(cx, buf);
        self.record(result)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.stream).poll_write_vectored(cx, bufs);
        self.record(result)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
