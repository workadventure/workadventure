use std::net::SocketAddr;

use wa_server::config::{Config, Env};
use wa_server::metrics::METRICS;
use wa_server::progress::{TrackedListener, WriteProgress};
use wa_server::{AppState, http, router};

/// Worker threads follow the CPU quota of the container: `available_parallelism` reads the cgroup limit on
/// Linux (`docker run --cpus=2` gives 2). TOKIO_WORKER_THREADS overrides it.
fn worker_threads() -> usize {
    std::env::var("TOKIO_WORKER_THREADS")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|&n| n > 0)
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()))
}

/// `healthcheck`: GET 127.0.0.1:<port>/ping, exit 0 when it answers pong (the image has no curl nor shell).
#[tokio::main(flavor = "current_thread")]
async fn healthcheck() -> Result<(), Box<dyn std::error::Error>> {
    let port = ["SERVER_HTTP_PORT", "PUSHER_HTTP_PORT"]
        .iter()
        .find_map(|k| std::env::var(k).ok().and_then(|v| v.parse::<u16>().ok()))
        .unwrap_or(3000);
    let mut response = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(3))
        .build()?
        .get(format!("http://127.0.0.1:{port}/ping"))
        .send()
        .await?;
    if response.status() != reqwest::StatusCode::OK {
        return Err("unexpected health status".into());
    }
    let mut remaining = b"pong".as_slice();
    while let Some(chunk) = response.chunk().await? {
        remaining = remaining.strip_prefix(chunk.as_ref()).ok_or("unexpected health response")?;
    }
    if !remaining.is_empty() {
        return Err("incomplete health response".into());
    }
    Ok(())
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("healthcheck") {
        std::process::exit(i32::from(healthcheck().is_err()));
    }
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let config = match Config::load(Env::from_process()) {
        Ok(config) => config,
        Err(errors) => {
            eprintln!("\n-----------------------------------------");
            eprintln!("FATAL ERRORS FOUND IN ENVIRONMENT VARIABLES!!!");
            eprintln!("-----------------------------------------");
            for e in errors {
                eprintln!("{e}");
            }
            std::process::exit(1);
        }
    };

    let workers = worker_threads();
    METRICS.worker_threads.set(workers as i64);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers)
        // Blocking work (map parsing, uploads, S3) goes to spawn_blocking: keep that pool bounded too.
        .max_blocking_threads(64)
        .enable_all()
        .build()
        .expect("tokio runtime");
    tracing::info!(workers, "starting");
    runtime.block_on(serve(config));
    // Do not wait indefinitely for a blocking worker after the shared drain deadline.
    runtime.shutdown_background();
}

fn initialize_runtime_state<T>(
    config: Config,
    initialize: impl FnOnce(Config, std::sync::Arc<wa_server::observability::Observability>, reqwest::Client) -> T,
) -> T {
    let http = reqwest::Client::new();
    let observability = std::sync::Arc::new(wa_server::observability::Observability::new(&config.raw, http.clone()));
    wa_server::observability::install_panic_hook(observability.clone());
    initialize(config, observability, http)
}

fn listen(
    servers: &mut tokio::task::JoinSet<()>,
    state: &AppState,
    listener: tokio::net::TcpListener,
    app: axum::Router,
) {
    let mut shutdown = state.shutdown.subscribe();
    servers.spawn(async move {
        let stop = async move {
            let _ = shutdown.wait_for(|stopping| *stopping).await;
        };
        axum::serve(TrackedListener(listener), app.into_make_service_with_connect_info::<WriteProgress>())
            .with_graceful_shutdown(stop)
            .await
            .expect("serve listener");
    });
}

async fn serve(config: Config) {
    let mut state = initialize_runtime_state(config, AppState::with_observability);
    let observability_task = state.observability.clone().spawn(state.shutdown.subscribe());
    #[cfg(target_os = "linux")]
    let cpu_task =
        tokio::spawn(state.cpu.clone().monitor(state.config.cpu_overheat_threshold, state.shutdown.subscribe()));
    // Like the pusher and the back: nothing listens before the admin gave its capabilities.
    state.admin = wa_server::admin_api::AdminApi::connect(&state).await;
    if let Some(admin) = &state.admin {
        state.page_script = wa_server::front::script(&state.config, Some(&admin.capabilities));
        state.analytics = wa_server::analytics::Analytics::new(&state.config, admin, state.http.clone());
        if let Some(a) = &state.analytics {
            a.spawn(&state.config);
        }
    }
    state.start_installation_statistics();
    tokio::spawn(wa_server::front::poll_template(state.clone()));
    let addr = SocketAddr::from(([0, 0, 0, 0], state.config.http_port));
    let listener = tokio::net::TcpListener::bind(addr).await.expect("bind HTTP port");
    tracing::info!(addr = %listener.local_addr().expect("HTTP listener address"), "HTTP and WebSocket server listening");

    let mut servers = tokio::task::JoinSet::new();
    if state.config.prometheus_port != 0 {
        let addr = SocketAddr::from(([0, 0, 0, 0], state.config.prometheus_port));
        let listener = tokio::net::TcpListener::bind(addr).await.expect("bind PROMETHEUS_PORT");
        let app = http::prometheus_routes().with_state(state.clone());
        listen(&mut servers, &state, listener, app);
    }

    let addr = SocketAddr::from(([0, 0, 0, 0], state.config.map_storage_port));
    let maps = tokio::net::TcpListener::bind(addr).await.expect("bind SERVER_MAP_STORAGE_PORT");
    tracing::info!(addr = %maps.local_addr().expect("map-storage listener address"), dir = %state.config.storage_directory, "map-storage listening");
    let app = wa_server::map_storage::router(state.clone());
    listen(&mut servers, &state, maps, app);

    if let Some(app) = wa_server::room_api::routes(&state) {
        let addr = (state.config.grpc_bind_host.as_str(), state.config.room_api_port);
        let grpc = tokio::net::TcpListener::bind(addr).await.expect("bind ROOM_API_PORT");
        tracing::info!(addr = %grpc.local_addr().expect("Room API listener address"), "Room API listening");
        listen(&mut servers, &state, grpc, app);
    }

    if let Some((addr, app)) = wa_server::moderation_peers::listener(&state) {
        let grpc = tokio::net::TcpListener::bind(addr).await.expect("bind SERVER_MODERATION_PORT");
        tracing::info!(addr = %grpc.local_addr().expect("moderation listener address"), "moderation RPC listening");
        listen(&mut servers, &state, grpc, app);
    }

    if state.config.ws_port != 0 && state.config.ws_port != state.config.http_port {
        let addr = SocketAddr::from(([0, 0, 0, 0], state.config.ws_port));
        let ws = tokio::net::TcpListener::bind(addr).await.expect("bind PUSHER_WS_PORT");
        tracing::info!(%addr, "WebSocket port listening");
        let app = router(state.clone());
        listen(&mut servers, &state, ws, app);
    }

    listen(&mut servers, &state, listener, router(state.clone()));
    tokio::select! {
        _ = shutdown_signal() => {}
        result = servers.join_next() => tracing::error!(?result, "listener stopped unexpectedly"),
    }
    state.shutdown.send_replace(true);
    let finish_services = async {
        #[cfg(target_os = "linux")]
        if let Err(error) = cpu_task.await {
            tracing::warn!(%error, "CPU monitor failed");
        }
        state.drain_recordings_after(servers.join_all()).await;
        state.storage.drain().await;
    };
    drain_on_shutdown(
        observability_task,
        state.observability.clone(),
        state.analytics.clone(),
        finish_services,
        state.redis.clone(),
        std::time::Duration::from_millis(state.config.drain_timeout_ms),
    )
    .await;
}

async fn drain_on_shutdown(
    mut observability_task: tokio::task::JoinHandle<()>,
    observability: std::sync::Arc<wa_server::observability::Observability>,
    analytics: Option<std::sync::Arc<wa_server::analytics::Analytics>>,
    finish_services: impl Future<Output = ()>,
    redis: std::sync::Arc<wa_server::redis_store::RedisStore>,
    drain_timeout: std::time::Duration,
) {
    let deadline = tokio::time::Instant::now() + drain_timeout;
    let analytics_deadline = deadline.into_std();
    let mut telemetry_finished = false;
    let flush_telemetry = async {
        let _ = (&mut observability_task).await;
        telemetry_finished = true;
    };
    let drain_analytics = async move {
        if let Some(analytics) = analytics {
            analytics.drain_until(analytics_deadline).await;
        }
    };
    if tokio::time::timeout_at(deadline, async {
        // Requests and storage hooks can finish after the shutdown signal flushed telemetry.
        let finish_and_flush = async {
            finish_services.await;
            observability.flush().await;
        };
        tokio::join!(flush_telemetry, drain_analytics, finish_and_flush);
        // Redis writes run throughout shutdown. Include writes queued while other drains were active.
        redis.drain().await;
    })
    .await
    .is_err()
    {
        if !telemetry_finished {
            observability_task.abort();
            let _ = observability_task.await;
        }
        observability.cancel_backlog_flush().await;
        tracing::warn!("shutdown drains exceeded DRAIN_TIMEOUT_MS");
    }
}

async fn shutdown_signal() {
    let ctrl_c = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("SIGTERM");
        tokio::select! {
            _ = ctrl_c => {},
            _ = term.recv() => {},
        }
    }
    #[cfg(not(unix))]
    let _ = ctrl_c.await;
}

#[cfg(test)]
mod shutdown_tests {
    use super::*;
    use axum::body::Bytes;
    use axum::extract::State;
    use axum::http::StatusCode;
    use axum::routing::post;
    use axum::{Json, Router};
    use serde_json::{Value, json};
    use std::sync::Arc;
    use tokio::sync::{Notify, Semaphore};
    use wa_server::admin_api::AdminApi;
    use wa_server::config::Env;
    use wa_server::error::ErrorReport;

    #[derive(Clone, Default)]
    struct PanicCaptures(Arc<std::sync::Mutex<Vec<Value>>>);

    async fn capture_posthog(State(captures): State<PanicCaptures>, Json(body): Json<Value>) -> StatusCode {
        captures.0.lock().unwrap().push(body);
        StatusCode::OK
    }

    #[derive(Clone)]
    struct ShutdownRequests {
        telemetry_started: Arc<Notify>,
        analytics_started: Arc<Notify>,
        release_telemetry: Arc<Semaphore>,
    }

    async fn hold_sentry(State(requests): State<ShutdownRequests>, _body: Bytes) -> StatusCode {
        requests.telemetry_started.notify_one();
        let permit = requests.release_telemetry.acquire().await.unwrap();
        permit.forget();
        StatusCode::OK
    }

    async fn accept_analytics(State(requests): State<ShutdownRequests>, Json(_body): Json<Value>) -> StatusCode {
        requests.analytics_started.notify_one();
        StatusCode::OK
    }

    #[tokio::test]
    async fn panic_during_state_initialization_is_captured_by_the_installed_hook() {
        let captures = PanicCaptures::default();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let sink = Router::new().route("/batch/", post(capture_posthog)).with_state(captures.clone());
        tokio::spawn(async move { axum::serve(listener, sink).await.unwrap() });

        let config = Config::load(Env::new(std::collections::HashMap::from([
            ("SECRET_KEY".to_owned(), "test-secret".to_owned()),
            ("POSTHOG_API_KEY".to_owned(), "phc-test-project".to_owned()),
            ("POSTHOG_URL".to_owned(), format!("http://{address}/")),
        ])))
        .unwrap();
        let observability_slot = Arc::new(std::sync::Mutex::new(None));
        let slot = observability_slot.clone();
        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            initialize_runtime_state(config, |_, observability, _| -> AppState {
                *slot.lock().unwrap() = Some(observability);
                panic!("state initialization token=t0k");
            });
        }));
        assert!(failed.is_err());

        let observability = observability_slot.lock().unwrap().take().expect("startup observability instance");
        observability.flush().await;
        let reports = captures.0.lock().unwrap().clone();
        assert_eq!(reports.len(), 1, "the startup panic should produce one captured report");
        let diagnostic = reports[0]["batch"][0]["properties"]["$exception_list"][0]["value"].as_str().unwrap();
        assert!(!diagnostic.contains("t0k"), "the panic report leaked the credential-shaped value: {diagnostic}");
    }

    #[tokio::test]
    async fn shutdown_flushes_errors_from_the_last_service_after_the_first_flush() {
        let captures = PanicCaptures::default();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let sink = Router::new().route("/batch/", post(capture_posthog)).with_state(captures.clone());
        tokio::spawn(async move { axum::serve(listener, sink).await.unwrap() });
        let config = Config::load(Env::new(
            [
                ("SECRET_KEY".into(), "test".into()),
                ("POSTHOG_API_KEY".into(), "phc-test-project".into()),
                ("POSTHOG_URL".into(), format!("http://{address}/")),
            ]
            .into(),
        ))
        .unwrap();
        let state = AppState::new(config);
        let telemetry = state.observability.clone();
        let initial = telemetry.clone().spawn(state.shutdown.subscribe());
        state.shutdown.send_replace(true);
        let (done, first_flush) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            initial.await.unwrap();
            done.send(()).unwrap();
        });
        let finish = async {
            first_flush.await.unwrap();
            telemetry.capture(ErrorReport::new("LateError", "last request failed", "pusher.error"));
        };
        drain_on_shutdown(task, state.observability, None, finish, state.redis, std::time::Duration::from_secs(2))
            .await;
        let received = captures.0.lock().unwrap();
        assert_eq!(received.len(), 1);
        assert_eq!(received[0]["batch"][0]["properties"]["$exception_list"][0]["value"], "last request failed");
    }

    /// Opens one long-lived gRPC stream, keeps it idle and returns how long the listeners took to stop.
    async fn idle_stream_at_shutdown(kind: &str) -> (Option<std::time::Duration>, tonic::Code) {
        use std::time::Duration;
        use tonic::codegen::tokio_stream::wrappers::ReceiverStream;
        use wa_proto::messages::space_replica_client::SpaceReplicaClient;
        use wa_proto::replica::admin_replica_client::AdminReplicaClient;
        use wa_proto::room_api::room_api_client::RoomApiClient;
        use wa_proto::{messages as pb, room_api as api};

        // Listeners are refused until the WAM of a stored room can be read.
        let storage = tempfile::tempdir().unwrap();
        std::fs::create_dir(storage.path().join("maps")).unwrap();
        let wam = r#"{"version":"2.1.0","mapUrl":"./idle.tmj","areas":[],"entities":{},"entityCollections":[]}"#;
        std::fs::write(storage.path().join("maps/idle.wam"), wam).unwrap();
        let vars = [
            ("STORAGE_DIRECTORY", storage.path().to_str().unwrap()),
            ("SECRET_KEY", "test"),
            ("FRONT_URL", "http://play.test/"),
            ("ROOM_API_SECRET_KEY", "public"),
            ("ADMIN_SOCKETS_TOKEN", "admin"),
            ("SERVER_MODERATION_TOKEN", "reader"),
            ("SERVER_MODERATION_SERVICE", "server.test"),
            ("SERVER_MODERATION_POD_IP", "127.0.0.1"),
            ("SERVER_MODERATION_REPLICAS", "1"),
            ("SERVER_ROOM_ROUTING_TOKEN", "route"),
            ("SERVER_ROOM_ROUTING_POD", "play-0"),
        ];
        let env = Env::new(vars.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect());
        let Ok(config) = Config::load(env) else { panic!("valid config") };
        let state = AppState::new(config);
        let mut servers = tokio::task::JoinSet::new();
        let public = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let private = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let connect = |listener: &tokio::net::TcpListener| {
            let url = format!("http://{}", listener.local_addr().unwrap());
            tonic::transport::Endpoint::from_shared(url).unwrap().connect_lazy()
        };
        let (rooms, replica) = (connect(&public), connect(&private));
        listen(&mut servers, &state, public, wa_server::room_api::routes(&state).unwrap());
        listen(&mut servers, &state, private, wa_server::moderation_peers::listener(&state).unwrap().1);

        fn signed<T>(body: T, key: &'static str, token: &'static str) -> tonic::Request<T> {
            let mut request = tonic::Request::new(body);
            request.metadata_mut().insert(key, token.parse().unwrap());
            request
        }
        // Reads until the server ends the stream, whatever it sent before.
        async fn last_status<T>(mut stream: tonic::Streaming<T>) -> tonic::Code {
            loop {
                match stream.message().await {
                    Ok(Some(_)) => {}
                    Ok(None) => return tonic::Code::Ok,
                    Err(status) => return status.code(),
                }
            }
        }
        let room = "http://play.test/~/maps/idle.wam".to_owned();
        let client = match kind {
            "listenVariable" => {
                let body = api::VariableRequest { room, name: "door".into() };
                let call = signed(body, "x-api-key", "public");
                tokio::spawn(last_status(RoomApiClient::new(rooms).listen_variable(call).await.unwrap().into_inner()))
            }
            "listenToEvent" => {
                let call = signed(api::EventRequest { room, name: "door".into() }, "x-api-key", "public");
                tokio::spawn(last_status(RoomApiClient::new(rooms).listen_to_event(call).await.unwrap().into_inner()))
            }
            "watch" => {
                let (commands, input) = tokio::sync::mpsc::channel(1);
                let call = signed(ReceiverStream::new(input), "authorization", "route");
                let stream = AdminReplicaClient::new(replica).watch(call).await.unwrap().into_inner();
                tokio::spawn(async move {
                    let _open = commands;
                    last_status(stream).await
                })
            }
            "participate" => {
                let (commands, input) = tokio::sync::mpsc::channel(1);
                let join = pb::ReplicaJoin {
                    key: "http://play.test.meeting".into(),
                    local_name: "meeting".into(),
                    user: Some(pb::SpaceUser { space_user_id: "alice".into(), ..Default::default() }),
                    query_id: 1,
                    ..Default::default()
                };
                let action = Some(pb::replica_command::Action::Join(join));
                commands.send(pb::ReplicaCommand { action }).await.unwrap();
                let call = signed(ReceiverStream::new(input), "authorization", "route");
                let mut stream = SpaceReplicaClient::new(replica).participate(call).await.unwrap().into_inner();
                assert!(stream.message().await.unwrap().is_some(), "the join is answered");
                tokio::spawn(async move {
                    let _open = commands;
                    last_status(stream).await
                })
            }
            _ => unreachable!(),
        };
        let start = tokio::time::Instant::now();
        state.shutdown.send_replace(true);
        let stopped =
            tokio::time::timeout(Duration::from_secs(2), async { while servers.join_next().await.is_some() {} });
        let elapsed = stopped.await.ok().map(|()| start.elapsed());
        servers.shutdown().await;
        let code = tokio::time::timeout(Duration::from_secs(2), client).await.map_or(tonic::Code::Ok, |c| c.unwrap());
        (elapsed, code)
    }

    #[tokio::test]
    async fn idle_grpc_streams_end_when_the_server_stops() {
        let mut held = Vec::new();
        for kind in ["listenVariable", "listenToEvent", "watch", "participate"] {
            let (elapsed, code) = idle_stream_at_shutdown(kind).await;
            if elapsed.is_none() || code != tonic::Code::Unavailable {
                held.push((kind, elapsed, code));
            }
        }
        assert!(held.is_empty(), "streams that held the listener or ended without UNAVAILABLE: {held:?}");
    }

    #[tokio::test]
    async fn a_pending_request_cannot_extend_the_listener_shutdown_deadline() {
        use std::time::Duration;
        let config = Config::load(Env::new([("SECRET_KEY".into(), "test".into())].into())).unwrap();
        let state = AppState::new(config);
        let mut servers = tokio::task::JoinSet::new();
        let primary = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ws = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = primary.local_addr().unwrap();
        let ws_address = ws.local_addr().unwrap();
        let started = Arc::new(Notify::new());
        let notify = started.clone();
        let app = Router::new().route(
            "/hold",
            axum::routing::get(move || async move {
                notify.notify_one();
                std::future::pending::<StatusCode>().await
            }),
        );
        listen(&mut servers, &state, primary, app);
        listen(&mut servers, &state, ws, router(state.clone()));
        let request = tokio::spawn(reqwest::get(format!("http://{address}/hold")));
        tokio::time::timeout(Duration::from_secs(2), started.notified()).await.unwrap();
        assert_eq!(reqwest::get(format!("http://{ws_address}/ping-backs")).await.unwrap().status(), 200);
        let limit = Duration::from_millis(100);
        let start = tokio::time::Instant::now();
        state.shutdown.send_replace(true);
        let finish = async move {
            servers.join_all().await;
        };
        let drain = drain_on_shutdown(
            tokio::spawn(async {}),
            state.observability.clone(),
            None,
            finish,
            state.redis.clone(),
            limit,
        );
        tokio::time::timeout(Duration::from_secs(2), drain).await.unwrap();
        assert!(start.elapsed() >= limit);
        for addr in [address, ws_address] {
            assert!(tokio::net::TcpStream::connect(addr).await.is_err());
        }
        request.abort();
    }

    /// A link that takes `rate` bytes a second for `slow_for`, then has no limit. Returns the client's end.
    async fn slow_link(address: SocketAddr, rate: usize, slow_for: std::time::Duration) -> tokio::io::DuplexStream {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.set_recv_buffer_size(128 * 1024).unwrap();
        let (mut download, mut upload) = socket.connect(address).await.unwrap().into_split();
        let (client, link) = tokio::io::duplex(64 * 1024);
        let (mut from_client, mut to_client) = tokio::io::split(link);
        tokio::spawn(async move { tokio::io::copy(&mut from_client, &mut upload).await });
        tokio::spawn(async move {
            let slow_until = tokio::time::Instant::now() + slow_for;
            let mut chunk = vec![0; rate / 10];
            while let Ok(read @ 1..) = download.read(&mut chunk).await {
                if to_client.write_all(&chunk[..read]).await.is_err() {
                    return;
                }
                if tokio::time::Instant::now() < slow_until {
                    tokio::time::sleep(std::time::Duration::from_secs(1).mul_f64(read as f64 / rate as f64)).await;
                }
            }
            let _ = to_client.shutdown().await;
        });
        client
    }

    #[tokio::test]
    async fn a_slow_client_that_keeps_reading_receives_a_large_frame_on_the_same_socket() {
        use futures_util::StreamExt;
        use std::time::Duration;
        use tokio_tungstenite::tungstenite::Message;
        use wa_server::outbox::Frame;

        let config = Config::load(Env::new([("SECRET_KEY".into(), "test".into())].into())).unwrap();
        let state = AppState::new(config);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let mut servers = tokio::task::JoinSet::new();
        listen(&mut servers, &state, listener, router(state.clone()));

        // Longer than the ten seconds a write may stay blocked without progress.
        let link = slow_link(address, 600_000, Duration::from_secs(13)).await;
        let url = format!(
            "ws://{address}/ws/room?roomId=http%3A%2F%2Fplay.test%2F_%2Fglobal%2Fmaps.test%2Fslow.json&version=v&chatID=\
             &roomName=r&cameraState=true&microphoneState=true&tabId=t&connectionId=slow"
        );
        let (mut client, _) = tokio_tungstenite::client_async(url, link).await.unwrap();
        client.next().await.unwrap().unwrap();
        let session = state.sessions.get("slow").unwrap().clone();

        // Far more than the socket buffers can absorb.
        let size = 15 * 1024 * 1024;
        session.push(Frame::Direct(vec![0; size].into()));
        let received = tokio::time::timeout(Duration::from_secs(40), async {
            loop {
                match client.next().await {
                    Some(Ok(Message::Binary(frame))) if frame.len() >= size => break Ok(()),
                    Some(Ok(_)) => {}
                    end => break Err(format!("the socket ended before the frame: {end:?}")),
                }
            }
        });
        assert_eq!(received.await.expect("the frame must arrive"), Ok(()));
        assert!(!session.is_disconnecting());
        servers.shutdown().await;
    }

    #[tokio::test]
    async fn shutdown_waits_for_queued_writes_even_during_an_outage() {
        use std::time::Duration;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let config = Config::load(Env::new(std::collections::HashMap::from([
            ("SECRET_KEY".into(), "test".into()),
            ("REDIS_HOST".into(), "127.0.0.1".into()),
            ("REDIS_PORT".into(), listener.local_addr().unwrap().port().to_string()),
        ])))
        .unwrap();
        let store = wa_server::redis_store::RedisStore::new(&config);
        store.drain().await;
        store.save_room_variable("room", "door", "true");
        let observability = Arc::new(wa_server::observability::Observability::new(&config.raw, reqwest::Client::new()));
        let limit = Duration::from_millis(100);
        let started = tokio::time::Instant::now();
        let draining =
            drain_on_shutdown(tokio::spawn(async {}), observability, None, std::future::ready(()), store, limit);
        tokio::time::timeout(Duration::from_secs(2), draining).await.expect("Redis must respect the shutdown deadline");
        assert!(started.elapsed() >= limit, "shutdown dropped unacknowledged writes");
    }

    #[tokio::test]
    async fn short_shutdown_deadlines_still_send_queued_analytics() {
        let requests = ShutdownRequests {
            analytics_started: Arc::new(Notify::new()),
            telemetry_started: Arc::new(Notify::new()),
            release_telemetry: Arc::new(Semaphore::new(0)),
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let sink =
            Router::new().route("/api/analytics/events-batch", post(accept_analytics)).with_state(requests.clone());
        tokio::spawn(async move { axum::serve(listener, sink).await.unwrap() });
        let config = Config::load(Env::new([("SECRET_KEY".into(), "test".into())].into())).unwrap();
        let admin = AdminApi::with(
            &format!("http://{address}"),
            "fixture",
            json!({"api/analytics/events-batch":"v1"}),
            reqwest::Client::new(),
        );
        let analytics = wa_server::analytics::Analytics::new(&config, &admin, reqwest::Client::new()).unwrap();
        analytics.enqueue(json!({"eventName":"queued"}));
        let state = AppState::new(config);
        drain_on_shutdown(
            tokio::spawn(async {}),
            state.observability,
            Some(analytics),
            std::future::ready(()),
            state.redis,
            std::time::Duration::from_millis(150),
        )
        .await;
        tokio::time::timeout(std::time::Duration::from_millis(50), requests.analytics_started.notified())
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn telemetry_analytics_and_recordings_share_one_shutdown_deadline() {
        let requests = ShutdownRequests {
            telemetry_started: Arc::new(Notify::new()),
            analytics_started: Arc::new(Notify::new()),
            release_telemetry: Arc::new(Semaphore::new(0)),
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let sink = Router::new()
            .route("/api/42/envelope/", post(hold_sentry))
            .route("/api/analytics/events-batch", post(accept_analytics))
            .with_state(requests.clone());
        tokio::spawn(async move { axum::serve(listener, sink).await.unwrap() });

        let config = Config::load(Env::new(std::collections::HashMap::from([
            ("SECRET_KEY".to_owned(), "test-secret".to_owned()),
            ("SENTRY_DSN_PUSHER".to_owned(), format!("http://public-key@{address}/42")),
        ])))
        .unwrap();
        let observability = Arc::new(wa_server::observability::Observability::new(&config.raw, reqwest::Client::new()));
        for index in 0..20 {
            observability.capture(ErrorReport::new("ShutdownError", format!("pending report {index}"), "pusher.error"));
        }
        let weak_observability = Arc::downgrade(&observability);
        tokio::time::timeout(std::time::Duration::from_secs(2), requests.telemetry_started.notified())
            .await
            .expect("backlog flush should reach the held Sentry endpoint");

        let admin = AdminApi::with(
            &format!("http://{address}"),
            "admin-token",
            json!({"api/analytics/events-batch": "v1"}),
            reqwest::Client::new(),
        );
        let analytics = wa_server::analytics::Analytics::new(&config, &admin, reqwest::Client::new()).unwrap();
        analytics.enqueue(json!({"eventName": "shutdown-test"}));

        let (shutdown, receiver) = tokio::sync::watch::channel(false);
        let observability_task = observability.clone().spawn(receiver);
        shutdown.send_replace(true);
        let mut draining = tokio::spawn(drain_on_shutdown(
            observability_task,
            observability.clone(),
            Some(analytics),
            std::future::pending(),
            wa_server::redis_store::RedisStore::new(&config),
            std::time::Duration::from_millis(500),
        ));

        let analytics_started =
            tokio::time::timeout(std::time::Duration::from_millis(350), requests.analytics_started.notified())
                .await
                .is_ok();
        let drain_finished = tokio::time::timeout(std::time::Duration::from_secs(1), &mut draining).await.is_ok();
        if !drain_finished {
            draining.abort();
            let _ = draining.await;
        }
        drop(observability);
        let backlog_kept_observability_alive = weak_observability.upgrade().is_some();
        requests.release_telemetry.add_permits(1);

        assert!(analytics_started, "analytics drain must start while telemetry is blocked");
        assert!(drain_finished, "all shutdown drains must stop at the shared deadline");
        assert!(
            !backlog_kept_observability_alive,
            "the backlog flusher must stop when the shared shutdown deadline expires"
        );
    }
}
