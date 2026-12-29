//! The queries of a player (queryMessage), answered with the query's id.

use super::*;

const MAX_PENDING_QUERY_TASKS: usize = 32;
const QUERY_TASK_LIMIT_ERROR: &str = "Too many concurrent queries";

/// An aborted read releases its slot immediately. Its Tokio task is still reaped
/// on completion, even when a newer query already uses the same protocol id.
#[derive(Default)]
pub(super) struct QueryTasks {
    tasks: tokio::task::JoinSet<()>,
    active: HashMap<tokio::task::Id, (Option<i32>, tokio::task::AbortHandle)>,
    pending_state: HashMap<i32, tokio::sync::oneshot::Sender<()>>,
}

impl QueryTasks {
    fn spawn(&mut self, read_id: Option<i32>, task: impl Future<Output = ()> + Send + 'static) -> bool {
        if self.active.len() >= MAX_PENDING_QUERY_TASKS {
            return false;
        }
        let handle = self.tasks.spawn(task);
        self.active.insert(handle.id(), (read_id, handle));
        true
    }

    fn track_state(&mut self, id: i32) -> tokio::sync::oneshot::Receiver<()> {
        self.pending_state.retain(|_, tx| !tx.is_closed());
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.pending_state.insert(id, tx);
        rx
    }

    pub(super) fn abort(&mut self, id: i32) {
        if let Some(tx) = self.pending_state.remove(&id) {
            let _ = tx.send(());
        }
        self.active.retain(|_, (read_id, handle)| {
            if *read_id == Some(id) {
                handle.abort();
                return false;
            }
            true
        });
    }

    pub(super) fn is_empty(&self) -> bool {
        self.tasks.is_empty()
    }

    pub(super) async fn reap(&mut self) {
        if let Some(result) = self.tasks.join_next_with_id().await {
            let id = match result {
                Ok((id, ())) => id,
                Err(error) => {
                    if !error.is_cancelled() {
                        tracing::warn!(%error, "a query task failed");
                    }
                    error.id()
                }
            };
            self.active.remove(&id);
        }
    }

    pub(super) async fn shutdown(&mut self) {
        self.tasks.shutdown().await;
        self.active.clear();
    }
}

/// LocalAdmin lists the same map-storage rooms for the room picker and world announcements.
pub(super) async fn local_world_rooms(
    app: &AppState,
    room: &str,
) -> Result<Vec<pb::RoomShortDescription>, &'static str> {
    if !local_admin::is_storage_room(room) {
        return Err("No admin backoffice set!");
    }
    let base = local_admin::storage_base(&app.config, room);
    let text = |v: &serde_json::Value| v.as_str().map(str::to_owned);
    let prefix = crate::map_storage::world_folder(&app.config, &base);
    if app.config.use_domain_name_in_path && prefix.is_empty() {
        return Err("Invalid map storage domain");
    }
    let Ok(maps) = app.storage.wam_list(&prefix).await else {
        return Err("Could not list maps");
    };
    let rooms = maps.into_iter().map(|(key, entry)| {
        let path = key.strip_prefix(&prefix).unwrap_or(&key).to_owned();
        let encoded = crate::map_storage::encode_path(&path);
        let m = &entry["metadata"];
        pb::RoomShortDescription {
            name: text(&m["name"]).unwrap_or_else(|| path.clone()),
            room_url: format!("/~/{encoded}"),
            wam_url: Some(format!("{base}/{encoded}")),
            description: text(&m["description"]),
            copyright: text(&m["copyright"]),
            thumbnail: text(&m["thumbnail"]),
            areas_searchable: m["areasSearchable"].as_i64().map(|n| n as i32),
            entities_searchable: m["entitiesSearchable"].as_i64().map(|n| n as i32),
        }
    });
    Ok(rooms.collect())
}

/// Read tasks can release their session slot as soon as the client aborts.
/// Space membership and state changes have their own cancellation protocol.
fn is_cancellable_read(query: &pb::query_message::Query) -> bool {
    use pb::query_message::Query as Q;
    match query {
        Q::RoomsFromSameWorldQuery(_)
        | Q::RoomTagsQuery(_)
        | Q::SearchTagsQuery(_)
        | Q::ChatMembersQuery(_)
        | Q::SearchMemberQuery(_)
        | Q::GetMemberQuery(_)
        | Q::BanIpPreviewQuery(_)
        | Q::GetRecordingsQuery(_)
        | Q::GetRecordingThumbnailsQuery(_)
        | Q::GetSignedUrlQuery(_)
        | Q::EmbeddableWebsiteQuery(_)
        | Q::MapStorageJwtQuery(_)
        | Q::IceServersQuery(_)
        | Q::JitsiJwtQuery(_) => true,
        Q::JoinBbbMeetingQuery(_)
        | Q::DeleteRecordingQuery(_)
        | Q::OauthRefreshTokenQuery(_)
        | Q::JoinSpaceQuery(_)
        | Q::LeaveSpaceQuery(_)
        | Q::SpaceStateQuery(_)
        | Q::EnterChatRoomAreaQuery(_)
        | Q::SendEventQuery(_) => false,
    }
}

impl Logic {
    /// Returns whether the session admitted the query under its concurrency limit.
    fn spawn_answer(
        &mut self,
        id: i32,
        cancellable: bool,
        task: impl Future<Output = Result<pb::answer_message::Answer, String>> + Send + 'static,
    ) -> bool {
        let target = self.parts_session.clone();
        let accepted = self.query_tasks.spawn(cancellable.then_some(id), async move {
            target.push(match task.await {
                Ok(answer) => wire::answer(id, answer),
                Err(error) => wire::answer_error(id, error),
            });
        });
        if !accepted {
            self.parts_session.push(wire::answer_error(id, QUERY_TASK_LIMIT_ERROR));
        }
        accepted
    }

    pub(super) async fn query(&mut self, query: pb::QueryMessage) {
        use pb::answer_message::Answer as A;
        use pb::query_message::Query as Q;
        let session = self.parts_session.clone();
        let id = query.id;
        let Some(q) = query.query else {
            session.push(wire::answer_error(id, "Empty query"));
            return;
        };
        let cancellable = is_cancellable_read(&q);
        let admin = self.app.admin.as_ref().filter(|a| crate::admin_queries::handles(&q, a));
        if let Some(admin) = admin.cloned() {
            if matches!(q, Q::IceServersQuery(_)) && session.user_id().is_none() {
                session.push(wire::answer_error(id, "User id not found"));
                return;
            }
            self.spawn_answer(
                id,
                cancellable,
                async move { crate::admin_queries::answer(&admin, &session.info, q).await },
            );
            return;
        }
        let answer = match q {
            Q::IceServersQuery(_) => {
                let Some(user) = session.user_id() else {
                    session.push(wire::answer_error(id, "User id not found"));
                    return;
                };
                let ice_servers = local_admin::ice_servers(&self.app.config, user);
                A::IceServersAnswer(pb::IceServersAnswer { ice_servers })
            }
            Q::JitsiJwtQuery(_) | Q::JoinBbbMeetingQuery(_) => {
                if self.membership != RoomMembership::Joined {
                    session.push(wire::answer_error(id, "Not joined"));
                    return;
                }
                let room = self.room.clone();
                let app = self.app.clone();
                let name = self.name.clone();
                self.spawn_answer(id, cancellable, async move {
                    meetings::answer(&app, room, &session, &name, q).await.map_err(str::to_owned)
                });
                return;
            }
            Q::BanIpPreviewQuery(preview) => {
                let app = self.app.clone();
                self.spawn_answer(id, cancellable, async move {
                    let info = &session.info;
                    if !info.tags.iter().any(|t| t == "admin") {
                        return Err("Only an admin of the world can preview a ban".into());
                    }
                    let users =
                        crate::room_actor::world_users(&app, &info.world).await.ok_or("A room did not answer")?;
                    let ip = super::moderation::unique_user_ip(&users, &preview.ban_user_uuid)?;
                    let answer = match ip {
                        None => pb::BanIpPreviewAnswer { ip_known: false, includes_moderator: false, users: vec![] },
                        Some(ip) => pb::BanIpPreviewAnswer {
                            ip_known: true,
                            includes_moderator: ip == info.ip_address,
                            users: users
                                .into_iter()
                                .filter(|u| {
                                    u.ip_address == ip && u.uuid != preview.ban_user_uuid && u.uuid != info.user_uuid
                                })
                                .map(|u| pb::BanIpPreviewUser { name: u.name })
                                .collect(),
                        },
                    };
                    Ok(A::BanIpPreviewAnswer(answer))
                });
                return;
            }
            Q::JoinSpaceQuery(join) => {
                let Some(space_user_id) = session.space_user_id() else {
                    session.push(wire::answer_error(id, "Space user id not found"));
                    return;
                };
                let filter = match join.filter_type {
                    0 => FilterType::AllUsers,
                    1 => FilterType::LiveStreamingUsers,
                    2 => FilterType::LiveStreamingUsersWithFeedback,
                    _ => {
                        session.push(wire::answer_error(id, "Unknown filter type"));
                        return;
                    }
                };
                self.spaces.retain(|_, m| m.handle().is_some_and(|handle| !handle.is_closed()));
                let user = self.space_user(space_user_id);
                let key = self.world_key(&join.space_name);
                let attempts = self.spaces.entry(join.space_name.clone()).or_default();
                let Some(handle) = attempts.start(id, || self.space_links.open(&self.app, &key, &join.space_name))
                else {
                    session.push(wire::answer_error(id, "Duplicate join query id"));
                    return;
                };
                if handle
                    .send(SpaceCmd::Join {
                        session: session.clone(),
                        attempts: attempts.clone(),
                        user,
                        filter,
                        properties_to_sync: join.properties_to_sync,
                        query_id: id,
                    })
                    .await
                    .is_err()
                {
                    self.spaces.remove(&join.space_name);
                    session.push(wire::answer_error(id, "Space closed"));
                }
                return;
            }
            Q::LeaveSpaceQuery(leave) => {
                if let (Some(space), Some(user)) =
                    (self.spaces.remove(&leave.space_name).and_then(JoinAttempts::take_handle), session.space_user_id())
                    && let Ok(slot) = space.reserve().await
                {
                    slot.send(SpaceCmd::Leave { session, id: user, query_id: Some(id) });
                    return;
                }
                A::LeaveSpaceAnswer(pb::LeaveSpaceAnswer {})
            }
            Q::SpaceStateQuery(state) => {
                use pb::space_state_query::Query as S;
                let recording = matches!(
                    state.query.as_ref().and_then(|q| q.query.as_ref()),
                    Some(S::StartRecording(_) | S::StopRecording(_))
                );
                if recording && !session.info.can_record {
                    session.push(wire::answer_error(id, "You are not allowed to record"));
                    return;
                }
                if let (Some(space), Some(user)) =
                    (self.spaces.get(&state.space_name).and_then(JoinAttempts::handle), session.space_user_id())
                {
                    let Ok(slot) = space.reserve().await else {
                        self.spaces.remove(&state.space_name);
                        session.push(wire::answer_error(id, "Space closed"));
                        return;
                    };
                    slot.send(SpaceCmd::StateQuery {
                        session,
                        id: user,
                        query_id: id,
                        cancelled: self.query_tasks.track_state(id),
                        recording_guard: recording.then(|| space.clone()),
                        query: state.query.and_then(|q| q.query),
                    });
                    return;
                }
                session.push(wire::answer_error(id, "You are not part of this space"));
                return;
            }
            Q::SendEventQuery(event) => {
                if self.membership != RoomMembership::Joined {
                    session.push(wire::answer_error(id, "Not joined"));
                    return;
                }
                // The room may still be processing Join. Resolve the sender there.
                self.to_room(RoomCmd::PlayerEvent { session, query_id: id, event }).await;
                return;
            }
            Q::RoomTagsQuery(_) => A::RoomTagsAnswer(pb::RoomTagsAnswer::default()),
            Q::SearchTagsQuery(_) => A::SearchTagsAnswer(pb::SearchTagsAnswer::default()),
            Q::ChatMembersQuery(_) => A::ChatMembersAnswer(pb::ChatMembersAnswer::default()),
            Q::DeleteRecordingQuery(delete) => {
                // The session owns the reply. Once admitted, the deletion must outlive the socket.
                let (reply, result) = tokio::sync::oneshot::channel();
                if self.spawn_answer(id, cancellable, async move {
                    let success = result.await.map_err(|_| "Recording deletion interrupted".to_owned())?;
                    Ok(A::DeleteRecordingAnswer(pb::DeleteRecordingAnswer { success, error_message: None }))
                }) {
                    let config = self.app.config.clone();
                    let uuid = session.info.user_uuid.clone();
                    self.app.spawn_recording_task(async move {
                        let success = crate::recordings::delete(&config, &uuid, &delete.recording_id).await;
                        let _ = reply.send(success);
                    });
                }
                return;
            }
            Q::GetRecordingsQuery(_) | Q::GetRecordingThumbnailsQuery(_) | Q::GetSignedUrlQuery(_) => {
                // S3 calls: off the message loop, the answer pushed when it comes.
                let config = self.app.config.clone();
                let uuid = session.info.user_uuid.clone();
                self.spawn_answer(id, cancellable, async move {
                    match q {
                        Q::GetRecordingsQuery(_) => crate::recordings::list(&config, &uuid)
                            .await
                            .map(|recordings| A::GetRecordingsAnswer(pb::GetRecordingsAnswer { recordings })),
                        Q::GetRecordingThumbnailsQuery(t) => {
                            crate::recordings::thumbnails(&config, &uuid, &t.base_filename)
                                .await
                                .map(|urls| A::GetRecordingThumbnailsAnswer(pb::GetRecordingThumbnailsAnswer { urls }))
                        }
                        Q::GetSignedUrlQuery(g) => crate::recordings::signed_url(&config, &uuid, &g.key)
                            .await
                            .map(|signed_url| A::GetSignedUrlAnswer(pb::GetSignedUrlAnswer { signed_url })),
                        _ => unreachable!("recording queries only"),
                    }
                    .inspect_err(|error| tracing::warn!(%error, "recording query failed"))
                });
                return;
            }
            // Asking the site takes up to 5 s: not on this session's message loop.
            Q::EmbeddableWebsiteQuery(q) => {
                let config = self.app.config.clone();
                self.spawn_answer(id, cancellable, async move {
                    let whitelist = config.raw.get("EMBEDDED_DOMAINS_WHITELIST").map_or("", String::as_str);
                    let origin = crate::embed::front_origin(&config.front_url, &session.info.room_id);
                    Ok(A::EmbeddableWebsiteAnswer(crate::embed::check(q.url, whitelist, &origin).await))
                });
                return;
            }
            Q::RoomsFromSameWorldQuery(_) => {
                let app = self.app.clone();
                self.spawn_answer(id, cancellable, async move {
                    let room_descriptions = local_world_rooms(&app, &session.info.room_id).await?;
                    Ok(A::RoomsFromSameWorldAnswer(pb::RoomsFromSameWorldAnswer { room_descriptions }))
                });
                return;
            }
            Q::MapStorageJwtQuery(_) => {
                let app = self.app.clone();
                self.spawn_answer(id, cancellable, async move {
                    let info = &session.info;
                    let details = match &app.admin {
                        Some(admin) => admin.map_details(&info.room_id, None, None).await,
                        None => crate::local_admin::map_details(&app.config, &info.room_id),
                    };
                    let claims = serde_json::json!({
                        "wamUrl": details["wamUrl"].as_str().unwrap_or_default(),
                        "tags": info.tags,
                        "exp": crate::jwt::now_secs() + 3600,
                    });
                    Ok(A::MapStorageJwtAnswer(pb::MapStorageJwtAnswer {
                        jwt: crate::jwt::sign(&app.config.secret_key, &claims),
                    }))
                });
                return;
            }
            Q::EnterChatRoomAreaQuery(q) => {
                self.enter_chat_room_area(id, q.room_id);
                return;
            }
            Q::GetMemberQuery(_) => {
                session.push(wire::answer_error(id, "User not found, probably left"));
                return;
            }
            Q::SearchMemberQuery(_) => {
                session.push(wire::answer_error(id, "No admin backoffice set!"));
                return;
            }
            Q::OauthRefreshTokenQuery(_) => {
                session.push(wire::answer_error(id, crate::admin_queries::OAUTH_REFRESH_FAILED));
                return;
            }
        };
        session.push(wire::answer(id, answer));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn abort_releases_meeting_lookups_but_keeps_pending_writes() {
        use pb::query_message::Query as Q;
        for (query, cancelled) in [
            (Q::JitsiJwtQuery(Default::default()), true),
            (Q::IceServersQuery(Default::default()), true),
            (Q::JoinBbbMeetingQuery(Default::default()), false),
            (Q::OauthRefreshTokenQuery(Default::default()), false),
            (Q::DeleteRecordingQuery(Default::default()), false),
        ] {
            let mut tasks = QueryTasks::default();
            assert!(tasks.spawn(is_cancellable_read(&query).then_some(1), std::future::pending()));
            tasks.abort(1);
            assert_eq!(tasks.active.is_empty(), cancelled, "{query:?}");
            tasks.shutdown().await;
        }
    }

    #[tokio::test]
    async fn query_task_limit_tracks_pending_work_and_reaps_completions() {
        let mut tasks = QueryTasks::default();
        for _ in 0..MAX_PENDING_QUERY_TASKS - 1 {
            assert!(tasks.spawn(None, std::future::pending()));
        }
        assert!(tasks.spawn(Some(7), async {}));
        assert!(!tasks.spawn(None, async {}));
        tokio::time::timeout(std::time::Duration::from_secs(2), tasks.reap()).await.unwrap();

        assert!(tasks.spawn(Some(7), std::future::pending()));
        tasks.abort(8);
        assert!(!tasks.spawn(None, async {}));
        tasks.abort(7);
        assert!(tasks.spawn(Some(7), std::future::pending()));
        tokio::time::timeout(std::time::Duration::from_secs(2), tasks.reap()).await.unwrap();
        assert!(!tasks.spawn(None, async {}), "reaping the old task must preserve the new one");
        tasks.shutdown().await;
        assert!(tasks.active.is_empty());
        assert!(tasks.tasks.is_empty());
    }
}
