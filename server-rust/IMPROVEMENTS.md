# Qualité : revue du code Rust (17/10)

Les questions posées par Yannis via le socle, appliquées à ce code. Ce qui était simple ou touchait la sécurité est
corrigé (avec le commit) ; le reste est noté ici, avec la raison et la prochaine action. Lien depuis `PARITY.md`.

## Corrigé

| Point | Ce qui a été fait | Preuve |
|---|---|---|
| SSRF, « embeddable website » | Le serveur ne demande jamais une adresse privée (loopback, RFC 1918, ULA, link-local dont 169.254.169.254, CGNAT, multicast, documentation) : un résolveur DNS qui ne rend que les adresses publiques (le contrôle se fait à la connexion, un nom re-pointé entre-temps est refusé), une politique de redirection qui ne suit pas une adresse privée littérale. Un site d'un réseau privé est répondu « intégrable » sans être demandé : c'est le navigateur de l'utilisateur, pas le serveur, qui le charge. | test `private_networks_are_never_asked` ; `scripting_open_cowebsite` vert |
| OpenID | `id_token` vérifié : signature (JWKS du fournisseur, ou secret client pour HMAC), `iss` (issuer découvert), `aud`, `exp` (60 s de marge), `nonce` envoyé par ce serveur. Le verifier PKCE et le nonce voyagent dans un cookie scellé AES-256-GCM (clé dérivée de `SECRET_KEY`). Le `state` est exigé (avant : vérifié seulement s'il était présent). Vérifié côté admin SaaS : le fournisseur (`ronvanderheijden/openid-connect`) recopie le `nonce` et signe en RS256. | test `an_openid_login_needs_a_signed_id_token…` (bon nonce, mauvais nonce, cookie modifié, sans state) ; `oidc.spec` 2/2 contre le fournisseur de la stack |
| Erreurs avalées | Audit de `crates/server/src` (sous-agent Sonnet, ~45 envois à un acteur parti jugés bénins). Corrigé : un fichier JSON stocké illisible ou corrompu n'est plus traité comme absent puis **écrasé** (perte de données) : la modification est refusée et journalisée ; lectures disque, suppression d'asset, répertoires et WAM illisibles, ban refusé par l'admin, tags de room, révocation OIDC, lecture Redis de l'uploader, carte injoignable : journalisés. | test `a_corrupt_json_file_is_never_written_over` |
| Map storage JSON PUT and PATCH | `application/json` and `application/json-patch+json` accept objects and arrays up to `BODY_PARSER_JSON_SIZE_LIMIT` (default 100 MiB). Oversized bodies return 413. PUT also accepts multipart and binary uploads under `MAX_UNCOMPRESSED_SIZE`. | `wam_put_and_patch_apply_the_json_parser_limit_only_to_json_requests` |
| Dépendances | `cargo deny check` vert : rustls 0.23.46 (4 avis RUSTSEC-2026-0346 à 0349), licence SPDX `AGPL-3.0-only`, plus de version `*`. `cargo machete` : aucune dépendance inutilisée (celles du code protobuf généré sont déclarées). | job CI |
| Routes de debug du back | `GET /dump?token=` (rooms et joueurs, `[{roomUrl, users}]`), `POST /debug/close-space-connection?spaceName=&token=` (400 sans nom, 500 pour un space inconnu, 200 sinon). The Rust endpoint retires the named space actor and notifies every member, including publishers without a watch. The browser rejoins over the existing room socket and restores streaming roles and watches. | `the_debug_routes_of_the_back_answer_with_its_token`, `closing_a_space_notifies_watchers_and_publishers_and_allows_a_fresh_join`, `scripting_spaces.spec.ts` |
| Style | `rustfmt.toml` à 120 colonnes (comme Prettier côté TS), tout reformaté, `cargo fmt --check` en CI. | job CI |

## Vérifié, rien à changer

- **Assets relayés depuis le conteneur front** : la réponse amont n'est recopiée que pour une liste blanche
  d'en-têtes (`Content-Type`, `Cache-Control`, `ETag`, `Last-Modified`, `Expires`) ; ni `Access-Control-*` ni
  `Set-Cookie` ne ressortent.
- **TLS** : `reqwest` avec rustls et `rustls-platform-verifier` (magasin du système ; sous Linux
  `rustls-native-certs`, qui lit `SSL_CERT_FILE`). Aucune option « insecure » dans le code.
- **Le cœur** ne dépend que de `serde`, `serde_json`, `indexmap`, `unicode-normalization` et `regex` : ni transport, ni protobuf, ni HTTP, ni Redis, ni
  adaptateur. Les ports sont déclarés dans le cœur (`room::Sink`, `space::SpaceSink`, `room::Clock`) ; l'horloge
  est injectée (retour WebRTC après 20 s et finalisation après 5 s testés sans attendre). Les réunions analytics
  sont calculées dans le cœur (`meetings.rs`, le temps en paramètre) ; l'envoi est dans l'adaptateur.

## Fait dans la deuxième passe (17/10)

| Point | Ce qui a été fait | Preuve |
|---|---|---|
| Biais de migration : `logic.rs` | Découpé par famille : `logic/mod.rs` (routeur, entrée en room, déplacements), `moderation.rs`, `spaces.rs`, `queries.rs`, `analytics.rs`. Le `match` de la session ne fait plus que router. | `verify.sh`, specs de non-régression |
| Biais de migration : `room_actor.rs` | L'état de la room est une struct (`RoomActor`), chaque commande une méthode ; familles dans `room_actor/social.rs`, `admin.rs`, `variables.rs`, la carte dans `map_file.rs`, l'envoi aux sessions dans `fanout.rs`. `mod.rs` : 1 266 → 633 lignes. | idem ; `scripting_follow` échoué une fois en lot puis 2/2 seul |
| `serde_json::Value` pour les réponses de l'admin | Types générés des schémas zod que lisent le pusher et le back (`tools/gen-admin-types.sh` : zod → JSON Schema → cargo-typify, régénéré en CI). Réponses typées : A6, A12-A15, A17, A18, A24. A2 et A3, relayées presque telles quelles au front, sont validées par le schéma (au lieu d'heuristiques) ; une réponse qui ne colle pas est refusée et journalisée, comme le `parse` de zod. Deux écarts de traduction corrigés à l'extraction : `undefined` (`{"not": {}}`) retiré, objets ouverts (zod retire les clés inconnues, il ne les refuse pas). | test `real_answers_fit_and_broken_ones_do_not` ; `wamUrl` de A6 n'est pas dans le schéma : retiré comme zod le fait |
| Bibliothèques de référence | S3 par `aws-sdk-s3` (liste v1 paginée, suppression, URL présignées sur le CDN avec `response-content-disposition`, que `object_store` ne sait pas faire). LiveKit par `livekit-api` (jetons, salles, arrêt d'egress, webhooks vérifiés par le SDK). Exception : `start_room_composite_egress` du SDK ne transmet pas le webhook propre à l'egress, que le back envoie ; la requête est le type du SDK (`RoomCompositeEgressRequest`), envoyée en Twirp protobuf avec un jeton du SDK. | tests unitaires ; livekit, recording, screensharing : 10/11 en lot (`recording:62` lent en lot, 2/2 seul) |
| Couverture | `ws.rs` 56 % → 80,8 % (refus d'upgrade un par un, écrans d'erreur de l'admin) ; commandes réservées aux admins testées (`kickOffUser` et `mute` forcé seulement par un admin). | tests `an_upgrade_is_refused_for_each_reason…`, `only_an_admin_kicks_and_forces_a_mute…` |

## Rapport Codex, §5.3 (Rust)

| Priorité | Sujet | État |
|---|---|---|
| P0 | `room_actor` : I/O attendue dans une commande | **fait** (Jalon 6) : I/O dans des tâches, commandes d'édition dans l'ordre, sauvegardes versionnées ; test rouge avant, vert après |
| P1 | Space membership | Indexed in join order. See [the membership measurements](#space-membership) for the cost of preserving order on removal. |
| P1 | Space state copies | Empty hand and floor lists skip the teardown copy. Queries that change the state still generate a patch from the previous and next values. |
| P1 | Watcher lists | Spaces without watchers skip the recipient scan. Other spaces keep delivery in join order. |
| P1 | `map_storage/` : octets préparés hors verrou, commit avec génération | **partiel** : écritures versionnées par génération (une sauvegarde en retard n'écrase rien), écritures disque en `spawn_blocking` ; la sérialisation se fait encore sous le verrou d'écriture |
| P2 | Queues and slow connections | See [queue accounting](#queue-accounting-and-attachment-lookups) and the slow transport tests in [session.rs](crates/server/src/session.rs). |
| — | Remarques : un `await` ne laisse pas passer la commande suivante du même acteur ; les budgets ne bornent pas toute la mémoire | la première est la règle du guide (`docs/ADDING_A_FEATURE.md`) ; la seconde rejoint le §5.4 (admission, endurance, pics), **non fait** |

## À faire (noté, pas corrigé)

| Point | Constat | Proposition |
|---|---|---|
| `main.rs` | Câblage seulement (ports, admin, analytics, arrêt) ; l'arrêt propre (vidage analytics) y est écrit en ligne. | Rien d'urgent ; sortir l'arrêt dans une fonction si une autre file s'ajoute. |
| SSRF : carte d'une room | Gardée comme le TS, **décision produit** (cartes auto-hébergées sur réseau privé, traitées comme « locales »). | — |
| Couverture restante | `logic/spaces.rs` 15 %, `logic/moderation.rs` 20 %, `logic/queries.rs` 35 % : ces chemins sont prouvés par les specs Playwright, pas par des tests de scénario. | Tests de scénario au fil de Matrix. |
| Code mort | Pas de toolchain nightly pour `cargo udeps` ; `cargo machete` ne trouve rien. | `cargo +nightly udeps` en CI si l'équipe le veut. |

## Rust debt review on 2026-12-29

The scan covered the 19 files changed in the five commits ending at `f36abd80a`.
Paths below are relative to [the server source](crates/server/src). The tests exercise
local service doubles. Production recording traffic and external object stores remain separate checks.

| Priority | Location | Evidence and action |
|---|---|---|
| 1 | [Recording handoff](crates/server/src/space_actor/recording.rs#L66) | Repeating teardown after a confirmed start sent another StopEgress request in both Admin tests. The handoff now schedules one expiry and dispatches the queued stop once. Keep both callback orders in the regression tests. |
| 2 | [Map writes](crates/server/src/map_storage/mutate.rs#L185) | PATCH discarded write errors. The server now logs the cause and returns a generic HTTP 500 for denied writes. The S3 fixture distinguishes read denial, write denial and a missing map. |
| 3 | [WebSocket admission](crates/server/src/ws.rs#L673) | The original test reserved a semaphore permit directly. The revised test closes a real connection and checks readmission with retention disabled. It also checks the byte immediately below each shedding threshold. |
| 4 | [Space dispatch](crates/server/src/space_actor.rs#L490) | The 620-line event loop included provider RPC setup. The recording module now owns those calls. The [recording queue](crates/server/src/space_actor/recording.rs#L199) transfers deferred stops from a session ID to an egress ID and drains waiters on close. |
| 5 | [Actor registry](crates/server/src/registry.rs#L201) | Removed `forget_dead` from the unpublished server crate after confirming only tests called it in this checkout. The replacement test checks that normal exit unregisters the finished mailbox and leaves its sibling intact. External source consumers were outside the scan. |

### Earlier findings reconciled

- Actor panic and cancellation now release the registration and gauge contributions.
  The tests in [registry.rs](crates/server/src/registry.rs) also cover cancellation before
  the first poll and a predecessor draining after its replacement. In-memory state still disappears on panic.
- New room upgrades at capacity receive HTTP 503 with a five-second retry interval.
  A verified resume reuses its retained slot. See [PARITY.md](PARITY.md) for the limits and evidence.

### Remote verification

The recording module passed 24 unit tests and 35 bot scenarios. Map storage passed 22 unit tests and
41 S3 scenarios. The admission run passed three focused tests and the opt-in
`sustained_room_joins_release_session_and_resume_budgets` workload. It exercised 64 join and leave
cycles in each of four rooms and checked that both memory budgets returned to zero.
Formatting and Clippy passed on the tested server targets.

## Integrated review fixes on 2026-12-29

Eight reviewed branches were merged into `eval/server-rust`. [PARITY.md](PARITY.md) describes the resulting
behavior and names the tests. The TypeScript servers received the changes marked as shared.

| Area | Change |
|---|---|
| Transport | Slow consumers are judged by delay instead of queue size. A write timeout keeps the session resumable. The resume cache no longer affects admission. |
| Spaces | Remote participants have the same queue allowances as local ones. A manual recording retries missing LiveKit credentials. Private events are limited to those the front emits (shared). |
| Map storage | File replacement and attachment follow the editor's rights (shared). Downloads leave S3 capacity for saves and room loads. JSON Patch work is bounded. |
| Matrix | Room IDs are validated and encoded (shared). Area entry follows the current map. Interrupted invitations are withdrawn. |
| Login and rooms | Multi-tenant issuers and mixed key sets work. Rooms wait for their details and WAM before admitting players or variable calls. |
| Operations | Deliberate refusals are not reported as errors. Idle gRPC streams end at shutdown. Missing relay credentials fail visibly. |
| Deployment | The chart requires a front and carries back and map-storage volumes. CI checks published images and Compose settings. |

The private event restriction and the file rights rules are deliberate differences from `upstream/master` and
candidates for an upstream contribution.

### Follow-up on 2026-12-30

- WebSocket writes continue while the socket makes progress. A pending resume or close bounds the wait.
- Both servers keep linked uploads and check area access before opening a Matrix room. Upgrade the TypeScript
  back before the pusher because the pusher calls the new `opensChatRoom` RPC.
- The pusher removes a cancelled space query by its own ID and releases completed queries on error.
- The gateway forwards client error statuses from the room owner except for internal relay authentication failures.
- Without a front template, pages and `/ready` return 503 without reporting an exception.

The integrated branch passed the Redis, Synapse, LiveKit and RustFS checks, including mixed
Rust and TypeScript visits and player variables.

### Queue accounting and attachment lookups

- The Rust server counts a shared immutable broadcast larger than 64 KiB once across outgoing queues.
  Each recipient still has its own backlog limit. Independent allocations, snapshots, replaceable
  updates and replay buffers keep their own charges. The counter measures queued payloads, not process RSS.
- Rust and TypeScript index the requested attachment paths during an edit. The TypeScript copy test
  previously listed the world four times and now lists it once. Both servers rebuild the index for the
  next edit because another writer can change a map on disk or in the bucket without notifying this process.
  A single edit can still require reading every other map in the world.

### Space membership

The core uses an ordered index to find a member by ID. Removal shifts the remaining entries
to keep join order visible to subscribers. Leaving and rejoining puts the member at the end.

| Operation | Before | After |
|---|---:|---:|
| 10,000 joins | 302.66 ms | 7.46 ms |
| 10,000 lookups in permuted order | 156.39 ms | 0.93 ms |
| 5,000 alternating departures | 233.39 ms | 196.17 ms |

Medians of six samples per version on one pinned CPU of the shared Linux builder. The order
was baseline, candidate, candidate, baseline, with three samples per run. The baseline used
the same measurement on `cf540e71b` and the candidate used `016e9fdfd`. The test uses an
in-memory space with no subscribers and checks the remaining member order. It excludes
WebSocket delivery, media setup and fan-out to active watchers.

Run from `server-rust` with `cargo test --release --locked -p wa-core --test space measure_space_membership -- --ignored --exact --nocapture`.
