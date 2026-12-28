#!/usr/bin/env bash
# Run the opt-in Redis and LiveKit scenarios alongside the normal Cargo suite.
set -euo pipefail
cd "$(dirname "$0")/.."
project="wa-rust-test-$$"
compose() { docker compose -p "$project" -f compose.integration.yaml "$@"; }
trap 'compose down --volumes' EXIT
compose up -d --wait --wait-timeout 60
redis=$(compose port redis 6379)
livekit=$(compose port livekit 7880)
export WA_TEST_REDIS_PORT="${redis##*:}" WA_TEST_LIVEKIT_PORT="${livekit##*:}"
# The manifest writer must resolve fixture credentials without consulting a host profile or metadata.
AWS_ACCESS_KEY_ID=manifest-fixture AWS_SECRET_ACCESS_KEY=fixture AWS_SESSION_TOKEN=fixture \
    AWS_EC2_METADATA_DISABLED=true cargo test --locked -p wa-server --lib --test bots --test livekit_server -- --ignored
