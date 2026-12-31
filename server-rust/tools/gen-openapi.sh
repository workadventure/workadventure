#!/usr/bin/env sh
# Regenerates the documents and Swagger UI in crates/server/openapi from the pusher's sources and
# installed swagger-ui-dist package. The Rust binary embeds the committed output. The dummy variables
# only satisfy the pusher's configuration check on import.
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
main="$(dirname "$(git -C "$repo" rev-parse --path-format=absolute --git-common-dir)")"
cd "$repo/play"
API_URL=back:50051 ICON_URL=http://icon MAP_STORAGE_API_TOKEN=x SECRET_KEY=x UPLOADER_URL=http://uploader \
    node "$main/node_modules/tsx/dist/cli.mjs" --tsconfig ../server-rust/tools/tsconfig.json ../server-rust/tools/openapi.ts ../server-rust/crates/server/openapi "$main/node_modules/swagger-ui-dist" > /dev/null
