# PARITY — candidat Rust, jalon 1 (parité production)

Matrice de parité avec la production TypeScript (pusher + back + map-storage + Room API ; l'uploader a été retiré, master `b6ada89c9f`). Une ligne par
fonction : contrat, état réel, preuve, écart, prochaine action. Mise à jour à chaque tranche ; l'état est celui du
commit indiqué en tête du dernier passage.

**États :** `validé` (preuve rejouable : spec Playwright sur la stack `rust` ou test de scénario qui échoue sans
le code) · `implémenté non vérifié` (code présent, aucune preuve de bout en bout) · `partiel` (une partie du
contrat seulement, écart nommé) · `absent` · `hors périmètre explicite` (décision écrite, avec sa raison).

Revue qualité (sécurité, erreurs avalées, architecture, couverture, dette) : [`IMPROVEMENTS.md`](IMPROVEMENTS.md) ;
guide pour ajouter une fonction : [`docs/ADDING_A_FEATURE.md`](docs/ADDING_A_FEATURE.md).

Un paramètre lu ou un test sans assertion ne vaut pas `validé`. « Spec » = Playwright Chromium, stack
`dev/dev stack up rust --variant server`, comptes préchauffés (`dev/warm-auth.mjs`). « Réf. TS » = même spec sur la
stack `ts` du socle.

**Dernier passage :** branche `lang-rust`, `27df41e28` (2026-10-17), master `034dee80b`, socle `3e0c5bf05`. Inventaires TS du
17/10 (routes HTTP, messages WebSocket, intégrations), faits par des sous-agents sur le code TS du dépôt.

**Verrou :** remplacement de production interdit tant que les lignes Admin SaaS, white label, LiveKit,
enregistrement, persistance Redis et Room API ne sont pas `validé`.

---

## 1. Specs Playwright (`tests/tests`, 66 fichiers, ~290 tests)

| Spec(s) | Contrat | État | Preuve | Écart | Prochaine action |
|---|---|---|---|---|---|
| J1 + J2 : AvailabilityStatus, camera_order, error_pages, meeting, oidc, reconnect, say_bubbles, scripting_moveto, userlist, webrtc_reconnection, raise-hand, raise-hand-megaphone, map_editor_megaphone_speaker_zone, chat/proximityChatPoll, scripting_spaces | connexion, déplacements, bulles, P2P, spaces, état de space, megaphone | `validé` | non-régression J3a : 68 réussis, 2 sautés, 0 échec (`userlist` « Send Message » passe, échoue en TS) | — | rejouer à chaque tranche |
| Schémas des propriétés WAM (AreaDataProperty, EntityDataProperty) | une propriété acceptée doit passer `WAMFileFormat` au prochain chargement TS | `implémenté non vérifié` | test `properties_follow_the_map_editor_schemas` | — | rejouer J3a |
| J3a : areas, map_editor_* (12 fichiers hors livekit/megaphone), map_storage_upload, personal_area_claim, personal_desk_spawn_on_connect | éditeur de carte, map-storage | `validé` sauf une ligne | 70/72 (1 sauté Klaxoon), réf. TS 67/72 | `map_editor_open_website:29` échoue (échoue aussi en TS) : cause à établir | rejouer avec la réf. TS, classer (défaut de test / environnement / défaut TS / régression) |
| J3b : api_players, scripting_area, scripting_chat, scripting_enter_leave_layer, scripting_events, scripting_follow, scripting_open_cowebsite, scripting_playermessage, scripting_setStatus, scripting_startVideo, iframe_script, banner_script, buttonactionbar_script, modal_script, metadata, modules, moderation, report_issue, meeting_invitation | scripting, variables de joueur, événements, suivi, modération, invitations | `validé` sauf une ligne | 39 tests : 38 réussis (`metadata` rejouée après correction : 2/2) ; réf. TS 35 réussis, 7 échecs connus | `report_issue:7` : bouton conditionné à `SENTRY_DSN_FRONT`, absent de l'environnement de la stack (environnement, échoue aussi en TS) | — |
| variables.spec | variables de room persistantes, carte modifiée | `partiel` | `:188` échoue : la carte que le test écrit dans `maps/` n'est pas servie par le socle (404 sur `variables_tmp.json`), comme en TS ; `:61` est joué par le socle (redémarrages) | Redis non prouvé de bout en bout | demander au socle de jouer `:61` sur la stack rust ; signaler le 404 de `:188` |
| J3c : livekit, map_editor_livekit, recording, screensharing, room-api, swagger_doc, scripting_audio_stream | LiveKit, enregistrement, Room API, OpenAPI | `validé` sauf deux lignes | Chromium : livekit 5/5, map_editor_livekit 2/3, screensharing 1/1, recording 6/6 (`:62` et `:186` rejoués seuls 4/4), room-api 5/5, swagger_doc 1/1, scripting_audio_stream 1/2 ; réf. TS 19/20 | `map_editor_livekit:62` : POST en dur sur `api.workadventure.localhost:80` (environnement) ; `scripting_audio_stream:101` : échec connu TS (@scripting) ; sous forte charge (load 13-15), l'egress met 7 s à démarrer et un arrêt rapide l'annule (« Start signal not received ») | — |
| Médias côté front : adaptive_streaming, background_effects, media_devices, instant_unmute, noise_suppression, p2p_mute_keeps_sender, picture_in_picture, video_layout, webrtc_codecs, webrtc_cpu_limitation | P2P et réglages locaux | `implémenté non vérifié` | le relais P2P est validé par J1/J2 ; ces specs n'ont jamais été jouées sur Rust | `webrtc_cpu_limitation` dépend du passage LiveKit sur `cpuLimited` | jouer en lot après J3b |
| Front seul : browser_not_supported, translate, pwa_install_menu, responsive_actionbar, cowebsite_resize, chat/chatIme | pages et UI | `implémenté non vérifié` | non jouées | `pwa_install_menu` lit `/manifest.json` (absent, §2) | jouer en lot |
| Matrix : chat/matrixChat*, 7 fichiers | chat Matrix | `validé` | `matrixChatArea` 5/5 ; `matrixChatModeration` 2/2 seul sur un Synapse vierge ; les 5 autres : 26 réussis, 2 sautés | les specs Matrix demandent un Synapse vide après warm-auth (`dev/dev synapse reset`) : User1 et UserMatrix ont le même e-mail | — |
| mobile/* (3 fichiers) | parcours mobiles | `implémenté non vérifié` | projet mobile non joué | — | jouer avec le projet mobile |

## 2. Routes HTTP

| Route | Contrat | État | Preuve | Écart | Prochaine action |
|---|---|---|---|---|---|
| `GET /ping`, `GET /ready` | sondes | `validé` | image prod : `/ping` 200 ; `/ready` 503 jusqu'au gabarit | — | — |
| `GET /metrics` (+ `PROMETHEUS_PORT`, jeton Bearer) | métriques | `partiel` | test unitaire des noms ; jauges `nb_rooms`, `nb_sockets`, `nb_spaces`, `nb_clients_per_room`, `nb_groups_per_room`, `counter_groups_per_room` | `nb_publishers_per_space`, `nb_watchers_per_world` absentes | ajouter avec J3c |
| `GET /`, `/login`, `/_/*`, `/@/*`, `/~/*`, `/index.html` | page de jeu, méta-balises (pour un robot : `mapName`, `mapDescription` de la carte) | `validé` | specs J1, `metadata` 2/2 | `/@/*` sans admin distante répond en local ; carte d'un réseau privé lue si `STORE_VARIABLES_FOR_LOCAL_MAPS` (TS : liste d'URL de test codée en dur) | — |
| lien canonique de la page de salle | `canonicalUrl` : l'adresse sans chaîne de requête ni fragment (master 0694ac8557) | `validé` | test `the_canonical_link_drops_the_query_string` | — | — |
| `GET /jwt`, `/manifest.json`, `/server.json` | page dépréciée, PWA (manifest habillé comme la page : méta-balises de l'admin), infos serveur | `implémenté non vérifié` | test `the_manifest_and_the_server_card…` ; `pwa_install_menu` en cours | `version` : celle du paquet du pusher (`1.0.0`), écrite en dur | — |
| `GET /.well-known/cf-custom-hostname-challenge/*` | défi Cloudflare via l'admin (A4) | `implémenté non vérifié` | — | — | parcours SaaS (`dev/saas`) |
| Statique local / proxy (`ASSETS_URL` + `ASSETS_INTERNAL_URL`) | assets du front | `validé` (mode proxy) | stacks du socle | mode fichiers locaux non testé | — |
| `GET /map` | détails de carte | `implémenté non vérifié` (admin) | specs J1 (LocalAdmin) | avec l'admin : A2, `thirdParty` retiré, jeton expiré accepté comme TS, `DISABLE_ANONYMOUS` | parcours SaaS |
| `POST /anonymLogin`, `GET /me` | jetons | `validé` (local) ; admin `implémenté non vérifié` | specs J1 | `/me` avec l'admin : A3 | parcours SaaS |
| `GET /login-screen`, `/openid-callback`, `/matrix-callback`, `/logout`, `/logout-callback` | OIDC | `validé` | `oidc.spec`, comptes OIDC des specs J3a | vérification du domaine A21 codée, non vérifiée | parcours SaaS |
| `GET /profile`, `/profile-callback` | page profil OIDC (A30, A31) | `implémenté non vérifié` | test `the_profile_pages_ask_the_provider…` (faux fournisseur) | page échappée (TS insère les valeurs telles quelles) ; sans admin, le rappel mène à `/profile` comme LocalAdmin | parcours SaaS |
| `GET /woka/list`, `/companion/list` | listes locales ou de l'admin (A19, A20) | `validé` (local) ; admin `implémenté non vérifié` | specs J1 | — | parcours SaaS |
| `POST /save-name`, `/save-textures`, `/save-companion-texture` | sauvegarde via l'admin (A9-A11, 204 exact) | `implémenté non vérifié` | — | sans admin : refus comme TS | parcours SaaS |
| `GET /local-script` | script localhost | `implémenté non vérifié` | — | — | — |
| `GET /rooms` | utilisateurs par room (`ADMIN_API_TOKEN`, en-tête `admin-token` ou `Authorization`) | `implémenté non vérifié` | — | une room qui ne répond pas en 1 s est omise, comme un back muet | `variables.spec:192` |
| `POST /global/event` | événement à toutes les rooms, sans émetteur | `validé` | `scripting_events` | — | — |
| `POST /room/refresh`, `POST /message`, `POST /external-module/event` | appels entrants de l'admin | `implémenté non vérifié` | — | — | parcours SaaS |
| `WS /ws/admin/rooms` (`ADMIN_SOCKETS_TOKEN`) | écoute admin : `listen` (présents puis arrivées et départs), `banned` par monde, refus 1008 | `implémenté non vérifié` | test `the_admin_socket_watches_rooms…` | — | parcours SaaS |
| `POST /roomArea`, `PATCH`, `DELETE` (`MAP_STORAGE_API_TOKEN`) | salles Matrix des zones (création dans l'espace `#current-visited-room`, renommage, vidage) | `validé` | `matrixChatArea` 5/5 ; test `area_chat_rooms_are_made_in_synapse…` (faux Synapse) | appelée en direct, sans HTTP, quand le `resourceUrl` est `PUSHER_URL/roomArea` (même processus) ; la suppression d'une zone n'appelle DELETE qu'une fois (le TS deux, la seconde échoue) | — |
| `POST /livekit/egress/webhook` | webhook egress signé (JWT, `sha256` du corps) | `validé` | `recording` ; test `a_participant_token…` (signature, corps modifié, autre secret) | session d'un space disparu ignorée (TS la retrouve pour notifier l'admin) | avec l'admin (A23) |
| `GET /ping-backs`, `/dump`, `/debug/*` (back) | exploitation TS | `hors périmètre explicite` | — | un seul processus : pas de back à sonder ; outils de débogage propres au Node | — |
| `GET /openapi/pusher`, `/openapi/admin`, `/swagger-ui/` (`ENABLE_OPENAPI_ENDPOINT`) | documentation | `validé` | `swagger_doc` 1/1 | documents générés des sources TS (`tools/gen-openapi.sh`) et embarqués ; l'interface Swagger vient d'un CDN épinglé (swagger-ui-dist 5.32.6) au lieu de `node_modules` | regénérer quand les sources changent |
| map-storage : `GET *.wam`, `PUT`, `PATCH *.wam`, `DELETE`, `/move`, `/copy`, `/upload`, `/download`, `/upload-endpoint`, `/maps`, `/private/files/*`, fichiers servis | map-storage | `validé` | `map_storage_upload` 21/21 | `USE_DOMAIN_NAME_IN_PATH` (dossier par domaine), `AUTHENTICATION_VALIDATOR_URL` (A26), webhook sortant (A27), gabarit WAM (A28) codés, non vérifiés avec l'admin ; S3 absent ; `GET /validate`, `GET /` (UI), `/health/live`, auth Digest absents | parcours SaaS, puis S3 |
| uploader retiré (port 3003 et ses routes `/upload-audio-message`, `/download-audio-message/:id`, `/upload-file`, `/upload-file/:id`, `/ping`) : messages audio globaux et fichiers du chat supprimés côté TS (master `b6ada89c9f`, #7002) | `uploader.rs` supprimé ; `iso_now`/`iso_at` déplacés dans `clock.rs` | retiré | `front.rs` : `window_env_has_real_types_and_no_undefined_keys` (pas de `UPLOADER_URL` côté front) | `SERVER_UPLOADER_PORT`, `UPLOADER_URL`, `UPLOAD_MAX_FILESIZE` ne sont plus lus ; `REDIS_DB_NUMBER` n'est plus lu | — |

## 3. Messages WebSocket client → serveur

| Message | État | Preuve | Écart / prochaine action |
|---|---|---|---|
| `joinRoomFrontMessage`, `userMovesMessage`, `viewportMessage`, `pingMessage`, `askPositionMessage` | `validé` | specs J1, tests `room.rs` | — |
| `setPlayerDetailsMessage` | `partiel` | disponibilité, statut (J1) | `setVariable` (variables de joueur) : J3b |
| `addSpaceFilterMessage`, `removeSpaceFilterMessage`, `updateSpaceUserMessage`, `updateSpaceMetadataMessage`, `publicEvent`, `privateEvent`, `backEvent` | `validé` | specs J2, `space.rs` | contrôle admin de `muteAudioForEverybody` / `muteVideoForEverybody` / `kickOffUser` à vérifier (moderation.spec, J3b) |
| `editMapCommandMessage`, `setAreaPropertyVariableMessage` | `validé` | specs J3a ; test « la salle continue pendant un upload lent » | — |
| `queryMessage`, `abortQueryMessage` | `partiel` | voir §4 | — |
| `variableMessage` | `partiel` | test « room_variables_follow_the_map_rights… » ; `variables.spec:192` à jouer | variables de la carte (TMJ du stockage ou URL de la carte, contrôle réseau privé, 10 s, 50 Mo), droits `readableBy`/`writableBy`, diffusion filtrée, refus → `errorMessage` puis fermeture, relecture de la carte au plus toutes les 10 s ; Redis non vérifié de bout en bout (`variables.spec:61`, joué par le socle) ; Room API absente |
| `itemEventMessage`, `emotePromptMessage` (emoji seuls, 32 unités UTF-16), `lockGroupPromptMessage` | `validé` | tests `room.rs` (émote, bulle verrouillée), test de bots « players_reach_each_other… » | — |
| `followRequestMessage`, `followConfirmationMessage`, `followAbortMessage` | `partiel` | `scripting_follow`, `social.rs`, test de bots | un suiveur sorti du rayon ne reste pas dans la bulle (Group.ts le garde) | à traiter si un parcours le demande |
| `meetingInvitationRequestMessage`, `meetingInvitationResponseMessage` | `validé` | `meeting_invitation` 3/3, `social.rs` (5ᵉ invitation refusée) | — | — |
| `setPlayerDetailsMessage.setVariable` | `partiel` | `api_players` 9/9 (TS : 7/9) | portée monde `pw_<uuid>_\|@\|_<group>` (groupe des détails de carte, A2) codée, non vérifiée avec l'admin ; TTL plafonné par `PLAYER_VARIABLES_MAX_TTL` (le back prend le plus grand : écart volontaire) | parcours SaaS |
| `banPlayerMessage` | `partiel` | `moderation` 2/2 (kick local) | ban A7 puis `Kick{banned}`, ban par IP (adresse vue par le serveur si différente de celle du modérateur) : `implémenté non vérifié` ; l'IP vient de `X-Forwarded-For` seul | parcours SaaS |
| `playGlobalMessage`, `reportPlayerMessage` | `implémenté non vérifié` | tests `an_admin_speaks_to_the_room…` (room, émetteur, lien « Rejoindre » de même origine), `an_announcement_only_leads_to_a_place_of_the_senders_site` ; `map_editor_global_message` en cours | au monde : A6 avec `bypassTagFilter` ; report A5 ; `entityMessage` ignoré (le TS ne le traite pas non plus côté pusher) |
| `updateChatIdMessage`, `leaveChatRoomAreaMessage`, `enterChatRoomAreaQuery` | `validé` (Matrix) | `matrixChatArea` 5/5, test de scénario | invitation, modérateur (niveau 50) pour un admin, kick en sortant et à la fermeture ; `updateChatId` vers l'admin (A16) non vérifié |
| `videoQualityReportMessage`, `analyticsEventReportMessage` | `implémenté non vérifié` | test `analytics_reach_the_admin…` (faux admin, 422 découpé) | voir §6 Analytics |

## 4. Queries

| Query | État | Preuve | Écart / prochaine action |
|---|---|---|---|
| `joinSpaceQuery`, `leaveSpaceQuery`, `spaceStateQuery` (main levée, parole, sondages, Q&R, `setKind`) | `validé` | specs J2, `space.rs` | `startRecording`/`stopRecording` : J3c |
| `iceServersQuery` | `validé` (local) ; admin (A18) `implémenté non vérifié` | specs J1 (TURN statique) | — |
| `embeddableWebsiteQuery`, `roomsFromSameWorldQuery`, `mapStorageJwtQuery` | `validé` | specs J3a | admin (A6, A2) `implémenté non vérifié` |
| `roomTagsQuery`, `searchTagsQuery`, `chatMembersQuery` | `partiel` : vide sans admin, comme LocalAdmin ; admin (A8, A14, A12) `implémenté non vérifié` | — | parcours SaaS |
| `getMemberQuery`, `searchMemberQuery`, `oauthRefreshTokenQuery` | admin (A15, A13, A17) `implémenté non vérifié` ; erreur sans admin comme LocalAdmin | — | parcours SaaS |
| `deleteRecordingQuery`, `getSignedUrlQuery`, `getRecordingThumbnailsQuery`, `getRecordingsQuery` | `validé` | `recording` (liste après arrêt) ; tests `recordings_and_thumbnails…`, signature S3 (exemple AWS) | S3 SigV4 écrit ici ; dossier `<uuid>/` seul | — |
| `sendEventQuery` | `validé` | `scripting_events`, test de bots (salle entière émetteur compris, cibles seules) | — |
| `jitsiJwtQuery`, `joinBBBMeetingQuery` | `absent` (erreur explicite) | — | à inventorier en production avant décision |
| `banIpPreviewQuery` | `implémenté non vérifié` | test `an_admin_speaks_to_the_room_and_previews…` (IP inconnue) | les utilisateurs du monde viennent des acteurs des rooms (getWorldUsers) ; `enterChatRoomAreaQuery` : Matrix |

## 5. Room API (gRPC, `ROOM_API_PORT`, `ROOM_API_SECRET_KEY` ou admin)

| RPC | État | Écart / prochaine action |
|---|---|---|
| `readVariable`, `listenVariable`, `saveVariable`, `broadcastEvent`, `listenToEvent` | `validé` | `room-api` 5/5 ; tonic sur `ROOM_API_PORT` (50051), activé par `ROOM_API_SECRET_KEY` ou `ADMIN_API_URL` ; clé locale + `FRONT_URL`, ou A25 avec l'admin (codé, non prouvé) ; un refus de variable par la Room API n'entraîne pas la relecture de la carte (le back la fait) |

## 6. Intégrations SaaS

| Domaine | Contrat | État | Écart | Prochaine action |
|---|---|---|---|---|
| Admin distante (`ADMIN_API_URL`, `ADMIN_API_TOKEN`, `ADMIN_URL`) | les 31 appels de `dev/contracts/admin-api.md` (A1-A31) et les appels entrants | `implémenté non vérifié` | tests de scénario avec un faux admin : accès (A3), socket admin, analytics, message global, aperçu de ban, profil ; aucun parcours contre la vraie admin | parcours SaaS (`dev/saas`, branche à part) |
| White label | domaine → monde via l'admin ; vérification du `playUri` (A21, sinon hôte de `PUSHER_URL`) ; méta-balises, palettes et manifest par domaine ; map-storage par domaine (`USE_DOMAIN_NAME_IN_PATH`, `X-Map-Storage-Host` > `X-Forwarded-Host` > `Host`) ; IP cliente de `X-Forwarded-For` | `implémenté non vérifié` | test `each_tenant_has_its_own_maps…` (deux domaines, mêmes chemins) ; chaîne de confiance des proxies : en-têtes crus comme le TS | parcours SaaS sur deux domaines |
| LiveKit (`LIVEKIT_HOST`, `LIVEKIT_API_KEY`, `LIVEKIT_API_SECRET`, `MAX_USERS_FOR_WEBRTC`, `LIVEKIT_SWITCH_ON_CPU_LIMITATION`) | bascule WebRTC → LiveKit au-delà du seuil (immédiate), retour après 20 s (relancé à chaque changement), finalisation 5 s ; salle = nom du space (sha256 au-delà de 250) ; jeton (identité spaceUserId, métadonnées) ; invitations, `switchMessage`, `finalizeSwitchMessage`, `livekitDisconnectMessage` ; salle ouverte avec le premier publieur, fermée avec le dernier | `validé` | livekit 5/5, screensharing (reprise après coupure LiveKit), map_editor_livekit ; tests de scénario `a_fifth_user_moves…`, `a_recording_or_a_slow_computer…`, `a_livekit_room_opens…` | identifiants LiveKit de l'admin (A24) demandés au premier arrivant du space, non vérifiés ; écart : la salle de l'ancienne stratégie est supprimée à la finalisation (le back la laisse au délai de LiveKit) | parcours SaaS |
| Enregistrement (`LIVEKIT_RECORDING_S3_*`) | `startRecording`/`stopRecording` (`canRecord`), egress composite vers S3, webhook signé, état `recording` du space, `recordingUnexpectedlyStoppedMessage`, liste/vignettes/URL signées/suppression, événement `/api/recordings/events` | `partiel` | `recording` 6/6 ; tests `a_recording_moves_to_livekit…`, `a_recording_cannot_start…` | événement admin A23 codé, non vérifié ; sessions orphelines (space détruit avant la fin de l'egress) non suivies | parcours SaaS |
| Matrix (`MATRIX_*`) | session admin (jeton en Redis, verrou, renouvellement sur 401 / `M_UNKNOWN_TOKEN`, limite de débit levée), salles des zones, invitations, modérateurs, hooks `resourceUrl` de map-storage (`modifyServerData` dans l'écho), SSO | `validé` | specs Matrix ci-dessus | la levée de la limite de débit attend `n` secondes au n-ième essai (le TS lit d'abord `retry_after_ms`) | — |
| Jitsi / BBB | `jitsiJwtQuery`, `joinBBBMeetingQuery` | `absent` | usage production à établir | inventaire production (`inventaire-production-2026-10-16.json`) |
| Analytics admin (A22) | file bornée, lots, reprises, 422 découpé événement par événement, vidage à l'arrêt (`DRAIN_TIMEOUT_MS`) ; événements du front (catalogue de 180 noms, source vérifiée), intervalles (`timed_event.open/close`, `user.connected/disconnected`), `media.video_quality.sample`, réunions (`meeting.participation.ended`, `meeting.ended`) | `implémenté non vérifié` | tests `analytics_reach_the_admin…`, `a_bubble_opens_with_two…`, `a_megaphone_counts_speakers…` ; écarts : schémas des propriétés non vérifiés ici (l'admin les refuse en 422, même issue) ; une seule file, activée par la capacité pour les deux côtés (le back TS envoie sans capacité) | parcours SaaS |
| Réglage et taille de capture des vidéos envoyées (`qualitySetting`, `captureWidth`/`captureHeight` sur `media.video_quality.sample`, sortie seulement ; taille au-delà de 65535 écartée ; réglage inconnu écarté) ; `media.codec.probed` (catalogue régénéré) | front `3cad972f14` (#6944), `58b75bb60f` (#6946) ; AnalyticsEventsQueue.ts | porté | `video_sample` : test `a_senders_setup_is_reported_only_on_its_outbound_samples` (analytics.rs) ; catalogue régénéré depuis `AnalyticsEventCatalog.ts` (`analytics-catalog.json`, 180 noms) | — | — |
| Télémétrie (`ENABLE_TELEMETRY`), Sentry | — | `absent` | Sentry : journaux `tracing` seulement | décider avec l'équipe |

## 7. Persistance

| Donnée | Contrat TS | État | Écart | Prochaine action |
|---|---|---|---|---|
| Fichiers de carte et WAM | disque (`STORAGE_DIRECTORY`) ou S3 | `partiel` | disque `validé` ; S3 absent ; écriture versionnée (une sauvegarde en retard n'écrase ni une plus récente ni un changement HTTP : test `a_save_that_finishes_late_never_overwrites…`) | S3 si la production l'utilise |
| Variables de room `persist` | Redis `HSET <roomUrl>` (`HGETALL` au chargement) | `implémenté non vérifié` | écritures hors de l'acteur, dernière valeur par variable, reprises jusqu'au retour de Redis, visibles d'une room rechargée entre-temps | `variables.spec:61` (socle) |
| Variables de joueur | Redis `pr_<uuid>_\|@\|_<roomUrl>`, `pw_<uuid>_\|@\|_<worldUrl>` | `partiel` | `pr_` écrit et relu (`api_players`) ; `pw_` sur le groupe de la carte (admin), non vérifié | parcours SaaS |
| Variables de zone | mémoire | `validé` | — | — |
| Bans | admin | `implémenté non vérifié` | A7, refus à l'entrée par A3 | parcours SaaS |
| Sessions, reprise | mémoire (`CLIENT_DISCONNECTION_RETENTION_MS`) | `validé` | `reconnect.spec`, `webrtc_reconnection.spec` | — |

## 8. Exploitation et déploiement

| Sujet | État | Preuve | Écart / prochaine action |
|---|---|---|---|
| Image `--target prod` (contextes `protos`, `pusherdata` écrits en tête du Dockerfile) | `validé` | construite et démarrée avec 3 variables (J3a) | — |
| Mêmes noms de variables que TS | `partiel` | `config.rs` | variables des fonctions absentes non lues |
| OSS, label `deploy` | `absent` | — | le workflow construit et déploie TS ; à adapter quand la parité OSS est atteinte |
| SaaS | `absent` | — | pipeline GitLab + charts à adapter avec l'admin |
| Saturation (files bornées, budgets) | `partiel` | budgets outbox/reprise (J1) | politique d'admission à écrire (§5.4) |
| I/O de carte hors de l'acteur de room (P0) | `validé` | test « la salle continue pendant un upload lent… » rouge sur l'ancien acteur, vert sur le nouveau | relecture extérieure (rapport Codex) |

## 9. Écarts volontaires (gardés)

- Une commande d'édition qui casse la structure de la WAM est refusée et ne change rien (map-storage la garde en
  mémoire).
- `/upload-endpoint` garde le port de l'en-tête `Host` (Express le perd : `map_storage_upload:185` échoue en TS).

## 10. Exigences de déploiement du socle (dev-socle 1b99c02f3, aide extérieure : socle)

| Exigence | État | Prochaine action |
|---|---|---|
| WebSocket aussi sur 3001 (`PUSHER_WS_PORT`) | `implémenté non vérifié` (le routeur entier sur le second port, désactivable par 0) | répétition minikube |
| map-storage sur 3002, actif par défaut | `implémenté non vérifié` (`SERVER_MAP_STORAGE_PORT`, défaut 3002) | vérifier dans le chart |
| `PATH_PREFIX` de map-storage (`/map-storage` en single-domain) | `validé` | test `map_storage_lives_under_path_prefix…` |
| Room API gRPC sur 50051 (`ROOM_API_PORT`) ; pas d'uploader (3003 retiré) | `validé` (room-api 5/5) | room-api |
| `/ping` liveness, `/ready` readiness (503 avant le gabarit), `PROMETHEUS_PORT` | `validé` | — |
| sous-commande `healthcheck` du binaire (GET 127.0.0.1:<port>/ping, code 0/1) | `implémenté non vérifié` | essayer dans l'image prod |
| gabarit et fichiers du front depuis `ASSETS_INTERNAL_URL` | `validé` (stacks du socle) | — |
| `apiVersionHash` exposé pour le contrôle du pipeline SaaS | `validé` | `GET /api-version` (texte ; 503 tant que le gabarit du front n'est pas lu), test `…the_protocol_hash_is_exposed` |
| contextes `protos` et `pusherdata` passés par la CI | `validé` (en tête du Dockerfile) | — |

## 11. Ports from master

One row per TS change ported after the merge of master (`ba54d9b1c`). The behaviour is ported, not the code.

| TS commit(s) | Behaviour | State | Proof | Difference from TS |
|---|---|---|---|---|
| `67bce3877`, `59a1ade94`, `370a0c86d` | refused entity edit: error to the sender only, neither applied nor broadcast; rights at the top-left corner, of the stored position and of the destination; uploads need editor access (map edit or an area one writes to) | `validé` | tests `a_zone_editor_neither_pulls_an_entity_into_their_zone_nor_edits_one_outside_it`, `only_someone_who_edits_somewhere_may_upload`, `an_upload_without_editor_access_is_refused_to_its_sender_only_and_writes_nothing` | the entity size the client sends is no longer carried by `Edit` at all, so no check can use it; `370a0c86d` (front-side width/height swap) has nothing to port: the server checks a point |
| `94fd55000` | `NODE_ENV` is no longer sent to the front in `window.env` | `validé` | test `window_env_has_real_types_and_no_undefined_keys` | — (`/server.json` still reads it, as in TS) |
| `576bcb9df`, `7dfe35f32` | `/service-worker-dev.js` and `/notification-service-worker.js` are no longer proxied to the front container; only `/service-worker-prod.js` is | `validé` | test `only_the_page_service_worker_comes_from_the_front_container` | — |
| `337a32598`, `c7b707596` | OIDC refresh token: `OPENID_ACCESS_TYPE` sent as `access_type` on the login; the refresh token sealed with SECRET_KEY into the auth token (`encryptedRefreshToken`); `/me` checks the access token first, renews it only when the provider answers 401, then calls the admin with the renewed one and issues a new auth token whose username, locale and tags are re-read from the provider; rotated refresh tokens kept; logout revokes the refresh token too | `validé` | test `an_expired_openid_access_token_is_renewed_before_the_admin_call_with_fresh_claims_and_revoked_on_logout` | sealed with the AES-256-GCM of the login cookie, not the pusher's cipher: a refresh token sealed by the TS pusher is not readable here, so such a user logs in again once at the switch; renewal is decided on the HTTP 401 of userinfo (the pusher also matches openid-client's `invalid_token`/`invalid_grant` error codes, which only that library produces) |
| `70d0a91b3` | the messages a player sent before leaving are handled before it leaves (the back lost the last variable write queued behind a slow handler); an admin socket is not added to a room it already left | `validé` (already guaranteed, no code change) | test `what_a_player_sent_before_leaving_is_handled_before_it_leaves` (red when the session stops on the end of the transport before reading its inbox) | a session reads its inbox to the end (biased `select!`; the reader queues each frame before it reports the transport closed), and one room actor takes that session's commands in order, so the leave comes last; a refused write retried after a map reload keeps its session and still applies. Admin socket: it awaits each `AdminListen` before reading its next frame, and its event receiver dies with it, so a listen handled after it ended can deliver nothing and its sender is pruned at the next event |
| `29ca20878` | a watcher that left while its watch was pending is not registered again | `validé` (already guaranteed, no code change) | test `a_watch_that_arrives_after_its_user_left_registers_nobody` | there is no pusher-to-back round trip: one space actor takes join, watch, unwatch and leave in the order the session sent them, and a watch from a user who is no longer a member is a no-op |
| `ef1f19eba` | automatic recording of a meeting's microphones: per world (`autoRecording` from `/api/map`, or `AUTO_RECORDING_ENABLED` without an admin), LiveKit whatever the size, one Ogg track egress per microphone to `AUTO_RECORDING_S3_BUCKET`, speaker named by an HMAC (`AUTO_RECORDING_SPEAKER_SECRET`), a `manifest.json` per meeting, the front naming its microphone track by a back event | `absent` | — | not ported on purpose for now |
| `8bc544ce0f` | an "open file" upload or delete whose property id holds `/` or `\` is refused; with `USE_DOMAIN_NAME_IN_PATH` the editor's files (open file documents, custom entity images and their `entities.json`) are written and deleted in the folder of the map's world, where map-storage serves them | `validé` | tests `an_uploaded_file_stays_in_its_folder_whatever_the_client_names`, `the_editor_files_of_a_world_stay_in_its_folder` | the path is built in `wa_core::wam::uploaded_file_path`; the storage also refuses any `..` component. The world folder was a gap of this port, not of TS: the editor wrote at the storage root, shared by every world, while serving read from the host's folder |
| `95f0b95567` | a "play audio" sound uploaded from the map editor (mp3, ogg, wav, m4a, flac) is stored as a public map asset, `assets/sounds/<name>-<propertyId>.<ext>`, in the map's world folder; map-storage serves it without a token, with the type of the TS `mime` package (`audio/mpeg`, `audio/ogg`, `audio/wav`, `audio/mp4`, `audio/x-flac`) and answers a `Range` (206, `Accept-Ranges: bytes`, 416 past the end), which Firefox needs for audio; an uploaded file (`name` of an open file, `audioName` of a play audio) is deleted once its property no longer uses it: property, area or entity gone, file removed, replaced, or swapped for a URL | `validé` | tests `an_uploaded_sound_is_a_public_map_asset_that_firefox_can_play`, `an_uploaded_sound_goes_once_its_property_stops_using_it`, `deleting_an_area_or_unlinking_a_file_names_the_private_files_to_remove`, `a_single_byte_range_is_answered_as_send_does` | the files to delete are computed in `wa_core::wam` while the edit applies, from the name and property id as TS does (no longer from the link), then removed by the room's I/O task before the next command; a property id the upload would have refused deletes nothing instead of failing the edit. Ranges as `send` reads them, except that several ranges always get the whole file (range-parser would combine overlapping ones) and `If-Range` is not checked |
| `e2c5f174df` | `UploadFileMessage.kind` (`UploadedFileKind`: Document, Sound) says what an uploaded file is for: it goes to that kind's folder (`private/files`, `assets/sounds`) only if its extension is one of that kind's formats; a format the kind does not accept and a kind this version does not know are refused; deleting takes the kind from the property type (open file, play audio) | `validé` | tests `each_kind_of_upload_has_its_folder_and_formats`, `an_uploaded_sound_is_a_public_map_asset_that_firefox_can_play` | prost generates `UploadedFileKind` from messages.proto at build; the protobuf-free core has its own `FileKind`, which the server maps the generated enum onto (an unknown value fails `try_from`), with the folder and formats of `UPLOADED_FILE_FORMATS` (the front's `accept` strings stay in the front) |
| `0916db2221` | a member tells the others which devices their status holds off: `SpaceUser.cameraHeld` and `microphoneHeld` are two more fields a client may update on itself, relayed to the watchers like `cameraState`; a space joined after a status change starts from the player's latest status | `validé` | tests `a_member_tells_the_others_which_devices_their_status_holds_off`, `the_devices_a_status_holds_off_cross_the_wire_both_ways` | the status part needed no code: the session already keeps the latest status of `setPlayerDetailsMessage` and gives it to every space it joins (TS had to add it to the pusher's socket data) |
| `ddbe245a84` | an admin's announcement (`playGlobalMessage`) reaches the players with its sender's name and Woka, whether it went to the whole world, and the place its "Join" button leads to (`PlayGlobalMessage.joinUrl`): that place is resolved against the sender's room and kept only if it stays on the sender's origin, emptied otherwise; a text of the admin API (`POST /message`) is sent with the type `message`, the only one the front displays, and no sender | `validé` | tests `an_announcement_only_leads_to_a_place_of_the_senders_site`, `an_admin_speaks_to_the_room_and_previews_a_ban_by_ip`, `a_message_of_the_admin_api_is_one_the_front_displays` | no pusher-to-back hop: the session builds the `SendUserMessage` once and each room's actor fans it out. The origin check uses the `url` crate's origins (as `room_map.rs` already does), where an opaque origin (`javascript:`, `data:`) never equals another; a sender room URL that does not parse gives no place instead of an exception |
| `d7c69a98ec`, `c20de6fdec` | screen annotations: the text tool is removed from the state schema and the proto; `pointer` and `highlight` drafts are relayed but never saved | `absent` | — | screen annotations are not ported (see below): nothing to change until they are; `tools/space-state.schema.json` still lists the `text` tool and needs regenerating with that port |
| `ee1b6b3996` | `AvailabilityStatus.IDLE = 14`: the front sets it when it has not seen the user for a while; relayed as is, and an idle player still joins bubbles (it is not a silent status) | `validé` (already guaranteed, no code change) | test `a_silent_player_stays_out_and_leaves_when_going_silent` | statuses travel by their wire code, so a new one needs no code; only the named constant `Availability::IDLE` was added |
| `8e7aa3a129` | the admin sets a world's P2P to LiveKit threshold: `maxUsersForWebrtc` in the answer of `/api/livekit/credentials` replaces `MAX_USERS_FOR_WEBRTC` for the spaces of that world (1: every conversation on LiveKit); null, absent or a failed call keeps the server's | `validé` (unit) | tests `a_worlds_own_threshold_replaces_the_servers` (core) and `real_answers_fit_and_broken_ones_do_not` (admin types) | read from the credentials this server already asks for when the space starts, before its first join is handled: no transition lock, and no second call; the back asks only for media spaces still in WebRTC. Not checked against a real admin |

## Annonce de master efb70df99d : annotations d'écran (non portées)

Les protos de master ajoutent les annotations d'écran (`SetScreenAnnotationOthersAllowed`, `UpsertScreenAnnotation`,
`RemoveScreenAnnotation`, `ClearScreenAnnotations`, événements `ScreenAnnotation` et `PresenterEffect`) et l'état
`annotations` de l'espace. Ce serveur les refuse explicitement (`space_actor.rs`, `state_query`, erreur renvoyée au
seul émetteur) et ne relaie pas les événements publics correspondants : relayer sans la règle « les autres peuvent
annoter » du back TypeScript serait un contournement. **À vérifier** : le port complet (état, règles, limites), et
la régénération de `tools/space-state.schema.json` et `tools/admin-answers.schema.json`, impossible ici faute du
build `messages` (`ts-proto-generated`).
