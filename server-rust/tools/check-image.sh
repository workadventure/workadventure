#!/usr/bin/env bash
# Run against the exact single-platform image before promoting a multi-arch manifest.
set -euo pipefail
image=${1:?usage: check-image.sh IMAGE ARCHITECTURE}
arch=${2:?missing Docker architecture}
actual=$(docker image inspect --format '{{.Architecture}}' "$image")
if [[ "$actual" != "$arch" ]]; then
    echo "Expected $arch, got $actual" >&2
    exit 1
fi

hash=$("$(dirname "$0")/../api-version.sh")
fixture=$(mktemp -d)
network="wa-image-${fixture##*.}"
front=""
server=""
cleanup() {
    set +e
    if [[ -n "$server" ]]; then docker rm -f "$server" >/dev/null; fi
    if [[ -n "$front" ]]; then docker rm -f "$front" >/dev/null; fi
    docker network rm "$network" >/dev/null
    rm -rf "$fixture"
}
docker network create "$network" >/dev/null
trap cleanup EXIT
chmod 755 "$fixture"
echo '<html><head></head></html>' >"$fixture/index.html"
front=$(docker run --init -d --network "$network" --network-alias front \
    -v "$fixture:/usr/share/nginx/html:ro" nginx:1.27-alpine)
server=$(docker run --init -d --network "$network" --read-only --tmpfs /maps:uid=1000 \
    -p 127.0.0.1::3000 -p 127.0.0.1::3002 -e SECRET_KEY=image-smoke-test \
    -e ASSETS_INTERNAL_URL=http://front -e API_VERSION_HASH="$hash" "$image")
api="http://$(docker port "$server" 3000/tcp)"
maps="http://$(docker port "$server" 3002/tcp)"
fetch() { curl -fsS --max-time 5 "$@"; }
wait_for() {
    for _ in {1..40}; do
        if [[ "$(fetch "$api/$1" 2>/dev/null)" == "$2" ]]; then return; fi
        sleep 0.5
    done
    echo "Image failed to serve /$1" >&2
    return 1
}

wait_for ping pong
# Wait for a second fetch so a slow startup cannot mask acceptance of the first template.
for _ in {1..30}; do
    if [[ $(docker logs "$front" 2>&1 | grep -c 'GET /index.html HTTP' || true) -ge 2 ]]; then break; fi
    sleep 0.25
done
[[ $(docker logs "$front" 2>&1 | grep -c 'GET /index.html HTTP') -ge 2 ]]
[[ "$(curl -sS --max-time 5 -o /dev/null -w '%{http_code}' "$api/ready")" == 503 ]]
printf '<html><head><meta name="wa-api-version" content="%s"></head></html>' "$hash" >"$fixture/index.html"
wait_for ready ready
[[ "$(fetch "$api/api-version")" == "$hash" ]]

login=$(fetch -X POST "$api/anonymLogin")
token=$(jq -er '.authToken' <<<"$login")
uuid=$(jq -er '.userUuid' <<<"$login")
fetch -G "$api/me" --data-urlencode "token=$token" --data-urlencode 'playUri=https://play.test/@/org/world/room' |
    jq -e --arg uuid "$uuid" '.status == "ok" and .userUuid == $uuid' >/dev/null

index=$(fetch "$maps/ui/")
asset=$(grep -oE 'src="\./assets/[^"]+\.js"' <<<"$index" | head -1 | cut -d'"' -f2)
type=$(fetch "$maps/ui/${asset#./}" -o "$fixture/bundle.js" -w '%{content_type}')
[[ "$type" == application/javascript* && -s "$fixture/bundle.js" ]]
echo "$arch passed frontend readiness, protocol, anonymous login and map UI checks"
