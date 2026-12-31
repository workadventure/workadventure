use super::*;
use axum::http::StatusCode;
use tokio::time::{Instant, timeout, timeout_at};

pub(super) fn result(status: StatusCode) -> Response<pb::ReplicaResult> {
    Response::new(pb::ReplicaResult { status: status.as_u16().into() })
}

async fn forward(call: impl Future<Output = Result<Response<pb::ReplicaResult>, Status>>) -> StatusCode {
    timeout(Duration::from_secs(5), call)
        .await
        .ok()
        .and_then(Result::ok)
        .and_then(|reply| u16::try_from(reply.into_inner().status).ok())
        .and_then(|code| StatusCode::from_u16(code).ok())
        .unwrap_or(StatusCode::SERVICE_UNAVAILABLE)
}

pub(crate) async fn close(state: &AppState, key: &str) -> StatusCode {
    forward(async { grpc::space_client(state, key).await?.close_space(pb::ReplicaSpace { key: key.into() }).await })
        .await
}

pub(crate) async fn webhook(
    state: &AppState,
    key: &str,
    session_id: &str,
    authorization: String,
    body: bytes::Bytes,
) -> StatusCode {
    forward(async {
        grpc::space_client(state, key)
            .await?
            .recording_webhook(pb::ReplicaWebhook {
                key: key.into(),
                session_id: session_id.into(),
                authorization,
                body,
            })
            .await
    })
    .await
}

pub(super) async fn local_members(state: &AppState, deadline: Instant) -> pb::ReplicaMembers {
    let spaces = state.spaces.live();
    let count = spaces.len();
    let snapshot = crate::admin::snapshots(spaces, deadline, SpaceCmd::Members).await;
    pb::ReplicaMembers {
        complete: snapshot.len() == count,
        spaces: snapshot.into_iter().map(|(key, users)| pb::ReplicaMembership { key, users }).collect(),
    }
}

pub(crate) async fn members(state: &AppState, deadline: Instant) -> pb::ReplicaMembers {
    let peers = grpc::other_slots(state).map(|slot| async move {
        let call = async { grpc::space_peer(state, slot).await?.list_members(pb::ReplicaList {}).await };
        timeout_at(deadline, call).await.ok()?.ok().map(Response::into_inner)
    });
    let (mut all, replies) = tokio::join!(local_members(state, deadline), futures_util::future::join_all(peers));
    for reply in replies {
        let peer = reply.unwrap_or_default();
        all.complete &= peer.complete;
        all.spaces.extend(peer.spaces);
    }
    all
}
