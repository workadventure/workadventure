//! Trusted, directly addressed replicas. An inbound RPC only inspects local rooms.
//! A partial answer must never authorize a ban by IP.

use std::collections::BTreeSet;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

mod delivery;
mod events;
mod maps;
pub(crate) mod routing;
pub(crate) use delivery::{Targets, announce, relay_ban};
pub(crate) use events::{AdminEvent, remote_rooms};
pub(crate) use maps::{editor_notifications, relay_map_change};
use wa_proto::messages as pb;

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
const ROOM_IDS_ONLY: &str = "wa-room-ids-only";
const TOKEN: &str = "authorization";

#[derive(Clone)]
pub(crate) struct Settings {
    token: MetadataValue<Ascii>,
    map_token: Option<MetadataValue<Ascii>>,
    routing: Option<routing::RoomRouting>,
    event_token: Option<MetadataValue<Ascii>>,
    announcement_token: Option<MetadataValue<Ascii>>,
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Coverage {
    Complete,
    BestEffort,
}

impl Discovery {
    fn members(&self, coverage: Coverage, addresses: impl Iterator<Item = SocketAddr>) -> Option<Vec<Endpoint>> {
        // The downward API gives the primary address. Do not count dual-stack pods twice.
        let mut pods: BTreeSet<_> = addresses.filter(|addr| addr.is_ipv4() == self.local.is_ipv4()).collect();
        if pods.len() > self.replicas
            || (pods.len() < self.replicas && coverage == Coverage::Complete)
            || !pods.iter().any(|addr| addr.ip() == self.local)
        {
            return None;
        }
        pods.retain(|addr| addr.ip() != self.local);
        pods.into_iter().map(|addr| Endpoint::from_shared(format!("http://{addr}")).ok()).collect()
    }
}

pub(crate) fn map_changes_enabled(app: &AppState) -> bool {
    app.config.moderation.as_ref().is_some_and(Settings::coordinates_maps)
}

impl Settings {
    pub(crate) fn coordinates_maps(&self) -> bool {
        self.map_token.is_some()
    }

    pub(crate) fn load(env: &Env) -> Result<Option<Self>, &'static str> {
        let service = env.str("SERVER_MODERATION_SERVICE");
        let local = env.str("SERVER_MODERATION_POD_IP");
        let replicas = env.str("SERVER_MODERATION_REPLICAS");
        let mut settings = Self::parse(env.str("SERVER_MODERATION_TOKEN"), env.str("SERVER_MODERATION_PEERS"))?;
        let mut used = Vec::new();
        let mut write_token = |key| -> Result<Option<MetadataValue<Ascii>>, &'static str> {
            let Some(value) = env.str(key) else { return Ok(None) };
            let reader = settings.as_ref().ok_or("Peer writes require SERVER_MODERATION_TOKEN")?;
            let token = credential(value).ok_or("Invalid peer write credential")?;
            if token == reader.token || used.contains(&token) {
                return Err("Peer write credentials must differ from all other peer credentials");
            }
            used.push(token.clone());
            Ok(Some(token))
        };
        let ban = write_token("SERVER_MODERATION_BAN_TOKEN")?;
        let announce = write_token("SERVER_ANNOUNCEMENT_TOKEN")?;
        let event = write_token("SERVER_ADMIN_EVENT_TOKEN")?;
        let map = write_token("SERVER_MAP_CHANGE_TOKEN")?;
        let route = write_token("SERVER_ROOM_ROUTING_TOKEN")?;
        if let Some(settings) = settings.as_mut() {
            settings.ban_token = ban;
            settings.announcement_token = announce;
            settings.event_token = event;
            settings.map_token = map;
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
        match (route, env.str("SERVER_ROOM_ROUTING_POD")) {
            (None, None) => {}
            (Some(token), Some(pod)) => {
                if env.str("ROOM_API_SECRET_KEY").is_some_and(|key| key.as_bytes() == token.as_bytes()) {
                    return Err("SERVER_ROOM_ROUTING_TOKEN must differ from ROOM_API_SECRET_KEY");
                }
                let settings = settings.as_mut().ok_or("Room routing requires peer discovery")?;
                let discovery = settings.discovery.as_ref().ok_or("Room routing requires SERVER_MODERATION_SERVICE")?;
                settings.routing = Some(routing::RoomRouting::new(token, discovery, settings.port, &pod)?);
            }
            _ => return Err("Set SERVER_ROOM_ROUTING_TOKEN and SERVER_ROOM_ROUTING_POD together"),
        }
        Ok(settings)
    }

    async fn endpoints(&self, coverage: Coverage) -> Option<Vec<Endpoint>> {
        let Some(discovery) = &self.discovery else { return Some(self.peers.clone()) };
        let addresses = tokio::net::lookup_host((discovery.service.as_str(), self.port)).await.ok()?;
        discovery.members(coverage, addresses)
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
        Ok(Some(Self {
            token,
            map_token: None,
            routing: None,
            event_token: None,
            announcement_token: None,
            ban_token: None,
            peers: endpoints,
            discovery: None,
            port: 50053,
        }))
    }

    fn service(&self, state: AppState) -> RoomManagerServer<Peer> {
        let limit = state.config.grpc_max_message_size;
        RoomManagerServer::new(Peer {
            state,
            event_token: self.event_token.clone(),
            announcement_token: self.announcement_token.clone(),
            token: self.token.clone(),
            ban_token: self.ban_token.clone(),
        })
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

/// Keep player addresses off the Room API listener, which may have a public ingress.
pub fn listener(state: &AppState) -> Option<((String, u16), axum::Router)> {
    let settings = state.config.moderation.as_ref()?;
    let host =
        settings.discovery.as_ref().map(|d| d.local.to_string()).unwrap_or_else(|| state.config.grpc_bind_host.clone());
    let mut routes = tonic::service::Routes::new(settings.service(state.clone()));
    if let Some(token) = &settings.map_token {
        routes = routes.add_service(maps::service(state.clone(), token.clone()));
    }
    if settings.routing.is_some() {
        routes = routes.add_service(crate::space_actor::relay::service(state.clone()));
        if state.config.raw.get("ADMIN_SOCKETS_TOKEN").is_some_and(|value| !value.is_empty()) {
            routes = routes.add_service(crate::admin_socket::replica::service(state.clone()));
        }
    }
    if settings.routing.is_some() && crate::room_api::enabled(state) {
        routes = routes.add_service(crate::room_api::private_service(state.clone()));
    }
    let mut router = routes.into_axum_router();
    if let Some(routing) = &settings.routing {
        router = router.merge(routing.private_router(state.clone()));
    }
    Some(((host, settings.port), router))
}

struct Peer {
    state: AppState,
    event_token: Option<MetadataValue<Ascii>>,
    announcement_token: Option<MetadataValue<Ascii>>,
    ban_token: Option<MetadataValue<Ascii>>,
    token: MetadataValue<Ascii>,
}

impl Peer {
    fn announcement<T>(&self, request: Request<T>) -> Result<T, Status> {
        let token = self
            .announcement_token
            .as_ref()
            .ok_or_else(|| Status::permission_denied("Remote announcements disabled"))?;
        authorized(&request, token)?;
        Ok(request.into_inner())
    }

    async fn deliver(&self, room_id: &str, command: RoomCmd) -> Result<Response<()>, Status> {
        if let Some(room) = self.state.rooms.get(room_id) {
            tokio::time::timeout(DEADLINE, room.send(command))
                .await
                .map_err(|_| Status::deadline_exceeded("Room did not respond"))?
                .map_err(|_| Status::unavailable("Room closed"))?;
        }
        Ok(Response::new(()))
    }
}
#[tonic::async_trait]
impl RoomManager for Peer {
    async fn dispatch_external_module_message(
        &self,
        request: Request<pb::ExternalModuleMessage>,
    ) -> Result<Response<()>, Status> {
        self.receive_event(request, AdminEvent::External).await
    }

    async fn dispatch_global_event(
        &self,
        request: Request<pb::DispatchGlobalEventRequest>,
    ) -> Result<Response<()>, Status> {
        self.receive_event(request, AdminEvent::Global).await
    }

    async fn send_refresh_room_prompt(
        &self,
        request: Request<pb::RefreshRoomPromptMessage>,
    ) -> Result<Response<()>, Status> {
        self.receive_event(request, AdminEvent::Refresh).await
    }

    async fn ban(&self, request: Request<BanMessage>) -> Result<Response<()>, Status> {
        let token = self.ban_token.as_ref().ok_or_else(|| Status::permission_denied("Remote bans disabled"))?;
        authorized(&request, token)?;
        let message = request.into_inner();
        let banned = match message.r#type.as_str() {
            "banned" => true,
            "kicked" => false,
            _ => return Err(Status::invalid_argument("Invalid moderation action")),
        };
        self.deliver(&message.room_id, RoomCmd::Kick { uuid: message.recipient_uuid, reason: message.message, banned })
            .await
    }

    async fn get_rooms(&self, request: Request<()>) -> Result<Response<pb::RoomsList>, Status> {
        authorized(&request, &self.token)?;
        // Announcement routing only needs the registry. A busy mailbox must not hide a destination.
        if request.metadata().get(ROOM_IDS_ONLY).is_some_and(|v| v == "1") {
            let room_description = self
                .state
                .rooms
                .ready_keys()
                .into_iter()
                .map(|room_id| pb::RoomDescription { room_id, ..Default::default() })
                .collect();
            return Ok(Response::new(pb::RoomsList { room_description }));
        }
        let rooms = self.state.rooms.ready_matching(|_| true);
        // Leave time for the partial snapshot to reach the caller before its RPC expires.
        let deadline = tokio::time::Instant::now() + DEADLINE * 3 / 4;
        let room_description = crate::admin::snapshots(rooms, deadline, |reply| RoomCmd::Describe { reply })
            .await
            .into_iter()
            .map(|(room_id, count)| pb::RoomDescription { room_id, nb_users: i32::try_from(count).unwrap_or(i32::MAX) })
            .collect();
        Ok(Response::new(pb::RoomsList { room_description }))
    }

    async fn send_admin_message_to_room(&self, request: Request<pb::AdminRoomMessage>) -> Result<Response<()>, Status> {
        let m = self.announcement(request)?;
        self.deliver(
            &m.room_id,
            RoomCmd::AdminMessage(pb::SendUserMessage {
                message: m.message,
                r#type: m.r#type,
                sender_name: m.sender_name,
                sender_textures: m.sender_textures,
                broadcast_to_world: m.broadcast_to_world,
                join_url: m.join_url,
            }),
        )
        .await
    }

    async fn send_world_full_warning_to_room(
        &self,
        request: Request<pb::WorldFullWarningToRoomMessage>,
    ) -> Result<Response<()>, Status> {
        let m = self.announcement(request)?;
        self.deliver(&m.room_id, RoomCmd::WorldFull).await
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
        let endpoints = settings.endpoints(Coverage::Complete).await?;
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
        let resolve = |ips: &[&str]| {
            discovery.members(Coverage::Complete, ips.iter().map(|ip| SocketAddr::new(ip.parse().unwrap(), 50053)))
        };
        for ips in [&[][..], &["10.0.0.1"], &["10.0.0.2", "10.0.0.3"], &["10.0.0.1", "10.0.0.2", "10.0.0.3"]] {
            assert!(resolve(ips).is_none());
        }
        let peers = resolve(&["10.0.0.2", "::1", "10.0.0.1", "10.0.0.2"]).unwrap();
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].uri().authority().unwrap(), "10.0.0.2:50053");
    }

    #[test]
    fn partial_discovery_keeps_known_destinations_only_for_best_effort_requests() {
        let discovery = Discovery { service: "test".into(), local: "10.0.0.1".parse().unwrap(), replicas: 3 };
        let resolve = |mode, ips: &[&str]| {
            discovery.members(mode, ips.iter().map(|ip| SocketAddr::new(ip.parse().unwrap(), 50053)))
        };
        let subset = ["10.0.0.1", "10.0.0.2"];
        assert!(resolve(Coverage::Complete, &subset).is_none());
        let peers = resolve(Coverage::BestEffort, &subset).unwrap();
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].uri().authority().unwrap(), "10.0.0.2:50053");
        assert!(resolve(Coverage::BestEffort, &["10.0.0.2"]).is_none());
        assert!(resolve(Coverage::BestEffort, &["10.0.0.1", "10.0.0.2", "10.0.0.3", "10.0.0.4"]).is_none());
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
        assert!(settings.endpoints(Coverage::Complete).await.unwrap().is_empty());
        for key in vars.keys().filter(|key| *key != "SERVER_MODERATION_PORT") {
            let mut partial = vars.clone();
            partial.remove(key);
            assert!(load(partial).is_err());
        }
        vars.insert("SERVER_MODERATION_REPLICAS".into(), "2".into());
        assert!(load(vars.clone()).unwrap().unwrap().endpoints(Coverage::Complete).await.is_none());
        vars.insert("SERVER_MODERATION_PEERS".into(), "peer:50053".into());
        assert!(load(vars).is_err());
    }

    #[tokio::test]
    async fn a_stalled_room_and_a_refusing_peer_do_not_hide_responsive_remote_rooms() {
        let peer = server("read", "localhost:1234");
        let (tx, _busy) = tokio::sync::mpsc::channel(1);
        let _busy_handle = peer.rooms.get_or_spawn("busy", || tx);
        let (tx, mut ready) = tokio::sync::mpsc::channel(1);
        let _ready_handle = peer.rooms.get_or_spawn("ready", || tx);
        let address = serve(listener(&peer).unwrap().1).await;
        let refusing = serve(listener(&server("other", "localhost:1234")).unwrap().1).await;
        let app = server("read", &format!("{address},{refusing}"));
        let respond = async {
            let Some(RoomCmd::Describe { reply }) = ready.recv().await else { panic!("missing room count request") };
            reply.send(("ready".into(), 3)).unwrap();
        };
        let (rooms, ()) =
            tokio::time::timeout(DEADLINE * 2, async { tokio::join!(remote_rooms(&app), respond) }).await.unwrap();
        assert_eq!(rooms, vec![("ready".into(), 3)]);
    }

    #[tokio::test]
    async fn admin_event_permissions_are_independent_and_loading_rooms_are_skipped() {
        let mut vars = std::collections::HashMap::from([
            ("SERVER_MODERATION_TOKEN".to_string(), "read".to_string()),
            ("SERVER_ANNOUNCEMENT_TOKEN".into(), "announce".into()),
            ("SERVER_MODERATION_BAN_TOKEN".into(), "ban".into()),
        ]);
        for token in ["read", "announce", "ban", "bad value"] {
            vars.insert("SERVER_ADMIN_EVENT_TOKEN".into(), token.into());
            assert!(Settings::load(&Env::new(vars.clone())).is_err());
        }
        let app = server("read", "localhost:1234");
        let (tx, mut queue) = tokio::sync::mpsc::channel(1);
        let _loading = app.rooms.get_or_spawn_loading("loading", |_| tx);
        for (key, expected) in [("", tonic::Code::PermissionDenied), ("events", tonic::Code::Unauthenticated)] {
            vars.insert("SERVER_ADMIN_EVENT_TOKEN".into(), key.into());
            let settings = Settings::load(&Env::new(vars.clone())).unwrap().unwrap();
            let address = serve(tonic::service::Routes::new(settings.service(app.clone())).into_axum_router()).await;
            let endpoint = Endpoint::from_shared(format!("http://{address}")).unwrap();
            let mut client = connect(&endpoint, 4096).await.unwrap();
            let token = credential("announce".into()).unwrap();
            assert_eq!(
                client
                    .send_refresh_room_prompt(authenticated(pb::RefreshRoomPromptMessage::default(), &token))
                    .await
                    .unwrap_err()
                    .code(),
                expected
            );
            assert_eq!(
                client
                    .dispatch_external_module_message(authenticated(pb::ExternalModuleMessage::default(), &token))
                    .await
                    .unwrap_err()
                    .code(),
                expected
            );
            assert_eq!(
                client
                    .dispatch_global_event(authenticated(pb::DispatchGlobalEventRequest::default(), &token))
                    .await
                    .unwrap_err()
                    .code(),
                expected
            );
            if !key.is_empty() {
                client
                    .dispatch_global_event(authenticated(
                        pb::DispatchGlobalEventRequest::default(),
                        &credential(key.into()).unwrap(),
                    ))
                    .await
                    .unwrap();
                assert!(matches!(queue.try_recv(), Err(tokio::sync::mpsc::error::TryRecvError::Empty)));
            }
        }
    }

    #[tokio::test]
    async fn announcement_writes_require_an_independent_credential() {
        let mut vars = std::collections::HashMap::from([
            ("SERVER_MODERATION_TOKEN".to_owned(), "reader".to_owned()),
            ("SERVER_MODERATION_BAN_TOKEN".into(), "ban".into()),
        ]);
        for token in ["reader", "ban", "invalid value"] {
            vars.insert("SERVER_ANNOUNCEMENT_TOKEN".into(), token.into());
            assert!(Settings::load(&Env::new(vars.clone())).is_err());
        }
        let state = server("reader", "localhost:1234");
        for (value, expected) in [("", tonic::Code::PermissionDenied), ("announcer", tonic::Code::Unauthenticated)] {
            vars.insert("SERVER_ANNOUNCEMENT_TOKEN".into(), value.into());
            let settings = Settings::load(&Env::new(vars.clone())).unwrap().unwrap();
            let address = serve(tonic::service::Routes::new(settings.service(state.clone())).into_axum_router()).await;
            let endpoint = Endpoint::from_shared(format!("http://{address}")).unwrap();
            let mut client = connect(&endpoint, 4096).await.unwrap();
            for token in ["reader", "ban"] {
                let token = credential(token.into()).unwrap();
                assert_eq!(
                    client
                        .send_admin_message_to_room(authenticated(pb::AdminRoomMessage::default(), &token))
                        .await
                        .unwrap_err()
                        .code(),
                    expected
                );
                assert_eq!(
                    client
                        .send_world_full_warning_to_room(authenticated(
                            pb::WorldFullWarningToRoomMessage::default(),
                            &token
                        ))
                        .await
                        .unwrap_err()
                        .code(),
                    expected
                );
            }
            assert_eq!(
                client.get_rooms(authenticated((), &credential("announcer".into()).unwrap())).await.unwrap_err().code(),
                tonic::Code::Unauthenticated
            );
        }
    }

    #[tokio::test]
    async fn remote_map_routing_does_not_wait_for_room_occupancy() {
        let mut vars = std::collections::HashMap::from([
            ("SECRET_KEY".to_owned(), "fixture".to_owned()),
            ("SERVER_MODERATION_TOKEN".into(), "reader".into()),
            ("SERVER_ANNOUNCEMENT_TOKEN".into(), "announcer".into()),
        ]);
        let replica = |vars| AppState::new(crate::config::Config::load(Env::new(vars)).unwrap());
        let peer = replica(vars.clone());
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let url = "https://play.test/~/maps/lobby.wam";
        let _room = peer.rooms.get_or_spawn(url, || tx);
        vars.insert("SERVER_MODERATION_PEERS".into(), serve(listener(&peer).unwrap().1).await);
        let targets = Targets::Maps {
            origin: "https://play.test".into(),
            maps: [crate::local_admin::wam_path(url).unwrap()].into(),
        };
        assert!(announce(&replica(vars), &targets, None).await);
        assert!(matches!(rx.try_recv(), Ok(RoomCmd::WorldFull)));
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
            async fn dispatch_external_module_message(
                &self,
                _: Request<pb::ExternalModuleMessage>,
            ) -> Result<Response<()>, Status> {
                Err(Status::unimplemented("Legacy"))
            }

            async fn dispatch_global_event(
                &self,
                _: Request<pb::DispatchGlobalEventRequest>,
            ) -> Result<Response<()>, Status> {
                Err(Status::unimplemented("Legacy"))
            }

            async fn send_refresh_room_prompt(
                &self,
                _: Request<pb::RefreshRoomPromptMessage>,
            ) -> Result<Response<()>, Status> {
                Err(Status::unimplemented("Legacy"))
            }

            async fn get_rooms(&self, _: Request<()>) -> Result<Response<pb::RoomsList>, Status> {
                Err(Status::unimplemented("Legacy"))
            }
            async fn send_admin_message_to_room(
                &self,
                _: Request<pb::AdminRoomMessage>,
            ) -> Result<Response<()>, Status> {
                Err(Status::unimplemented("Legacy"))
            }
            async fn send_world_full_warning_to_room(
                &self,
                _: Request<pb::WorldFullWarningToRoomMessage>,
            ) -> Result<Response<()>, Status> {
                Err(Status::unimplemented("Legacy"))
            }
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
