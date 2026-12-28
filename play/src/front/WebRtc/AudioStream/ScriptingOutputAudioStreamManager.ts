import type { SpaceInterface } from "../../Space/SpaceInterface";
import { OutputPCMStreamer } from "./OutputPCMStreamer";

export class ScriptingOutputAudioStreamManager {
    private current?: { streamer: OutputPCMStreamer; ready: Promise<void> };

    constructor(private readonly space: SpaceInterface) {}

    public async startStream(sampleRate: number): Promise<void> {
        if (this.current) {
            throw new Error("A stream is already running");
        }
        const streamer = new OutputPCMStreamer(sampleRate);
        const current = { streamer, ready: streamer.initWorklet() };
        this.current = current;
        try {
            await current.ready;
            if (this.current !== current) {
                throw new Error("Audio stream closed during initialization");
            }
            this.space.spacePeerManager.dispatchStream(streamer.getMediaStream());
        } catch (error) {
            if (this.current === current) {
                this.current = undefined;
            }
            streamer.close();
            throw error;
        }
    }

    public async appendPCMData(float32Array: Float32Array): Promise<void> {
        const streamer = await this.activeStream();
        await streamer.appendPCMData(float32Array);
    }

    private async activeStream(): Promise<OutputPCMStreamer> {
        const current = this.current;
        if (!current) {
            throw new Error("No audio stream is running");
        }
        await current.ready;
        if (this.current !== current) {
            throw new Error("Audio stream was closed");
        }
        return current.streamer;
    }

    public stopStream(): void {
        this.close();
    }

    public async resetAudioBuffer(): Promise<void> {
        const streamer = await this.activeStream();
        streamer.resetAudioBuffer();
    }

    public close(): void {
        if (this.current) {
            this.space.spacePeerManager.stopStream(this.current.streamer.getMediaStream());
            this.current.streamer.close();
            this.current = undefined;
        }
    }
}
