#!/bin/sh
# Start one isolated SaaS project. Go remains the default.
set -eu
. "$(dirname "$0")/common.sh"
dc config --quiet

# Prerequisites: port 80 free (unless it is already ours), memory.
if nc -z localhost 80 2>/dev/null && [ -z "$(dc ps -q traefik 2>/dev/null)" ]; then echo "port 80 is busy: stop what uses it" >&2; exit 1; fi
echo "Docker VM memory: $(docker info --format '{{.MemTotal}}') bytes; needs ~3 GB free"

if [ "$MODE" = rust ]; then
  # Build the frontend and the server from the same checkout. BuildKit reuses unchanged layers.
  ui=$(mktemp -d)
  trap 'rm -rf "$ui"' EXIT
  docker buildx build --load -f "$ROOT/play/Dockerfile" --target front -t wa-saas-rust-front:local "$ROOT"
  docker buildx build -f "$ROOT/map-storage/Dockerfile" --target ui-export --output "type=local,dest=$ui" "$ROOT"
  docker buildx build --load --target prod --build-context "protos=$ROOT/messages/protos" \
    --build-context "pusherdata=$ROOT/play/src/pusher/data" --build-context "mapui=$ui" \
    -t wa-saas-rust-server:local "$ROOT/server-rust"
else
  IMG=wa-saas-go-server:local
  if [ "${REBUILD_GO:-}" = 1 ] || ! docker image inspect "$IMG" >/dev/null 2>&1; then
    docker build --target prod --build-arg "API_VERSION=$(sh "$GO_SRC/api-version.sh")" --build-arg VERSION=1.0.0 -t "$IMG" "$GO_SRC"
  fi
fi

dc up -d
wait_for() {
  echo "Waiting for $1..."
  curl -fsS --max-time 5 --retry 90 --retry-all-errors --retry-delay 2 --retry-max-time 180 \
    -o /dev/null -H "Host: $1.workadventure.localhost" "http://localhost/$2"
}
wait_for admin images/general/logo.svg
wait_for play ready

if [ "$MODE" = rust ]; then
  version=$(curl -fsS --max-time 5 -H 'Host: play.workadventure.localhost' http://localhost/api-version)
  [ "$version" = "$WA_RUST_HASH" ] || { echo "Unexpected protocol version" >&2; exit 1; }
  if [ "${SEED:-}" = 1 ]; then dc exec -T admin php artisan migrate --seed --force; fi
else
  n=$(dc exec -T db mysql -uworkadventure -pworkadventure workadventure -Nse 'select count(*) from worlds' 2>/dev/null || echo 0)
  if [ "${SEED:-}" = 1 ] || [ "${n:-0}" = 0 ]; then
    dc exec -T admin php artisan migrate:fresh --seed --force
  fi
fi
echo "Ready: http://play.workadventure.localhost/@/wa/workadventure-premium/public  http://whitelabel.localhost/@/my/home"
