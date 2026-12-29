//! One verified HTTP/2 connection per RPC. Reconnecting after the identity
//! probe could send the routing credential to a different pod.
use super::{AppState, DEADLINE, IDENTITY, PROOF, RoomRouting, SocketAddr, TokioIo, timeout};
use axum::http::{HeaderValue, Request, Response, header};
use futures_util::stream::{self, BoxStream, Stream, StreamExt};
use hyper::body::Incoming;
use hyper_util::rt::TokioExecutor;
use std::time::Duration;
use tokio::time::Instant;
use tonic::{Request as RpcRequest, Status, body::Body};
use tower::{service_fn, util::BoxCloneService};
use wa_proto::messages::room_manager_client::RoomManagerClient;
use wa_proto::replica::admin_replica_client::AdminReplicaClient;
use wa_proto::room_api::room_api_client::RoomApiClient;

type Transport = BoxCloneService<Request<Body>, Response<Incoming>, Status>;
pub(crate) type Client = RoomApiClient<Transport>;
use wa_proto::messages::space_replica_client::SpaceReplicaClient;

pub(crate) fn remote(state: &AppState, key: &str) -> bool {
    remote_slot(state, key).is_some()
}

pub(crate) fn remote_slot(state: &AppState, key: &str) -> Option<usize> {
    let routing = routing(state)?;
    let slot = routing.owner(key);
    (slot != routing.slot).then_some(slot)
}

pub(crate) fn enabled(state: &AppState) -> bool {
    routing(state).is_some()
}

pub(crate) fn authenticate<T>(state: &AppState, request: &RpcRequest<T>) -> Result<(), Status> {
    let routing = routing(state).ok_or_else(unavailable)?;
    crate::moderation_peers::authorized(request, &routing.token)
}

pub(crate) async fn space_client(state: &AppState, key: &str) -> Result<SpaceReplicaClient<Transport>, Status> {
    let routing = routing(state).ok_or_else(unavailable)?;
    space_peer(state, routing.owner(key)).await
}

pub(crate) fn other_slots(state: &AppState) -> impl Iterator<Item = usize> {
    let (size, local) = routing(state).map_or((0, 0), |r| (r.discovery.replicas, r.slot));
    (0..size).filter(move |slot| *slot != local)
}

pub(crate) async fn space_peer(state: &AppState, slot: usize) -> Result<SpaceReplicaClient<Transport>, Status> {
    let (service, origin) = peer(state, slot, None).await?;
    let limit = state.config.grpc_max_message_size;
    Ok(SpaceReplicaClient::with_origin(service, origin)
        .max_decoding_message_size(limit)
        .max_encoding_message_size(limit))
}

pub(crate) async fn admin_peer(state: &AppState, slot: usize) -> Result<AdminReplicaClient<Transport>, Status> {
    let (service, origin) = peer(state, slot, None).await?;
    let limit = state.config.grpc_max_message_size;
    Ok(AdminReplicaClient::with_origin(service, origin)
        .max_decoding_message_size(limit)
        .max_encoding_message_size(limit))
}

pub(crate) async fn ban_peer(state: &AppState, slot: usize) -> Result<RoomManagerClient<Transport>, Status> {
    let token = state
        .config
        .moderation
        .as_ref()
        .and_then(|settings| settings.ban_token.as_ref())
        .ok_or_else(|| Status::permission_denied("Remote bans disabled"))?;
    let (service, origin) = peer(state, slot, Some(token.as_bytes())).await?;
    let limit = state.config.grpc_max_message_size;
    Ok(RoomManagerClient::with_origin(service, origin)
        .max_decoding_message_size(limit)
        .max_encoding_message_size(limit))
}

async fn peer(
    state: &AppState,
    slot: usize,
    credential: Option<&[u8]>,
) -> Result<(Transport, axum::http::Uri), Status> {
    let routing = routing(state).ok_or_else(unavailable)?;
    let establish = async {
        let address = routing.address(slot).await?;
        transport(routing, slot, address, credential.unwrap_or_else(|| routing.token.as_bytes())).await
    };
    timeout(DEADLINE, establish).await.ok().flatten().ok_or_else(unavailable)
}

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
    let (service, origin) = transport(routing, slot, address, routing.token.as_bytes()).await?;
    Some(RoomApiClient::with_origin(service, origin).max_decoding_message_size(limit).max_encoding_message_size(limit))
}

async fn transport(
    routing: &RoomRouting,
    slot: usize,
    address: SocketAddr,
    credential: &[u8],
) -> Option<(Transport, axum::http::Uri)> {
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

    let mut token = HeaderValue::from_bytes(credential).ok()?;
    token.set_sensitive(true);
    let transport = service_fn(move |mut request: Request<Body>| {
        request.headers_mut().insert(header::AUTHORIZATION, token.clone());
        let pending = sender.send_request(request);
        async move { pending.await.map_err(|_| unavailable()) }
    });
    Some((BoxCloneService::new(transport), origin.parse().ok()?))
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

/// A listening stream has no end of its own and would hold its listener open on shutdown.
pub(crate) fn until_shutdown<T: Send + 'static>(
    state: &AppState,
    stream: impl Stream<Item = Result<T, Status>> + Send + 'static,
) -> BoxStream<'static, Result<T, Status>> {
    let mut shutdown = state.shutdown.subscribe();
    let stopping = Box::pin(async move {
        let _ = shutdown.wait_for(|stopping| *stopping).await;
    });
    Box::pin(stream::unfold((Box::pin(stream), Some(stopping)), |(mut stream, stopping)| async move {
        let mut stopping = stopping?;
        tokio::select! {
            biased;
            () = &mut stopping => Some((Err(Status::unavailable("Server shutting down")), (stream, None))),
            item = stream.next() => Some((item?, (stream, Some(stopping)))),
        }
    }))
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
