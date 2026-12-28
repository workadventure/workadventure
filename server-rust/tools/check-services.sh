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
cargo test --locked -p wa-server --lib --test bots --test livekit_server -- --ignored
