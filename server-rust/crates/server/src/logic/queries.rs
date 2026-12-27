//! The queries of a player (queryMessage), answered with the query's id.

use super::*;

const MAX_PENDING_QUERY_TASKS: usize = 32;
const QUERY_TASK_LIMIT_ERROR: &str = "Too many concurrent queries";

fn try_spawn_query_task(
    tasks: &mut tokio::task::JoinSet<()>,
    task: impl std::future::Future<Output = ()> + Send + 'static,
) -> bool {
    if tasks.len() >= MAX_PENDING_QUERY_TASKS {
        return false;
    }
    tasks.spawn(task);
    true
}

impl Logic {
    pub(super) async fn query(&mut self, query: pb::QueryMessage) {
        use pb::answer_message::Answer as A;
        use pb::query_message::Query as Q;
        let session = self.parts_session.clone();
        let id = query.id;
        let Some(q) = query.query else {
            session.push(wire::answer_error(id, "Empty query"));
            return;
        };
        if matches!(q, Q::JitsiJwtQuery(_) | Q::JoinBbbMeetingQuery(_)) {
            let Some(user) = session.user_id() else {
                session.push(wire::answer_error(id, "Not joined"));
                return;
            };
            let app = self.app.clone();
            let name = self.name.clone();
            let target = session.clone();
            if !try_spawn_query_task(&mut self.query_tasks, async move {
                target.push(match meetings::answer(&app, &target.info, user, &name, q).await {
                    Ok(answer) => wire::answer(id, answer),
                    Err(error) => wire::answer_error(id, error),
                });
            }) {
                session.push(wire::answer_error(id, QUERY_TASK_LIMIT_ERROR));
            }
            return;
        }
        if let Some(admin) = self.app.admin.clone().filter(|a| crate::admin_queries::handles(&q, a)) {
            let task_session = session.clone();
            if !try_spawn_query_task(&mut self.query_tasks, async move {
                task_session.push(match crate::admin_queries::answer(&admin, &task_session.info, q).await {
                    Ok(a) => wire::answer(id, a),
                    Err(e) => wire::answer_error(id, e),
                });
            }) {
                session.push(wire::answer_error(id, QUERY_TASK_LIMIT_ERROR));
            }
            return;
        }
        if let Q::BanIpPreviewQuery(preview) = q {
            let app = self.app.clone();
            let task_session = session.clone();
            if !try_spawn_query_task(&mut self.query_tasks, async move {
                let info = &task_session.info;
                if !info.tags.iter().any(|t| t == "admin") {
                    task_session.push(wire::answer_error(id, "Only an admin of the world can preview a ban"));
                    return;
                }
                let Some(users) = crate::room_actor::world_users(&app, &info.world).await else {
                    task_session.push(wire::answer_error(id, "A room did not answer"));
                    return;
                };
                let ip = users
                    .iter()
                    .find(|u| u.uuid == preview.ban_user_uuid)
                    .map(|u| u.ip.clone())
                    .filter(|ip| !ip.is_empty());
                let answer = match ip {
                    None => pb::BanIpPreviewAnswer { ip_known: false, includes_moderator: false, users: vec![] },
                    Some(ip) => pb::BanIpPreviewAnswer {
                        ip_known: true,
                        includes_moderator: ip == info.ip_address,
                        users: users
                            .into_iter()
                            .filter(|u| u.ip == ip && u.uuid != preview.ban_user_uuid && u.uuid != info.user_uuid)
                            .map(|u| pb::BanIpPreviewUser { name: u.name })
                            .collect(),
                    },
                };
                task_session.push(wire::answer(id, A::BanIpPreviewAnswer(answer)));
            }) {
                session.push(wire::answer_error(id, QUERY_TASK_LIMIT_ERROR));
            }
            return;
        }
        let answer = match q {
            Q::IceServersQuery(_) => match session.user_id() {
                Some(user) => A::IceServersAnswer(pb::IceServersAnswer {
                    ice_servers: local_admin::ice_servers(&self.app.config, user),
                }),
                None => {
                    session.push(wire::answer_error(id, "Not joined yet"));
                    return;
                }
            },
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
                let space = space_actor::get_or_spawn(&self.app, &self.world_key(&join.space_name), &join.space_name);
                let user = self.space_user(space_user_id);
                // The space answers, then sends what follows the answer.
                let _ = space
                    .send(SpaceCmd::Join {
                        session,
                        user,
                        filter,
                        properties_to_sync: join.properties_to_sync,
                        query_id: id,
                    })
                    .await;
                self.recent_joins.retain(|_, (_, at)| at.elapsed() < ABORT_WINDOW);
                self.recent_joins.insert(id, (join.space_name.clone(), Instant::now()));
                self.spaces.insert(join.space_name, space);
                return;
            }
            Q::LeaveSpaceQuery(leave) => {
                if let (Some(space), Some(user)) = (self.spaces.remove(&leave.space_name), session.space_user_id()) {
                    let _ = space.send(SpaceCmd::Leave { session, id: user, query_id: Some(id) }).await;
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
                if let (Some(space), Some(user)) = (self.spaces.get(&state.space_name), session.space_user_id()) {
                    let _ = space
                        .send(SpaceCmd::StateQuery {
                            session,
                            id: user,
                            query_id: id,
                            query: state.query.and_then(|q| q.query),
                        })
                        .await;
                    return;
                }
                session.push(wire::answer_error(id, "You are not part of this space"));
                return;
            }
            Q::SendEventQuery(e) => {
                self.to_room(RoomCmd::Event {
                    sender: session.user_id(),
                    name: e.name,
                    data: e.data,
                    targets: e.target_user_ids,
                })
                .await;
                A::SendEventAnswer(pb::SendEventAnswer {})
            }
            Q::RoomTagsQuery(_) => A::RoomTagsAnswer(pb::RoomTagsAnswer::default()),
            Q::SearchTagsQuery(_) => A::SearchTagsAnswer(pb::SearchTagsAnswer::default()),
            Q::ChatMembersQuery(_) => A::ChatMembersAnswer(pb::ChatMembersAnswer::default()),
            Q::GetRecordingsQuery(_)
            | Q::GetRecordingThumbnailsQuery(_)
            | Q::DeleteRecordingQuery(_)
            | Q::GetSignedUrlQuery(_) => {
                // S3 calls: off the message loop, the answer pushed when it comes.
                let (app, task_session, uuid) = (self.app.clone(), session.clone(), session.info.user_uuid.clone());
                if !try_spawn_query_task(&mut self.query_tasks, async move {
                    let bucket = crate::s3::Bucket::from_config(&app.config);
                    let answer: Result<A, String> = match (q, bucket) {
                        (Q::GetRecordingsQuery(_), Some(b)) => crate::recordings::list(&b, &uuid)
                            .await
                            .map(|recordings| A::GetRecordingsAnswer(pb::GetRecordingsAnswer { recordings })),
                        (Q::GetRecordingThumbnailsQuery(t), Some(b)) => {
                            crate::recordings::thumbnails(&b, &uuid, &t.base_filename)
                                .await
                                .map(|urls| A::GetRecordingThumbnailsAnswer(pb::GetRecordingThumbnailsAnswer { urls }))
                        }
                        (Q::DeleteRecordingQuery(d), Some(b)) => {
                            let success = crate::recordings::delete(&b, &uuid, &d.recording_id).await;
                            Ok(A::DeleteRecordingAnswer(pb::DeleteRecordingAnswer { success, error_message: None }))
                        }
                        (Q::GetSignedUrlQuery(g), Some(b)) => crate::recordings::signed_url(&b, &uuid, &g.key)
                            .await
                            .map(|signed_url| A::GetSignedUrlAnswer(pb::GetSignedUrlAnswer { signed_url })),
                        // No bucket: empty lists, as the pusher answers.
                        (Q::GetRecordingsQuery(_), None) => {
                            Ok(A::GetRecordingsAnswer(pb::GetRecordingsAnswer::default()))
                        }
                        (Q::GetRecordingThumbnailsQuery(_), None) => {
                            Ok(A::GetRecordingThumbnailsAnswer(pb::GetRecordingThumbnailsAnswer::default()))
                        }
                        (Q::DeleteRecordingQuery(_), None) => Ok(A::DeleteRecordingAnswer(pb::DeleteRecordingAnswer {
                            success: false,
                            error_message: None,
                        })),
                        _ => Err("Recording storage is not configured".into()),
                    };
                    task_session.push(match answer {
                        Ok(a) => wire::answer(id, a),
                        Err(e) => {
                            tracing::warn!(error = %e, "recording query failed");
                            wire::answer_error(id, e)
                        }
                    });
                }) {
                    session.push(wire::answer_error(id, QUERY_TASK_LIMIT_ERROR));
                }
                return;
            }
            // Asking the site takes up to 5 s: not on this session's message loop.
            Q::EmbeddableWebsiteQuery(q) => {
                let config = self.app.config.clone();
                let task_session = session.clone();
                if !try_spawn_query_task(&mut self.query_tasks, async move {
                    let whitelist = config.raw.get("EMBEDDED_DOMAINS_WHITELIST").cloned().unwrap_or_default();
                    let answer = crate::embed::check(q.url, &whitelist, &config.front_url).await;
                    task_session.push(wire::answer(id, A::EmbeddableWebsiteAnswer(answer)));
                }) {
                    session.push(wire::answer_error(id, QUERY_TASK_LIMIT_ERROR));
                }
                return;
            }
            // LocalAdmin.getUrlRoomsFromSameWorld: the maps of the map-storage, for a map-storage room.
            Q::RoomsFromSameWorldQuery(_) => {
                if crate::local_admin::wam_path(&self.parts_session.info.room_id).is_none() {
                    session.push(wire::answer_error(id, "No admin backoffice set!"));
                    return;
                }
                let base = self.app.config.raw.get("PUBLIC_MAP_STORAGE_URL").cloned().unwrap_or_default();
                let base = base.trim_end_matches('/');
                let text = |v: &serde_json::Value| v.as_str().map(str::to_owned);
                let prefix = crate::map_storage::world_folder(&self.app.config, base);
                if self.app.config.use_domain_name_in_path && prefix.is_empty() {
                    session.push(wire::answer_error(id, "Invalid map storage domain"));
                    return;
                }
                let Ok(maps) = self.app.storage.wam_list(&prefix).await else {
                    session.push(wire::answer_error(id, "Could not list maps"));
                    return;
                };
                let rooms = maps.into_iter().map(|(key, entry)| {
                    let path = key.strip_prefix(&prefix).unwrap_or(&key).to_owned();
                    let m = &entry["metadata"];
                    pb::RoomShortDescription {
                        name: text(&m["name"]).unwrap_or_else(|| path.clone()),
                        room_url: format!("/~/{path}"),
                        wam_url: Some(format!("{base}/{path}")),
                        description: text(&m["description"]),
                        copyright: text(&m["copyright"]),
                        thumbnail: text(&m["thumbnail"]),
                        areas_searchable: m["areasSearchable"].as_i64().map(|n| n as i32),
                        entities_searchable: m["entitiesSearchable"].as_i64().map(|n| n as i32),
                    }
                });
                A::RoomsFromSameWorldAnswer(pb::RoomsFromSameWorldAnswer { room_descriptions: rooms.collect() })
            }
            // The token map-storage asks for a private file (pusher handleMapStorageJwtQuery): valid 1 h.
            Q::MapStorageJwtQuery(_) => {
                let info = &self.parts_session.info;
                let wam_url = match &self.app.admin {
                    // The admin's map details (A2); empty for a redirection or an error.
                    Some(admin) => admin.map_details(&info.room_id, None, None).await["wamUrl"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    None => {
                        let base = self.app.config.raw.get("PUBLIC_MAP_STORAGE_URL").cloned().unwrap_or_default();
                        crate::local_admin::wam_path(&info.room_id)
                            .map_or_else(String::new, |rest| format!("{base}/{rest}"))
                    }
                };
                let claims =
                    serde_json::json!({"wamUrl": wam_url, "tags": info.tags, "exp": crate::jwt::now_secs() + 3600});
                A::MapStorageJwtAnswer(pb::MapStorageJwtAnswer {
                    jwt: crate::jwt::sign(&self.app.config.secret_key, &claims),
                })
            }
            Q::EnterChatRoomAreaQuery(q) => {
                self.enter_chat_room_area(id, q.room_id);
                return;
            }
            Q::GetMemberQuery(_) => {
                session.push(wire::answer_error(id, "User not found, probably left"));
                return;
            }
            _ => {
                session.push(wire::answer_error(id, "Not supported by this server yet"));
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
    async fn query_task_limit_tracks_pending_work_and_reaps_completions() {
        let mut tasks = tokio::task::JoinSet::new();
        for _ in 0..MAX_PENDING_QUERY_TASKS - 1 {
            assert!(try_spawn_query_task(&mut tasks, async { std::future::pending::<()>().await }));
        }
        assert!(try_spawn_query_task(&mut tasks, async {}));
        assert_eq!(tasks.len(), MAX_PENDING_QUERY_TASKS);
        assert!(matches!(tasks.join_next().await, Some(Ok(()))));

        assert!(try_spawn_query_task(&mut tasks, async { std::future::pending::<()>().await }));
        assert_eq!(tasks.len(), MAX_PENDING_QUERY_TASKS);
        assert!(!try_spawn_query_task(&mut tasks, async {}));

        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
    }
}
