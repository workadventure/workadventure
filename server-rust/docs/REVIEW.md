# Reviewing the Rust server

Start with [PARITY.md](../PARITY.md) for the rollout gates. Compare against `upstream/master`.
Review the following groups in order so that each implementation has a contract to check against.

| Group | Entry point | Review question |
|---|---|---|
| Wire and editor contracts | [Protobuf sources](../../messages/protos), [WAM generator](../tools/wam-contract.ts) | Do both clients see the same field defaults and error paths? |
| Domain rules | [Room](../crates/core/src/room/mod.rs), [space](../crates/core/src/space/mod.rs) | Who receives each event, including after a repeated operation? |
| Runtime | [Room actor](../crates/server/src/room_actor/mod.rs), [sessions](../crates/server/src/session.rs) | Which task owns each session, pending write and recording during shutdown? |
| HTTP and browser | [Bot scenarios](../crates/server/tests/bots), [browser specs](../../tests/tests) | Which responses deliberately differ from TypeScript, and what does the client do next? |
| Deployment | [CI](../../.github/workflows/continuous_integration.yml) | Can generated files be reproduced, and which integrations still need live verification? |

## Replay the editor comparison

Use a remote checkout with npm dependencies and generated TypeScript protobufs. Run from the repository root.

```sh
(
    set -eu
    matrix=$(mktemp)
    trap 'rm -f "$matrix"' EXIT
    node_modules/.bin/tsx --tsconfig server-rust/tools/tsconfig.json server-rust/tools/wam-contract.ts > "$matrix"
    WA_WAM_MATRIX="$matrix" cargo test --locked --manifest-path server-rust/Cargo.toml \
        -p wa-core --test wam_contract -- --ignored --nocapture
)
```

Review the [editor migration](../../libs/map-editor/src/Migrations/WamFileMigration.ts) alongside the
[Rust comparison](../crates/core/tests/wam_contract.rs). The comparison checks the document before PATCH.
Each implementation also checks its own repeatability. Persisted JSON can differ in unknown fields.

## Frontend review at 3a939efe8

Fallow 3.28.0 reported a failing review of the scoped JS/TS graph against `4db52edbb`.
It grouped 302 files into ten slices, deprioritized 34 files and collapsed 75 additional signals.
Triage the 76 dead-code signals, 90 complexity findings and 12 duplication groups before removing code.
The graph includes scripts invoked outside imports and omits some manifests. Tiled XML uses a TSX extension.

| Module | Importers outside the diff | Behavior to check |
|---|---:|---|
| LocalUserStore | 75 | Skipping corrupt room data can expose the stored world fallback. |
| GameScene | 45 | Closing the scene aborts ICE work and releases the conversation queue. |
| IframeListener | 22 | Only the source iframe receives the resolved player variable correction. |
| RoomConnection | 15 | Invitation IDs and Jitsi cancellation signals remain optional. |

The 45 focused frontend tests cover player variables, ICE servers, conversation groups, following and Jitsi.
Live SaaS Admin behavior remains unverified. Local substitutes only establish the contracts they exercise.
