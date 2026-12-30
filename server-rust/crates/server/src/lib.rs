//! Adapters and runtime around `wa-core`: HTTP and WebSocket transport, protobuf encoding, actors.
#![recursion_limit = "256"]

pub mod admin;
pub mod admin_api;
pub mod admin_queries;
pub mod admin_socket;
pub mod admin_types;
pub mod analytics;
mod auto_recorder;
pub mod avatar;
pub mod budget;
pub mod clock;
pub mod config;
pub mod content_encoding;
pub mod cpu;
pub mod custom_entities;
pub mod embed;
pub mod error;
pub mod front;
mod grants;
pub mod html;
pub mod http;
mod installation;
pub mod json_patch;
pub mod jwt;
pub mod livekit;
mod livekit_room;
pub mod local_admin;
pub mod logic;
pub mod map_storage;
pub mod matrix;
pub mod metrics;
pub mod moderation_peers;
pub mod move_limiter;
pub mod mustache;
pub mod observability;
pub mod oidc;
pub mod openapi;
pub mod outbox;
pub mod player_variables;
pub mod progress;
pub mod recordings;
pub mod redis_store;
pub mod registry;
mod request_body;
pub mod resume;
pub mod room_actor;
pub mod room_api;
pub mod room_map;
pub mod s3;
pub mod session;
pub mod space_actor;
pub mod url;
pub mod user_routes;
pub mod wire;
pub mod ws;

use std::sync::Arc;

use axum::Router;
use axum::routing::get;
use dashmap::DashMap;
use wa_core::RoomConfig;

use crate::config::Config;
use crate::front::FrontAssets;
use crate::registry::ActorRegistry;
use crate::room_actor::RoomCmd;
use crate::session::Session;
use crate::space_actor::SpaceCmd;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub room_config: RoomConfig,
    pub cpu: Arc<cpu::CpuTracker>,
    pub rooms: Arc<ActorRegistry<RoomCmd>>,
    pub(crate) livekit_rooms: livekit_room::Rooms,
    pub spaces: Arc<ActorRegistry<SpaceCmd>>,
    /// Sessions a client may resume, by connection id.
    pub sessions: Arc<DashMap<String, Arc<Session>>>,
    pub front: Arc<FrontAssets>,
    pub page_script: Arc<str>,
    pub http: reqwest::Client,
    pub oidc: Option<Arc<oidc::OidcConfig>>,
    desktop_codes: Arc<oidc::DesktopCodes>,
    /// The provider's endpoints, discovered on first use.
    pub oidc_provider: Arc<parking_lot::Mutex<Option<oidc::Provider>>>,
    pub budgets: session::Budgets,
    room_slots: Arc<tokio::sync::Semaphore>,
    pub storage: Arc<map_storage::Storage>,
    manifest_bucket: Arc<tokio::sync::OnceCell<Option<s3::Bucket>>>,
    pub(crate) recording_webhooks: Arc<DashMap<(String, String), space_actor::PendingRecording>>,
    pub redis: Arc<redis_store::RedisStore>,
    /// The remote admin (ADMIN_API_URL), set at startup once it answered; None: LocalAdmin.
    pub admin: Option<Arc<admin_api::AdminApi>>,
    /// A22, when the admin takes analytics.
    pub analytics: Option<Arc<analytics::Analytics>>,
    pub observability: Arc<observability::Observability>,
    /// Turns true on SIGTERM: sessions and spaces end their intervals before the queue is drained.
    pub shutdown: Arc<tokio::sync::watch::Sender<bool>>,
    // Recorders, egress requests, webhook deliveries and manifest uploads hold receivers.
    recording_shutdown: tokio::sync::watch::Sender<bool>,
    /// Synapse, when MATRIX_* is set: the chat rooms of the areas.
    pub matrix: Option<Arc<matrix::Matrix>>,
}

/// jsonwebtoken 10 picks its crypto backend once per process. livekit-token installs an HMAC-only one on its first
/// token if nothing is installed yet, after which every RS256 id_token is refused (InvalidAlgorithm): install the
/// full aws-lc backend first.
pub fn install_jwt_crypto() {
    let _ = jsonwebtoken::crypto::aws_lc::DEFAULT_PROVIDER.install_default();
}

/// The receiver keeps graceful shutdown waiting until the recording RPC finishes.
fn spawn_recording_task(
    guard: tokio::sync::watch::Receiver<bool>,
    task: impl Future<Output = ()> + Send + 'static,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        task.await;
        drop(guard);
    })
}

impl AppState {
    pub fn new(config: Config) -> Self {
        let http = reqwest::Client::new();
        let observability = Arc::new(observability::Observability::new(&config.raw, http.clone()));
        Self::with_observability(config, observability, http)
    }

    pub fn with_observability(
        config: Config,
        observability: Arc<observability::Observability>,
        http: reqwest::Client,
    ) -> Self {
        install_jwt_crypto();
        Self {
            cpu: Arc::new(cpu::CpuTracker::default()),
            room_config: RoomConfig {
                minimum_distance: config.minimum_distance,
                group_radius: config.group_radius,
                max_per_group: config.max_per_group,
                viewer_budget: config.viewer_budget,
            },
            rooms: Arc::new(ActorRegistry::new()),
            livekit_rooms: livekit_room::Rooms::default(),
            spaces: Arc::new(ActorRegistry::new()),
            sessions: Arc::new(DashMap::new()),
            front: Arc::new(FrontAssets::new(&config)),
            page_script: front::script(&config, None),
            matrix: matrix::Matrix::from_config(&config, reqwest::Client::new()),
            http,
            oidc: oidc::OidcConfig::from(&config).map(Arc::new),
            manifest_bucket: Arc::default(),
            desktop_codes: Arc::new(oidc::DesktopCodes::new(&config)),
            oidc_provider: Arc::new(parking_lot::Mutex::new(None)),
            room_slots: Arc::new(tokio::sync::Semaphore::new(
                config.max_connections.unwrap_or(usize::MAX).min(tokio::sync::Semaphore::MAX_PERMITS),
            )),
            budgets: session::Budgets {
                outboxes: Arc::new(budget::Budget::new(config.outbox_budget)),
                resume: Arc::new(budget::Budget::new(config.resume_budget)),
            },
            storage: Arc::new(map_storage::Storage::from_config(&config)),
            recording_webhooks: Arc::new(DashMap::new()),
            redis: redis_store::RedisStore::new(&config),
            admin: None,
            analytics: None,
            observability,
            shutdown: Arc::new(tokio::sync::watch::Sender::new(false)),
            recording_shutdown: tokio::sync::watch::Sender::new(false),
            config: Arc::new(config),
        }
    }

    pub(crate) fn spawn_recording_task(&self, task: impl Future<Output = ()> + Send + 'static) {
        spawn_recording_task(self.recording_shutdown.subscribe(), task);
    }

    /// Wake finalizers already waiting for LiveKit and include spaces still closing their meetings.
    pub async fn drain_recordings(&self) {
        self.drain_recordings_after(std::future::ready(())).await;
    }

    /// In-flight HTTP handlers can still accept final recording webhooks.
    pub async fn drain_recordings_after(&self, listeners: impl Future) {
        self.recording_shutdown.send_replace(true);
        listeners.await;
        self.recording_shutdown.closed().await;
    }

    /// A configured frontend must have a compatible template before the server is ready.
    pub fn is_ready(&self) -> bool {
        !*self.shutdown.borrow()
            && ((self.config.assets_internal_url.is_none() && self.config.front_assets_directory.is_none())
                || self.front.is_ready())
    }
}

pub fn router(state: AppState) -> Router {
    let routes = http::routes()
        .merge(admin::routes())
        .merge(user_routes::routes())
        .merge(openapi::routes(&state))
        .merge(front::routes())
        .merge(oidc::routes())
        .merge(matrix::routes())
        .route("/ws/room", moderation_peers::routing::public_route(&state))
        .route("/ws/admin/rooms", get(admin_socket::ws_admin_rooms))
        .layer(axum::middleware::from_fn_with_state(state.clone(), observability::capture_errors))
        .with_state(state.clone());
    // MethodRouter adds Allow after route middleware completes. CORS needs the final response.
    Router::new().fallback_service(routes).layer(axum::middleware::from_fn_with_state(state, http::cors))
}
