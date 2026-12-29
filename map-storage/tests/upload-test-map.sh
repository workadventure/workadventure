#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"
base=http://map-storage.workadventure.localhost
options=(--silent --show-error)
if [[ ${1:-} == --single-domain ]]; then
    base=https://play.workadventure.localhost/map-storage
    options+=(--insecure)
fi

# Playwright also reuses this archive when resetting the maps.
rm -f assets.zip
(cd assets && zip -qr ../assets.zip *)

# Traefik can start before the storage route is reachable. Retry only the read.
deadline=$((SECONDS + 60))
until [[ $(curl "${options[@]}" --fail --max-time 3 "$base/ping" 2>/dev/null) == pong ]]; do
    if (( SECONDS >= deadline )); then
        echo "Map storage did not become ready at $base/ping" >&2
        exit 1
    fi
    sleep 1
done

curl "${options[@]}" --max-time 120 --fail-with-body --location --max-redirs 0 \
    --basic -u john.doe:password -F 'file=@assets.zip' "$base/upload"
