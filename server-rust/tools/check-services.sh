#!/usr/bin/env bash
# Run the opt-in Redis, LiveKit, RustFS and Synapse scenarios alongside the normal Cargo suite.
set -euo pipefail
cd "$(dirname "$0")/.."
project="wa-rust-test-$$"
unset WA_TEST_MATRIX_PEER WA_TEST_PLAYER_PEER
compose() { docker compose -p "$project" -f compose.integration.yaml "$@"; }
trap 'compose down --volumes' EXIT
if [[ ${1:-} == --mixed-players ]]; then
    cargo test --locked -p wa-server --test bots --no-run
    compose up -d --wait --wait-timeout 60 redis
    redis=$(compose port redis 6379)
    export WA_TEST_REDIS_PORT="${redis##*:}" WA_TEST_PLAYER_PEER="$project:players"
    (cd ../back && npm test -- --run tests/RedisPlayersVariablesRepository.test.ts) &
    peer=$!
    status=0
    cargo test --locked -p wa-server --test bots -- --ignored --exact \
        world_variables::local_wam_world_variables_follow_the_player_only_within_the_storage_origin || status=$?
    wait "$peer" || status=$?
    exit "$status"
fi

compose up -d --wait --wait-timeout 60
redis=$(compose port redis 6379)
livekit=$(compose port livekit 7880)
synapse=$(compose port synapse 8008)
rustfs=$(compose port rustfs 9000)
export WA_TEST_S3_PORT="${rustfs##*:}"
export WA_TEST_SYNAPSE_PORT="${synapse##*:}"
for account in admin alice; do
    role=--no-admin
    if [[ "$account" == admin ]]; then role=--admin; fi
    compose exec -T synapse register_new_matrix_user -c /data/homeserver.yaml \
        -u "$account" -p area-fixture "$role" http://127.0.0.1:8008 </dev/null
done
export WA_TEST_REDIS_PORT="${redis##*:}" WA_TEST_LIVEKIT_PORT="${livekit##*:}"
if [[ ${1:-} == --mixed-matrix ]]; then
    # Compile before either peer starts its 30-second wait. Each run has a fresh Synapse login budget.
    cargo test --locked -p wa-server --test bots --no-run
    export WA_TEST_MATRIX_PEER="$project:matrix"
    (cd ../play && npm test -- --run tests/pusher/SharedMatrixAreas.test.ts) &
    peer=$!
    status=0
    cargo test --locked -p wa-server --test bots -- --ignored --exact \
        synapse::synapse_keeps_tabs_on_other_replicas_until_the_final_exit || status=$?
    wait "$peer" || status=$?
    exit "$status"
fi

# The manifest writer must resolve fixture credentials without consulting a host profile or metadata.
AWS_ACCESS_KEY_ID=manifest-fixture AWS_SECRET_ACCESS_KEY=fixture AWS_SESSION_TOKEN=fixture \
    AWS_EC2_METADATA_DISABLED=true cargo test --locked -p wa-server --lib --test bots --test livekit_server -- --ignored
