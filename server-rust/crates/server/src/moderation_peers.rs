//! Trusted, directly addressed replicas. An inbound RPC only inspects local rooms.
//! A partial answer must never authorize a ban by IP.

use std::time::Duration;

use tonic::metadata::{Ascii, MetadataValue};
use tonic::transport::Endpoint;
use tonic::{Request, Response, Status};
use wa_proto::messages::room_manager_client::RoomManagerClient;
use wa_proto::messages::room_manager_server::{RoomManager, RoomManagerServer};
use wa_proto::messages::{WorldUser, WorldUsersAnswer, WorldUsersQuery};

use crate::AppState;
use crate::room_actor::RoomCmd;

const DEADLINE: Duration = Duration::from_secs(1);
const TOKEN: &str = "authorization";

#[derive(Clone)]
pub(crate) struct Settings {
    token: MetadataValue<Ascii>,
    peers: Vec<Endpoint>,
}

impl Settings {
    pub(crate) fn parse(token: Option<String>, peers: Option<String>) -> Result<Option<Self>, &'static str> {
        let Some(token) = token else {
            return if peers.is_some() {
                Err("SERVER_MODERATION_PEERS requires SERVER_MODERATION_TOKEN")
            } else {
                Ok(None)
            };
        };
        if !token.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("SERVER_MODERATION_TOKEN must contain printable ASCII without spaces");
        }
        let mut token = MetadataValue::try_from(token).map_err(|_| "Invalid SERVER_MODERATION_TOKEN")?;
        token.set_sensitive(true);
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
        Ok(Some(Self { token, peers: endpoints }))
    }

    pub(crate) fn service(&self, state: AppState) -> RoomManagerServer<Peer> {
        let limit = state.config.grpc_max_message_size;
        RoomManagerServer::new(Peer { state, token: self.token.clone() })
            .max_decoding_message_size(limit)
            .max_encoding_message_size(limit)
    }

    async fn query(&self, endpoint: &Endpoint, world: &str, limit: usize) -> Option<Vec<WorldUser>> {
        let channel = endpoint.connect().await.ok()?;
        let mut client =
            RoomManagerClient::new(channel).max_decoding_message_size(limit).max_encoding_message_size(limit);
        let mut request = Request::new(WorldUsersQuery { world: world.into() });
        request.metadata_mut().insert(TOKEN, self.token.clone());
        request.set_timeout(DEADLINE);
        Some(client.get_world_users(request).await.ok()?.into_inner().users)
    }
}

pub(crate) struct Peer {
    state: AppState,
    token: MetadataValue<Ascii>,
}

#[tonic::async_trait]
impl RoomManager for Peer {
    async fn get_world_users(&self, request: Request<WorldUsersQuery>) -> Result<Response<WorldUsersAnswer>, Status> {
        let supplied = request.metadata().get(TOKEN).map_or(&[][..], |value| value.as_bytes());
        aws_lc_rs::constant_time::verify_slices_are_equal(self.token.as_bytes(), supplied)
            .map_err(|_| Status::unauthenticated("Invalid moderation credential"))?;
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
        let peers = settings
            .peers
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
    async fn a_room_api_key_cannot_read_moderation_data_and_missing_peers_invalidate_the_snapshot() {
        let peer = server("fixture-peer", "");
        let address = serve(crate::room_api::routes(&peer).unwrap()).await;
        let channel = Endpoint::from_shared(format!("http://{address}")).unwrap().connect().await.unwrap();
        let mut client = RoomManagerClient::new(channel);
        let world = "https://play.test/team";
        let mut request = Request::new(WorldUsersQuery { world: world.into() });
        request.metadata_mut().insert("x-api-key", "room-only".parse().unwrap());
        assert_eq!(client.get_world_users(request).await.unwrap_err().code(), tonic::Code::Unauthenticated);
        let disabled = server("", "");
        let disabled_address = serve(crate::room_api::routes(&disabled).unwrap()).await;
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
