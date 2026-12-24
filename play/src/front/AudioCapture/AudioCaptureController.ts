import type { Subscription } from "rxjs";
import { derived, get } from "svelte/store";
import type { SpaceInterface } from "../Space/SpaceInterface";
import { localStreamStoreForPublishing } from "../Stores/MediaStore";
import { deriveSwitchStore } from "../Stores/InterruptorStore";
import { effectiveNoiseSuppressionProviderStore, noiseSuppressionEnabledStore } from "../Stores/NoiseSuppressionStore";
import { AudioCaptureSession, type CaptureEncoder } from "./AudioCaptureSession";

/**
 * Captures our microphone for the automatic recording when the back asks for it (audioCaptureStartMessage), in LiveKit
 * and in P2P alike. What is captured is what the space publishes: silence while we are not on air in it.
 *
 * One capture per space: in two recorded spaces at once, each has its track, and the one we do not speak in only sends
 * silence batches. Speaking in both sends the microphone twice, once per meeting.
 */
export class AudioCaptureController {
    private session: { trackId: string; capture: AudioCaptureSession } | undefined;
    /** The capture the back wants now, known before `session` is: a Stop may come while `start` is still waiting. */
    private wantedTrackId: string | undefined;
    private readonly subscriptions: Subscription[];
    private readonly microphone = derived(
        deriveSwitchStore(localStreamStoreForPublishing, this.space.isStreamingAudioStore),
        (value) => (value?.type === "success" ? value.stream : undefined),
    );

    constructor(private readonly space: SpaceInterface) {
        this.subscriptions = [
            space.observePrivateEvent("audioCaptureStartMessage").subscribe(({ audioCaptureStartMessage }) => {
                this.start(audioCaptureStartMessage).catch((error: unknown) =>
                    console.error("Audio capture: could not start", error),
                );
            }),
            space.observePrivateEvent("audioCaptureStopMessage").subscribe(({ audioCaptureStopMessage }) => {
                if (this.wantedTrackId === audioCaptureStopMessage.trackId) {
                    this.wantedTrackId = undefined;
                }
                if (this.session?.trackId === audioCaptureStopMessage.trackId) {
                    this.session.capture.stop().catch((error: unknown) => console.error("Audio capture: stop", error));
                }
            }),
        ];
    }

    public destroy(): void {
        for (const subscription of this.subscriptions) {
            subscription.unsubscribe();
        }
        this.wantedTrackId = undefined;
        this.session?.capture.stop().catch((error: unknown) => console.error("Audio capture: stop", error));
    }

    private async start({
        gatewayUrl,
        trackId,
        token,
        vad,
    }: {
        gatewayUrl: string;
        trackId: string;
        token: string;
        vad: boolean;
    }) {
        if (this.wantedTrackId === trackId) {
            this.session?.capture.setToken(token); // The answer to our token request after a cut.
            return;
        }
        // After every await below: a Stop, `destroy()` or another Start may have come meanwhile.
        this.wantedTrackId = trackId;
        await this.session?.capture.stop();
        const encoder = await AudioCaptureSession.chooseEncoder();
        if (this.wantedTrackId !== trackId) {
            return;
        }
        if (encoder === "none") {
            // Neither a WebCodecs Opus encoder nor libopus in WASM: the back lists us in the manifest with encoder
            // "none".
            console.warn("Audio capture: this browser cannot encode Opus, the meeting is recorded without us");
            this.started(trackId, "none", "no_encoder");
            return;
        }
        const denied = await microphoneDenied();
        if (this.wantedTrackId !== trackId) {
            return;
        }
        if (denied) {
            this.started(trackId, "none", "permission_denied");
            return;
        }
        const capture = new AudioCaptureSession({
            gatewayUrl,
            trackId,
            token,
            encoder,
            vad,
            microphone: this.microphone,
            requestToken: () =>
                this.space.emitBackEvent({
                    event: { $case: "audioCaptureTokenRequestMessage", audioCaptureTokenRequestMessage: { trackId } },
                }),
            onUnreachable: () => this.started(trackId, encoder, "gateway_unreachable"),
            onStopped: (reason) => {
                if (reason !== "ENDED") {
                    console.warn(`Audio capture of ${trackId} stopped: ${reason}`);
                }
                const failure = failureOf(reason);
                if (failure) {
                    this.started(trackId, encoder, failure);
                }
                if (this.session?.capture === capture) {
                    this.session = undefined;
                }
            },
        });
        this.session = { trackId, capture };
        try {
            await capture.start();
        } catch (error) {
            if (this.wantedTrackId !== trackId) {
                return; // Stopped while starting: its AudioContext was closed under it.
            }
            console.error("Audio capture: could not start", error);
            this.started(trackId, encoder, "other");
            await capture.stop();
            return;
        }
        if (this.wantedTrackId === trackId) {
            this.started(trackId, encoder);
        }
    }

    /** Tells the back the capture runs, or why it cannot (`failure`): the back counts both, see AutoRecordingMetrics. */
    private started(trackId: string, encoder: CaptureEncoder, failure = ""): void {
        this.space.emitBackEvent({
            event: {
                $case: "audioCaptureStartedMessage",
                audioCaptureStartedMessage: {
                    trackId,
                    language: navigator.language,
                    noiseSuppression: get(noiseSuppressionEnabledStore)
                        ? get(effectiveNoiseSuppressionProviderStore)
                        : "none",
                    encoder,
                    browser: "", // The pusher fills it from the User-Agent.
                    failure,
                },
            },
        });
    }
}

/** Why a running capture stopped, as the back counts it; "" when it ended as asked or another capture took over. */
export function failureOf(stopReason: string): string {
    switch (stopReason) {
        case "ENDED":
        case "REPLACED":
            return "";
        case "encoder-error":
            return "no_encoder";
        case "TOKEN_INVALID":
            return "token";
        case "end-timeout":
            return "gateway_unreachable";
        default:
            return "other";
    }
}

async function microphoneDenied(): Promise<boolean> {
    try {
        return (await navigator.permissions?.query({ name: "microphone" }))?.state === "denied";
    } catch {
        return false; // Firefox and Safari may not know the "microphone" permission: try anyway.
    }
}
