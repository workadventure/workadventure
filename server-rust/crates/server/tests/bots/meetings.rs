use crate::harness::*;
use wa_proto::messages::{self as pb, answer_message::Answer, query_message::Query};

#[tokio::test]
async fn meeting_queries_return_correlated_answers_without_granting_roles_on_unreadable_maps() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let api = axum::Router::new()
        .route("/api/create", axum::routing::get(|| async { "<response><returncode>SUCCESS</returncode></response>" }));
    let service = tokio::spawn(async move { axum::serve(listener, api).await });
    let (server, _) = start_with(&[
        ("SECRET_KEY", "test"),
        ("JITSI_URL", "meet.test"),
        ("SECRET_JITSI_KEY", "conference"),
        ("BBB_URL", &base),
        ("BBB_SECRET", "example"),
    ])
    .await;
    let (mut client, mut inbox) = bot(&server, "http://play.test/_/global/127.0.0.1/map.json", "Alice", 100, 100).await;
    let jitsi = client.query(Query::JitsiJwtQuery(pb::JitsiJwtQuery { jitsi_room: "board".into() })).await.unwrap();
    let Answer::JitsiJwtAnswer(reply) = inbox.expect(WAIT, answer_to(jitsi)).await.unwrap() else {
        panic!("expected Jitsi token")
    };
    let claims = wa_server::jwt::open("conference", &reply.jwt).unwrap();
    assert_eq!(claims["context"]["user"]["name"], "Alice");
    assert_eq!(claims["moderator"], false);
    assert_eq!(claims["room"], "board");
    let bbb = client
        .query(Query::JoinBbbMeetingQuery(pb::JoinBbbMeetingQuery {
            meeting_id: "abc".into(),
            local_meeting_id: "board".into(),
            meeting_name: "Board".into(),
        }))
        .await
        .unwrap();
    let Answer::JoinBbbMeetingAnswer(reply) = inbox.expect(WAIT, answer_to(bbb)).await.unwrap() else {
        panic!("expected BBB join URL")
    };
    assert_eq!(reply.meeting_id, "abc");
    assert!(reply.client_url.starts_with(&format!("{base}/api/join?")));
    assert!(reply.client_url.contains("password=660f0f31dfe26ae7fcd6796545f48858b089a65b1b120fb9fc&"));
    client.close().await;
    service.abort();
}
