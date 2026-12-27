import type { Readable, Unsubscriber } from "svelte/store";
import captureWorkletUrl from "./CaptureWorkletProcessor.ts?worker&url";
import { AudioCaptureUplink } from "./AudioCaptureUplink";
import type { WorkletBatch } from "./CaptureWorkletProcessor";
import type { EncodedBatch, OpusWorkerReply } from "./OpusEncoderWorker";
import OpusEncoderWorker from "./OpusEncoderWorker?worker&inline";
import { EnergyDetector, VoiceGate } from "./VoiceGate";

const SAMPLE_RATE = 48000;
const PACKET_SAMPLES = 960;
const PACKETS_PER_BATCH = 5;
/**
 * Nobody listens to this context, so it can wait: with the default buffer (5 ms), a busy audio thread loses speech.
 * Not more: at 170 ms, `getOutputTimestamp()` goes wrong when the audio thread is busy, and the sync points with it.
 */
const LATENCY_HINT_S = 0.04;
/** libopus' lookahead at 48 kHz, when the encoder does not give its OpusHead. */
const DEFAULT_PRE_SKIP = 312;
/** `resume()` may never settle (no user gesture yet, iOS): the worklet starts counting whenever it does. */
const RESUME_TIMEOUT_MS = 200;
/** The gestures that let a page play audio, mouse, touch and keyboard, and the return to a tab put to sleep. */
const RESUME_EVENTS = ["pointerdown", "pointerup", "touchend", "keydown", "visibilitychange"] as const;
/** How long `stop()` waits for the gateway to acknowledge everything before leaving anyway. */
const END_TIMEOUT_MS = 10_000;

/**
 * How the browser encodes Opus: "webcodecs" (AudioEncoder), "wasm" (libopus, when AudioEncoder has no Opus), or "none"
 * when neither works.
 */
export type CaptureEncoder = "webcodecs" | "wasm" | "none";

let opusModule: Promise<WebAssembly.Module> | undefined;

/**
 * Compiles libopus once per page. The dynamic import keeps the .wasm out of the pages that encode with WebCodecs: they
 * never call this. Not `compileStreaming`: it needs the `application/wasm` type, which an ASSETS_URL origin may not
 * send.
 */
export function loadOpusWasm(): Promise<WebAssembly.Module> {
    opusModule ??= import("@evan/opus/wasm/opus.wasm?url")
        .then(({ default: url }) => fetch(url))
        .then((response) => {
            if (!response.ok) {
                throw new Error(`Fetching libopus: HTTP ${response.status}`);
            }
            return response.arrayBuffer();
        })
        .then((bytes) => WebAssembly.compile(bytes))
        .catch((error: unknown) => {
            opusModule = undefined; // A failed fetch is tried again at the next capture.
            throw error;
        });
    return opusModule;
}

/**
 * Captures the local microphone for the audio gateway, in a context of its own so its sample counter is the track's
 * timeline: it keeps counting whatever happens to the microphone (muted, changed, gone), and the gaps are silence.
 */
export class AudioCaptureSession {
    private readonly context = new AudioContext({ sampleRate: SAMPLE_RATE, latencyHint: LATENCY_HINT_S });
    private worklet: AudioWorkletNode | undefined;
    private source: MediaStreamAudioSourceNode | undefined;
    private streamUnsubscriber: Unsubscriber | undefined;
    /** The WebCodecs encoder, or in the WASM fallback the worker libopus runs in, and what waits for its answer. */
    private readonly encoder: AudioEncoder | undefined;
    private opusWorker: Worker | undefined;
    private onEncoded: ((batch?: EncodedBatch) => void) | undefined;
    private uplink: AudioCaptureUplink | undefined;
    private pendingToken: string | undefined;
    private packets: Uint8Array[] = [];
    private packetsFirstSampleIndex = 0;
    /**
     * The speech encoded since the last flush: the sample index of the next packet, and where the samples given to the
     * encoder end. Counted here because `chunk.timestamp` is not reliable: Firefox shifts it by the encoder's lookahead
     * and does not follow the input's timestamps after a flush.
     */
    private run: { nextPacket: number; end: number } | undefined;
    /**
     * The context's counter stands still while the browser suspends it: what the pauses lasted is added to its indexes,
     * or all that follows would be placed too early in the recording.
     */
    private pausedSamples = 0;
    private paused = false;
    private lastBatchAtMs: number | undefined;
    private stopping = false;
    private closed = false;
    private endTimer: ReturnType<typeof setTimeout> | undefined;
    private readonly encodeTimes = new EncodeTimes();
    /** The batches in the worklet's order: a silence batch waits for the packets of the speech before it. */
    private batches: Promise<void> = Promise.resolve();
    private speaking = false;
    /** With the voice activity detection: what decides which heard batches go as audio. */
    private readonly gate: VoiceGate<WorkletBatch> | undefined;
    private readonly detector = new EnergyDetector();
    private heardSamples = 0;
    private voicedSamples = 0;
    private capturedSamples = 0;
    private vadMs = 0;

    constructor(
        private readonly options: {
            gatewayUrl: string;
            trackId: string;
            encoder: "webcodecs" | "wasm";
            token: string;
            /** Send the batches without speech as silence. */
            vad: boolean;
            microphone: Readable<MediaStream | undefined>;
            requestToken: () => void;
            /** The gateway has not answered for a while: the capture goes on trying. */
            onUnreachable: () => void;
            onStopped: (reason: string) => void;
        },
    ) {
        this.pendingToken = options.token;
        this.gate = options.vad ? new VoiceGate() : undefined;
        if (options.encoder === "wasm") {
            return;
        }
        this.encoder = new AudioEncoder({
            output: (chunk, metadata) => this.handlePacket(chunk, metadata),
            error: (error) => {
                console.error("Audio capture: the Opus encoder failed", error);
                this.close("encoder-error");
            },
        });
        this.encoder.configure({
            codec: "opus",
            sampleRate: SAMPLE_RATE,
            numberOfChannels: 1,
            bitrate: 32000,
            opus: { frameDuration: (PACKET_SAMPLES * 1e6) / SAMPLE_RATE },
        });
    }

    /**
     * WebCodecs when this browser has an Opus AudioEncoder (a browser that throws on the question has none), else
     * libopus in WASM if it loads, else none.
     */
    public static async chooseEncoder(loadWasm = loadOpusWasm): Promise<CaptureEncoder> {
        if (await webCodecsEncodesOpus()) {
            return "webcodecs";
        }
        try {
            await loadWasm();
            return "wasm";
        } catch (error) {
            console.warn("Audio capture: libopus WASM did not load", error);
            return "none";
        }
    }

    public async start(): Promise<void> {
        await this.context.audioWorklet.addModule(captureWorkletUrl);
        if (this.options.encoder === "wasm") {
            const opus = await loadOpusWasm(); // Already compiled by chooseEncoder().
            if (this.stopping) {
                return;
            }
            this.startOpusWorker(opus);
        }
        if (this.stopping) {
            return;
        }
        this.worklet = new AudioWorkletNode(this.context, "audio-capture-worklet-processor", {
            numberOfInputs: 1,
            numberOfOutputs: 1,
            channelCount: 1,
            channelCountMode: "explicit",
        });
        this.worklet.port.onmessage = (event: MessageEvent<WorkletBatch>) => {
            this.release(this.decide(this.onTimeline(event.data)));
        };
        // A worklet only runs when connected to the destination: through a muted gain, so nothing is heard.
        const mute = this.context.createGain();
        mute.gain.value = 0;
        this.worklet.connect(mute).connect(this.context.destination);
        this.streamUnsubscriber = this.options.microphone.subscribe((stream) => this.plug(stream));
        this.context.addEventListener("statechange", this.resumeIfPaused);
        for (const event of RESUME_EVENTS) {
            document.addEventListener(event, this.resumeIfPaused, true);
        }
        this.resumeIfPaused();
        await Promise.race([
            this.context.resume().catch(() => undefined), // `resumeIfPaused` tries again.
            new Promise<void>((resolve) => {
                setTimeout(resolve, RESUME_TIMEOUT_MS);
            }),
        ]);
    }

    private startOpusWorker(opus: WebAssembly.Module): void {
        const failed = (error: string) => {
            console.error("Audio capture: libopus WASM failed in its worker", error);
            this.close("encoder-error");
        };
        try {
            this.opusWorker = new OpusEncoderWorker();
            this.opusWorker.onmessage = ({ data }: MessageEvent<OpusWorkerReply>) => {
                if ("error" in data) {
                    failed(data.error);
                } else {
                    this.onEncoded?.(data);
                }
            };
            // Also a worker that could not load, or that the page's CSP refused.
            this.opusWorker.onerror = (event) => failed(event.message);
            this.opusWorker.postMessage(opus);
        } catch (error) {
            failed(String(error));
        }
    }

    /** One batch at a time: `batches` waits for each before the next. Nothing when the session closes meanwhile. */
    private encodeInWorker(worker: Worker, pcm: Float32Array<ArrayBuffer>): Promise<EncodedBatch | undefined> {
        return new Promise((resolve) => {
            this.onEncoded = resolve;
            worker.postMessage(pcm, [pcm.buffer]);
        });
    }

    /**
     * The browser suspends a context without a user gesture, when the audio device changes, or during a call (iOS,
     * "interrupted"): tried again on each change of state, and on each gesture since only a gesture may be allowed to.
     */
    private readonly resumeIfPaused = (): void => {
        if (this.stopping || this.context.state === "running" || this.context.state === "closed") {
            return;
        }
        this.paused = true;
        this.context
            .resume()
            .catch((error: unknown) => console.warn("Audio capture: could not resume the context", error));
    };

    /** The batch with its index on the track's timeline, pauses of the context included. */
    private onTimeline(batch: WorkletBatch): WorkletBatch {
        const now = Date.now(); // Unlike performance.now(), it goes on while the computer sleeps.
        // A wait before the first batch is not a pause: that batch may even come before we see the state "running".
        if (this.paused && (this.lastBatchAtMs === undefined || this.context.state === "running")) {
            this.paused = false;
            if (this.lastBatchAtMs !== undefined) {
                const elapsed = Math.round(((now - this.lastBatchAtMs) * SAMPLE_RATE) / 1000);
                this.pausedSamples += Math.max(0, elapsed - batch.samples);
            }
        }
        this.lastBatchAtMs = now;
        return { ...batch, firstSampleIndex: batch.firstSampleIndex + this.pausedSamples };
    }

    /** The token the back sent after `requestToken`: reconnects the gateway. */
    public setToken(token: string): void {
        if (this.uplink) {
            this.uplink.setToken(token);
        } else {
            this.pendingToken = token;
        }
    }

    /** Sends what the encoder still holds, then End: the gateway closes once everything is durable. */
    public async stop(): Promise<void> {
        if (this.stopping) {
            return;
        }
        this.stopping = true;
        this.unplug();
        if (this.worklet) {
            this.worklet.port.onmessage = null;
        }
        this.release(this.gate?.flush() ?? []);
        await this.batches;
        await this.flushEncoder();
        this.sendPackets();
        if (this.uplink) {
            this.uplink.end();
            // The gateway is gone for good: what is not acknowledged now is lost (accepted, like a closed tab).
            this.endTimer = setTimeout(() => this.close("end-timeout"), END_TIMEOUT_MS);
        } else {
            this.close("ENDED");
        }
    }

    private plug(stream: MediaStream | undefined): void {
        this.unplug();
        if (!stream || stream.getAudioTracks().length === 0 || !this.worklet) {
            return;
        }
        this.source = this.context.createMediaStreamSource(stream);
        this.source.connect(this.worklet);
    }

    private unplug(): void {
        this.source?.disconnect();
        this.source = undefined;
    }

    /** Whether each batch goes as audio, in order: all of them without the voice activity detection. */
    private decide(batch: WorkletBatch): { batch: WorkletBatch; speech: boolean }[] {
        this.capturedSamples += batch.samples;
        if (batch.heard) {
            this.heardSamples += batch.samples;
        }
        if (!this.gate) {
            return [{ batch, speech: true }];
        }
        const startedAt = performance.now();
        const released = this.gate.push(batch, this.detector.voiced(batch.levels));
        this.vadMs += batch.levelMs + performance.now() - startedAt;
        return released;
    }

    private release(batches: { batch: WorkletBatch; speech: boolean }[]): void {
        for (const { batch, speech } of batches) {
            this.batches = this.batches
                .then(() => this.handleBatch(batch, speech))
                .catch((error: unknown) => console.error("Audio capture: a batch was lost", error));
        }
    }

    /**
     * Encodes what a microphone was connected for and, with the voice activity detection, someone spoke in. The rest
     * (silence, not on air in this space, muted, no microphone) goes as silence batches: no Opus packet, just how many
     * samples, so a space we do not speak in costs next to nothing.
     */
    private async handleBatch(batch: WorkletBatch, speech = true): Promise<void> {
        if (batch.heard && speech) {
            this.speaking = true;
            this.voicedSamples += batch.samples;
            if (this.opusWorker) {
                // Its lookahead is the default pre-skip. The packets come at once, with the batch's own index, so a
                // jump of the counter needs nothing here.
                const encoded = await this.encodeInWorker(this.opusWorker, batch.pcm);
                if (encoded) {
                    this.encodeTimes.add(encoded.encodeMs, batch.samples);
                    this.uplink ??= this.createUplink(DEFAULT_PRE_SKIP);
                    this.uplink.sendFrames(batch.firstSampleIndex, encoded.packets);
                }
                return;
            }
            if (this.run && this.run.end !== batch.firstSampleIndex) {
                // The counter jumped: the packets of a run follow each other, so what comes after starts another one.
                await this.flushEncoder();
                this.sendPackets();
            }
            this.encode(batch);
            return;
        }
        if (this.speaking) {
            // The packets of the speech go first: the recorder wants the batches in sample order.
            this.speaking = false;
            await this.flushEncoder();
            this.sendPackets();
        }
        // ponytail: a capture that starts silent announces the default pre-skip, libopus' at 48 kHz as browsers use it.
        this.uplink ??= this.createUplink(DEFAULT_PRE_SKIP);
        this.uplink.sendSilence(batch.firstSampleIndex, batch.samples);
    }

    private async flushEncoder(): Promise<void> {
        try {
            await this.encoder?.flush();
        } catch {
            // Already closed by an error: nothing more to send.
        }
        this.run = undefined;
    }

    private encode({ firstSampleIndex, pcm }: WorkletBatch): void {
        if (this.encoder?.state !== "configured") {
            return;
        }
        const data = new AudioData({
            format: "f32",
            sampleRate: SAMPLE_RATE,
            numberOfChannels: 1,
            numberOfFrames: pcm.length,
            timestamp: (firstSampleIndex * 1e6) / SAMPLE_RATE,
            data: pcm,
        });
        this.run ??= { nextPacket: firstSampleIndex, end: firstSampleIndex };
        this.run.end += pcm.length;
        const startedAt = performance.now();
        this.encoder.encode(data);
        this.encodeTimes.add(performance.now() - startedAt, pcm.length);
        data.close();
    }

    private handlePacket(chunk: EncodedAudioChunk, metadata: EncodedAudioChunkMetadata | undefined): void {
        if (!this.uplink) {
            this.uplink = this.createUplink(preSkipOf(metadata));
        }
        if (!this.run || this.run.nextPacket >= this.run.end) {
            // Chromium's flush() pads the encoder's lookahead into one more packet, after the batch: the silence
            // batch that follows covers that time, and two batches must never overlap.
            return;
        }
        const sampleIndex = this.run.nextPacket;
        this.run.nextPacket += PACKET_SAMPLES;
        const bytes = new Uint8Array(chunk.byteLength);
        chunk.copyTo(bytes);
        if (this.packets.length === 0) {
            this.packetsFirstSampleIndex = sampleIndex;
        }
        this.packets.push(bytes);
        if (this.packets.length === PACKETS_PER_BATCH) {
            this.sendPackets();
        }
    }

    private sendPackets(): void {
        if (this.packets.length > 0) {
            this.uplink?.sendFrames(this.packetsFirstSampleIndex, this.packets);
            this.packets = [];
        }
    }

    private createUplink(preSkip: number): AudioCaptureUplink {
        const uplink = new AudioCaptureUplink({
            gatewayUrl: this.options.gatewayUrl,
            trackId: this.options.trackId,
            preSkip,
            encoder: this.options.encoder,
            encodeStats: () => ({
                ...this.encodeTimes.percentiles(),
                vad: this.gate !== undefined,
                heardSamples: this.heardSamples,
                voicedSamples: this.voicedSamples,
                vadMsPerSecond: this.capturedSamples > 0 ? (this.vadMs * SAMPLE_RATE) / this.capturedSamples : 0,
            }),
            requestToken: this.options.requestToken,
            onUnreachable: this.options.onUnreachable,
            clockNow: () => {
                if (this.paused || this.context.state !== "running") {
                    // Until the first batch after a pause, its length is not in the index yet: the recorder would see
                    // the clock ahead of the audio, and fill the pause a second time.
                    return undefined;
                }
                const { contextTime, performanceTime } = this.context.getOutputTimestamp();
                return {
                    perfNowMs: performanceTime ?? performance.now(),
                    sampleIndex:
                        Math.round((contextTime ?? this.context.currentTime) * SAMPLE_RATE) + this.pausedSamples,
                };
            },
            onStopped: (reason) => this.close(reason),
        });
        if (this.pendingToken) {
            uplink.setToken(this.pendingToken);
            this.pendingToken = undefined;
        }
        return uplink;
    }

    private close(reason: string): void {
        if (this.closed) {
            return;
        }
        this.closed = true;
        this.stopping = true;
        clearTimeout(this.endTimer);
        this.context.removeEventListener("statechange", this.resumeIfPaused);
        for (const event of RESUME_EVENTS) {
            document.removeEventListener(event, this.resumeIfPaused, true);
        }
        this.streamUnsubscriber?.();
        this.streamUnsubscriber = undefined;
        this.unplug();
        this.worklet?.disconnect();
        if (this.encoder && this.encoder.state !== "closed") {
            this.encoder.close();
        }
        this.opusWorker?.terminate();
        this.opusWorker = undefined;
        this.onEncoded?.(); // The worker will not answer: do not leave stop() waiting for it.
        this.uplink?.stop(reason);
        if (this.context.state !== "closed") {
            this.context.close().catch((error: unknown) => console.warn("Audio capture: closing the context", error));
        }
        this.options.onStopped(reason);
    }
}

/** The pre-skip of the encoder's OpusHead (RFC 7845, bytes 10-11), when it gives one. */
export function preSkipOf(metadata: EncodedAudioChunkMetadata | undefined): number {
    const description = metadata?.decoderConfig?.description;
    if (!description) {
        return DEFAULT_PRE_SKIP;
    }
    const bytes = ArrayBuffer.isView(description)
        ? new Uint8Array(description.buffer, description.byteOffset, description.byteLength)
        : new Uint8Array(description);
    if (bytes.length < 12 || new TextDecoder().decode(bytes.subarray(0, 8)) !== "OpusHead") {
        return DEFAULT_PRE_SKIP;
    }
    return bytes[10] | (bytes[11] << 8);
}

/** Whether this browser has a WebCodecs Opus encoder; a browser that throws on the question has none. */
async function webCodecsEncodesOpus(): Promise<boolean> {
    try {
        if (typeof AudioEncoder === "undefined") {
            return false;
        }
        const { supported } = await AudioEncoder.isConfigSupported({
            codec: "opus",
            sampleRate: SAMPLE_RATE,
            numberOfChannels: 1,
        });
        return supported === true;
    } catch (error) {
        console.warn("Audio capture: AudioEncoder.isConfigSupported failed", error);
        return false;
    }
}

/**
 * Time spent encoding each second of heard audio. The two encoders do not measure the same thing:
 * - WebCodecs: the `encode()` call on the main thread, which hands the work to a thread of its own: what the page pays.
 * - WASM: the whole libopus encoding, in its worker.
 * Medians and 95th percentiles go in End.
 */
export class EncodeTimes {
    private readonly perSecond: number[] = [];
    private currentMs = 0;
    private currentSamples = 0;

    public add(ms: number, samples: number): void {
        this.currentMs += ms;
        this.currentSamples += samples;
        if (this.currentSamples >= SAMPLE_RATE) {
            this.perSecond.push((this.currentMs * SAMPLE_RATE) / this.currentSamples);
            this.currentMs = 0;
            this.currentSamples = 0;
        }
    }

    public percentiles(): { encodeMsPerSecondP50: number; encodeMsPerSecondP95: number } {
        const sorted = [...this.perSecond].sort((a, b) => a - b);
        const at = (p: number) => sorted[Math.min(sorted.length - 1, Math.floor(p * sorted.length))] ?? 0;
        return { encodeMsPerSecondP50: at(0.5), encodeMsPerSecondP95: at(0.95) };
    }
}
