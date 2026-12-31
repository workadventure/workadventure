use super::*;
use futures_util::future::join_all;

pub(crate) async fn remote_rooms(app: &AppState) -> Vec<(String, usize)> {
    let Some(settings) = &app.config.moderation else { return vec![] };
    let replies = delivery::visit(app, settings, Coverage::BestEffort, |mut client| async move {
        Some(client.get_rooms(authenticated((), &settings.token)).await.ok()?.into_inner())
    })
    .await;
    if replies.iter().any(Option::is_none) {
        tracing::warn!("Incomplete room counts from replicas");
    }
    replies
        .into_iter()
        .flatten()
        .flat_map(|reply| reply.room_description)
        .filter_map(|r| Some((r.room_id, usize::try_from(r.nb_users).ok()?)))
        .collect()
}

pub(crate) enum AdminEvent {
    Refresh(pb::RefreshRoomPromptMessage),
    Global(pb::DispatchGlobalEventRequest),
    External(pb::ExternalModuleMessage),
}

impl AdminEvent {
    pub(crate) async fn dispatch(&self, app: &AppState) -> bool {
        let (local, remote) = tokio::join!(self.local(app), self.relay(app));
        local && remote
    }

    async fn relay(&self, app: &AppState) -> bool {
        let Some(settings) = &app.config.moderation else { return true };
        let Some(token) = &settings.event_token else { return self.stays_local(app) };
        let coverage = if matches!(self, Self::Global(_)) { Coverage::BestEffort } else { Coverage::Complete };
        delivery::visit(app, settings, coverage, |mut client| async move {
            match self {
                Self::Refresh(m) => client.send_refresh_room_prompt(authenticated(m.clone(), token)).await,
                Self::Global(m) => client.dispatch_global_event(authenticated(m.clone(), token)).await,
                Self::External(m) => client.dispatch_external_module_message(authenticated(m.clone(), token)).await,
            }
            .ok()
        })
        .await
        .into_iter()
        .all(|reply| reply.is_some())
    }

    /// Whether this replica alone reaches every target, so that nothing is lost without a relay credential.
    fn stays_local(&self, app: &AppState) -> bool {
        match self {
            Self::Refresh(m) => !routing::grpc::remote(app, &m.room_id),
            Self::External(m) => !m.room_id.as_deref().is_some_and(|room| routing::grpc::remote(app, room)),
            Self::Global(_) => routing::grpc::other_slots(app).next().is_none(),
        }
    }

    async fn local(&self, app: &AppState) -> bool {
        let (id, command) = match self {
            Self::Refresh(m) => (m.room_id.as_str(), RoomCmd::Refresh),
            Self::External(m) => {
                let Some(room) = m.room_id.as_deref().filter(|s| !s.is_empty()) else { return true };
                if m.recipient_uuid.as_deref().is_none_or(str::is_empty) {
                    return true;
                }
                (room, RoomCmd::ExternalModule(m.clone()))
            }
            Self::Global(m) => {
                let rooms = app.rooms.ready_matching(|_| true);
                let deadline = tokio::time::Instant::now() + DEADLINE;
                let sends = rooms.into_iter().map(|room| async move {
                    let Ok(Ok(slot)) = tokio::time::timeout_at(deadline, room.reserve()).await else { return false };
                    slot.send(RoomCmd::Event {
                        sender: None,
                        name: m.name.clone(),
                        data: m.value.clone(),
                        targets: Vec::new(),
                    });
                    true
                });
                return join_all(sends).await.into_iter().all(|ok| ok);
            }
        };
        let Some(room) = app.rooms.get(id) else { return true };
        room.send(command).await.is_ok()
    }
}

impl Peer {
    pub(super) async fn receive_event<T>(
        &self,
        request: Request<T>,
        event: fn(T) -> AdminEvent,
    ) -> Result<Response<()>, Status> {
        let token =
            self.event_token.as_ref().ok_or_else(|| Status::permission_denied("Remote admin events disabled"))?;
        authorized(&request, token)?;
        let accepted = tokio::time::timeout(DEADLINE, event(request.into_inner()).local(&self.state))
            .await
            .map_err(|_| Status::deadline_exceeded("Room did not respond"))?;
        if !accepted {
            return Err(Status::unavailable("Room delivery incomplete"));
        }
        Ok(Response::new(()))
    }
}
