//! Route a browser socket before admission so the room, resume buffer and
//! invitation state all live on the same replica. Only the owner runs ws_room.
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{Next, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodRouter, get, head};
use hmac::{Hmac, KeyInit, Mac};
use hyper_util::rt::TokioIo;
use sha2::{Digest, Sha256};
use tokio::time::timeout;
use tonic::metadata::{Ascii, MetadataValue};

use super::{DEADLINE, Discovery};
use crate::{AppState, ws};

pub(crate) mod grpc;

#[cfg(test)]
mod tests;

const PRIVATE: &str = "/internal/ws/room";

#[derive(Clone)]
pub(super) struct RoomRouting {
    token: MetadataValue<Ascii>,
    discovery: Discovery,
    port: u16,
    prefix: String,
    slot: usize,
    #[cfg(test)]
    test_peer: Option<SocketAddr>,
}

pub(crate) fn public_route(app: &AppState) -> MethodRouter<AppState> {
    let route = get(ws::ws_room);
    match app.config.moderation.as_ref().and_then(|settings| settings.routing.clone()) {
        None => route,
        Some(routing) => route.route_layer(from_fn_with_state((routing, app.shutdown.clone()), dispatch)),
    }
}

impl RoomRouting {
    pub(super) fn new(
        token: MetadataValue<Ascii>,
        discovery: &Discovery,
        port: u16,
        pod: &str,
    ) -> Result<Self, &'static str> {
        const INVALID: &str = "SERVER_ROOM_ROUTING_POD must be a StatefulSet pod name with an in-range ordinal";
        let (prefix, number) = pod.rsplit_once('-').ok_or(INVALID)?;
        let slot: usize = number.parse().map_err(|_| INVALID)?;
        if slot >= discovery.replicas
            || number != slot.to_string()
            || prefix.is_empty()
            || !prefix.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(INVALID);
        }
        Ok(Self {
            token,
            discovery: discovery.clone(),
            port,
            prefix: prefix.into(),
            slot,
            #[cfg(test)]
            test_peer: None,
        })
    }

    pub(super) fn private_router(&self, state: AppState) -> axum::Router {
        let sockets = axum::Router::new()
            .route(PRIVATE, get(ws::ws_room))
            .route_layer(from_fn_with_state(self.clone(), accept))
            .with_state(state);
        let identity = axum::Router::new().route(IDENTITY, head(identity)).with_state(self.clone());
        sockets.merge(identity)
    }

    fn owner(&self, room: &str) -> usize {
        // Hash the exact actor key. IP changes and DNS ordering never move a room.
        let hash = Sha256::digest(room.as_bytes());
        (u64::from_be_bytes(hash[..8].try_into().unwrap()) % self.discovery.replicas as u64) as usize
    }

    async fn address(&self, slot: usize) -> Option<SocketAddr> {
        #[cfg(test)]
        if let Some(address) = self.test_peer {
            return Some(address);
        }
        let name = format!("{}-{slot}.{}", self.prefix, self.discovery.service);
        let mut addresses = tokio::net::lookup_host((name.as_str(), self.port))
            .await
            .ok()?
            .filter(|addr| addr.is_ipv4() == self.discovery.local.is_ipv4());
        let first = addresses.next()?;
        (first.ip() != self.discovery.local && addresses.all(|addr| addr == first)).then_some(first)
    }

    fn verify_owner<B>(&self, slot: usize, challenge: uuid::Uuid, reply: &axum::http::Response<B>) -> Option<()> {
        if reply.status() != StatusCode::NO_CONTENT {
            return None;
        }
        let proof = hex::decode(reply.headers().get(PROOF)?.as_bytes()).ok()?;
        self.proof(slot, challenge).verify_slice(&proof).ok()?;
        Some(())
    }

    fn proof(&self, slot: usize, challenge: uuid::Uuid) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(self.token.as_bytes()).expect("HMAC accepts any key length");
        mac.update(
            format!("wa-room-owner-v1/{}/{}/{slot}/{}/", self.discovery.service, self.prefix, self.discovery.replicas)
                .as_bytes(),
        );
        mac.update(challenge.as_bytes());
        mac
    }
}

const IDENTITY: &str = "/internal/room-owner";
const PROOF: &str = "wa-room-owner";

async fn identity(State(routing): State<RoomRouting>, request: Request) -> Response {
    let Some(challenge) =
        request.headers().get(PROOF).and_then(|v| v.to_str().ok()).and_then(|v| uuid::Uuid::parse_str(v).ok())
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let proof = routing.proof(routing.slot, challenge).finalize().into_bytes();
    (StatusCode::NO_CONTENT, [(PROOF, hex::encode(proof))]).into_response()
}

fn room_id(request: &Request) -> Option<String> {
    let pairs = crate::front::query_pairs(request.uri().query());
    let mut fields = crate::front::ScalarQuery::new(&pairs);
    let room = fields.required("roomId");
    fields.finish().ok()?;
    Some(room.to_owned())
}

type Gateway = (RoomRouting, Arc<tokio::sync::watch::Sender<bool>>);

async fn dispatch(State((routing, shutdown)): State<Gateway>, request: Request, next: Next) -> Response {
    // Leave malformed requests to the regular WebSocket error screen.
    let Some(room) = room_id(&request) else { return next.run(request).await };
    let slot = routing.owner(&room);
    if slot == routing.slot {
        return next.run(request).await;
    }
    let connect = async {
        let address = timeout(DEADLINE, routing.address(slot)).await.ok()??;
        forward(request, slot, &routing, address).await
    };
    during_admission(&shutdown, connect).await
}

async fn during_admission(
    shutdown: &tokio::sync::watch::Sender<bool>,
    connect: impl Future<Output = Option<Response>>,
) -> Response {
    let mut stop = shutdown.subscribe();
    tokio::select! {
        biased;
        _ = stop.wait_for(|stopping| *stopping) => {
            crate::observability::intentional_refusal(StatusCode::SERVICE_UNAVAILABLE)
        }
        result = timeout(Duration::from_secs(30),connect) => {
            result.ok().flatten().unwrap_or_else(||StatusCode::SERVICE_UNAVAILABLE.into_response())
        }
    }
}

async fn accept(State(routing): State<RoomRouting>, request: Request, next: Next) -> Response {
    let supplied = request.headers().get(header::AUTHORIZATION).map_or(&[][..], HeaderValue::as_bytes);
    if aws_lc_rs::constant_time::verify_slices_are_equal(routing.token.as_bytes(), supplied).is_err() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some(room) = room_id(&request) else { return StatusCode::BAD_REQUEST.into_response() };
    if routing.owner(&room) != routing.slot {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    // Only the public route forwards. The private route always terminates here.
    next.run(request).await
}

async fn forward(mut request: Request, slot: usize, routing: &RoomRouting, address: SocketAddr) -> Option<Response> {
    let socket = timeout(DEADLINE, tokio::net::TcpStream::connect(address)).await.ok()?.ok()?;
    socket.set_nodelay(true).ok()?;
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(socket)).await.ok()?;
    tokio::spawn(async move {
        let _ = connection.with_upgrades().await;
    });
    // A recycled pod IP may point at another service. Check the expected
    // ordinal on this same connection before sending the browser's JWT.
    let challenge = uuid::Uuid::new_v4();
    let probe = Request::builder()
        .method("HEAD")
        .uri(IDENTITY)
        .header(header::HOST, address.to_string())
        .header(PROOF, challenge.to_string())
        .body(Body::empty())
        .ok()?;
    let reply = timeout(DEADLINE, sender.send_request(probe)).await.ok()?.ok()?;
    routing.verify_owner(slot, challenge, &reply)?;
    drop(reply);
    let mut auth = HeaderValue::from_bytes(routing.token.as_bytes()).ok()?;
    auth.set_sensitive(true);
    let mut upstream = Request::builder()
        .uri(format!("{PRIVATE}?{}", request.uri().query()?))
        .header(header::HOST, address.to_string())
        .header(header::AUTHORIZATION, auth);
    // Only copy the upgrade and admission fields. Never forward browser cookies
    // or allow caller-supplied routing credentials to reach the internal listener.
    for name in [
        header::CONNECTION,
        header::UPGRADE,
        header::SEC_WEBSOCKET_VERSION,
        header::SEC_WEBSOCKET_KEY,
        header::SEC_WEBSOCKET_PROTOCOL,
        header::ACCEPT_LANGUAGE,
        header::HeaderName::from_static("x-forwarded-for"),
    ] {
        if let Some(value) = request.headers().get(&name) {
            upstream = upstream.header(name, value);
        }
    }
    let mut response = sender.send_request(upstream.body(Body::empty()).ok()?).await.ok()?;
    if response.status() != StatusCode::SWITCHING_PROTOCOLS {
        // A 401 refers to the relay credentials, not the browser.
        if response.status().is_client_error() && response.status() != StatusCode::UNAUTHORIZED {
            return Some(response.status().into_response());
        }
        // The owner sends Retry-After only when it refuses admission.
        return response.headers().contains_key(header::RETRY_AFTER).then(ws::unavailable);
    }
    let downstream = hyper::upgrade::on(&mut request);
    let upstream = hyper::upgrade::on(&mut response);
    tokio::spawn(async move {
        let Ok((client, owner)) = tokio::try_join!(downstream, upstream) else { return };
        // Preserve WebSocket masks, ping/pong, nonce frames, backpressure and close codes.
        let _ = tokio::io::copy_bidirectional(&mut TokioIo::new(client), &mut TokioIo::new(owner)).await;
    });
    Some(response.map(|_| Body::empty()))
}
