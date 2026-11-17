# Audio-capture bench

Drives a candidate (`audio-capture/ts` or `audio-capture/go`) through the scenarios of `../CONTRACT.md` and checks
every byte the recorder writes to S3 against what the simulated browsers sent.

```bash
npm install
npm test                                              # bench self-tests
node run.mjs correctness    --candidate ts            # 6 tracks, 75 s, mute, lost audio, SyncPoints
node run.mjs reconnect      --candidate ts            # sockets cut every 10 s
node run.mjs crash-gateway  --candidate ts            # SIGKILL each gateway once
node run.mjs crash-recorder --candidate ts            # SIGKILL each recorder once
node run.mjs load           --candidate ts --tracks 1000 --duration 300 --procs 4 --gateways 1
```

Host ports are `18xxx` for ts and `28xxx` for go, so both stacks can run side by side (but compare performance one at a time). Each run recreates the stack (`compose.yml`: Redis 7 with AOF, RustFS, 2 gateways, 2 recorders, each candidate
container limited to `CANDIDATE_CPUS` CPUs, default 1, and 512 MiB). `--no-up` reuses the running stack.

A simulated track sends one batch of five 20 ms packets every 100 ms (taken from `fixtures/tone-10s.ogg`), pings every
5 s and answers each `Pong` with a `SyncPoint`. Unacked batches are replayed after a reconnection.

The JSON report (also in `results/`) holds the ack latency percentiles measured by the clients, `docker stats` of the
candidate containers (CPU average and max, memory max), reconnections, `Stop` reasons, the bench's own event-loop lag
(if it is high, the bench is the bottleneck: raise `--procs`) and every problem found in the S3 output.
The exit code is 0 only if every track ended with `Stop{ENDED}` and its files are exact.

`keys/TEST-ONLY-*` is a throwaway ES256 key pair for the bench. Never use it anywhere else.
