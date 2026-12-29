#!/usr/bin/env bash
# Run from a Linux checkout with npm dependencies and a matching Linux server binary.
set -euo pipefail
cd "$(dirname "$0")/../.."
binary=$(realpath "${1:-server-rust/target/debug/workadventure-server}")
test -x "$binary"
network=$(docker network create --internal "wa-media-$$")
containers=()
cleanup() {
    for id in "${containers[@]}"; do docker rm -f "$id" >/dev/null || true; done
    docker network rm "$network" >/dev/null
}
trap cleanup EXIT
start() {
    containers+=("$(docker run --init --network "$network" -d "$@")")
}
start --network-alias livekit livekit/livekit-server:v1.13.11 --dev --bind 0.0.0.0
for slot in 0 1; do
    pod=play-$slot
    start --network-alias moderation.test --network-alias "$pod.moderation.test" \
        -v "$binary:/server:ro" -e SECRET_KEY=fixture -e SERVER_MODERATION_TOKEN=reader-test \
        -e SERVER_ROOM_ROUTING_TOKEN=route-test -e SERVER_ROOM_ROUTING_POD="$pod" \
        -e SERVER_MODERATION_SERVICE=moderation.test -e SERVER_MODERATION_REPLICAS=2 \
        -e SERVER_HTTP_PORT=3100 -e PUSHER_WS_PORT=3001 -e STORAGE_DIRECTORY=/tmp/maps -e ADMIN_API_TOKEN=fixture \
        -e LIVEKIT_HOST=http://livekit:7880 -e LIVEKIT_API_KEY=devkey -e LIVEKIT_API_SECRET=secret \
        -e MAX_USERS_FOR_WEBRTC=1 \
        -v /etc/ssl/certs/ca-certificates.crt:/etc/ssl/certs/ca-certificates.crt:ro \
        node:24-bookworm-slim sh -ec '
            mkdir /tmp/maps
            echo "{\"properties\":[]}" > /tmp/maps/room.tmj
            for name in A C; do
                echo "{\"version\":\"2.1.0\",\"mapUrl\":\"./room.tmj\",\"areas\":[],\"entities\":{},\"entityCollections\":[]}" > "/tmp/maps/room $name.wam"
            done
            export SERVER_MODERATION_POD_IP=$(hostname -i)
            exec /server'
done
docker run --init --rm --network "$network" -w /wa \
    -v "$PWD/node_modules:/wa/node_modules:ro" \
    -v "$PWD/messages/protos:/wa/messages/protos:ro" \
    -v "$PWD/server-rust/tools/replica-media.cjs:/wa/server-rust/tools/replica-media.cjs:ro" \
    mcr.microsoft.com/playwright:v1.65.0-noble node server-rust/tools/replica-media.cjs
