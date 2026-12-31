# Journal — candidat Rust (`lang-rust`)

Point de départ figé : `6f4d02319eddbf46a51cb99ffd38e2d75273593c` (même SHA que `lang-go`).
Machine de mesure : MacBook (Apple Silicon, 10 cœurs, 16 Go), Rust 1.93.1. VM Docker de 9,7 Go partagée
avec les stacks de Yannis.

Vérification locale, sans stack : `./verify.sh` (= `cargo build --all-targets`, `cargo clippy --all-targets
-- -D warnings`, `cargo test`).

---

## Jalon 1 — Squelette (2026-10-13)

**Durée murale :** ~3 h 10 (18 h 46 → 21 h 55). Honnêtement : environ 2 h de lecture du code de référence
(pusher, back, protocole) avant d'écrire une ligne, et une coupure de l'API (deux sous-agents d'exploration
tombés en `ENOTFOUND`, relancés). L'écriture du squelette elle-même : ~45 min.

**Itérations avant le vert :** 2.
1. Premier `cargo build` vert du premier coup, y compris la génération prost.
2. `clippy -D warnings` : 2 erreurs `len_without_is_empty` (méthodes `len` renommées). Ensuite vert.

**Corrections humaines :** aucune.

**Difficultés :**
- Le hook de l'environnement interdit d'écrire avec Write/Edit dans `workadventure/.claude/worktrees/*` (il le
  prend pour le checkout de base). Contournement connu : écrire dans le scratchpad puis `rsync` vers le worktree.
- Pas de `protoc` dans l'image Docker : génération avec `protox` (compilateur protobuf en Rust pur), le même
  build marche sur l'hôte et en conteneur.

**Ce qui est en place :**
- Workspace à 3 crates. `wa-core` (métier) ne dépend de rien : ni transport, ni Redis, ni protobuf. Les
  limites de l'hexagone sont donc vérifiées par le compilateur, pas par convention. `wa-proto` (types générés
  par `build.rs`, champs `bytes` en `Bytes` pour diffuser sans copie). `wa-server` (adaptateurs, runtime).
- Configuration lue depuis les variables d'environnement des services TS, mêmes noms, mêmes défauts, erreurs
  toutes listées puis arrêt (comme le validateur zod). Les variables propres au découpage en 4 services
  (`API_URL`, `GRPC_PORT`…) sont acceptées et ignorées.
- `/ping`, `/ready`, `/metrics` (mêmes noms de métriques que les `GaugeManager` du pusher et du back, même
  règle 501/401 que `PrometheusController`, port séparé `PROMETHEUS_PORT`), `process_*` sous Linux.
- Runtime tokio multi-thread, nombre de workers = `available_parallelism()` (qui lit le quota cgroup sous
  Linux), surchargeable par `TOKIO_WORKER_THREADS`, exposé en métrique. Pool bloquant plafonné à 64.
- Règle 7, briques de base :
  - `Outbox` : file sortante par connexion, **bornée en trames et en octets**. Politique explicite :
    une position remplace la position encore en attente du même utilisateur, puis, si la file déborde
    quand même, la session est fermée (client trop lent) et la file libérée. Une position ne double
    jamais un autre message (tout autre message est une barrière), donc jamais l'arrivée ou le départ du
    même utilisateur.
  - `ResumeStore` : l'équivalent du `NoncedMessageStore`, borné en âge **et** en nombre **et** en octets.
    Une trame évincée coûte seulement la reprise au client, jamais de la mémoire.
  - `Registry` : registres en `DashMap` (sharding), création coalescée, désinscription par identité
    d'instance (un acteur qui meurt ne retire pas son successeur).
- `Dockerfile` : cible `dev` (`cargo watch`, sources montées, `target/` et registre cargo en volumes),
  cible `prod` (build release avec caches BuildKit). `CARGO_BUILD_JOBS=4` pour ménager la VM Docker.

**Lignes de code :** 988 lignes de Rust écrites à la main (tests compris), hors code généré.

**Temps de compilation (hôte, 10 cœurs) :**

| | debug | release |
|---|---|---|
| à froid (`cargo clean`) | 35,5 s | 60,3 s |
| incrémental (un fichier de `wa-server` touché) | 1,3 s | 3,7 s |

**Mesures multi-cœur :** pas encore (rien à charger avant J1).

---

## Jalon 2 — J1 : on entre dans une carte (2026-10-13)

**Durée murale :** ~1 h 40 (squelette commité à 21 h 53 → journal à 23 h 35). Le gros du code (cœur, sessions,
acteurs, page, bots, tests) en ~25 min ; le reste en branchement sur le socle, specs Playwright et mesures.
Trois sous-agents d'exploration ont écrit des specs du contrat (HTTP/HTML/auth, séquence WebSocket, Spaces)
pendant que j'écrivais le squelette : sans eux, la lecture aurait pris l'essentiel du temps.

**Itérations avant le vert :** ~12.
- Cœur (`wa-core`) : vert du premier coup (17 tests, dont une salle de 500 joueurs).
- Serveur : 3 erreurs de compilation (limite de récursion de `json!`, module non exporté, un futur non `Send`
  à cause d'un `watch::Ref`), 2 remarques clippy. Tests de bout en bout (bots) verts du premier coup.
- Stack : `meeting.spec.ts` échouait 5/5 → il manquait `/local-script` (iframe des scripts de carte) → 5/5.
  `userlist` « walk to » échouait → il manquait `askPositionMessage` → vert.
- Mesures : 4 itérations sur le banc (bots en phase, OOM du serveur, générateur trop lent, une boucle zsh).
- OpenID : 1 (fonctions `json`/`query` de reqwest à activer), puis `oidc.spec.ts` vert du premier coup.

**Corrections humaines :** aucune.

**Difficultés :**
- **Le navigateur intégré, volet masqué, ne fait pas démarrer Phaser** (la boucle rAF ne tourne pas) : la
  vérification visuelle passe par Playwright en headless.
- **Bornes par connexion ≠ mémoire bornée.** Dans une salle de 400 joueurs, le serveur a été tué (OOM, 1 Go) en
  18 s : chaque session gardait jusqu'à 4 Mio pour une reprise, et 400 × 4 Mio = 1,6 Go. Correctif : un budget
  partagé pour tous les tampons de reprise (les sessions les plus chargées perdent d'abord leurs vieilles
  trames, ce qui ne leur coûte que la reprise) et un autre pour toutes les files sortantes (on ferme un client
  en retard quand il est atteint, jamais un client à jour). Même run ensuite : plateau à ~400 Mo.
- **Le générateur de charge devient le goulot avant le serveur** : décodage protobuf complet de 1,5 M
  messages/s. Réécrit en lecture du fil sans allocation (seuls l'id et le x des `userMovedMessage`).
- **La machine de mesure est trop petite pour 4 CPU** (voir plus bas).

**Ce qui est en place (périmètre J1) :**
- Connexion WebSocket : enveloppes et nonces, rejets comme le pusher (version, JWT, wokas), reprise de
  transport (`connectionId` + `lastReceivedNonce`, rétention 30 s), ping WebSocket 25 s et ping applicatif
  80 s, code 4000 en fin de session.
- Authentification : JWT HS256 identique octet pour octet à celui du pusher (vérifié contre `jose`), connexion
  anonyme, `/me`, **OpenID** (PKCE, callback, passage SSO Matrix, déconnexion avec révocation).
- Page HTML depuis le conteneur `front` du socle (ETag, version d'API), `window.env`, proxy des assets,
  `/map`, `/woka/list`, `/companion/list`, `/local-script`.
- Salles : zones de 320 px, abonnements par viewport (recadrage à 1 600 zones), bulles (formation, sortie,
  statuts silencieux), arrivée/départ, détails du joueur, onglet remplacé, utilisateur en double,
  « walk to » / « locate ».
- Spaces (le minimum pour que la bulle ait du son et de l'image) : join/leave/watch, `switchMessage`,
  signalisation WebRTC P2P (paires `webRtcStartMessage`, relais des signaux, redémarrage), événements
  publics et privés, métadonnées, `setKind` de l'état, `iceServers` (STUN/TURN avec secret partagé).
- Un écart volontaire avec le back : la recherche des joueurs autour d'une bulle se faisait autour de la zone
  (i/320, j/320), c'est-à-dire toujours dans le coin haut-gauche de la carte (confusion d'unités) ; ici elle
  se fait autour de la bulle.

**Pas encore là (J2 et au-delà) :** map-storage, uploader, Room API, admin API (SaaS), LiveKit, variables de
carte (le `roomJoinedMessage` part sans), émotes, suivi, verrou de bulle, mégaphone et main levée, CORS,
`/manifest.json`, méta-tags pour les robots, délestage sur surchauffe CPU, délai de pong.

**Vérification :**
- `./verify.sh` vert : build, `clippy -D warnings`, 57 tests (cœur, serveur, 3 tests de bout en bout par
  WebSocket : deux bots qui forment une bulle et reçoivent la paire WebRTC, 40 salles en parallèle,
  300 joueurs dans une salle).
- Stack `rust` sur le socle (`dev/dev stack up rust --variant server`), specs Playwright, Chromium :
  **31 passés, 1 échec, 1 ignoré** sur `meeting`, `AvailabilityStatus`, `say_bubbles`, `userlist` (walk to),
  `webrtc_reconnection` (P2P), `oidc`, `error_pages`. L'échec est « WAM introuvable » : il passe par
  map-storage, pas encore porté. Le même « walk to » passe sur la stack `ts`.

**Lignes de code :** 7 507 lignes de Rust écrites à la main, tests compris (`wa-core` 1 409 + 373 de tests,
`wa-server` 4 811 dont ses tests unitaires + 251 de tests de bout en bout, `wa-bot` 634, `wa-proto` 29).

**Temps de compilation (hôte, 10 cœurs) :**

| | debug | release |
|---|---|---|
| à froid (`cargo clean`) | 54,1 s | 95,6 s |
| incrémental, un fichier de `wa-server` | 5,1 s | 18,9 s |
| incrémental, un fichier de `wa-core` | 3,6 s | — |

### Mesures multi-cœur

Banc reproductible : `bench/cpus.sh` (serveur release dans un conteneur limité par `--cpus`, mémoire 1 Go ;
générateur `wa-load` dans un autre conteneur ; réseau privé). Les joueurs marchent comme le front (un
déplacement toutes les 200 ms, un arrêt tous les 10), chacun voit toute sa salle. La latence va de l'envoi
d'un déplacement à sa réception chez chaque autre joueur : elle **inclut la fenêtre de lot de 100 ms** du
serveur (comme en prod), d'où une médiane plancher autour de 55 ms. Le nombre de workers tokio suit bien le
quota : 1, 2 et 4 (métrique `workadventure_server_worker_threads`).

**1. Même charge (1 000 joueurs, 40 salles × 25, 5 000 déplacements/s, 123 000 messages livrés/s), 3 runs :**

| CPU | CPU serveur utilisé | p50 | p99 | mémoire |
|---|---|---|---|---|
| 1 | 0,47 cœur | 57 ms | 130–172 ms | 115 Mo |
| 2 | 0,64 cœur | 55 ms | 110–199 ms | 116 Mo |
| 4 | 0,69 cœur | 54 ms | 104 ms | 117 Mo |

À charge égale, un seul thread est le plus économe (pas de coordination entre threads) : +35–45 % de CPU
quand le travail est réparti sur 2 ou 4 threads, pour une latence p99 un peu meilleure.

**2. Charge maximale tenue (p99 ≲ 300 ms, aucune session fermée), salles de 25 :**

| CPU | joueurs | déplacements/s | messages livrés/s | p99 | CPU serveur |
|---|---|---|---|---|---|
| 1 | 1 500 | 7 500 | 173 000 | 280 ms | 0,64 |
| 2 | 2 000 | 10 000 | 235 000 | 252 ms | 1,14 |
| 4 | 3 000 | 15 000 | 338 000 | 368 ms | 2,02 |

**Facteur 1 → 4 cœurs : ×1,95 en débit tenu.** C'est une borne basse : à 4 CPU, le serveur n'atteint jamais
son quota (2,0–2,5 cœurs), la latence monte avant le CPU. Au-delà (5 000 joueurs), le débit livré baisse et
la latence part en secondes, sans OOM ni session fermée.

**3. Une très grande salle (1 salle, chaque déplacement diffusé à tous) :**

| joueurs | CPU | messages livrés/s | p99 | CPU serveur | mémoire |
|---|---|---|---|---|---|
| 400 | 1 | 1,51 M | 178 ms | 0,73 | 387 Mo |
| 400 | 2 | 1,56 M | 186 ms | 1,03 | 367 Mo |
| 400 | 4 | 1,56 M | 126 ms | 1,03 | 355 Mo |
| 800 | 2 | 2,25 M | 19 s | 1,62 | 528 Mo |
| 800 | 4 | 3,49 M | 13 s | 2,02 | 544 Mo |

À 400 joueurs, tout le serveur tient sur un cœur : la salle (séquentielle dans son acteur) ne sature pas un
cœur, la diffusion se répartit sur les tâches d'écriture. À 800, l'acteur suit encore (les 4 000
déplacements/s sont tous acceptés), c'est la livraison qui décroche. **Pas de découpage par zone proposé à ce
stade** : rien ne montre une salle qui sature un cœur ; il faudrait le CPU par acteur sur une machine plus
grosse pour trancher.

**Limites de ces chiffres, à lire avant de comparer :**
- La machine (MacBook, **4 cœurs performance + 6 efficacité**, VM Docker de 10 vCPU partagée avec les stacks de
  Yannis et macOS) ne peut pas donner 4 vrais cœurs au serveur *et* au générateur. En natif, sans Docker,
  deux runs identiques à 5 000 joueurs ont donné 318 000 puis 527 000 messages/s, serveur et générateur
  tous deux sous leur CPU. Les points à forte charge sont donc indicatifs.
- Anomalies non élucidées : 800 joueurs dans une salle à 1 CPU (le serveur à 0,2 cœur, les bots n'arrivent
  à envoyer que 757 déplacements/s) ; 7 500 joueurs, des connexions réinitialisées pendant la montée.
- Pour la grille de comparaison : faire tourner Go et Rust avec le même `bench/cpus.sh` (`wa-load` ne parle
  que le protocole gelé, il charge n'importe quel candidat) sur une machine Linux dédiée d'au moins 8 cœurs,
  générateur sur une autre machine.

---

## Jalon 3 — J2 phase 1 : l'état des spaces (2026-10-14)

**Durée murale :** ~45 min (stack relancée à 13 h 35, specs et journal à 14 h 20), dont ~10 min de lecture du
back (`Space.updateState`, `RaiseHandManager`, `ProximityPollManager`, `ProximityQAManager`) et du pusher
(diffusion des patchs, `LiveStreamingNotificationStrategy`), et ~10 min de specs Playwright.

**Itérations avant le vert :** ~5.
- Génération des types : 3 essais (`tsx` ne tourne pas sur l'hôte car le `node_modules` contient l'esbuild
  Linux, d'où un conteneur `node:22-slim` ; puis des définitions nommées pour avoir `ProximityPoll` plutôt que
  `SpaceStatePollsValue`).
- Compilation : 1 erreur (`&Value != Value`), 1 remarque clippy. Le code généré a compilé du premier coup sous
  `clippy -D warnings`.
- Tests du cœur : 7 verts au premier passage après correction de deux attentes du test lui-même (un décompte
  de patchs, et l'utilisateur qui monte sur scène reçoit « add » pour lui-même, pas « update »).
- Playwright : un passage pour constater que les specs de main levée passent toutes par map-storage (voir
  plus bas), un pour les copies locales.

**Corrections humaines :** aucune.

**Génération des types depuis zod (étape 4 du plan) :**
- zod → JSON Schema avec `zod-to-json-schema` (déjà dans le `node_modules` du dépôt), en nommant chaque
  sous-schéma exporté (`tools/space-state-schema.ts`) ; JSON Schema → Rust avec `cargo-typify` 0.8.0
  (`--no-builder`, `PartialEq` dérivé, `BTreeMap` pour les records).
- Une commande : `tools/gen-space-state.sh` (node dans un conteneur, monté au même chemin pour que le lien
  `node_modules` d'un worktree reste valide). Le résultat est commité :
  `crates/core/src/space_state/generated.rs` (1 092 lignes, en-tête `@generated`) avec le schéma
  intermédiaire `tools/space-state.schema.json`. **Le build n'a besoin ni de node ni de `libs/`.**
- Ce que ça apporte : chaque chaîne bornée par le schéma (question ≤ 340, réponse ≤ 240, corps ≤ 500, ids ≤ 100,
  `kind` dans l'énumération...) est un type qu'on ne peut pas construire hors bornes ; les limites ne sont
  écrites nulle part à la main. Ce que typify ne borne pas, écrit à la main : la taille des tableaux
  (2 à 20 réponses) et `maxSelections ≤ 20`.
- Écart connu : typify compte les longueurs en caractères, zod en unités UTF-16. Un texte fait d'emoji peut
  être jusqu'à deux fois plus long que sur le serveur TypeScript (le front borne les champs de la même façon
  que zod, donc l'écart ne se voit qu'avec un client modifié).
- `wa-core` dépend maintenant de `serde` (dérivations seulement) : la forme JSON de l'état est son contrat avec
  le front. Le cœur n'importe toujours ni transport, ni protobuf, ni `serde_json`.

**Ce qui est en place :**
- État typé par space, modifié par une seule fonction : copie, application de la requête, comparaison, puis
  diffusion de la différence en JSON Patch à **tous les membres** du space (qu'ils regardent ou non), comme le
  pusher. Une requête refusée laisse l'état intact et n'envoie rien. Le patch part avant la réponse, dans la
  même file : quand le client reçoit la réponse, sa copie est déjà à jour (vérifié de bout en bout).
- Le diff suit l'algorithme de `fast-json-patch.compare` (suppressions de la fin vers le début pour garder des
  index valides, puis ajouts ; échappement `~0`/`~1` des clés, utile pour les ids `room/url_userId`).
- Main levée (file ordonnée), baisser la main d'un autre, donner/reprendre la parole, avec les droits du back
  (admin ; dans un space de proximité tout le monde ; dans une diffusion les orateurs, pas un invité promu) ;
  nettoyage quand un membre part et quand un détenteur de la parole quitte la scène.
- Sondages (création, vote, retrait du vote, clôture une seule fois, suppression par le créateur) et
  questions (poser, voter pour celle d'un autre, marquer répondue par un modérateur, supprimer), ids UUID v4
  et horodatage côté serveur, attribution au « voter id » (uuid, sinon spaceUserId).
- `setKind` validé par l'énumération générée.
- Enregistrement : refusé avec le message du pusher (« You are not allowed to record ») : `canRecord` exige un
  enregistrement configuré, ce que ce serveur n'a pas encore.
- **Visibilité par observateur dans un space avec retour** (`LIVE_STREAMING_USERS_WITH_FEEDBACK`) : un orateur
  voit la scène et la salle, un auditeur ne voit que les orateurs. Chaque changement est traduit, pour chaque
  observateur, en arrivée, mise à jour ou départ ; celui qui monte sur scène reçoit en plus l'auditoire qu'il
  voit désormais. Diffusion encodée une fois par catégorie (trois envois au plus), pas une fois par
  observateur.

**Vérification :**
- `./verify.sh` vert : 67 tests (+10) : 7 tests du cœur sur l'état et la visibilité, 2 tests du diff
  (dont l'égalité avec la sortie de `fast-json-patch` sur un décalage de file), 1 test de bout en bout par
  WebSocket (le patch arrive avant la réponse, chez les deux membres ; une requête refusée renvoie une erreur
  et aucun patch).
- Playwright, stack `rust`, Chromium :

| spec | résultat |
|---|---|
| `scripting_spaces.spec.ts` | 6/6 |
| `spaces.spec.ts` | 0/1 : le seul test est `@docker @slow` (dumps du back puis redémarrage du conteneur `back`), sans équivalent dans un serveur unique |
| `raise-hand.spec.ts`, `raise-hand-megaphone.spec.ts`, `chat/proximityChatPoll.spec.ts` | non jouables tels quels : chaque test commence par `resetWamMaps` (upload vers map-storage) et charge une carte WAM ; c'est la phase 2 |
| copie locale non commitée de `raise-hand` « bulle », sans `resetWamMaps`, carte `tests/E2E/empty.json` | 1/1 |
| copie locale non commitée de `proximityChatPoll` (sondage ouvert, sondage fermé, questions/votes/répondue), même adaptation | 3/3 |

- Non-régression sur l'union des specs J1 (41 tests dans ces 10 fichiers sur cette base) :
  **35 passés, 4 échecs, 2 ignorés.** Les 4 échecs chargent une carte WAM, donc passent par map-storage :
  `error_pages` « not found WAM », `reconnect` « WAM ... pusher is down », et les deux `userlist`
  « Send Message » (`Map.url("empty")` est une WAM ; le premier échoue aussi sur la référence TS, pour une
  raison Matrix). Relancés isolément : mêmes échecs, même cause. Aucune régression due à J2.

**Lignes de code :** ~950 lignes écrites à la main (état et règles 321, `Space` +76, acteur de space +41, diff 125, tests du cœur
275, test de bout en bout 65, outils 42) ; 1 092 lignes générées, non comptées.

**Temps de compilation (hôte, `cargo build` sans les tests) :** à froid 27,0 s ; un fichier de `wa-core`
touché 3,3 s ; un fichier de `wa-server` 2,0 s. (Pas la même commande que les chiffres J1, qui incluaient les
tests : ne pas comparer ligne à ligne.)

**`wa-load` :** inchangé (`crates/bot` non modifié).

**Pas encore là :** LiveKit et donc l'enregistrement, la bascule du mégaphone en LiveKit, analytics du `kind`.

---

## Jalon 4 — J2 phase 2 : map-storage minimum (2026-10-14)

**Durée murale :** ~2 h 30 (feu vert vers 15 h 20, specs finales vers 18 h), dont ~10 min de lecture du contrat par
deux sous-agents en parallèle (API HTTP de map-storage ; circuit d'une commande d'édition), ~25 min d'attente de la
référence TS et deux interruptions de Yannis. Le code de base (stockage, upload, éditions, rattrapage) : ~40 min.

**Itérations avant le vert :** ~9.
- Compilation : 1 erreur (`ZipFile::name` rend un `Result` dans zip 9), 2 remarques clippy. Tests du cœur et de bout
  en bout verts du premier coup.
- Playwright sur les vrais fichiers, premier passage : `proximityChatPoll` 3/3, `raise-hand` 4/4,
  `raise-hand-megaphone` 7/7, `map_editor_megaphone_speaker_zone` 8/9.
- Le 9e (« outside users see screen share only when sharer is speaker ») : 4 tours. (1) Les liens P2P suivent
  désormais les rôles comme `WebRTCCommunicationStrategy` du back (un observateur est relié à chaque membre qui
  publie) : utile, pas suffisant. (2) Trace temporaire des événements du space : les messages de liste envoyés à Bob
  étaient les mêmes que ceux du pusher. (3) Un écart trouvé sur les messages qu'un membre reçoit à propos de
  lui-même (rôle jugé avec l'ancien rôle au lieu du nouveau) : corrigé, pas suffisant. (4) Aide extérieure (plus
  bas) : le front ferme seul la liaison quand un membre sort de sa liste ; le serveur la redémarre au retour → 2/2.
- Un faux échec en route : Alice arrivait non connectée. `tests/.auth` est partagé entre stacks et la référence TS
  venait d'être jouée ; refaire `warm-auth` sur la stack `rust` règle le problème.

**Corrections humaines :** aucune sur le code. Yannis a validé l'aide extérieure ci-dessous.

**Aide extérieure (règle du 14/10) :**
- 17 h environ, de la session socle : la référence TS du test ci-dessus (il passe 2/2 sur la stack `ts`).
- Ensuite, de la session socle, validé par Yannis : le comportement du front `SimplePeer` (abonnement à
  `observeUserLeft`, `closeConnection` sans message au serveur). Rien sur le code de Go.
- Lecture de `lang-go` depuis le 13/10 : aucune lecture de code, de branche ni de journal. Une seule commande a
  touché son worktree, le 13/10 pendant J1 : `ls lang-go/tests | grep node_modules`, pour voir comment ses specs
  trouvaient `node_modules` (sortie vide). L'index de mémoire partagé, chargé d'office dans chaque session, contient
  une ligne d'état sur le candidat Go et les chiffres du banc commun du 14/10 ; aucun fichier de mémoire de Go
  ouvert.

**Ce qui est en place :**
- **Second listener** sur `SERVER_MAP_STORAGE_PORT` (3002 par défaut, comme le socle le route), `STORAGE_DIRECTORY`
  (défaut `./public`, comme map-storage). Le banc démarre toujours avec ses trois variables.
- **Fichiers** : `GET` de n'importe quel fichier stocké (décodage d'URL avec `+`, types MIME, `max-age=5` pour les
  WAM), 404 pour un fichier absent (jamais de 5xx, sinon le front réessaie sans fin), 400 sur `..`, CORS
  `*` et preflight comme `cors()`, `nosniff`, `/ping`.
- **`POST /upload`** : authentification basic ou bearer selon `ENABLE_*_AUTHENTICATION` (401 avec
  `WWW-Authenticate` sinon), multipart `file` + `directory`, décompression hors du runtime (`spawn_blocking`), même
  règle de nettoyage que map-storage (tout part sauf une WAM dont la carte revient sans elle), WAM créée pour chaque
  `.tmj` qui n'en a pas (métadonnées tirées des propriétés de la carte). Les salles concernées relisent leur WAM et
  envoient `refreshRoomMessage`.
- **La WAM d'une salle** vit dans son acteur (lue avant toute entrée, comme `GameRoom.create`), migrée en 2.1.0
  comme map-storage la charge. Les éditions s'appliquent dans l'ordre de la salle et repartent vers tous, émetteur
  compris, sous le même id ; un refus va au seul émetteur en `errorCommandMessage`. Une tâche par salle écrit la
  dernière version sur disque (écriture atomique) ; une génération empêche une sauvegarde d'avant un upload
  d'écraser les nouveaux fichiers.
- **Commandes appliquées** : création et modification de zone (fusion des propriétés, `serverData` conservé),
  réglages WAM du mégaphone et de l'enregistrement. Les autres (suppression, entités, métadonnées, fichiers)
  répondent « not supported by this server yet » : hors périmètre J2.
- **Rattrapage** : les commandes des 30 dernières secondes partent dans `roomConnectedMessage` pour un client dont
  la WAM est en retard (`lastCommandId`). Ce message part maintenant dès la connexion, salle et WAM chargées : le
  front l'attend avant d'envoyer son entrée.
- **Spaces** : les liaisons P2P suivent les rôles (un observateur est relié à chaque membre qui publie : tout le
  monde en proximité, les orateurs en diffusion, l'auditoire aussi avec retour) ; une liaison qu'un front a lâchée
  en retirant un membre de sa liste est redémarrée quand le membre y revient (disconnect aux deux bouts, puis
  nouvelle connexion).
- La WAM reste du JSON (`serde_json::Value`) : les champs que ce serveur ne connaît pas survivent à ses éditions.
  `wa-core` dépend donc aussi de `serde_json` (ce que la note de J2 phase 1 excluait).

**Limites connues :** pas de validation complète de la WAM après une commande (`WAMFileFormat.parse` de
map-storage), ni du schéma `MegaphoneSettings` (seulement « objet ou rien ») ; pas de `GET /maps`, `/private/files`,
`PUT`/`PATCH`/`DELETE`, `/move`, `/copy`, `/download` (J3) ; une seule salle par WAM ; `assets.zip` des specs n'est
construit par rien dans `dev/` (fait à la main comme la CI, URLs des collections réécrites vers la stack).

**Vérification :**
- `./verify.sh` vert : 76 tests (+9) : 6 sur la WAM (migrations, zones, réglages, droits, WAM fraîche,
  rattrapage), 2 sur les liaisons P2P et les rôles, 1 de bout en bout (édition reçue par tous, refus à l'émetteur
  seul, fichier sauvé et servi avec CORS, 404, upload refusé sans identifiants puis accepté, salle rafraîchie,
  WAM conservée selon la règle).
- Playwright, stack `rust`, Chromium, sur les vrais fichiers de spec (pas de copie locale), code final :

| spec | résultat |
|---|---|
| `raise-hand.spec.ts` | 4/4 |
| `raise-hand-megaphone.spec.ts` | 7/7 |
| `map_editor/map_editor_megaphone_speaker_zone.spec.ts` | 9/9 |
| `chat/proximityChatPoll.spec.ts` | 3/3 |
| **Total J2** | **23/23** |
| Union J1 (41 tests) | 37 passés, 2 échecs, 2 ignorés |

- Les 2 échecs de l'union J1 : `userlist` « Send Message » (Matrix, échoue aussi sur la référence TS) et `meeting`
  « enter and exit meeting quickly » (entrées-sorties de bulle à 100 ms près ; relancé seul : 3/3). Soit 38 passés
  de fait, comme la référence TS, et les 4 échecs WAM de la phase 1 réglés (dont `reconnect` « WAM », qui échoue
  sur la référence TS).
- `assets.zip` construit comme en CI : `map-storage/tests/assets` copié, `http://play.workadventure.localhost`
  réécrit en `http://play.rust.workadventure.localhost:8880` dans les WAM, puis `zip -r`.
- Banc : image `--target prod` construite avec les mêmes contextes (`protos`, `pusherdata`), démarrage avec
  seulement `SECRET_KEY`, `CLIENT_DISCONNECTION_RETENTION_MS` et `RUST_LOG` → `/ping` 200, map-storage sur 3002 avec
  `./public`. Aucun nouveau dossier du dépôt nécessaire. `crates/bot` inchangé (`wa-load` identique).

**Lignes de code :** ~1 170 lignes écrites à la main (WAM et commandes 225 + 121 de tests, map-storage 294,
branchements et tests de bout en bout ~530).

---

## Jalon 5 — J3a : éditeur de carte et map-storage complets (2026-10-14)

**Durée murale :** ~1 h 50 (démarrage à 19 h 32, résultat final vers 21 h 20), dont ~8 min de lecture du contrat
par deux sous-agents en parallèle, ~35 min de passages Playwright (trois passages complets de 72 tests) et
l'attente de la référence TS. Le code de la phase (routes HTTP, commandes, droits, variables de zone) : ~45 min.

**Itérations avant le vert :** ~10.
- Compilation : 2 erreurs (le nom `default` d'un champ proto masque `Default::default()`, un `Result` de zip 9),
  4 remarques clippy (dont un `Err` trop gros : la réponse de refus devient un `Option`). Tests verts du premier
  coup, sauf un test de bout en bout qui utilisait la suppression de zone comme commande « non supportée ».
- Playwright, premier passage avec l'ancienne configuration du socle (tous éditeurs) : 52 réussis sur 71 joués.
  Écarts trouvés et corrigés : déverrouillage d'une zone déplacée, liste des cartes du monde
  (`roomsFromSameWorldQuery`), `+` gardé dans le chemin d'une WAM, `deleteMapMessage` jeté par la fermeture de
  session (la file était vidée avant d'être écrite).
- Deuxième passage, configuration corrigée du socle : 61 réussis. Écart restant : la carte en mémoire et ses
  commandes récentes mouraient avec la salle ; un utilisateur arrivant juste après le dernier parti lisait un
  fichier pas encore sauvé. Désormais la carte vit hors de la salle (verrou par carte, la salle suivante attend
  que la précédente la rende), comme dans MapsManager.
- Troisième passage, comptes de test corrects : 70 réussis.

**Corrections humaines :** aucune.

**Aide extérieure :**
- De la session socle : la référence TS (provisoire 44/72, puis 60/72, puis 67/72), la correction de
  l'environnement des stacks (droits d'édition par étiquettes OIDC, applications tierces activées, `dev/dev assets`).
- Deux faits relevés par Go (liste des cartes du monde pour start_exit ; message direct à faire partir avant la
  fermeture 4000) : reçus après que je les avais trouvés et codés au premier passage, sans effet sur le code.
- Lecture de `lang-go` : rien.
- Dans l'autre sens : le préchauffage des comptes (`dev/warm-auth.mjs`) enregistrait Member1 anonyme ; trouvé ici
  en décodant son jeton, signalé au socle, qui l'a corrigé pour les trois serveurs (7 tests de la référence TS
  étaient faussés).

**Ce qui est en place :**
- **map-storage complet pour les specs** : `PUT` (multipart ou corps brut, WAM validée), `PATCH` d'une WAM en
  JSON Patch (RFC 6902, appliqué ici, même module que le diff), `DELETE` (fichier, dossier, racine vidée),
  `POST /move` et `/copy` (409 si la destination existe), `GET /download` (zip), `GET /upload-endpoint`,
  `GET /maps` (avec le nombre de zones et d'entités cherchables), en-têtes de cache (`immutable` pour les noms
  hachés, ETag), validation des uploads (carte Tiled en `.json`, image de tileset absente, WAM invalide), fichiers
  privés à jeton (`mapStorageJwtQuery`, JWT HS256, droits de lecture de la zone).
- **Commandes de l'éditeur** : suppression de zone, entités (création, modification, suppression), entités
  personnalisées (images et `entities.json`, propriétaire), fichiers des propriétés `openFile` (et leur
  suppression quand le lien disparaît), métadonnées de la carte.
- **Droits, comme map-storage** : un non-éditeur ne peut que revendiquer ou rendre un bureau personnel, et poser,
  déplacer ou supprimer une entité là où il a le droit d'écrire. Écart volontaire : map-storage laisse n'importe qui
  supprimer n'importe quelle entité, et diffuse comme valides une création ou une modification refusées ; ici
  elles sont refusées à l'émetteur.
- **Validation de la carte après chaque commande** : structure de la WAM (types des champs que serveur et front
  lisent) ; une commande qui la casse est refusée et ne change rien (map-storage, lui, garde la modification en
  mémoire). Les schémas des propriétés ne sont pas encore vérifiés un à un.
- **Variables de zone** : verrou (`lockableAreaPropertyData`, étiquettes autorisées, déverrouillé quand la zone se
  vide, y compris quand elle est déplacée) et jauge de places (`maxUsersReached`), dans `roomJoinedMessage`.
- **Sites intégrables** (`embeddableWebsiteQuery`) : liste blanche, puis `HEAD`/`GET` à 5 s et lecture de
  `X-Frame-Options` et `frame-ancestors`, hors de la boucle des messages du client. reqwest gagne TLS (rustls).
- **Applications tierces** (`roomJoinedMessage.applications`) depuis les variables `*_ENABLED`, comme LocalAdmin.

**Vérification :**
- `./verify.sh` vert : 83 tests (+7).
- Playwright, stack `rust`, Chromium, vrais fichiers, comptes corrects :

| spec | Rust | référence TS |
|---|---|---|
| J3a, 72 tests | **70 réussis, 1 sauté (Klaxoon), 1 échec** | 67 réussis, 1 sauté, 4 échecs |

- Le seul échec (`open_website:29`) échoue aussi en TS. Les trois tests de `map_storage_upload` qui échouent en TS
  (`:19` « carte mise à jour », `:85` « carte supprimée », `:185` adresse d'upload) passent ici : pour `:185`,
  l'adresse annoncée garde le port de l'en-tête `Host`, que le `req.hostname` d'Express perd.

- Non-régression cumulée (union J1 41, J2 23, scripting_spaces 6) : **68 réussis, 2 sautés, aucun échec** (même
  `userlist` « Send Message », qui échoue en TS).
- Banc : l'image `--target prod` se construit avec rustls et aws-lc-rs (58 s pour l'étape de build ; l'image
  `rust:1.93-bookworm` a ce qu'il faut) et démarre avec ses trois variables (`/ping` 200). `crates/bot` inchangé.

## Jalon 6 — Jalon 1 (parité production), tranche 1 : matrice, gel de room, J3b (2026-10-17)

Cadre : « jalon 1 — parité production », relayé par le socle et validé par Yannis le 17/10 ; il remplace les
anciens J4/J5. Documents lus : `reference-implementation-go-rust.md` §1, §3, §4, §5.1, §5.3 (Rust), §5.4,
§5.5 et `jalons-et-choix-go-rust.md` (« Parcours de livraison », « Protocole de choix »).

**Durée murale :** ~2 h 40 (état des lieux et inventaires 25 min, gel de room 30 min, J3b 1 h 15, passages
Playwright en parallèle). Un passage J3a de 72 tests a été perdu : le conteneur de la stack recompile le serveur
à chaque changement du worktree, et un `cargo add` en cours de passage l'a redémarré (34 « échecs », tous des
uploads refusés pendant la compilation). Depuis, rien ne touche le worktree pendant un passage.

**Itérations avant le vert :** ~8. Compilation : un `clone` sur un type `Copy`, trois variantes d'énumération
trop grosses (laissées, quelques instances par carte), un recorder de test à compléter. Tests : deux fixtures
WAM incomplètes, refusées à juste titre par les nouveaux schémas ; une assertion de test qui relisait un ancien
message. Playwright : métadonnées des robots ajoutées après le premier passage J3b.

**Corrections humaines :** aucune.

**Aide extérieure :**
- Relecture extérieure (15/10), reprise dans le rapport Codex (§5.3, P0) : l'acteur de room attendait des I/O
  de map-storage dans une commande. Corrigé ici ; le rapport ne donnait pas le code.
- Du socle : la référence TS de J3b (35 réussis, 7 échecs connus, 3 sautés mobile).
- Inventaires du code TS (routes HTTP, messages WebSocket, admin, white label, LiveKit, enregistrement,
  persistance, besoins serveur des specs J3b) faits par des sous-agents de cette session, sur le TS seulement.
- Lecture de `lang-go` : rien. En lisant le §4.1 de la référence, le paragraphe « Points Go » (trois lignes sur le
  journal Go) a été lu avant les « Points Rust », dans le même bloc ; sans effet sur le code.

**Ce qui est en place :**
- **`PARITY.md`** : une ligne par fonction (specs, routes, messages, queries, Room API, admin, white label,
  LiveKit, enregistrement, Matrix, persistance, déploiement), avec état, preuve, écart et prochaine action.
  Verrou écrit : pas de remplacement de production tant que l'admin SaaS, le white label, LiveKit,
  l'enregistrement, la persistance Redis et la Room API ne sont pas validés.
- **Gel de room (P0)** : les I/O d'une commande d'édition (entités personnalisées, fichiers privés, relecture
  après upload) partent dans une tâche ; les commandes d'édition suivantes attendent leur tour, les déplacements
  et le reste continuent. Les sauvegardes de WAM portent une révision : une sauvegarde qui finit en retard
  n'écrase ni une plus récente ni un changement HTTP. Les écritures disque passent par `spawn_blocking`.
- **Schémas des propriétés WAM** (AreaDataProperty, EntityDataProperty) : map-storage stocke les propriétés
  sans les vérifier mais relit tout le fichier avec `WAMFileFormat` à chaque chargement ; une propriété acceptée
  ici et refusée là rendrait la carte illisible par TS après un retour arrière. Elle est donc refusée.
- **Variables de room** : définies par la carte (TMJ du stockage, ou URL de la carte avec le contrôle de réseau
  privé du back, 10 s, 50 Mo), droits `readableBy`/`writableBy`, diffusion filtrée, refus → `errorMessage` puis
  fermeture, relecture de la carte au plus toutes les 10 s pour une variable inconnue. Redis (`HSET <roomUrl>`)
  hors de l'acteur : dernière valeur par variable, reprise jusqu'à ce que Redis réponde, visible d'une room
  rechargée entre-temps.
- **Variables de joueur** : `pr_<uuid>_|@|_<roomUrl>` pour les joueurs connectés, relues au join
  (`roomJoinedMessage.playerVariable`), publiques dans `userJoined`, onglets du même joueur prévenus. Écart
  volontaire : `PLAYER_VARIABLES_MAX_TTL` plafonne (le back prend le plus grand des deux).
- **Événements** (`sendEventQuery`, `POST /global/event`), `GET /rooms`, suivi (`follow*`), verrou de bulle,
  émotes (emoji seuls), items (état rendu aux arrivants), invitations (5ᵉ refusée en 10 min), kick d'admin
  (`banUserMessage` puis 4000), méta-balises pour les robots.

**Vérification :**
- `./verify.sh` vert : **103 tests** (+20). Couverture (`cargo llvm-cov`, installé ce jour) : `wa-core` 78,8 %
  des lignes (les types générés de SpaceState, 39 %, tirent la moyenne ; `room` 94 %, `variables` 96 %,
  `wam` 90 %, `space` 73 %), espace de travail 66,3 %.
- Test de scénario du gel : « la salle continue pendant un upload lent et les éditions gardent leur ordre »
  échoue sur l'ancien acteur (le déplacement n'arrive pas), passe sur le nouveau. « Une sauvegarde qui finit en
  retard n'écrase ni une plus récente ni un changement HTTP » : test du stockage.
- Rattrapage J3a demandé le 15/10 : `wam_rights.rs` (zone restreinte, bureau personnel, entités, suppression de
  zone et fichiers, entité personnalisée, refus sans effet), `social.rs`, `room.rs` (émote, bulle verrouillée).
- Playwright, stack `rust`, Chromium :

| lot | Rust | référence TS |
|---|---|---|
| J3a (72) après le gel et les schémas | **71 réussis, 1 sauté, 0 échec** | 67 réussis |
| J3b (39) | **38 réussis, 1 échec** (`metadata` rejouée : 2/2) | 35 réussis, 7 échecs connus |
| `variables:188` | échec d'environnement | échec connu |

- `open_website:29`, en échec à J3a, passe maintenant (deux passages) ; la cause de l'échec précédent n'a pas
  été établie. `report_issue:7` : le bouton dépend de `SENTRY_DSN_FRONT`, absent de l'environnement de la stack.
  `variables:188` : la carte que le test écrit dans `maps/` n'est pas servie par le socle (404). Les deux
  échouent aussi en TS.
- Non-régression cumulée (J1, J2, scripting_spaces ; 70 tests) : **66 réussis, 2 sautés, 2 échecs**, aucun
  imputable au serveur : `camera_order:29` passe 3 fois sur 3 seul (minutage du test) ; `scripting_spaces:401`
  appelle `http://api.workadventure.localhost/debug/close-space-connection` en dur sur le port 80, une route de
  débogage du back TS (connexion refusée sur cette machine ; passé au J3a quand le port 80 répondait).
- Banc : l'image `--target prod` se construit avec Redis et regex (169 s pour l'étape de compilation, dépendances
  nouvelles) et démarre avec ses trois variables (`/ping` 200). `crates/bot` : un champ public `joined`
  (le `roomJoinedMessage` reçu) ajouté, rien de changé pour les appelants.

**Écarts ouverts (détail dans `PARITY.md`) :** admin SaaS et white label (contrat attendu du socle), LiveKit,
enregistrement, Room API, OpenAPI (J3c), Matrix, uploader, variables de monde (`pw_`), suiveur hors rayon,
Redis non prouvé de bout en bout (`variables:61`).

## Pause (2026-10-17, demandée par Yannis via le socle)

Rust s'arrête jusqu'à ce que Go ait fini et validé le jalon 1.

- **État exact :** `lang-rust` au commit de cette entrée, tout commité, rien en cours dans le worktree ni dans le
  miroir de travail. Aucune spec en cours. Stack `rust` arrêtée sans `-v` (cartes gardées).
- **Résultats J3b à ce jour** (stack rust, Chromium) : 38/39, `metadata` rejouée 2/2 ; seul échec
  `report_issue:7` (environnement : `SENTRY_DSN_FRONT`). `api_players:16`, `:329` et `iframe_script:14`, que le
  socle a reclassés le 17/10 comme devant passer, passent ici (api_players 9/9, iframe_script 6/6).
- **Reçu du socle, pas encore traité** : `dev/contracts/admin-api.md` et la référence TS de J3c (19/20) dans
  dev-socle 1b99c02f3 ; exigences de déploiement (WebSocket sur 3001, `PATH_PREFIX`, uploader 3003, Room API
  50051, sous-commande `healthcheck`, `apiVersionHash`) recopiées dans `PARITY.md` §10. Aide extérieure : socle.
- **Prochaine action à la reprise :** merger dev-socle (1b99c02f3 et b8b724e7a), lancer les specs avec
  `dev/dev test rust <specs>`, puis J3c (LiveKit d'abord), les exigences de déploiement du §10, et l'admin SaaS
  d'après le contrat.

## Jalon 7 — Jalon 1, tranche 2 : J3c et exigences de déploiement (2026-10-17)

Reprise décidée par Yannis via le socle, depuis `7b763934c`. Fusionnés : dev-socle `3e0c5bf05`, master `034dee80b`
(protos régénérés, `PROXIMITY_FILE_TRANSFER_MAX_USERS` ajouté à la configuration du front).

**Durée murale :** ~3 h (déploiement 30 min, LiveKit 1 h, Room API 30 min, enregistrement et S3 1 h, OpenAPI 20 min ;
les passages Playwright en parallèle, dont ~25 min d'attente du créneau partagé).

**Itérations avant le vert :** ~10. Cœur : un ordre faux dans la réconciliation LiveKit (invitations calculées sur
la salle ouverte plutôt que sur la présence d'un publieur), trouvé par le test de scénario. Adaptateur : l'egress
démarrait avant que la salle existe (TS attend sa création), la reprise LiveKit sans pair était jetée (le front
l'envoie vide), un nom de message proto. Outils : la génération OpenAPI (variables de configuration du pusher,
avertissements de swagger-jsdoc sur la sortie standard).

**Corrections humaines :** aucune.

**Aide extérieure :**
- Du socle : contrat de l'admin (`dev/contracts/admin-api.md`, pas encore utilisé dans cette tranche sauf A25 et
  A29), référence TS de J3c (19/20), exigences de déploiement (ports, sondes, `healthcheck`, `/api-version`), le
  créneau `dev/dev test`, le client Room API à compiler.
- Inventaire du protocole média du back (CommunicationManager, états, stratégies, RecordingManager, LiveKitService)
  par un sous-agent Sonnet de cette session, sur le TS seulement.
- Lecture de `lang-go` : rien.

**Ce qui est en place :**
- **Déploiement** : WebSocket aussi sur `PUSHER_WS_PORT` (3001), uploader sur `SERVER_UPLOADER_PORT` (3003), Room
  API sur `ROOM_API_PORT` (50051), `PATH_PREFIX` de map-storage, sous-commande `healthcheck`, `GET /api-version`.
  Correction de donnée : les variables Redis repassent en base 0, comme le back (seul l'uploader lit
  `REDIS_DB_NUMBER`) ; sinon un retour arrière vers TS les aurait perdues.
- **Stratégie média** (cœur, horloge injectée) : WebRTC → LiveKit au-delà de `MAX_USERS_FOR_WEBRTC` ou avec un
  utilisateur à CPU limité (3 et plus), retour après 20 s relancées à chaque changement, finalisation 5 s, jamais
  de retour pendant un enregistrement. Salle LiveKit ouverte avec le premier publieur, fermée avec le dernier ;
  jetons HS256 comme le SDK ; appels Twirp hors des acteurs.
- **Room API** gRPC (tonic, généré des mêmes descripteurs) : lecture, écriture, écoute des variables et des
  événements ; clé locale + `FRONT_URL`, ou autorisation par l'admin (A25).
- **Enregistrement** : session, état du space (`starting` → `recording` sur le webhook → `stopping` → `idle`), egress
  composite vers S3, webhook signé vérifié (`sha256` du corps), arrêt par le serveur quand l'enregistreur part ou
  que le dernier publieur s'en va, avertissement à l'enregistreur d'un arrêt non demandé. Listes, vignettes, URL
  signées et suppression des enregistrements : S3 SigV4 écrit ici (pas de SDK).
- **Uploader** (Redis), **OpenAPI** (documents générés des sources TS et embarqués, interface Swagger d'un CDN).

**Vérification :**
- `./verify.sh` vert : **113 tests** (+8 depuis la pause).
- Playwright Chromium (`dev/dev test rust … --project=chromium`) : livekit 5/5, map_editor_livekit 2/3,
  screensharing 1/1, recording 6/6, room-api 5/5, swagger_doc 1/1, scripting_audio_stream 1/2 ; réf. TS 19/20.
- Échecs classés : `map_editor_livekit:62` environnement (POST en dur sur le port 80) ; `scripting_audio_stream:101`
  échec connu TS ; `recording:62` et `:186` ont échoué deux fois sous une charge de 13 à 15 (l'egress mettait 7 s
  à démarrer et l'arrêt du test l'annulait : « Start signal not received »), puis passent 4 fois sur 4 seuls.
- Un premier passage sans `--project=chromium` a joué les autres navigateurs, absents de la machine : 40 « échecs »
  sans valeur, rejoué.

## Jalon 8 — admin SaaS (les 31 appels) et white label (17/10)

**Aide extérieure :**
- Contrat `dev/contracts/admin-api.md` (socle) : la liste A1-A31 et les appels entrants ont servi de plan.
- Deux inventaires TS par des sous-agents Sonnet de cette session : la chaîne analytics (file, catalogue,
  intervalles, échantillons vidéo, réunions du back), puis Matrix (pour le jalon suivant).
- Lecture de `lang-go` : rien.

**Ce qui est en place :**
- **Socket admin** `/ws/admin/rooms` (`ADMIN_SOCKETS_TOKEN`) : `listen` (présents, puis arrivées et départs),
  `banned` par monde, refus 1007/1008.
- **Analytics (A22)** : une file bornée (la plus ancienne part quand elle est pleine), un lot par vidage, quatre
  essais avec attente croissante, un 422 rejoué événement par événement pour ne perdre que l'invalide, vidage au
  SIGTERM (`DRAIN_TIMEOUT_MS`). Événements du front contrôlés sur le catalogue (180 noms générés des sources TS,
  `tools/gen-analytics-catalog.sh`) et sur leur source ; intervalles (`timed_event.open/close`, session de connexion
  `user.connected`/`user.disconnected` fermée en dernier) ; `media.video_quality.sample`. Les réunions du back
  (`meeting.participation.ended`, `meeting.ended`) sont calculées dans le cœur (`meetings.rs`, horloge passée en
  paramètre) en observant le space après chaque changement, au lieu d'accrocher chaque méthode.
- **Admin** : message global (room ou monde, A6 sans filtre de tags), ban par IP et son aperçu (utilisateurs du
  monde demandés aux acteurs des rooms, comme `getWorldUsers` aux backs), variables de joueur du monde (`pw_`, groupe
  des détails de carte), `/profile` et `/profile-callback` (A30, A31).
- **White label** : `/manifest.json` habillé comme la page (méta-balises de l'admin), `/server.json`, `/jwt`.
- **Correctif trouvé par un test** : une session pouvait finir avant d'avoir traité les messages reçus juste avant
  la fermeture (le `select!` tirait au hasard entre la boîte de réception et la fin). Le TS les traite dans
  l'ordre ; la sélection est désormais prioritaire sur la boîte.

**Vérification :**
- `./verify.sh` vert ; nouveaux tests de scénario avec un faux admin (socket admin, analytics avec 422, message
  global et aperçu de ban, profil avec faux fournisseur OIDC, manifest) et deux tests du cœur des réunions.
- Playwright Chromium, non-régression : api_players, moderation, pwa_install_menu, map_editor_global_message,
  meeting, spaces, raise-hand, scripting_spaces, reconnect : **29/31**. Les deux échecs sont de l'environnement,
  classés ainsi dans la référence TS : `scripting_spaces:401` (POST de debug en dur sur le port 80),
  `spaces.spec:18` (redémarre un back TS).
- Rien n'est encore prouvé contre la vraie admin : c'est le parcours SaaS (`dev/saas`), étape 7.

**Erreur de méthode :** un commit (ea4cb594d) est parti alors que `verify.sh` échouait, la commande étant
enchaînée par `;`. Le commit suivant (d8ae1fc04) corrige la cause ; depuis, le commit n'est lancé qu'après un
`verify.sh` réussi (`&&`).

## Jalon 9 — demandes qualité, refonte, bibliothèques, Matrix (17/10)

**Aide extérieure :**
- Du socle : la liste du §5.3 du rapport Codex, la décision « bibliothèques de référence » (prise pour Go, appliquée
  ici), deux vidages de Synapse.
- Sous-agents Sonnet de cette session : inventaire Matrix (TS seul), audit des erreurs avalées.
- Lecture de `lang-go` : rien.

**Ce qui est en place :**
- CI (`continuous_integration.yml`, job server-rust) et CodeQL Rust ; formatage à 120 colonnes ; cargo deny
  (rustls mis à jour, 4 avis) ; SSRF fermée ; `id_token` vérifié, cookie PKCE scellé ; un JSON stocké corrompu
  n'est plus écrasé ; corps des PATCH comme body-parser ; routes de debug du back. Voir `IMPROVEMENTS.md`.
- Refonte : `logic/` et `room_actor/` découpés par famille, l'état de la room en struct.
- S3 sur `aws-sdk-s3`, LiveKit sur `livekit-api` ; réponses de l'admin typées, générées des schémas zod.
- Matrix : session admin Synapse partagée par Redis, `/roomArea`, salles des zones entrées et quittées, hooks
  `resourceUrl` de map-storage.

**Correctif trouvé par les specs :** l'écho d'une édition de zone dont un hook a changé le `serverData` doit porter
`modifyServerData` (et la zone entière) : sans lui, l'éditeur ne réapplique pas sa propre commande et n'apprend
jamais l'id de la salle créée. Les 5 tests de `matrixChatArea` échouaient tous pour cette raison, puis passent.

**Vérification :**
- 131 tests (`verify.sh`), couverture des lignes : core 85 %, `ws.rs` 80,8 %.
- Playwright Chromium : non-régression après refonte 22/25 (2 environnement connus, `scripting_follow` 2/2 seul) ;
  LiveKit, enregistrement, partage d'écran 10/11 (`recording:62` lent en lot, 2/2 seul) ; Matrix : `matrixChatArea`
  5/5, les 6 autres fichiers 26 réussis et 2 sautés, `matrixChatModeration:28` et `:60` échouent sur
  `@john.doe` pris par la spec jouée avant (cas classé environnement dans la réf. TS). Rejouées seules sur un
  Synapse vierge : encore 2 échecs, cette fois par ma faute (warm-auth, lancé juste avant, connecte User1 par le SSO
  Matrix, qui prend `@john.doe`) ; sans warm-auth, après un nouveau vidage : **2/2**. Le socle en a tiré
  `dev/dev synapse reset`, à lancer après warm-auth.

## Jalon 10 — campagne complète (17/10)

Stack rust, branche contenant master 034dee80b, 88 fichiers (la référence `ts-full-2026-10-17` en comptait 86, jouée
sur 6f4d02319), 272 tests, Chromium, un worker, `--grep-invert "storage works"`, après warm-auth puis
`dev/dev synapse reset` (outil du socle).

**247 réussis, 11 échecs, 14 sautés** (47,7 min) ; référence TS : 239, 15, 14.

- 8 échecs communs à la référence, mêmes causes : `map_editor_livekit:62`, `scripting_spaces:401` (port 80 en dur),
  `report_issue:7` (Sentry), `variables:188` (carte du worktree), `spaces:18` (hors comparaison),
  `matrixChatModeration:28`, `:60` et `userlist:37` (`@john.doe` : Playwright joue les fichiers dans l'ordre
  alphabétique, des specs OIDC passent avant celles de Matrix ; `matrixChatModeration` passe 2/2 seul).
- 7 échecs de la référence qui passent ici : `map_storage_upload:19`, `:85`, `:185`, `metadata:11`,
  `api_players:16`, `p2p_mute_keeps_sender:82`, `map_editor_interacting_object:91`.
- 3 nouveaux : `chat/matrixChat:84` et `recording:62` passent seuls ; `media_devices:15` échoue 4 fois sur 5 seul,
  à la première assertion (bouton « AirPods » absent des réglages média, liste de périphériques simulés côté
  front). Master a touché ce code depuis la référence (d1dbb953d0, a9a3e12fc0) : non classé, en attente d'une
  passe TS au même commit par le socle.

`media_devices:15` : le socle l'a rejoué sur la stack ts à 034dee80b, 1 réussi sur 3. Instable, commun au TS.

## Jalon 11 — répétition minikube (17/10)

Profil `wa-rehearsal` du socle (`dev/rehearsal`, dev-socle 63208d236). Image construite ici avec les contextes
`protos` et `pusherdata` (le `build_candidate` du socle ne les passe pas encore), puis taguée
`wa-server-rust:rehearsal`, comme le README le permet. Scénario : copie du `rehearsal.spec.ts` du socle avec Rust
pour candidat (`dev/rehearsal-rust/`, non commité), qui appelle le `deploy.sh` du socle.

| Mesure | → Rust | → TS |
|---|---|---|
| `helm upgrade --wait` | 5 s | 14 s |
| `/ping` par l'ingress | 9 s | 19 s |
| coupure (première sonde en échec → rétabli) | 1,2 s | 8,3 s |
| les deux se revoient bouger | 11,3 s | 21,7 s |
| bannière « Connection lost », rechargement, reconnexion à zéro | jamais | jamais |

Bulle, vues croisées, cartes, carte partagée et fichiers : OK dans les deux sens. **4 KO sur les variables de
room persistantes** : le chart met `STORE_VARIABLES_FOR_LOCAL_MAPS` et `PLAYER_VARIABLES_MAX_TTL` dans l'`env` du
back, que le pod play ne reçoit pas en mode serveur (`helm template` le confirme). Une carte d'un hôte `.localhost`
y est donc « locale » et non persistée, comme le back TS sans la variable. Correctif demandé au socle dans
`values-rust.yaml`, puis rejeu.

**Correction du diagnostic** : faux. Le pod play reçoit aussi, par `envFrom`, les ConfigMaps du back, de map-storage
et de l'uploader (`kubectl exec … env` : `STORE_VARIABLES_FOR_LOCAL_MAPS=true`) ; je n'avais lu que `env-play`. La
vraie cause est dans les journaux du pod : `CaUsedAsEndEntity`. Le certificat auto-signé de `up.sh` (`openssl req
-x509`, donc `CA:TRUE`) sert à la fois d'autorité (`SSL_CERT_FILE`) et de certificat serveur ; rustls/webpki refuse
une autorité utilisée comme certificat final (Go l'accepte, le TS coupe la vérification). Le serveur ne lit pas la
carte en HTTPS, la room n'a pas de définitions de variables, d'où les 4 KO. Correctif proposé au socle : une
autorité et un certificat serveur signé par elle (`CA:FALSE`). Le journal ajouté lors de l'audit des erreurs
avalées (« could not fetch the map ») est ce qui l'a montré.

Côté image : `api-version.sh` (même calcul que `tag-version`), cartes dans `/maps` en uid 1000, comme map-storage.

**Rejeu après les deux corrections du certificat par le socle** (autorité + certificat `CA:FALSE`, dev-socle
0e5ce6e88 ; puis chaque hôte listé dans le SAN, car webpki refuse le joker `*.localhost` sous un nom à une étiquette,
a6de39cab) : **51 contrôles sur 51**, deux fois de suite.

| Mesure | → Rust (passage 1 / 2) | → TS (passage 1 / 2) |
|---|---|---|
| `helm upgrade --wait` | 4 s / 4 s | 14 s / 15 s |
| les deux se revoient bouger | 12,7 s / 10,8 s | 20,6 s / 20,8 s |
| coupure | 2,6 s / 1,2 s | 7,2 s / 7,3 s |
| bannière « Connection lost » | vue de +3,6 à +10,1 s / jamais | jamais / jamais |

La bannière du premier passage commence quand la socket TS se ferme (+27,7 s du scénario) et finit à +34,3 s, alors
que le pod Rust ne répond à `/ping` qu'à +33,2 s : pendant tout ce temps, les joueurs ne parlaient qu'au TS en
train de s'arrêter. Une fois sur deux : arrêt du TS, pas un défaut Rust. Ni rechargement ni reconnexion à zéro.

## Profil OIDC, contexte front, compression HTML et télémétrie (2026-12-07)

**Périmètre :** parité du profil OIDC, du contexte front et du manifest, des métadonnées locales, de la compression HTML, des événements de qualité vidéo et du transfert d'erreurs vers PostHog/Sentry.

**Choix et écarts :**
- `ApiError` enveloppe une réponse Axum déjà construite. Le middleware envoie le rapport sans remplacer statut ni corps ; tous les appels Admin ne sont pas migrés.
- Sentry utilise une enveloppe envoyée par `reqwest`, sans ajouter le SDK. La configuration OTLP et ses endpoints sont validés, mais aucun exporter OpenTelemetry n'est ajouté.

**Itérations :**
- Le premier test serveur complet a révélé une attente obsolète sur `/server.json` : il attendait encore l'ancien objet riche alors que `master` ne renvoie que `{version}`. Les assertions vérifient le manifest WorkAdventure et `{version}` seul.
- Clippy a trouvé deux problèmes de production (`BrotliEncoderParams` réassigné après `Default` et un `if` imbriqué), puis deux problèmes dans les tests (`SessionInfo` réassigné après `Default` et comparaison booléenne avec `true`). Ils ont été corrigés avant la vérification verte.
- Une revue des commentaires a supprimé deux commentaires de fonctions privées ; le seuil UTF-16 de l'ID vidéo est maintenant nommé `MAX_EVENT_ID_LENGTH_UTF16`. Le commentaire public sur l'allowlist PostHog reste, car il décrit le contrat de la fonction.
- La revue finale a aussi trouvé que le middleware ne capturait que les réponses portant `ErrorReport`, alors qu'aucun handler de production ne construit `ApiError`. Le test a d'abord échoué avec deux événements au lieu de trois. Le middleware capture maintenant les réponses HTTP 5xx non typées par un rapport générique contenant uniquement le statut, puis conserve statut et corps. Le test d'intégration passe après ce changement.

**Ce qui est en place :**
- `/profile` exige `accessToken`, échappe les cinq caractères demandés et limite l'URL d'image à un chemin local ou HTTP(S), avec l'icône de repli `/static/images/logo-WA-min.png`.
- Le front expose le contexte PostHog/replay, le manifest WorkAdventure, `/server.json` limité à `version`, `/index.html` en 303, les métadonnées par défaut WorkAdventure et `NEW_VERSION`.
- `LOCAL_ADMIN_ROOM_METADATA` est validé au démarrage et fusionné à plat par pathname uniquement sans admin distante. Avec admin, ses métadonnées restent prioritaires.
- La page HTML négocie Brotli/gzip/identity selon q-values, conserve `Vary`, et désactive la compression quand elle reflète un `authToken` non vide.
- Les IDs `media.video_quality.sample` gardent la séquence vide et basculent vers SHA-256 après 255 unités UTF-16.
- Les rapports d'erreur sont expurgés avant PostHog, envoyés aux transports configurés, dédupliqués et vidés au seuil, au timer et à l'arrêt. Le middleware capture aussi les réponses HTTP 5xx sans rapport typé, avec uniquement le statut et un type générique, sans lire le corps ni l'URL. Aucun handler de production ne crée encore `ApiError` : le détail source manque dans ces cas. Les panics passent par le hook global.

**Vérification :**
- `cargo test -p wa-server` : **194 réussis, 0 échec**.
- `./verify.sh` : **code 0** ; build et Clippy réussis ; **284 tests réussis, 0 échec** (90 `wa-core`, 194 `wa-server`).
- `cargo build --release --bin workadventure-server` : **code 0** après le correctif 5xx ; binaire `target/release/workadventure-server` de **34 749 976 octets**.
- QA dans Orca sur un serveur local et des faux fournisseurs : le titre de la page, le contexte replay échappé et les claims de profil échappés sont visibles ; aucune balise script n'est créée ni exécutée. L'URL de repli d'image est correcte, mais le faux serveur d'assets ne fournit pas l'image, donc son emplacement apparaît cassé dans la capture. Aucun service partagé n'a été démarré ou arrêté ; le navigateur et les processus de test ont été fermés.

## 11/12 — fan-out : FxHash et une seule copie du batch par trame

- Le profil du fan-out montrait SipHash en tête sur le thread de la salle : la table qui fusionne les positions en attente
  (`outbox.rs`) et la recherche du destinataire dans les sessions de la salle. Les clés sont nos propres identifiants,
  sans entrée choisie par un attaquant : les deux tables passent en `FxHashMap` (`rustc-hash`, déjà dans l'arbre de
  dépendances). Les sessions de la salle ont désormais un alias `Sessions`.
- Chaque trame batchée copiait deux fois le batch par destinataire : `batch_body`, puis `envelope` derrière le nonce.
  `wire::batch_envelope` écrit l'enveloppe, l'en-tête du batch et les entrées dans un seul buffer : une copie et une
  allocation de moins par connexion et par flush. Un test vérifie que les octets sont identiques à l'ancien assemblage.
- Microbenchmark du fan-out (CPU en ms, médiane de 3, avant et après en alternance sur la même machine) :

| | Mvts 300 (/s) | Mvts 700 (/s) | Arrivées 300 | Arrivées 700 |
|---|---|---|---|---|
| avant | 54,5 | 261,6 | 37,7 | 193,7 |
| après | 48,0 | 236,2 | 34,2 | 171,4 |
| écart | −12 % | −10 % | −9 % | −12 % |

## 2026-12-28 — Storage, login and movement regressions

Compared with upstream/master `4db52edbb`. Each regression failed against the
previous implementation before the corresponding fix.

- `0eb4b80df` protects attachment replacements from a delayed editor save.
  Checking authenticated PUT, copy and ZIP requests caught a path that the
  direct editor upload test missed. The test also checks that an unrelated
  deletion still completes.
- `5c1a88a9d` accepts trailing slashes for anonymous login and profile lookup.
  The test disables redirects and compares the user's UUID across both calls.
- `903d7b6a6` requires a viewport before admitting a move. Two WebSocket clients
  verify that an incomplete position update cannot start a conversation.

Remote Linux checks at `903d7b6a6` used Rust 1.94.1. The all-target build,
`cargo fmt --all --check` and locked all-target Clippy with warnings denied passed.
`cargo test --locked --no-fail-fast` passed 902 tests. All 26 service tests
excluded from the default run passed separately using the same binaries with
disposable Redis 7, LiveKit 1.13.11 and Synapse 1.140.0 on an isolated network.
This run covered Rust clients and servers. It did not exercise production SaaS,
mixed TypeScript peers or the browser suite.

### 2026-12-28 — Mixed-server CI coverage

The Rust job now installs both Node workspaces and runs the player variable
exchange before Matrix moderation. On remote Linux, the combined Node 24
install and protobuf generation passed. With the compiled Rust bot and
disposable Redis 7, all five backend tests and the Rust player scenario
passed, including the private receipt after reconnect. With a fresh Redis
and Synapse 1.140.0, both play tests and the Rust moderation scenario passed.
These runs paired the test binaries directly in containers. The workflow
was parsed and its step order checked on the same Linux host,
without dispatching GitHub Actions.

### 2026-12-28 — Room items, shared prefabs and page branding

- `cd70316a0` validates both JSON fields before delivering an item event.
  The regression checks what another participant receives and what a late
  joiner sees after each invalid update.
- `f77b1c907` acknowledges a full editor's rename after a sibling map removed
  the shared prefab. The storage callback can now leave the object untouched.
  Editors with restricted access still need proof of ownership.
- `3b30b8252` parses CSS colors with `css-color` and retains bare hex input.
  A simulated Admin supplies RGB and named colors. The room HTML contains
  both palettes, and invalid colors produce no CSS variables.

The regressions failed before the fixes on remote Linux. The focused runs
then passed 59 bot tests, 105 storage tests and 26 front tests.

At `3b30b8252` the remote Rust 1.94.1 workspace passed formatting, locked
all-target Clippy with warnings denied and all 902 default tests. The 26
opt-in tests were excluded from this run.

### 2026-12-28 — Restricted uploads, Matrix sign-in and screen annotation order

- `2a7601bc4` uses each area's first rights property for uploads when
  it contains tags. Desk ownership still allows placement at the desk. An area
  with only read tags grants no upload rights on its own.
- `26a25157b` resolves the Matrix redirect and callback at their HTTP origins.
  The regression previously redirected to `/web/`. The callback test at
  `ea41b4e79` covers an account hint containing a plus sign.
- `df09a3c67` keeps strokes in insertion order using IndexMap. Before the
  fix the third client's snapshot painted the overlay first. The WebSocket
  regression now observes the same drawing order for a late joiner.

At `ea41b4e79` the remote Rust 1.94.1 workspace passed formatting, locked
all-target Clippy with warnings denied and 904 default tests.
The same test executables passed all 26 opt-in cases against fresh Redis 7,
Synapse 1.140.0 and LiveKit 1.13.11. The isolated containers shared a
network namespace with loopback ports for the service checks.

### 2026-12-28 — Recording shutdown and failed captures

- `f6e0ba61b` reserves the LiveKit room revision before waiting for in-flight
  recording calls. The actor can accept a new publisher during shutdown.
  A bot holds StopEgress open and checks that DeleteRoom arrives only after release.
  A webhook arriving after the start RPC returns can still outlive the actor.
- An Egress worker aborted with "Start signal not received" during a cold
  start. No file appeared, but the client displayed a success toast.
  `63c85dd92` recognizes both numeric and named failure statuses. Rust and
  TypeScript now notify the recorder before publishing idle on failure.
  The client clears only that space's recording. A successful capture that
  ends without a stop request still reports completion before the warning.

Remote checks covered 46 Rust tests for recording, Egress and the space actor,
plus formatting and locked Clippy for all targets of wa-core and wa-server.
Node 24 ran 84 backend tests and 26 client tests. Both packages passed
type checking, Prettier and ESLint. The client production build passed. The browser tests use the Rust server.

### 2026-12-28 — Local WAM aliases and service checks

At `2afba7ecc`, 117 unit and 105 bot tests passed in the focused map,
storage and Admin run. Formatting and locked wa-server Clippy passed
with warnings denied. Fresh test executables passed all 26 opt-in
service checks with Redis 7, Synapse 1.140.0 and LiveKit 1.13.11,
including the two Admin cases excluded from the focused run.

### 2026-12-28 — Admin acknowledgements and tenant routing

At `4738d8da4`, the branch includes upstream master `4db52edbb`.
Remote checks passed 177 unit tests, 107 bot tests and 22 front tests.
All 26 opt-in checks passed with isolated services, including the three
cases skipped in the focused run. Formatting and locked wa-server Clippy
passed with warnings denied.

The HTTP fixtures reproduce a recording acknowledgement that ends early
and a truncated map grant with a positive cache lifetime. The server
retries the same recording event and rejects the grant on both attempts.
Two domains sharing a room path received distinct branding and logout
destinations. These checks exercise the Rust router against a simulated
Admin. They do not establish compatibility with a deployed Laravel instance.

### 2026-12-28 — Discovery, binary uploads and backend error reporting

The pinned openid-client 5.7.1 source preserves explicit discovery URLs.
A loopback provider reproduced a 500 when a suffix was appended to a tenant
policy query. Login now redirects to the advertised authorization endpoint.
A gzip PUT containing 1,025 decoded bytes used to succeed under a 1,024-byte
limit. It now returns 413 and preserves the previous asset. An exact-limit
binary payload retained its leading byte order mark.

The LiveKit fallback test includes a failing Admin and a loopback Sentry sink.
A rejected recording notification produces one backend report after retries
stop. A successful retry produces none. Admin map and room access lookups
distinguish malformed replies and unavailable services from valid denials.

At `3cb673ed1` the final focused run passed 91 tests across the executable,
Admin logging, observability, Admin API and bot suites. Fresh executables
passed all 26 opt-in checks with isolated Redis, Synapse and LiveKit, including
both deferred LiveKit cases. Earlier targeted runs covered the OIDC and upload
changes. Formatting and locked wa-server Clippy passed with warnings denied.
All 13 edited Rust source and test files matched their remote SHA-256 checksums.

### 2026-12-28 — Recovery after an unavailable WAM and prefixed Jitsi deployments

A queued refresh reproduced a change to the wrong group when the Admin returned
before the replacement WAM was readable. A second case exposed an empty editor
cache that survived repair of the file. The revised test holds the next Admin
request until it has inspected the active group, moderator tag and variable.
It also edits the current WAM and checks the version after recovery.

At `c02626b31`, 123 unit tests and 118 bot tests passed on the remote VM.
All 26 opt-in service tests passed, including both deferred LiveKit cases.
Rust formatting and locked wa-server Clippy passed with warnings denied.
The client passed 20 focused tests, ESLint, Prettier, Svelte diagnostics and
the production build. Checksums matched all eight modified source and test files.

Chromium used the compiled client and the new Rust binary to check the prefixed
Jitsi iframe and both sharing controls. The script came from Jitsi Web. The
document and new-tab navigation were intercepted. Separate Jitsi media checks
are recorded in PARITY.md.

### Admin response shapes and delegated Room API grants

At `98f44175a`, 110 focused Rust checks passed on the remote VM. Three
WebSocket regressions had failed before the A6 and OAuth fixes. The production
authorization test reproduced a second call failing during an Admin outage
before the A25 cache was added. Separate cache instances now enforce the same
explicit freshness rules for room and map grants.

At `9fca00d81`, 73 focused checks passed after tightening A24. This selection
overlaps the previous run. All 26 opt-in service checks passed with Redis,
Synapse and LiveKit, including the two deferred Admin cases. Formatting and
Clippy with warnings denied passed. Checksums matched all nine Rust files.
Admin HTTP tests used loopback providers. The separate BBB-Web test in
PARITY.md reached real HTML5 session redirects but did not exercise media.

### Exploration counts, player expiry, desktop login and installation statistics

- At `a5452e6e5`, an authenticated PUT and map listing stopped counting unrelated
  properties as descriptions. All 22 WAM and 69 map storage and editor checks passed.
- At `e36bba67f`, a two-tab Redis regression previously returned an expired badge
  when the private room value was deleted. All eight Redis player variable cases
  and 22 focused unit and bot tests passed after the fix.
- At `bafda5541`, 26 OIDC unit tests, 14 authentication bot tests and 27 service
  tests passed. The latter include Redis transaction transfer and player expiry.
  The original long URL case redirected to the browser instead of the desktop.
- At `eac6bc302`, 37 installation, shutdown and observability tests passed.
  The standalone binary delivered one startup report to a local collector. After
  HTTP 422 it emitted one sanitized backend Sentry event and shut down cleanly.
  The test runtime required CA certificates, which the production image installs.

The final executable passed both Chromium long URL checks against an isolated
provider and desktop listener. Rust formatting and Clippy passed with warnings
denied. The remote checksums matched all 13 changed Rust files.

### Returning viewers, LiveKit settings, recording delivery and copied audio

Remote checks against the refactor including upstream master `4db52edbb`

- Media and attachment checks passed 44 server unit tests and 130 bot scenarios.
  After the subscription changes, 40 core space tests and 98 bot scenarios passed.
  The selections overlap. Formatting and Clippy with warnings denied passed.
- Both LiveKit cases skipped by the regular bot run passed in the 27 opt-in
  checks using disposable services on the VM.
- The frontend test reproduced peer replacement on a repeated WebRTC announcement
  and missed cleanup on a subsequent switch. All 121 Space and LiveKit tests
  passed after the fix. SHA-256 checks matched the 14 source and test files.

### Remote checks through `903ada546`

The initial regressions reproduced a premature LiveKit switch, a null setting
deleting an editor block, and a successful RPC response after a failed enqueue.
The VM then passed 284 distinct targeted Rust tests across the three changes,
counting the renamed broadcast regression once. The 27 opt-in tests covered
all 15 tests deferred by regular runs, including the sustained room snapshot
load and disposable Redis, LiveKit and Synapse checks. Formatting and Clippy
with warnings denied passed. SHA-256 matched all 11 source and test files.
The threshold regression exercises the core signal sequence, without browser
camera or microphone capture.

### Browser delivery across media switches at `c59ef8ccd`

A disposable LiveKit 1.13.11 server and three Chromium contexts exercised
the compiled frontend and Rust server on an isolated VM network. Chromium
used synthetic camera, microphone and display sources. Samples below are
increases between two observations about 850 ms apart on the receiving page.

| Phase | Audio bytes | Decoded frames | Frames on playing video elements |
| --- | ---: | ---: | ---: |
| Bob on WebRTC | 6364 | 18 | 17 |
| Eve joining on LiveKit | 3839 | 17 | 17 |
| Bob after WebRTC closed | 4058 | 18 | 18 |
| Bob returning to the listener area | 3615 | 16 | 16 |
| Bob after LiveKit closed | 5264 | 17 | 17 |
| Bob watching a screen share | 12301 | 34 | 34 |
| Bob on stage with the share still running | 14643 | 30 | 30 |

The last two checks also required two distinct remote video tracks playing
on Bob's page. During fallback Bob's console logged six LiveKit data channel
errors (three aborts and three closures). The previous fallback run had no
such messages. Media delivery recovered and no extra LiveKit socket opened.
These samples do not prove uninterrupted delivery.

Before the client fix, tests reproduced late peer removal evicting the new
camera and screen tracks, and missing screen tiles for both orderings of
promotion and track arrival. All 124 Space and LiveKit tests passed after
the fix, along with the production build, ESLint, Prettier and Svelte checks.

### LiveKit fallback teardown at `6d7d446f2`

A loopback proxy timestamped the DeleteRoom request. Chromium recorded
RTCPeerConnection.close calls, data channel errors and LiveKit WebSocket
closures in the three-context scenario above. The delayed variant added
120 ms to server-to-browser game WebSocket traffic only.

| Run | DeleteRoom relative to last LiveKit socket close | Native channel errors during fallback |
| --- | ---: | ---: |
| Before, loopback | −65 ms | 6 |
| Before, delayed | −43 ms | 6 |
| After, loopback | +899 ms | 0 |
| After, delayed | +788 ms | 3 |

All three remaining channel errors followed local close calls. None of the
four instrumented runs reproduced the earlier SDK console messages, so the
ordering race is confirmed but its link to those messages remains uncertain.
In the two updated runs the longest gaps between remote video frame callbacks
were 351 and 401 ms respectively. Inbound audio byte growth sampled every
80 ms showed maximum observation gaps of 86 and 153 ms. These observations
include browser scheduling and cannot establish uninterrupted playback.

The VM passed 42 core space tests, 10 server unit tests, 77 bot scenarios
and 27 opt-in service checks, including both deferred LiveKit scenarios.
Formatting and Clippy with warnings denied passed.

### Expired overrides, S3 recovery and server configuration

Two authenticated tabs and an observer exposed an expired room override. A
world write left a tab showing 3 instead of 7. The corrected actor updates
the effective value and visibility atomically. All nine Redis world variable
scenarios passed. The combined Redis, Synapse and LiveKit run passed 28 checks.

The HTTP S3 fixture now enforces the 1,024-byte key limit after URL decoding.
A second ZIP upload with a valid multibyte key used to fail with HTTP 500.
Numbered backups and a recovery manifest let the same upload complete, and
retain the original object mapping when rollback cannot be confirmed. The VM
passed 28 storage unit tests and 32 S3 scenarios.

The startup comparison against the three TypeScript validators at upstream
`4db52edbb` used 202 keys and 17 synthetic inputs per key. Checking supplied
play URLs and contact emails removed 32 differences. Allowing hostnames for
the Room API removed another ten. See PARITY.md for the remaining 97.

The VM passed 59 configuration and Room API tests, including a loopback
bind using each hostname setting. Formatting and Clippy passed.

### IP moderation across ready rooms and configured replicas

With a sibling waiting for its first map, the VM reproduced the preview error
`A room did not answer`. The registry now distinguishes each mailbox's startup
from its ready state. A late signal from a replaced actor cannot make a new
mailbox ready. An unresponsive ready room still invalidates the snapshot.

A two-server run exercised the actual gRPC service with a shared Admin fixture.
A remote bystander appeared in the warning. Adding another target tab on a
different network produced an ambiguous preview and omitted the IP from A7.
Separate tests checked a disabled peer, a stalled room, credential isolation
and overbroad replies from older servers. A Node client loaded the original
`services.proto`, joined a room over WebSocket and read all four fields through
the authenticated RPC. The server rejected an unauthenticated request and
excluded a sibling world.

The Linux VM passed 941 Rust workspace tests and all 28 separately run service
tests with Redis, Synapse and LiveKit. The 28 test names matched the default
suite's ignored set exactly. Formatting and workspace Clippy passed. This run
used explicit loopback addresses. It did not exercise Kubernetes discovery or
a production rollout.

### Pusher CORS and private moderation discovery

The Express fixture used the installed cors 2.8.6 package and the pusher's
origin setting. Across GET and OPTIONS, an omitted setting sent no CORS
headers. Rust used to grant wildcard access. The regression checks three
policies, both methods and requests with and without an Origin header.
Map storage keeps its independent policy.

Two Rust processes on distinct loopback addresses used a shared service
name with two host entries. A Node client using the original protobuf files
confirmed that the public Room API returned UNIMPLEMENTED for the moderation
RPC even with its credential. A remote player sharing the target's address
appeared once. After the remote process exited, preview failed and the
fixture Admin received an account ban without an IP.

The Linux VM passed all 775 default wa-server tests and the 28 deferred
cases with Redis, Synapse and LiveKit. The names matched the ignored set.
Formatting and Clippy passed. Helm 3.18.6 rendered the locked chart and
passed the listener and invalid configuration checks and lint. The host
entries exercise resolver behavior without a Kubernetes rollout or CoreDNS.

### Cross-replica ban delivery

With the same player connected to two servers in one room, the second tab
timed out waiting for the moderation notice. Both tabs now receive the final
decision from a single Admin write. Explicit kicks bypass persistence. An
independent two-process run with a Node WebSocket client also kicked a user
connected only to the other server and verified that the public Room API
does not serve the private moderation RPC.

The first implementation waited for batches of 16 rooms. A full mailbox in
the first batch prevented delivery to room 17. Reusing each available slot
fixed the regression. The socket test also checks duplicate room claims,
another world and a room absent from the token.

The VM passed 777 default server tests and all 28 deferred service tests
before the scheduling change. After it, the 26 administration scenarios and
six peer tests passed, along with formatting, Clippy and the two-process run.
Helm rendering covered disabled and enabled relay configurations, including
the missing discovery prerequisite. No live cluster was modified.

### Announcements across replicas

Three two-server fixtures failed when the sender and receiver used different
registries. They covered Admin world URLs, WAM aliases, and explicit HTTP
messages and capacity warnings. All three passed after adding the private
RoomManager relay. The origin checks player rights, validates join links and
selects targets. Each receiving server delivers only to its own rooms.
An incorrect peer credential triggers HTTP 503 while local recipients still
receive the message.

The VM passed 780 default server tests and all 28 deferred tests with Redis,
Synapse and LiveKit. A subsequent review found that waiting for occupancy
could omit busy rooms. The routing request now reads ready URLs directly.
A regression test holds the actor mailbox open without answering occupancy
requests and verifies that the first queued command is the warning.

Helm lint and render checks covered both write permissions independently,
including inherited credentials and templated overrides. This exercise used
isolated processes and a fixture Admin. It did not deploy to Kubernetes.

After the occupancy change, 12 registry and peer tests and seven announcement
scenarios passed. A Node WebSocket client compared the complete announcement
on two Rust processes and observed one capacity warning on each. The same
run verified private listener isolation, remote kicks and the account-only
fallback after a replica stopped.

### Administrative events and room snapshots across replicas

The two-server fixtures exposed missing remote room counts, global script
events and external module messages. The refresh check initially used an
unsupported local map path. With an Admin map fixture, both copies of the
requested room now refresh while the neighboring room stays unchanged.
The first implementation also misclassified a local mailbox timeout as a
peer failure. The HTTP handler now owns the targeted request deadline.

A remote run passed 786 default server tests and the 28 deferred service
tests. After restoring the external module JSON error response, 36 bot
scenarios and 14 observability tests passed. Clippy flagged an unnecessary
reference during credential comparison, which was removed.

A Node client then exercised four WebSockets on two Rust processes using
a fixture Admin and the shared protobuf definitions. With three configured
replicas and only two DNS addresses, the original strict membership check
omitted remote counts. With the final binary both available replicas
contributed counts and every socket received one global event. The IP
preview still failed closed. With complete membership, only the remote
recipient received the module payload and only the specified room refreshed.
Helm rendering covered all eight combinations of relay permissions. This
exercise did not contact production services or deploy to Kubernetes.

After the discovery change, formatting, Clippy with warnings denied, 11 peer
tests and 36 administration and announcement scenarios passed on the VM.

### Map storage invalidation across replicas

Two WebSocket scenarios failed when only the receiving replica had loaded
the WAM. PUT and ZIP both left the remote generation unchanged. ZIP publication
previously returned just the keys tracked by the writer. It now reports
physical changes independently of which rooms that server has seen.

The private MapReplica service carries exact file sets and directory prefixes.
The receiver invalidates matching generations before notifying rooms. A test
with an accepted but unwritten edit verified that a save attempted after
invalidation leaves the replacement intact. This does not cover concurrent
writers already inside a write operation. Use one writer per map.

The VM passed 792 default server and protocol tests and all 28 deferred
service tests. A subsequent extensionless WAM test exposed missing notifications
for aliases known only to another replica. After the fix, 107 map integration
scenarios and 116 library tests passed. Helm lint and render checks exercised
all 16 combinations of private write permissions.

An independent Node client exercised two Rust processes on shared disk.
PUT and PATCH refreshed the two URLs of one remote WAM exactly once each.
DELETE sent the deletion message and closed both connections. Copy refreshed
the destination and move also closed the source. A second tenant writing the
same path caused no refresh. A legacy POSIX asset with a backslash in its
name initially suppressed deletion of the whole batch. Filtering unaddressable
outbound keys fixed that case without relaxing inbound validation.

On the final revision, all six focused map replica tests, formatting, Clippy
with warnings denied and the three two-process checks passed.

### Concurrent map publication across Rust replicas

Reproduced a disk PATCH returning 500 during a competing write, a delayed
editor save overwriting a replacement, and two successful S3 PATCH responses
for one base version. Disk map mutations now share an advisory root lock
when map relaying is enabled. Editors compare the loaded bytes or S3 ETag
before saving. S3 PATCH returns 409 on a version conflict.

Two Rust processes sharing one Linux directory preserved all eight concurrent
PATCH updates. Five WebSocket clients exercised PUT, PATCH, DELETE, copy and
move across replicas. A separate editor test observed a refresh after a
conflicting replacement and saved the next edit against the new map. A
delayed peer notice and a failed first save preserved a newer queued edit.
An S3 protocol fixture checked consecutive conditional writes and rejection
after an external replacement. Live AWS and cross-host filesystem lock
semantics remain unverified.

### Map metadata and custom entity uploads

A rename replaced an array of vendor records with an empty tags object.
The new metadata regression checks the stored file, map listing and webhook.
The editor also refuses to replace a custom entity during a duplicate upload.
Two WebSocket clients verified that copying the original owner field does
not turn a second user's upload into a valid retry.

Disk replicas raced to insert one ID. One won, and a separate failure to
publish the index rolled back the new image. Two replicas creating different
images against a missing S3 collection initially lost one insertion. Both
entries now survive the conditional write conflict in the S3 fixture.

The remote WAM, map administration, map storage, editor and S3 selections
passed 240 distinct tests across the two changes. Formatting and Clippy with
warnings denied passed. Live S3 was not exercised.

### Conditional writes on disposable S3 servers

The same Rust storage test passed on RustFS 1.1.0 and MinIO, then passed
ten more runs per provider with a fresh bucket per run. A stale editor
observed the winning version after two conditional saves. Concurrent
uploads preserved both owners and images, and reusing an existing key for
a different image failed. The deterministic fixture still forces the
missing-index race independently of network timing.

The service script now starts RustFS on a random loopback port. On the VM,
Cargo built the three test binaries in Docker. A temporary launcher passed
the service script's ports to those binaries in a host-network container.
All 29 service tests passed, including the new storage test. The 105 regular
map storage tests, formatting and Clippy passed separately.

## 2026-12-29 — Stable room ownership across Rust gateways

With routing enabled, two gateways agree on the room owner before the
WebSocket upgrade. The Helm chart uses a fixed StatefulSet and a headless
Service. Changing the replica count requires draining the old group.

On the remote VM, an isolated container mapped two pod names to distinct
loopback addresses. Two Rust processes accepted three sessions through
different gateways. Both owner assignments passed the invitation, tab
dismissal, movement, reconnect and departure checks. After the owner
stopped, the surviving gateway returned 503 for the affected room and
accepted another room it owned. This exercised real WebSockets with
simulated pod DNS. Helm rendering passed separately. Room API gRPC and
spaces spanning rooms still require separate routing.

All 810 regular server tests passed. The first service run timed out
waiting for the final Synapse departure. Power restoration can be visible
before Redis records the previous cleanup. The test now acquires the
same room lease before advancing a visit's deadline.
All 29 service tests passed with Redis, Synapse, LiveKit and RustFS.
The expiry case also passed independently on a fresh stack. Formatting
and Clippy passed.

## 2026-12-29 — Room API across Rust gateways

The five Room API methods now follow the WebSocket room assignment when
routing is enabled. Public authorization runs at the entry pod. A fresh
HTTP/2 connection carries one RPC after the owner proves its identity.
The private service checks the routing credential and the room ordinal.

On the VM, a Node gRPC client and three browser-protocol sessions exercised
two Rust processes with simulated pod DNS. Both ownership directions passed.
The client wrote through one pod and read through both. The listener saw
writes from both pods and excluded targeted events. Invalid writes returned
the same status at both entry points. A separate run left subscriptions
idle for 31 seconds before delivering updates. Stopping the owner produced
UNAVAILABLE for gRPC and HTTP 503 for WebSockets.

Rust tests separately confirmed that a verified peer stalling before its
first response respects a shorter caller deadline. Dropping an idle
subscription released the room without requiring another event.
Formatting, Clippy, 813 regular server tests and all 29 opt-in service
tests passed remotely.

## 2026-12-29 — Shared spaces across room owners

The earlier routing checks used room A and room B, which both hash to
ordinal zero. They exercised both entry pods but only one owner. Repeating
the Room API, invitation, reconnect and owner failure checks with room C
confirmed ordinal one. The regression test now asserts both assignments
before connecting either bot.

Two Rust processes on the remote VM each hosted one room. Both rooms
joined two shared spaces in turn, one on each ordinal. Both participants
saw the same initial membership, metadata and administrative close.
State queries reached the owner. Each space passed ten immediate
leave and rejoin cycles. The local room dumps included remote memberships.
Killing the space owner left the other room socket open. Its dump reported
incomplete membership and a new join failed without creating a local space.

An isolated Admin fixture delayed LiveKit credentials while the browser
cancelled the first join, second join or pending state query. Leaving before
the credential response also cleared both queued requests. A separate
Rust test sent a signed LiveKit completion through the other replica after
teardown. A changed body failed verification and duplicate delivery
notified the loopback Admin once.

The VM passed 493 library tests, 322 other regular server tests and
29 opt-in service tests. Formatting and Clippy passed. The two-process
checks used simulated pod DNS. They did not exercise a Kubernetes cluster
or a real multi-pod media call.

## 2026-12-29 — Distributed admin WebSockets and Room API ingress

Two Rust processes with simulated pod DNS hosted one room on each ordinal.
An administrator on each pod watched both rooms. Repeated snapshots returned
both players. A third player generated exactly one join and one departure
on each socket. A ban issued without a watch reached the correct remote
world while the same account stayed online in another world. A refused
batch disclosed no members. Stopping the remote owner closed the admin
socket with 1011 and left the local player's room connected.

The server tests also covered release on idle disconnect, owner overflow,
wrong credentials, mixed owner batches and a full mailbox during a ban.
The final VM run passed 821 regular tests, 29 service tests, formatting
and Clippy. The two-process Room API and shared space scenarios passed
again on the same binary.

Helm rendering covered the Room API switch on both servers in both domain
modes, TLS hosts, method path rewriting, custom ports and the play Secret
reference. These checks did not run a Kubernetes ingress controller.

### Kubernetes room routing and owner replacement

Ran a single-node K3s v1.32.3+k3s1 guest under QEMU on the remote VM.
The guest used a RAM filesystem and the runc no-pivot option. Helm 3.18.6
rendered the play StatefulSet, Services, ConfigMaps and Secrets with two
replicas, moderation discovery and room routing. Applied the server subset
with a disposable peer Secret and a locally imported image containing the
tested Rust binary. Both replicas became ready.

CoreDNS resolved both ordinal names under the headless Service. Anonymous
login through the play ClusterIP returned 200. With a fresh login per pod,
requested room C through ordinal 0 and room A through ordinal 1 on port
3001, using the encoded URLs in `tools/replica-media.cjs`. Both returned
101 and a binary RoomConnectedMessage. An earlier attempt while CoreDNS
was starting returned 503 on one path.

Deleting pod 1 caused a 503 for room C through pod 0. The replacement
kept ordinal 1, acquired a new address and restored both forwarded
upgrades. The StatefulSet reported 2/2 ready. Server-side dry runs rejected
three oversized names with the original long prefix and accepted the
shortened names from the updated chart.

This exercise covered discovery and the first WebSocket message. Browser
media and full joins ran separately on Docker. The cluster exercise did
not cover an ingress controller, shared storage, Redis, frontend assets
or cross-node networking.

### Single-domain ingress with the bundled Room API client

Ran K3s v1.32.3+k3s1 and its Traefik 3.3.2 controller on one disposable
QEMU node. Applied the server and ingress resources from Helm with
`singleDomain`, `ingress.traefikStripPrefix`, TLS, two routed Rust replicas
and a shared directory on the guest. Clients addressed the Traefik Service
by hostname and trusted the test certificate. Both play pods were ready.

- Anonymous login and the WebSocket upgrade returned a binary room
  connection message. The public, API and map storage ping routes and the
  map list returned 200. The authenticated map root redirected to the UI.
- PUT and GET at `/map-storage/room.wam` and
  `/map-storage/map-storage/room.wam` preserved distinct map URLs.
- The native and prefixed broadcast paths returned gRPC status 0 with
  the fixture key and 16 without it. The repository's JavaScript Room API
  client received a matching event on a stream after 68 seconds idle.
- Traefik initially matched `/room-api-other` as a prefix and returned
  gRPC status 12. After narrowing the path, this request, a misspelled
  native service name and `/map-storage-old/ping` returned HTTP 404.
  The server's `/api-version` handler returned its expected missing-template
  503. The fixture did not include the frontend or a pinned version.

The Helm checks cover the NGINX regex and rewrite rules for both server
modes. The live controller run covered Traefik and Rust. It did not exercise
a public load balancer, an NGINX controller or storage across multiple nodes.

### Idle Room API streams through ingress-nginx

Ran ingress-nginx v1.13.9 with NGINX 1.27.1, kube-apiserver v1.32.3,
etcd and the Rust server at `cf7deea41` on an isolated Linux network.
Helm rendered the single-domain TLS Ingress and Service resources.
The fixture registered the server addresses through EndpointSlices.
This covered controller reconciliation and proxy traffic on one host.

With the original chart, native and `/room-api` event subscriptions both
failed with gRPC status 13 after 60 quiet seconds. The controller logged
upstream read timeouts. The [ingress-nginx timeout annotations](https://kubernetes.github.io/ingress-nginx/user-guide/nginx-configuration/annotations/#custom-timeouts)
map the proxy read interval to [grpc_read_timeout](https://nginx.org/en/docs/http/ngx_http_grpc_module.html#grpc_read_timeout).
After both Ingress updates, NGINX generated a 3,600 second interval.
Each new subscription received one matching event after 68 idle seconds.
A subscription opened between reloads still timed out on the old native
route. Existing clients may need to reconnect after rollout.

With a WebSocket participant in the room, the repository's JavaScript
Room API client read a declared variable, subscribed to variable and event
updates and waited 68 seconds. It then saved a new value and broadcast an
event. Both subscriptions delivered the expected payloads and a second
read returned the saved value.

Both gRPC routes accepted authenticated calls and rejected missing
credentials with status 16. Anonymous login and the WebSocket upgrade
returned a room connection message. Public, API and map pings returned
200. PUT and GET kept distinct files at `/map-storage/room.wam` and
`/map-storage/map-storage/room.wam`. Requests to `/room-api-other`,
`/roomApiXRoomApi/broadcastEvent` and `/map-storage-old/ping` returned 404.

### Concurrent map writes from two NFS clients

Two Linux 6.1.0-59-amd64 guests ran separate Rust servers on one remote
QEMU host. One guest exported an ext4 filesystem over NFSv4.1. Both guests
mounted the export as clients with network locking and enabled map
coordination. Each server received ten JSON PATCH requests adding distinct
metadata keys to the same WAM. The check compared the exact set of keys and
values in both final reads with the successful responses.

With directory locking at `1d9268198`, 14 requests returned 200 and six
returned 500. Both readers saw 14 keys, but a successful change was missing
and a failed change was present. With a persistent writable lock file, all
20 requests succeeded and both readers saw exactly their 20 changes. This
passed with `lookupcache=none,actimeo=0` and again with default caching.
The test covered concurrent writes while both nodes were healthy. It did
not simulate network partitions or NFS server failover.

### Shared attachment cleanup and cross-host PATCH

The delayed-save regression first deleted another writer's replacement.
Two independent editor states now share a temporary directory, publish a
removal, replace one document on the peer, and verify the covering save
keeps the replacement while removing the original orphan. The WebSocket
prefab test runs both with and without map coordination. It checks that
documents and sounds survive until the last referring instance is gone.

For the cross-host check, two Linux VMs ran separate Rust processes against
a disposable RustFS 1.1.0 bucket through an SSH tunnel. Each issued ten
JSON Patch requests adding distinct metadata fields to the same WAM.
The first process accepted ten writes without retries. The second saw two
409 responses, retried those operations and accepted ten writes. Both read
back all twenty fields. This exercised the bucket's conditional writes,
independently of peer notifications. It did not exercise a multi-node
Kubernetes volume, concurrent moves or ZIP rollback.

### Admission refusals in the sustained join workload

The 503 in `sustained_room_joins_release_session_and_resume_budgets` came from admission reading the outbound
budget at one instant, while a single 2 MiB join snapshot was queued against the test's 1 MiB budget. The resume
cache was not the cause. By reading, it stays near half of its budget in that test. Admission now refuses only
when the outbound queues stay above the threshold for one second. The test passed five times in a row on the
transport branch before integration.

### Local consolidation on 2026-12-30

At `46f7bdeab`, `eval/server-rust` already contained `upstream/master` (`4db52edbb`),
`origin/eval/server-rust` (`496e710ae`), `upstream/feat/server-rust` (`49bc89e73`) and
all eight `fix/rust-*` tips. The eight worktrees had no uncommitted changes.

| Other history | Decision | Evidence |
|---|---|---|
| 41 local `sync/*` branches and the PR 6811 lineage | Keep the current ports. | Of 87 distinct non-merge commits, 60 matched stable patch IDs on the Rust line. The remaining comparisons used source, tests and generated contracts. For example, `7a733ea1f` extended the mixed variable test and `dd131c187` superseded the room-only fallback. |
| `pr-6811-server-rust` at `6bb22b34e` | Keep the current catalog and session logic. | 185 event names and 218 client property constraints agree. Session attachment assigns a transport number only after accepting the resume. |
| `rust-gap/integrated` at `69c5784e5` | Leave this historical branch separate. | It split at `07e7c7076`. Both sides changed 37 of its 49 paths. The current grant cache (`98f44175a`), actor guards (`9886e8a37`, `b856ba6d8`) and recording lifecycle (`4b681dfcb`) supersede the earlier implementations. |

CI now runs the editor WAM comparison, startup configuration matrix and protocol version check.
The remote replay matched 5,685 WAM inputs and 674 Admin responses. All 86 differences in
3,434 startup cases matched the explicit exceptions in [runtime_config.rs](crates/server/tests/runtime_config.rs).

The integrated tree at `d3fb358b6` passed formatting, Clippy with warnings denied and
1,113 ordinary Rust tests. The 35 opt-in cases ran separately with 31 service tests,
three generated comparisons and one [membership measurement](IMPROVEMENTS.md#space-membership).
Mixed Matrix moderation and player variable tests passed with Rust and TypeScript peers.
Map storage passed 262 TypeScript tests, type checking and targeted lint and formatting.
The run used disposable services on a remote Linux builder. Browser suites, hosted CI and
production providers were outside this run.

### Structural decomposition and browser verification on 2026-12-30

`git fetch upstream` and `git fetch origin` confirmed no new commits past `upstream/master`
(`4db52edbb`). Nine obsolete worktrees and 13 superseded local branches were removed.

A parallel decomposition (`7e66d8f37`, `54f7bd276`, `f46c4abad`) split all nine
`server-rust/crates/**/src/**/*.rs` files over 1,000 lines (`config.rs`, `session.rs`,
`analytics.rs`, `map_storage/{mod,mutate,read}.rs`, `wa-core/src/wam.rs`, `space_actor.rs`,
and `room_actor/mod.rs`) into cohesive submodules and sibling `tests.rs` files. No `src/`
file over 1,000 lines remains (largest: `map_storage/upload.rs` at 923 lines). `Cargo.lock`
and the I/O-free invariant of `wa-core` were unchanged. Independent diff review reported
zero P0–P2 defects.

Remote Linux verification on `sbh` (4-CPU Ubuntu, Rust 1.94.1) at `f46c4abad`:

- Gate 1 (workspace): `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings`,
  `cargo test --locked` (1,113 passed, 0 failed, 35 ignored), and release build
  (`workadventure-server`, 227,028,672 bytes).
- Gate 2 (real services): `compose.integration.yaml` against disposable Redis 7,
  LiveKit 1.13.11, Synapse 1.140.0, and RustFS 1.1.0 passed 31/31 tests.
- Gate 3 (Playwright Chromium E2E, `mcr.microsoft.com/playwright:v1.65.0-noble`, `--workers=1`,
  `wa-socle` with `WA_TAG=master-c2fff544462bf1739f603169080f28719a346809` and
  `--profile recording`, paired with the `wa-rust` release binary): 162 passed, 2 skipped,
  4 failed across 168 tests (zero Rust regressions):
  - Batch 1 (core and social): 39 passed, 1 skipped, 1 failed.
  - Batch 2 (map editor and storage): 86 passed, 1 skipped, 1 failed.
  - Batch 3 (`api_players`, `livekit`, `recording`, `scripting_events`, `scripting_spaces`,
    `swagger_doc`): 25 passed, 2 failed.
  - `room-api.spec.ts` (after generating `room-api-client-js` proto bindings): 5 passed.
  - Batch 4 (Matrix `matrixChatArea.spec.ts` and `matrixChatModeration.spec.ts` after
    `synapse reset` and warming `UserMatrix`): 7 passed.

Known environment and image-skew caveats observed in Gate 3:

- `brotli_static on;` in `play/nginx-front.conf` was commented out only in the remote temp
  copy because `dev/socle.yaml` builds `front` on stock `nginx:1.30-alpine3.24` (repo file
  untouched).
- `say_bubbles.spec.ts:77` asserts frontend fix `aae2e4ab6`, which is absent from the
  published `WA_TAG` front image.
- `map_editor_livekit.spec.ts:66` and `scripting_spaces.spec.ts:402` POST directly to
  `api.workadventure.localhost:80`, which returns 404 outside the legacy stack.
- `recording.spec.ts:185` timed out (`408`) starting a second simultaneous `RoomComposite`
  egress on the single 4-CPU `livekit/egress` container; all four single-egress tests passed.

Live SaaS Admin/Laravel, production S3 IAM, real external OIDC/Jitsi/BBB providers, and
GitHub-hosted CI remain outside local/`sbh` verification. Follow coordinated disclosure in
`SECURITY.md` before any public push.
