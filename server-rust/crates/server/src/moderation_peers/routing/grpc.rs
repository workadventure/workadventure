//! One verified HTTP/2 connection per RPC. Reconnecting after the identity
//! probe could send the routing credential to a different pod.
use super::{AppState, DEADLINE, IDENTITY, PROOF, RoomRouting, SocketAddr, TokioIo, timeout};
use axum::http::{HeaderValue, Request, Response, header};
use hyper::body::Incoming;
use hyper_util::rt::TokioExecutor;
use std::time::Duration;
use tokio::time::Instant;
use tonic::{Request as RpcRequest, Status, body::Body};
use tower::{service_fn, util::BoxService};
use wa_proto::room_api::room_api_client::RoomApiClient;

pub(crate) type Client = RoomApiClient<BoxService<Request<Body>, Response<Incoming>, Status>>;

fn unavailable() -> Status {
    Status::unavailable("Room owner unavailable")
}

fn routing(state: &AppState) -> Option<&RoomRouting> {
    state.config.moderation.as_ref()?.routing.as_ref()
}

pub(crate) fn accept<T>(state: &AppState, request: &RpcRequest<T>, room: &str) -> Result<(), Status> {
    let routing = routing(state).ok_or_else(unavailable)?;
    crate::moderation_peers::authorized(request, &routing.token)?;
    if routing.owner(room) != routing.slot {
        return Err(unavailable());
    }
    Ok(())
}

pub(crate) async fn owner_client(state: &AppState, room: &str) -> Result<Option<Client>, Status> {
    let Some(routing) = routing(state) else { return Ok(None) };
    let slot = routing.owner(room);
    if slot == routing.slot {
        return Ok(None);
    }
    let establish = async {
        let address = routing.address(slot).await?;
        connect(routing, slot, address, state.config.grpc_max_message_size).await
    };
    timeout(DEADLINE, establish).await.ok().flatten().map(Some).ok_or_else(unavailable)
}

pub(super) async fn connect(routing: &RoomRouting, slot: usize, address: SocketAddr, limit: usize) -> Option<Client> {
    let socket = tokio::net::TcpStream::connect(address).await.ok()?;
    socket.set_nodelay(true).ok()?;
    let (mut sender, connection) =
        hyper::client::conn::http2::handshake(TokioExecutor::new(), TokioIo::new(socket)).await.ok()?;
    tokio::spawn(async move {
        let _ = connection.await;
    });
    let origin = format!("http://{address}");
    let challenge = uuid::Uuid::new_v4();
    let probe = Request::builder()
        .method("HEAD")
        .uri(format!("{origin}{IDENTITY}"))
        .header(PROOF, challenge.to_string())
        .body(Body::empty())
        .ok()?;
    let reply = sender.send_request(probe).await.ok()?;
    routing.verify_owner(slot, challenge, &reply)?;

    let mut token = HeaderValue::from_bytes(routing.token.as_bytes()).ok()?;
    token.set_sensitive(true);
    let transport = service_fn(move |mut request: Request<Body>| {
        request.headers_mut().insert(header::AUTHORIZATION, token.clone());
        let pending = sender.send_request(request);
        async move { pending.await.map_err(|_| unavailable()) }
    });
    Some(
        RoomApiClient::with_origin(BoxService::new(transport), origin.parse().ok()?)
            .max_decoding_message_size(limit)
            .max_encoding_message_size(limit),
    )
}

// Protect the gateway even if a verified peer stalls. The returned stream
// outlives this deadline and is cancelled by dropping the downstream RPC.
pub(crate) struct Relay {
    pub client: Client,
    pub deadline: Instant,
}

impl Relay {
    pub fn request<T>(&self, incoming: RpcRequest<T>) -> RpcRequest<T> {
        let mut request = RpcRequest::new(incoming.into_inner());
        request.set_timeout(self.deadline.saturating_duration_since(Instant::now()));
        request
    }
}

pub(crate) fn deadline<T>(request: &RpcRequest<T>) -> Instant {
    let limit = Duration::from_secs(30);
    let duration = request.metadata().get("grpc-timeout").and_then(|header| {
        let (unit, digits) = header.as_bytes().split_last()?;
        if digits.len() > 8 || !digits.iter().all(u8::is_ascii_digit) {
            return None;
        }
        let n = std::str::from_utf8(digits).ok()?.parse::<u64>().ok()?;
        Some(match unit {
            b'H' => Duration::from_secs(n * 3600),
            b'M' => Duration::from_secs(n * 60),
            b'S' => Duration::from_secs(n),
            b'm' => Duration::from_millis(n),
            b'u' => Duration::from_micros(n),
            b'n' => Duration::from_nanos(n),
            _ => return None,
        })
    });
    Instant::now() + duration.unwrap_or(limit).min(limit)
}

pub(crate) async fn within<T>(deadline: Instant, call: impl Future<Output = Result<T, Status>>) -> Result<T, Status> {
    if deadline <= Instant::now() {
        return Err(Status::deadline_exceeded("Room API deadline elapsed"));
    }
    tokio::time::timeout_at(deadline, call).await.map_err(|_| Status::deadline_exceeded("Room API deadline elapsed"))?
}
