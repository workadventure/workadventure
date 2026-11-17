import type { Readable, Unsubscriber } from "svelte/store";
import captureWorkletUrl from "./CaptureWorkletProcessor.ts?worker&url";
import { AudioCaptureUplink } from "./AudioCaptureUplink";

const SAMPLE_RATE = 48000;
const PACKET_SAMPLES = 960;
const PACKETS_PER_BATCH = 5;
/** libopus' lookahead at 48 kHz, when the encoder does not give its OpusHead. */
const DEFAULT_PRE_SKIP = 312;

type WorkletBatch = { firstSampleIndex: number; pcm: Float32Array<ArrayBuffer> };

/**
 * Captures the local microphone for the audio gateway, in a context of its own so its sample counter is the track's
 * timeline: it keeps counting whatever happens to the microphone (muted, changed, gone), and the gaps are silence.
 */
export class AudioCaptureSession {
    private readonly context = new AudioContext({ sampleRate: SAMPLE_RATE });
    private worklet: AudioWorkletNode | undefined;
    private source: MediaStreamAudioSourceNode | undefined;
    private streamUnsubscriber: Unsubscriber | undefined;
    private readonly encoder: AudioEncoder;
    private uplink: AudioCaptureUplink | undefined;
    private pendingToken: string | undefined;
    private packets: Uint8Array[] = [];
    private packetsFirstSampleIndex = 0;
    private stopping = false;
    private closed = false;

    constructor(
        private readonly options: {
            gatewayUrl: string;
            trackId: string;
            token: string;
            microphone: Readable<MediaStream | undefined>;
            requestToken: () => void;
            onStopped: (reason: string) => void;
        },
    ) {
        this.pendingToken = options.token;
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

    public static async isSupported(): Promise<boolean> {
        if (typeof AudioEncoder === "undefined") {
            return false;
        }
        const { supported } = await AudioEncoder.isConfigSupported({
            codec: "opus",
            sampleRate: SAMPLE_RATE,
            numberOfChannels: 1,
        });
        return supported === true;
    }

    public async start(): Promise<void> {
        await this.context.audioWorklet.addModule(captureWorkletUrl);
        if (this.stopping) {
            return;
        }
        this.worklet = new AudioWorkletNode(this.context, "audio-capture-worklet-processor", {
            numberOfInputs: 1,
            numberOfOutputs: 1,
            channelCount: 1,
            channelCountMode: "explicit",
        });
        this.worklet.port.onmessage = (event: MessageEvent<WorkletBatch>) => this.encode(event.data);
        // A worklet only runs when connected to the destination: through a muted gain, so nothing is heard.
        const mute = this.context.createGain();
        mute.gain.value = 0;
        this.worklet.connect(mute).connect(this.context.destination);
        this.streamUnsubscriber = this.options.microphone.subscribe((stream) => this.plug(stream));
        await this.context.resume();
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
        try {
            await this.encoder.flush();
        } catch {
            // Already closed by an error: nothing more to send.
        }
        this.sendPackets();
        if (this.uplink) {
            this.uplink.end();
        } else {
            this.close("ended");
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

    private encode({ firstSampleIndex, pcm }: WorkletBatch): void {
        if (this.encoder.state !== "configured") {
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
        this.encoder.encode(data);
        data.close();
    }

    private handlePacket(chunk: EncodedAudioChunk, metadata: EncodedAudioChunkMetadata | undefined): void {
        if (!this.uplink) {
            this.uplink = this.createUplink(preSkipOf(metadata));
        }
        const bytes = new Uint8Array(chunk.byteLength);
        chunk.copyTo(bytes);
        if (this.packets.length === 0) {
            this.packetsFirstSampleIndex = Math.round((chunk.timestamp * SAMPLE_RATE) / 1e6);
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
            requestToken: this.options.requestToken,
            clockNow: () => {
                const { contextTime, performanceTime } = this.context.getOutputTimestamp();
                return {
                    perfNowMs: performanceTime ?? performance.now(),
                    sampleIndex: Math.round((contextTime ?? this.context.currentTime) * SAMPLE_RATE),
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
        this.streamUnsubscriber?.();
        this.streamUnsubscriber = undefined;
        this.unplug();
        this.worklet?.disconnect();
        if (this.encoder.state !== "closed") {
            this.encoder.close();
        }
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
