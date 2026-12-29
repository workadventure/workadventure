//! The pusher's query contract, from a real WebSocket through the HTTP admin boundary.
use std::collections::HashMap;

use axum::extract::Query;
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::{Json, Router, routing::get};
use serde_json::{Value, json};
use wa_bot::{Bot, Inbox, Incoming, Top};
use wa_proto::messages::{self as pb, answer_message::Answer, query_message::Query as Q};
use wa_server::config::{Config, Env};
use wa_server::{AppState, router};

use crate::harness::{WAIT, answer_to, bot, bot_with_ids, start_with};

const LOBBY: &str = "http://play.test/@/acme/world/lobby";
const STAGE: &str = "http://play.test/@/acme/world/stage";
const HALL: &str = "http://play.test/@/acme/world/hall";
const SLOW_ICE: &str = "http://play.test/@/acme/world/slow-ice";
const SEARCH: &str = "ação + @team&role=guest";

async fn admin(
    uri: Uri,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<Value>, StatusCode> {
    if headers.get(header::AUTHORIZATION).is_none_or(|v| v != "admin-test") {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let room = params.get("playUri").map(String::as_str);
    let text = params.get("searchText").map(String::as_str);
    let user = match room {
        Some(LOBBY) => "alice",
        Some(STAGE) => "presenter",
        _ => "bob",
    };
    Ok(Json(match uri.path() {
        "/api/room/access" => json!({
            "status": "ok", "email": null, "userUuid": user,
            "tags": if room == Some(STAGE) { ["admin"] } else { ["member"] },
            "visitCardUrl": null, "isCharacterTexturesValid": true, "characterTextures": [],
            "isCompanionTextureValid": true, "world": "acme", "userRoomToken": "", "canEdit": false,
            "canRecord": true
        }),
        "/api/map" => json!({"group":"acme","mapUrl":"http://maps.test/m.json"}),
        "/api/room/sameWorld" => {
            let bypass = params.get("bypassTagFilter").map(String::as_str);
            let tags = params.get("tags").map(String::as_str);
            if headers.get(header::ACCEPT_LANGUAGE).is_none_or(|v| v != "en")
                || params.get("roomUrl").is_none_or(|url| url != STAGE)
            {
                return Err(StatusCode::BAD_REQUEST);
            }
            let lobby = json!({"roomUrl":"./lobby","name":"Lobby","wamUrl":"https://maps.test/lobby.wam"});
            match (bypass, tags) {
                (Some("true"), Some("")) => {
                    json!([lobby, {"roomUrl":HALL,"name":"Hall"}, {"roomUrl":LOBBY}, {"roomUrl":"./hall"}])
                }
                (Some("false"), Some("admin")) => json!([lobby]),
                _ => return Err(StatusCode::BAD_REQUEST),
            }
        }
        "/api/room/tags" if params.len() == 1 => match params.get("roomUrl").map(String::as_str) {
            Some(LOBBY) => json!(["team", "member"]),
            Some(HALL) => return Err(StatusCode::SERVICE_UNAVAILABLE),
            _ => return Err(StatusCode::BAD_REQUEST),
        },
        "/api/world/tags" if params.len() == 2 => match (room, text) {
            (Some(LOBBY), Some(SEARCH)) => json!(["ação", "team"]),
            (Some(HALL), Some("")) => json!(["guests"]),
            (_, Some("offline")) => return Err(StatusCode::SERVICE_UNAVAILABLE),
            _ => return Err(StatusCode::BAD_REQUEST),
        },
        "/api/members" if params.len() == 2 && room == Some(LOBBY) && text == Some(SEARCH) => {
            json!([{"id":"one","name":null,"email":null,"visitCardUrl":"https://card.invalid","chatID":"@one:example.test"}])
        }
        "/api/members/partial" => {
            json!({"id":"one","visitCardUrl":"https://card.invalid","chatID":"@one:example.test"})
        }
        "/api/members/no-id" => json!({"name":"Alice"}),
        "/api/members/one" if params.is_empty() => {
            json!({"id":"one","name":null,"email":null,"visitCardUrl":"https://card.invalid","chatID":"@one:example.test"})
        }
        "/api/chat/members" if params.len() == 2 && room == Some(LOBBY) => match text {
            Some(SEARCH) => json!({"total":42,"members":[
                {"uuid":"one","email":null,"tags":["team"]},
                {"uuid":"two","email":"user@example.test","wokaName":"Bob","chatId":"@bob:example.test","tags":[]}
            ]}),
            Some("negative") => json!({"total":-1,"members":[]}),
            Some("no-email") => json!({"total":1,"members":[{"uuid":"one","tags":[]}]}),
            Some(field @ ("chatId" | "wokaName")) => {
                json!({"total":1,"members":[{"uuid":"one","email":null,"tags":[],(field):null}]})
            }
            _ => return Err(StatusCode::BAD_REQUEST),
        },
        _ => return Err(StatusCode::NOT_FOUND),
    }))
}

async fn refresh(headers: HeaderMap, Json(body): Json<Value>) -> Result<Json<Value>, StatusCode> {
    if headers.get(header::AUTHORIZATION).is_none_or(|v| v != "admin-test") {
        return Err(StatusCode::UNAUTHORIZED);
    }
    if body["provider"] == "malformed" {
        return Ok(Json(json!(["replacement", "private-token"])));
    }
    if body == json!({"accessToken":"fixture"}) {
        return Ok(Json(json!({"token":"renewed","message":"default"})));
    }
    if body == json!({"accessToken":"fixture","provider":"calendar","userIdentifier":"one"}) {
        return Ok(Json(json!({"token":"renewed","message":"ok"})));
    }
    Err(StatusCode::BAD_REQUEST)
}

async fn serve(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

async fn server() -> String {
    serve_with_admin(Router::new().route("/api/oauth/refreshtoken", axum::routing::post(refresh))).await
}

async fn serve_with_admin(routes: Router) -> String {
    serve(router(state_with_admin(routes).await)).await
}

async fn state_with_admin(routes: Router) -> AppState {
    let url = serve(routes.route("/{*path}", get(admin))).await;
    let config = Config::load(Env::new([("SECRET_KEY".into(), "test".into())].into_iter().collect())).unwrap();
    let mut state = AppState::new(config);
    state.admin = Some(wa_server::admin_api::AdminApi::with(&url, "admin-test", json!({}), reqwest::Client::new()));
    state
}

#[tokio::test]
async fn member_identifiers_round_trip_as_a_single_url_segment() {
    use axum::{extract::Path, routing::put};
    use wa_server::admin_api::AdminApi;

    let routes = Router::new()
        .route("/tenant/api/members/{id}", get(|Path(id): Path<String>| async move { Json(json!({"id":id})) }))
        .route(
            "/tenant/api/members/{id}/chatId",
            put(|Path(id): Path<String>, Json(body): Json<Value>| async move {
                if body["userIdentifier"] == id { StatusCode::NO_CONTENT } else { StatusCode::BAD_REQUEST }
            }),
        );
    let base = format!("{}/tenant", serve(routes).await);
    let admin = AdminApi::with(&base, "admin-test", json!({}), reqwest::Client::new());
    for id in ["alice+qa@test", "alice#dev@test", "org/ação?team", "name%2Ftag"] {
        assert_eq!(admin.member(id).await.unwrap().id, id);
        admin.update_chat_id(id, "@alice:test", LOBBY).await.unwrap();
    }
    for id in ["", ".", ".."] {
        assert!(admin.member(id).await.is_err());
        assert!(admin.update_chat_id(id, "@alice:test", LOBBY).await.is_err());
    }
}

#[tokio::test]
async fn root_relative_admin_uses_the_pusher_origin_for_capabilities() {
    let endpoint = serve(
        Router::new().route("/admin/api/capabilities", get(|| async { Json(json!({"api/domain/verify": "v1"})) })),
    )
    .await;
    let config = Config::load(Env::new(
        [
            ("SECRET_KEY".into(), "test".into()),
            ("PUSHER_URL".into(), format!("{endpoint}/play")),
            ("ADMIN_API_URL".into(), "/admin/".into()),
        ]
        .into(),
    ))
    .unwrap();
    let admin = tokio::time::timeout(WAIT, wa_server::admin_api::AdminApi::connect(&AppState::new(config)))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(admin.capabilities, json!({"api/domain/verify": "v1"}));
}

#[tokio::test]
async fn capabilities_retry_invalid_versions_before_enabling_custom_domains() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let attempts = Arc::new(AtomicUsize::new(0));
    let counter = attempts.clone();
    let capabilities = get(move || {
        let attempt = counter.fetch_add(1, Ordering::SeqCst);
        async move {
            Json(match attempt {
                0 => json!({"api/domain/verify": true}),
                1 => json!({"api/ban": null}),
                _ => json!({"api/domain/verify": "v1", "api/ice-servers": "v2", "unknown": "v1"}),
            })
        }
    });
    let (sent, mut received) = tokio::sync::mpsc::channel(1);
    let verify = get(move |headers: HeaderMap, Query(params): Query<HashMap<String, String>>| {
        let sent = sent.clone();
        async move {
            assert_eq!(headers[header::AUTHORIZATION], "admin-test");
            sent.send(params["uri"].clone()).await.unwrap();
            StatusCode::NO_CONTENT
        }
    });
    let internal =
        serve(Router::new().route("/api/capabilities", capabilities).route("/api/domain/verify", verify)).await;
    let config = Config::load(Env::new(
        [
            ("SECRET_KEY".into(), "test".into()),
            ("ADMIN_API_URL".into(), internal),
            ("ADMIN_API_TOKEN".into(), "admin-test".into()),
            ("ADMIN_API_RETRY_DELAY".into(), "1".into()),
        ]
        .into(),
    ))
    .unwrap();
    let mut state = AppState::new(config);
    let admin = tokio::time::timeout(WAIT, wa_server::admin_api::AdminApi::connect(&state)).await.unwrap().unwrap();
    assert_eq!(attempts.load(Ordering::SeqCst), 3);
    assert_eq!(admin.capabilities, json!({"api/domain/verify":"v1","api/ice-servers":"v2"}));
    state.admin = Some(admin);
    let endpoint = serve(router(state)).await;
    let tenant = "https://tenant.example/@/acme/world/lobby";
    // Desktop callback validation follows domain verification and requires no OIDC provider.
    let response = reqwest::Client::new()
        .get(format!("{endpoint}/login-screen"))
        .query(&[("playUri", tenant), ("desktop", "true")])
        .send()
        .await
        .unwrap();
    assert_eq!(received.try_recv().unwrap(), tenant);
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(response.text().await.unwrap(), "Invalid desktopCallbackUrl");
}

#[tokio::test]
async fn room_access_failures_match_on_me_and_the_room_socket() {
    use futures_util::StreamExt;

    let access = get(|Query(params): Query<HashMap<String, String>>| async move {
        match params["playUri"].as_str() {
            LOBBY => (StatusCode::OK, "{}"),
            STAGE => (StatusCode::OK, "not-json"),
            _ => (StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
        }
    });
    let endpoint = serve_with_admin(Router::new().route("/api/room/access", access)).await;
    let ws = endpoint.replacen("http", "ws", 1);
    let token =
        wa_server::jwt::create("test", wa_server::jwt::Claims { identifier: "alice".into(), ..Default::default() });
    let client = reqwest::Client::new();
    let invalid = "The server answered with an invalid response. The administrator has been notified.";
    let subtitle = "Something wrong happened while connecting!";
    for (room, code, title, details) in [
        (LOBBY, "ROOM_ACCESS_VALIDATION", "Invalid server response", invalid),
        (STAGE, "ROOM_ACCESS_VALIDATION", "Invalid server response", invalid),
        (HALL, "ROOM_ACCESS_ERROR", "Connection error", "Request failed with status code 503"),
    ] {
        let response = client
            .get(format!("{endpoint}/me"))
            .query(&[("token", token.as_str()), ("playUri", room)])
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({
                "status":"error", "type":"error", "code":code, "title":title, "subtitle":subtitle,
                "details":details, "image":""
            })
        );

        let url = format!(
            "{ws}/ws/room?roomId={room}&characterTextureIds=male1&version=dev&chatID=&roomName=&cameraState=false&microphoneState=false&tabId=access"
        );
        let (socket, _) = tokio_tungstenite::connect_async(url).await.unwrap();
        let (_sink, stream) = socket.split();
        let screen = Inbox::spawn(stream)
            .expect(WAIT, |m| match m {
                Incoming::Top(Top::ErrorScreenMessage(screen)) => Some(screen.clone()),
                _ => None,
            })
            .await
            .unwrap();
        assert_eq!(screen.code.as_deref(), Some(code));
        assert_eq!(screen.title.as_deref(), Some(title));
        assert_eq!(screen.subtitle.as_deref(), Some(subtitle));
        assert_eq!(screen.details.as_deref(), Some(details));
    }
}

#[tokio::test]
async fn room_access_and_space_users_agree_on_login_state_for_empty_tokens() {
    let (sent, mut received) = tokio::sync::mpsc::unbounded_channel();
    let access = get(move |uri: Uri, headers: HeaderMap, query: Query<HashMap<String, String>>| {
        let sent = sent.clone();
        async move {
            sent.send((query.get("accessToken").cloned(), query["isLogged"].clone())).unwrap();
            admin(uri, headers, query).await
        }
    });
    let endpoint = serve_with_admin(Router::new().route("/api/room/access", access)).await;
    for (access_token, logged, tab) in
        [(None, false, "absent"), (Some(""), false, "empty"), (Some("fixture"), true, "nonempty")]
    {
        let token = wa_server::jwt::create(
            "test",
            wa_server::jwt::Claims {
                identifier: "alice-login".into(),
                access_token: access_token.map(str::to_owned),
                ..Default::default()
            },
        );
        let (mut client, mut inbox) = bot_with_ids(&endpoint, LOBBY, "Alice", 100, 100, token, tab, tab).await;
        let (raw, flag) = received.try_recv().unwrap();
        assert_eq!(raw.as_deref(), access_token);
        assert_eq!(flag, if logged { "1" } else { "0" });

        let id = client.join_space(tab, &[]).await.unwrap();
        assert!(matches!(inbox.expect(WAIT, answer_to(id)).await.unwrap(), Answer::JoinSpaceAnswer(_)));
        client.watch_space(tab).await.unwrap();
        let observed = inbox
            .expect(WAIT, |message| match message {
                Incoming::Sub(wa_bot::Sub::InitSpaceUsersMessage(update)) if update.space_name == tab => update
                    .users
                    .iter()
                    .find(|user| user.space_user_id == client.space_user_id())
                    .map(|user| user.is_logged),
                _ => None,
            })
            .await
            .unwrap();
        assert_eq!(observed, logged);
        client.close().await;
    }
}

#[tokio::test]
async fn profile_and_room_socket_forward_saved_textures_and_optional_ids() {
    let (sent, mut received) = tokio::sync::mpsc::channel(1);
    let access = get(move |uri: Uri, headers: HeaderMap, query: Query<HashMap<String, String>>| {
        let sent = sent.clone();
        async move {
            let textures: Vec<_> = form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
                .filter(|(key, _)| key == "characterTextureIds[]")
                .map(|(_, value)| value.into_owned())
                .collect();
            sent.send((textures, query.get("companionTextureId").cloned(), query.get("chatID").cloned()))
                .await
                .unwrap();
            admin(uri, headers, query).await
        }
    });
    let endpoint = serve_with_admin(Router::new().route("/api/room/access", access)).await;
    let claims = wa_server::jwt::Claims { identifier: "alice-login".into(), ..Default::default() };
    let token = wa_server::jwt::create("test", claims);
    let client = reqwest::Client::new();
    let layers = ["body + face", "hair&hat=1", "óculos/2"];
    for (companion, chat_id) in
        [(Some("dog & cat+1"), Some("@alice+work:matrix.test")), (Some(""), None), (None, Some(""))]
    {
        let mut request = client.get(format!("{endpoint}/me")).query(&[("token", token.as_str()), ("playUri", LOBBY)]);
        for layer in layers {
            request = request.query(&[("localStorageCharacterTextureIds[]", layer)]);
        }
        if let Some(id) = companion {
            request = request.query(&[("localStorageCompanionTextureId", id)]);
        }
        if let Some(id) = chat_id {
            request = request.query(&[("chatID", id)]);
        }
        let profile: Value = request.send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
        assert_eq!(profile["status"], "ok");
        assert_eq!(profile["userUuid"], "alice");
        let (textures, received_companion, received_chat) = received.try_recv().unwrap();
        assert_eq!(textures, layers);
        assert_eq!(received_companion.as_deref(), companion);
        assert_eq!(received_chat.as_deref(), chat_id);

        let mut url = reqwest::Url::parse(&format!("{endpoint}/ws/room")).unwrap();
        url.set_scheme("ws").unwrap();
        url.query_pairs_mut().extend_pairs([
            ("roomId", LOBBY),
            ("version", "dev"),
            ("chatID", chat_id.unwrap_or_default()),
            ("roomName", ""),
            ("cameraState", "false"),
            ("microphoneState", "false"),
            ("tabId", "textures"),
        ]);
        for layer in layers {
            url.query_pairs_mut().append_pair("characterTextureIds", layer);
        }
        if let Some(id) = companion {
            url.query_pairs_mut().append_pair("companionTextureId", id);
        }
        let (mut socket, _) = tokio_tungstenite::connect_async(url.as_str()).await.unwrap();
        let (textures, received_companion, received_chat) =
            tokio::time::timeout(WAIT, received.recv()).await.unwrap().unwrap();
        assert_eq!(textures, layers);
        assert_eq!(received_companion.as_deref(), companion);
        // The socket requires chatID and uses an empty string to mean no Matrix account.
        assert_eq!(received_chat.as_deref(), chat_id.filter(|id| !id.is_empty()));
        socket.close(None).await.unwrap();
    }
}

#[tokio::test]
async fn local_profile_accepts_an_empty_companion_but_flags_an_unknown_selection() {
    let (endpoint, _) = start_with(&[("SECRET_KEY", "test")]).await;
    let claims =
        wa_server::jwt::Claims { identifier: "alice".into(), username: Some("Alice".into()), ..Default::default() };
    let token = wa_server::jwt::create("test", claims);
    let client = reqwest::Client::new();
    for (companion, valid) in [("", true), ("unknown-companion", false)] {
        let profile: Value = client
            .get(format!("{endpoint}/me"))
            .query(&[("token", token.as_str()), ("playUri", LOBBY), ("localStorageCompanionTextureId", companion)])
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(profile["isCompanionTextureValid"], valid);
        assert!(profile.get("companionTexture").is_none());
        assert_eq!(profile["username"], "Alice");
        assert_eq!(profile["authToken"], token);
    }
}

#[tokio::test]
async fn me_uses_the_token_name_only_when_admin_omits_the_name() {
    let claims = wa_server::jwt::Claims {
        identifier: "alice-login".into(),
        username: Some("Previous name".into()),
        ..Default::default()
    };
    let token = wa_server::jwt::create("test", claims);
    for name in [Some(json!("Current name")), Some(Value::Null), None] {
        let expected = name.clone().unwrap_or_else(|| json!("Previous name"));
        let access = get(move |uri: Uri, headers: HeaderMap, query: Query<HashMap<String, String>>| async move {
            let Json(mut member) = admin(uri, headers, query).await?;
            if let Some(value) = name {
                member["username"] = value;
            }
            Ok::<_, StatusCode>(Json(member))
        });
        let endpoint = serve_with_admin(Router::new().route("/api/room/access", access)).await;
        let profile: Value = reqwest::Client::new()
            .get(format!("{endpoint}/me"))
            .query(&[("token", token.as_str()), ("playUri", LOBBY)])
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(profile.get("username"), Some(&expected));
    }
}

async fn ask(client: &mut Bot, inbox: &mut Inbox, query: Q) -> Answer {
    let id = client.query(query).await.unwrap();
    inbox.expect(WAIT, answer_to(id)).await.unwrap()
}

async fn ice_server(capabilities: Value) -> (String, tokio::sync::mpsc::UnboundedReceiver<String>) {
    let internal = serve(
        Router::new()
            .route("/api/capabilities", get(move || async move { Json(capabilities) }))
            .route("/{*path}", get(admin)),
    )
    .await;
    let (calls, received) = tokio::sync::mpsc::unbounded_channel();
    let ice = get(move |headers: HeaderMap, Query(params): Query<HashMap<String, String>>| {
        let calls = calls.clone();
        async move {
            let room = params.get("roomUrl").ok_or(StatusCode::BAD_REQUEST)?;
            calls.send(room.clone()).unwrap();
            if headers.get(header::AUTHORIZATION).is_none_or(|v| v != "admin-test")
                || params.len() != 2
                || !params.contains_key("userIdentifier")
            {
                return Err(StatusCode::UNAUTHORIZED);
            }
            Ok(Json(match room.as_str() {
                SLOW_ICE => std::future::pending().await,
                HALL => return Err(StatusCode::SERVICE_UNAVAILABLE),
                STAGE => json!([{"urls":["turn:relay.test"],"username":null}]),
                "http://play.test/invalid" => json!([{"urls":[],"credentialType":"invalid"}]),
                LOBBY if params["userIdentifier"] == "alice" => json!([
                    {"urls":["stun:one.test","stun:two.test"]},
                    {"urls":["turn:relay.test"],"username":"u","credential":"fixture","credentialType":"password"},
                    {"urls":["turns:relay.test"],"credentialType":"oauth"}
                ]),
                _ => return Err(StatusCode::NOT_FOUND),
            }))
        }
    });
    let public = serve(Router::new().route("/api/ice-servers", ice)).await;
    let config = Config::load(Env::new(
        [
            ("SECRET_KEY".into(), "test".into()),
            ("ADMIN_API_URL".into(), internal),
            ("ADMIN_URL".into(), public),
            ("ADMIN_API_TOKEN".into(), "admin-test".into()),
            ("STUN_SERVER".into(), "stun:local.test".into()),
        ]
        .into(),
    ))
    .unwrap();
    let mut state = AppState::new(config);
    state.admin = tokio::time::timeout(WAIT, wa_server::admin_api::AdminApi::connect(&state)).await.unwrap();
    (serve(router(state)).await, received)
}

fn ice_query() -> Q {
    Q::IceServersQuery(pb::IceServersQuery {})
}

#[tokio::test]
async fn aborting_an_ice_lookup_releases_one_slot_for_other_room_queries() {
    let (server, mut calls) = ice_server(json!({"api/ice-servers":"v1"})).await;
    let (mut client, mut inbox) = bot(&server, SLOW_ICE, "Bob", 100, 100).await;
    let id = client.query(ice_query()).await.unwrap();
    for _ in 1..32 {
        client.query(ice_query()).await.unwrap();
    }
    tokio::time::timeout(WAIT, async {
        for _ in 0..32 {
            assert_eq!(calls.recv().await.as_deref(), Some(SLOW_ICE));
        }
    })
    .await
    .unwrap();
    let member = || Q::GetMemberQuery(pb::GetMemberQuery { uuid: "one".into() });
    assert!(matches!(ask(&mut client, &mut inbox, member()).await,
        Answer::Error(e) if e.message == "Too many concurrent queries"));
    client.send(pb::client_to_server_message::Message::AbortQueryMessage(pb::AbortQueryMessage { id })).await.unwrap();
    let answer = ask(&mut client, &mut inbox, member()).await;
    assert!(matches!(answer, Answer::GetMemberAnswer(_)), "{answer:?}");
    client.close().await;
}

#[tokio::test]
async fn ice_servers_use_the_public_admin_and_the_room_member_uuid() {
    let (server, mut calls) = ice_server(json!({"api/ice-servers":"v1"})).await;
    let (mut client, mut inbox) = bot(&server, LOBBY, "Alice", 100, 100).await;
    let answer = ask(&mut client, &mut inbox, ice_query()).await;
    assert_eq!(calls.try_recv().unwrap(), LOBBY);
    assert_eq!(
        answer,
        Answer::IceServersAnswer(pb::IceServersAnswer {
            ice_servers: vec![
                pb::IceServer { urls: vec!["stun:one.test".into(), "stun:two.test".into()], ..Default::default() },
                pb::IceServer {
                    urls: vec!["turn:relay.test".into()],
                    username: Some("u".into()),
                    credential: Some("fixture".into()),
                    credential_type: Some("password".into())
                },
                pb::IceServer {
                    urls: vec!["turns:relay.test".into()],
                    credential_type: Some("oauth".into()),
                    ..Default::default()
                },
            ]
        })
    );
}

#[tokio::test]
async fn ice_servers_fall_back_locally_only_when_the_capability_is_absent() {
    let (server, mut calls) = ice_server(json!({})).await;
    let (mut client, mut inbox) = bot(&server, LOBBY, "Alice", 100, 100).await;
    assert_eq!(
        ask(&mut client, &mut inbox, ice_query()).await,
        Answer::IceServersAnswer(pb::IceServersAnswer {
            ice_servers: vec![pb::IceServer { urls: vec!["stun:local.test".into()], ..Default::default() }]
        })
    );
    assert!(calls.try_recv().is_err());

    let (server, mut calls) = ice_server(json!({"api/ice-servers":"v2"})).await;
    for (room, error) in [(HALL, "503"), (STAGE, "Invalid answer"), ("http://play.test/invalid", "Invalid answer")] {
        let (mut client, mut inbox) = bot(&server, room, "Bob", 100, 100).await;
        let answer = ask(&mut client, &mut inbox, ice_query()).await;
        assert_eq!(calls.try_recv().unwrap(), room);
        assert!(matches!(answer, Answer::Error(e) if e.message.contains(error)));
    }
}

#[tokio::test]
async fn ice_servers_require_a_room_user_id_before_contacting_admin() {
    use futures_util::{SinkExt, StreamExt};
    use prost::Message as _;
    use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};

    let (server, mut calls) = ice_server(json!({"api/ice-servers":"v1"})).await;
    let ws = server.replacen("http", "ws", 1);
    let token = wa_server::jwt::create(
        "test",
        wa_server::jwt::Claims { identifier: "alice-login".into(), ..Default::default() },
    );
    let mut request = format!("{ws}/ws/room?roomId={LOBBY}&characterTextureIds=male1&version=dev&chatID=&roomName=&cameraState=false&microphoneState=false&tabId=ice")
        .into_client_request().unwrap();
    request.headers_mut().insert("Sec-WebSocket-Protocol", token.parse().unwrap());
    let (socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    let (mut sink, stream) = socket.split();
    let mut inbox = Inbox::spawn(stream);
    inbox.expect(WAIT, |m| matches!(m, Incoming::Top(Top::RoomConnectedMessage(_))).then_some(())).await.unwrap();
    let query = pb::QueryMessage { id: 42, query: Some(ice_query()) };
    let frame = pb::FrontToPusherWebSocketMessage {
        nonce: 1,
        message: Some(pb::ClientToServerMessage {
            message: Some(pb::client_to_server_message::Message::QueryMessage(query)),
        }),
    };
    sink.send(Message::Binary(frame.encode_to_vec().into())).await.unwrap();
    let answer = inbox.expect(WAIT, answer_to(42)).await.unwrap();
    assert!(matches!(answer, Answer::Error(e) if e.message == "User id not found"));
    assert!(calls.try_recv().is_err());
}

pub(super) async fn admin_pair(extra: &[(&str, &str)], with_admin: bool) -> (String, String) {
    let mut vars = HashMap::from([
        ("SECRET_KEY".to_string(), "test".to_string()),
        ("ADMIN_API_TOKEN".into(), "fixture".into()),
        ("SERVER_MODERATION_TOKEN".into(), "reader".into()),
        ("SERVER_ANNOUNCEMENT_TOKEN".into(), "announcer".into()),
        ("SERVER_ADMIN_EVENT_TOKEN".into(), "events".into()),
    ]);
    vars.extend(extra.iter().map(|(key, value)| (key.to_string(), value.to_string())));
    let admin = if with_admin { state_with_admin(Router::new()).await.admin } else { None };
    let replica = |vars| {
        let mut state = AppState::new(Config::load(Env::new(vars)).unwrap());
        state.admin = admin.clone();
        state
    };
    let mut peer_vars = vars.clone();
    peer_vars.insert("SERVER_ANNOUNCEMENT_TOKEN".into(), "announcer".into());
    peer_vars.insert("SERVER_ADMIN_EVENT_TOKEN".into(), "events".into());
    let remote = replica(peer_vars);
    let endpoint = serve(wa_server::moderation_peers::listener(&remote).unwrap().1).await;
    vars.insert("SERVER_MODERATION_PEERS".into(), endpoint.trim_start_matches("http://").into());
    (serve(router(replica(vars))).await, serve(router(remote)).await)
}

#[tokio::test]
async fn admin_announcements_and_capacity_reach_only_explicit_remote_targets() {
    let (server, peer) = admin_pair(&[], false).await;
    let (_bob, mut inbox) = bot(&peer, LOBBY, "Bob", 100, 100).await;
    let (_carol, mut other) = bot(&peer, HALL, "Carol", 100, 100).await;
    // Each successful POST queues its deliveries before the next one. A repeated
    // target would leave the previous event at the front of the inbox.
    for kind in ["message", "capacity", "message"] {
        inbox.clear();
        let response = reqwest::Client::new()
            .post(format!("{server}/message"))
            .header("Authorization", "fixture")
            .json(&json!({"type":kind,"text":"Notice","targets":[LOBBY,STAGE,LOBBY]}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let actual = inbox
            .expect(WAIT, |event| match event {
                Incoming::Top(Top::SendUserMessage(m)) => {
                    assert_eq!(
                        m,
                        &pb::SendUserMessage {
                            r#type: "message".into(),
                            message: "Notice".into(),
                            ..Default::default()
                        }
                    );
                    Some("message")
                }
                Incoming::Top(Top::WorldFullWarningMessage(_)) => Some("capacity"),
                _ => None,
            })
            .await
            .unwrap();
        assert_eq!(actual, kind);
    }
    assert!(
        other
            .expect(std::time::Duration::from_millis(200), |event| matches!(
                event,
                Incoming::Top(Top::SendUserMessage(_) | Top::WorldFullWarningMessage(_))
            )
            .then_some(()))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn admin_announcements_report_partial_delivery_when_a_peer_refuses() {
    let (server, peer) = admin_pair(&[("SERVER_ANNOUNCEMENT_TOKEN", "different")], false).await;
    let (_bob, mut local) = bot(&server, LOBBY, "Bob", 100, 100).await;
    let (_carol, mut remote) = bot(&peer, HALL, "Carol", 100, 100).await;
    let response = reqwest::Client::new()
        .post(format!("{server}/message"))
        .header("Authorization", "fixture")
        .json(&json!({"type":"message","text":"Notice","targets":[LOBBY,HALL]}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 503);
    assert!(response.text().await.unwrap().contains("Some targets may have received"));
    let notice =
        |event: &Incoming| matches!(event,Incoming::Top(Top::SendUserMessage(m)) if m.message=="Notice").then_some(());
    local.expect(WAIT, notice).await.unwrap();
    assert!(remote.expect(std::time::Duration::from_millis(200), notice).await.is_err());
}

async fn announce(alice: &mut Bot) {
    let message = pb::PlayGlobalMessage {
        r#type: "message".into(),
        content: "Meet on stage".into(),
        broadcast_to_world: true,
        join_url: "#moveTo=stage".into(),
    };
    alice.send(pb::client_to_server_message::Message::PlayGlobalMessage(message)).await.unwrap();
}

async fn expect_announcement(inbox: &mut Inbox, sender_room: &str) {
    let announcement = inbox
        .expect(WAIT, |message| match message {
            Incoming::Top(Top::SendUserMessage(m)) if m.message == "Meet on stage" => Some(m.clone()),
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(announcement.r#type, "message");
    assert!(announcement.broadcast_to_world);
    assert_eq!(announcement.sender_name, "Alice");
    assert_eq!(announcement.join_url, format!("{sender_room}#moveTo=stage"));
}

async fn expect_sender_error(inbox: &mut Inbox, reason: &str) {
    let error = inbox
        .expect(WAIT, |message| match message {
            Incoming::Top(Top::ErrorMessage(error)) => Some(error.message.clone()),
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(error, format!("An error occurred in pusher: {reason}"));
}

#[tokio::test]
async fn world_announcements_notify_unauthorized_senders() {
    let endpoint = server().await;
    let (mut bob, mut inbox) = bot(&endpoint, LOBBY, "Bob", 100, 100).await;
    announce(&mut bob).await;
    expect_sender_error(&mut inbox, "Client is not an admin!").await;
}

#[tokio::test]
async fn world_announcements_reject_invalid_targets_before_delivery() {
    let route =
        get(|| async { Json(json!([{"roomUrl":LOBBY,"name":"Lobby"},{"roomUrl":"http://[","name":"Invalid"}])) });
    let endpoint = serve_with_admin(Router::new().route("/api/room/sameWorld", route)).await;
    let (mut alice, mut inbox) = bot(&endpoint, STAGE, "Alice", 100, 100).await;
    let (_bob, mut lobby) = bot(&endpoint, LOBBY, "Bob", 100, 100).await;
    announce(&mut alice).await;
    expect_sender_error(&mut inbox, "Could not list the rooms of the world.").await;
    let delivered = lobby
        .expect(std::time::Duration::from_millis(200), |message| {
            matches!(message, Incoming::Top(Top::SendUserMessage(m)) if m.message == "Meet on stage").then_some(())
        })
        .await;
    assert!(delivered.is_err());
}

#[tokio::test]
async fn world_announcements_resolve_relative_and_absolute_admin_rooms() {
    let (endpoint, peer) = admin_pair(&[], true).await;
    let (mut alice, mut inbox) = bot(&endpoint, STAGE, "Alice", 100, 100).await;
    let (_bob, mut lobby) = bot(&endpoint, LOBBY, "Bob", 100, 100).await;
    let (_carol, mut hall) = bot(&peer, HALL, "Carol", 100, 100).await;
    let query = Q::RoomsFromSameWorldQuery(pb::RoomsFromSameWorldQuery {});
    let Answer::RoomsFromSameWorldAnswer(rooms) = ask(&mut alice, &mut inbox, query).await else {
        panic!("expected the room list");
    };
    assert_eq!(rooms.room_descriptions.len(), 1);
    let first = &rooms.room_descriptions[0];
    assert_eq!(first.room_url, "./lobby");
    assert_eq!(first.wam_url.as_deref(), Some("https://maps.test/lobby.wam"));

    announce(&mut alice).await;
    expect_announcement(&mut lobby, STAGE).await;
    expect_announcement(&mut hall, STAGE).await;
    reqwest::Client::new()
        .post(format!("{endpoint}/message"))
        .header("Authorization", "fixture")
        .json(&json!({"type":"capacity","text":"","targets":[LOBBY,HALL]}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    for events in [&mut lobby, &mut hall] {
        events.clear();
        let reached_marker = events
            .expect(WAIT, |event| match event {
                Incoming::Top(Top::SendUserMessage(_)) => Some(false),
                Incoming::Top(Top::WorldFullWarningMessage(_)) => Some(true),
                _ => None,
            })
            .await
            .unwrap();
        assert!(reached_marker, "duplicate world announcement");
    }
}

#[tokio::test]
async fn world_announcements_reach_the_hall_while_the_lobby_is_busy() {
    use wa_server::room_actor::RoomCmd;
    let state = state_with_admin(Router::new()).await;
    let (tx, mut lobby) = tokio::sync::mpsc::channel(1);
    let handle = state.rooms.get_or_spawn(LOBBY, || tx);
    assert!(handle.try_send(RoomCmd::WorldFull).is_ok());
    let endpoint = serve(router(state)).await;
    let (mut alice, _inbox) = bot(&endpoint, STAGE, "Alice", 100, 100).await;
    let (_carol, mut hall) = bot(&endpoint, HALL, "Carol", 100, 100).await;

    announce(&mut alice).await;
    expect_announcement(&mut hall, STAGE).await;
    assert!(matches!(lobby.try_recv(), Ok(RoomCmd::WorldFull)));
    let Some(RoomCmd::AdminMessage(message)) = tokio::time::timeout(WAIT, lobby.recv()).await.unwrap() else {
        panic!("missing queued world announcement");
    };
    assert_eq!(message.message, "Meet on stage");
    assert_eq!(message.sender_name, "Alice");
    assert!(message.broadcast_to_world);
}

#[tokio::test]
async fn world_announcements_reach_other_local_map_storage_rooms() {
    let dir = std::env::temp_dir().join(format!("wa-announcement-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    let wam = r#"{"version":"2.1.0","mapUrl":"./room.tmj","areas":[],"entities":{},"entityCollections":[]}"#;
    std::fs::write(dir.join("maps/room.tmj"), r#"{"properties":[]}"#).unwrap();
    for name in ["stage", "lobby", "Lobby(2)", "Team+1", "Team 1", "Lobby%282%29"] {
        std::fs::write(dir.join(format!("maps/{name}.wam")), wam).unwrap();
    }
    let (server, peer) = admin_pair(
        &[
            ("SECRET_KEY", "test"),
            ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
            ("PUBLIC_MAP_STORAGE_URL", "http://maps.test"),
        ],
        false,
    )
    .await;
    let token = wa_server::jwt::create(
        "test",
        wa_server::jwt::Claims { identifier: "alice".into(), tags: Some(vec!["admin".into()]), ..Default::default() },
    );
    let stage = "http://play.test/~/maps/stage.wam";
    let (mut alice, mut inbox) = bot_with_ids(&server, stage, "Alice", 100, 100, token, "tab", "connection").await;
    let (_guest, mut same_room) = bot(&peer, stage, "Guest", 100, 100).await;
    let (_bob, mut lobby) = bot(&server, "http://play.test/~/maps/lobby.wam", "Bob", 100, 100).await;
    let (_carol, mut literal) = bot(&peer, "http://play.test/~/maps/Lobby(2).wam", "Carol", 100, 100).await;
    let (_dave, mut encoded) = bot(&peer, "http://play.test/~/maps/Lobby%282%29.wam", "Dave", 100, 100).await;
    let (_eve, mut other) = bot(&peer, "http://other.test/~/maps/Lobby(2).wam", "Eve", 100, 100).await;
    let (_frank, mut plus) = bot(&server, "http://play.test/~/maps/Team+1.wam", "Frank", 100, 100).await;
    let (_grace, mut space) = bot(&server, "http://play.test/~/maps/Team%201.wam", "Grace", 100, 100).await;
    let (_heidi, mut percent) = bot(&peer, "http://play.test/~/maps/Lobby%25282%2529.wam", "Heidi", 100, 100).await;
    // Only the maps still in the storage belong to the world, whatever similarly encoded rooms are open.
    for unlisted in ["Team 1", "Lobby%282%29"] {
        std::fs::remove_file(dir.join(format!("maps/{unlisted}.wam"))).unwrap();
    }
    announce(&mut alice).await;
    expect_announcement(&mut lobby, stage).await;
    expect_announcement(&mut inbox, stage).await;
    expect_announcement(&mut same_room, stage).await;
    expect_announcement(&mut literal, stage).await;
    expect_announcement(&mut encoded, stage).await;
    expect_announcement(&mut plus, stage).await;
    same_room.clear();
    inbox.clear();
    literal.clear();
    alice
        .send(pb::client_to_server_message::Message::PlayGlobalMessage(pb::PlayGlobalMessage {
            r#type: "message".into(),
            content: "Stage only".into(),
            broadcast_to_world: false,
            join_url: "https://other.test/".into(),
        }))
        .await
        .unwrap();
    let next = |event: &Incoming| match event {
        Incoming::Top(Top::SendUserMessage(m)) => Some(m.clone()),
        _ => None,
    };
    let delivered = same_room.expect(WAIT, next).await.unwrap();
    assert_eq!(delivered, inbox.expect(WAIT, next).await.unwrap());
    assert_eq!(delivered.message, "Stage only");
    assert!(!delivered.broadcast_to_world);
    assert!(delivered.join_url.is_empty());
    for excluded in [&mut other, &mut space, &mut percent, &mut literal] {
        assert!(
            excluded
                .expect(std::time::Duration::from_millis(200), |m| match m {
                    Incoming::Top(Top::SendUserMessage(_)) => Some(()),
                    _ => None,
                })
                .await
                .is_err()
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn player_reports_forward_the_session_identity_and_survive_admin_failure() {
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let report = axum::routing::post(move |headers: HeaderMap, Json(body): Json<Value>| {
        let tx = tx.clone();
        async move {
            tx.send((headers, body)).await.unwrap();
            StatusCode::SERVICE_UNAVAILABLE
        }
    });
    let endpoint = serve_with_admin(Router::new().route("/api/report", report)).await;
    let (mut alice, mut inbox) = bot(&endpoint, LOBBY, "Alice", 100, 100).await;
    let message = pb::ReportPlayerMessage { reported_user_uuid: "bob".into(), report_comment: "Spamming".into() };
    alice.send(pb::client_to_server_message::Message::ReportPlayerMessage(message)).await.unwrap();
    let (headers, body) = tokio::time::timeout(WAIT, rx.recv()).await.unwrap().unwrap();
    assert_eq!(headers[header::AUTHORIZATION], "admin-test");
    assert_eq!(headers[header::ACCEPT_LANGUAGE], "en");
    assert_eq!(
        body,
        json!({
            "reportedUserUuid":"bob","reportedUserComment":"Spamming","reporterUserUuid":"alice","reportWorldSlug":LOBBY
        })
    );
    let tags = ask(&mut alice, &mut inbox, Q::RoomTagsQuery(pb::RoomTagsQuery {})).await;
    assert!(matches!(tags, Answer::RoomTagsAnswer(_)));
}

fn search_tags(text: &str) -> Q {
    Q::SearchTagsQuery(pb::SearchTagsQuery { search_text: text.into() })
}

fn chat_members(text: &str) -> Q {
    Q::ChatMembersQuery(pb::ChatMembersQuery { search_text: text.into() })
}

#[tokio::test]
async fn tags_use_the_session_room_and_only_room_tags_swallow_admin_failures() {
    let endpoint = server().await;
    let (mut alice, mut ia) = bot(&endpoint, LOBBY, "Alice", 100, 100).await;
    let (mut bob, mut ib) = bot(&endpoint, HALL, "Bob", 100, 100).await;
    let room_tags = Q::RoomTagsQuery(pb::RoomTagsQuery {});
    assert_eq!(
        ask(&mut alice, &mut ia, room_tags.clone()).await,
        Answer::RoomTagsAnswer(pb::RoomTagsAnswer { tags: vec!["team".into(), "member".into()] })
    );
    assert_eq!(ask(&mut bob, &mut ib, room_tags).await, Answer::RoomTagsAnswer(pb::RoomTagsAnswer::default()));
    assert_eq!(
        ask(&mut alice, &mut ia, search_tags(SEARCH)).await,
        Answer::SearchTagsAnswer(pb::SearchTagsAnswer { tags: vec!["ação".into(), "team".into()] })
    );
    assert_eq!(
        ask(&mut bob, &mut ib, search_tags("")).await,
        Answer::SearchTagsAnswer(pb::SearchTagsAnswer { tags: vec!["guests".into()] })
    );
    assert!(
        matches!(ask(&mut bob, &mut ib, search_tags("offline")).await, Answer::Error(e) if e.message.contains("503"))
    );
    alice.close().await;
    bob.close().await;
}

#[tokio::test]
async fn aborted_chat_searches_free_slots_for_the_next_filter() {
    let (started, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let members = get(move |Query(params): Query<HashMap<String, String>>| {
        let started = started.clone();
        async move {
            if params["searchText"] == "slow" {
                started.send(()).unwrap();
                std::future::pending::<()>().await;
            }
            Json(json!({"total":0,"members":[]}))
        }
    });
    let endpoint = serve_with_admin(Router::new().route("/api/chat/members", members)).await;
    let (mut client, mut inbox) = bot(&endpoint, LOBBY, "Alice", 100, 100).await;
    let mut ids = Vec::new();
    for _ in 0..32 {
        ids.push(client.query(chat_members("slow")).await.unwrap());
    }
    tokio::time::timeout(WAIT, async {
        for _ in &ids {
            requests.recv().await.unwrap();
        }
    })
    .await
    .expect("all pending searches must reach the admin");
    assert!(matches!(ask(&mut client, &mut inbox, chat_members("full")).await,
        Answer::Error(e) if e.message == "Too many concurrent queries"));
    for id in ids {
        client
            .send(pb::client_to_server_message::Message::AbortQueryMessage(pb::AbortQueryMessage { id }))
            .await
            .unwrap();
    }
    assert_eq!(
        ask(&mut client, &mut inbox, chat_members("latest")).await,
        Answer::ChatMembersAnswer(pb::ChatMembersAnswer::default())
    );
    client.close().await;
}

#[tokio::test]
async fn chat_members_preserve_total_and_reject_invalid_admin_data() {
    let endpoint = server().await;
    let (mut client, mut inbox) = bot(&endpoint, LOBBY, "Alice", 100, 100).await;
    let answer = ask(&mut client, &mut inbox, chat_members(SEARCH)).await;
    assert_eq!(
        answer,
        Answer::ChatMembersAnswer(pb::ChatMembersAnswer {
            total: 42,
            members: vec![
                pb::ChatMember { uuid: "one".into(), tags: vec!["team".into()], ..Default::default() },
                pb::ChatMember {
                    uuid: "two".into(),
                    email: Some("user@example.test".into()),
                    woka_name: Some("Bob".into()),
                    chat_id: Some("@bob:example.test".into()),
                    tags: vec![]
                }
            ]
        })
    );
    for (invalid, field) in
        [("negative", "total"), ("no-email", "email"), ("chatId", "chatId"), ("wokaName", "wokaName")]
    {
        let answer = ask(&mut client, &mut inbox, chat_members(invalid)).await;
        assert!(matches!(&answer, Answer::Error(e) if e.message.contains(field)), "{invalid}: {answer:?}");
    }
    client.close().await;
}

#[tokio::test]
async fn member_search_only_returns_summary_fields_and_get_returns_the_card() {
    let endpoint = server().await;
    let (mut client, mut inbox) = bot(&endpoint, LOBBY, "Alice", 100, 100).await;
    let search = Q::SearchMemberQuery(pb::SearchMemberQuery { search_text: SEARCH.into() });
    let summary = pb::Member { id: "one".into(), ..Default::default() };
    assert_eq!(
        ask(&mut client, &mut inbox, search).await,
        Answer::SearchMemberAnswer(pb::SearchMemberAnswer { members: vec![summary.clone()] })
    );
    let get = |uuid: &str| Q::GetMemberQuery(pb::GetMemberQuery { uuid: uuid.into() });
    let card = pb::Member {
        visit_card_url: Some("https://card.invalid".into()),
        chat_id: Some("@one:example.test".into()),
        ..summary
    };
    for id in ["one", "partial"] {
        assert_eq!(
            ask(&mut client, &mut inbox, get(id)).await,
            Answer::GetMemberAnswer(pb::GetMemberAnswer { member: Some(card.clone()) })
        );
    }
    for id in ["missing", "no-id"] {
        assert!(matches!(ask(&mut client, &mut inbox, get(id)).await, Answer::Error(_)));
    }
    client.close().await;
}

#[tokio::test]
async fn local_member_search_and_oauth_refresh_return_specific_errors() {
    let (server, _) = start_with(&[("SECRET_KEY", "test")]).await;
    let (mut client, mut inbox) = bot(&server, LOBBY, "Alice", 100, 100).await;
    let search = Q::SearchMemberQuery(pb::SearchMemberQuery { search_text: SEARCH.into() });
    assert!(
        matches!(ask(&mut client,&mut inbox,search).await,Answer::Error(e) if e.message=="No admin backoffice set!")
    );
    let refresh = Q::OauthRefreshTokenQuery(pb::OauthRefreshTokenQuery {
        token_to_refresh: "fixture".into(),
        ..Default::default()
    });
    assert!(
        matches!(ask(&mut client,&mut inbox,refresh).await,Answer::Error(e) if e.message.starts_with("The token refresh failed.") && !e.message.contains("fixture"))
    );
}

#[tokio::test]
async fn oauth_refresh_rejects_positional_answers() {
    let endpoint = server().await;
    let (mut client, mut inbox) = bot(&endpoint, LOBBY, "Alice", 100, 100).await;
    let query = Q::OauthRefreshTokenQuery(pb::OauthRefreshTokenQuery {
        token_to_refresh: "fixture".into(),
        provider: Some("malformed".into()),
        user_identifier: None,
    });
    assert!(matches!(ask(&mut client, &mut inbox, query).await,
        Answer::Error(e) if e.message.starts_with("The token refresh failed.") && !e.message.contains("private-token")));
}

#[tokio::test]
async fn oauth_refresh_omits_absent_fields_and_preserves_supplied_fields() {
    let endpoint = server().await;
    let (mut client, mut inbox) = bot(&endpoint, LOBBY, "Alice", 100, 100).await;
    for (provider, user_identifier, message) in
        [(None, None, "default"), (Some("calendar".into()), Some("one".into()), "ok")]
    {
        let query = Q::OauthRefreshTokenQuery(pb::OauthRefreshTokenQuery {
            token_to_refresh: "fixture".into(),
            provider,
            user_identifier,
        });
        assert_eq!(
            ask(&mut client, &mut inbox, query).await,
            Answer::OauthRefreshTokenAnswer(pb::OauthRefreshTokenAnswer {
                token: "renewed".into(),
                message: message.into()
            })
        );
    }
    client.close().await;
}

const CATALOG_ROOM: &str = "https://play.test/@/acme/world/My%20room?entry=a%2Fb&name=a+b";
const CATALOG_SLUG: &str = "/@/acme/world/My%20room?entry=a%2Fb&name=a+b";
const CATALOG_ID: &str = "player+catalog@example.test";

async fn catalog_admin(
    uri: Uri,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<Value>, StatusCode> {
    if headers.get(header::AUTHORIZATION).is_none_or(|v| v != "admin-test")
        || params.len() != 2
        || params.get("uuid").map(String::as_str) != Some(CATALOG_ID)
    {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let room = params.get("roomUrl").map(String::as_str).ok_or(StatusCode::BAD_REQUEST)?;
    let data = match (uri.path(), room) {
        ("/api/woka/list", CATALOG_ROOM | CATALOG_SLUG) => json!({
            "futurePart":{"collections":[{"name":"Heads","textures":[
                {"id":"hat","name":"Hat","url":"/hat.png","tags":["hat"],"tintable":false,"extra":3}
            ],"extra":1}],"required":true,"extra":2}
        }),
        ("/api/companion/list", CATALOG_ROOM | CATALOG_SLUG) => json!([
            {"name":"Pets","textures":[{"id":"p","name":"Panda","url":"/p.png","behavior":"red_panda","extra":42}]}
        ]),
        ("/api/woka/list", "missing-name") => json!({"woka":{"collections":[{"textures":[]}]}}),
        ("/api/woka/list", "null-required") => json!({"woka":{"collections":[],"required":null}}),
        ("/api/companion/list", "bad-behavior") => json!([{"name":"Pets","textures":[
            {"id":"fish","name":"Fish","url":"/fish.png","behavior":"fish"}
        ]}]),
        (_, "unavailable") => return Err(StatusCode::SERVICE_UNAVAILABLE),
        _ => return Err(StatusCode::BAD_REQUEST),
    };
    Ok(Json(data))
}

async fn catalog_server(capabilities: Value) -> String {
    let url = serve(Router::new().route("/{*path}", get(catalog_admin))).await;
    let config = Config::load(Env::new([("SECRET_KEY".into(), "test".into())].into_iter().collect())).unwrap();
    let mut state = AppState::new(config);
    state.admin = Some(wa_server::admin_api::AdminApi::with(&url, "admin-test", capabilities, reqwest::Client::new()));
    serve(router(state)).await
}

fn catalog_token() -> String {
    wa_server::jwt::create("test", wa_server::jwt::Claims { identifier: CATALOG_ID.into(), ..Default::default() })
}

#[tokio::test]
async fn catalogs_forward_room_and_identifier_and_filter_the_admin_response() {
    let endpoint = catalog_server(json!({"api/woka/list":"v1", "api/companion/list":"v1"})).await;
    let client = reqwest::Client::new();
    let token = catalog_token();
    let encoded: String = form_urlencoded::byte_serialize(CATALOG_ROOM.as_bytes()).collect();
    let encoded_slug: String = form_urlencoded::byte_serialize(CATALOG_SLUG.as_bytes()).collect();
    for room in [CATALOG_ROOM, encoded.as_str(), CATALOG_SLUG, encoded_slug.as_str()] {
        let get = |list: &str| {
            client
                .get(format!("{endpoint}/{list}/list"))
                .header(header::AUTHORIZATION, &token)
                .query(&[("roomUrl", room)])
        };
        let woka = get("woka").send().await.unwrap().error_for_status().unwrap().json::<Value>().await.unwrap();
        assert_eq!(
            woka,
            json!({"futurePart":{"collections":[{"name":"Heads","textures":[
            {"id":"hat","name":"Hat","url":"/hat.png","tags":["hat"],"tintable":false}
        ]}],"required":true}})
        );
        let companions =
            get("companion").send().await.unwrap().error_for_status().unwrap().json::<Value>().await.unwrap();
        assert_eq!(
            companions,
            json!([{"name":"Pets","textures":[
                {"id":"p","name":"Panda","url":"/p.png","behavior":"red_panda"}
            ]}])
        );
    }
    for (list, room) in [
        ("woka", "missing-name"),
        ("woka", "null-required"),
        ("companion", "bad-behavior"),
        ("companion", "unavailable"),
    ] {
        let response = client
            .get(format!("{endpoint}/{list}/list"))
            .header(header::AUTHORIZATION, &token)
            .query(&[("roomUrl", room)])
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(response.text().await.unwrap(), "Error on getting data");
    }
}

#[tokio::test]
async fn catalogs_authenticate_before_room_validation_and_fall_back_per_capability() {
    let client = reqwest::Client::new();
    let token = catalog_token();
    for (list, capabilities, local) in [
        ("woka", json!({"api/companion/list":"v1"}), wa_server::local_admin::WOKA_JSON),
        ("companion", json!({"api/woka/list":"v1"}), wa_server::local_admin::COMPANIONS_JSON),
    ] {
        let url = format!("{}/{list}/list", catalog_server(capabilities).await);
        let get = |token: &str| client.get(&url).header(header::AUTHORIZATION, token);
        let missing = get("").send().await.unwrap();
        assert_eq!(missing.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(missing.text().await.unwrap(), "Undefined authorization header");
        assert_eq!(get("bad").send().await.unwrap().status(), StatusCode::UNAUTHORIZED);
        assert_eq!(get(&token).send().await.unwrap().status(), StatusCode::BAD_REQUEST);
        let duplicate = get(&token).query(&[("roomUrl", LOBBY), ("roomUrl", HALL)]).send().await.unwrap();
        assert_eq!(duplicate.status(), StatusCode::BAD_REQUEST);
        let response = get(&token).query(&[("roomUrl", LOBBY)]).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.text().await.unwrap(), local);
    }
}

#[tokio::test]
async fn a_cdn_alone_signs_owned_recordings_without_enabling_storage_operations() {
    let (endpoint, _) = start_with(&[
        ("SECRET_KEY", "test"),
        ("LIVEKIT_RECORDING_S3_CDN_ENDPOINT", "https://cdn.test"),
        ("LIVEKIT_RECORDING_S3_REGION", "us-east-1"),
        ("LIVEKIT_RECORDING_S3_BUCKET", "recordings"),
        ("LIVEKIT_RECORDING_S3_ACCESS_KEY", "fixture"),
        ("LIVEKIT_RECORDING_S3_SECRET_KEY", "fixture"),
    ])
    .await;
    let token =
        wa_server::jwt::create("test", wa_server::jwt::Claims { identifier: "alice".into(), ..Default::default() });
    let (mut client, mut inbox) = bot_with_ids(&endpoint, LOBBY, "Alice", 100, 100, token, "tab", "connection").await;
    let filename = "recording-2026-10-17T09:15:11.mp4";
    let sign = |who: &str| Q::GetSignedUrlQuery(pb::GetSignedUrlQuery { key: format!("{who}/{filename}") });
    let answer = ask(&mut client, &mut inbox, sign("alice")).await;
    let Answer::GetSignedUrlAnswer(link) = answer else { panic!("expected a download URL") };
    let url = reqwest::Url::parse(&link.signed_url).unwrap();
    assert_eq!(url.host_str(), Some("cdn.test"));
    assert!(url.path().starts_with("/recordings/alice/recording-"));
    assert!(url.query_pairs().any(|(k, v)| k == "X-Amz-Expires" && v == "7200"));
    assert!(matches!(ask(&mut client, &mut inbox, sign("bob")).await, Answer::Error(_)));
    let invalid = Q::GetRecordingThumbnailsQuery(pb::GetRecordingThumbnailsQuery { base_filename: "invalid".into() });
    assert!(
        matches!(ask(&mut client,&mut inbox,invalid).await,Answer::Error(e) if e.message.contains("Invalid recording name"))
    );
    let list = Q::GetRecordingsQuery(pb::GetRecordingsQuery::default());
    assert!(matches!(ask(&mut client,&mut inbox,list).await,Answer::GetRecordingsAnswer(a) if a.recordings.is_empty()));
    let delete = Q::DeleteRecordingQuery(pb::DeleteRecordingQuery { recording_id: filename.into() });
    assert!(matches!(ask(&mut client,&mut inbox,delete).await,Answer::DeleteRecordingAnswer(a) if !a.success));
    client.close().await;
}

#[tokio::test]
async fn malformed_embeds_are_unreachable_but_local_sites_stay_client_side() {
    let server =
        crate::harness::start_with(&[("SECRET_KEY", "test"), ("EMBEDDED_DOMAINS_WHITELIST", "xn--bcher-kva.example")])
            .await
            .0;
    let (mut client, mut inbox) =
        bot(&server, "http://play.test/_/global/maps.test/embed.json", "Alice", 100, 100).await;
    for (url, reachable) in [
        ("not a URL", false),
        ("https://", false),
        ("http://127.0.0.1:1/", true),
        ("https://docs.bücher.example:8080/", true),
    ] {
        let query = Q::EmbeddableWebsiteQuery(pb::EmbeddableWebsiteQuery { url: url.into() });
        let Answer::EmbeddableWebsiteAnswer(answer) = ask(&mut client, &mut inbox, query).await else {
            panic!("expected embed answer")
        };
        assert_eq!(answer.url, url);
        assert_eq!((answer.state, answer.embeddable), (reachable, reachable));
        assert_eq!(answer.message.as_deref(), (!reachable).then_some("URL is not reachable"));
    }
}

#[tokio::test]
async fn map_storage_token_generation_does_not_hold_up_the_session() {
    use std::sync::Arc;
    use tokio::sync::Notify;
    let requested = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let pending = requested.clone();
    let gate = release.clone();
    let hold = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let active = hold.clone();
    let (observed, mut lookups) = tokio::sync::mpsc::unbounded_channel();
    let endpoint = serve_with_admin(Router::new().route(
        "/api/map",
        get(move |headers: HeaderMap| {
            observed.send(headers).unwrap();
            let pending = pending.clone();
            let gate = gate.clone();
            let block = active.load(std::sync::atomic::Ordering::Relaxed);
            async move {
                if block {
                    pending.notify_one();
                    gate.notified().await;
                    Json(json!({"group":"acme","wamUrl":"https://maps.test/board.wam"}))
                } else {
                    Json(json!({"group":"acme","mapUrl":"http://maps.test/m.json"}))
                }
            }
        }),
    ))
    .await;
    let (mut client, mut inbox) = bot(&endpoint, STAGE, "Alice", 100, 100).await;
    let initial = tokio::time::timeout(WAIT, lookups.recv()).await.unwrap().unwrap();
    assert!(!initial.contains_key(header::ACCEPT_LANGUAGE));
    assert_eq!(initial[header::ACCEPT], "application/json");
    hold.store(true, std::sync::atomic::Ordering::Relaxed);
    let before = wa_server::jwt::now_secs();
    let id = client.query(Q::MapStorageJwtQuery(pb::MapStorageJwtQuery {})).await.unwrap();
    tokio::time::timeout(WAIT, requested.notified()).await.unwrap();
    assert_eq!(lookups.try_recv().unwrap()[header::ACCEPT_LANGUAGE], "en");
    let next = client.query(ice_query()).await.unwrap();
    let response = inbox.expect(std::time::Duration::from_secs(2), answer_to(next)).await;
    release.notify_one();
    assert!(matches!(response.unwrap(), Answer::IceServersAnswer(_)));
    let Answer::MapStorageJwtAnswer(answer) = inbox.expect(WAIT, answer_to(id)).await.unwrap() else {
        panic!("missing storage token")
    };
    let claims = wa_server::jwt::open("test", &answer.jwt).unwrap();
    assert_eq!(claims["wamUrl"], "https://maps.test/board.wam");
    assert_eq!(claims["tags"], json!(["admin"]));
    assert!((before + 3600..=wa_server::jwt::now_secs() + 3600).contains(&claims["exp"].as_u64().unwrap()));
}

#[tokio::test]
async fn same_world_wam_url_may_be_omitted_but_not_null() {
    for invalid in [false, true] {
        let endpoint = serve_with_admin(Router::new().route(
            "/api/room/sameWorld",
            get(move || async move {
                let mut room = json!({"roomUrl":"./board","description":null});
                if invalid {
                    room["wamUrl"] = Value::Null;
                }
                Json(json!([room]))
            }),
        ))
        .await;
        let (mut client, mut inbox) = bot(&endpoint, STAGE, "Alice", 100, 100).await;
        let reply = ask(&mut client, &mut inbox, Q::RoomsFromSameWorldQuery(pb::RoomsFromSameWorldQuery {})).await;
        if invalid {
            assert!(matches!(reply, Answer::Error(_)), "{reply:?}");
        } else {
            let Answer::RoomsFromSameWorldAnswer(rooms) = reply else { panic!("missing room list") };
            assert_eq!(rooms.room_descriptions[0].wam_url, None);
        }
    }
}

#[tokio::test]
async fn application_defaults_match_on_profile_and_room_join() {
    let access = get(|uri: Uri, headers: HeaderMap, query: Query<HashMap<String, String>>| async move {
        let no_apps = query.get("playUri").is_some_and(|room| room == HALL);
        let Json(mut body) = admin(uri, headers, query).await.unwrap();
        body["applications"] = if no_apps {
            Value::Null
        } else {
            json!([
                {"name":"Youtube"},
                {"name":"Calendar","enabled":true,"default":true,"forceNewTab":true,"allowAPI":true}
            ])
        };
        Json(body)
    });
    let url = serve(Router::new().route("/api/room/access", access).route("/{*path}", get(admin))).await;
    let config = Config::load(Env::new(
        [("SECRET_KEY".into(), "test".into()), ("YOUTUBE_ENABLED".into(), "true".into())].into_iter().collect(),
    ))
    .unwrap();
    let mut state = AppState::new(config);
    state.admin = Some(wa_server::admin_api::AdminApi::with(&url, "admin-test", json!({}), reqwest::Client::new()));
    let endpoint = serve(router(state)).await;
    let token =
        wa_server::jwt::create("test", wa_server::jwt::Claims { identifier: "alice".into(), ..Default::default() });
    let client = reqwest::Client::new();
    let profile = async |room: &str| {
        client
            .get(format!("{endpoint}/me"))
            .query(&[("token", token.as_str()), ("playUri", room)])
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    assert_eq!(profile(HALL).await.get("applications"), Some(&Value::Null));
    let (bob, _) = bot(&endpoint, HALL, "Bob", 100, 100).await;
    assert!(bob.joined.applications.is_empty());
    let profile = profile(LOBBY).await;
    let (alice, _) = bot(&endpoint, LOBBY, "Alice", 100, 100).await;
    for (i, expected) in [false, true].into_iter().enumerate() {
        for key in ["enabled", "default", "forceNewTab", "allowAPI"] {
            assert_eq!(profile["applications"][i][key], expected, "{key}");
        }
        let app = &alice.joined.applications[i];
        assert_eq!([app.enabled, app.default, app.force_new_tab, app.allow_api], [Some(expected); 4]);
    }
}

#[tokio::test]
async fn local_profile_and_room_share_the_ordered_editor_applications() {
    let (endpoint, _) = start_with(&[
        ("SECRET_KEY", "test"),
        ("EXCALIDRAW_ENABLED", "true"),
        ("KLAXOON_ENABLED", "false"),
        ("YOUTUBE_ENABLED", "1"),
    ])
    .await;
    let token =
        wa_server::jwt::create("test", wa_server::jwt::Claims { identifier: "alice".into(), ..Default::default() });
    let room = "http://play.test/_/global/127.0.0.1/map.json";
    let profile = reqwest::Client::new()
        .get(format!("{endpoint}/me"))
        .query(&[("token", token.as_str()), ("playUri", room)])
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let (alice, _) = bot_with_ids(&endpoint, room, "Alice", 100, 100, token, "tab", "connection").await;
    let apps = profile["applications"].as_array().unwrap();
    assert_eq!(apps.len(), 2);
    assert_eq!(apps[0]["name"], "Youtube");
    assert_eq!(apps[1]["name"], "Excalidraw");
    assert!(apps[0]["image"].is_string());
    assert!(apps[1].get("image").is_none());
    assert_eq!(alice.joined.applications.len(), apps.len());
    for (entry, joined) in apps.iter().zip(&alice.joined.applications) {
        assert_eq!(entry["name"], joined.name);
        assert_eq!(entry["doc"].as_str(), joined.doc.as_deref());
        assert_eq!(entry["image"].as_str(), joined.image.as_deref());
        assert_eq!(entry["description"].as_str(), joined.description.as_deref());
        assert_eq!(entry["enabled"].as_bool(), joined.enabled);
        assert_eq!(entry["default"].as_bool(), joined.default);
        assert_eq!(entry["forceNewTab"].as_bool(), joined.force_new_tab);
        assert_eq!(entry["allowAPI"].as_bool(), joined.allow_api);
    }
    alice.close().await;
}

#[tokio::test]
async fn failed_chat_id_updates_report_the_status_without_disclosing_the_member_url() {
    let endpoint = serve_with_admin(
        Router::new().route("/api/members/{id}/chatId", axum::routing::put(|| async { StatusCode::FORBIDDEN })),
    )
    .await;
    let (mut alice, mut inbox) = bot(&endpoint, LOBBY, "Alice", 100, 100).await;
    alice
        .send(pb::client_to_server_message::Message::UpdateChatIdMessage(pb::UpdateChatIdMessage {
            email: "alice@example.test".into(),
            chat_id: "@alice:example.test".into(),
        }))
        .await
        .unwrap();
    let error = inbox
        .expect(WAIT, |m| match m {
            Incoming::Top(Top::ErrorMessage(error)) => Some(error.message.clone()),
            Incoming::Sub(pb::sub_message::Message::ErrorMessage(error)) if error.message.contains("403") => {
                panic!("expected a top-level error")
            }
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(error, "An error occurred in pusher: Request failed with status code 403");
    let tags = ask(&mut alice, &mut inbox, Q::RoomTagsQuery(pb::RoomTagsQuery {})).await;
    assert!(matches!(tags, Answer::RoomTagsAnswer(_)));
}

#[tokio::test]
async fn a_chat_id_transport_error_omits_the_destination_and_member_identifier() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let disconnect = tokio::spawn(async move {
        drop(listener.accept().await.unwrap());
    });
    let admin = wa_server::admin_api::AdminApi::with(&base, "test", json!({}), reqwest::Client::new());
    let error = admin.update_chat_id("alice@example.test", "@alice:example.test", LOBBY).await.unwrap_err();
    disconnect.await.unwrap();
    assert!(!error.contains("alice") && !error.contains(&base));
}

#[tokio::test]
async fn livekit_recovers_world_credentials_when_a_later_join_needs_media() {
    check_livekit_recovery(mock_livekit().await, false).await;
}

#[tokio::test]
async fn livekit_recovers_world_credentials_on_cpu_limitation() {
    check_livekit_recovery(mock_livekit().await, true).await;
}

#[tokio::test]
#[ignore = "requires a disposable LiveKit dev server on WA_TEST_LIVEKIT_PORT"]
async fn livekit_recovers_world_credentials_with_a_real_room() {
    let port: u16 = std::env::var("WA_TEST_LIVEKIT_PORT").unwrap().parse().unwrap();
    check_livekit_recovery(format!("http://127.0.0.1:{port}"), false).await;
}

async fn mock_livekit() -> String {
    use axum::routing::post;
    serve(
        Router::new()
            .route("/twirp/livekit.RoomService/ListRooms", post(|| async { StatusCode::OK }))
            .route("/twirp/livekit.RoomService/CreateRoom", post(|| async { Vec::<u8>::new() })),
    )
    .await
}

async fn serve_livekit_admin(credentials: axum::routing::MethodRouter, config: Config) -> String {
    serve(router(livekit_state(credentials, config).await)).await
}

async fn livekit_state(credentials: axum::routing::MethodRouter, config: Config) -> AppState {
    let url = serve(Router::new().route("/api/livekit/credentials", credentials).route("/{*path}", get(admin))).await;
    let mut state = AppState::new(config);
    state.admin = Some(wa_server::admin_api::AdminApi::with(
        &url,
        "admin-test",
        json!({"api/livekit/credentials":"v1"}),
        state.http.clone(),
    ));
    state
}

#[tokio::test]
async fn livekit_settings_reject_unusable_world_credentials() {
    for (host, key, secret) in [
        ("", "key", "secret"),
        ("not a URL", "key", "secret"),
        ("https://media.test", "", "secret"),
        ("https://media.test", "key", " "),
        ("https://user:private@media.test", "key", "secret"),
    ] {
        let route = get(move || async move {
            Json(json!({"livekitHost":host,"livekitApiKey":key,"livekitApiSecret":secret,"autoRecording":true}))
        });
        let state = state_with_admin(Router::new().route("/api/livekit/credentials", route)).await;
        let error = state.admin.unwrap().livekit_credentials(LOBBY).await.unwrap_err();
        assert!(!error.contains("private") && !error.contains("secret"));
    }
}

#[tokio::test]
async fn livekit_recording_flag_may_be_absent_but_not_null() {
    let route = get(|Query(params): Query<HashMap<String, String>>| async move {
        let mut data = json!({
            "livekitHost": "https://media.test", "livekitApiKey": "fixture",
            "livekitApiSecret": "fixture", "maxUsersForWebrtc": null
        });
        if params["playUri"] == HALL {
            data["autoRecording"] = Value::Null;
        }
        Json(data)
    });
    let state = state_with_admin(Router::new().route("/api/livekit/credentials", route)).await;
    let admin = state.admin.unwrap();
    let settings = admin.livekit_credentials(LOBBY).await.unwrap();
    assert_eq!(settings.auto_recording, None);
    assert_eq!(settings.max_users_for_webrtc, None);
    assert!(admin.livekit_credentials(HALL).await.is_err());
}

#[tokio::test]
async fn failed_livekit_settings_report_one_backend_error_and_keep_webrtc() {
    use crate::harness::{MEDIA, private_event};
    use pb::private_space_event::Event;

    let (sent, mut received) = tokio::sync::mpsc::unbounded_channel();
    let sink = serve(Router::new().route(
        "/api/73/envelope/",
        axum::routing::post(move |body: String| async move {
            sent.send(body).unwrap();
        }),
    ))
    .await;
    let dsn = format!("{}/73", sink.replacen("http://", "http://test@", 1));
    let config =
        Config::load(Env::new([("SECRET_KEY".into(), "test".into()), ("SENTRY_DSN".into(), dsn)].into())).unwrap();
    let credentials = get(|| async { (StatusCode::SERVICE_UNAVAILABLE, "private-diagnostic") });
    let state = livekit_state(credentials, config).await;
    let telemetry = state.observability.clone();
    let endpoint = serve(router(state)).await;
    let (mut alice, mut inbox) = bot(&endpoint, LOBBY, "Alice", 50, 50).await;
    let id = alice.join_space("private-board", &MEDIA).await.unwrap();
    assert!(matches!(inbox.expect(WAIT, answer_to(id)).await.unwrap(), Answer::JoinSpaceAnswer(_)));
    let strategy = inbox
        .expect(WAIT, |m| match private_event(m) {
            Some((_, Event::SwitchMessage(s))) => Some(s.strategy.clone()),
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(strategy, "WEBRTC");
    telemetry.flush().await;
    let body = received.try_recv().expect("missing backend Sentry report");
    assert!(received.try_recv().is_err());
    let event: Value = serde_json::from_str(body.lines().nth(2).unwrap()).unwrap();
    assert_eq!(event["tags"]["service"], "back");
    assert_eq!(event["tags"]["entryPoint"], "back.livekit.credentials");
    for private in ["private-diagnostic", "private-board", "admin-test", "acme", "play.test"] {
        assert!(!body.contains(private));
    }
}

async fn serve_world_with_recording_bucket(host: String, auto_recording: bool) -> String {
    let credentials = get(move || {
        let host = host.clone();
        async move {
            Json(json!({
                "livekitHost": host,
                "livekitApiKey": "devkey", "livekitApiSecret": "secret",
                "maxUsersForWebrtc": 4, "autoRecording": auto_recording
            }))
        }
    });
    let config = Config::load(Env::new(
        [("SECRET_KEY".into(), "test".into()), ("LIVEKIT_RECORDING_S3_BUCKET".into(), "rec".into())].into(),
    ))
    .unwrap();
    serve_livekit_admin(credentials, config).await
}

#[tokio::test]
async fn the_recording_bucket_alone_does_not_switch_an_unrecorded_world_to_livekit() {
    use crate::harness::{MEDIA, private_event};
    use pb::private_space_event::Event;

    let endpoint = serve_world_with_recording_bucket(mock_livekit().await, false).await;
    let (mut alice, mut inbox) = bot(&endpoint, LOBBY, "Alice", 50, 50).await;
    let id = alice.join_space("unrecorded", &MEDIA).await.unwrap();
    assert!(matches!(inbox.expect(WAIT, answer_to(id)).await.unwrap(), Answer::JoinSpaceAnswer(_)));
    let strategy = inbox
        .expect(WAIT, |m| match private_event(m) {
            Some((_, Event::SwitchMessage(s))) => Some(s.strategy.clone()),
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(strategy, "WEBRTC");
}

#[tokio::test]
#[ignore = "requires disposable LiveKit and synthetic AWS credentials from check-services.sh"]
async fn a_recorded_world_invites_the_first_publisher_with_only_a_bucket_configured() {
    use crate::harness::{MEDIA, private_event};
    use pb::private_space_event::Event;

    let port: u16 = std::env::var("WA_TEST_LIVEKIT_PORT").unwrap().parse().unwrap();
    let endpoint = serve_world_with_recording_bucket(format!("ws://127.0.0.1:{port}"), true).await;
    let (mut alice, mut inbox) = bot(&endpoint, LOBBY, "Alice", 50, 50).await;
    let name = format!("recorded-{}", uuid::Uuid::new_v4());
    let id = alice.join_space(&name, &MEDIA).await.unwrap();
    assert!(matches!(inbox.expect(WAIT, answer_to(id)).await.unwrap(), Answer::JoinSpaceAnswer(_)));
    let invite = inbox
        .expect(WAIT, |m| match private_event(m) {
            Some((_, Event::LivekitInvitationMessage(invite))) => Some(invite.clone()),
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(invite.server_url, format!("ws://127.0.0.1:{port}"));
    let join = crate::signaling::join(&invite.server_url, &invite.token).await;
    assert_eq!(join.room.unwrap().name, format!("acme.{name}"));
    assert_eq!(join.participant.unwrap().identity, alice.space_user_id());
}

/// The first credentials lookup has failed. Alice is alone, so only her recording can need LiveKit.
struct RecoveringRecording {
    state: AppState,
    alice: Bot,
    inbox: Inbox,
    lookups: tokio::sync::mpsc::UnboundedReceiver<()>,
    release: std::sync::Arc<tokio::sync::Semaphore>,
    egresses: tokio::sync::mpsc::UnboundedReceiver<()>,
}

async fn recording_after_a_failed_lookup(recovers: bool) -> RecoveringRecording {
    use crate::harness::MEDIA;
    use axum::routing::post;
    use prost::Message;
    use tokio::sync::{Semaphore, mpsc};

    let (egress, egresses) = mpsc::unbounded_channel();
    let livekit = Router::new()
        .route("/twirp/livekit.RoomService/ListRooms", post(|| async { Vec::<u8>::new() }))
        .route("/twirp/livekit.RoomService/CreateRoom", post(|| async { Vec::<u8>::new() }))
        .route(
            "/twirp/livekit.Egress/StartRoomCompositeEgress",
            post(move || {
                egress.send(()).unwrap();
                async {
                    livekit_protocol::EgressInfo { egress_id: "EG_1".into(), ..Default::default() }.encode_to_vec()
                }
            }),
        );
    let host = serve(livekit).await;
    let (lookup, mut lookups) = mpsc::unbounded_channel();
    // The lookup of the join passes. The others wait for the test.
    let release = std::sync::Arc::new(Semaphore::new(1));
    let gate = release.clone();
    let first = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let credentials = get(move || {
        lookup.send(()).unwrap();
        let (gate, host) = (gate.clone(), host.clone());
        let failed = first.swap(false, std::sync::atomic::Ordering::SeqCst) || !recovers;
        async move {
            gate.acquire().await.unwrap().forget();
            if failed {
                return Err(StatusCode::SERVICE_UNAVAILABLE);
            }
            Ok(Json(json!({
                "livekitHost": host, "livekitApiKey": "devkey", "livekitApiSecret": "secret", "maxUsersForWebrtc": 4
            })))
        }
    });
    let vars = [("SECRET_KEY", "test"), ("PLAY_URL", "http://play.test"), ("LIVEKIT_RECORDING_S3_BUCKET", "rec")];
    let config = Config::load(Env::new(vars.into_iter().map(|(k, v)| (k.into(), v.into())).collect())).unwrap();
    let state = livekit_state(credentials, config).await;
    let endpoint = serve(router(state.clone())).await;
    let (mut alice, mut inbox) = bot(&endpoint, LOBBY, "Alice", 50, 50).await;
    let id = alice.join_space("board", &MEDIA).await.unwrap();
    assert!(matches!(inbox.expect(WAIT, answer_to(id)).await.unwrap(), Answer::JoinSpaceAnswer(_)));
    tokio::time::timeout(WAIT, lookups.recv()).await.unwrap().unwrap();
    RecoveringRecording { state, alice, inbox, lookups, release, egresses }
}

fn recording(query: pb::space_state_query::Query) -> Q {
    crate::harness::state_query("board", query)
}

#[tokio::test]
async fn a_recording_starts_once_the_admin_recovers_from_a_failed_credentials_lookup() {
    use pb::space_state_query::Query::StartRecording;

    let mut test = recording_after_a_failed_lookup(true).await;
    test.release.add_permits(1);
    let start = test.alice.query(recording(StartRecording(Default::default()))).await.unwrap();
    let result = test.inbox.expect(WAIT, answer_to(start)).await.unwrap();
    assert!(matches!(result, Answer::SpaceStateAnswer(_)), "{result:?}");
    assert!(test.egresses.try_recv().is_ok());
    assert!(test.lookups.try_recv().is_ok());
    assert!(test.lookups.try_recv().is_err());
}

#[tokio::test]
async fn a_recording_is_refused_once_when_the_credentials_lookup_fails_again() {
    use pb::space_state_query::Query::StartRecording;

    let mut test = recording_after_a_failed_lookup(false).await;
    for _ in 0..2 {
        test.release.add_permits(1);
        let start = test.alice.query(recording(StartRecording(Default::default()))).await.unwrap();
        let result = test.inbox.expect(WAIT, answer_to(start)).await.unwrap();
        assert!(
            matches!(result, Answer::Error(ref e) if e.message.contains("Failed to start recording")),
            "{result:?}"
        );
        // Each request asks the Admin once, as in RecordingManager.
        assert!(test.lookups.try_recv().is_ok());
        assert!(test.lookups.try_recv().is_err());
    }
}

#[tokio::test]
async fn recording_queries_keep_their_order_while_credentials_are_loading() {
    use pb::space_state_query::Query::{RaiseHand, StartRecording, StopRecording};

    let mut test = recording_after_a_failed_lookup(true).await;
    let start = test.alice.query(recording(StartRecording(Default::default()))).await.unwrap();
    tokio::time::timeout(WAIT, test.lookups.recv()).await.unwrap().unwrap();
    let stop = test.alice.query(recording(StopRecording(Default::default()))).await.unwrap();
    // The rest of the space does not wait for the Admin.
    let fence = test.alice.query(recording(RaiseHand(pb::RaiseHandQuery { raised: true }))).await.unwrap();
    assert!(matches!(test.inbox.expect(WAIT, answer_to(fence)).await.unwrap(), Answer::SpaceStateAnswer(_)));
    for id in [start, stop] {
        assert!(test.inbox.seen().iter().find_map(answer_to(id)).is_none());
    }
    test.release.add_permits(1);
    for id in [start, stop] {
        let result = test.inbox.expect(WAIT, answer_to(id)).await.unwrap();
        assert!(matches!(result, Answer::SpaceStateAnswer(_)), "{result:?}");
    }
    assert!(test.egresses.try_recv().is_ok());
}

#[tokio::test]
async fn a_recorder_who_leaves_while_credentials_are_loading_gets_an_answer_and_no_recording() {
    use pb::space_state_query::Query::StartRecording;

    let mut test = recording_after_a_failed_lookup(true).await;
    let start = test.alice.query(recording(StartRecording(Default::default()))).await.unwrap();
    tokio::time::timeout(WAIT, test.lookups.recv()).await.unwrap().unwrap();
    let leave = Q::LeaveSpaceQuery(pb::LeaveSpaceQuery { space_name: "board".into() });
    let left = test.alice.query(leave).await.unwrap();
    assert!(matches!(test.inbox.expect(WAIT, answer_to(left)).await.unwrap(), Answer::LeaveSpaceAnswer(_)));
    test.release.add_permits(1);
    let result = test.inbox.expect(WAIT, answer_to(start)).await.unwrap();
    assert!(matches!(result, Answer::Error(_)), "{result:?}");
    assert!(test.egresses.try_recv().is_err());
}

#[tokio::test]
async fn closing_a_space_answers_a_recording_that_waits_for_credentials() {
    use pb::space_state_query::Query::StartRecording;

    let mut test = recording_after_a_failed_lookup(true).await;
    let start = test.alice.query(recording(StartRecording(Default::default()))).await.unwrap();
    tokio::time::timeout(WAIT, test.lookups.recv()).await.unwrap().unwrap();
    let (reply, closed) = tokio::sync::oneshot::channel();
    let space = test.state.spaces.get("acme.board").unwrap();
    space.send(wa_server::space_actor::SpaceCmd::CloseConnection(reply)).await.unwrap();
    let result = test.inbox.expect(WAIT, answer_to(start)).await.unwrap();
    assert!(matches!(result, Answer::Error(ref e) if e.message.contains("Space closed")), "{result:?}");
    closed.await.unwrap();
}

async fn check_livekit_recovery(host: String, cpu_limited: bool) {
    use crate::harness::{MEDIA, private_event};
    use pb::private_space_event::Event;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let threshold = if cpu_limited { 4 } else { 1 };
    let expected = host.replacen("http", "ws", 1);
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let credentials = get(move || {
        let first = counter.fetch_add(1, Ordering::SeqCst) == 0;
        let host = host.clone();
        async move {
            if first {
                if cpu_limited {
                    return Ok(Json(json!({"livekitHost":host, "livekitApiKey":"devkey", "livekitApiSecret":""})));
                }
                return Err(StatusCode::SERVICE_UNAVAILABLE);
            }
            Ok(Json(json!({
                "livekitHost":host, "livekitApiKey":"devkey", "livekitApiSecret":"secret",
                "maxUsersForWebrtc":threshold
            })))
        }
    });
    let config = Config::load(Env::new(
        [
            ("SECRET_KEY".into(), "test".into()),
            ("MAX_USERS_FOR_WEBRTC".into(), threshold.to_string()),
            ("LIVEKIT_HOST".into(), "http://127.0.0.1:1".into()),
            ("LIVEKIT_API_KEY".into(), "global".into()),
            ("LIVEKIT_API_SECRET".into(), "fixture".into()),
        ]
        .into(),
    ))
    .unwrap();
    let endpoint = serve_livekit_admin(credentials, config).await;
    let alice = bot(&endpoint, LOBBY, "Alice", 50, 50).await;
    let bob = bot(&endpoint, HALL, "Bob", 100, 50).await;
    let name = format!("board-{}", uuid::Uuid::new_v4());
    let mut participants = vec![alice, bob];
    if cpu_limited {
        participants.push(bot(&endpoint, STAGE, "Claire", 200, 50).await);
    }
    for (bot, inbox) in &mut participants {
        let id = bot.join_space(&name, &MEDIA).await.unwrap();
        assert!(matches!(inbox.expect(WAIT, answer_to(id)).await.unwrap(), Answer::JoinSpaceAnswer(_)));
    }
    if cpu_limited {
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        participants[0]
            .0
            .send(pb::client_to_server_message::Message::UpdateSpaceUserMessage(pb::UpdateSpaceUserMessage {
                space_name: name,
                user: Some(pb::SpaceUser { cpu_limited: true, ..Default::default() }),
                update_mask: Some(prost_types::FieldMask { paths: vec!["cpuLimited".into()] }),
            }))
            .await
            .unwrap();
    }
    for (_, inbox) in &mut participants {
        let invited = inbox
            .expect(WAIT, |m| match private_event(m) {
                Some((_, Event::LivekitInvitationMessage(invite))) => Some(invite.server_url.clone()),
                _ => None,
            })
            .await
            .unwrap();
        assert_eq!(invited, expected);
    }
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn missing_room_bbb_secret_never_uses_global_settings() {
    let (sent, mut calls) = tokio::sync::mpsc::unbounded_channel();
    let base = serve(Router::new().route(
        "/api/create",
        get(move || {
            sent.send(()).unwrap();
            async { "<response><returncode>SUCCESS</returncode></response>" }
        }),
    ))
    .await;
    let config = Config::load(Env::new(
        [
            ("SECRET_KEY".into(), "test".into()),
            ("BBB_URL".into(), base.clone()),
            ("BBB_SECRET".into(), "global".into()),
        ]
        .into(),
    ))
    .unwrap();
    let url = serve(Router::new().route("/api/map", get(move || {
        let base = base.clone();
        async move { Json(json!({"group":"acme","mapUrl":"http://maps.test/m.json","thirdParty":{"bbb":{"url":base,"secret":null}}})) }
    })).route("/{*path}",get(admin))).await;
    let mut state = AppState::new(config);
    state.admin = Some(wa_server::admin_api::AdminApi::with(&url, "admin-test", json!({}), state.http.clone()));
    let endpoint = serve(router(state)).await;
    let (mut client, mut inbox) = bot(&endpoint, STAGE, "Alice", 50, 50).await;
    let result = ask(
        &mut client,
        &mut inbox,
        Q::JoinBbbMeetingQuery(pb::JoinBbbMeetingQuery {
            meeting_id: "board".into(),
            local_meeting_id: "board".into(),
            meeting_name: "Board".into(),
        }),
    )
    .await;
    let Answer::Error(error) = result else { panic!("expected missing secret") };
    assert!(error.message.contains("room's BigBlueButton secret"), "{}", error.message);
    assert!(calls.try_recv().is_err());
}

#[tokio::test]
async fn room_api_reuses_only_explicit_production_grants_for_the_same_room_and_key() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let hits = Arc::new(AtomicUsize::new(0));
    let calls = hits.clone();
    let route = get(move |headers: HeaderMap| {
        let n = calls.fetch_add(1, Ordering::SeqCst);
        async move {
            let policy = match headers["x-api-key"].to_str().unwrap() {
                "private" => "private, max-age=60",
                "expired" => "max-age=0",
                _ => "public, max-age=60",
            };
            let answer = match headers["x-api-key"].to_str().unwrap() {
                "denied" => json!({"success":false,"error":"PERMISSION_DENIED","message":"denied"}),
                "invalid" => json!({"success":"true"}),
                "valid" if n > 0 => return Err(StatusCode::SERVICE_UNAVAILABLE),
                _ => json!({"success":true}),
            };
            Ok(([(header::CACHE_CONTROL, policy)], Json(answer)))
        }
    });
    let base = serve(
        Router::new()
            .route("/api/capabilities", get(|| async { Json(json!({})) }))
            .route("/api/room-api/authorization", route),
    )
    .await;
    for mode in ["production", "development"] {
        hits.store(0, Ordering::SeqCst);
        let config = Config::load(Env::new(
            [
                ("SECRET_KEY".into(), "test".into()),
                ("NODE_ENV".into(), mode.into()),
                ("ADMIN_API_URL".into(), base.clone()),
            ]
            .into(),
        ))
        .unwrap();
        let admin = tokio::time::timeout(WAIT, wa_server::admin_api::AdminApi::connect(&AppState::new(config)))
            .await
            .unwrap()
            .unwrap();
        admin.room_api_authorize("valid", LOBBY).await.unwrap();
        assert_eq!(admin.room_api_authorize("valid", LOBBY).await.is_ok(), mode == "production");
        assert!(admin.room_api_authorize("valid", HALL).await.is_err());
        for key in ["private", "expired", "denied", "invalid"] {
            let before = hits.load(Ordering::SeqCst);
            for _ in 0..2 {
                assert_eq!(admin.room_api_authorize(key, LOBBY).await.is_ok(), matches!(key, "private" | "expired"));
            }
            assert_eq!(hits.load(Ordering::SeqCst) - before, 2, "{mode} {key}");
        }
    }
}
