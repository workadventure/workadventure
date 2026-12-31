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

**Dernier passage :** comparaison avec `upstream/master` (`4db52edbb`) le 2026-12-29. Remote checks used isolated services in Colab and Docker on a Linux server. Production integrations remain a separate gate.

**Verrou :** remplacement de production interdit tant que les lignes Admin SaaS, white label, LiveKit,
enregistrement, persistance Redis et Room API ne sont pas `validé`.

### Replay Admin response contracts

Run from `server-rust/` after installing the play and back workspaces and generating the TypeScript messages as in CI.
The generator varies individual fields of valid responses and checks nested defaults, explicit nulls, empty arrays and variant precedence.

```sh
(
    set -eu
    WA_ADMIN_MATRIX="$(mktemp)"
    export WA_ADMIN_MATRIX
    trap 'rm -f "$WA_ADMIN_MATRIX"' EXIT
    ./tools/run-admin-tool.sh admin-contract.ts > "$WA_ADMIN_MATRIX"
    cargo test --locked -p wa-server --lib admin_types::contract -- --ignored --nocapture
)
```

---

## 1. Specs Playwright (`tests/tests`)

| Spec(s) | Contrat | État | Preuve | Écart | Prochaine action |
|---|---|---|---|---|---|
| J1 + J2 : AvailabilityStatus, camera_order, error_pages, meeting, oidc, reconnect, say_bubbles, scripting_moveto, userlist, webrtc_reconnection, raise-hand, raise-hand-megaphone, map_editor_megaphone_speaker_zone, chat/proximityChatPoll, scripting_spaces | connexion, déplacements, bulles, P2P, spaces, état de space, megaphone | `validé` | non-régression J3a : 68 réussis, 2 sautés, 0 échec (`userlist` « Send Message » passe, échoue en TS) | — | rejouer à chaque tranche |
| Area and entity properties | WAM editor schema | `partiel` | `properties_follow_the_map_editor_schemas`, `optional_room_fields_can_be_missing_but_not_null`, `patch_resolves_livekit_defaults_for_areas_and_entities_on_older_maps`, `patch_resolves_editor_defaults_before_testing_or_replacing_fields` | Compared 3,705 WAM documents against the editor's Zod 3 schema at `4db52edbb`. Acceptance and pre-PATCH defaults matched for the tested fields across 20 area and six entity property types. PATCH applies Zod 3 defaults to area and entity properties before resolving operation paths. Typed optional Jitsi, LiveKit and Matrix fields reject null. Live area and entity edits resolve property defaults before hooks. Valid area hook responses also receive defaults before persistence, peer delivery and replay. `live_edits_apply_editor_defaults_before_delivery_replay_and_save` checks listener, website and nested LiveKit defaults, including explicit false and nullable values. Area updates preserve stored server data for omitted or empty editor values when the property ID, type and resource URL match. Matrix still requires an object when server data is present. | The current J3a browser cases passed. Schema coverage outside the compared corpus remains open. |
| J3a : areas, map_editor_*, map_storage_upload, personal_area_claim, personal_desk_spawn_on_connect | Map editor and storage | `validé` (Chromium) | 89 distinct cases in 20 files passed across focused runs and replays. See the J3a replay below. | The older run in [JOURNAL.md](JOURNAL.md) covered 72 cases. | External account access remains unverified. |
| J3b : api_players, scripting_area, scripting_chat, scripting_enter_leave_layer, scripting_events, scripting_follow, scripting_open_cowebsite, scripting_playermessage, scripting_setStatus, scripting_startVideo, iframe_script, banner_script, buttonactionbar_script, modal_script, metadata, modules, moderation, report_issue, meeting_invitation | scripting, variables de joueur, événements, suivi, modération, invitations | `validé` across runs | 38/39 in the original run (metadata 2/2 after correction), then `report_issue:7` passed separately. TS reference had 35 passes and 7 known failures. | The report button requires `SENTRY_DSN_FRONT`. | See the focused browser checks below. |
| variables.spec | Persisted variables and changed maps | `validé` (Chromium, isolated Compose) | Alice and Bob saw the new variable after the map changed. Both server recreations loaded the value stored before restart. | The browser runner used a restricted command bridge to the isolated stack. | Run the GitHub Actions stack with its regular Compose overrides. |
| J3c : livekit, map_editor_livekit, recording, screensharing, room-api, swagger_doc, scripting_audio_stream | LiveKit, enregistrement, Room API, OpenAPI | Partial | Chromium : livekit 5/5, map_editor_livekit 4/4 in a separate run (originally 2/3), screensharing 1/1, recording 6/6 (`:62` et `:186` rejoués seuls 4/4), room-api 5/5, swagger_doc 1/1, scripting_audio_stream 2/2 after the camera regression fix ; réf. TS 19/20 | Earlier initial audio timeout unexplained ; sous forte charge (load 13-15), l'egress met 7 s à démarrer et un arrêt rapide l'annule (« Start signal not received ») | — |
| Médias côté front : adaptive_streaming, background_effects, media_devices, instant_unmute, noise_suppression, p2p_mute_keeps_sender, picture_in_picture, video_layout, webrtc_codecs, webrtc_cpu_limitation | P2P et réglages locaux | `partiel` | Chromium passed adaptive streaming, both blur cases, the six-video layout limit, CPU-triggered LiveKit switching, all four media device cases, noise suppression, unmute on P2P and LiveKit, sender retention, VP9 negotiation between Chromium peers and picture-in-picture. | Fake cameras and microphones. See the cross-browser checks below. | Other media scenarios still have browser-specific exclusions. |
| Front seul : browser_not_supported, translate, pwa_install_menu, responsive_actionbar, cowebsite_resize, chat/chatIme | pages et UI | `validé` (Chromium) | Chromium passed Japanese IME composition, unsupported browser, French settings, action bar resizing with OpenID enabled, cowebsite resizing and the desktop installation menu. Mobile Chromium passed the simulated install prompt. The manifest from the compiled HTML preserved the port, encoded slash and nested query parameters. | Mobile and desktop use different installation flows. | Check installation on a physical device. |
| Matrix : chat/matrixChat*, 7 fichiers | chat Matrix | `validé` | `matrixChatArea` 5/5 ; `matrixChatModeration` 2/2 seul sur un Synapse vierge ; les 5 autres : 26 réussis, 2 sautés | les specs Matrix demandent un Synapse vide après warm-auth (`dev/dev synapse reset`) : User1 et UserMatrix ont le même e-mail | — |
| mobile/* (4 files) | parcours mobiles | `validé` (Chromium) | Nine cases passed on an emulated Pixel 5, including OpenID and closing Jitsi before its script arrives. | Map navigation requires `empty.wam` from `map-storage/tests/assets`. | Verify physical devices and Jitsi media separately. |

### Selective port and editor contracts (2026-12-29)

See the [review guide](docs/REVIEW.md) for the review order and WAM replay command.

- At `3a939efe8`, the editor and Rust agreed on 5,685 generated probes including repeated inputs.
  The 1,340 accepted cases checked pre-PATCH defaults, a Rust save and reopen, and a second editor migration.
  The 4,345 rejected cases checked validation diagnostics. These comparisons cover the generated corpus.
- At `13fa21b27`, invalid fields on `POST /room/refresh`, `/message` and `/external-module/event` return 400.
  The legacy server returned 500. Delivery failures retain their server errors. The bot tests in
  `admin_refresh.rs` cover recipient filtering, full target validation and explicit null messages.
- At `9ff5bcce0`, PATCH and DELETE of missing WAM files return 404 with `Cache-Control: no-store` on disk
  and S3. A failed mutation leaves the generation unchanged. This replaces the legacy 500 response.
- At `09d28c082`, HMAC ID tokens require a configured client secret. OIDC redirects encode token and URL
  values as JavaScript strings. At `e11fc1cde`, the bare Swagger UI path redirects to `/swagger-ui/` only
  when OpenAPI is enabled.
- At `d2ca892ad`, room sessions reserve a slot before authorization and hold it through disconnection
  retention. Set `SERVER_MAX_CONNECTIONS` to a positive count to cap the number of sessions. The server
  falls back to `MAX_CONNECTIONS` if the primary setting supplies no positive limit. The default is unlimited.
  New upgrades receive HTTP 503 and `Retry-After: 5` when no slot is free, or when the outbound queues stay
  at or above 95% of `SERVER_OUTBOX_BUDGET_MB` for one second. A refused request can wait up to two seconds,
  because admission is checked before and after authorization. The resume cache does not affect admission.
  It evicts to stay within `SERVER_RESUME_BUDGET_MB` and is normally full on a busy server.
  Only a validated resume can reuse a retained slot. Shutdown rejects all upgrades.
  The startup comparison covered 3,434 probes with 86 expected differences and zero unexpected ones.
- At `9886e8a37`, dropping a room or space releases its own registration and metrics. Tests cover panic,
  cancellation before the first poll, overlapping successors, pending room refreshes and recording handoff.
  The remote run passed 41 unit and 58 bot tests. After moving the test modules in `17593fda5`, 49 focused
  unit tests passed and the desktop OIDC handoff passed separately with an isolated Redis instance.

### Map storage and test isolation (2026-12-28)

Playwright 1.65.0 ran against the Linux Rust binary and compiled frontend
at `ad131a344` (API `a036c5bd`). The 24 cases in `map_storage_upload.spec.ts`
and both cases in `map_storage_ui.spec.ts` passed in Chromium, Firefox and WebKit.
The upload suite mixes browser sessions with HTTP-only cases.

Before `0ec68e93c`, fetching `/maps/empty.wam` after the upload suite returned
404. The suite now restores the standard maps after a successful root ZIP
replacement. All three browser projects passed the revised suite and served
`./empty.tmj` as the restored WAM's map URL. Running just the three rejection
cases caused no successful upload. To check the order dependency, seed the
test maps with `npm run upload-test-map` from `map-storage/`, then run the
following from `tests/` against the disposable stack.

```sh
npx playwright test --project=chromium --workers=1 --retries=0 tests/map_storage_upload.spec.ts tests/reconnect.spec.ts:41
```

All 25 passed together. The WAM reconnect case ran after the upload suite
without a manual reset. The shared archive comes from the initial upload.

Across focused runs, 129 distinct case and browser combinations passed.
The same case on two browsers counts twice. Replays on the same browser
count once.

| Project | Passed | Coverage |
|---|---:|---|
| Chromium | 67 | 26 storage, 9 player API, 8 editor (sounds, custom entities and PDF), 5 Room API, 5 scripting spaces, 3 OpenID, 3 screen annotations, 2 reconnect, 2 movement, 2 status, 1 follow, 1 variable reload |
| Firefox | 27 | Storage and follow |
| WebKit | 26 | Storage |
| Mobile Chromium | 9 | All four files under `tests/tests/mobile/` on an emulated phone |

The standalone runs used Nginx, PHP for the map scripts, Redis 7 and the
project's OpenID mock with Synapse 1.140.0 for authenticated cases. The media
tests used fake devices. With only loopback, Chromium gathered no ICE
candidates and screen annotation tests failed before the viewer saw a video.
An internal Docker network provided host candidates and all three passed
without changing the tests. The mobile Jitsi cases exercised tab handling
with Jitsi Web configured. They did not verify a live conference.

The Chromium discovery run listed 320 cases including 10 desktop exclusions.
Of the other 310, this run covered 67. Other sections record earlier runs.
The full sharded CI workflow and the MAS login path were not run here.

### Public rooms and Matrix Authentication Service (2026-12-28)

Across this run and the 129 combinations above, 220 distinct combinations
passed (156 desktop Chromium, 28 Firefox, 27 WebKit and 9 mobile Chromium).
These are cumulative results across builds. Desktop Chromium coverage here
is 156 of the 310 cases identified above.

- With the Rust server built at `ad131a344`, 83 of 91 additional public
  Chromium cases passed on the first run. Three failed and five skipped.
  Five authenticated cases also passed with Matrix Authentication Service
  1.30.0, Synapse 1.166.0 and the mock OpenID provider. The global editor
  message added one new case. The other four repeated earlier coverage.
- At `3b30b8252`, the three failures passed with PHP serving iframe scripts,
  an isolated Sentry configuration for the report dialog and a PulseAudio
  null sink for Firefox in the mixed-browser LiveKit layer test. Without an
  audio output Firefox kept an AudioContext suspended even after a click.
  The original tests ran unchanged. No report was submitted.
- Both opt-in CPU limitation cases passed at `3b30b8252`. With switching
  enabled, the group moved to LiveKit and the publisher switched to VP8.
  With switching disabled, all three peers renegotiated H.264 in P2P.
  That brings the additional public Chromium results to 88 of 91.
- The notification prompt passed in Firefox and the absence of document
  picture-in-picture passed in WebKit. Both tests exclude desktop Chromium.
  The third exclusion is the unconditional skip in
  `webrtc_reconnection.spec.ts:109`.

### Chat, editor rights and onboarding (2026-12-28)

Chromium ran against two isolated Linux stacks with the repository's mock
OpenID provider. One used MAS 1.30.0 with Synapse 1.166.0. The other used
Synapse 1.140.0 with direct OpenID. The initial runs used the Rust server at
`a6418a167`. The repeats and editor checks used the fixes through `ea41b4e79`.

- Seven proximity and scripting chat cases passed, including Japanese IME
  composition, mentions and poll updates. All 20 onboarding cases passed.
- All 24 editor rights, upload and personal desk cases passed, including
  the six upload cases already counted in the earlier browser results.
- Of 44 desktop Chromium cases tagged `@matrix`, 41 passed using the
  repository's tests. Coverage includes area entry and exit, encryption,
  verification, folders, moderation, media, history and settings.
  The video message case at `780f44199` supplies the external YouTube
  oEmbed response. The Matrix room and message operations remain live.
  The historical sender case at `ff83c7164` passed with both providers.
  The MAS run invoked the matching mas-cli binary in the runner against
  the disposable database, without mounting a Docker socket.
- Two additional Matrix cases passed in temporary test copies. The reaction
  test loaded the emoji picker's actual English CDN dataset from disk on
  the isolated network. The two-person poll test ran once with its upstream
  quarantine lifted. That single pass does not establish stability under load.
  The Klaxoon link case was skipped because the integration was unconfigured.

### Desktop Chromium coverage through `873ad4236` (2026-12-28)

The cumulative count is **297 of 310** desktop Chromium cases across
focused runs. The additional 141 since the 156 above comprise 41 Matrix,
7 other chat, 18 editor rights and personal desk, 20 onboarding, 23 other
editor and moderation, 26 authenticated media, 4 HTTPS and 2 restart cases.
The count excludes temporary test copies and repeated runs. It includes
the checked-in YouTube oEmbed fixture. It is not a single run at HEAD.

- All 26 authenticated media cases passed in one run against the Rust
  binary built with the changes through `ea41b4e79`. They cover LiveKit,
  megaphones, audience transitions and raising hands.
- PHP needed the front origin for the iframe script. The Google Workspace
  actions needed their integration flags. After closing the first popup,
  restoring focus to the game let the second activation open the same link.
  Three consecutive runs passed with both activations checked.
- Both metadata checks and both space recovery checks passed over HTTPS.
  Nginx served a certificate signed by a disposable CA trusted by Rust.
  The direct Synapse test configuration allowed the HTTPS play origin
  to return from SSO without stopping at its confirmation screen.
- The restart checks used an isolated command adapter for container IDs,
  Redis reads, proxy and Redis stop/start, and server recreation. The
  adapter waited for readiness after recreation. The proxy was Nginx.
  Both server IDs changed and the browser recovered persisted values.

The remaining 13 consist of five recording cases, three Klaxoon cases,
the two temporary Matrix runs described above and three Chromium
exclusions (notification prompt, picture-in-picture and reconnection).
Earlier recording checks are listed separately in this document.

### Recording and application links (2026-12-28)

Chromium ran the checked-in tests at `77af65f20` against a fresh client
build and the Rust server with the recording fixes through `63c85dd92`.
The isolated stack used LiveKit 1.13.11, two Egress 1.15.0 workers,
RustFS 1.1.0, Redis 7, Synapse 1.140.0 and the OpenID mock.

The recording suite now checks for active capture via the LiveKit API
when the runner has credentials. Without them it retains a timed media
sample. The file-list assertion fails if the file never appears after
refreshing. On this run the first worker took about 25 seconds to start.
Seven captures completed across the start/stop, dual-space and automatic
stop scenarios. Room configuration and live tag-based permission changes
also passed.

All eight cases passed with one worker and no retries in 6.2 minutes.
Cumulative desktop Chromium coverage reached **305 of 310** across builds.
Two Matrix cases still have only temporary-copy evidence. The notification,
picture-in-picture and reconnect exclusions above are unchanged.

The Klaxoon chat, area and entity tests used a fixture client ID.
They exercise the application picker and link handling. External login
and protected Klaxoon content remain unverified.

### Desktop Chromium coverage through `b58fe19b0` (2026-12-28)

**308 of the 310 tracked cases** passed across focused Chromium runs.
The remaining two explicitly require Firefox (notification prompt) or
WebKit (document picture-in-picture unavailable). Both passed in their
target browsers as described above. This count spans builds and does not
establish production readiness or SaaS compatibility.

- `993593980` serves the English emoji dataset as a separate hashed client
  asset. The bytes matched the previous CDN dataset. The keyboard test
  passed twice with no external network or request overrides. Both requests
  for the generated asset returned HTTP 200.
- `b58fe19b0` checks membership and message delivery in both directions
  before starting a Matrix poll. All three poll cases passed, followed
  by two more passes of the two-participant case. The checks include
  hidden percentages before voting and updates after a changed vote.
- `e5ef6f53f` checks LiveKit signaling directly. Closing the original socket
  led to a new socket receiving server frames. All four peers could see
  Alice again, and Alice sent and received video. A transient decrease in
  participant count is not required when signaling resumes. Both the focused
  case and the full three-case reconnection spec passed without retries.

### Mobile Chromium and OpenID (2026-12-28)

Playwright 1.65.0 ran all nine mobile cases with one worker and no retries against
the Rust server at `54fc9acd3` and the compiled client at `5e92177ed` (API `a036c5bd`).
After the desktop and mobile tests started sharing the scripted login step at
`decc7eb5a`, the mobile OpenID case and all three desktop OpenID cases passed again
with the local OIDC mock and Synapse. The script must reach the provider without
another click on Login. The redirect can destroy the calling frame before it receives a reply.

The delayed-script test previously observed a meeting starting after both tabs closed.
A separate run with Jitsi Web (`jitsi/web` digest prefix `2183593bbbe1`) checked HTTP 200
for `/external_api.js` and the expected meeting document, a visible iframe and a JWT in
its URL. A simulated duplicate join with a delayed screen wake lock also released the
lock after closing. These checks do not exercise media between Jitsi participants.

### Space recovery (2026-12-28)

All six cases in `scripting_spaces.spec.ts` passed in Chromium against the compiled
frontend and Rust server. The Rust debug endpoint now closes the named space actor.
HTTP 200 confirms actor shutdown. The recovery test separately observes
Bob join, leave and rejoin Alice's streaming roster in that order, then disappear when
he stops streaming. Both users keep their room connections. The bot test also checks
that a publisher without a watch receives the destruction event and that fresh joins
preserve the user IDs.

Set `BACK_DEBUG_URL` to the isolated server origin and `ADMIN_API_TOKEN` to its test
token when the debug endpoint is outside the default development stack. Both space
recovery specs use this configuration. The LiveKit map editor test derives the space
name from the room URL. With two participants, the Chromium test passed with both
`MAX_USERS_FOR_WEBRTC=1` (LiveKit) and `MAX_USERS_FOR_WEBRTC=3` (peer-to-peer).
The test waits for a new, live and unmuted video track playing in Bob's camera tile
after the disconnect. Bob then leaves the area and returns. The isolated Linux stack
used the project's OIDC mock 0.7.0, Synapse 1.140.0, LiveKit 1.13.11, disk storage
and fake media devices. The admin account acquired editor rights through OIDC tags.

All four tests in `tests/map_editor/map_editor_livekit.spec.ts` passed in 2.6 minutes
with the threshold set to one. They covered meeting chat, recovery, rapid entry and
exit, and moderator permissions. LiveKit logged nine room creations and nine deletions
during that run. The two opt-in Rust tests also passed against LiveKit 1.13.11,
covering credential recovery and participant identity.

The original `scripting_audio_stream.spec.ts:101` failed once at the initial
peer-to-peer sound check on the baseline server. Two consecutive unmodified runs
passed against `bae0a2250` with `MAX_USERS_FOR_WEBRTC=3` and cached browser profiles.
Both exercised the four-person switch to LiveKit, buffer interruption, stream restart
and return to peer-to-peer audio. The initial timeout occurred before LiveKit opened.
Its cause remains unknown.

A separate regression was reproducible on the client at `2d798e361` with the Rust
server. Alice heard Bob's scripted audio with his microphone muted, then lost it
when he turned his camera off and on. The new check in
`scripting_audio_stream.spec.ts:101` failed on the second listen. WebRTC now keeps
the script's audio track independent of camera changes and restores the current
microphone when the script stops. LiveKit serializes publication and removal, and
discards a stopped stream before reconnecting. The focused unit suite passed 68
tests, including worklet startup failure, restart and cancellation during reconnect.

Both scripting audio tests passed in Chromium with the rebuilt client, Rust server
and LiveKit 1.13.11. They covered the camera toggle, switching to LiveKit and back,
buffer interruption, restart and MP3 playback. Before the LiveKit cleanup change,
both instant unmute cases, sender retention and both WebRTC reconnection cases
also passed with the WebRTC fix.

### Focused browser checks on Rust (2026-12-28)

Fourteen distinct cases passed on Linux with the compiled frontend and Rust server at
`153086243` (API `a036c5bd`), Playwright 1.65.0, Chromium 158.0.8127.18, fake media
devices, disk storage and Redis disabled.

- `report_issue:7` opened the report form with a local Sentry DSN. No report was submitted.
- `scripting_spaces` lines 11, 250, 276, 314 and 496 passed. The original
  run excluded line 401. See the subsequent space recovery check above.
- `meeting_invitation`, `scripting_follow` and `webrtc_reconnection` lines 22 and 67
  accounted for six passes.
- `reconnect` lines 18 and 41 passed with the WAM served on a separate port for line 41.

An additional run of `reconnect:41` served the same fixture at the play origin with
`PUBLIC_MAP_STORAGE_URL` unset. The client initially rejected the relative `wamUrl`
from `/map`. The case passed after Rust used the absolute play origin for local WAM
links. Rust still requires a configured storage domain for tenant directories. The
TypeScript regression covers both map details and room listings.

### J3a replay on Rust (2026-12-28)

Playwright 1.65.0 listed 89 cases in 20 files at `17071ea64`. All 89 had a passing
result by file and test name across multiple Linux runs. The server was built from
`0e78c4979` (API `a036c5bd`). The initial client used that revision too. The website
cases were replayed with the rebuilt client after the iframe fix. This count includes
22 storage API tests and counts each repeated browser case once.

The stack used Chromium 158.0.8127.18 with fake media, disk storage, no Redis,
OIDC mock 0.7.0, Synapse 1.140.0 and LiveKit 1.13.11. With `MAX_USERS_FOR_WEBRTC`
set to 1 and then 4, the reconnection test and three speaker zone tests checked
playing video with live, unmuted tracks. Deleting an entity after autosave returned
404 for its unused sound and 200 for a sound still linked from an area.

The test host served `maps/tests` and `maps/assets` and substituted the local frontend
URL in `iframe.php`. Google Workspace and Klaxoon were enabled for the application
tests. A fixture Klaxoon client ID exercised the picker popup and the iframe URL.
Before the fix the area saved `?from=embedded` but the visitor's iframe lost it.
The editor test explicitly selects iframe mode because external site checks can
suggest opening a tab. These checks do not establish third-party login or playback
of protected content. Two additional Tiled probes checked the URL for `onenter`
and `onicon` on overlapping layers.

To list or replay the same selection from `tests/` on a configured Rust stack, prepare
the map archive as described below and run this command, adding `--list` for discovery.

```sh
npx playwright test --project=chromium --workers=1 --retries=0 tests/areas.spec.ts tests/map_editor/ tests/map_storage_upload.spec.ts tests/personal_area_claim.spec.ts tests/personal_desk_spawn_on_connect.spec.ts
```

### Editor and sign-in checks on Rust (2026-12-28)

All 26 selected cases passed across 27 runs. The Linux run used the compiled frontend and Rust server from `380e5468d` (API `ea1029f2`),
Playwright 1.65.0, Chromium 156, the project's OIDC mock 0.7.0 and Synapse 1.140.0.
The browser used fake media devices. The server served its local frontend and used disk
storage. Redis was disabled. The test host served the repository iframe with the frontend
URL substituted for the PHP expression. These checks cover local sign-in with a test
provider. The private SaaS Admin and production identity provider remain unverified.

The area iframe test passed twice. It checked the warning before granting API access and
the resulting chat message after granting it. The entity test opened a new tab on both
activations. Drawing and highlighting areas passed, as did all three OIDC tests, including
the second login prompt after logout and sign-in through the scripting API.

All 14 area rights cases passed, covering access by role, object edits, personal area
claims and restricted spawn points. The visibility and search cases passed. The exit
test verified the destination URL fragment, player coordinates and online status.

To replay from `tests/`, use the Rust stack with OIDC, Matrix and the test maps. Prepare
`map-storage/tests/assets.zip` with `dev/dev assets rust` from the repository root first.

```sh
npx playwright test --project=chromium --workers=1 --repeat-each=2 tests/map_editor/map_editor_open_website.spec.ts:29
npx playwright test --project=chromium --workers=1 tests/map_editor/map_editor_open_website.spec.ts:310 tests/map_editor/map_editor_draw_area.spec.ts tests/map_editor/map_editor_highlight.spec.ts tests/oidc.spec.ts
npx playwright test --project=chromium --workers=1 tests/map_editor/map_editor_area_rights.spec.ts tests/map_editor/map_editor_searchable.spec.ts tests/map_editor/map_editor_visibility.spec.ts tests/map_editor/map_editor_start_exit.spec.ts
```

### Chromium checks against the compiled frontend (2026-12-27)

Across the focused runs, 34 distinct Playwright cases passed, including seven on mobile Chromium.
The Colab run used the Rust binary, the compiled upstream frontend, repository maps, fake media
devices and local services. Earlier stack results above have their own prerequisites. To replay the
Room API and navigation cases, run these commands from `tests/` against a configured Rust test stack.
Serve maps from the same checkout and seed map storage with `map-storage/tests/assets`.

```sh
npx playwright test --workers=1 --project=chromium room-api.spec.ts
npx playwright test variables.spec.ts --workers=1 --project=chromium --grep "a new map variable"
npx playwright test --workers=1 --project=chromium browser_not_supported.spec.ts translate.spec.ts pwa_install_menu.spec.ts:9 cowebsite_resize.spec.ts chat/chatIme.spec.ts
npx playwright test --workers=1 --project=mobilechromium mobile/touch_navigation.spec.ts pwa_install_menu.spec.ts:25 mobile/iframe_script.spec.ts mobile/mobile.spec.ts:18
```

With LiveKit 1.13.11, `MAX_USERS_FOR_WEBRTC=3` and `LIVEKIT_SWITCH_ON_CPU_LIMITATION=true`,
`RUN_CPU_LIMITATION_E2E=1 npx playwright test --project=chromium webrtc_cpu_limitation.spec.ts:102`
confirmed the switch with three participants. The group stayed on LiveKit after one participant
left and the simulated CPU-limited participant republished in VP8.

For the media and layout checks, set `MAX_DISPLAYED_VIDEOS=6` and configure an OpenID client
on the server. The action bar spec assumes a visible Login button. These checks do not exercise
the identity provider.

```sh
npx playwright test --workers=1 --project=chromium adaptive_streaming.spec.ts background_effects.spec.ts responsive_actionbar.spec.ts video_layout.spec.ts
npx playwright test --workers=1 --project=chromium media_devices.spec.ts noise_suppression.spec.ts instant_unmute.spec.ts p2p_mute_keeps_sender.spec.ts picture_in_picture.spec.ts:7 webrtc_codecs.spec.ts
```

The cross-browser checks used the Rust server on Linux and synthetic media.
Chromium negotiated VP9 in both directions with Chromium and Firefox. Chromium
and WebKit negotiated H.264 in both directions. The WebKit login can save the
camera as off before the test installs its canvas camera. The scenario now
enables the camera before joining the conversation. Use a network interface
that supports ICE between peers. Loopback alone failed to connect these browsers.

Chromium and Firefox reached `ready` with the default DeepFilterNet engine.
Firefox used the CI PulseAudio null sink. With no audio output the context
stayed suspended. The test covers initialization, not suppression quality.
Both browsers also passed the early-save scenario and three device fallback
scenarios. These dispatch synthetic `devicechange` events and use the permission
settings of each Playwright project. They do not test physical unplug detection.

```sh
npx playwright test --workers=1 --project=firefox media_devices.spec.ts noise_suppression.spec.ts
BOB_BROWSER=firefox npx playwright test --workers=1 --project=chromium webrtc_codecs.spec.ts
BOB_BROWSER=webkit npx playwright test --workers=1 --project=chromium webrtc_codecs.spec.ts
```

The separate manifest check followed the link in the compiled page and compared the relative
`start_url` with the requested path and query, including `?sample=a%2Fb&lang=fr`. The mobile
test simulates the install prompt. It does not install an app on a physical device.

## 2. Routes HTTP

| Route | Contrat | État | Preuve | Écart | Prochaine action |
|---|---|---|---|---|---|
| `GET /ping`, `GET /ready` | sondes | `validé` | image prod : `/ping` 200 ; `/ready` 503 jusqu'au gabarit | — | — |
| `GET /metrics` | Prometheus gauges and Bearer authentication | `validé` | `registers_all_slice_a_metrics_with_expected_types_and_labels`, `prometheus_counts_media_across_spaces_and_releases_the_world_label`, `GaugeManager.test.ts` | Both servers sum `workadventure_nb_publishers_per_space` and `workadventure_nb_watchers_per_world` by world and drop both labels when its final publisher leaves. Without `PROMETHEUS_PORT` and `PROMETHEUS_AUTHORIZATION_TOKEN`, the endpoint returns 501 without an error report. | — |
| `PROMETHEUS_PORT` | Dedicated HTTP listener | Loopback verified | `prometheus_uses_only_the_dedicated_listener_when_configured` | With a separate port, the main listener returns 404 for `/metrics` and still serves `/ping`. | Verify service routing in deployment. |
| `GET /`, `/login`, `/_/*`, `/@/*`, `/~/*` | page, méta-balises (`mapName`, `mapDescription`), contexte PostHog/replay et compression `br`/`gzip` | `validé` | specs J1, `metadata` 2/2 ; tests `page_compresses_only_without_auth_token_and_keeps_direct_access_key_branch` et `posthog_browser_context_preserves_field_order_and_escapes_less_than` ; QA navigateur sur gabarit local synthétique | `authToken` non vide désactive la compression (BREACH) ; `/@/*` sans admin distante répond en local ; carte d'un réseau privé lue si `STORE_VARIABLES_FOR_LOCAL_MAPS` (TS : liste d'URL de test codée en dur) | — |
| `GET /index.html` | redirection vers `/` avec statut 303 | `validé` | `manifest_and_server_json_expose_the_workadventure_response_shapes` | — | — |
| lien canonique de la page de salle | `canonicalUrl` : l'adresse sans chaîne de requête ni fragment (master 0694ac8557) | `validé` | test `the_canonical_link_drops_the_query_string` | — | — |
| `GET /jwt`, `/manifest.json`, `/server.json` | alias page déprécié ; manifest PWA WorkAdventure ; JSON serveur limité à `version` | `validé` (sans admin distante) | `manifest_and_server_json_expose_the_workadventure_response_shapes` vérifie le manifest complet, `/server.json` exact et le 303 ; `the_manifest_uses_workadventure_brand_and_server_json_contains_only_version` vérifie l'intégration HTTP | The build supplies the release tag or `dev`. The production image returned the fixture tag with `NODE_ENV=production`. | Both installation menu paths passed in Chromium. |
| `GET /.well-known/cf-custom-hostname-challenge/*` | défi Cloudflare via l'admin (A4), statut 526 et texte de repli en cas d'échec | `validé` avec faux admin local | `custom_hostname_challenge_proxies_admin_result_and_returns_526_on_failure` covers DNS and IPv6 hosts, JSON strings, numeric text challenges, invalid payloads and upstream failures | admin réelle non vérifiée | parcours SaaS (`dev/saas`) |
| Local frontend and remote asset proxy | HTML and static files | `validé` | `local_front_serves_versioned_pages_and_cached_files_without_a_proxy` and `only_the_page_service_worker_comes_from_the_front_container` | Local mode requires a built directory. | — |
| Admin A2 and A3 response parsing | Map details, redirects, room access and errors | `validé` for synthetic responses | `admin_contract_matches_pusher` compared 479 map and 195 access cases with the TypeScript Zod validators on 2026-12-29. CI checks acceptance and projected JSON before public map filtering. | No live SaaS requests | Verify with a deployed Admin when available. |
| `GET /map` | détails de carte ; metadata locale indexée par pathname et fusionnée à plat sur `enableTutorial` | `partiel` (override local validé) | `map_route_applies_path_overrides_locally_but_keeps_admin_metadata_authoritative` checks local overrides and Admin precedence. `map_answers_choose_a_single_variant_and_validate_urls` and `partial_admin_metatags_share_defaults_across_map_page_and_manifest` cover A2 response selection, duplicate parameters, metadata defaults and HTML rendering. | les autres contrats Admin SaaS restent à valider contre la vraie admin | parcours SaaS |
| `POST /anonymLogin`, `GET /me` | jetons | `validé` (local) ; admin `partiel` | specs J1, `profile_and_room_socket_forward_saved_textures_and_optional_ids` and `me_and_map_report_missing_and_repeated_scalar_parameters_before_login` | Both `/me` and `/map` report missing and repeated scalar parameters in schema order. Rust uses the unbracketed avatar parameter only if the canonical array is absent, preserving layer order and duplicate validation. Both the profile and room socket preserve avatar layer order and distinguish an empty companion ID from an omitted one in A3. Only the socket treats an empty Matrix ID as absent. `local_profile_accepts_an_empty_companion_but_flags_an_unknown_selection` verifies the local selection rules. An explicit Admin name, including null, supersedes the login token. | Verify the SaaS login flow. |
| `GET /login-screen`, `/openid-callback`, `/matrix-callback`, `/logout`, `/logout-callback` | OIDC | `validé` | `oidc.spec`, comptes OIDC des specs J3a | A21 and A2 tested with an HTTP fixture. A verified browser callback can use the world's `opidLogoutRedirectUrl`. Duplicate state values fail, and desktop callbacks keep their own destination. `/matrix-callback` without a `playUri` cookie returns 400 (TypeScript 500). | parcours SaaS |
| `GET /profile`, `/profile-callback` | validation du token OIDC et page HTML du profil (A30, A31) | `validé` avec faux fournisseur | `profile_requires_access_token_and_safely_renders_provider_claims` et `the_profile_pages_ask_the_provider_who_the_token_is` couvrent accès manquant/valide/invalide, échappement des claims, image de repli et redirection callback | `/profile` échappe les cinq caractères requis, contrairement au TS ; parcours avec le vrai fournisseur non vérifié | parcours SaaS |
| `GET /woka/list`, `/companion/list` | listes locales ou de l'admin (A19, A20) | `partiel` | `admin_queries::catalogs_` checks both schemas, pre-encoded room slugs, authentication and independent capability fallback with a loopback Admin. | Invalid responses return 500. Unknown fields are stripped. | parcours SaaS |
| `POST /save-name`, `/save-textures`, `/save-companion-texture` | sauvegarde via l'admin (A9-A11, 204 exact) | `partiel` | `user_choices_validate_types_and_forward_only_logged_in_users_to_admin` checks payloads and authorization with a loopback Admin. | JSON and URL-encoded forms support repeated texture fields. A non-object JSON body returns one root error. Invalid fields return individual errors. Anonymous sessions with valid input return 204 without forwarding. Admin refusals retain their status and public error fields. The Sentry fixture checks that private values are omitted. | parcours SaaS |
| `GET /local-script` | script localhost | `validé` | `local_script_requires_one_script_url`, `local_script_requires_http_or_https_scheme` and production HTTP requests with localhost, subdomains, remote, empty and file URLs | Local scripts require HTTP or HTTPS. | — |
| `GET /rooms` | utilisateurs par room (`ADMIN_API_TOKEN`, en-tête `admin-token` ou `Authorization`) | `validé` | `variables.spec.ts` queries the endpoint with Authorization after the map changes. | The one-second snapshot sums sessions by URL across responsive replicas. | — |
| `POST /global/event` | Broadcast to all rooms without a sender | `validé` | `scripting_events`, `global_admin_events_preserve_null_and_report_invalid_names`, `global_admin_requests_share_one_deadline_across_full_room_mailboxes` | The server distinguishes JSON null from omitted data. Each broadcast gives all rooms one shared second to accept the event. A full queue does not delay delivery to other rooms. | — |
| `POST /room/refresh`, `POST /message`, `POST /external-module/event` | appels entrants de l'admin | `partiel` | `admin_refresh` covers the first refresh version, multi-room capacity warnings, target validation and recipient isolation across tabs. | An invalid target rejects the whole message before dispatch. | parcours SaaS |
| `WS /ws/admin/rooms` (`ADMIN_SOCKETS_TOKEN`) | écoute admin : `listen` (présents puis arrivées et départs), `banned` par monde, refus 1008 | `validé` (isolated WebSocket) | `admin_refresh::admin_socket_` and `the_admin_socket_watches_rooms_and_bans_from_a_whole_world` | Repeated subscriptions refresh the snapshot. Invalid commands close with 1007, refused access with 1008, lost rooms with 1011 and queue overflow with 1013. | parcours SaaS |
| `POST /roomArea`, `PATCH`, `DELETE` (`MAP_STORAGE_API_TOKEN`) | salles Matrix des zones (création dans l'espace `#current-visited-room`, renommage, vidage) | `validé` | `matrixChatArea` 5/5 ; `area_chat_rooms_are_made_in_synapse_and_players_go_in_and_out` (fake Synapse), `malformed_matrix_properties_are_rejected_before_calling_synapse` and `MatrixRoomAreaController.test.ts` | appelée en direct, sans HTTP, quand le `resourceUrl` est `PUSHER_URL/roomArea` (même processus) ; la suppression d'une zone n'appelle DELETE qu'une fois (le TS deux, la seconde échoue) | — |
| `POST /livekit/egress/webhook` | webhook egress signé (JWT, `sha256` du corps) | `validé` | `recording` ; test `a_participant_token…` (signature, corps modifié, autre secret) | A signed completion can reach a loopback Admin after teardown. The room and egress ID must match the retained session. A truncated 2xx acknowledgement triggers another delivery of the same event. Admin receivers should handle duplicates. An unverifiable signature or checksum returns 401, and a malformed signed event returns 400 (`webhook_refusals_separate_an_unverified_sender_from_a_malformed_event`). Deliberate difference: TypeScript returns 400 for an unverifiable token and refuses the `Bearer ` prefix that Rust accepts. | avec l'admin (A23) |
| `GET /dump` | Room, player and space membership listing | `partiel` | `debug_dump_tracks_space_membership_per_tab_without_exposing_session_data`, `global_admin_requests_share_one_deadline_across_full_room_mailboxes` | The text response contains JSON with room URLs, names, UUIDs, space user IDs and sorted space keys. Room and space actors share one second for queueing and replies. A missing space response sets `spacesComplete` to false for the whole snapshot. | Node-specific memory details are omitted. |
| `POST /debug/close-space-connection` | Disconnect one named space | `validé` | `the_debug_routes_of_the_back_answer_with_its_token`, `closing_a_space_notifies_watchers_and_publishers_and_allows_a_fresh_join` | Both debug routes require a single token parameter. Repeated space names return 400. | — |
| `GET /ping-backs`, `GET /ping-back` | sondes | `validé` | `observability` | The integrated backend answers both the live and documented paths independently of frontend readiness. Shutdown returns 503 without reporting a server exception. | — |
| Node-only debug controls (back) | exploitation TS | `hors périmètre explicite` | — | outils de débogage propres au Node | — |
| `GET /openapi/pusher`, `/openapi/admin`, `/swagger-ui/` (`ENABLE_OPENAPI_ENDPOINT`) | documentation | `validé` | `swagger_doc` 1/1 | The binary embeds both documents and the local Swagger UI distribution. Both pushers use the same generator for the three Matrix area methods and the three user choice requests. Their schemas come from the TypeScript validators. The HTTP test checks the feature flag. Chromium rendered both documents with external requests blocked. Rust and TypeScript HTTP tests check the public Admin host, scheme and base path for absolute and relative URLs. | Run `tools/gen-openapi.sh` when the sources or `swagger-ui-dist` change. |
| map-storage : `GET *.wam`, `PUT`, `PATCH *.wam`, `DELETE`, `/move`, `/copy`, `/upload`, `/download`, `/upload-endpoint`, `/maps`, `/private/files/*`, fichiers servis | map-storage | `validé` | `map_storage_upload` 21/21 | Loopback Admin tests cover the validator (A26), webhooks (A27) and WAM templates (A28). `map_digest` covers Digest over HTTP. `map_edits` checks the JSON size limit before copying or moving files. `s3_maps` covers consecutive dots in object names on GET and HEAD. Individual S3 read failures no longer hide readable maps. A failed bucket listing still returns 502. | parcours SaaS et fournisseur S3 réel |
| `GET /health/live`, `GET /`, `GET /ui/*`, `GET /validate` | map-storage | `partiel` | `map_storage` tests | Readiness and liveness distinguish a stuck S3 pool from a bucket outage. The production image bundles the UI. Chromium verified authenticated redirects, nested WAM and Tiled links and the upload action with and without `/map-storage`. The validation endpoint, ZIP and PUT share nested Tiled checks. After authentication, `/validate` distinguishes missing, empty and repeated `mapUrl` parameters. The updated TypeScript and Rust validators returned identical issue objects for 369 inputs in both diagnostic and upload modes (738 comparisons with simulated asset availability). A separate comparison against `EntityData` at `4db52edbb` matched validation results and exact error strings in 1,936 Tiled entity cases, including multiple errors in one property. The Rust HTTP test `invalid_tiled_entities_keep_field_paths_in_put_and_zip_errors` checks indexed errors down to individual Jitsi and LiveKit settings and unchanged storage. Authenticated Express and Axum routes matched on status and JSON in 23 cases. These covered the 15 public JSON files in `maps/tests/Validation`, `StartExit/start_in_group.json`, a TSX file and a missing map at `4db52edbb`, plus relative, non-HTTP, credential-bearing and local URLs and a GitHub redirect to the raw map. Both rejected unauthenticated access. With an injected stall checking a real tileset, both returned the same HTTP 400 timeout after 30 seconds. TypeScript public validation uses direct connections to checked addresses, with up to ten requests per redirect chain. | Nested property errors outside the corpus may still differ from Zod. Proxy-only deployments remain unverified. |
| `POST /desktop-auth/exchange` | OIDC and Matrix desktop login | `partiel` | `exchange_returns_the_target_once_and_never_caches`, `desktop_matrix_callback_keeps_the_loopback_state_and_code` | A sealed browser marker binds a single-use server-side transaction. | A code issued by `DesktopAuthService.ts` through Redis 7.0.15 was redeemed once over Rust HTTP. Both servers rejected reuse. Chromium followed redirects from an isolated OIDC provider to a loopback desktop listener. A packaged Electron client and external identity provider remain unverified. |
| uploader retiré (port 3003 et ses routes `/upload-audio-message`, `/download-audio-message/:id`, `/upload-file`, `/upload-file/:id`, `/ping`) : messages audio globaux et fichiers du chat supprimés côté TS (master `b6ada89c9f`, #7002) | `uploader.rs` supprimé ; `iso_now`/`iso_at` déplacés dans `clock.rs` | retiré | `front.rs` : `window_env_has_real_types_and_no_undefined_keys` (pas de `UPLOADER_URL` côté front) | `SERVER_UPLOADER_PORT`, `UPLOADER_URL`, `UPLOAD_MAX_FILESIZE` ne sont plus lus ; `REDIS_DB_NUMBER` n'est plus lu | — |

### Frontend and login

With `ASSETS_URL`, Rust polls the remote template. Otherwise it loads `dist/public/index.html`
once at startup if present. Set `FRONT_ASSETS_DIRECTORY` to the root of a different read-only build.
Keep the build separate from `STORAGE_DIRECTORY`. Overlapping paths fail configuration before
either listener starts. With no local build, an internal-only asset URL still works as a proxy.
API routes take precedence over files. A mismatched `API_VERSION_HASH` keeps `/ready` at 503.

Both frontend proxies forward `Range` and `If-Range` and preserve `Accept-Ranges` and
`Content-Range` from the asset server. `asset_proxy_preserves_byte_ranges_and_their_validators`
and `AssetsProxy.test.ts` check a partial response (206), an unsatisfiable range (416)
and a full response (200) when the validator is stale.

The browser receives only the normalized pathname of `PUBLIC_MAP_STORAGE_URL`.
Room links use its origin and path without query strings, fragments or duplicate trailing
slashes. When the proxy strips the public mount and `PATH_PREFIX` is empty, WAM and Tiled
lookups remove the public prefix only on the configured origin and at a path boundary.
`the_editor_files_of_a_world_stay_in_its_folder` checks a tenant's Tiled variable, uploaded
files, edit history and deletion through a prefixed room.

When a WAM under the public mount references a Tiled file outside it, the room
uses the HTTP fetch policy even on the same origin. A local file with the same
name cannot supply substitute variables. The WebSocket test
`an_external_tiled_map_supplies_variables_only_when_the_network_policy_allows_it`
checks both settings of `STORE_VARIABLES_FOR_LOCAL_MAPS` against a loopback server.

Bot previews use the Tiled structure check before reading a map's title and description.
Malformed map data keeps the defaults. Explicit Admin metadata takes precedence.
Page and manifest responses vary by user agent so a cache can distinguish bot previews
from browser requests. See `page_and_manifest_only_publish_preview_metadata_from_valid_tiled_maps`.

Chromium loaded a production frontend build from `dist/public` with Rust serving both the
page and the map. The build and `/api-version` agreed on `ea1029f2`. With the camera screen
skipped, the browser submitted a name and avatar, received room WebSocket frames and observed
`Scripting API initialized` from `maps/tests/E2E/empty.js`.

In local mode, `/me` and room joins share the ordered application list and recording policy.
Recording requires a logged-in user and a configured recording service. With an Admin,
room access supplies these values. See `local_profile_and_room_share_the_ordered_editor_applications`.
WebSocket joins validate scalar parameters before resuming a session. Character layers can
repeat, but a companion ID cannot. See `websocket_query_only_accepts_repeated_character_layers`.

Local `/map` and the browser configuration share the Woka name policy. Both read
`OPENID_WOKA_NAME_POLICY`, then the legacy `OPID_WOKA_NAME_POLICY`, and default to `user_input`.

Local `/map` encodes spaces and Unicode in stored and external map paths once. Local
link previews follow both the start-room redirect and the final `.tmj` to `.wam` redirect.
The browser keeps its original shared URL. See `local_preview_follows_start_room_and_tmj_redirects`.

Local `/map` redirects preserve the query and fragment when applying `START_ROOM_URL` or
changing the final `.tmj` extension to `.wam`. Profiles use the browser origin, while storage
validates the original path segments. See
`local_room_redirects_keep_entry_parameters_and_replace_only_the_map_extension`.

`LOCAL_ADMIN_ROOM_METADATA` matches local storage files after one decoding pass.
For example, `Café Hall.wam` and `Caf%C3%A9%20Hall.wam` select the same override.
`Caf%C3%A9%2520Hall.wam` names a different file with a literal `%20`. The deployment
prefix remains part of the key. Conflicting overrides for aliases of one file fail
configuration validation. External room paths still match exactly.

Room pages accept a posted `authToken` from JSON or a URL-encoded form. A nonempty
token disables response compression and LogRocket. The desktop exchange accepts a
single form code and keeps `Cache-Control: no-store` on malformed requests.
The pusher body reader limits decoded input to 100 KiB and forms to 1,000 fields.
Pusher and map JSON requests accept UTF-8 by default and declared UTF-16 or
UTF-32 in either byte order. The size check precedes conversion to UTF-8.
Truncated code units return HTTP 400 without writing the map. The Express
decoder also accepts UTF-7, which Rust rejects with HTTP 415. Forms accept
UTF-8 or ISO-8859-1. If a UTF-8 percent escape is malformed, the entire field
keeps its escapes after plus signs become spaces, as in Express.
It shares gzip, deflate, Brotli and UTF-8 BOM handling with map storage. The LiveKit
webhook still uses the original signed bytes. See
`posted_room_tokens_disable_compression_and_logrocket_for_json_and_forms` and
`form_exchange_accepts_a_single_code_and_never_caches_parser_errors`.

Desktop sign-in stores the room URL and validated callback for ten minutes.
The server checks both the browser's sealed marker and its state cookie before
consuming the transaction. The PKCE verifier and nonce remain in a sealed cookie.
Redis shares login transactions between Rust instances under `desktop-oidc-rust:`.
Without Redis, the same instance must handle the callback and exchange. The two
in-memory stores hold up to 10,000 entries each. The final code retains the
TypeScript `desktop-auth:` format and five-minute lifetime. In-flight cookies
from the preceding Rust build remain bound to their original room and state.

Chromium on an isolated network signed in with a 3,200-character ASCII room
parameter and a second parameter containing 900 accented characters. Both
returned the exact target including the fragment. The first exchange returned
HTTP 200 and replay returned 410. The HTTP regression also rejects callback
replay and a missing state cookie.

The OIDC userinfo endpoint can refuse a token with HTTP 401 or an OAuth `invalid_token` or
`invalid_grant` error. A session with a refresh token retries once. Empty legacy settings
leave the provider's automatic login prompt unchanged.

When both servers share `SECRET_KEY`, Rust accepts the TypeScript refresh envelope only
inside a signature-verified JWT. Renewal stores the current refresh token in AES-256-GCM
even when the provider returns no replacement. Login cookies only accept the Rust format.

`GET /profile` requires exactly one `accessToken`. Missing or repeated values
return the same JSON validation errors as the TypeScript route before provider
discovery. The profile and callback handlers report invalid sessions, provider
discovery errors, token refusals, userinfo failures and invalid redirect settings
using fixed messages. The loopback Sentry test checks that invalid sessions,
refusals and upstream failures retain their HTTP response without including
tokens, room URLs or provider diagnostics in the event.

`POST /anonymLogin/` and `GET /me/` accept a trailing slash as Express does.
`guest_login_and_profile_accept_trailing_slashes_without_redirects` follows
the guest token through both routes and checks the UUID without redirects.
Room URLs and static asset paths keep their original spelling.

Profile redirects support root-relative paths for the profile provider and Admin fallback.
They retain existing parameters and fragments. With external Admin, an empty `authToken`
on `/map` returns 401 so the browser can clear it. An omitted token allows anonymous lookup.

Without an Admin, `GET /me` returns 400 when `playUri` has no HTTP origin, because the answer
requires `world`. TypeScript returns 500. The token is checked first, so an invalid token still
returns 401. `/map` accepts relative room paths. See
`local_me_refuses_a_room_without_an_origin_instead_of_an_incomplete_profile`.

Live avatar changes and `/woka/list` use the verified JWT identifier for the Admin catalog.
Tokenless sessions use the room UUID. The room and space identities stay unchanged.
See `live_avatar_changes_use_the_same_account_as_the_catalog`.

Scripts may store ordinary values under `workadventure.avatar`, including an empty
value for deletion. Rust interprets an object containing both `requestId` and
`textureIds` as a live avatar command. The acknowledgement key
`workadventure.avatar.ack` remains reserved for server responses.
See `scripted_avatar_state_reaches_observers_and_survives_a_fresh_login`.

## 3. Messages WebSocket client → serveur

Player details and avatar changes reach the room and joined spaces concurrently.
Room-only changes such as outlines skip space queues. The session waits for all
relevant queues before processing the next change, preserving delivery order.
See `busy_spaces_do_not_delay_room_details_or_receive_empty_updates`.

Space joins use the latest display ID from player details, including an explicit
empty string. Only the handshake and an account update set the ID used for Matrix
area invitations and moderator rights. An account update clears the display override
for later joins. The Rust WebSocket test `later_spaces_receive_the_latest_display_chat_id`
and the TypeScript `SocketManagerSetPlayerDetails` suite exercise that sequence.

Room snapshots include the Matrix ID from the WebSocket handshake on first sight and on
viewport re-entry. The movement test clears the first message before checking the second.
Movement requires both a position and a viewport. The server discards incomplete
frames before rate limiting. `two_players_see_each_other_move_and_form_a_bubble`
checks that a stopped position without a viewport cannot start a conversation
and that subsequent complete movements still form a bubble.

| Message | État | Preuve | Écart / prochaine action |
|---|---|---|---|
| `joinRoomFrontMessage`, `userMovesMessage`, `viewportMessage`, `pingMessage`, `askPositionMessage` | `validé` | specs J1, tests `room.rs` | — |
| Speech and thought bubbles | Chromium and Firefox with Rust | `say_bubbles.spec.ts`, `SayManager.test.ts` | Walking clears an active thought. When speech replaces a thought, both players still see the speech after movement. |
| `setPlayerDetailsMessage` | `partiel` | Availability (J1), `later_spaces_receive_the_current_voice_indicator_only_when_requested`, `non_video_spaces_do_not_forward_voice_indicator_changes` | The client sends speaking transitions only. Rust retains the last value for later joins, including an explicit stop. Initial snapshots and updates expose it only in spaces synchronizing media or `showVoiceIndicator`. The TypeScript pusher applies the same rules on join and on updates, including combined chat and speech changes. See `SocketManagerSetPlayerDetails.test.ts`. See the separate player variable entry below. |
| Live streams with audience feedback | WebSocket and pusher verified | `feedback_viewer_receives_one_self_add_and_one_self_removal_on_stage_changes`, `with_feedback_the_audience_only_sees_the_speakers`, `SpaceToFrontDispatcher.test.ts` | A viewer joining the stage receives a full entry for themselves and each visible listener. Leaving removes those entries once. Other speakers retain their existing entries. |
| Room visibility during speech | WebSocket verified | `reentering_the_viewport_restores_only_an_active_voice_indicator` | The client resets the voice indicator on `UserJoinedMessage`. Both servers follow that message with `PlayerDetailsUpdatedMessage` for an active speaker. An unrelated outline or status change preserves speech. Once speech ends, reentry needs only the join message. `GameRoom.test.ts` covers zone subscription and movement. `ZoneFanOutEncoding.test.ts` checks the batched messages for a late watcher. |
| `addSpaceFilterMessage`, `removeSpaceFilterMessage`, `updateSpaceUserMessage`, `updateSpaceMetadataMessage`, `publicEvent`, `privateEvent`, `backEvent` | `validé` | specs J2, `space.rs` | WebSocket tests cover both room-wide mutes, forced private mutes and removal. `space_metadata_reaches_members_and_each_new_watch_gets_one_current_snapshot` checks metadata before and after watching. `Space.test.ts` covers cancellation and resubscription during initialization. Both servers relay only the ten private events that the front emits: `webRtcSignal`, `webRtcScreenSharingSignal`, `muteAudio`, `muteVideo`, `kickOffUser`, `blockUserMessage`, `unblockUserMessage`, `proximityFileTransferOffer`, `proximityFileTransferSignal` and `proximityFileTransferDecline`. Others come from the server alone and are dropped when a client sends them (`members_relay_only_the_private_events_a_front_emits`, `SpaceToBackForwarder.test.ts`). `upstream/master` has no such restriction. Repeat the browser moderation flow with SaaS. |
| `editMapCommandMessage`, `setAreaPropertyVariableMessage` | `validé` | specs J3a ; test « la salle continue pendant un upload lent » | TypeScript map storage preserves attachments when moving areas or entities and queues the copied file link returned to the editor. |
| `queryMessage`, `abortQueryMessage` | `partiel` | §4, `only_the_current_join_can_abort_space_membership`, `aborting_an_ice_lookup_releases_one_slot_for_other_room_queries` and `abort_releases_meeting_lookups_but_keeps_pending_writes` | Aborting a read such as a chat search, an Admin ICE lookup or a Jitsi token request immediately frees its slot in the 32-task session limit. OAuth refresh, BigBlueButton meeting creation and recording deletion continue. Pending joins can be cancelled. An answered join accepts cancellation for five seconds. An old or rejected join cannot evict a later member. |
| `variableMessage` | `partiel` | test « room_variables_follow_the_map_rights… » ; Chromium `variables.spec.ts` passed | variables de la carte (TMJ du stockage ou URL de la carte, contrôle réseau privé, 10 s, 50 Mo), droits `readableBy`/`writableBy`, diffusion filtrée, refus → `errorMessage` puis fermeture, relecture de la carte au plus toutes les 10 s ; Redis recovery tested over WebSockets. Accepted writes keep the room alive through a map reload even after the last player leaves. Room API implements read, listen and save. |
| `entityMessage` | `validé` (WebSocket) | `entity_sounds_reach_the_sender_and_distant_players_only_in_the_current_room` | The sender and other players in the same room receive the sound. Clients determine volume and audible radius. |
| `itemEventMessage`, `emotePromptMessage` (emoji seuls, 32 unités UTF-16), `lockGroupPromptMessage` | `validé` | tests `room.rs` (émote, bulle verrouillée), test de bots « players_reach_each_other… » | — |
| `followRequestMessage`, `followRequestSentMessage`, `followConfirmationMessage`, `followAbortMessage` | `validé` (local) | `core/tests/room.rs`, `following_respects_silence_and_stops_distant_audio_on_abort` and `a_follow_leader_can_pick_up_a_stationary_player_unless_the_group_is_locked` | Two WebSocket clients leave proximity audio on silence and rejoin on return. Either player can end distant audio without another movement. A leader's cancellation reaches confirmed followers once by ID and pending group members once with the request cancellation. The request cancellation stays inside the bubble. |
| `meetingInvitationRequestMessage`, `meetingInvitationResponseMessage` | `validé` | `meeting_invitation` 3/3, `invitation_quota_is_shared_by_tabs_and_resets_on_acceptance`, `stale_invitation_responses_leave_the_other_tab_open` | Both servers limit non-admin senders to three requests per recipient and fifty total in a rolling ten-minute window per room. Only a valid acceptance resets the sender’s count. Responses to absent senders leave other tabs untouched. | — |
| `setPlayerDetailsMessage.setVariable` | `partiel` | `api_players` 9/9 (TS : 7/9) | World scope uses the initial Admin group (A2). A failed lookup blocks entry until recovery. Players are also refused until a stored room's WAM can be read (`a_stored_room_admits_nobody_until_its_wam_can_be_read`). A private room override hides the public world value. Both servers cap TTL at `PLAYER_VARIABLES_MAX_TTL`. | parcours SaaS |
| `banPlayerMessage` | `partiel` | `recorded_bans_and_kick_fallbacks_match_admin_access_and_player_notifications` | Stored bans and fallback kicks still take effect after moderator disconnect. An IP ban requires every visible session of the target account to report the same nonempty address, different from the moderator’s. A missing or conflicting address limits the request to the account. Verify the deployed proxy chain. |
| `playGlobalMessage`, `reportPlayerMessage` | `partiel` | `admin_queries` verifies local and Admin world broadcasts, relative and absolute rooms, A5 identity and payload, and session continuity after an Admin 503. | Repeat with SaaS. Failed reports log a warning in Rust. |
| `updateChatIdMessage`, `leaveChatRoomAreaMessage`, `enterChatRoomAreaQuery` | `validé` (fixtures) ; the Synapse 1.140.0 run predates the 2026-12-29 room and account checks and needs repeating | `area_chat_rooms_are_made_in_synapse_and_players_go_in_and_out`, `full_queue_keeps_a_leave_for_each_room_and_closes_on_disconnect`, `players_enter_only_the_chat_rooms_of_areas_they_can_access_on_their_map`, `the_server_account_never_enters_or_leaves_an_area_room_as_a_player`, `an_invitation_without_an_answer_is_withdrawn`, `an_interrupted_entry_is_cleaned_up_by_another_replica` | The current session supplies the Matrix ID. A16 forwards account changes. Both servers clean up the invited account after a switch. If an invitation completes after disconnect, cleanup removes that account without starting a moderator promotion. After a 403, only confirmed joined members can proceed to promotion. Other refusals release the reserved leave slot and return an error. |
| `videoQualityReportMessage`, `analyticsEventReportMessage` | `partiel` (batch vidéo validé) | `video_quality_analytics_reaches_admin_with_full_batch_and_deterministic_ids` vérifie batch, en-tête Bearer et ID lisible/hashé ; `analytics_reach_the_admin…` teste l'autre flux | file/reprise et autres événements : voir §6 Analytics |

Live item events keep the sender's JSON text. A new arrival receives the latest
state for each item in first-seen order, even if the room updated an earlier
item after adding another. The WebSocket test
`item_replay_preserves_first_seen_order_and_only_normalizes_the_saved_state`
checks both deliveries. The snapshot compacts ordinary JSON, keeps the last
value of duplicate fields and replaces overflowing numbers with null. Deeply
nested values and escaped lone surrogates can retain their original formatting.

Structured Tiled defaults use the browser's decimal and exponent thresholds.
Writing the default from a player tab leaves Redis untouched so the next map
refresh can supply a new default. Rust preserves exact JSON integers beyond
JavaScript's safe integer range.

For equal distances, the last eligible candidate wins. Both servers traverse
grid columns, then rows, then entries in insertion order. With players at
(180, 100) and (100, 100), a third player at (140, 100) joins the first
player's proximity chat. See `equidistant_players_join_the_same_proximity_chat_as_the_typescript_room`.
A differential run compared the ordered results of 5,000 circle queries in
TypeScript and Rust after insertions, moves and removals. Both used 64-pixel
cells and alternating radii of 48 and 64 pixels. Every result matched.

When a leader enters Do Not Disturb, followers stay connected without shifting the bubble
away from the remaining speakers. If everyone left in the bubble is following someone, the
center uses all members. A leader leaving or handing leadership to someone else triggers
a distance check for former followers. In `a_departing_leader_ends_distant_audio_for_both_remaining_clients`,
three WebSocket clients share a bubble. The two distant clients receive requests to leave
the same audio space after the leader disconnects, without moving again.

Both servers ignore duplicate follow confirmations. During a handoff the former
leader receives a cancellation for each follower they lose. The switching player
keeps the new leader even if a cancellation for the previous leader arrives late.
`a_late_follow_abort_cannot_undo_a_leader_switch` checks the message sequence over
three WebSocket connections. `back/tests/GameRoom.test.ts` covers switches within
and across groups, cancellation by either player, and leader departure. A pair
that still fits around its new center becomes visible again. A leader whose only
follower is silent cannot form a one-person bubble.

A manual follow request can reach a new player before the leader receives
the batched group update. Both servers send the leader a `FollowRequestSentMessage`
(field 43 of `ServerToClientMessage`) listing the recipients at dispatch.
An empty list ends the wait. A decline removes only that recipient, and later
arrivals do not inherit an invitation. Scripted requests still use automatic
confirmation without the extra message.

Regenerate TypeScript bindings with `npm run ts-proto` in `messages/` and build
the client and servers from the same protocol revision. During a rolling
upgrade the client starts with its local membership snapshot until it receives
the server list. A server without field 43 cannot correct a stale snapshot.

The shared client dismisses an unanswered follow request when either player
leaves the bubble. A confirmed follow survives a temporary loss of proximity.
`play/tests/front/Phaser/Game/FollowManager.test.ts` exercises both cases and
checks that the leader controls remain visible while another follower stays.

Playwright 1.65.0 ran all four cases in `tests/tests/scripting_follow.spec.ts`
on Chromium and Firefox with the compiled frontend, Linux Rust server,
API `3ccae7ca` and simulated media devices. The tests close the leader's tab,
move the invitee out of range, decline one of two invitations, cancel the
remaining request, then accept two invitations and stop one follower.
The script case checks movement and the follow and unfollow events.
The three-player case also passed twice in Chromium with
`PUSHER_BATCH_INTERVAL_MS=250` to delay group updates.

For meeting invitations, both servers charge a request only if the recipient has a tab in the room other than
the sending tab. The user list and direct chat offer invitations in the current room
and share the client's sending limit. The client counts attempts locally, so a departure
while an invitation is in flight can still count toward its limit.

Quota history survives reconnects while the room stays loaded. On a non-admin
request, both servers sweep expired sender histories at most once per ten
minutes. The requesting sender's rolling limit is checked on every request,
including between sweeps. Expiring the quota does not dismiss a visible invitation.

Each invitation gets a server-generated `invitationId` shared across the recipient's tabs.
The popup and desktop mini window return that ID. A response consumes the matching invitation
once, so a delayed click or close cannot dismiss a newer invitation from the same sender.
Clients that omit the optional field can still answer the current invitation by sender.
Those legacy responses cannot distinguish repeated requests from the same sender.

Both servers close the current invitation on each recipient tab when the
sending tab disconnects. Leaving the viewport or closing another tab of the
same account keeps the invitation open. Only clients receiving an invitation
without an ID still rely on the sender's visibility to dismiss it.

Both servers send the inviting tab's current position directly to the first tab
that accepts a tagged invitation. A stale acceptance, a decline or a disconnected
sender produces no automatic movement. An untagged invitation still uses the
client's separate position request. Ordinary position requests ignore unknown
actions and resolve a numeric tab ID only within the requested account.

The WebSocket test `accepting_an_invitation_moves_only_the_winning_tab_to_the_actual_sender`
uses two tabs per account. In a separate loopback check, two generated TypeScript
clients accepted concurrently and the Rust server sent one movement instruction
and one response. A jsdom check exercised the invitation markup from both layouts
with simulated dependencies. Replacing a request between mouse-down and click
removed the previous button without responding to the new request.

`repeated_invitations_share_one_id_across_tabs_and_accept_only_one_reply` checks duplicate
and stale replies over WebSockets. A separate loopback check used the generated TypeScript
bindings against the Rust binary with three clients, including an untagged legacy reply.
Deploy matched client, pusher and backend builds because the protocol hash changes.

On the client, concurrent calls to leave the same space share one operation.
After a rejoin, a delayed leave for the previous instance is ignored.
`SpaceRegistryLifecycle.test.ts` tests registration and teardown with a mock media space.

If a space closes before it can accept a command, leaving still succeeds. A state
query returns `Space closed` and clears the stale membership. The same session can
join again and retry. The two `closed_space_` tests simulate a dropped receiver
after the join answer.

A rejected join releases its space when that client has no other pending or accepted join.
When two joins wait for LiveKit credentials, only the surviving join sets the filter
and synchronized properties. The space tests cancel each attempt in turn and check
that the remaining member can raise a hand.

Cancelling a state query while a space awaits its first LiveKit credentials leaves the join intact
and skips the state change. Once processing starts, the command runs to completion.

Space file offers use the sender’s current name and character textures. A delayed WebRTC restart
does not reconnect a viewer who stopped watching a live stream. The regression tests are
`file_offers_use_the_senders_name_and_avatar` and `a_late_restart_cannot_resubscribe_a_viewer`.

## 4. Queries

Rust checks both client messages and query variants exhaustively at compile time.
Without an Admin, member search reports the missing backoffice and OAuth refresh returns the
same generic failure as an unsuccessful provider request. The error omits the submitted token.

When a Tiled map omits the optional `meetingName`, Rust uses the meeting ID as its
display name, as specified in the [map guide](../docs/map-building/tiled-editor/meeting-rooms.md).
The local `bbbMeeting` value still selects the moderator rule.
BigBlueButton can report failure with HTTP 200. Rust issues a join link only after a successful
HTTP response with a single XML `response/returncode` of `SUCCESS`. It rejects create responses
larger than 256 KiB. The meeting tests use a local provider. A room-specific BBB override
must supply its own URL and secret. An incomplete override returns a room configuration error
before any request reaches the provider.

Conference queries sent immediately after joining use the identity assigned by the
room. Remote Tiled moderator rules come from the map loaded for room variables.
An Admin refresh replaces the rules. Local maps are read directly so that storage
changes remain visible. WAM Jitsi overrides still take precedence.

The Jitsi token subject contains the XMPP host. The browser receives the original
endpoint including any scheme, port and path. An isolated Jitsi Prosody instance
with domain verification enabled admitted both participant and moderator tokens
for `meet.test` and `https://meet.test:8443/`. The token plugin rejected the same
tokens for a different room. This check used the official Linux amd64 image
`jitsi/prosody@sha256:854ce431820b7a3e507f4505b0f1eea90dcb75e93f1da544ee3c44b5ad985e69`
and exercised authentication and room admission only.

The Jitsi client keeps a deployment prefix in the script URL, iframe, clipboard
and new-tab target. On the compiled WorkAdventure client at `5a4731e5e` and Rust
server at `c02626b31`, Chromium entered the Jitsi area of
`maps/tests/CoWebsite/cowebsite_jitsiroom.json`. The official Jitsi Web script
created an iframe under `https://meet.test:8443/team/` with a Rust-issued JWT.
The clipboard and new-tab links matched the iframe origin and path without the
token. The browser intercepted the meeting document and the new-tab call.

Two additional Chromium contexts joined an isolated Jitsi conference with
Rust-issued tokens. With P2P disabled, both selected UDP candidate pairs through
Jitsi Videobridge. Over 2.5 seconds they received 116 and 117 audio packets
and decoded 50 video frames each. This check used synthetic devices in the
direct Jitsi UI. The web, Prosody, Jicofo and Videobridge image digest prefixes
were `2183593bbbe1`, `926c508c0d91`, `1f78fb0c0548` and `3460de3541a8`.

An independent embedded test used a synthetic parent page and the official
External API behind an isolated Nginx `/team/` mount. The Rust server at `c02626b31` issued both tokens through
room WebSockets. Both Chromium clients saw two participants and reported Alice
as moderator and Bob as participant through the API and the iframe SDK. In the
final run Alice decoded 51 frames and Bob decoded 50 in about 2.5 seconds.
Each received 112 audio packets through selected UDP candidate pairs on the
Videobridge. A startup resource abort and test map warnings did not prevent
either client from joining or exchanging media.

The Jitsi services determine whether moderator claims are enforced. In this
fixture Prosody used `ENABLE_AUTH=1`, `AUTH_TYPE=jwt`,
`JWT_ENABLE_DOMAIN_VERIFICATION=1` and `XMPP_MUC_MODULES=token_affiliation`.
With `ENABLE_AUTO_OWNER=false` on Jicofo, inheriting JWT authentication still
made both participants moderators. Setting `JICOFO_ENABLE_AUTH=0` only on
Jicofo left token authentication and role assignment with Prosody and produced
the expected roles. This was an isolated configuration test.

A nonempty `BBB_URL` must be an HTTP or HTTPS URL. The browser clears BBB presence
on failure, area exit or manual tab closure. A previous meeting cannot clear a
replacement's presence. The focused client tests are in
`play/tests/front/WebRtc/BBBFactory.test.ts` and `play/tests/front/Stores/CoWebsiteStore.test.ts`.

Four Chromium checks used the Rust server at `4ff99741f`, the compiled client at
`163cff639` and a local HTTP fixture that verified create and join checksums.
With local map reads enabled for the test, `maps/tests/BBB/bbb.json` and a copy
without `meetingName` both admitted a moderator. Adding `bbbMeetingAdminTag=speaker`
admitted the untagged visitor as an attendee. In each case closing the iframe
restored Online while the visitor stayed in the area and released a wake lock
granted after closure. A fourth map received HTTP 200 with a failed create
response. The browser stayed online and the fixture received no join request.

Two WebSocket clients also used the Rust server built at `c02626b31` with
BBB-Web 4.0.3 and Redis 7 on an isolated network. BBB-Web accepted both signed
create requests, returning SUCCESS and then SUCCESS with duplicateWarning.
The moderator and attendee join requests used their respective passwords.
Both returned HTTP 302 with distinct HTML5 sessions.

A second isolated run used Rust at `132314a80`, BBB 4.0.3 and LiveKit 1.13.11.
Two Chromium contexts opened the signed join paths and queries through the
fixture's HTTPS origin. The browsers followed redirects and retained their own
cookies. BBB marked both users authenticated and joined in the same meeting,
one as MODERATOR and one as VIEWER. Only the moderator saw Start recording.
Both users unmuted and shared synthetic webcams. Over four seconds, WebRTC
byte counters increased for incoming and outgoing audio and video in both
browsers. This checked the recording control's visibility only. The test
did not start a recording or exercise the WorkAdventure iframe end to end.

`play/tests/front/Stores/MyMediaStore.test.ts` covers overlapping external
meetings. Each mounted Jitsi or BBB component holds local capture paused
until its own cleanup runs. Repeated cleanup cannot release another meeting.

The embedded run used Rust at `2bfa1455a` and Play at `971947235`. Two
Chromium contexts signed in through Play and walked into the BBB area on
`maps/tests/BBB/bbb.json` and a copy with `bbbMeetingAdminTag=speaker`.
The two rooms shared a meeting. Both assigned local user ID 2 in the
regression test. Sending that number to BBB previously produced one external
ID for two participants. Rust now assigns an opaque UUID on first BBB use
and keeps it for the lifetime of the session. A separate WebSocket test
resumed the session with the last received nonce and confirmed the ID stayed
the same. A new session gets a new ID.

BBB reported one meeting, two distinct external IDs, a moderator and a viewer.
Only the moderator saw Start recording. The personal join link stayed out of
both Play tabs and each tab offered only the close button. Incoming and
outgoing audio and video bytes increased in both frames over four seconds
with synthetic devices. Both tabs closed and removed their iframes.

The cross-site fixture initially received HTTP 401 from BBB's REST API.
The provider set a Secure, HttpOnly cookie without SameSite. Configuring the
isolated HTTPS proxy to add `SameSite=None` to the provider cookie allowed
Chromium to join. This requires a provider deployment compatible with the
browser's cookie policy. The test did not cover browsers that block all
third-party cookies or a private Admin tenant.

The TypeScript backend preserves memberships and notification subscriptions when a
pusher registers twice. A failed initial write leaves no registration. A later write
failure on one connection does not interrupt delivery to other pushers.
`Space.test.ts` also checks duplicate joins and counts after resync and disconnect.
When a join times out in the pusher, the pusher removes the user from the back, so a retry
on the same connection is accepted. See `SpaceToBackForwarder.test.ts`. Rust has no
pusher-to-back round trip and does not need this.

Shared state uses the browser's UTF-16 limits for polls and questions. Sender names truncate at a
complete Unicode scalar. Both `SpaceStateManagers.test.ts` and `space.rs` cover an emoji
at the 256-unit limit for poll and question authors. Stroke widths must fit the schema
after conversion from protobuf to JSON.

| Query | État | Preuve | Écart / prochaine action |
|---|---|---|---|
| `joinSpaceQuery`, `leaveSpaceQuery`, `spaceStateQuery` (main levée, parole, sondages, Q&R, `setKind`) | `validé` | specs J2, `space.rs` | `startRecording`/`stopRecording` : J3c |
| `iceServersQuery` | `validé` (local), A18 `partiel` | J1 and `admin_queries::ice_servers_` exercise public Admin routing, membership, credentials, error handling and local fallback over WebSocket. | Verify TURN with SaaS. |
| `embeddableWebsiteQuery`, `roomsFromSameWorldQuery`, `mapStorageJwtQuery` | `validé` | J3a and `admin_queries` cover malformed URLs, local addresses, an internationalized subdomain matched against a Punycode allowlist, optional WAM URLs (A6) and a delayed token lookup (A2). | Verify the private file flow against SaaS. |
| `roomTagsQuery`, `searchTagsQuery`, `chatMembersQuery` | `partiel` : vide sans admin, comme LocalAdmin ; Admin (A8, A14, A12) | `admin_queries` tests WebSocket queries with a loopback Admin, including malformed responses | parcours SaaS |
| `getMemberQuery`, `searchMemberQuery`, `oauthRefreshTokenQuery` | Admin (A15, A13, A17) `partiel` | `admin_queries` covers member summaries, full and partial member cards, missing IDs and users and OAuth refresh with optional fields omitted or supplied. | parcours SaaS |
| `deleteRecordingQuery`, `getSignedUrlQuery`, `getRecordingThumbnailsQuery`, `getRecordingsQuery` | `validé` | `recording` and `s3_maps::recording_` | AWS SDK presigning, owner-relative keys, paginated lists and retryable deletion | — |
| `sendEventQuery` | `validé` | `scripting_events`, test de bots (salle entière émetteur compris, cibles seules), `pipelined_events_and_conference_queries_require_a_join_and_use_the_assigned_identity` | Events sent before joining fail. Events queued behind a join use the assigned player ID. |
| `jitsiJwtQuery`, `joinBBBMeetingQuery` | `partiel` | `tests/bots/meetings.rs` and `core/tests/wam.rs` | Active rooms use their last loaded settings through Admin outages. When moderator rules are unreadable, Rust warns the room and withholds map-based moderator rights, including on BBB. |
| `banIpPreviewQuery` | `partiel` | `an_admin_speaks_to_the_room_and_previews_a_ban_by_ip` and `recorded_bans_and_kick_fallbacks_match_admin_access_and_player_notifications` | A disconnected target returns `ipKnown: false`. A connected account with conflicting or unavailable addresses returns a query error so the client disables IP selection without reporting a disconnect. Preview and submission each check the current sessions. Only an exact world URL or a child path participates. An empty or unparseable world URL selects no rooms. `world_user_queries_stop_at_host_and_path_boundaries` checks sibling hostnames, ports and paths. Rust checks local rooms and all configured moderation peers, filtering replies from older backends. See the replica configuration below. Confirm world URLs with the SaaS Admin. |

### Local TURN renewal

Two Chromium contexts running Play at `45d84642e` entered the same proximity
conversation through the Rust server at `2bfa1455a` and Coturn 4.18.0.
The isolated test forced relay candidates and used a three-second renewal
interval. Both clients selected relay candidates on both ends. Audio and
video byte counts increased in both directions over four seconds. After one
player walked away and returned, both clients used new TURN usernames and
passed the same media checks again. This used the local credential provider.

`IceServersManager.test.ts` covers replacing a room during its initial lookup,
aborting an old scene and receiving a late success or failure after cleanup.
Only the current scene can schedule another renewal.

### IP moderation across replicas

Standalone servers query local rooms. A room waiting for its initial map cannot
have admitted any players, so it does not participate. A ready room that fails
to respond invalidates the whole result.

The moderation RPC has a separate listener. The Room API listener never serves
`RoomManager.getWorldUsers`, even with a valid moderation credential. The RPC
uses plaintext HTTP/2 and carries credentials and player addresses. Keep it on
a trusted private network with encrypted transport between hosts.

- For a manually configured group, set the same dedicated `SERVER_MODERATION_TOKEN`
  on every instance. Use printable ASCII without whitespace. The listener uses
  `ROOM_API_BIND_HOST` and `SERVER_MODERATION_PORT` (default 50053). List every
  **other** instance's direct address in `SERVER_MODERATION_PEERS`, for example
  `play-1:50053,play-2:50053` on play-0. A load balancer cannot guarantee
  coverage. Update the roster before admitting players on another instance.
- For Kubernetes, see [Helm discovery](../contrib/helm/README.md#rust-moderation-discovery).
  The chart supplies `SERVER_MODERATION_SERVICE`, `SERVER_MODERATION_POD_IP` and
  `SERVER_MODERATION_REPLICAS` instead of the static peer list. The listener binds
  to the pod address. Each lookup resolves the headless service, deduplicates
  addresses in the pod's primary IP family and checks for the caller's own IP.
  IP moderation and targeted writes require the expected membership count.

Both preview and submission independently collect replies in parallel within a
single one-second deadline. An inbound request reads only that server's rooms, so peers
do not recursively query one another. An incomplete reply set prevents preview
and limits a submitted ban to the account. Browser previews receive names and
flags only. The shared protobuf schema comes from `messages/protos/services.proto`.
Room ownership is opt-in. With `SERVER_ROOM_ROUTING_TOKEN` and
`SERVER_ROOM_ROUTING_POD`, the WebSocket gateway hashes the exact decoded
`roomId` used by the room actor. The first eight SHA-256 bytes, interpreted
as an unsigned big-endian integer modulo the fixed replica count, select
the StatefulSet ordinal. Pod IP changes preserve the assignment.

A remote join resolves only the owner's pod record. Before passing the
browser protocol token, the gateway verifies a fresh HMAC challenge on the
same private connection for the service, workload, ordinal and group size.
The owner checks the routing credential and assignment before accepting
the upgrade. Frames flow in both directions without translation. The owner
retains the nonce history and enforces the normal session budgets. There
is no fallback to another actor on DNS, credential or transport failure.
See `../contrib/helm/README.md` for deployment limits and rollback.

A separate `SERVER_MODERATION_BAN_TOKEN` enables `RoomManager.ban` on the private
listener. It must differ from the lookup credential. Without room routing, the originating server
forwards the final decision once per peer. In-game actions target the sender's
exact room, even when the ban covers an IP. Admin socket bans target distinct
authorized room IDs in the requested world. Each receiving server checks only
its existing rooms. It never calls Admin or forwards the RPC again. A failed
Admin write still leads to a kick, while an unreachable peer can miss the
eviction. Peer delivery has a shared one-second deadline and up to 16 calls
in flight per peer.

### Admin WebSockets across room owners

With room routing enabled, the gateway validates every requested room
against the signed list before opening a watch. It sends only the selected
room IDs through one authenticated `AdminReplica.Watch` stream per owner.
Each owner checks its assignment before dispatching the batch. Listening
again refreshes the snapshot using the same listener. Closing the socket
releases idle watches. A missing room or lost owner closes the socket
with 1011. An overflowing queue closes it with 1013. Reconnect and request
a fresh snapshot after either failure.

A routed ban uses the current JWT's authorized rooms in the requested
world, independently of the watched rooms. Remote calls use the separate
ban credential, with up to 16 concurrent calls per owner and a ten-second
deadline per group. The gateway waits for independent deliveries before
reporting incomplete delivery with an error and close code 1011.
Successful deliveries are not rolled back. The socket does not persist
a new ban in Admin.

### Shared spaces across replicas

With room routing enabled, the same ordinal selection runs independently on
the full space key, formed by the world, a dot and the local space name.
The private `SpaceReplica` protocol in `crates/proto/private/spaces.proto`
carries one ordered bidirectional stream per remote participation. The
room retains control of the browser session and its replay buffer. Only
the space owner applies state changes and coordinates media. The gateway
relays replies and batched events to the original session. Subsequent
joins for the same session and space wait until the owner acknowledges
departure or the preceding stream ends. The old stream can still deliver
outstanding recording replies for up to 60 seconds after leave begins.

A participant relayed from another replica has the same frame, byte and shared memory
allowances as a queue on this replica: 4096 frames, 2 MiB, and refusal by the shared
budget only when it lags by more than 64 KiB. The routing tests cover 300 attendees
appearing and disappearing for one remote speaker.

The private listener requires the routing credential. Debug closure and
LiveKit completion callbacks use the same space key. The owner checks
the original signature over the raw callback body, including after the
last participant leaves. A debug dump lists local rooms, with memberships
from all space owners. Missing replies mark the snapshot incomplete.

The streams do not migrate after owner failure. The gateway requests
another join with `SpaceDestroyedMessage` on unexpected stream loss.
LiveKit, analytics and pending recording callbacks depend on the lifetime
of the owning process. Mixed versions of this private protocol are untested.

Run `server-rust/tools/check-replica-media.sh` from the repository root on
a Linux Docker host with the workspace npm dependencies installed. It uses
`server-rust/target/debug/workadventure-server` by default. Pass an absolute
path to a different Linux binary as the first argument.

Two clients connect to the dedicated WebSocket port on the replica opposite
their room owner and join the same space. Each owner's local dump must show
exactly its assigned room, the matching participant and the shared space.
Each Chromium context publishes a synthetic camera and microphone using
the invitation from its own WebSocket. The check requires increasing inbound
audio bytes, video bytes and decoded frames for the opposite space user.
The isolated Docker network exercises DNS discovery and LiveKit delivery.
Kubernetes ingress and the WorkAdventure UI need separate checks.

### Announcements across replicas

Set a distinct `SERVER_ANNOUNCEMENT_TOKEN` on all peers to enable
`sendAdminMessageToRoom` and `sendWorldFullWarningToRoom`. Without this
credential delivery stays local. With room routing on, `POST /message` then
returns 503 for a room owned by another replica. The private listener uses the read
credential for `getRooms`. For local WAM catalogs, the sender requests
only ready room IDs with `wa-room-ids-only: 1`. This skips occupancy queries
so a busy actor remains eligible. Each replica receives the original message
and join link for its matching URLs. Explicit targets bypass room discovery.

Both servers deliver `POST /message` once per distinct room ID in a request.
A later request can send the same text again. In-game broadcasts resolve relative
Admin room URLs before removing duplicates. The replica and busy mailbox cases
are covered by `admin_queries` and `admin_refresh`. The TypeScript tests are
`AdminController.test.ts` and `SocketManagerPlayGlobalMessage.test.ts`.

HTTP `POST /message` returns 503 on a peer failure or timeout. Some rooms
may already have received the message. In-game delivery logs peer failures.
Neither path retries. The one-second peer deadline includes discovery.
Inactive rooms accept delivery as a no-op. These operations share the
private network and membership requirements described above.

### Administrative events and room counts across replicas

The private read credential enables room snapshots. `GET /rooms` sums sessions
for each exact URL because Rust can host one URL on several replicas. The
TypeScript split backend assumes one owner per URL. Discovery and requests
share one second. A remote server allows 750 ms for occupancy replies to leave
time for transport. A missing reply omits only that room or peer. Counts
during failures can therefore understate occupancy.

For counts and global events, a DNS answer with fewer pods than expected
still permits delivery to the available peers. Missing self or extra pods
invalidate discovery for every operation. A partial roster never authorizes
an IP decision.

Set a distinct `SERVER_ADMIN_EVENT_TOKEN` on every replica for these writes.
The origin validates the HTTP request and calls each peer once. Receiving
servers deliver locally without creating rooms or forwarding the request.

With room routing on and no relay credential, `POST /room/refresh` returns 503 and
`POST /external-module/event` returns 500 for a room owned by another replica, even
if nobody is in it. Global events keep HTTP 200 with a warning in the logs. See
`admin_commands_without_a_relay_credential_fail_when_another_replica_owns_the_room`.

| HTTP request | Private RoomManager method | Delivery and failure behavior |
|---|---|---|
| `POST /global/event` | `dispatchGlobalEvent` | Ready rooms receive the script event with no sender. HTTP 200 on partial delivery, with a warning in the logs. |
| `POST /room/refresh` | `sendRefreshRoomPrompt` | Reload the exact room on each replica. A rejected relay returns HTTP 503. |
| `POST /external-module/event` | `dispatchExternalModuleMessage` | Deliver the JSON value to every matching recipient tab in the exact room. A rejected relay returns HTTP 500 with a sanitized JSON cause. |

Both pushers reject empty room, recipient and module IDs with HTTP 400 before
routing. `play/tests/pusher/AdminController.test.ts` round-trips external payloads
through the TypeScript Protobuf codec. The Rust replica tests exercise delivery
over WebSockets. These tests use synthetic Admin requests.

A targeted HTTP timeout returns 503. Enqueued messages may already be visible.
The relay does not retry or roll back. The global and external event tests in
`tests/bots/admin_refresh.rs` cover absent and null values, nested JSON, other
tabs, unrelated rooms and credential rejection.

### Editor metadata and custom entity ownership

Metadata edits preserve an opaque vendor array or scalar. Explicit nonempty
tags require an object, so an incompatible request fails without changing
the map or its command cursor. Missing or null vendor data can receive a new
tags object. Unknown fields survive PATCH, including extension fields that
the TypeScript parser would strip before a second request.

Custom entity uploads can retry an identical entry from the same owner with
the same image bytes. A conflicting ID or image basename is rejected before
replacing either file. The editor publishes images before indexing them and
removes them after deleting the last reference in the collection. Shared
disk writers use the same root lock as map writes. S3 creates images and new
collections with If-None-Match and changes existing collections with If-Match.
On a confirmed collection write conflict, the uploader rereads the index
and verifies the staged image before retrying insertion up to three times.
Conflicting IDs still fail. An interrupted or rejected S3 publication can
leave an unlisted image. Reconcile it with the current collection before
removing it.

The opt-in test
`shared_bucket_rejects_stale_maps_and_preserves_concurrent_entity_uploads`
runs on RustFS 1.1.0 via `./tools/check-services.sh`. Two independent storage
clients use one request permit each. The test checks a stale save after two
successful replacements, concurrent insertions, an identical retry and
create-only image writes. The same test passed on a disposable MinIO server.
The deterministic S3 fixture separately forces both uploaders to observe
a missing collection. These checks do not exercise AWS-hosted S3.

### Map changes on shared storage

A distinct `SERVER_MAP_CHANGE_TOKEN` enables the private
`wa.replica.v1.MapReplica/Invalidate` service. The protocol in
`crates/proto/private/replica.proto` carries decoded, tenant-qualified physical
keys. Exact batches cover ZIP publications, individual file writes and removed
files. Copy and move operations use path prefixes with directory boundaries.
The receiver checks the credential and domain layout, invalidates cached maps
and queues the change for room actors. A pending editor save checks its own
base version because a delayed notice may refer to the version it already
loaded. The receiver does not repeat the webhook.

With the relay enabled, disk writers take an exclusive advisory lock on
`.wa-upload-lock` in the storage root. Editor saves compare the current file
with the digest of the loaded bytes under that lock. Root ZIP replacement
and root deletion retain the lock file. Every writer must use the same file
and a filesystem that propagates locks and replacements across hosts. Drain
writers when switching between directory locks and file locks.

S3 PATCH requests always require an ETag and use If-Match. On HTTP 409,
reload the map and reapply the intended change. Coordinated S3 editors also
use If-Match and retain the ETag returned by each successful save. If the
latest editor save fails, local rooms receive a refresh request. An edit echo
can precede persistence. There is no automatic merge between editors.

With the map relay enabled, an editor previews which attachments a command
would remove. Cleanup checks their observed file digests or S3 ETags after
the WAM save. A changed or unverified attachment stays in storage. Disk
writers take the shared file lock during cleanup, copy and undo.
The S3 backend must enforce `If-Match` on DELETE and `If-None-Match: *`
on PUT. Undo cannot overwrite a newly occupied path. These checks compare
content versions and cannot distinguish identical reuploads with the same
validator.

The relay covers HTTP changes and successful WAM editor saves. After a save,
peer rooms reload the latest file without replaying commands or refreshing
the author. Each editor can have one notification in flight and one queued.
Further saves share the queued notification, so peer latency does not block
the next save. A rejected save triggers no peer notification.

The sender waits up to one second for peer notifications. A receiver can
queue 16 notices behind the one being processed. Accepted notices run in
order even after a caller times out. Before disconnecting users for a peer
deletion, the receiver checks each active map in storage. A recreated map
gets a refresh instead. If the check fails, the receiver also requests a
refresh. A full queue rejects further notices. Delivery failures log a
warning and may leave a cache stale. Route live editor sessions for a
physical map to one writer. The queue is in memory and S3 operations
spanning multiple keys are not atomic.

## 5. Room API (gRPC, `ROOM_API_PORT`, `ROOM_API_SECRET_KEY` ou admin)

| RPC | État | Écart / prochaine action |
|---|---|---|
| `readVariable`, `listenVariable`, `saveVariable`, `broadcastEvent`, `listenToEvent` | `validé` (local) | Chromium `room-api.spec.ts` 5/5 with the generated TypeScript client. A loopback Admin covers A25 HTTP status, schema and URL encoding. Targeted events bypass listeners. A slow stream drains its 64 updates before reporting `RESOURCE_EXHAUSTED`. Variable calls and `listenToEvent` return `UNKNOWN` until the room's map details and WAM load, and a refused call retries the lookup (`variables_are_refused_until_the_admin_can_describe_the_room`, `variables_are_refused_until_the_stored_wam_can_be_read`). `broadcastEvent` still succeeds in that state. Both players and Room API writes retry after a map update. With no players, a successful save keeps the room available for `CLIENT_DISCONNECTION_RETENTION_MS` (default 30 seconds, zero disables retention). Verified by `standalone_save_survives_the_rpc_and_releases_the_idle_room` and a standalone TypeScript client without Redis. |

With room routing enabled, all five methods use the same owner as
`/ws/room`. The gateway checks the public key and room before discovery.
Each remote call verifies the owner on its own HTTP/2 connection and
sends the protobuf payload, remaining deadline and private routing
credential. The owner rejects calls for another ordinal. Neither layer
retries a failed write. Dropping the public listener drops the upstream
stream directly. The gateway allows one second for connection setup and
up to 30 seconds for a unary result or the start of a stream, subject to
a shorter caller deadline. Open streams have no replay.

A25 and the map validator use separate authorization caches in production.
Room API grants are scoped to the encoded room URL and API key. Only a valid
success response with HTTP 200 or 203 and explicit `Cache-Control: max-age`
allows reuse. The cache subtracts `Age`, caps reuse at five minutes and never
serves stale grants. Unlike the Axios default, a missing lifetime requires a
fresh check. Use `no-store` for immediate revocation.
`room_api_reuses_only_explicit_production_grants_for_the_same_room_and_key`
covers Admin outages, isolation, private responses, zero lifetime, malformed
verdicts and denials.

Once a save enters the room mailbox, cancelling the RPC only drops its reply.
The write keeps the same actor alive until it is applied or refused, even across
a declaration reload. Opening or closing a subscription does not cut short the
retention period of a saved value. The Redis test
`cancelled_room_api_calls_still_persist_queued_writes_in_order_after_a_map_reload`
drops both reply channels and disconnects the last player with retention disabled.

The room releases its API hold when a joining session accepts the initial snapshot.
A cancelled join or a full outgoing queue leaves the original deadline intact.
The room also keeps the active tab and its area occupancy until the replacement
queues its snapshot. A rejected attempt emits no presence events and claims no
user ID. `a_rejected_reconnection_keeps_the_active_tab` exercises a failed
replacement followed by a successful retry.
`only_a_completed_join_takes_over_a_room_api_save` covers both failures and checks
that a successful join followed by departure still releases the room.

With `PUBLIC_MAP_STORAGE_URL` configured and no Admin, the Room API reads the
stored Tiled map for a direct `/~/maps/Office%20A.tmj` room. The browser still
redirects to the matching WAM. `direct_tmj_rooms_use_stored_variable_declarations`
checks the default score and the gRPC rejection of undeclared writes, with
shared storage and with a separate directory per storage host.

A JavaScript client using grpc-js 1.14.4 against the Rust server verified that saving
a structured value returned by `readVariable` five times produces no notification.
Changing it once produces one update. Object key order and equivalent numeric forms
do not count as changes. An undeclared variable fails with `UNKNOWN`, matching the
grpc-js handling of a plain application error. A missing room reply remains `INTERNAL`.

A missing `saveVariable.value` or a protobuf Value without a kind clears the variable.
Explicit JSON null, false and the empty string remain values. Inside objects,
undefined fields disappear, while arrays keep their positions as null.
`grpc_saves_distinguish_empty_values_from_explicit_null` checks reads and notifications
against the same request bytes decoded by ts-proto 2.11.8.
On the TypeScript backend, `RoomManager.test.ts` checks the storage round trip for
deletion, null and the empty string. `GameRoom.test.ts` checks that a listener receives
one deletion and the next update. It also checks that a reordered object keeps its
original stored JSON while a reordered array triggers an update, alongside Rust's
`reading_and_saving_a_structured_variable_does_not_echo_an_update`.

The TypeScript back and Room API proxy keep streamed protobuf values encoded while
they cross Node streams, where a JavaScript null would signal EOF.
`play/tests/room-api/VariableStream.test.ts` sends false, null, deletion, an empty
string and an object through two loopback gRPC servers and checks graceful completion.
The JavaScript Room API SDK also received all five updates in a separate remote run.

Variable and event subscriptions forward gRPC failures and finish on normal EOF.
The TypeScript proxy pauses a source while the subscriber's write buffer is full.
Cancellation during authentication or room lookup prevents a late subscription.
On the back, cleanup belongs to the original room instance, even if the same URL
has already been reopened. Deleting the map ends both streams. In Rust,
`deleting_a_map_drains_and_closes_only_its_room_api_subscriptions` checks that
queued updates arrive before EOF and deleting a different map leaves streams open.

Public events reach WebSocket clients after `RoomConnectedMessage`, including while
they load the map. Targeted events require a joined player ID. The WebSocket regression
test covers both player and Room API broadcasts across the join boundary.

`GRPC_MAX_MESSAGE_SIZE` defaults to 20 MiB. The browser receives the same byte limit
that the Rust Room API applies to incoming and outgoing protobuf messages. Rust applies
it directly to the public service because it has no internal pusher-to-back gRPC hop.
The codec tests exercise a request exactly at the limit, rejection before event delivery
and a variable response that exceeds the limit.

With a local key, an absolute `FRONT_URL` restricts rooms to the same origin
and the configured path or its descendants. The comparison uses normalized URLs,
including default ports, and respects path segment boundaries. A path-only prefix
such as `/team` accepts room paths under that prefix. An empty setting or `/` keeps
the existing unrestricted room scope. `local_event_dispatch_respects_the_front_origin_and_path`
checks delivery and rejection. With an Admin, A25 decides which rooms the key can access.

An Admin HTTP 403 denies Room API event dispatch even when the response body is empty.
Rust returns gRPC `PERMISSION_DENIED` in both cases. TypeScript treats an empty body as
`INTERNAL`. The loopback test checks the gRPC error and the room mailbox.
The authorization client decodes JSON string errors, including escaped quotes.
Plain text and the message field of a JSON object also reach the gRPC caller.

## 6. Intégrations SaaS

The page and installation manifest forward the same `Accept-Language` value to A2, defaulting
to English. Both responses vary by language when an Admin provides branding.

A single nonempty `access_key` (A31) uses `AUTOLOGIN_URL` (HTTP, HTTPS or a path starting with `/`).
Only an omitted setting falls back to the public `ADMIN_URL` plus `/workadventure/login`.
An explicitly empty setting or no available destination returns 400. Repeated keys render the
ordinary page. Chromium checked both destinations with an encoded key, a language, an
entry parameter and a fragment. The return URL excludes the key. The browser test
intercepted the destination before leaving the test environment.

Authentication query validation returns HTTP 400 with every error in schema order
before issuing cookies. For each scalar field, the comparison against the
`AuthenticateController.ts` schemas at `4db52edbb` tried omission, one value and
two values. The Rust HTTP responses matched all 2,389 invalid combinations
(`/login-screen` 2,123, `/matrix-callback` 23, `/logout` 235, `/profile-callback` 8).
`authentication_routes_report_all_invalid_fields_before_contacting_the_provider`
also checks the UTF-16 length limit for `login_hint`. The comparison excludes the
list-valued `providerScopes`. Rust continues to accept one scope, as sent by the
browser when a provider needs only one.

A local logout skips provider discovery unless a token needs revocation or
RP-initiated logout is enabled. If the provider refuses the access token revocation,
Rust still attempts to revoke the refresh token and redirects the browser. Each
failed request reports its token type and HTTP status when available. The report
omits token values, endpoint URLs and response bodies.

A loopback check with `openid-client` 5.7.1 accepted HTTP 200 for discovery, refresh,
userinfo and revocation and rejected 201, 202, 204, 400 and 502. Rust checks for 200
before using provider data, including key sets. The Rust regression test
`only_http_200_supplies_openid_metadata_tokens_and_claims` verifies that a 502
with well-formed metadata leaves the discovery cache empty and a later 200 succeeds.
The logout test covers revocations returning 200, 202, 401 and 502.

Provider keys that the server cannot use are skipped, and every key matching the token is
tried. See `unusable_provider_keys_do_not_block_a_login_signed_with_a_supported_key`.

In `openid_failures_report_the_stage_without_the_sign_in_session`, an incomplete token
response and a rejected identity token produce distinct Sentry messages. Both preserve
the browser's HTTP 500 response. An expired session returns HTTP 400 without a report.
The test uses the production router, a loopback provider and a local Sentry receiver.

For OpenID, an empty `matrix_url` in userinfo skips Matrix SSO. A missing or null claim
inherits `MATRIX_PUBLIC_URI`. The loopback provider test covers all three and a tenant override.

HTTP messages, capacity warnings and in-world announcements queue independently per room.
Rust gives targeted Admin requests (`/message`, `/room/refresh` and
`/external-module/event`) one second to queue commands across all active targets.
Inactive rooms require no delivery. A timeout returns HTTP 503 and cancels
pending sends. Other rooms may already have accepted the command, so retrying
the entire list can duplicate a message. This deadline is a Rust extension.
`targeted_admin_requests_expire_without_delivering_late_to_full_rooms` checks
expiry and recovery. The bot tests
`targeted_announcements_reach_ready_rooms_before_a_busy_target_recovers` and
`world_announcements_reach_the_hall_while_the_lobby_is_busy` verify both deliveries.

The sender receives a WebSocket error when an announcement lacks admin rights
or the world lookup fails. Rust resolves the full A6 list before dispatch, so
an invalid URL after a valid one prevents delivery to both rooms. The error
omits provider details.

Local world announcements (A6 fallback) match active rooms by origin and decoded WAM key.
The TypeScript pusher queries the same live room registry as `GET /rooms` with a one-second
deadline per back. A failed back does not prevent delivery to responsive backs. External
Admin lists continue to select the target URLs directly. A loopback check with two gRPC
servers verified the HTTP room counts and one announcement per active alias.
`world_announcements_reach_other_local_map_storage_rooms` and
`SocketManagerPlayGlobalMessage.test.ts` cover literal and percent-encoded parentheses,
distinguish plus from space, and exclude a second origin and double-encoded names.

Admin records in room lists, member searches, OAuth refreshes, ICE servers
and LiveKit settings must be JSON objects. Positional arrays are rejected
even when Serde could map their values to the fields in declaration order.
Validation errors omit the rejected values. A24 accepts an omitted
`autoRecording` flag but rejects explicit null. The WebRTC threshold accepts
either, as verified by `livekit_recording_flag_may_be_absent_but_not_null`.

Member lookups (A15) and Matrix updates (A16) encode the member ID as one URL segment.
The Admin receives the original ID, including literal percent sequences, slashes and
email aliases containing `#`. Empty IDs and standalone dot segments are rejected.
A failed A16 update emits a top-level WebSocket error with the HTTP status. Transport
errors omit the destination URL. The connection remains available for subsequent queries.

At startup the server retries A1 if a known capability has a non-string version. Unknown keys
are ignored. For both `/me` and WebSocket joins, an invalid A3 success body yields
`ROOM_ACCESS_VALIDATION`. HTTP and transport failures yield `ROOM_ACCESS_ERROR`.

Room access (A3) uses the generated application defaults for both `/me` and WebSocket joins.
An omitted flag becomes false. A null application list stays null in the profile and yields no
applications on join. The schema accepts omitted optional application strings and rejects nulls.

Ordinary analytics events need a client ID of 1 to 255 UTF-16 units. Invalid IDs are
discarded before they can evict queued events. The server still hashes long generated IDs.

Video sample IDs (A22) use the user UUID, stream ID and sequence number, including zero. Only
legacy samples without a sequence use the timestamp. IDs over 255 UTF-16 units keep the Rust
hash fallback. The server owns the connection interval and ignores client attempts to close it.
A backward clock adjustment cannot produce a negative duration.

| Domaine | Contrat | État | Écart | Prochaine action |
|---|---|---|---|---|
| Admin distante (`ADMIN_API_URL`, `ADMIN_API_TOKEN`, `ADMIN_URL`) | les 31 appels de `dev/contracts/admin-api.md` (A1-A31) et les appels entrants | `partiel` | HTTP and WebSocket fixtures exercise map selection (A2), room access (A3), profile saves (A9–A11), member queries, the Admin socket, analytics, announcements and ban previews. The Laravel rehearsal remains outstanding. | parcours SaaS (`dev/saas`, branche à part) |
| White label | domaine → monde via l'admin ; vérification du `playUri` (A21, sinon hôte de `PUSHER_URL`) ; méta-balises, palettes et manifest par domaine ; map-storage par domaine (`USE_DOMAIN_NAME_IN_PATH`, `X-Map-Storage-Host` > `X-Forwarded-Host` > `Host`) ; IP cliente de `X-Forwarded-For` | `partiel` (defaults et preview local validés) | `workadventure_brand_defaults_are_exact`, `map_preview_properties_override_only_title_and_description`, manifest complet ; `each_tenant_has_its_own_maps…` ; `partial_admin_metatags_share_defaults_across_map_page_and_manifest` checks partial Admin responses on a loopback server. Brand palettes accept three, four, six and eight hex digits. Alpha is validated and omitted from HSL as in Chroma. Two Nginx hops verified map isolation and manifest URLs with local Admin. The HTTP test `shared_room_paths_keep_each_domains_brand_and_logout_destination` checks titles, manifest colors, relative start URLs and logout redirects on two HTTPS authorities, including a non-default port. A third domain receives 403 without a redirect. The deployed Admin remains unverified. | parcours SaaS sur deux domaines |
| LiveKit (`LIVEKIT_HOST`, `LIVEKIT_API_KEY`, `LIVEKIT_API_SECRET`, `MAX_USERS_FOR_WEBRTC`, `LIVEKIT_SWITCH_ON_CPU_LIMITATION`) | bascule WebRTC → LiveKit au-delà du seuil (immédiate), retour après 20 s (relancé à chaque changement), finalisation 5 s ; room name hashed above 250 UTF-16 code units or 256 UTF-8 bytes ; jeton (identité spaceUserId, métadonnées) ; invitations, `switchMessage`, `finalizeSwitchMessage`, `livekitDisconnectMessage` ; salle ouverte avec le premier publieur, fermée avec le dernier | `validé` | livekit 5/5, screensharing (reprise après coupure LiveKit), map_editor_livekit ; tests de scénario `a_fifth_user_moves…`, `a_recording_or_a_slow_computer…`, `a_livekit_room_opens…` | A24 tested with a loopback Admin in `spaces` ; écart : la salle de l'ancienne stratégie est supprimée à la finalisation (le back la laisse au délai de LiveKit) | parcours SaaS |
| Enregistrement (`LIVEKIT_RECORDING_S3_*`) | `startRecording`/`stopRecording` (`canRecord`), egress composite vers S3, webhook signé, état `recording` du space, `recordingUnexpectedlyStoppedMessage`, liste/vignettes/URL signées/suppression, événement `/api/recordings/events` | `partiel` | `recording` 6/6 ; tests `a_recording_moves_to_livekit…`, `a_recording_cannot_start…` | A23 tested after space teardown with a signed fixture and a loopback Admin. Orphaned credentials expire after one hour in memory. | parcours SaaS |
| Matrix (`MATRIX_*`) | session admin (jeton en Redis, verrou, renouvellement sur 401 / `M_UNKNOWN_TOKEN`, limite de débit levée), salles des zones, invitations, modérateurs, hooks `resourceUrl` de map-storage (`modifyServerData` dans l'écho), SSO | `validé` | specs Matrix ci-dessus | Setup honors `retry_after_ms`, then numeric `Retry-After` seconds, then linear backoff. A loopback Synapse test verifies the ten-attempt limit. Redis token invalidation uses atomic compare-and-delete. | — |
| Jitsi / BBB | Tenant settings, signed tokens and role-specific join links | `partiel` | WebSocket clients, Jitsi Prosody admission, BBB moderator and viewer controls, bidirectional browser audio and video over Jitsi Videobridge and BBB LiveKit | Embedded BBB verified with local maps. Private tenant configuration remains unverified. |
| Analytics admin (A22) | file bornée, lots, reprises, 422 découpé événement par événement, vidage à l'arrêt (`DRAIN_TIMEOUT_MS`) ; événements du front (catalogue de 185 noms, source vérifiée), intervalles (`timed_event.open/close`, `user.connected/disconnected`), `media.video_quality.sample`, réunions (`meeting.participation.ended`, `meeting.ended`) | `partiel` (contrat du batch vidéo validé) | `analytics_reach_the_admin…`, `a_bubble_opens_with_two…`, `a_megaphone_counts_speakers…` ; `video_quality_analytics_reaches_admin_with_full_batch_and_deterministic_ids` vérifie l'enveloppe complète et les IDs ; client property rules generated from the shared catalog, pending live SaaS verification ; independent backend and pusher queues verified by `meeting_batches_drain_independently_of_the_pusher_capability`. Only the pusher requires the v1 capability. The backend uses `back:<host>` and its own limits. Both drains wait for in-flight requests under one shutdown deadline | parcours SaaS |
| Réglage et taille de capture des vidéos envoyées (`qualitySetting`, `captureWidth`/`captureHeight` sur `media.video_quality.sample`, sortie seulement ; taille au-delà de 65535 écartée ; réglage inconnu écarté) ; `media.codec.probed` (catalogue régénéré) | front `3cad972f14` (#6944), `58b75bb60f` (#6946) ; AnalyticsEventsQueue.ts | porté | `video_sample` : test `a_senders_setup_is_reported_only_on_its_outbound_samples` (analytics.rs) ; catalogue régénéré depuis `AnalyticsEventCatalog.ts` (`analytics-catalog.json`, 185 noms) | — | — |
| Télémétrie (`OBSERVABILITY_*`), PostHog, Sentry et cible OTLP | panics ; réponses HTTP 5xx capturées par statut ; rapport détaillé via `ApiError` ; sanitisation, déduplication, transports, flush 20/10 s et résolution OTLP | `partiel` | `http_errors_and_unhandled_panics_reach_telemetry_without_changing_responses` vérifie réponses typed et 5xx brutes sans modifier statut/corps, ainsi que sinks, déduplication et flush. `admin_failures_reach_sentry_without_credentials_or_tenant_details` exercises the production router. Invalid tokens, failed catalog requests and invalid catalog schemas have distinct reports. Missing credentials stay silent. Hostname challenges distinguish interrupted requests, upstream HTTP status and invalid responses without reporting the hostname, challenge path or response body. The client still receives HTTP 526. Other untyped 5xx responses retain the generic fallback. Sentry utilise l'enveloppe directe `reqwest` ; OTLP exporte activement les logs par HTTP vers la cible configurée, avec clé Bearer facultative | propager les erreurs sources dans `ApiError` quand les handlers seront migrés |

## 7. Persistance

| Donnée | Contrat TS | État | Écart | Prochaine action |
|---|---|---|---|---|
| Fichiers de carte et WAM | disque (`STORAGE_DIRECTORY`) ou S3 | `partiel` | disque `validé` ; S3 tested with the HTTP fixture and an isolated SeaweedFS 4.59 server ; écriture versionnée (une sauvegarde en retard n'écrase ni une plus récente ni un changement HTTP : test `a_save_that_finishes_late_never_overwrites…`) | Tester le fournisseur S3 de production dans un bucket isolé. |
| Variables de room `persist` | Redis HGETALL, HSET and HDEL | `validé` (isolated Redis) | The client observed a write while Redis was unavailable. The test verified the actual Redis field and both new server IDs. A separate bot test recovers failed initial reads without replacing newer writes or exposing restricted values. | Verify operational behavior with the deployed Redis configuration. |
| Variables de joueur | Redis `pr_<uuid>_\|@\|_<roomUrl>`, `pw_<uuid>_\|@\|_<worldUrl>` | `partiel` | `pr_` and `pw_` verified against Redis 7.0.15. `world_variables` covers Admin group resolution, room overrides, refreshes, isolation and local origin sharing with Redis and a loopback Admin. | parcours SaaS |
| Variables de zone | mémoire | `validé` | — | — |
| Bans | admin | `partiel` | `recorded_bans_and_kick_fallbacks_match_admin_access_and_player_notifications` checks A7 responses and subsequent access against a loopback Admin. | Verify A3 and A7 with SaaS. |
| Sessions, reprise | mémoire (`CLIENT_DISCONNECTION_RETENTION_MS`) | `validé` | `reconnect.spec`, `webrtc_reconnection.spec`, `invalid_frames_close_only_the_transport_and_keep_space_membership` | Malformed protobuf and missing envelopes close the transport with 1003. Reconnecting within retention preserves the user, space membership and queued messages. |

### Pipelined room and space joins

When a client sends both requests together, the session waits for the room to assign its user
ID and queue the initial snapshot before it processes the space join. The space answer carries
that same ID. A rejected snapshot retains the ID for cleanup. The movement tests also
verify that a client can resume the same session after two invalid frames.

If the room stops, the server ends the session even after the join or during transport
retention. A resume then receives close code 1008. A fresh connection can replace the
closed mailbox while old senders still exist. See
`losing_the_room_after_join_invalidates_a_retained_session`.

### Variable updates during a room session

Clients may queue room and area writes immediately after a join. Earlier writes
are ignored. A Tiled default property without a value leaves the variable unset.
An explicit JSON null reaches joining players and Room API readers as null.
A map reload sends changed defaults and deletions to existing players
and Room API subscribers. Players losing read access receive an empty value.
Players gaining read access receive the current value. A permission-only change
does not notify the Room API. The tests cover both explicit refreshes and
reloads triggered by a refused write.

The exploration list counts an area or entity once when a description has
`searchable: true`. Other property types cannot contribute to the counts or
trigger a search notification with an extra `searchable` field. See
`map_listing_counts_only_searchable_descriptions_after_put` and
`search_notifications_follow_description_counts_only`.

WAM edits recalculate area capacity for stationary occupants. Numeric limits
such as `1.0` and `1.5` use the same entry and exit thresholds as the TypeScript
manager. Removing a limit drops its full flag from subsequent join snapshots.
Deleting an area or replacing its lock clears the old lock from join snapshots
and tells connected clients when it unlocks. Undoing a deletion restores the
geometry without reviving the old lock. Unrelated edits preserve an active lock.

Guests resolve room overrides before replaying public world variables from
browser storage. Changes to persistence, visibility, scope or TTL reach the server
even when the JSON value stays equal. Only effective value changes notify other
iframes. A guest script that optimistically sets a hidden world value or deletes
a room override receives the effective value directly. Other guest tabs apply
incoming persisted updates to their own room and world values before notifying
scripts. When another tab removes a room override, each guest tab republishes
its own public world value without persistence. Before revealing a persisted
fallback, the tab reads the current value, visibility and expiry from shared
browser storage. Hidden writes can change all three without a WebSocket message.
If only the author has a temporary room override, a persisted world write
still reaches other tabs. A saved room value underneath that temporary override
keeps the write hidden. `guest_world_updates_reach_siblings_without_replacing_a_tab_local_room_value`
checks what the sibling, a connected observer and a later arrival receive.
A transient world override stays local to its tab. Private, deleted and expired
fallbacks send only a clear operation. The jsdom tests check emitted messages. The WebSocket test
`guest_tabs_restore_their_own_public_world_values_after_a_shared_room_deletion`
checks live observers and later join snapshots.

For authenticated players, the room actor queues each persisted write to Redis
once, in the same order it processes live updates. Each tab in that room keeps
its own transient overrides. A room value takes precedence over a world value,
even when private. Removing it reveals the latest world value. When that value
is public, observers receive it with WORLD scope, no TTL and persistence disabled.
The server sends private corrections directly to the owner's session. The Redis-backed
`world_variables` tests check both tabs, live observers, late arrivals and the
stored fields after a write in one tab and a deletion in another.

The TypeScript backend and Rust server update each player hash and its deadline
in one Redis script. A permanent field keeps the hash alive across writes from
other sessions. Deleting it restores the latest remaining deadline in milliseconds.
Cleanup deletes an expired field only if its stored value still matches the read.
The TypeScript repository tests passed on isolated Redis 6.2.24 and 7.4.12. Run
`WA_TEST_REDIS_PORT=<port> npm test -- --run tests/RedisPlayersVariablesRepository.test.ts`
from `back/` with a disposable Redis on loopback. All 15 Rust `world_variables`
tests passed with an isolated Redis 7 instance. `PlayerVariableTabs.test.ts` covers the TypeScript
owner and observer updates, and `ZoneFanOutEncoding.test.ts` checks that cleared
variables stay out of later join snapshots.

When a peer closes its WebSocket, the writer flushes the queued acknowledgement
on the original transport with a bounded timeout. The three TypeScript clients in
the invitation check each observed a clean close with code 1000 and the original
reason. The Rust regression is `peer_close_is_acknowledged_with_the_original_code_and_reason`.

A resume can pass the initial lookup just as the session writer stops. Rust
sends close code 1008 to both queued upgrades and those arriving after shutdown.
`a_resume_racing_writer_shutdown_always_receives_a_policy_close` checks both
cases over WebSockets.

Frames expire at the retention deadline. Both servers reject a resume with code 1008
if the client reports a future nonce or needs an expired frame, even if the entire
history has expired. A client that already received everything can still resume.
When the TypeScript pusher loses an unsent frame under backpressure, it closes
the session with 4000 before sending later frames. The browser stops transport
retries for both codes. See `resume::tests::evicts_by_age`,
`PusherRoomSocketController.test.ts` and `WorkAdventureWebSocket.test.ts`.

Client actions are numbered consecutively from one. The browser flushes actions
queued during the first handshake and replays retained actions after a drop.
Both servers ignore duplicates and close the session with 4000 if a later action
arrives without its predecessor. Only the active transport can advance the
sequence. See `a_gap_in_the_clients_replay_requires_a_fresh_session` and
`replacement_releases_a_blocked_reader_without_losing_the_replayed_message`.

When the session writer ends, its readers stop even if a peer stays idle or the inbox is full.
This also covers readers started after the writer timed out. The writer handles both retention
expiry and socket replacement. A successful resume cancels the old deadline. A failed replay
leaves it in place. The previous reader stops on replacement, including while waiting for inbox
capacity. A client nonce advances only when its message can enter the inbox. A queued replacement
takes priority over the next direct frame. Each session uses its own `SOCKET_IDLE_TIMER` in seconds.
WebSocket pings run at half the idle timeout, capped at 25 seconds. Zero disables idle
expiry and keeps the 25-second ping interval. Disconnect retention still applies when the socket closes.

A frame or ping write gets another ten seconds whenever the socket accepted bytes during
the last ten seconds and no resume or close is waiting. A stalled write drops the transport
and starts `CLIENT_DISCONNECTION_RETENTION_MS`. A resume can wait until the end of the current
window. See `a_slow_client_that_keeps_reading_receives_a_large_frame_on_the_same_socket`
and `a_slow_transport_is_dropped_only_once_it_stops_advancing`.

### Admin socket limits

A connection shares a queue across all watched rooms. The queue allows 1,000 messages and defaults to 1 MiB. Set `PUSHER_ADMIN_WS_MAX_BACKPRESSURE_BYTES` to change the byte limit. One frame can go straight to the writer. Rust counts queued payloads in UTF-8 bytes. Blocked writes and full room mailboxes time out after 10 seconds. Reconnect and request a fresh snapshot after a 1011 or 1013 close.

### Forwarded origins

For an absolute HTTP(S) `FRONT_URL`, both servers check the browser origin's
scheme and port when predicting whether a site can open in an iframe. Ten
`frame-ancestors` cases in `EmbeddableHeaders.test.ts` and
`frame_ancestors_checks_the_front_scheme_and_port` matched Chromium 158 with
intercepted page responses. They cover default and custom ports, wildcard
ports and subdomains, and HTTP to HTTPS upgrades. For an empty or relative
`FRONT_URL`, both servers resolve the front against the session's room URL.
This assumes the room and browser share an origin, which may differ after
a cross-origin navigation.

Every policy declaring `frame-ancestors` must allow the front. Both servers
compare `'self'` and `X-Frame-Options: SAMEORIGIN` against the final page
after redirects. Six additional Chromium checks covered matching and different
ports, concurrent policies and the precedence of CSP over X-Frame-Options.
`SocketManagerEmbeds.test.ts` follows a real redirect between loopback listeners.

The upload endpoint uses the first forwarded protocol, host and path prefix.
When the proxy omits the prefix, upload discovery and map change notifications
use the configured `PATH_PREFIX`. A forwarded `/` explicitly selects the root.
It preserves the external port, strips trailing prefix slashes and honors
`DIRECT_UPLOAD_URL` before proxy headers. `X-Map-Storage-Host` identifies a target
world for authenticated writes and does not change the advertised upload address.
The Rust Admin fixture checks that PUT, PATCH, copy, move, delete and ZIP webhooks
carry that world and its explicit port even when the upload proxy has another host.
Without that override, Admin validation and write webhooks use the first
`X-Forwarded-Host` value including its port. A plain `Host` header contributes
only the hostname. The map listing still uses the hostname for its initial update.
TypeScript tests check the cache domain and room refresh URL for direct PUT, PATCH
and ZIP requests. Notification paths encode literal map names and omit upload queries.

A Linux check sent requests through two Nginx 1.22.1 proxy hops with a forwarded
HTTPS scheme. Two hosts on port 8443 stored distinct WAMs at the same path.
Each returned its own file, map index, upload URL and relative manifest start
path. A third host received 404. This check used local Admin and HTTP on loopback.

The TypeScript server also passed discovery, ZIP upload, room notification URL
and map listing checks through two loopback HTTP proxies forwarding HTTPS on
port 8443. This test used local disk, a real map cache and stubbed authentication
and room delivery. A separate signed-token test covered linked private files.

With local Admin, `USE_DOMAIN_NAME_IN_PATH=true` and no `PUBLIC_MAP_STORAGE_URL`,
a room matching the configured `PLAY_URL` origin uses that origin for map
links. The HTTP response and room picker preserve the port. The storage key
uses only the hostname and relative file path. Changing the scheme, port or
host cannot select a tenant through this fallback. See
`same_origin_storage_uses_only_the_configured_play_tenant`.

With `USE_DOMAIN_NAME_IN_PATH`, both servers use the lowercase hostname without
the port for storage. The TypeScript cache serializes updates to the same file
even when callers use different ports. Before upgrading, check for old directories
or object prefixes containing uppercase hosts, explicit ports or proxy lists.
Existing files are not moved automatically. Resolve conflicting names and confirm
world ownership before migrating data to the canonical folder.

### Analytics events and delivery

The generated catalog includes field rules for 172 client events and seven
client-opened intervals. Invalid properties are rejected before queueing or
allocating a handle. Extra fields pass through. The generator rejects unsupported
field types and checks so that catalog changes require an explicit mapping.

An idle connection emits `user.connected` when the room assigns its user ID.
Broadcast participation includes active speakers and subscribed listeners.
Unsubscribing ends a listener's participation while the speaker can stay on air.

During shutdown both queues send pending batches immediately and wait for
sessions and spaces to close their intervals within the shared deadline.
A loopback Admin test truncates a successful HTTP response and checks that the
retry preserves the whole batch, including event IDs and `sentAt`. Live SaaS
acceptance remains unverified.

### Admin map lookups

The room server requests JSON from A2 without a player or locale. Browser map
requests forward the user's language, defaulting to English. The map storage token
query also uses the English default. A malformed successful response and a JSON
object outside the schema produce `MAP_VALIDATION`. HTTP failures produce
`ROOM_ACCESS_ERROR`. The local Admin integration tests cover both error bodies.

### Connection lifetime and shutdown

After token renewal, a transport can only resume the same user in the same room.
Both servers close the attempted replacement with code 1008 on a room mismatch.
The original session remains available for replay. See
`a_renewed_token_resumes_its_own_users_connection` and `PusherRoomSocketController.test.ts`.

A fresh connection that reuses a connection ID owns future resumes. A displaced
transport stays usable until disconnect. Once disconnected it releases the session
without waiting for the retention timer, even if displacement came after detach.

When a session ends, it queues leave commands concurrently for the room and all
spaces, including pending joins. Cleanup waits for all open queues. See
`disconnect_queues_all_space_leaves_before_any_busy_space_recovers`.

On shutdown, readiness and new WebSocket upgrades return 503 while reachable.
All listeners stop accepting connections together. Outstanding HTTP requests share
the drain deadline with map writes, recording, analytics, telemetry and Redis.
The server waits for pending WAM revisions, accepted HTTP mutations and their map
update webhooks even after the client disconnects. Idle room handles do not hold
the drain open. Work still pending at `DRAIN_TIMEOUT_MS` can be interrupted.

Room API listeners (`listenVariable`, `listenToEvent`) and the private `watch` and `participate`
streams end with gRPC `UNAVAILABLE` when shutdown starts, so an idle stream does not hold the
drain. Clients must subscribe again. Users connected through another replica lose the spaces
hosted by this owner at the start of the drain. See `idle_grpc_streams_end_when_the_server_stops`.

On Unix, `sigterm_drains_pending_wam_writes` launches the server binary against a
loopback S3 fixture. It holds the first PUT until SIGTERM stops the listener, then
verifies that the second acknowledged edit and both areas reached the bucket before
exit. `accepted_relocations_finish_and_notify_after_the_client_disconnects` checks
the write and webhook separately with a dropped request.

### Redis persistence

The Redis client receives the host and password as separate settings. IPv6 addresses and
password characters such as `/`, `%` and `#` retain their literal meaning. On graceful
shutdown the server waits for Redis to acknowledge queued room and player writes within
the shared `DRAIN_TIMEOUT_MS` budget. Writes still pending at the deadline may be lost.
If Redis reports `WRONGTYPE`, the worker keeps the failed write queued and continues with
the remaining fields. The affected key needs to be repaired before its writes can succeed.

From `server-rust`, run `./tools/check-services.sh` on a Docker host. The script starts disposable
Redis, LiveKit, RustFS and Synapse services on random loopback ports and supplies synthetic AWS credentials to
the opt-in tests.
The Admin contract test is not part of this script. It needs the answers generated by `admin-contract.ts`
and runs in its own CI step.

A hash read includes local writes queued before or during the Redis request, even if
the writer drains before the reader resumes. The server releases the per-read changes
on completion or cancellation. This guarantee is local to one server process. See
`a_suspended_hash_read_observes_writes_acknowledged_before_it_resumes`.

For authenticated player joins, both the room and world reads stay registered until
the room actor accepts the join, including time queued behind a map reload. A private
room override written in that interval hides a public world value from observers.
Deleting the override reveals the latest world value. Cancelling the join releases
both registrations. The Redis test
`queued_player_join_uses_changes_acknowledged_after_both_hash_reads` checks the owner
and observer snapshots after the writer has drained.

A raw empty room variable deletes the Redis field. The JSON string `""` remains a stored value.
Room API reads and subscriptions return an empty protobuf Value for deletion, an explicit
NullValue for JSON `null` and `DATA_LOSS` for malformed JSON. A client must resubscribe
after a gRPC stream error.

Run `npx playwright test variables.spec.ts --workers=1 --project=chromium` from `tests/` only on a
dedicated Compose stack with the workflow's `OVERRIDE_DOCKER_COMPOSE` settings. The storage test
stops and restarts Traefik and Redis and recreates the server twice. The map test writes a unique
map in `maps/tests/Variables/Cache` and checks the previous and new clients against that same URL.

From `server-rust`, run `WA_TEST_REDIS_PORT=<port> cargo test --locked -p wa-server --lib real_redis_reloads_room_and_player_hashes_and_clears_stale_expiry -- --ignored` against an isolated Redis on loopback. This test uses separate writer and reader connections, verifies deletion and checks that permanent player data loses the previous hash TTL even when both saves are queued together.

For WebSocket coverage, run `WA_TEST_REDIS_PORT=<port> cargo test --locked -p wa-server --test bots -- variables:: world_variables:: --include-ignored` with the same isolated server.

Room defaults follow the last declaration of each name, including its visibility and any omission
of a previous default. Writing an integral Tiled float through the Room API leaves an equal value unchanged.
A non-boolean `persist` or non-string `readableBy` or `writableBy` rejects the declarations.
An initial failure skips Redis restoration. A failed refresh keeps the last valid permissions
and values. Joining clients receive a map warning.

A refresh keeps transient values only when the resolved map and the declaration are unchanged.
Rust also preserves them when a refused write triggers a reload of the same map. A changed
permission or a new map resets them. Pending Room API reads, writes and joins use the same
queue during a variable reload. A cancelled refresh releases waiting requests.
If a player sends an event after a queued write, the room acknowledges the event
and queues its delivery behind the write. The event keeps the original sender ID
even if that player leaves. Other players can still broadcast during the reload.
See `stale_map_reload_does_not_flush_retries_before_refresh_completes`.

A logged-in player joins only after both configured player hashes have loaded. An unreadable room
override could otherwise reveal a public world value. Both scopes use the same expiry cutoff after
the reads. Cleanup removes an expired field only if its encoded value still matches the snapshot.
`back/tests/PlayerVariables.test.ts` advances the clock between hash reads to verify
that a value expiring during login cannot reach the initial player snapshot.
`PLAYER_VARIABLES_MAX_TTL` accepts fractional seconds at millisecond precision for both scopes.
A negative or omitted limit leaves the requested TTL unchanged. The Redis test
`fractional_ttl_caps_both_scopes_on_a_fresh_login` verifies expiry across logins.
The isolated Redis tests exercise a failed read of either hash, recovery and mixed deadlines.
When an authenticated tab removes a room override, each sibling checks the same
world expiry before restoring the fallback. This includes the configured TTL cap.
`deleting_a_room_override_never_republishes_an_expired_world_value` verifies both
owner tabs, an observer already in the room and a later arrival.
The TypeScript backend keeps the same absolute deadline on sibling tabs
and on Redis reload. `PlayerVariableTabs.test.ts` exercises both directions
of the override. `RedisPlayersVariablesRepository.test.ts` checks expiration
after a reload and exchanged variables with the Rust server on Redis 7.

If a same-map refresh cannot read Redis, unchanged persisted declarations retain their last
known values. Recovery applies newer saved values and resets deleted fields to the map
default or to undefined. A changed declaration does not inherit a provisional value.

Local storage rooms (`/~/`) share player world variables within the same play origin
(scheme, host and effective port), matching browser storage for the local `default` group.
External rooms (`/_/`) remain room-scoped even when their map URL contains `/~/`.
Existing room hashes contain no scope marker. Their fields remain room overrides until
deleted or expired and are never copied into the world hash.

The TypeScript backend uses the same origin key for local WAMs. A cross-runtime check
with an isolated Redis 7 verified a private Rust WebSocket write (`:0:7`), a TypeScript
`GameRoom.join` on a sibling map that loaded it and saved a public update (`:1:8`),
and a fresh Rust WebSocket login that received the updated value. The TypeScript check
used a fixture WAM and the real player variable repository.

The Rust CI job checks player variables before Matrix moderation. To reproduce
the player check, install the backend dependencies, generate the TypeScript
protobuf bindings and run `./tools/check-services.sh --mixed-players` from
`server-rust/`. This starts only a disposable Redis and pairs TypeScript
`PlayerVariables` with an authenticated Rust WebSocket. The TypeScript session
loads a room before Rust adds a permanent field. Its subsequent write with a
fractional TTL must leave that field intact. After the room override is deleted,
a fresh Rust server reads the updated world value and writes a private receipt
that a fresh TypeScript session reads back. The paired tests passed on Redis
6.2.24 and 7.4.12. This checks storage across reconnects. It does not check
live notifications between separate server processes.

Guests in grouped rooms use the same visibility rules as signed-in players without loading
stored player data. A room value overrides a world value, including when only the world
value is public. A world write after the room override expires updates connected tabs
and observers in one step. The previous world value must never appear between the
expired override and the new value. In ungrouped rooms both scopes still share the room value.

During an incomplete Redis snapshot, the first authorized write to a persisted field takes precedence
even when it equals the provisional map default. The recovery test also opens the room on a fresh server
and checks the restored values. In the same room, a persisted player update refreshes every tab of the
player. Existing observers receive a removal when a public variable becomes private. New observers see
only the current public values. Other public fields in the same update still reach observers.

Player storage requires Redis permission to run `EVAL`. Each player write uses a script to update the field and its hash deadline atomically. Permanent writes clear the deadline. Expiring writes and deletions inspect the remaining hash values so an older session cannot expire data from a newer one. These operations scale with the number of fields in the player hash.

### Editor reconnects and property hooks

Map metadata edits, entity updates and changes to the number of searchable areas or
entities notify the configured map webhook after the new WAM is readable. Coalesced saves
retain the pending notification. A failed WAM write cannot publish it. TypeScript also
recomputes both counts when rebuilding the cache from WAM files without metadata.
See `searchable_edits_notify_the_map_list_after_the_counts_are_readable` and the
searchable map listing tests in `map-storage/src/tests/MapDeletionLock.test.ts`.

Rooms and link previews resolve Tiled references against the stored WAM. Same-origin paths
stay within the tenant, decode each segment once and ignore query strings and fragments.
External HTTP(S) maps keep the query string and use the same network policy as standalone maps.
They never select a different tenant's storage directory. Private networks require
`STORE_VARIABLES_FOR_LOCAL_MAPS`. The 50 MiB limit applies while streaming, even without
a content length. Admin metatags take precedence over the Tiled preview. ZIP-generated WAMs and local room picker
links encode physical names such as `Café + #1%20.tmj` so the browser opens the original file.
The public map list and room picker skip symbolic links beneath the disk
mount, private tenant paths, staging files and names that cannot round-trip
through a URL. A nested directory named `office/private` stays public.
Disk listings also skip files and directories with consecutive dots because disk reads
reject those paths. The S3 backend preserves literal consecutive dots in object names.
Tileset validation and asset reads accept both literal and URL-encoded consecutive
dots in S3 filenames. See `s3_maps.rs` and `map_edits.rs`.
Both servers list rooms in depth-first directory order on disk and S3.
They compare path components by UTF-8 bytes, so `office/main.wam` precedes
`office.wam`. TypeScript applies this order when reading the cache, including
older caches and incremental updates. The exit editor uses the first room as
the default destination for a new exit. Existing exits keep their destination.
The TypeScript pusher sends the public storage authority as `X-Forwarded-Host`
when requesting the list through the internal map service. This selects the
same tenant as public file reads. Without a public storage URL, only a room
on the configured pusher origin can supply that origin for the header.
A relative internal path resolves against the configured origin. Without an
internal URL, a configured public storage URL serves the list directly.

The room picker marks one current room. It prefers the exact URL, then
matches same-origin local WAM paths by decoding each segment once. A query
or fragment does not hide the selection. Encoded slashes and double-encoded
punctuation cannot select a different file. See `MapList.test.ts`.

The exit editor prefers an exact room URL. If a saved local exit uses a raw file name,
it also checks the encoded path to select the destination and load its start areas.
Opening the editor preserves the stored URL. See `ExitPropertyEditor.test.ts`.
A local storage alias such as `/~/lobby.json` or `/~/lobby` supports room discovery and
editor commands. Noncanonical names require a valid WAM after migration on every load.
Reads are capped at 50 MiB. A raw plus in an alias denotes a space, while `%2B` denotes
a literal plus. The `.wam` route preserves both forms as a plus. External rooms, private
storage paths and Tiled maps cannot use the local alias editor. Admin and domain-scoped
rooms without a WAM URL never fall back to an unscoped file.

`local_wam_aliases_validate_contents_and_keep_editor_permissions` verifies persisted
renames, deletion notifications, invalid content and denied writes.
`local_wam_aliases_keep_the_configured_tenant_and_validate_the_original_path` covers
tenant selection, mount prefixes and malformed paths. HTTP PATCH and map listings
still select `.wam` files. Deletion tracks additional aliases while their validated
revisions remain registered in the running server.

A localized personal desk label is discarded on release. Each overlapping area independently
checks its first write restriction and its first personal owner. Changing the effective rights
by reordering duplicate properties is refused during a claim.

Personal area claims compare stored and submitted properties with the same defaults as JSON Patch.
An older desk can be claimed when the editor supplies missing LiveKit options or empty tag lists.
For visitors without edit rights, a claim or release updates the owner and optional
area name while retaining the original property order and legacy fields omitted
by the editor. Dropping a configured tag list or changing a legacy value fails.
The WebSocket test `a_visitor_claims_a_legacy_desk_and_peers_receive_the_stored_properties`
checks the owner and lock metadata on the sender, another tab and disk.
Numeric properties compare by value, so a browser sending `5000` for a stored tooltip duration
of `5000.0` can claim the desk. Changing the duration, an option or a write tag still fails. Update commands keep the first
singleton property before calling resource hooks. Adding a copied document or sound to an existing
area or entity gives it a separate file. The live map receives the rewritten link. Redo
keeps the original source so it can request a new copy after undo deletes the previous one.

Rust reuses an identical destination and rejects a conflicting copy without overwriting it.
If the edit or save fails, Rust checks saved and pending maps before removing a newly
created copy. A later upload through the same server cancels that cleanup even if the
bytes match. A content check also protects files changed outside the server.
See `failed_attachment_copies_leave_originals_and_existing_destinations_alone` and
`a_rejected_copy_preserves_replacements_and_already_existing_files`.

Both servers record the exact WAM paths removed by a file, directory or root DELETE. If a later
removal fails, the request reports the error and still notifies the rooms for completed
removals. TypeScript uses the confirmed keys from the S3 batch response. Rust invalidates
an attempted file after an ambiguous S3 write without announcing its deletion. Untouched
siblings keep their revisions. The TypeScript editor returns a conflict for deletion while
a command or autosave is pending and retries failed saves on the next 15-second interval.

Cleanup uses area properties from the versions actually removed. For Matrix room IDs,
the server checks surviving WAMs in the same tenant and queued editor snapshots to avoid
removing rooms still used by copies. This can require reading every WAM in the tenant
under the Rust storage write lock or the TypeScript tenant deletion lock. Both servers
skip Matrix cleanup for the batch if they cannot read a surviving WAM or parse its JSON.
They release the lock before notifying rooms and running up to ten cleanup requests
concurrently. HTTP 204 waits for all attempts, including failed calls. Dropping the
HTTP response does not cancel an accepted deletion.

Before running attachment or resource hooks, TypeScript validates the incoming
property list as a batch. Rust checks permissions and previews edits that can run
hooks against a copy of the WAM. Both implementations skip file copies for
duplicate entity IDs. Rust validates the resulting map again after hooks run.
See `an_invalid_area_edit_neither_calls_its_resource_url_nor_copies_files`,
`a_copied_area_gets_its_own_uploaded_file` and the invalid property batch tests
in `map-storage/src/tests/MapStorageServer.test.ts`.

Both servers defer document and sound removal until the WAM save succeeds.
Deleting a custom prefab collects attachments from every removed instance on that map.
Before deleting a file, both servers check areas and entities in saved and pending
maps in the same tenant, including old copies that still link to the original file.
A replacement upload cancels a pending removal of the same path. If a surviving
map cannot be read, both servers keep the file. The TypeScript tests in
`map-storage/src/tests/MapDeletionLock.test.ts` exercise autosave retries,
unreadable maps, shared links, in-memory references and replacement uploads.
In Rust, `http_replacements_survive_delayed_attachment_cleanup` publishes a
pending removal, then replaces attachments through authenticated PUT, copy and
ZIP requests. After the delayed save all three replacements remain readable,
while the unrelated removal still takes effect. Disk and S3 archive publication
track changed attachment paths alongside WAMs.

When the last reference is removed, Rust keeps up to 64 deleted uploads totaling
32 MiB per storage instance in memory. After an undo is saved, only the deleting
session can restore the bytes in the same WAM generation. A later upload takes
precedence. Oversized or evicted uploads and files from a previous session or
server process cannot be recovered this way. See
`the_editor_files_of_a_world_stay_in_its_folder` and
`undo_restores_an_entity_sound_after_s3_deletion`.

The editor also checks references when an area or its Matrix property is removed.
It defers the Matrix DELETE until the updated WAM has been written. Rust carries
pending removals across coalesced revisions and discards uncommitted removals
on rollback. If the only remaining reference is in a queued edit, Rust rechecks
the committed removal when that edit succeeds or rolls back. The shutdown
drain includes that check. TypeScript keeps removals through autosave retries. An undo before the write or a
remaining reference in a loaded copy preserves the room. Storage locks coordinate
writers in one process. They cannot exclude a new reference created by another
process between the scan and the external hook.

Multipart map uploads reject duplicate file or directory fields before replacing any files.
The HTTP test checks that both the root and the requested subdirectory survive an ambiguous upload.

Custom entity uploads and edits validate collision grids before writing assets or broadcasting
commands. When another map has already removed a shared prefab, only an editor may remove the
remaining instances. The two-map test in `tests/bots/map_edits.rs` also checks guest refusal.

A reconnect replays the commands after the client's last known edit, including asset uploads that
leave the WAM unchanged. Authorized updates to an already deleted area or entity still
reach connected editors and enter replay history. They leave the saved command ID intact
and trigger neither a replica refresh nor an Admin webhook.
The queue expires commands after 30 seconds, including in idle rooms.
Evicting a parsed WAM after the last editor disconnects preserves this replay window.
The storage index reclaims expired idle queues on its next sweep. The reconnect test
in `tests/bots/map_edits.rs` opens 1,025 unrelated map slots before requesting the missing edit.
Room URLs that resolve to the same tenant and file share replay history even while a save is pending.
Their local room locks stay independent. File replacement and rollback of the latest failed save clear
the file’s replay history, so clients cannot receive commands from a discarded revision.

The editor sends a new ID for each undo and redo, including retries. This lets a
reconnecting client replay another author's edits even when redo is the latest edit.

Older clients can reuse an earlier command ID. A cursor matching the newest command is treated as
current, as in TypeScript. Otherwise replay starts after the first retained match so that
a second author's commands between undo and redo are included. The ID alone cannot
distinguish two occurrences when the newest command is itself a redo.

A failed WAM save advances the file generation on rollback, so an old room snapshot cannot
overwrite another room's retry with the same revision number. A later queued edit may still
save both changes. Rejecting that queued edit releases the pending revision and permits PATCH.

Changing a resource URL while keeping the property ID starts a new resource with a POST
that omits the old server data. Rust rejects a failed replacement or a response that changes
the property ID, type or URL. An empty successful response acknowledges the submitted
property. Replacing a saved Matrix room also requires a room ID in the response.

If a hook confirms creation with HTTP 201 and the returned property matches the submitted
ID, type and URL, Rust tracks the resource until the map is saved. A rejected edit or failed
save triggers a reference check before cleanup. A 200 response alone does not establish that
the resource is new. See `edit_whose_generation_changes_during_async_io_is_refused_and_reloaded`
and `a_failed_edit_releases_only_new_resources_without_surviving_references`.

The editor waits until the WAM save includes the removal. For both editor saves and
map deletions, Rust checks saved and pending maps in the tenant before sending DELETE.
It identifies shared Matrix rooms by room ID and other resources by URL and property ID.
See `changing_an_external_endpoint_keeps_the_saved_resource_on_failure` and
`changing_a_matrix_endpoint_creates_a_new_room_before_releasing_the_saved_one`.

The editor checks duplicate area IDs before creating external resources. Local Matrix hooks
have the same 15-second timeout as HTTP hooks. A timed-out copy discards the original chat ID.
Resource hooks can update a property only when the returned ID matches the original. Authenticated
PATCH and DELETE requests for an area without a Matrix room ID succeed without contacting Synapse.

Concurrent callers share a Matrix admin setup attempt, including failures. The next request
can retry. Setup stops on a rejected password. For temporary login failures, Synapse's
`retry_after_ms` takes precedence over the HTTP `Retry-After` delay in seconds.

Area folder creation requires a 404 from the alias lookup. On a 400 or 409 during
creation, both servers look up the alias again and require a room ID before continuing.
Area deletion removes joined, invited and knocking members, skips departed
and banned accounts, and keeps the admin until all removals succeed. A Matrix client
limits concurrent removals to ten across deletions.

`synapse_keeps_the_other_tab_until_its_last_area_exit` runs two WebSocket tabs
against Synapse 1.140.0. Closing the moderator's area leaves the account joined
for the second tab and restores its prior power level. Disconnecting the last tab
removes the account. The test also deletes a room while disconnect cleanup runs.
Both servers serialize membership and power changes per room within one process.
After an ambiguous promotion (a lost response, HTTP 408 or a server error), both
servers retain the previous power level. Restoration rereads the room state and
only replaces level 50. A different level set by an administrator is preserved.

Without Redis, both servers track tabs and pending work in memory. A process
restart loses this state. When the last moderator leaves, the server restores
the previous power level. When the last tab leaves, it also removes the account.
Failed operations retry independently after one second, doubling the delay up to
30 seconds. A successful removal is never repeated just because restoration
failed. A new visit supersedes the old removal and must restore any pending
power level before admission.

Both modes check membership after a failed removal and accept `leave` or `ban`
as confirmation. The Rust test `a_failed_final_departure_is_retried_without_another_visit`
and the Play tests in `SocketManagerChatAreas.test.ts` cover recovery without
re-entry. In a separate run of `synapse_keeps_the_other_tab_until_its_last_area_exit`,
a proxy returned HTTP 503 for the first removal. Rust retried and Synapse
confirmed the departure.

Rust and TypeScript replicas using the same Redis database and Matrix domain share
visits and pending restores under `wa:matrix:v1:{<domain>}`. A room lock lasts
30 seconds and renews every 10 seconds. Each visit renews every 20 seconds
and expires after 90 seconds on the Redis clock. Workers check for expired
visits and pending cleanup every three seconds, including after a server
restart if Redis retained the state. Admission requires Redis when configured.
Redis data loss or an outage longer than the visit lifetime can disrupt active
visits. Avoid splitting the same room across shared and process-local servers.

Both servers record a departure before inviting the first tab and add the visit once Synapse
accepts. If the server stops in between, another replica withdraws the invitation after the
room lock expires. An invitation whose answer is lost is also withdrawn, with or without
Redis.

Both servers accept a Matrix room ID only if it is `!` and an opaque part, at most 255 bytes
in total, without control characters or URL delimiters. They send it as one encoded path
segment. IDs without a server name (room version 12) are valid.

Intentional differences from the TypeScript servers:

- Both servers open an area chat room only when an area of the session's current map holds that room
  and the user may enter the area by its tags or map edit rights. While a map edit is waiting
  for a hook or file copy, an entry can be refused and needs another visit to the area.
- Both servers refuse the configured Matrix server account as a player account.
- Only the resource hook (`/roomArea` or a whitelisted resource URL) assigns the Matrix room of
  an area. An edit that submits another room ID gets the stored server data back, or none, and
  the echo updates the editor's copy. A chat property without a `resourceUrl` loses its room ID
  when it is deleted and then restored with undo.

Before entry, rename or deletion, both servers verify the stored room ID against the
current `m.space.child` event in the areas space. The configured service account must
have published the link and its `via` list must include the configured domain. This also
applies to older WAM files and HTTP imports. If the homeserver cannot return the full
event, the operation fails. This checks registration within the deployment. It does
not bind a managed room to a particular map.

The replicated Synapse tests exercise three tabs on two Rust servers and
simulate a lost heartbeat by expiring fixture visits in Redis.
After installing the play dependencies and generating the protobuf bindings, run
`./tools/check-services.sh --mixed-matrix` from `server-rust/`. CI uses a separate
disposable Synapse instance for this run to avoid exhausting the login rate limit.
The script compiles the Rust bot before starting the two peers, shares their Redis
channel and service ports, and checks both exit statuses.
The TypeScript chat service and Rust WebSocket bots take turns promoting and
restoring Alice, checking actual membership and power levels on Synapse.

The browser
delegates the final leave to the server and ignores delayed invitations after
leaving the area.

The Rust bot test uses a Synapse fixture for refusal, re-entry and partial deletion.
A separate HTTP check against Synapse 1.140.0 confirmed that inviting a joined user
returns 403 and that removing the player followed by the admin clears both joined-room lists.

### Map authentication

Enable `ENABLE_DIGEST_AUTHENTICATION` with `AUTHENTICATION_USER` and `AUTHENTICATION_PASSWORD`. The legacy `AUTHENTICATION_STRATEGY=Digest` also works. Basic, Bearer and Digest can coexist. Scheme names are case-insensitive. Credentials remain case-sensitive. Each enabled scheme requires its own credentials or, for Bearer, a validator URL.

A truncated validator response neither authorizes the request nor creates a cached grant.
In production (`NODE_ENV=production`), a map validator can allow reuse of a 200 or 203
response with an explicit `Cache-Control: max-age`. The cache holds up to 1,024 grants per
instance, keyed by domain and token. The server subtracts `Age` and caps reuse at five minutes.
Without a lifetime it checks each request, avoiding the implicit five-minute Axios default.
Use `no-store` when revocation must take effect on the next request.

The HTTP challenge uses the `Users` realm, MD5 and `qop=auth`. Use TLS. Each instance keeps up to 4,096 challenges for five minutes. Route the challenge and response to the same instance. Counts must increase, and clients omitting qop can use a challenge once. The signed request target includes any prefix and query received by the server.

### Room aliases and private documents

The server starts forwarding map changes immediately after sending the history in
`RoomConnected`. While the client loads, it can receive edits, reloads and deletions.
Joining the simulation transfers the connection to the active players in the same actor turn.
The WebSocket test `map_edits_continue_between_room_connected_and_join_without_duplicates`
checks the edit sequence across this transition.

The browser subscribes to edits, refreshes and deletions before replaying the history.
It applies live edits in order behind that history and waits for edits received during
replay before choosing the spawn position. Closing the scene skips queued commands.
`MapEditorModeManager.test.ts` covers both the wait and scene cleanup.

A Chromium 153 check used two WebSockets against the Rust server, generated protobuf
messages and the browser's `MapEditorModeManager` with a test area tool. The tool paused
the first of two historical commands while another client created a third area.
After resuming, the manager applied all three before joining and a fourth after joining.
A second run sent 20 edits during the pause. Both runs preserved the full sequence
in the browser and the stored WAM, including the last command ID (4 and 23 areas).
This check used a socket adapter and did not render the Phaser scene.

Nine additional runs used the production Phaser client in Chromium 153 against Rust
with disk storage. Desktop Canvas, desktop WebGL and Canvas on an emulated Pixel 5
each covered an unrestricted start, a restriction added during replay and a restriction
removed during replay. The guest had no editor rights. The WebSocket join coordinates
matched `WA.player.getPosition()` in all nine runs. The client selected the default
tile at (16, 144) when access was denied and the requested start area in the other
cases. The WAM retained the latest edit ID.
Deleting an area during replay produced no spurious missing-area error.

To reproduce the timing, use a copy of `map-storage/tests/assets/maps/empty.wam` with
a chair from the furniture collection and a named start area away from the default
tile. Hold the guest's WAM response while a second client creates an unrelated area.
Deliver the original response and delay `FurnitureCollection.json` so the guest cannot
finish initializing the chair. Wait for `RoomConnected` with the first edit, then
create an unrestricted area, add a staff-only area covering the start, or remove an
existing staff-only area. Release the collection after the guest receives the live
edit. Compare the join frame, scripting API position and stored command cursor.

Each room URL holds its own WAM cache for the current physical path. A second URL
can use the same file during an Admin refresh. Both rooms share edit history and
revision checks. Live edit messages stay in the originating room. A stale editor
receives a refusal, reloads the accepted WAM and can retry while the write is still
pending. Jitsi and LiveKit moderator lookups use that same revision across room URLs.
HTTP reads continue to serve the persisted file. If a write fails without a newer
revision to save, or storage replaces the file, the pending snapshot is discarded.
This in-memory snapshot does not provide crash recovery.

When the Admin supplies a WAM without a direct map URL, the room checks the
replacement before releasing the current editor. Missing or malformed WAMs leave
the group, moderator tags, variables and room version unchanged. The next refresh
can load the repaired file even without a storage revision notification. An
explicit deletion still notifies clients and closes the affected connections.
The same protection against an unreadable WAM applies without an Admin.

Rust admits rooms with an external `wamUrl`. If the server cannot load the variable
rules, it warns players and makes room variables read-only for players and the Room API.
This also covers WAMs referencing remote Tiled maps. TypeScript applies the same
fallback to any loaded WAM with unavailable rules. Rust preserves the existing fallback
for fully local storage. Neither changes plain maps without a WAM.
With single-origin storage and a configured public URL, Admin WAM URLs must match the
public origin and mount to select a local file.

See `room_refresh_reloads_admin_group_and_wam_metadata_before_notifying_users`,
`stale_local_url_edits_are_refused_and_reloaded_from_the_shared_file` and
`jitsi_and_livekit_roles_follow_acknowledged_edits_before_the_wam_save_finishes`.

Private document requests match the public mount and the WAM origin before applying
area read tags. The physical key omits the mount. With tenant folders enabled the
request domain must match the signed map's tenant. The HTTP test
`private_documents_follow_the_public_mount_and_tenant_read_tags` exercises both
forwarded and stripped mounts with a signed fixture token.

### Map storage routes

ZIP downloads escape quoted directory names and supply a UTF-8 `filename*` for
non-ASCII names and literal percent signs. The root download remains `map.zip`.
`download_names_preserve_quoted_and_unicode_directories` checks the HTTP header
and reads entries from each returned archive. Disk exports include directories
such as `draft.tmp/` while excluding temporary files such as `scene.wam.tmp`.

Disk and S3 GET and HEAD requests check `If-Match` first, or
`If-Unmodified-Since` when `If-Match` is absent. Disk ETags are weak, so
only `If-Match: *` succeeds for an existing disk file. A failed precondition
returns an empty 412 with `Cache-Control: no-store` even on a cache hit or
an unsatisfiable range. The servers then evaluate `If-None-Match` before
`If-Modified-Since` and before byte ranges. Matching cache validators
return 304. HEAD computes range headers without reading file contents.
Both servers passed 28 GET and HEAD checks against the same MinIO bucket.
The TypeScript adapter handles a possible checksum stream reset when it
aborts a rejected S3 body before handing it to the response pipeline.
Disk downloads read at most 64 KiB per chunk from the same open file used for
the headers. Replacing the path leaves an ongoing download on the original
version. Truncating the open file interrupts the body. Dropping the response
stops further reads. See `disk_downloads_stream_the_selected_version_in_bounded_chunks`
and `dropping_a_disk_response_stops_reads_and_truncation_fails_the_body`.
A Linux container limited to 96 MiB with swap disabled served a 192 MiB file
over HTTP. Both the full download and a disconnected GET resumed with
`If-Range` and a 206 response matched the original SHA-256 digest.

TypeScript shares range selection between the disk and S3 adapters. Disk
`If-Range` accepts only the exact Last-Modified date since disk ETags are
weak. Direct text and byte writes publish by renaming a sibling temporary
file. `DiskDownload.test.ts` checks conditional reads, oversized suffixes,
file replacement and cleanup. In an Express transfer of a 16 MiB fixture,
both full and partial reads finished on the original version after a write
while a second request read the replacement.

Both servers use HeadObject for S3 HEAD requests. The TypeScript service also
uses HeadObject before a ranged GET to resolve offsets and validate If-Range.
It sends the object's ETag as If-Match to S3 and checks the returned slice before
streaming. If the object changed, it releases the old request and fetches the
whole replacement. `S3FileSystem.test.ts` covers a provider that returns 412 and
one that ignores If-Match. A disposable MinIO bucket with a one-socket pool also
passed a disconnected and resumed download, adjacent and disjoint ranges,
conditional reads, shorter replacements and empty files through Express.

For a single GET range, Rust checks If-Range against the
actual GetObject response before sending any bytes. If the validator no longer matches,
it drops the slice and releases the request permit before fetching the entire file.
A 416 from S3 triggers a metadata check so a stale If-Range can still receive a
shorter replacement. Multiple intervals use HeadObject to compute a contiguous
range or fall back to the entire object for disjoint spans.
A byte suffix longer than a nonempty file returns 206 with the entire file. An unsatisfiable
range returns 416 with `Cache-Control: no-store`, even for immutable assets.

The `map_edits` HTTP tests cover authenticated writes and deletes on named routes and in private storage. Each URL segment is decoded independently. Encoded separators and parent segments are rejected. Only the private file handler can serve files under `/private`, after validating the map token and read permissions. The disk and S3 upload implementations share the same plan for replacing files and directories.

Once accepted, PUT, ZIP upload, move and copy finish even if the client disconnects. ZIP uploads
refresh rooms whose WAMs changed, including replacements before a partial failure. Equivalent
storage paths share a revision history. The storage index periodically releases
idle version records. Live aliases, unsettled revisions, PATCH and relocation
operations keep their records. Reopening an evicted path assigns a generation
above all discarded generations, so an old save cannot overwrite the new file. Replacing only the TMJ preserves pending WAM edits.

`MAX_UNCOMPRESSED_SIZE` bounds both the uploaded ZIP and the sum of extracted files.
Multipart framing does not count toward the file size. ZIP entries with repeated internal
separators use one canonical path for validation, WAM retention and writes on disk and S3.
An empty archive, an archive with only ignored entries or a collision between normalized
paths returns HTTP 400 before replacing any files. Oversized archives return HTTP 413
before replacing any stored files. The test also extracts a file exactly at the limit.

Both servers pair a TMJ with its WAM by the full relative path, replacing only the
final extension. A WAM in a sibling folder does not suppress creation of a missing
document. Generated links encode spaces, Unicode and fragment markers in filenames.
The TypeScript tests in `ConcurrentPatch.test.ts` use HTTP and real ZIP files on disk.
`DeleteFiles.test.ts` checks relative keys and partial deletion failures with simulated S3 responses.

Both servers keep uploaded files while another map in the same world links to them.
A raw plus in a link may refer to a space or a literal plus. See `AttachmentRemoval.test.ts`
and `a_file_stays_while_another_map_links_to_it`.

Rust disk uploads stage every file under a temporary `.wa-upload-` directory on the destination
filesystem. Exclusive file creation also rejects ZIP entries that resolve to the
same file on that volume. This requires space for the new files alongside the old ones. A failure during
staging leaves existing files and room revisions intact. Staged maps are excluded from
listings, direct reads and downloads. Disk and S3 both reject a file used as a directory,
including a retained or generated WAM.

On disk, Rust publication saves the previous files under `.wa-upload-backup-` in the
destination. Replaced files use hard links where available and copies otherwise.
An I/O error reverses completed operations, including file/directory swaps. A successful
rollback preserves room revisions. If rollback fails, the server logs and keeps the
backup, invalidates potentially affected WAMs and returns HTTP 409 on later ZIP uploads
covering that backup. Inspect the logged directory and restore or archive the remaining
files outside the map tree before retrying. Readers can observe intermediate changes.
Recovery after process termination is manual.

Both disk backends check the whole source tree before a directory DELETE, copy
or move. If it contains a `.wa-upload-backup-` directory, the operation returns
HTTP 409 before changing the tree. An overlapping ZIP upload also returns 409.
The backup stays out of map listings and direct reads. See
`recovery_files_block_parent_mutations_before_any_map_is_changed` and the
parent operation cases in `ConcurrentPatch.test.ts`.

TypeScript stages disk uploads and copies the affected originals under a private
`wa-upload-` directory in the OS temporary directory. Provision enough temporary
space for both. Publication begins only after staging and backup succeed. On failure
it removes newly published files and directories before restoring the original tree.
If restoration fails, the error identifies the retained backup. Recovery requires
access to the same temporary volume. Readers may see partial changes during publication.

S3 ZIP uploads copy only the objects being replaced or deleted to a unique
`.wa-upload-backup-<uuid>/` prefix inside the destination. If a backup would exceed 1,024 UTF-8 bytes, the server
uses numbered copies in the deepest ancestor that fits, including the destination
itself when possible. In this case, entry N of the zero-based JSON array in
`manifest.json` gives the original bucket key for copy N. This requires server-side
copy permissions and adds temporary storage and requests. Map listing, download and
direct HTTP reads exclude these copies. On a failed write, the server restores prior
objects and deletes new keys in reverse order. Single-server mode includes the last dispatched request.
It removes the copies after success or a confirmed client error followed by successful
recovery. A timeout, an uncertain response or a failed restore leaves the copies for
manual recovery. Rust also invalidates affected room revisions. Inspect the logged prefix
before restoring any objects. A delayed request can still change a restored key.
With map coordination enabled, S3 moves and ZIP imports use the ETags from the
listing to guard source copies, replacements and deletions. New destinations must
be absent. Moves also retain private copies until the server verifies all destinations
after source deletion. The shared writer disables SDK retries so a lost successful
response cannot turn into a misleading conflict on retry.
Rollback uses the ETags returned by successful writes and only recreates
deleted keys if still absent. A precondition conflict returns HTTP 409. An unknown
write outcome requires inspection before recovery. The provider must enforce source
and destination conditions on CopyObject and support conditional PUT and DELETE.
These checks apply per object. Readers can still observe partial directory changes,
and identical content can reuse an ETag.

A loopback MinIO test injected an HTTP error after a completed delete. The independent
`mc` client verified the original object bytes and key list, then verified a successful
retry with no remaining backup objects. The HTTP fixture also covers delayed deletion,
failed copies and failed restores.

The TypeScript MinIO check injected a client error after a successful PUT and
compared the full key list and contents before and after rollback. A successful
retry preserved an edited WAM, removed obsolete objects and left no backup keys.
The simulated S3 tests also cover an ambiguous write and partial batch deletion.

Each storage instance admits up to four ZIP requests before buffering their bodies.
Once the multipart destination is known, uploads to the same normalized directory wait
in order through extraction, template lookup, writes and room notifications. The test
`uploads_wait_for_earlier_templates_only_in_the_same_directory` holds a template response
open while a separate directory completes its upload. This ordering is local to one process.

Disk ZIP replacement accepts a symbolic link as the configured storage root. Existing
components below the root must be ordinary directories. A conflict leaves files and
room revisions unchanged. See
`archive_replacement_accepts_a_linked_storage_root_but_requires_ordinary_subdirectories`.

Map storage uses the same MIME lookup for local responses and S3 writes. Map formats
retain their JSON type. Other assets fall back to the `mime_guess` database, including
`application/wasm` for WebAssembly modules. Unknown extensions use the stored S3 type
when available, otherwise `application/octet-stream`.

ZIP uploads fetch a separate Admin template (A28) for each missing WAM. The full archive
path distinguishes maps with the same filename in different directories. Supplied and retained
WAMs need no template. Rust checks listed S3 keys without downloading retained WAMs.
It lists the destination again under the write lock before publication. If a retained
WAM disappeared and its template is unavailable, the upload returns 409.
If any template request fails, storage stays unchanged and the Admin
receives no update webhook (A27).

Generated WAMs include editor defaults for area and entity properties before
the first PATCH. Explicit template values take precedence. JSON PUT and PATCH
requests share `BODY_PARSER_JSON_SIZE_LIMIT` after gzip, deflate or Brotli decoding.
Both servers parse the limit once at startup, defaulting to 100 MiB for an
unset or empty value. They accept bytes and binary units through PB, round
down fractional bytes and reject malformed, negative or unsafe sizes.
`move_and_copy_enforce_the_json_limit_before_writing` checks 1,536 and 1,537
bytes for a limit of `1.5 KB`. The WAM test
`wam_put_and_patch_apply_the_json_parser_limit_only_to_json_requests` checks
1,024 and 1,025 bytes for both plain PUT and gzip PATCH.
The compressed buffer allows 64 KiB above this limit for encoding overhead. Oversized
requests return 413 before storage changes. Unsupported encodings return 415.
A single leading UTF-8 byte order mark counts toward the decoded JSON limit and
is removed before parsing. Marks inside strings survive. Binary and multipart
uploads use `MAX_UNCOMPRESSED_SIZE`. For `application/octet-stream` PUTs, the
server decodes gzip, deflate or Brotli before checking the limit and storing the
bytes, including any leading byte order mark. Malformed compressed input returns
400. Decoding and size errors leave the previous object in place.

With webhooks enabled, the first nonempty `GET /maps` listing of a storage directory
triggers one A27 update unless a write has already announced that directory. Concurrent
listings share this decision. Rust tracks it in memory per process, so a restart can
announce existing maps again. Empty listings do not trigger a webhook.

Delete, copy and move return `409` when an editor has a pending WAM change at or under
an affected path, including the destination of a copy or move. Retry after the save finishes.
Until the operation completes its storage changes, the editor rejects new changes under
those paths and still accepts edits elsewhere. This coordination is local to one process.

For WAM objects, PUT, PATCH and ZIP upload report all validation issues in schema
order. The HTTP regression test `invalid_wam_reports_all_fields_in_schema_order_without_overwriting_the_map`
checks the same eight issues across these routes, then verifies the stored contents
and generation. A separate comparison against `WAMFileFormat` at `4db52edbb` with
Zod 3.25.76 and zod-error 1.5.0 matched acceptance and exact diagnostics for 3,797
JSON objects. This comparison excludes malformed JSON and legacy migration errors.

The Rust and TypeScript migrations preserve a lock already present on a meeting area,
including its ID and allowed tags. A nested legacy Jitsi moderator tag takes precedence
when present. Otherwise the top-level tag survives. The TypeScript migration leaves
the source configuration intact when the same document is loaded again. A separate
comparison covered 288 meeting configurations and nine invalid documents.

New meeting locks use the first available property ID within the area, starting
with `<parent>-lock` and then trying `<parent>-lock-2`, `<parent>-lock-3` and so on.
The two migrations matched across 672 combinations of legacy versions, meeting
types, property order and occupied IDs. The WebSocket regression test
`migrated_lock_ids_survive_an_edit_and_address_the_same_lock_for_late_joiners`
checks the saved WAM after an edit and the lock observed by a new player.

Both validators reject malformed JSON, an array root and a version 1 map with a null
area. Diagnostics intentionally differ here. Rust reports the JSON line and column,
the expected root object or the invalid area path. The TypeScript migration can throw
before Zod produces field issues. Rust PUT and ZIP upload return the same details for
each case and keep the stored map unchanged.

Map storage PUT accepts `application/json`, `application/json-patch+json`, `application/octet-stream`
and `multipart/form-data`. Any other media type, or none, returns 415 and leaves storage unchanged.
TypeScript refuses the same requests with 500. Clients such as `curl -T` must send a content type.
See `put_stores_only_the_documented_media_types`.

Intentional difference from TypeScript: the copies and moves of one JSON Patch may handle at most
64 MiB of approximate memory, and no operation may nest values deeper than 127 levels. Beyond that
the patch is refused with 400.

A WAM PATCH returns `409` while a room save is pending. Retry after the save completes. The patch reserves the file until the stored generation changes, including when the HTTP client disconnects. JSON Patch compares nested numbers by value and allows a root removal followed by a replacement. The final WAM must pass validation. PATCH initializes missing, null, false, zero or empty-string vendor data as an object before applying nested operations.

Both servers reject malformed JSON Pointer escapes, noncanonical array indices and moves
into a descendant of the source. A failed operation leaves earlier operations in the
same request unsaved. Moving a key to itself preserves its position. See
`invalid_patch_paths_leave_the_entire_wam_unchanged` and
`map-storage/src/Upload/tests/PatchValidation.test.ts`.

Within one TypeScript server, PUT, PATCH and ZIP uploads wait for earlier writes
to the same key or an overlapping directory. Tenant prefixes and decoded filenames
determine which paths overlap. Unrelated folders can proceed while a ZIP finishes.
After an entry fails, the queue waits for outstanding writes before releasing the
directory. The queue does not coordinate separate processes. See
`StorageWrites.test.ts`, `ConcurrentPatch.test.ts` and the Rust tests
`concurrent_wam_patches_apply_to_the_latest_file` and
`zip_pairs_wams_by_relative_path_and_encodes_generated_map_links`.

An authorized update to an area deleted by another editor records the command ID without calling resource hooks.
For an existing area, the sender, peers and reconnecting clients receive the stored properties, including
server-managed Matrix room IDs. An area rename uses the saved room ID before calling Matrix, even
when the editor sends an empty server data object. Filling in missing defaults or sending an equal numeric
value such as `250` for a stored `250.0` does not trigger a resource PATCH. The echo omits
fractional coordinates that the integer wire fields cannot represent. The saved WAM retains their original values.

### Map validation

The Rust validator follows the nested layers, objects, properties and tilesets of `@workadventure/tiled-map-type-guard` 2.1.2. The validation endpoint returns warnings and errors. Writes reject errors, including maps saved with a `.json` extension. ZIP uploads use literal archive paths and reject file references ending in a slash. Standalone PUT resolves images within the map's tenant using the same public path and URL decoding rules as GET.

The `map_storage::tiled` tests cover the schema and diagnostic paths. The `map_edits::tiled_validation_precedes_storage_and_scopes_images_to_the_tenant` test exercises HTTP rejection and tenant isolation. `tiled_image_validation_matches_the_served_asset_url` compares validation with asset retrieval.

### S3 map storage

Both servers reject zero, fractions and unsafe integers for the storage concurrency limits
before creating the pools. Missing or empty settings keep the defaults of 50 parallel
S3 requests, 100 uploads and 100 concurrent cache reads. See
`map-storage/src/Enum/EnvironmentVariableValidator.test.ts`,
`storage_concurrency_rejects_zero_and_values_outside_the_shared_integer_range` and
`storage_pools_use_defaults_for_missing_or_empty_limits`.

The server selects S3 when `AWS_BUCKET`, `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY` are set. It otherwise uses `STORAGE_DIRECTORY`. Set `AWS_DEFAULT_REGION` for the bucket and `AWS_URL` for a custom path-style endpoint. These settings are independent of the recording bucket.

- An isolated MinIO bucket with one request permit passed 24 HTTP checks on GET and HEAD.
  After replacing a ten-byte file with a five-byte file, both a valid offset and an offset
  beyond the new end returned the complete replacement for the old ETag. Empty files,
  oversized suffixes, merged and disjoint intervals and conditional reads were also checked.
  The `s3_maps` tests include a metadata-only fixture that rejects GET.
- `GET /ping` returns 503 when the shared S3 client cannot list one object. `GET /health/live` returns 503 only when a fresh client succeeds after that failure.
- `GET /maps` returns 502 when the bucket listing fails (TypeScript 500). See
  `a_failed_bucket_listing_fails_the_probe_and_the_map_list_until_it_recovers`.
- HTTP downloads use at most three quarters of `S3_MAX_PARALLEL_REQUESTS`, and at least one.
  The rest is kept for room loads, saves, listings and health checks. With a value of 1 the
  single slot is shared. A download whose client asks for no data during `S3_REQUEST_TIMEOUT`
  is cut and releases its slot. A slow client that keeps reading holds its slot. The tests
  work at the storage layer, without a stalled network client.
- Direct downloads, range responses and ZIP exports apply `S3_REQUEST_TIMEOUT` to each
  read from the bucket after the headers arrive. A stalled read interrupts the body
  and releases the request permit. In `stalled_s3_download_fails_and_releases_capacity_for_the_next_request`,
  a local S3 fixture sends one byte and stops. A second request succeeds with
  `S3_MAX_PARALLEL_REQUESTS=1` while the failed response still exists.
- Up to four ZIP exports compress concurrently per process. Disk and S3 ZIP exports stream compressed data through a two-chunk queue with at most 64 KiB per chunk. The ZIP directory and S3 key list still grow with the number of entries. Only regular disk files are included. A disconnected client cancels a pending object read. The S3 permit is released at the end of each object before flushing the output queue.
- An export failure before the first chunk returns HTTP 500. After streaming begins, a read failure interrupts the body without completing the ZIP directory. Clients should discard incomplete downloads.
- With a disposable MinIO bucket and one S3 permit, a client disconnected after four bytes and retried the download. Python's `zipfile` verified all 16 MiB byte for byte, including a name with Unicode and literal URL delimiters.
- Multi-object writes are not atomic. Both servers finish copying before deleting sources. If a copy fails, they try to remove the partial destination. If a deletion fails, they restore every source whose deletion was attempted, including the request that failed. They retain the complete destination for recovery when the delete outcome is uncertain or restoration fails. Rust invalidates affected room generations on interruption.
- The isolated HTTP tests cover tenant boundaries, map lists, conditional reads, edits, archive replacement, copy, move and deletion. They do not exercise a real provider's IAM rules or network behavior.

SeaweedFS 4.59 on loopback accepted PUT, GET, copy, move and delete with literal Unicode, percent signs and spaces. An independent boto3 client verified the stored keys and bytes. The same run covered 304 responses, PATCH, ZIP replacement preserving WAM edits, listing and ZIP export. Production IAM and provider-specific behavior remain unverified.

S3 lists exclude keys whose normalized form would address a different object. For example, a legacy `world//a.tmj` stays untouched when the server replaces `world/a.tmj`. A missing copy or move source returns 404 on disk and S3. An exact object takes priority over a same-named folder. A trailing slash on a DELETE target or a copy or move source selects only the directory. A same-named S3 object keeps its contents and generation.

With map coordination enabled, direct S3 deletion uses the ETag from the WAM read.
Directory deletion also checks that the WAM still matches the listing and deletes
other files using their listed ETags. A version conflict stops the operation with
HTTP 409. Completed removals still invalidate cached aliases. If a DELETE returns
an error but HEAD confirms the key is gone, the server also notifies the affected
room and keeps the HTTP error for the caller.

### LiveKit signaling and recording

Removing a WebRTC filter disconnects active peers so a new subscription starts fresh links.
A speaker who stops watching keeps broadcasting to viewer-only peers. Changes to the speaker
list cannot start WebRTC links while LiveKit is active. Going on or off air restarts the
20-second delay before switching back to WebRTC.

Composite recordings use `recording-YYYY-MM-DDTHH:MM:SS-<session UUID>.mp4` and
`thumbnail-YYYY-MM-DDTHH:MM:SS-<session UUID>_<sequence>.jpg` in the owner's folder.
Both servers still read earlier recordings without the UUID. The API keeps the original
19-character UTC timestamp for display and includes the full identifier in the base
filename. Sessions starting in the same second have independent posters, previews,
downloads and deletions. See `simultaneous_recordings_keep_separate_videos_and_frames_alongside_legacy_files`
and `RecordingServiceThumbnails.test.ts`.

For a rolling upgrade, deploy the compatible readers before enabling the new writers.
Earlier readers cannot reliably list the new files. Keep the compatible readers during
a writer rollback. No migration of existing objects is required.

Preview and deletion match numbered JPEG frames for that session. Nested files, manifests
and partial uploads stay untouched. The S3 fixture in
`tests/bots/s3_maps.rs` covers owner IDs containing filename markers, thumbnail order and
deletion with a second owner's recording at the same timestamp. A recording without frames
has an empty poster. If signing a poster, preview or download URL fails, the query returns
an error. Deletion still works because it only needs the storage endpoint.

If multiple microphone tracks share the same sanitized speaker name and start millisecond,
the first keeps its original filename. Subsequent files use suffixes such as `_2.ogg` and
`_3.ogg`. The manifest retains each track's original speaker and timing.

Normal microphone recording finalization waits 30 seconds for LiveKit file timings. Shutdown skips
this delay for pending and newly closing meetings. The process waits for in-flight egress start and
stop requests, manifest uploads, analytics and telemetry within the shared `DRAIN_TIMEOUT_MS` deadline (20 seconds by default).
The Rust Compose overlays allow 30 seconds before a forced stop. If the deadline expires, uploads
can still be lost. Once LiveKit acknowledges a track, a slow stop can no longer remove it from the
manifest. Missing egress timings use the request timestamp and a null duration.

Automatic recording requires world opt-in and a recording bucket. A dedicated key pair
takes precedence. If both keys are absent, the shared manifest client uses the AWS SDK
credential chain and LiveKit egress needs its own storage access. A partial pair disables
automatic recording. The isolated `ambient_credentials_sign_only_the_automatic_manifest`
test uses synthetic environment credentials. The shutdown test also passed against the
loopback upload handler with the two dedicated keys removed from its fixture and synthetic
AWS credentials supplied to the process. Live IAM roles remain unverified.

Without a custom endpoint, the SDK resolves the regional AWS endpoint. Both the worker and
manifest writer default to `us-east-1`. Nonempty storage and CDN endpoints must use HTTP or
HTTPS. Listing, thumbnail discovery and deletion require dedicated keys, a storage endpoint
and region. Signed downloads can use `LIVEKIT_RECORDING_S3_CDN_ENDPOINT` alone with a region, bucket
and credentials. Ownership checks apply to both paths.

Recording lists follow the S3 marker or the last key on a truncated page. A missing or
non-advancing cursor fails the listing before deletion can begin. Each deletion removes
up to eight thumbnails concurrently, then deletes the video. A thumbnail failure leaves
the video visible for retry. Previously deleted thumbnails are not restored.
The TypeScript pusher follows the same naming, pagination and deletion rules.
`RecordingServiceThumbnails.test.ts` exercises auxiliary objects, numeric order,
missing and repeated markers and a failed frame deletion with a simulated S3 client.
Once the session admits a deletion, closing the WebSocket releases the session while
the server finishes the S3 work within the shared shutdown deadline. The operation
is in memory and can still be interrupted by a crash or an expired deadline.
`recording_deletion_survives_disconnect_and_finishes_before_shutdown` disconnects
between thumbnail and video deletion. A full session rejects the query before
starting the deletion.

Room creation and deletion run serially per LiveKit room. Invitations and manual recording wait for
the same creation result. A slow opening delays WebRTC finalization until five seconds after the
invitations. If creation fails twice, the server makes one last attempt before restoring WebRTC.
After a failed opening, clients finalize their old WebRTC connections before receiving the
new WebRTC switch and peer offers. They finalize LiveKit five seconds later. A publisher
returning during the five-second fallback interval reuses the room. If everyone
leaves during this interval, the final departure closes the LiveKit room immediately.
A queued deletion still runs if a replacement space only uses WebRTC. It is discarded
if the replacement has already started opening a LiveKit room of the same name.
Duplicate starts share the same result. A signed start webhook takes precedence over a late RPC error.
If the end webhook arrives before start confirmation, the recorder receives a warning only
if nobody requested a stop. The core test `a_recording_ending_before_start_confirmation_warns_only_without_a_stop_request`
covers both outcomes.
A failed stop restores the recording state for retry unless an end webhook already closed the session.
`back/tests/RecordingManager.test.ts` checks the same ordering in TypeScript.
It also verifies that an end webhook followed by a failed start removes the
session only once and still reports the start failure to the caller.
LiveKit errors reporting a terminal status, regardless of case, leave the recording in the stopping
state until the end webhook arrives.
The WebSocket test `duplicate_starts_share_room_creation_and_the_egress_failure` uses a loopback
LiveKit API that rejects the first room lookup and the subsequent recording request.
When the recorder requests another start while StopEgress is in flight, the start waits for
the same result. A different participant still receives an immediate refusal. After a successful
stop RPC, starts are refused until the end webhook arrives. After a failed stop, the recording
remains active and another start by its owner succeeds without creating a new egress.
`the_recorders_next_start_shares_the_pending_stop_result` checks both outcomes over WebSocket
with a gated LiveKit fixture. The matching tests in `back/tests/RecordingManager.test.ts` use
a deferred provider reply. The Rust test previously failed because the owner received a reply
before the fixture released the stop.

The WebSocket test `a_stop_during_start_waits_for_its_own_result_when_the_webhook_arrives_first`
holds the start RPC open while a signed webhook confirms the start. Both pending
stop queries receive the failure from one StopEgress call. The successful start
answer goes only to the start caller.
The webhook is signed over JSON with surrounding whitespace and sent with gzip.
The receiver removes transport compression before checking the signature and
preserves the original bytes. The decoded body limit is 100 KiB. The Rust
HTTP tests and TypeScript controller with a stubbed gRPC client agreed on
the limit for plain and gzip requests, malformed and empty gzip payloads,
unsupported encodings and validation errors for missing, empty or repeated
`space` and `recordingSessionId` fields.
The TypeScript recording manager also settles both start callers and both
queued stops before the delayed start RPC returns. Its regression test checks
that a late timeout cannot retry the failed stop. The recorder can explicitly
retry it. If the start RPC fails before confirmation, both the start and
queued stop reject without calling StopEgress.
Queued start and stop requests keep the space available for the recording task's reply
even if the last member leaves. The actor tests queue a start alone and a start followed
by a stop before leaving. Both cases verify delivery of the failed start result and
termination of the actor.

Run `livekit-server --dev --bind 127.0.0.1 --port 17880` under an init process in an isolated environment. From `server-rust`, run `WA_TEST_LIVEKIT_PORT=17880 cargo test --locked -p wa-server --test livekit_server -- --ignored`. With LiveKit 1.13.11 the test creates the same Unicode room twice, joins over WebSocket with a server-issued token, checks the participant metadata and deletes the room.

At `b856ba6d8`, the isolated LiveKit 1.13.11 run passed the signaling test above,
`livekit_recovers_world_credentials_with_a_real_room` and
`a_recorded_world_invites_the_first_publisher_with_only_a_bucket_configured`.
The Admin responses came from test fixtures. The run covered room signaling and invitations.
The separate StopEgress ordering test used a controlled provider reply.

The recording test in `tools/check-services.sh` uses a local Admin fixture to opt in a world with a four-user
WebRTC threshold and a bucket without dedicated keys. The first publisher joins through the Rust
WebSocket, then uses the invitation token to join the real LiveKit room. The test checks the
world-qualified room name and publisher identity. It stops before microphone publication.
The companion bot test checks that the same bucket with `autoRecording: false` keeps the
first publisher on WebRTC.

A separate isolated run exercised `AutoRecorder` directly with LiveKit 1.13.11, Egress 1.15.0,
Redis 7 and RustFS 1.1.0. A synthetic 48 kHz microphone switched from 500 Hz to 1 kHz five seconds
after publishing. The probe started an area session, notified the recorder of the track and closed
the session ten seconds later. After normal finalization, it fetched the manifest and the Ogg object
referenced by its only track. Decoding recovered both tones and 9.260 seconds of continuous audio.
The manifest reported 9.270 seconds from the file timestamps. The worker job lasted 9.508 seconds.
The server uses the job clock only when a single valid file interval is unavailable.

The browser check used two Chromium contexts with synthetic microphones on `tests/E2E/empty.json`.
The Admin fixture returned `maxUsersForWebrtc` of four and varied `autoRecording` by room.
With recording disabled the pair used P2P and created no objects. With recording enabled both
joined LiveKit. Separating the players by 640 pixels closed the bubble. After finalization the
manifest referenced two distinct speakers, track IDs and egress jobs. Both objects contained
Ogg Opus audio with durations from Egress.

Closing the second browser during initial sign-in also reproduced a short bubble. One worker
could not find the departing microphone and failed just after the normal 30-second delay.
The server now checks pending jobs again within the existing ten-second lookup budget.
In two runs the short manifest contained only the surviving track (2.290 and 0.543 seconds).
Missing status or timing alone still preserves a track. Shutdown skips polling.

Only spaces synchronizing camera, microphone or screen sharing wait for Admin credentials.
When the Admin provides credentials per world, a failed lookup leaves the space on WebRTC.
The server never substitutes global LiveKit credentials. If a later join or CPU limitation
requires LiveKit, the space retries in the background while participants keep using WebRTC.
A successful retry reevaluates the current membership and threshold. It cannot enable automatic
recording mid-conversation. A manual recording also asks the Admin again when the space has no
credentials, as `RecordingManager.switchToLivekitAndRecord` does. Each start triggers at most one
lookup, concurrent requests share the one in flight, and a stop keeps its order behind the start.
The shared state shows `starting` only after the lookup succeeds. The opt-in test `livekit_recovers_world_credentials_with_a_real_room`
uses the disposable LiveKit server from `tools/check-services.sh`.

The signaling test runs without media. `recording_ended_after_space_teardown_reaches_admin`
uses loopback LiveKit and Admin endpoints. A signed start racing space teardown triggers
one deferred stop even when the callback repeats. Mismatched rooms and egress IDs are
ignored. A repeated completion does not enqueue another event. Shutdown waits for
in-flight handlers and an Admin retry after HTTP 503 within the existing drain deadline.
The queue is in memory and cannot survive a process crash. Admin receives the same
status name for numeric and named LiveKit enum values. The end event uses LiveKit's
`fileResults` or `file_results` list. When the list is absent or empty, the legacy
`file` object supplies the filename, byte count and rounded duration in seconds.
`admin_receives_legacy_egress_files_only_when_the_current_list_is_empty` checks that
a worker sending both formats contributes only the current list.

Within one space actor, reopening a meeting in the same millisecond or after a clock
rollback adds a sequence suffix to the event ID input. Recording folders and analytics
rows share that ID. The reported opening time still comes from the clock. See
`same_millisecond_reopens_keep_recording_folders_and_analytics_distinct`.

### Meeting moderator lookup

A meeting tag applies to its exact local space. A dot inside another local name does not
introduce a world prefix. The two-space WebSocket test checks mute requests outside the
meeting and moderator actions inside it.

Meeting slugs follow JavaScript whitespace rules. A trailing byte order mark on a room
name therefore leaves the browser and server looking up the same moderator tag.

Jitsi and LiveKit moderator rights follow acknowledged WAM edits across aliases even while the file write is pending.
A room that cannot read the latest revision withholds map-based moderator rights until it
catches up. The WebSocket test `jitsi_and_livekit_roles_follow_acknowledged_edits_before_the_wam_save_finishes`
checks the Jitsi roles and the LiveKit tag of a second room while the Tiled file is unavailable.
LiveKit uses only WAM tags. For Jitsi, a matching WAM tag takes precedence over the Tiled map.
Without a matching tag the server loads the Tiled map.
If that fails, the room receives one warning per provider until the next successful room refresh.
A late failure from an earlier room version cannot consume the new version's warning.

Jitsi uses the last matching WAM entity and LiveKit uses the first. Numeric array indices precede
other keys in insertion order, including after editor deletions and JSON Patch. Files saved by older
Rust builds may already have sorted entity keys. Recovering their original order requires a prior copy.

## 8. Exploitation et déploiement

| Sujet | État | Preuve | Écart / prochaine action |
|---|---|---|---|
| Image `--target prod` | `validé` | Buildx built the release binary and UI. The container ran as UID 1000 with a read-only root and writable temporary maps. | The ARM64 release binary passed under QEMU. Verify native ARM64 on the next multi-arch build. |
| Runtime environment | `partiel` | TypeScript and Rust produced identical `window.env` values for 455 configurations. Both rejected three invalid public map URLs. Server URL checks are described below. | See the startup matrix below for known differences. It checks acceptance only. |
| OSS, label `deploy` | `partiel` | Helm renders the Rust server, frontend and maps with the same SHA tag. A disposable registry retained both original platform digests in the assembled manifest after both architecture tags were replaced. Single-domain routing uses a private frontend and routes /api to play. The production binary returned 200 on /ready with a matching frontend hash and 503 with an incompatible one. | Verify registry publication and a live cluster rollout. |
| SaaS | `partiel` | [Rust rehearsal](../dev/saas/README.md#rust-rehearsal) and the A1/A3 fixture run below. | Verify Laravel, the SaaS pipeline and charts with the Admin checkout. |
| Saturation (files bornées, budgets) | `partiel` | Outbox, resume budgets and CPU movement suppression on Linux. `cancelled_writers_return_only_their_own_bytes_under_sustained_pressure` checks 256 queue lifecycles sharing a budget with an active session. | Four concurrent rooms with two players each passed under a 1 MiB shared queue budget. The opt-in test `sustained_room_joins_release_session_and_resume_budgets` also passed 64 cycles in each of four rooms. Each observer received movement and departure events. Both queue budgets returned to zero after all 260 players left. |
| I/O de carte hors de l'acteur de room (P0) | `validé` | test « la salle continue pendant un upload lent… » rouge sur l'ancien acteur, vert sur le nouveau | relecture extérieure (rapport Codex) |

### Runtime configuration and compatibility

A name check at `2afba7ecc` compared 202 distinct top-level settings in the
three TypeScript environment validators with the Rust server sources. Seven
names had no standalone match. Reviewing their TypeScript consumers showed:

- The single Rust process uses `SERVER_HTTP_PORT` or `PUSHER_HTTP_PORT`
  for the public listener. It does not start the separate back service on
  `HTTP_PORT`. Map storage uses `SERVER_MAP_STORAGE_PORT`. Internal reads
  and editor operations use the storage adapter directly instead of the
  split services' `INTERNAL_MAP_STORAGE_URL` and gRPC `MAP_STORAGE_URL`.
- Both implementations derive the login callback from the pusher base
  and `/openid-callback`. The TypeScript validator accepts
  `OPENID_CLIENT_REDIRECT_URL` and `OPID_CLIENT_REDIRECT_URL`, but neither
  overrides the callback in the pusher.
- The pusher exports `ADMIN_BO_URL` and `GOOGLE_DRIVE_PICKER_API_KEY`
  without consuming them. The Rust client configuration continues to
  expose the picker client and app IDs only.

The startup matrix discovers settings from the three TypeScript object schemas.
It checks each input with the backend schema and the full pusher and map-storage
validators, including desktop version dependencies and entity collections.
The synthetic baseline supplies map authentication credentials so enabling a
strategy tests the flag itself. The former comparison used the unrefined
object schemas and omitted those prerequisites.

At `725f86144`, 17 probes across 202 settings gave 3,434 cases. Rust and TypeScript
agreed in 3,348 cases. The test checks the other 86 decisions explicitly.

- 51 involve `HTTP_PORT`, `GRPC_PORT`, `INTERNAL_MAP_STORAGE_URL`, `ADMIN_BO_URL`
  or `API_URL`, which the combined Rust process ignores.
- 22 involve malformed bind hosts. TypeScript accepts arbitrary strings before
  binding. Rust validates hostnames and IP addresses before starting a listener.
- 13 use a WebSocket URL for an HTTP service or a browser link. Rust rejects
  those values at startup.

Run from the repository root with workspace dependencies installed. The comparison
checks configuration acceptance. It does not start the services or test the values
they send to clients.

```sh
(
    set -eu
    matrix=$(mktemp)
    trap 'rm -f "$matrix"' EXIT
    node_modules/.bin/tsx --tsconfig server-rust/tools/tsconfig.json server-rust/tools/runtime-config.ts > "$matrix"
    WA_CONFIG_MATRIX="$matrix" cargo test --locked --manifest-path server-rust/Cargo.toml -p wa-server --test runtime_config -- --ignored --nocapture
)
```

A supplied `PLAY_URL` must be an absolute HTTP(S) URL without credentials.
Standalone Rust still permits omission. Local recording uses its origin for
`/livekit/egress/webhook`, dropping any base path, query and fragment.
With all five recording storage settings present, a missing `PLAY_URL` or
unconfigured LiveKit leaves the library visible but disables new recordings.
Without the storage settings the local recording menu stays hidden.
`local_login_and_recording_require_a_nonempty_access_token` checks map
button state and WebSocket permission together.
A supplied `SECURITY_EMAIL` must pass the installation contact format check.
Errors name the setting without printing its value.

Rust validates the Admin, PostHog and issue reporting URLs at startup. A root-relative
`ADMIN_API_URL` requires an absolute HTTP(S) `PUSHER_URL` and stays on its origin.
`root_relative_admin_uses_the_pusher_origin_for_capabilities` checks the actual
request to `/admin/api/capabilities` with a local HTTP fixture. Absolute Admin
URLs still work without a pusher origin. Admin base URLs cannot include credentials,
a query or a fragment. Issue reporting also accepts `mailto:`.

An unset `ALLOWED_CORS_ORIGIN` grants no cross-origin access on the pusher.
The wildcard reflects a supplied Origin and sends no allow-origin header when
Origin is absent. Map storage retains its own policy. The HTTP test
`pusher_cors_requires_an_explicit_origin_policy` covers both GET and OPTIONS.
Both validators accept `*` or a single HTTP(S) origin. They normalize host case,
the trailing slash and default ports. Paths, credentials, queries, fragments
and the empty string fail validation. The Rust HTTP test covers both canonical
and normalized origins, including IPv6. See also `EnvironmentVariable.test.ts`
and `cors_distinguishes_unset_wildcard_and_fixed_origins`.

When an editor moves a locked area, Rust unlocks it if all previous occupants
leave, even when the edit places it over new players. This decision is
independent of join order. A player remaining on the shared boundary keeps
the lock. Capacity uses the final headcount. See
`a_moved_area_keeps_its_lock_only_if_an_original_occupant_stays` and
`deleting_a_locked_area_unlocks_live_clients_and_undo_starts_without_a_stale_lock`.
When edits queue behind a slow upload, the room checks occupancy after each edit.
Moving a locked area away and back in one batch still unlocks it, including for
later arrivals. See `the_room_goes_on_during_a_slow_upload_and_the_edits_keep_their_order`.

Both servers wait for both players to stop before opening a proximity conversation.
A player stopping next to someone walking by no longer starts audio for either player.
Existing groups apply the same rule when picking up a new participant.

When a bubble moves within a zone, existing observers receive its updated center
in whole pixels. Rust skips position-only messages when both coordinates still
round down to the same pixels. Proximity checks keep the fractional coordinates.
`moving_a_bubble_updates_existing_observers_before_a_late_join` compares the live
WebSocket update with the next observer's snapshot.

Both servers query the room's player index for stationary neighbors within
the bubble radius. Each extra pass requires a new member and a changed center.
The search stops when the group fills. `back/tests/GameRoom.test.ts` covers
four players near the origin and at offsets of 3,200 and −3,200 pixels.
The Rust test
`returning_online_reaches_neighbors_of_the_new_bubble_center_without_another_move`
covers leaving Do Not Disturb without a position update.

The shared client applies membership and lock updates as messages arrive.
Only sprite changes wait for a frame. `ConversationGroupEvents.test.ts`
checks that leaving a locked bubble clears the lock even in a hidden tab
and that rendering an older snapshot cannot restore it.

Both servers enforce `MAX_PER_GROUP` before creating the first proximity pair. Zero and one
disable bubbles. Two allows a pair and excludes a third participant. See
`the_first_pair_obeys_the_bubble_capacity`, `a_full_bubble_lets_nobody_in` and
`back/tests/GameRoom.test.ts`.

Rust requires HTTP(S) base URLs for `ASSETS_URL` and `ASSETS_INTERNAL_URL`. Credentials,
queries and fragments are rejected because the server appends paths to these values.
Empty settings remain unset. The internal URL defaults to the public one.

When configured, `PUBLIC_MAP_STORAGE_URL`, `DIRECT_UPLOAD_URL`, `WAM_TEMPLATE_URL` and
`AWS_URL` require absolute HTTP(S) URLs. The public map base rejects credentials.
Both servers treat an empty public map base as unset and discard the query and
fragment before building map URLs. They preserve the path prefix and nondefault port.
A WAM template takes precedence over `ENTITY_COLLECTION_URLS`. Without a template,
each nonempty comma-separated entry is checked at startup. Errors identify the entry
by zero-based index. Both servers trim whitespace, skip empty entries
and preserve collection order in the generated WAM.

The Rust server sends pusher errors to `SENTRY_DSN_PUSHER`. Backend errors use
`SENTRY_DSN` with the service tag `back`. The caller determines the destination for
failed map lookups. Room access failures go to the pusher. Both paths report invalid
responses and request failures, while valid business denials pass through without
an alert. Logs identify the endpoint and failure class without response bodies or
query strings. Backend alerts include failed LiveKit settings lookups and final
recording notification failures. A successful retry generates no alert.

Deliberate refusals send no error report. These are the health probes, the disabled
`/metrics` endpoint and WebSocket upgrades refused for capacity, memory pressure or shutdown,
including a refusal relayed from the owning replica. An unreachable owner is still reported. See
`a_deliberate_refusal_is_answered_without_an_error_report` and
`a_refusal_by_the_owner_keeps_its_retry_delay_and_is_not_reported`.

A DSN with a secret (`public:secret@`), a query or a fragment is accepted. Only the public key
is sent. See `a_legacy_dsn_reports_with_its_public_key_only`. The Compose overlays pass
`SENTRY_DSN_BACK` as `SENTRY_DSN`, or `SENTRY_DSN_MAPSTORAGE` when the first is empty.

Map-storage HTTP 5xx responses
(excluding health probes) and failed map update webhooks use `SENTRY_DSN`. A webhook
failure does not roll back the WAM write. Both destinations honor `SENTRY_ENVIRONMENT`
and `SENTRY_RELEASE`. The integration tests check the JSON envelope header, event ID,
payload byte count and isolation between collectors. The repository's `@sentry/core`
parser also read five pusher and two map-storage events from the HTTP fixtures.
With a map-storage DSN, `SENTRY_TRACES_SAMPLE_RATE` samples HTTP transactions independently
of error reports. The browser and map storage default to 0.1 for an absent or empty
setting. Zero, invalid numbers and values outside [0, 1] disable sampling.
Health probes are excluded. Transactions measure time until the handler returns a response
and identify the method and route template, omitting file names, query strings and headers.
A separate queue holds up to 100 transactions. The loopback test
`map_transactions_sample_routes_without_sending_private_request_data` checks envelope types,
timing, trace IDs and isolation. Live ingestion and distributed tracing remain unverified.

Errors and sampled transactions flush independently at 20 items or every 10 seconds.
`slow_transactions_do_not_hold_up_new_error_reports` holds a transaction response open
while the same Sentry project receives an error. Shutdown flushes again when listeners,
recording tasks and storage hooks finish. The second pass shares the original
`DRAIN_TIMEOUT_MS` deadline. `shutdown_flushes_errors_from_the_last_service_after_the_first_flush`
checks that a late error reaches the collector exactly once.

Both WebSocket servers accept up to 4 MiB per client broadcast, counting the complete
encoded envelope. Larger broadcasts consume their nonce and return an error to the
sender without forwarding the payload. Queries receive the error with their query ID.
Other messages, including map edits, retain the transport frame limit of 16 MiB.

A session is a slow consumer when its oldest queued frame has waited too long past the
batch deadline, whatever the size of the queue. Once overdue by one second, it is closed
if it holds 4096 frames, or if it holds more than 64 KiB while all queues together exceed
the shared budget. Once overdue by ten seconds, it is closed if it holds more than 2 MiB.
Large broadcasts, bursts and space snapshots do not disconnect recipients that keep reading.
See `a_broadcast_larger_than_the_queue_limit_keeps_the_room_connected`,
`a_burst_that_adds_up_to_more_than_the_queue_limit_keeps_the_room_connected`,
`a_space_with_large_annotations_accepts_late_viewers` and
`the_byte_limit_closes_only_a_stalled_writer`.

The first pending room snapshot counts toward shared memory usage. Lagging queues reserve additional bytes atomically, including when a larger
move replaces a smaller one. A smaller replacement immediately releases the difference.
The bot test `a_large_room_snapshot_precedes_the_visible_peer_without_disconnect`
checks snapshots larger than 2 MiB, visible peers and a subsequent variable update.

Integer settings for analytics, room proximity, ports and queue limits require ASCII digits.
Empty settings keep their defaults. A zero analytics flush interval disables the periodic timer.
Queue memory budgets must fit in bytes. Invalid forwarded boolean flags, avatar policies and LiveKit pixel densities fail startup.

The combined server ignores the separate TypeScript back service's `HTTP_PORT` and `GRPC_PORT`.
Use `SERVER_HTTP_PORT` (or `PUSHER_HTTP_PORT`) and `ROOM_API_PORT` for the public HTTP and Room API listeners.
Rust rejects `MAX_SIMULTANEOUS_FS_READS=0` at startup because no file read could acquire a permit.

Public `PUSHER_URL`, `FRONT_URL`, `ADMIN_URL`, `ICON_URL` and `CONTACT_URL` settings
accept absolute URLs and paths starting with `/`. A bare path such as `pusher/` would
resolve against the current room URL and fails validation at startup.

An issuer URL with a `/.well-known/` path already identifies the discovery
document. Other issuer URLs get `/.well-known/openid-configuration` appended to
their path. In both cases the query stays intact, including tenant policies.

A discovered issuer containing `{tenantid}` is resolved with the signed `tid` claim.
A token without that claim or from another tenant is refused. See
`a_multi_tenant_issuer_accepts_only_the_tenant_that_signed_the_user_in` and
`a_single_tenant_issuer_ignores_the_tenant_claim`.

Setting either `OPENID_CLIENT_ID` or `OPID_CLIENT_ID` requires a nonempty `PUSHER_URL`.
Both login and logout callbacks use that public base, including its port and prefix.
As in the pusher, neither `OPENID_CLIENT_REDIRECT_LOGOUT_URL` nor
`OPID_CLIENT_REDIRECT_LOGOUT_URL` changes the registered logout callback.

On OpenID login and refresh, both servers accept a single tag name, a string
array or a JSON-encoded string array in the configured tags claim. Mixed arrays
grant no tags. The `/me` response keeps the tags resolved for room access,
including those supplied by a remote Admin. The Rust login and refresh tests
check that the profile and the WebSocket join agree on editor access.

Desktop version settings accept exact stable releases in `X.Y.Z` format. The recommended
version must be at least the minimum. Setting either requires `DESKTOP_APP_DOWNLOAD_URL`
with HTTPS and no embedded credentials. Invalid settings stop startup.

- An absent or empty access token means logged out in room access and space snapshots. Logout skips revocation for an empty token.
  Local recording also requires a nonempty token, unlike the TypeScript presence check. Remote Admin decisions still use `canRecord`.
- OpenID and Matrix callbacks preserve the room query and fragment when replacing login parameters.
  Desktop callbacks replace stale login, Matrix and logout parameters while preserving app state. A failed sign-in clears any previous code so Electron cannot mistake the error for success.
  The Matrix desktop handoff uses its sealed loopback destination even if the browser's
  `playUri` cookie is missing. A browser callback without a destination returns HTTP 400.
  Expired or ambiguous OpenID sessions return a 400 HTML page with restart instructions.
  With an Admin, the profile callback uses `OPENID_PROFILE_SCREEN_PROVIDER`, then the legacy
  `OPID_PROFILE_SCREEN_PROVIDER`, then `ADMIN_URL` with `/profile` appended. Local profiles use `/profile`.
  The browser checks for the presence of the legacy field to show the Profile menu.
  An explicit empty legacy setting keeps the menu visible to signed-in users.
- Inline settings, Admin capabilities and the PostHog context escape less-than signs.
  Parsing the JSON restores the original strings.
- A page request with `logrocket=true` and a configured `LOGROCKET_ID` gets a fresh identifier.
  Pages carrying a login token skip replay initialization. The test checks the rendered template.
- `MAX_SIMULTANEOUS_FS_READS` defaults to 100 and limits concurrent map listing reads across requests.
  A disk walk holds one slot. Each S3 listing uses up to eight slots within this shared limit.
  Listings skip invalid WAM files after migration. Copy and move reject nested destinations before writing.
- On same-tab replacement, the Admin receives `MemberLeave` before the next `MemberJoin`.
  The old socket receives code 4000 with a replacement reason that omits the user identifier.
- Installation statistics require explicit opt-in in Rust. TypeScript enables them by default.
  With `ENABLE_TELEMETRY=true` and a non-loopback `PLAY_URL`, the server posts the version and play URL
  at startup and every 24 hours. It includes `ADMIN_API_URL` and `SECURITY_EMAIL` when configured.
  The destination is `/api/telemetry` on `TELEMETRY_URL` (default `https://stats.workadventu.re`).
  An empty or invalid collector override disables the post instead of selecting the default.
  Loopback play hosts, including IPv4-mapped loopback addresses, are excluded.
  Delivery failures go to backend Sentry with a fixed description and HTTP status
  when available. A loopback HTTP fixture checks the startup payload and a second
  fixture verifies that the event excludes the email, URLs and collector response.

### Runtime checks

`tools/check-image.sh IMAGE ARCHITECTURE` runs before the multi-architecture manifest is assembled.
It checks the Docker architecture, verifies that a frontend without the pinned protocol metadata
keeps readiness at 503, installs a matching template, signs in anonymously and loads the map UI
JavaScript. The native AMD64 run used the production Dockerfile. The ARM64 run used a cross-compiled
release binary with an ARM64 Debian filesystem and an explicit QEMU entrypoint.

With a stand-in Compose base, the Go model was unchanged. The Rust project selected its own
Traefik constraint, images and volume. The ARM64 server ran with the rendered Rust environment,
Redis, a compiled Vite index and HTTP fixtures for Admin capabilities and room access. The check
covered readiness, the protocol hash, `/me`, the WebSocket port's HTTP ping, map health and a TCP
connection to the Room API port. No database migration or SaaS deployment was performed.

On Linux the server samples process CPU time every 100 ms across the available logical CPUs.
Above `CPU_OVERHEAT_THRESHOLD` (default 80 percent), it suppresses intermediate positions while
preserving viewport updates and stopped positions. With a zero threshold, suppression starts at the first
positive whole-percent sample and ends when usage rounds to zero. Rate-limit denials are counted separately.
A one-CPU release container with a one-percent test threshold logged both suppression and recovery
during a burst of 300 anonymous logins. Other operating systems retain the per-session limiter alone.
Admin capacity errors keep the
retry delay and button. Invalid access variants produce `ROOM_ACCESS_VALIDATION` before a join.

## 9. Écarts volontaires (gardés)

- Une commande d'édition qui casse la structure de la WAM est refusée et ne change rien (map-storage la garde en
  mémoire).
- `/upload-endpoint` garde le port de l'en-tête `Host` (Express le perd : `map_storage_upload:185` échoue en TS).

## 10. Exigences de déploiement du socle (dev-socle 1b99c02f3, aide extérieure : socle)

| Exigence | État | Prochaine action |
|---|---|---|
| WebSocket aussi sur 3001 (`PUSHER_WS_PORT`) | `validé` with a separate listener on 18905 and the compiled frontend | Verify ingress on a cluster. |
| map-storage sur 3002, actif par défaut | `validé` with `SERVER_MAP_STORAGE_PORT=18903` serving `/maps/empty.wam` and Helm rendering | Verify the deployed Service. |
| `PATH_PREFIX` de map-storage (`/map-storage` en single-domain) | `validé` | test `map_storage_lives_under_path_prefix…` |
| Room API gRPC sur 50051 (`ROOM_API_PORT`) ; pas d'uploader (3003 retiré) | `validé` (room-api 5/5) | room-api |
| `/ping` liveness, `/ready` readiness (503 avant le gabarit), `PROMETHEUS_PORT` | `validé` | — |
| `workadventure-server healthcheck` | `validé` | The CLI integration test checks both port settings. Only HTTP 200 with the exact body `pong` passes. A different service returning `OK`, a redirect to a working endpoint and HTTP 503 with `pong` all fail. |
| gabarit et fichiers du front depuis `ASSETS_INTERNAL_URL` | `validé` (stacks du socle) | — |
| `apiVersionHash` exposé pour le contrôle du pipeline SaaS | `validé` | `GET /api-version` (texte ; 503 until a hash is pinned or learned from the frontend), test `…the_protocol_hash_is_exposed` |
| Protocol version across builds | Verified | `server-rust/tools/check-api-version.sh` checks that TypeScript and Rust agree after repeated builds and detect a protobuf change. |
| Build contexts `protos`, `pusherdata` and `mapui` | `validé` | Build `ui-export` first as shown in `server-rust/Dockerfile`. CI and rehearsals pass its output to the production target. |

### Listener verification

Helm 3.17.3 rendered the locked chart with `server.enabled` both on and off, at default and
custom ports. The Rust Deployment sets the ports explicitly so inherited ConfigMaps cannot
silently change its listeners. The internal map URL uses the Service port, which can differ from
the map listener. To inspect a custom rendering from `contrib/helm` with dependencies installed:

```sh
helm template probe . --set server.enabled=true,front.enabled=true,play.service.port=18900,play.service.wsPort=18905,server.mapStoragePort=18903,mapstorage.service.port=18907,mapstorage.secretEnv.AUTHENTICATION_PASSWORD=fixture
```

Run `python3 server-rust/tools/check-helm.py` from the repository root with Helm 3, PyYAML and
the locked chart dependencies installed. The check renders both workloads with and without
persistent maps, and with LiveKit disabled, generated or explicitly configured. It also checks
an operator-managed mount. With the chart-managed PVC, Rust uses the existing map-storage
ownership initializer and the Recreate strategy. This can interrupt service during upgrades.
A custom `play.extraVolumeMounts` entry at `/maps` retains its existing ownership and strategy.

With `server.enabled`, the chart requires a front source: `front.enabled`, or `ASSETS_INTERNAL_URL`,
`ASSETS_URL` or `FRONT_ASSETS_DIRECTORY` in the chart values. External ConfigMaps and Secrets cannot be
inspected and are accepted. If they contain no front source, the server logs an error at startup, `/ready`
and pages return 503. The server excludes these startup responses from error reports.

The play pod also takes `extraVolumes` and `extraVolumeMounts` from `back` and `mapstorage`. Different entries
with the same volume name or mount path are rejected. A `persistentVolumeClaim` in `mapstorage.extraVolumes`
selects Recreate, and other shared volume types keep RollingUpdate. Empty `mapstorage.env` and
`mapstorage.secretEnv` values are left out, so they do not replace a back setting such as `SENTRY_DSN`.
A key in `commonEnv`, such as `MAX_PER_GROUP`, still wins over `back.env` in this mode. Set it in `play.env`.
Resources, security contexts and scheduling come from `play` only.

`python3 server-rust/tools/check-deploy.py` checks that the release workflow publishes every WorkAdventure
image that the chart and Compose files pull by default, and that the Rust Compose overlays pass every back
and map-storage setting the server reads. The CI job `continuous-integration-deployment` runs it with
`check-helm.py`. CI keeps publishing the TypeScript play, back and map-storage images until that path is
retired. Change the chart and `docker-compose.prod.yaml` defaults in the same change, or the check fails.
The new job and the restored release jobs have not run on GitHub Actions yet.

The separate Colab process check used HTTP 18900, WebSocket 18905, maps 18903 and Room API
18904. All five Chromium Room API cases passed. Compose aliases were checked against the
Traefik labels. No Kubernetes resources were deployed.

## 11. Ports from master

One row per TS change ported after the merge of master (`ba54d9b1c`). The behaviour is ported, not the code.

| TS commit(s) | Behaviour | State | Proof | Difference from TS |
|---|---|---|---|---|
| `67bce3877`, `59a1ade94`, `370a0c86d` | refused entity edit: error to the sender only, neither applied nor broadcast; rights at the top-left corner, of the stored position and of the destination; uploads need editor access (map edit or an area one writes to) | `validé` | tests `a_zone_editor_neither_pulls_an_entity_into_their_zone_nor_edits_one_outside_it`, `only_someone_who_edits_somewhere_may_upload`, `an_upload_without_editor_access_is_refused_to_its_sender_only_and_writes_nothing` | the entity size the client sends is no longer carried by `Edit` at all, so no check can use it; `370a0c86d` (front-side width/height swap) has nothing to port: the server checks a point |
| `94fd55000` | `NODE_ENV` is no longer sent to the front in `window.env` | `validé` | test `window_env_has_real_types_and_no_undefined_keys` | `/server.json` uses the build version independently of `NODE_ENV`. |
| `576bcb9df`, `7dfe35f32` | `/service-worker-dev.js` and `/notification-service-worker.js` are no longer proxied to the front container; only `/service-worker-prod.js` is | `validé` | test `only_the_page_service_worker_comes_from_the_front_container` | — |
| `337a32598`, `c7b707596` | OIDC login forwards `OPENID_ACCESS_TYPE`. Before contacting Admin, `/me` renews refused access tokens and reloads the provider's username, locale and tags. Logout revokes both tokens. | `validé` with a loopback provider | `an_expired_openid_access_token_is_renewed_before_the_admin_call_with_fresh_claims_and_revoked_on_logout` covers rotation and migration without rotation. | Rust reads the pusher's signed refresh claim. Switching back to TypeScript after renewal can require a new login. |
| `70d0a91b3` | the messages a player sent before leaving are handled before it leaves (the back lost the last variable write queued behind a slow handler); an admin socket is not added to a room it already left | `validé` (already guaranteed, no code change) | test `what_a_player_sent_before_leaving_is_handled_before_it_leaves` (red when the session stops on the end of the transport before reading its inbox) | a session reads its inbox to the end (biased `select!`; the reader queues each frame before it reports the transport closed), and one room actor takes that session's commands in order, so the leave comes last; a refused write retried after a map reload keeps its session and still applies. Admin socket: it awaits each `AdminListen` before reading its next frame, and its event receiver dies with it, so a listen handled after it ended can deliver nothing and its sender is pruned at the next event |
| `29ca20878` | a watcher that left while its watch was pending is not registered again | `validé` (already guaranteed, no code change) | test `a_watch_that_arrives_after_its_user_left_registers_nobody` | there is no pusher-to-back round trip: one space actor takes join, watch, unwatch and leave in the order the session sent them, and a watch from a user who is no longer a member is a no-op |
| `ef1f19eba` and subsequent changes | The Admin response at `/api/livekit/credentials` enables recording per world. The server checks track ownership and source. Bubble and area meetings write Ogg tracks and a timed manifest under `auto-recordings/` in the LiveKit bucket. | `partiel` | `shutdown_keeps_tracks_with_slow_stops_and_waits_for_manifest_uploads` and `a_short_bubble_can_lose_its_microphone_while_egress_is_starting`. Chromium, LiveKit and RustFS checks above. | Verify world opt-in with the real SaaS Admin. |
| `8bc544ce0f` | an "open file" upload or delete whose property id holds `/` or `\` is refused; with `USE_DOMAIN_NAME_IN_PATH` the editor's files (open file documents, custom entity images and their `entities.json`) are written and deleted in the folder of the map's world, where map-storage serves them | `validé` | tests `an_uploaded_file_stays_in_its_folder_whatever_the_client_names`, `the_editor_files_of_a_world_stay_in_its_folder` | the path is built in `wa_core::wam::uploaded_file_path`; the storage also refuses any `..` component. The world folder was a gap of this port, not of TS: the editor wrote at the storage root, shared by every world, while serving read from the host's folder |
| `95f0b95567` | a "play audio" sound uploaded from the map editor (mp3, ogg, wav, m4a, flac) is stored as a public map asset, `assets/sounds/<name>-<propertyId>.<ext>`, in the map's world folder; map-storage serves it without a token, with the type of the TS `mime` package (`audio/mpeg`, `audio/ogg`, `audio/wav`, `audio/mp4`, `audio/x-flac`) and answers a `Range` (206, `Accept-Ranges: bytes`, 416 past the end), which Firefox needs for audio; an uploaded file (`name` of an open file, `audioName` of a play audio) is deleted once its property no longer uses it: property, area or entity gone, file removed, replaced, or swapped for a URL | `validé` | tests `an_uploaded_sound_is_a_public_map_asset_that_firefox_can_play`, `an_uploaded_sound_goes_once_its_property_stops_using_it`, `deleting_an_area_or_unlinking_a_file_names_the_private_files_to_remove`, `a_single_byte_range_is_answered_as_send_does` | the files to delete are computed in `wa_core::wam` while the edit applies, from the name and property id as TS does (no longer from the link), then removed by the room's I/O task before the next command; a property id the upload would have refused deletes nothing instead of failing the edit. Disk and S3 combine contiguous ranges and serve disjoint ranges in full. If-Range accepts an exact Last-Modified date or a strong S3 ETag. Weak or stale validators select the whole file. |
| `e2c5f174df` | `UploadFileMessage.kind` (`UploadedFileKind`: Document, Sound) says what an uploaded file is for: it goes to that kind's folder (`private/files`, `assets/sounds`) only if its extension is one of that kind's formats; a format the kind does not accept and a kind this version does not know are refused; deleting takes the kind from the property type (open file, play audio) | `validé` | tests `each_kind_of_upload_has_its_folder_and_formats`, `an_uploaded_sound_is_a_public_map_asset_that_firefox_can_play` | prost generates `UploadedFileKind` from messages.proto at build; the protobuf-free core has its own `FileKind`, which the server maps the generated enum onto (an unknown value fails `try_from`), with the folder and formats of `UPLOADED_FILE_FORMATS` (the front's `accept` strings stay in the front) |
| `0916db2221` | a member tells the others which devices their status holds off: `SpaceUser.cameraHeld` and `microphoneHeld` are two more fields a client may update on itself, relayed to the watchers like `cameraState`; a space joined after a status change starts from the player's latest status | `validé` | tests `a_member_tells_the_others_which_devices_their_status_holds_off`, `the_devices_a_status_holds_off_cross_the_wire_both_ways` | the status part needed no code: the session already keeps the latest status of `setPlayerDetailsMessage` and gives it to every space it joins (TS had to add it to the pusher's socket data) |
| `ddbe245a84` | an admin's announcement (`playGlobalMessage`) reaches the players with its sender's name and Woka, whether it went to the whole world, and the place its "Join" button leads to (`PlayGlobalMessage.joinUrl`): that place is resolved against the sender's room and kept only if it stays on the sender's origin, emptied otherwise; a text of the admin API (`POST /message`) is sent with the type `message`, the only one the front displays, and no sender | `validé` | tests `an_announcement_only_leads_to_a_place_of_the_senders_site`, `an_admin_speaks_to_the_room_and_previews_a_ban_by_ip`, `a_message_of_the_admin_api_is_one_the_front_displays` | no pusher-to-back hop: the session builds the `SendUserMessage` once and each room's actor fans it out. The origin check uses the `url` crate's origins (as `room_map.rs` already does), where an opaque origin (`javascript:`, `data:`) never equals another; a sender room URL that does not parse gives no place instead of an exception |
| `d7c69a98ec`, `c20de6fdec` | Screen annotations and presenter effects | `validé` (Rust and Chromium) | `space_relays_transient_screen_events_but_persists_only_authorized_annotations` and all three cases in `tests/tests/screenAnnotation.spec.ts` | CI regenerates the shared base. Rust handles annotations separately to preserve insertion order. |
| `ee1b6b3996` | `AvailabilityStatus.IDLE = 14`: the front sets it when it has not seen the user for a while; relayed as is, and an idle player still joins bubbles (it is not a silent status) | `validé` (already guaranteed, no code change) | test `a_silent_player_stays_out_and_leaves_when_going_silent` | statuses travel by their wire code, so a new one needs no code; only the named constant `Availability::IDLE` was added |
| `8e7aa3a129` | The Admin can override the WebRTC user threshold with `maxUsersForWebrtc`. Missing or null values retain `MAX_USERS_FOR_WEBRTC`. | `validé` with an Admin fixture | `a_worlds_own_threshold_replaces_the_servers`, `livekit_recovers_world_credentials_when_a_later_join_needs_media`, `livekit_recovers_world_credentials_on_cpu_limitation` | Verify against the deployed Admin. |
| `003064ecb` (#7134) | `MATRIX_ADMIN_ACCESS_TOKEN` used as-is for Matrix admin calls (no password login, takes precedence over `MATRIX_ADMIN_PASSWORD`, enables `enableMatrixChat`, not retried on 401/`M_UNKNOWN_TOKEN`); unused `setNewMatrixPassword` (`684321def`) already absent | `validé` | test `admin_access_token_skips_login_and_does_not_retry_when_rejected` (`matrix.rs`), `map_details_reflects_bypass_app_onboarding_url_and_matrix_access_token` (`local_admin.rs`) | — |
| `38b4ad27e` (#7169) | rejected WebSocket upgrade carries `lastReceivedNonce` and numbers its error frame `(lastReceivedNonce ?? 0) + 1`, running version/auth/admin checks before refusing unretained resumes with `1008`; a resume that passes them takes over the retained session of the same user (a renewed JWT); `lastReceivedNonce` is read as `Number()` reads it (`13.0`) and the next nonce wraps as a uint32 | `validé` | tests `new_version_rejection_matches_the_workadventure_payload`, `rejected_resumed_upgrade_sends_nonce_after_last_received_over_websocket`, `an_upgrade_is_refused_for_each_reason_the_pusher_has`, `a_renewed_token_resumes_its_own_users_connection` (`ws.rs`) | malformed `lastReceivedNonce` rejects at query parse with nonce `1`; the hexadecimal, octal and binary forms `Number()` also reads are refused |
| `90ad89600` (#7144), `fc1c267bb` (#7098), `40546607b` (#7085), `468cf34f8`, `4e17af0bf` (#7143) | `BYPASS_APP` (fallback `BYPASS_PWA` when unset; an empty `BYPASS_APP` is false) and `ONBOARDING_START_DELAY` (default `30`) in `window.env`, plus `DESKTOP_APP_*`; `bypassApp` and `onboardingUrl` in local `/map` without default `metatags`; analytics catalog synced with onboarding/annotation/status events | `validé` | tests `window_env_has_real_types_and_no_undefined_keys` (`front/mod.rs`), `map_details_reflects_bypass_app_onboarding_url_and_matrix_access_token` (`local_admin.rs`), `real_answers_fit_and_broken_ones_do_not` (`admin_types`), `the_app_and_onboarding_settings_are_read_as_the_pusher_reads_them` (`config.rs`) | invalid `BYPASS_APP`, `BYPASS_PWA`, `ONBOARDING_START_DELAY` (digits only) and `ONBOARDING_URL` (URL or path) stop the startup, as the pusher's zod does |
| `626f8b7e5` | `OPENID_LOGIN_BUTTON_PROMPT` merged with `OPENID_PROMPT` (deduplicated; default `select_account` for Google/Microsoft, `login` otherwise); sent only when `manuallyTriggered=true` on `/login-screen` | `validé` (unit) | tests `login_button_prompt_defaults_by_issuer_and_merges_without_duplicates`, `login_screen_sends_login_button_prompt_only_when_manually_triggered` (`oidc/mod.rs`) | — |
| `db5dcf99b`, `408b4367d` | `/openid-callback` handles `error=login_required` / `error=access_denied` by clearing auth cookies and returning to `playUri` or the validated `desktopAuth` loopback callback (`?error=...`); no `desktop=true` flag on the authorize URL | `validé` (unit) | test `openid_callback_returns_to_world_or_desktop_on_login_required_and_access_denied` (`oidc/mod.rs`) | — |
| `2682fbd0f`, `e75313907` | opt-in `OPENID_RP_INITIATED_LOGOUT` (default `false`): stores `oidc_id_token` (`HttpOnly`, `SameSite=Lax`, `Path=<pusher>/logout`, max 3000 bytes, 30d), `/logout` ignores JWT expiry and redirects to `end_session_endpoint` with `id_token_hint`, `client_id`, `post_logout_redirect_uri`, `state` (plus desktop callback handling); `/logout-callback` verifies `logoutState` and `playUri` domain | `validé` (unit) | test `rp_initiated_logout_redirects_and_checks_state_when_enabled` (`oidc/mod.rs`), `logout_answers_an_error_instead_of_redirecting_for_a_token_this_server_did_not_sign` | An expired signed token still signs out. A token that this server did not sign gets 401, and TypeScript returns 500. Neither redirects. |
| `857d2152b` | `matrix_local_part` claim from verified OIDC `id_token` passed as `localpart` on `/matrix-callback`, forwarded as `matrixLocalPart` on the room URL | `validé` (unit) | test `matrix_callback_forwards_localpart_as_matrix_local_part` (`oidc/mod.rs`) | — |
| `ec864ed41` (#5218) | `ROOM_API_BIND_HOST` with fallback to `GRPC_BIND_HOST` (empty treated as unset, default `[::]` dual-stack; accepts IPv6 with or without brackets, IPv4 and hostnames) used for the `ROOM_API_PORT` gRPC listener | `validé` (unit) | test `grpc_bind_host_defaults_to_ipv6_unspecified_and_accepts_ipv4_and_brackets` (`config.rs`) | — |
| `f1d775ce4` | map-storage 404 responses (`serve`) set `Cache-Control: no-store` so retrying an uploading entity image does not hit a cached 404 | `validé` (unit) | test `missing_file_returns_404_with_no_store_cache_control` (`map_storage/read.rs`) | — |

## File rights of editors without map rights

Both servers apply these rules. `upstream/master` does not.

- These editors can upload new files whatever their position. Replacing a stored file requires
  write access to every entity that uses it, and is refused when an area or another map of the
  world uses it. After a WAM is duplicated with the same property IDs, its editor has to attach
  a new property instead of replacing the file.
- They can attach a private document when the entity already links to it, when this map links to
  it and no area here that uses it withholds it from them, or when no other map of the world uses
  it. Only the link of an `openFile` property counts as already giving access, the rule that
  downloads apply. Public files, sounds included, are not restricted.
- For refusals and replacements, a match by name and ID or by link counts as a use.

In map-storage, attachment rights, read tags and the download route share one definition of the
file that a URL serves (`decodeServedPath`). A raw plus is a space there, while the Rust private
file route reads it as a plus. The editor builds links with `encodeURIComponent`, so its links are
unaffected. Tests are in `tests/bots/attachment_rights.rs`, `s3_maps.rs`,
`MapStorageServer.test.ts` and `FileFetcher.test.ts`.

Deleting an entity from a stored WAM without an `entities` object is refused with the schema
error and the room continues, as in TypeScript.

## Screen annotations (`efb70df99d`)

When a speaker stops broadcasting and sharing or leaves, remaining members receive the
floor patch first and the annotation patch second. Filtered watchers then receive the
speaker removal. The `broadcast_cleanup_patches` test covers both transitions.

The Chromium suite ran against the Rust server and the compiled frontend with a fixture Admin,
two players in a P2P bubble and a synthetic shared screen. It verified that both participants
saw the same strokes, viewers could leave drawing mode and pointer highlights faded without
creating saved elements. Regenerating the base JSON schema and Rust types produced no diff.

The server validates writes, attributes each element to its sender, limits each share to 500 elements and clears annotations when sharing ends. Drafts and presenter effects are transient. The Rust state flattens the generated base alongside the annotation types in `crates/core/src/space_state/annotations.rs`.

### Broadcast resubscription, recording callbacks and copied audio

- A viewer receives the current media strategy before peer negotiation or a LiveKit
  invitation on each subscription. Inactive listeners skip strategy changes.
  The WebSocket regression is
  `broadcast_resubscription_announces_the_strategy_before_webrtc`.
  The frontend keeps its peer on repeated announcements and releases stale peers
  when a viewer misses finalization. The Space test uses a mock WebRTC peer.
- Incomplete world credentials allow a later lookup to recover. LiveKit RPCs
  accept WebSocket signaling URLs. The opt-in Admin tests use a disposable
  LiveKit room. A signed recording callback after teardown preserves missing
  protobuf filenames as empty strings in the Admin request.
- Copying audio preserves literal plus signs in the saved URL. The playback
  regression serves different content under the space and plus variants and
  checks the bytes returned by HTTP.

### Broadcast admission, Room API dispatch and map settings

- Joining a broadcast as an inactive viewer delivers space state. When the
  viewer subscribes or takes the stage, a threshold crossing announces LiveKit
  before the invitation, with no intermediate WebRTC connection. The core
  regression covers both paths and an inactive viewer reporting CPU pressure.
  Leaving without watching or publishing cannot promote an ongoing WebRTC call.
  The browser clears the active speaker list once when it destroys the LiveKit room
  so that stale speaker priority does not carry over to WebRTC.
- The Room API acknowledges `broadcastEvent` after dispatch to room listeners
  and sessions. This does not guarantee client receipt. An absent room stays
  absent. Closing a full mailbox while the RPC waits returns `UNAVAILABLE`.
- Omitted megaphone and recording settings, including protobuf values with no
  kind, clear the settings block for undo. Explicit null fails validation and
  leaves both the WAM and its command cursor unchanged.

### Media delivery during audience changes

To repeat the browser check, run the compiled frontend with the Rust server,
a disposable LiveKit instance and `MAX_USERS_FOR_WEBRTC=2`. Use isolated
Chromium contexts with synthetic cameras and microphones. On the empty E2E
map, link a listener area to the **ID** of a speaker area without audience
feedback. Keep players outside proximity range.

1. Put Alice on stage and Bob in the audience. Verify Bob receives WebRTC media.
2. Add Eve to the audience. Check LiveKit media for Eve and, after the old peer
   closes, Bob. Eve should receive LiveKit as her first strategy.
3. Move Bob out of the area and back. Verify media on the new LiveKit connection.
4. Close Eve's context. After the 20-second fallback and 5-second finalization
   windows, verify Bob receives media with no open LiveKit signaling socket.

At each step sample inbound audio bytes and video frames decoded twice on
connected peers. Also check that frame counts advance on playing video elements
whose track IDs belong to those peers. These checks establish delivery after
each transition. They do not measure the duration of any interruption.

The client tests in `play/src/front/Space/tests/Space.test.ts` cover stale
peer removal and the two arrival orders of a screen track and a promotion.

### LiveKit teardown after fallback

After finalizing a move to WebRTC, the server allows one second for clients
to disconnect before deleting the old LiveKit room. Reentering LiveKit in
that interval reuses the room and cancels deletion. The final member leaving
closes the room immediately. The grace period is bounded and does not wait
for a client acknowledgement. The fake-clock tests in `crates/core/tests/space.rs`
cover expiry, reentry and last departure.
