#!/usr/bin/env bash
# Run the opt-in Redis, LiveKit and Synapse scenarios alongside the normal Cargo suite.
set -euo pipefail
cd "$(dirname "$0")/.."
project="wa-rust-test-$$"
compose() { docker compose -p "$project" -f compose.integration.yaml "$@"; }
trap 'compose down --volumes' EXIT
compose up -d --wait --wait-timeout 60
redis=$(compose port redis 6379)
livekit=$(compose port livekit 7880)
synapse=$(compose port synapse 8008)
export WA_TEST_SYNAPSE_PORT="${synapse##*:}"
for account in admin alice; do
    role=--no-admin
    if [[ "$account" == admin ]]; then role=--admin; fi
    compose exec -T synapse register_new_matrix_user -c /data/homeserver.yaml \
        -u "$account" -p area-fixture "$role" http://127.0.0.1:8008 </dev/null
done
export WA_TEST_REDIS_PORT="${redis##*:}" WA_TEST_LIVEKIT_PORT="${livekit##*:}"
# The manifest writer must resolve fixture credentials without consulting a host profile or metadata.
AWS_ACCESS_KEY_ID=manifest-fixture AWS_SECRET_ACCESS_KEY=fixture AWS_SESSION_TOKEN=fixture \
    AWS_EC2_METADATA_DISABLED=true cargo test --locked -p wa-server --lib --test bots --test livekit_server -- --ignored
