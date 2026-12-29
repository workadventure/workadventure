# Self-hosting WorkAdventure using Kubernetes Helm chart

> [!WARNING]
> If you haven't already, please check the [Setting up a self-hosted production environment](../../docs/others/self-hosting/install.md) guide
> before getting started.

This Helm chart deploys Workadventure on Kubernetes.

## Installation

    helm repo add workadventure https://charts.workadventu.re/
    helm install workadventure workadventure/workadventure

The chart reserves 11 characters for Service suffixes such as `-mapstorage`
and `-moderation`. Base names up to 52 characters stay unchanged. Longer
names use a shortened prefix and eight hexadecimal characters from the
original name's SHA-256 digest. Use a short, stable `fullnameOverride` if
external clients depend on predictable Service names.

## Rust moderation discovery

For a fixed group of Rust play pods, enable discovery so IP ban previews and
submissions include sessions from every replica. The default is off. Supply
a Kubernetes Secret in the release namespace with a dedicated, nonempty
`SERVER_MODERATION_TOKEN` key. Use printable ASCII without spaces. Keep TCP
50053 private to the play pods and encrypt pod traffic at the network layer.
The private listener carries credentials and IP addresses in plaintext.

```yaml
server:
  enabled: true
  moderation:
    enabled: true
    existingSecret: play-moderation
front:
  enabled: true
play:
  replicaCount: 2
  autoscaling:
    enabled: false
```

This example assumes a Rust image and storage accessible to all replicas.
The chart creates a headless Service for discovery. The Room API Ingress
continues to use a separate listener. Do not set a manual peer list alongside
discovery. A missing replica, an extra address or a failed RPC disables IP
selection and limits bans to the account.

The default peer credential only permits lookups. To relay kicks and bans to
sessions on other pods, add a distinct `SERVER_MODERATION_BAN_TOKEN` key to the
same Secret and set `server.moderation.relayBans: true`. Each pod needs the same
two values. Only the originating pod contacts Admin to store the ban. A peer
delivery failure does not roll back a recorded ban. A disconnected peer can
still have active sessions until a new access check or a separate eviction.

For cross-pod announcements, add a separate `SERVER_ANNOUNCEMENT_TOKEN` to
the same Secret and set `server.moderation.relayAnnouncements: true`. The
setting covers in-game announcements, HTTP messages and capacity warnings.
To relay room refreshes, global script events and external module messages,
add `SERVER_ADMIN_EVENT_TOKEN` and set `server.moderation.relayAdminEvents: true`.
The read credential alone allows `GET /rooms` to aggregate counts across pods.
Counts and global events can still reach available pods during a partial DNS
response if the caller is present and the expected pod count is not exceeded.

For shared map storage, add `SERVER_MAP_CHANGE_TOKEN` and set
`server.moderation.relayMapChanges: true` to invalidate remote caches and
notify players after HTTP map changes and successful editor saves. Use the
same storage root or bucket and the same domain layout on every pod.

Shared disk writers need read and write access to the persistent
`.wa-upload-lock` file in the storage root. The filesystem must honor
exclusive file locks across pods and make replacements visible to the next
writer. Keep this file in place during cleanup. Drain all writers before
upgrading from or rolling back to a release that locks the directory.
The two lock types cannot coordinate a rolling upgrade.

S3 storage must return ETags
and enforce If-Match and If-None-Match on writes. Route editor sessions and multi-file
operations for a physical map to one writer. A failed notification leaves
the committed file in place and logs a warning. Reload affected replicas before serving stale cached maps.

All relay options and room routing are independent and default to false. With
`routeRooms: true` but without `relayAdminEvents` or `relayAnnouncements`, the
matching Admin requests fail for rooms on other pods. With discovery
enabled, disabled write credentials override inherited environment values
with empty strings. Use distinct keys and values for each permission.

**Upgrades interrupt active sessions.** With room routing disabled, discovery uses `Recreate` to prevent
old and new replica groups from serving at once. DNS can lag pod replacements.
The expected count detects incomplete responses but cannot prove freshness
when one address replaces another. To return to local moderation, disable
`server.moderation.enabled` and run a single replica.

### Route Rust room sockets by room ID

With the fixed group above, set `server.moderation.routeRooms: true` and
add a distinct `SERVER_ROOM_ROUTING_TOKEN` to the same Secret. Use a random
high-entropy value. Restrict port 50053 to the play pods and use encrypted
pod networking. The private listener must support both HTTP/1.1 WebSocket
upgrades and HTTP/2 gRPC. The socket carries the browser token and room data.

This option replaces the play Deployment with a StatefulSet. Each room URL
selects a stable ordinal. Every public pod can accept the browser connection.
When necessary, it tunnels the socket to that ordinal through the headless
Service. The receiving pod verifies ownership and performs normal admission.
The ingress needs no special hashing or cookie affinity for these sockets.

Drain the old group before enabling or disabling routing, changing the
replica count or rotating the routing token. Avoid serving two groups at
once. For rollback, drain the StatefulSet, disable `routeRooms` and restore
one play replica. A restart of an owner loses its in-memory sessions.
Connections for an unavailable owner receive HTTP 503 until it returns.
A new address for the same ordinal does not reassign other rooms.
Ensure cluster DNS can resolve each pod through the headless Service before
admitting traffic. A successful play readiness probe checks the local
instance. It does not establish that remote owners are reachable.

When Room API is enabled, the same setting routes its five gRPC methods.
Use a routing token distinct from `ROOM_API_SECRET_KEY`. Keep authorization
and Room API settings consistent across pods. The entry pod checks the API
key and the room before forwarding. The owner checks the routing token and
the room assignment. An unavailable owner returns gRPC `UNAVAILABLE`.
Clients must subscribe again after losing a stream.

The same switch also assigns each space by its full world and space name.
A participant whose room runs on a different pod uses one private HTTP/2
connection per space. Allow for these connections in pod file descriptor
limits. A failed stream requires a fresh space join. It does not move the
room or replay space commands. Space membership, LiveKit coordination and
recording callbacks stay on the space owner. Losing that pod loses pending
in-memory callbacks. Upgrade all pods together before enabling this mode.

Set `play.externalSecretName` to a Secret containing `ADMIN_SOCKETS_TOKEN`.
The moderation Secret supplies the peer credentials separately.
With the same admin signing secret on every pod,
`/ws/admin/rooms` can watch rooms on multiple owners through one socket.
The gateway validates each command before forwarding any room IDs. The
routing credential grants access to private membership events, including
IP addresses. Keep it separate from public and moderation credentials.
Enable `server.moderation.relayBans` and configure the distinct
`SERVER_MODERATION_BAN_TOKEN` to deliver bans to other owners. Without
that credential, remote bans fail and the admin socket reports an error.
Some rooms can already have applied a ban when another delivery fails.

Storage still needs separate coordination. Different URLs for one physical
map can select different owners. Use one replica when operations require
process-local state.

## Room API Ingress

Set `play.ingress.roomApiEnabled: false` to keep the Room API Service
internal. With ingress enabled, the chart creates a separate gRPC Ingress
for either server. Multi-domain deployments use `play.ingress.roomApiDomainName`
or the generated Room API hostname. Include this hostname in the certificate
when providing a shared TLS secret.

For single-domain deployments, point the Room API client at the shared
hostname on port 443. Native gRPC requests keep their method path, such as
`/roomApi.RoomApi/listenVariable`. The separate `/room-api` route supports
clients that add this prefix. Both routes require the same API key.

With ingress-nginx, Room API event and variable subscriptions can be idle
for up to one hour between upstream reads. To change this interval, set
`nginx.ingress.kubernetes.io/proxy-read-timeout` to a quoted number of
seconds in `ingress.annotationsPath` for single-domain deployments or
`ingress.annotationsRoot` for multi-domain deployments. Those shared
annotation maps also affect other routes. Clients should resubscribe
after a timeout or disconnection.

NGINX uses the chart's default rewrite annotations. For Traefik, enable
the Kubernetes Ingress and CRD providers and install the `traefik.io`
Middleware CRD before deploying these values.

```yaml
singleDomain: true
ingress:
  enabled: true
  className: traefik
  traefikStripPrefix: true
  tls: true
  secretName: play-tls
```

The generated middleware strips the public prefix from `/api`, `/icon`,
`/room-api` and TypeScript map storage. The Room API Service uses h2c.
Rust map storage removes its own prefix, so a file stored under
`map-storage/a.wam` stays distinct from `a.wam`. Keep shared access policies
in `ingress.annotationsPath` and remove custom prefix-stripping middleware
before enabling this option.

## Version numbering and upgrading

Versions of the Helm chart are aligned with the versions of the WorkAdventure Docker image. 
When a new version of the WorkAdventure Docker images are released, a new version of the Helm chart is released as well.

> [!WARNING]
> This Helm chart is newer than the [Docker Compose install](../docker/README.md) and might change more frequently in the 
> coming month. Therefore, we do not (yet) guarantee the absence of breaking changes between minor or patch versions.
> When upgrading, please check changes in `values.yaml`. We will try to document breaking changes in the 
> [release notes](https://github.com/workadventure/workadventure/releases).


## Configuration

The chart is designed to work out of the box with the minimum required configuration.

The two compulsory parameters you need to provide are:
- the `domainName` parameter that should point to the domain name that will host WorkAdventure.
- the `m̀apstorage.secretEnv.AUTHENTICATION_PASSWORD` parameter that you should set to a password to access the map-storage container.

> [!NOTE]
> Please note that this chart does not provide SSL certificates generation by default.
> It is your responsibility to ensure certificates are correctly handled (either by providing
> one in an appropriate secret, by using CertManager to generate certificates automatically
> or by using Traefik as a reverse proxy properly configured to generate certificates).

For each pod, there is a corresponding `xxx.env` entry in the `values.yaml` file (that will map to a `ConfigMap`),
and a `xxx.secretEnv` entry (that will map to a `Secret`). There are many pre initialized variables in the template files
(all variables relative to the URLs). Additional entries can be easily added in the corresponding 
sections of the values file.

Furthermore, the `commonEnv` and `commonSecretEnv` sections can be used to add environment variables in all pods.

If you don't provide a `secretKey` (used to encode JWT tokens), the image will generate one for you.


For a complete reference of all available environment variables, see the [Environment Variables documentation](../../docs/others/self-hosting/env-variables.md) or use the original [docker-compose file](../docker/docker-compose.prod.yaml) for reference. Look at the [original configuration template](../docker/.env.prod.template) for more information about the available variables.

### WebSocket sticky session for reconnection

When running multiple replicas of the `play` service, the reconnect mechanism requires websocket affinity so reconnections from a browser tab return to the same pusher instance.

Enable cookie-based affinity on websocket routes with:

```yaml
play:
  ingress:
    sticky:
      enabled: true
      cookie:
        name: "wa_ws_affinity"
        httpOnly: true
        secure: true
        sameSite: "lax"
```

For local HTTP-only setups, set `play.ingress.sticky.cookie.secure: false`.

### Minimal sample configuration file

Assuming you are using the nginx ingress controller, and CertManager for the SSL certificates (with a cluster issuer named `letsencrypt-prod`), here is a minimal configuration file:

**values.yaml**
```yaml
domainName: example.com

singleDomain: true

ingress:
  enabled: true
  className: "nginx"
  tls: true
  secretName: "workadventure-cert"
  annotationsRoot:
    cert-manager.io/cluster-issuer: "letsencrypt-prod"
  annotationsPath:
    cert-manager.io/cluster-issuer: "letsencrypt-prod"

play:
  ingress:
    sticky:
      enabled: true

commonSecretEnv:
  # Secret token to connect to the map storage API.
  MAP_STORAGE_API_TOKEN: "123"

mapstorage:
  env:
    # Enable Bearer authentication for the map storage API so that we can connect using "npm run upload" in the map-starter-kit
    ENABLE_BEARER_AUTHENTICATION: "true"
  secretEnv:
    AUTHENTICATION_PASSWORD: "my-password"
```

## Upload your map

Before starting using WorkAdventure, you will need to upload your first map.

#### Uploading from the map starter kit

Design your own map using the [map starter kit](https://github.com/workadventure/map-starter-kit).
When you are happy with the result, [follow the steps in the "upload your map documentation"](https://docs.workadventu.re/map-building/tiled-editor/publish/wa-hosted)

From the starter-kit web-based interface, you can upload your map directly to your self-hosted instance.
You will need to provide the URL of your map storage API and the API token you configured in the `values.yaml` file (see `commonSecretEnv.MAP_STORAGE_API_TOKEN`).

#### Checking everything worked

Open your browser and go to `https://<your-domain>/map-storage/` (or `https://map-storage.<your-domain>` if you are 
using `singleDomain: false` in `values.yaml`).

You will be asked to authenticate. Use the credentials you configured in the `.env` file.

> **Note**
> Right now, authentication is limited to a single user credential in the map-storage container,
> hard coded in the `.env` file. This is not ideal, but works for now (the map-storage container
> is quite new). Contributions are welcome if you want to improve this.

You should see a link to the map you just uploaded.

Are you connected? Congratulations! Share the URL with your friends and start using WorkAdventure!

## Additional Configuration

### Enabling LiveKit server

This chart can deploy a LiveKit server (using the upstream `livekit/livekit-server` chart) and wire WorkAdventure `back` automatically.

The alternative is to deploy LiveKit separately, in a different namespace / cluster or on a dedicated VM. This chart
will help you getting started. If you are getting serious and installing large deployments, we recommend you to deploy 
LiveKit separately and connect it to WorkAdventure by setting the appropriate environment variables in `back` (`LIVEKIT_HOST`, `LIVEKIT_API_KEY`, `LIVEKIT_API_SECRET`).


> [!WARNING]
> LiveKit has infrastructure constraints that are stricter than standard HTTP services. Before enabling it:
> - Do not use a serverless or private Kubernetes cluster. LiveKit documents these as unsupported because additional NAT layers break WebRTC traffic.
> - LiveKit media requires direct network access (host networking model), so plan node capacity accordingly (typically one LiveKit pod per node).
> - Open and route LiveKit media ports correctly (UDP/TCP), in addition to HTTPS signaling.
> - In cloud environments, nodes must be publicly reachable for media traffic (public IP or equivalent external routing/load balancer setup compatible with LiveKit host networking).
>
> See LiveKit docs: [Kubernetes](https://docs.livekit.io/transport/self-hosting/kubernetes/), [Deployment](https://docs.livekit.io/transport/self-hosting/deployment/), [Ports and firewall](https://docs.livekit.io/transport/self-hosting/ports-firewall/).

When enabled:
- `LIVEKIT_HOST` is injected in `back` (unless you already set it manually in `commonEnv`, `back.env`, `commonSecretEnv` or `back.secretEnv`).
- `LIVEKIT_API_KEY` and `LIVEKIT_API_SECRET` are injected in `back` from a dedicated credentials secret (unless you already set them manually).
- If no credentials are provided, they are generated once and reused on upgrades.
- By default, LiveKit shares the WorkAdventure Redis instance using a dedicated alias service and Redis DB `2`.
- By default, a dedicated LiveKit ingress is created (`livekit.<domain>`), reusing root ingress defaults (`ingress.className`, `ingress.annotationsRoot`, `ingress.tls`, `ingress.secretName`).

**Sample configuration:**

```yaml
livekit:
  enabled: true
```

This is enough for the default setup:
- credentials are auto-generated and persisted.
- LiveKit shares WorkAdventure Redis with DB `2`.
- a dedicated ingress is created on `livekit{{ domainNamePrefix }}{{ domainName }}`.

`livekit.ingress.domainName` controls the hostname of the WorkAdventure-managed LiveKit ingress.
`livekit.host` controls the URL injected as `LIVEKIT_HOST` in WorkAdventure `back`.
By default, `livekit.host` is computed from `livekit.ingress.domainName` (or its default). Override `livekit.host` only when `back` must reach LiveKit through another URL (for example an external proxy/CDN URL).

Example overriding only non-default values:

```yaml
livekit:
  enabled: true
  ingress:
    domainName: "livekit.example.com"
    annotations:
      cert-manager.io/cluster-issuer: "letsencrypt-prod"
  # Optional when different from ingress host:
  # host: "https://livekit-api.example.com"
```

To use another Redis setup, override `livekit-server.livekit.redis` entirely (address, db, auth...).

To use another ingress setup, override `livekit.ingress.*`.
If you prefer the ingress mode of the upstream `livekit-server` chart, set `livekit-server.loadBalancer.type` accordingly and disable the WorkAdventure LiveKit ingress (`livekit.ingress.enabled=false`).

If you already manage credentials outside this chart, set `livekit.credentials.manageSecret: false` and point `livekit-server.storeKeysInSecret.existingSecret` to your secret.
That secret must expose `LIVEKIT_API_KEY`, `LIVEKIT_API_SECRET`, and the key file configured in `livekit-server.livekit.key_file`.

### TURN TLS certificate (cert-manager)

You can ask the WorkAdventure chart to generate a cert-manager `Certificate` for LiveKit TURN TLS.

```yaml
livekit:
  enabled: true
  turnCertificate:
    enabled: true
    # Optional when livekit-server.livekit.turn.secretName is set.
    secretName: "livekit-turn-tls"
    # Optional when livekit-server.livekit.turn.domain is set.
    commonName: "turn.example.com"
    issuerRef:
      name: "letsencrypt-prod"
      kind: "ClusterIssuer"
      group: "cert-manager.io"

livekit-server:
  livekit:
    turn:
      enabled: true
      domain: "turn.example.com"
      tls_port: 5349
      secretName: "livekit-turn-tls"
```

> [!NOTE]
> Since LiveKit 1.12, TURN does not relay to private IP addresses. If your LiveKit nodes only have private IPs (an
> on-premise cluster for instance), list them in `livekit-server.livekit.turn.allow_restricted_peer_cidrs`
> (e.g. `["10.0.0.0/8"]`), or users that can only reach LiveKit through TURN will not connect.

> [!NOTE]
> The LiveKit TURN server is only used internally by LiveKit. It cannot be used as a TURN server for WorkAdventure (for conversations where there are less than 4 people). The TURN variables used by WorkAdventure (`TURN_SERVER`, `TURN_USER`, `TURN_PASSWORD`, `TURN_STATIC_AUTH_SECRET`) still need to point to a valid Coturn server.

### Enabling meeting recording (LiveKit Egress)

WorkAdventure supports recording meetings using LiveKit Egress. Recordings are stored in an S3-compatible storage bucket.

To enable this feature:
- enable LiveKit server (`livekit.enabled=true`)
- enable LiveKit egress (`livekit.egress.enabled=true`)
- set `livekit.credentials.apiKey` and `livekit.credentials.apiSecret`
- set `livekit-egress.egress.api_key` and `livekit-egress.egress.api_secret` to the same values
- provide recording S3 credentials in `commonSecretEnv`

By default:
- `livekit-egress.egress.ws_url` points to `ws://workadventure-livekit-server:80` (a service alias managed by this chart)
- `livekit-egress.egress.redis.address` points to `workadventure-livekit-redis:6379` with DB `2`

See the [Meeting Recording documentation](../../docs/others/self-hosting/recording.md) for detailed setup instructions.

**Sample configuration:**

```yaml
livekit:
  enabled: true
  egress:
    enabled: true
  credentials:
    # The egress chart requires explicit values.
    apiKey: "my-livekit-key"
    apiSecret: "my-livekit-secret"

livekit-egress:
  egress:
    api_key: "my-livekit-key"
    api_secret: "my-livekit-secret"

commonSecretEnv:
  LIVEKIT_RECORDING_S3_ENDPOINT: "https://s3.eu-west-1.amazonaws.com"
  LIVEKIT_RECORDING_S3_ACCESS_KEY: "your-access-key"
  LIVEKIT_RECORDING_S3_SECRET_KEY: "your-secret-key"
  LIVEKIT_RECORDING_S3_BUCKET: "workadventure-recordings"
  LIVEKIT_RECORDING_S3_REGION: "eu-west-1"
```

### Serving the assets from a separate "front" container

By default, the TypeScript `play` container serves the web page, the WebSocket API and all the JS/CSS assets. With `front.enabled=true`,
the assets are served by a dedicated nginx container on `assets.<domainName>` (or `front.ingress.domainName`). You can then
upgrade the front alone by changing `front.image.tag`: the `play` pods are not restarted, so nobody is disconnected.

See [Separate assets container](../../docs/others/self-hosting/assets-container.md) for how it works and its limits.

```yaml
front:
  enabled: true
  # Optional: defaults to assets.<domainName>
  ingress:
    domainName: "assets.example.com"
```

With the TypeScript `play` container, `front.enabled` is not supported in `singleDomain` mode.

The Rust server (`server.enabled=true`) works in both modes and always needs a front, because its image contains none.
The chart refuses to render without `front.enabled` or an `ASSETS_INTERNAL_URL` in `play.env`.
