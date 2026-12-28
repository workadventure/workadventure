use std::time::Duration;

use futures_util::StreamExt;
use livekit_protocol::{SignalResponse, signal_response};
use prost::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

pub async fn join(server: &str, token: &str) -> livekit_protocol::JoinResponse {
    let mut request = format!("{server}/rtc?protocol=15&auto_subscribe=1").into_client_request().unwrap();
    request.headers_mut().insert("authorization", format!("Bearer {token}").parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    let frame = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.unwrap().unwrap().unwrap();
    let response = SignalResponse::decode(frame.into_data()).unwrap();
    let Some(signal_response::Message::Join(join)) = response.message else {
        panic!("expected a LiveKit join response")
    };
    ws.close(None).await.unwrap();
    join
}
