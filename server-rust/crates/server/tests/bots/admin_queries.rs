//! The pusher's query contract, from a real WebSocket through the HTTP admin boundary.
use std::collections::HashMap;

use axum::extract::Query;
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::{Json, Router, routing::get};
use serde_json::{Value, json};
use wa_bot::{Bot, Inbox};
use wa_proto::messages::{self as pb, answer_message::Answer, query_message::Query as Q};
use wa_server::config::{Config, Env};
use wa_server::{AppState, router};

use crate::harness::{WAIT, answer_to, bot};

const LOBBY: &str = "http://play.test/@/acme/world/lobby";
const HALL: &str = "http://play.test/@/acme/world/hall";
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
    Ok(Json(match uri.path() {
        "/api/room/access" => json!({
            "status": "ok", "email": null, "userUuid": if room == Some(LOBBY) { "alice" } else { "bob" },
            "tags": ["member"], "visitCardUrl": null, "isCharacterTexturesValid": true, "characterTextures": [],
            "isCompanionTextureValid": true, "world": "acme", "userRoomToken": "", "canEdit": false
        }),
        "/api/map" => json!({"group":"acme","mapUrl":"http://maps.test/m.json"}),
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
    let url = serve(
        Router::new().route("/api/oauth/refreshtoken", axum::routing::post(refresh)).route("/{*path}", get(admin)),
    )
    .await;
    let config = Config::load(Env::new([("SECRET_KEY".into(), "test".into())].into_iter().collect())).unwrap();
    let mut state = AppState::new(config);
    state.admin = Some(wa_server::admin_api::AdminApi::with(&url, "admin-test", json!({}), reqwest::Client::new()));
    serve(router(state)).await
}

async fn ask(client: &mut Bot, inbox: &mut Inbox, query: Q) -> Answer {
    let id = client.query(query).await.unwrap();
    inbox.expect(WAIT, answer_to(id)).await.unwrap()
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
    assert_eq!(
        ask(&mut client, &mut inbox, get("one")).await,
        Answer::GetMemberAnswer(pb::GetMemberAnswer { member: Some(card) })
    );
    assert!(matches!(ask(&mut client, &mut inbox, get("missing")).await, Answer::Error(_)));
    client.close().await;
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
