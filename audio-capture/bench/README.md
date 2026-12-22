# Audio-capture bench

Drives `audio-gateway` and `audio-recorder` through the scenarios of `../CONTRACT.md`. It checks every byte the recorder writes to S3 against what the simulated browsers sent.

It is a workspace of the monorepo (TypeScript, run with `tsx`) and uses the protocol types generated in `@workadventure/messages`. Run `npm run ts-proto` in `messages/` first.

```bash
npm test                                   # bench self-tests
npm run bench -- correctness               # 6 tracks, 75 s, mute, lost audio, SyncPoints, both encoders
npm run bench -- reconnect                 # sockets cut every 10 s
npm run bench -- outage                    # cut for longer than the idle timeout: every track resumes in a second file
npm run bench -- crash-gateway             # SIGKILL each gateway once
npm run bench -- crash-recorder            # SIGKILL each recorder once
npm run bench -- load --tracks 1000 --duration 300 --procs 4 --gateways 1
```

CI runs the `correctness` scenario.

**Stack.** Each run recreates it from `compose.yml`:
- Redis 7 with AOF, and RustFS;
- 2 gateways and 2 recorders, built from the repository root, each limited to `CANDIDATE_CPUS` CPUs (default 1) and 512 MiB.

Host ports are `18xxx`. `--no-up` reuses the running stack.

**Simulated track.**
- Sends one batch of five 20 ms packets every 100 ms, taken from `fixtures/tone-10s.ogg`.
- Pings every 5 s and answers each `Pong` with a `SyncPoint`.
- Replays unacked batches after a reconnection.
- Ends with `End.stats`. Half of the tracks say `webcodecs`, the other half `wasm`.

**Report.** The JSON report is printed and written to `results/`. It holds:
- the ack latency percentiles measured by the clients;
- `docker stats` of the services (CPU average and max, memory max);
- reconnections and `Stop` reasons;
- the bench's own event-loop lag. If it is high, the bench is the bottleneck: raise `--procs`;
- every problem found in the S3 output.

The exit code is 0 only if every track ended with `Stop{ENDED}` and its files are exact.

**Real recordings.** `npm run compare` checks the browsers' files of a server in `AUTO_RECORDING_CAPTURE=both` against the egress's. Copy `auto-recordings/` and `auto-recordings-browser/` from its bucket into one folder first; it needs `ffmpeg`.

```bash
npm run compare -- <folder>
```

It pairs the files with the two `manifest.json` (same meeting, same speaker) and compares their loudness, 10 ms by 10 ms. For each speaker it prints:
- the lag between the two files, every 10 s: flat is good, a ramp is a clock drift, a step is a hole;
- the voice that only one of the two has;
- missing files, and files whose length is not the one in the manifest.

The exit code is 0 only if no speaker has a problem. Use it without the VAD: it leaves out what is not voice.

`keys/TEST-ONLY-*` is a throwaway ES256 key pair for the bench. Never use it anywhere else.
