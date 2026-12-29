//! Trusted, directly addressed replicas. An inbound RPC only inspects local rooms.
//! A partial answer must never authorize a ban by IP.

use std::collections::BTreeSet;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use futures_util::StreamExt;
use futures_util::future::join_all;
use futures_util::stream::FuturesUnordered;
use tonic::metadata::{Ascii, MetadataValue};
use tonic::transport::{Channel, Endpoint};
use tonic::{Request, Response, Status};
use wa_proto::messages::room_manager_client::RoomManagerClient;
use wa_proto::messages::room_manager_server::{RoomManager, RoomManagerServer};
use wa_proto::messages::{BanMessage, WorldUser, WorldUsersAnswer, WorldUsersQuery};

use crate::AppState;
use crate::config::Env;
use crate::room_actor::RoomCmd;

const DEADLINE: Duration = Duration::from_secs(1);
const TOKEN: &str = "authorization";

#[derive(Clone)]
pub(crate) struct Settings {
    token: MetadataValue<Ascii>,
    ban_token: Option<MetadataValue<Ascii>>,
    peers: Vec<Endpoint>,
    discovery: Option<Discovery>,
    port: u16,
}

#[derive(Clone)]
struct Discovery {
    service: String,
    local: IpAddr,
    replicas: usize,
}

impl Discovery {
    fn members(&self, addresses: impl Iterator<Item = SocketAddr>) -> Option<Vec<Endpoint>> {
        // The downward API gives the primary address. Do not count dual-stack pods twice.
        let mut pods: BTreeSet<_> = addresses.filter(|addr| addr.is_ipv4() == self.local.is_ipv4()).collect();
        if pods.len() != self.replicas || !pods.iter().any(|addr| addr.ip() == self.local) {
            return None;
        }
        pods.retain(|addr| addr.ip() != self.local);
        pods.into_iter().map(|addr| Endpoint::from_shared(format!("http://{addr}")).ok()).collect()
    }
}

impl Settings {
    pub(crate) fn load(env: &Env) -> Result<Option<Self>, &'static str> {
        let service = env.str("SERVER_MODERATION_SERVICE");
        let local = env.str("SERVER_MODERATION_POD_IP");
        let replicas = env.str("SERVER_MODERATION_REPLICAS");
        let mut settings = Self::parse(env.str("SERVER_MODERATION_TOKEN"), env.str("SERVER_MODERATION_PEERS"))?;
        if let Some(value) = env.str("SERVER_MODERATION_BAN_TOKEN") {
            let settings = settings.as_mut().ok_or("SERVER_MODERATION_BAN_TOKEN requires SERVER_MODERATION_TOKEN")?;
            let token = credential(value).ok_or("Invalid SERVER_MODERATION_BAN_TOKEN")?;
            if token == settings.token {
                return Err("SERVER_MODERATION_BAN_TOKEN must differ from SERVER_MODERATION_TOKEN");
            }
            settings.ban_token = Some(token);
        }
        if let Some(settings) = settings.as_mut()
            && let Some(port) = env.str("SERVER_MODERATION_PORT")
        {
            settings.port = port.parse().ok().filter(|p| *p > 0).ok_or("Invalid SERVER_MODERATION_PORT")?;
        }
        match (service, local, replicas) {
            (None, None, None) => {}
            (Some(service), Some(local), Some(replicas)) => {
                let settings = settings.as_mut().ok_or("SERVER_MODERATION_SERVICE requires SERVER_MODERATION_TOKEN")?;
                if !settings.peers.is_empty() {
                    return Err("SERVER_MODERATION_SERVICE and SERVER_MODERATION_PEERS are mutually exclusive");
                }
                if !service.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.')) {
                    return Err("Invalid SERVER_MODERATION_SERVICE");
                }
                let local = local.parse().map_err(|_| "Invalid SERVER_MODERATION_POD_IP")?;
                let replicas = replicas.parse().ok().filter(|n| *n > 0).ok_or("Invalid SERVER_MODERATION_REPLICAS")?;
                settings.discovery = Some(Discovery { service, local, replicas });
            }
            _ => {
                return Err(
                    "Set SERVER_MODERATION_SERVICE, SERVER_MODERATION_POD_IP and SERVER_MODERATION_REPLICAS together",
                );
            }
        }
        Ok(settings)
    }

    async fn endpoints(&self) -> Option<Vec<Endpoint>> {
        let Some(discovery) = &self.discovery else { return Some(self.peers.clone()) };
        let addresses = tokio::net::lookup_host((discovery.service.as_str(), self.port)).await.ok()?;
        discovery.members(addresses)
    }

    fn parse(token: Option<String>, peers: Option<String>) -> Result<Option<Self>, &'static str> {
        let Some(token) = token else {
            return if peers.is_some() {
                Err("SERVER_MODERATION_PEERS requires SERVER_MODERATION_TOKEN")
            } else {
                Ok(None)
            };
        };
        let token = credential(token).ok_or("Invalid SERVER_MODERATION_TOKEN")?;
        let mut endpoints: Vec<Endpoint> = Vec::new();
        if let Some(peers) = peers {
            const INVALID: &str = "SERVER_MODERATION_PEERS requires distinct host:port entries";
            for entry in peers.split(',').map(str::trim) {
                let address: axum::http::uri::Authority = entry.parse().map_err(|_| INVALID)?;
                if entry.contains('@') || address.host().is_empty() || address.port_u16().unwrap_or_default() == 0 {
                    return Err(INVALID);
                }
                let endpoint = Endpoint::from_shared(format!("http://{address}")).map_err(|_| INVALID)?;
                if endpoints.iter().any(|other| other.uri() == endpoint.uri()) {
                    return Err(INVALID);
                }
                endpoints.push(endpoint);
            }
        }
        Ok(Some(Self { token, ban_token: None, peers: endpoints, discovery: None, port: 50053 }))
    }

    fn service(&self, state: AppState) -> RoomManagerServer<Peer> {
        let limit = state.config.grpc_max_message_size;
        RoomManagerServer::new(Peer { state, token: self.token.clone(), ban_token: self.ban_token.clone() })
            .max_decoding_message_size(limit)
            .max_encoding_message_size(limit)
    }

    async fn query(&self, endpoint: &Endpoint, world: &str, limit: usize) -> Option<Vec<WorldUser>> {
        let mut client = connect(endpoint, limit).await?;
        let request = authenticated(WorldUsersQuery { world: world.into() }, &self.token);
        Some(client.get_world_users(request).await.ok()?.into_inner().users)
    }
}

fn credential(value: String) -> Option<MetadataValue<Ascii>> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_graphic()) {
        return None;
    }
    let mut token = MetadataValue::try_from(value).ok()?;
    token.set_sensitive(true);
    Some(token)
}

async fn connect(endpoint: &Endpoint, limit: usize) -> Option<RoomManagerClient<Channel>> {
    let channel = endpoint.connect().await.ok()?;
    Some(RoomManagerClient::new(channel).max_decoding_message_size(limit).max_encoding_message_size(limit))
}

fn authenticated<T>(body: T, token: &MetadataValue<Ascii>) -> Request<T> {
    let mut request = Request::new(body);
    request.metadata_mut().insert(TOKEN, token.clone());
    request.set_timeout(DEADLINE);
    request
}

fn authorized<T>(request: &Request<T>, token: &MetadataValue<Ascii>) -> Result<(), Status> {
    let supplied = request.metadata().get(TOKEN).map_or(&[][..], |value| value.as_bytes());
    aws_lc_rs::constant_time::verify_slices_are_equal(token.as_bytes(), supplied)
        .map_err(|_| Status::unauthenticated("Invalid moderation credential"))
}

/// Only the originating server records the decision with Admin. Replicas evict matching tabs locally.
pub(crate) async fn relay_ban(app: &AppState, rooms: &[String], uuid: &str, reason: &str, banned: bool) {
    let Some(settings) = &app.config.moderation else { return };
    let Some(token) = &settings.ban_token else { return };
    let send = async {
        let endpoints = settings.endpoints().await?;
        let sends = endpoints.iter().map(|endpoint| async move {
            let client = connect(endpoint, app.config.grpc_max_message_size).await?;
            // A slow room must not hold back the other slots until the shared deadline.
            let mut calls = FuturesUnordered::new();
            let mut complete = true;
            for room in rooms {
                let mut client = client.clone();
                let message = BanMessage {
                    recipient_uuid: uuid.into(),
                    room_id: room.clone(),
                    message: reason.into(),
                    r#type: if banned { "banned" } else { "kicked" }.into(),
                };
                calls.push(async move { client.ban(authenticated(message, token)).await.is_ok() });
                if calls.len() == 16 {
                    complete &= calls.next().await == Some(true);
                }
            }
            while let Some(ok) = calls.next().await {
                complete &= ok;
            }
            complete.then_some(())
        });
        join_all(sends).await.into_iter().collect::<Option<()>>()
    };
    if tokio::time::timeout(DEADLINE, send).await.ok().flatten().is_none() {
        tracing::warn!("Could not deliver a moderation action to all replicas");
    }
}

/// Keep player addresses off the Room API listener, which may have a public ingress.
pub fn listener(state: &AppState) -> Option<((String, u16), axum::Router)> {
    let settings = state.config.moderation.as_ref()?;
    let host =
        settings.discovery.as_ref().map(|d| d.local.to_string()).unwrap_or_else(|| state.config.grpc_bind_host.clone());
    let routes = tonic::service::Routes::new(settings.service(state.clone())).into_axum_router();
    Some(((host, settings.port), routes))
}

struct Peer {
    state: AppState,
    ban_token: Option<MetadataValue<Ascii>>,
    token: MetadataValue<Ascii>,
}

#[tonic::async_trait]
impl RoomManager for Peer {
    async fn ban(&self, request: Request<BanMessage>) -> Result<Response<()>, Status> {
        let token = self.ban_token.as_ref().ok_or_else(|| Status::permission_denied("Remote bans disabled"))?;
        authorized(&request, token)?;
        let message = request.into_inner();
        let banned = match message.r#type.as_str() {
            "banned" => true,
            "kicked" => false,
            _ => return Err(Status::invalid_argument("Invalid moderation action")),
        };
        if let Some(room) = self.state.rooms.get(&message.room_id) {
            let command = RoomCmd::Kick { uuid: message.recipient_uuid, reason: message.message, banned };
            tokio::time::timeout(DEADLINE, room.send(command))
                .await
                .map_err(|_| Status::deadline_exceeded("Room did not respond"))?
                .map_err(|_| Status::unavailable("Room closed"))?;
        }
        Ok(Response::new(()))
    }

    async fn get_world_users(&self, request: Request<WorldUsersQuery>) -> Result<Response<WorldUsersAnswer>, Status> {
        authorized(&request, &self.token)?;
        let world = request.into_inner().world;
        if reqwest::Url::parse(&world).is_err() {
            return Err(Status::invalid_argument("Invalid world URL"));
        }
        let users = tokio::time::timeout(DEADLINE, local_users(&self.state, &world))
            .await
            .ok()
            .flatten()
            .ok_or_else(|| Status::unavailable("Incomplete room snapshot"))?;
        Ok(Response::new(WorldUsersAnswer { users }))
    }
}

fn belongs(world: &str, room: &str) -> bool {
    room.strip_prefix(world).is_some_and(|suffix| suffix.is_empty() || world.ends_with('/') || suffix.starts_with('/'))
}

async fn local_users(app: &AppState, world: &str) -> Option<Vec<WorldUser>> {
    let rooms = app.rooms.ready_matching(|url| belongs(world, url));
    let replies = rooms.into_iter().map(|room| async move {
        let (tx, rx) = tokio::sync::oneshot::channel();
        room.send(RoomCmd::Users(tx)).await.map_err(|_| ())?;
        rx.await.map_err(|_| ())
    });
    let mut result = Vec::new();
    for (room_url, users) in futures_util::future::try_join_all(replies).await.ok()? {
        result.extend(users.into_iter().map(|u| WorldUser {
            uuid: u.uuid,
            name: u.name,
            ip_address: u.ip,
            room_url: room_url.clone(),
        }));
    }
    Some(result)
}

pub async fn world_users(app: &AppState, world: &str) -> Option<Vec<WorldUser>> {
    if reqwest::Url::parse(world).is_err() {
        return Some(Vec::new());
    }
    tokio::time::timeout(DEADLINE, async {
        let Some(settings) = &app.config.moderation else { return local_users(app, world).await };
        let endpoints = settings.endpoints().await?;
        let peers = endpoints
            .iter()
            .map(|peer| async { settings.query(peer, world, app.config.grpc_max_message_size).await.ok_or(()) });
        let (mut users, replies) = tokio::try_join!(
            async { local_users(app, world).await.ok_or(()) },
            futures_util::future::try_join_all(peers)
        )
        .ok()?;
        users.extend(replies.into_iter().flatten().filter(|user| belongs(world, &user.room_url)));
        Some(users)
    })
    .await
    .ok()?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peer_configuration_requires_a_private_credential_and_an_explicit_roster() {
        assert!(Settings::parse(None, None).unwrap().is_none());
        assert!(Settings::parse(None, Some("peer:50051".into())).is_err());
        assert!(Settings::parse(Some("bad token".into()), None).is_err());
        let configure = |list: &str| Settings::parse(Some("fixture".into()), Some(list.into()));
        for invalid in ["peer", "peer:0", "peer:42,", "bad@peer:42", "peer:42,peer:42", "http://peer:42", "peer:42/x"] {
            assert!(configure(invalid).is_err(), "{invalid}");
        }
        assert_eq!(configure("peer:42, [::1]:50051").unwrap().unwrap().peers.len(), 2);
    }

    #[test]
    fn discovery_requires_self_and_every_expected_pod_in_the_primary_family() {
        let discovery = Discovery { service: "test".into(), local: "10.0.0.1".parse().unwrap(), replicas: 2 };
        let resolve =
            |ips: &[&str]| discovery.members(ips.iter().map(|ip| SocketAddr::new(ip.parse().unwrap(), 50053)));
        for ips in [&[][..], &["10.0.0.1"], &["10.0.0.2", "10.0.0.3"], &["10.0.0.1", "10.0.0.2", "10.0.0.3"]] {
            assert!(resolve(ips).is_none());
        }
        let peers = resolve(&["10.0.0.2", "::1", "10.0.0.1", "10.0.0.2"]).unwrap();
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].uri().authority().unwrap(), "10.0.0.2:50053");
    }

    #[tokio::test]
    async fn service_discovery_uses_the_private_port_and_rejects_partial_settings() {
        let mut vars = std::collections::HashMap::from([
            ("SERVER_MODERATION_TOKEN".to_string(), "fixture".to_string()),
            ("SERVER_MODERATION_SERVICE".into(), "localhost".into()),
            ("SERVER_MODERATION_PORT".into(), "51000".into()),
            ("SERVER_MODERATION_POD_IP".into(), "127.0.0.1".into()),
            ("SERVER_MODERATION_REPLICAS".into(), "1".into()),
        ]);
        let load = |vars| Settings::load(&Env::new(vars));
        let settings = load(vars.clone()).unwrap().unwrap();
        assert_eq!(settings.port, 51000);
        assert!(settings.endpoints().await.unwrap().is_empty());
        for key in vars.keys().filter(|key| *key != "SERVER_MODERATION_PORT") {
            let mut partial = vars.clone();
            partial.remove(key);
            assert!(load(partial).is_err());
        }
        vars.insert("SERVER_MODERATION_REPLICAS".into(), "2".into());
        assert!(load(vars.clone()).unwrap().unwrap().endpoints().await.is_none());
        vars.insert("SERVER_MODERATION_PEERS".into(), "peer:50053".into());
        assert!(load(vars).is_err());
    }

    fn server(token: &str, peers: &str) -> AppState {
        let env = crate::config::Env::new(
            [
                ("SECRET_KEY".into(), "fixture".into()),
                ("ROOM_API_SECRET_KEY".into(), "room-only".into()),
                ("SERVER_MODERATION_TOKEN".into(), token.into()),
                ("SERVER_MODERATION_PEERS".into(), peers.into()),
            ]
            .into_iter()
            .collect(),
        );
        AppState::new(crate::config::Config::load(env).unwrap())
    }

    async fn serve(routes: axum::Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        address.to_string()
    }

    #[tokio::test]
    async fn ban_rpc_rejects_disabled_actions_read_credentials_and_unknown_commands() {
        let settings = |token: &str| {
            Env::new(
                [
                    ("SECRET_KEY".into(), "fixture".into()),
                    ("SERVER_MODERATION_TOKEN".into(), "reader".into()),
                    ("SERVER_MODERATION_BAN_TOKEN".into(), token.into()),
                ]
                .into_iter()
                .collect(),
            )
        };
        assert!(crate::config::Config::load(settings("reader")).is_err());
        for (configured, supplied, action, expected) in [
            ("", "reader", "banned", tonic::Code::PermissionDenied),
            ("writer", "reader", "banned", tonic::Code::Unauthenticated),
            ("writer", "writer", "other", tonic::Code::InvalidArgument),
        ] {
            let peer = AppState::new(crate::config::Config::load(settings(configured)).unwrap());
            let address = serve(listener(&peer).unwrap().1).await;
            let endpoint = Endpoint::from_shared(format!("http://{address}")).unwrap();
            let mut client = connect(&endpoint, 4096).await.unwrap();
            let request = authenticated(
                BanMessage {
                    recipient_uuid: "target".into(),
                    room_id: "https://play.test/room".into(),
                    r#type: action.into(),
                    message: "fixture".into(),
                },
                &credential(supplied.into()).unwrap(),
            );
            assert_eq!(client.ban(request).await.unwrap_err().code(), expected);
            assert_eq!(peer.rooms.count(), 0);
        }
    }

    #[tokio::test]
    async fn a_room_api_key_cannot_read_moderation_data_and_missing_peers_invalidate_the_snapshot() {
        let peer = server("fixture-peer", "");
        let address = serve(listener(&peer).unwrap().1).await;
        let channel = Endpoint::from_shared(format!("http://{address}")).unwrap().connect().await.unwrap();
        let mut client = RoomManagerClient::new(channel);
        let world = "https://play.test/team";
        let mut request = Request::new(WorldUsersQuery { world: world.into() });
        request.metadata_mut().insert("x-api-key", "room-only".parse().unwrap());
        assert_eq!(client.get_world_users(request).await.unwrap_err().code(), tonic::Code::Unauthenticated);
        assert!(listener(&server("", "")).is_none());
        let disabled_address = serve(crate::room_api::routes(&peer).unwrap()).await;
        let app = server("fixture-peer", &format!("{address},{disabled_address}"));
        assert!(world_users(&app, world).await.is_none());
        let app = server("fixture-peer", &address);
        assert!(world_users(&app, world).await.unwrap().is_empty());

        // A ready mailbox that stops answering must not be mistaken for an empty room.
        let (tx, _stalled) = tokio::sync::mpsc::channel(1);
        let _hold = peer.rooms.get_or_spawn("https://play.test/team/room", || tx);
        assert!(tokio::time::timeout(Duration::from_secs(3), world_users(&app, world)).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn legacy_peer_replies_are_filtered_at_world_boundaries() {
        struct Legacy;
        #[tonic::async_trait]
        impl RoomManager for Legacy {
            async fn ban(&self, _: Request<BanMessage>) -> Result<Response<()>, Status> {
                Err(Status::unimplemented("Read only"))
            }

            async fn get_world_users(&self, _: Request<WorldUsersQuery>) -> Result<Response<WorldUsersAnswer>, Status> {
                let users = ["team", "team/lobby", "team-2", "teammate"]
                    .into_iter()
                    .map(|name| WorldUser {
                        name: name.into(),
                        room_url: format!("https://play.test/{name}"),
                        ..Default::default()
                    })
                    .collect();
                Ok(Response::new(WorldUsersAnswer { users }))
            }
        }
        let address = serve(tonic::service::Routes::new(RoomManagerServer::new(Legacy)).into_axum_router()).await;
        let users = world_users(&server("fixture-peer", &address), "https://play.test/team").await.unwrap();
        assert_eq!(users.into_iter().map(|user| user.name).collect::<Vec<_>>(), ["team", "team/lobby"]);
    }
}
