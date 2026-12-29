#!/usr/bin/env sh
# Both Admin tools import the pusher, which checks its environment at startup.
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
main="$repo"
if [ ! -f "$main/node_modules/tsx/dist/cli.mjs" ]; then
    main="$(dirname "$(git -C "$repo" rev-parse --path-format=absolute --git-common-dir)")"
fi
cd "$repo/play"
API_URL=back:50051 ICON_URL=http://icon MAP_STORAGE_API_TOKEN=x SECRET_KEY=x UPLOADER_URL=http://uploader \
    node "$main/node_modules/tsx/dist/cli.mjs" --tsconfig ../server-rust/tools/tsconfig.json "$here/$1"
