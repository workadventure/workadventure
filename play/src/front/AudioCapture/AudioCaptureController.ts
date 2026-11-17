import type { Subscription } from "rxjs";
import { derived, get } from "svelte/store";
import type { SpaceInterface } from "../Space/SpaceInterface";
import { localStreamStoreForPublishing } from "../Stores/MediaStore";
import { deriveSwitchStore } from "../Stores/InterruptorStore";
import { effectiveNoiseSuppressionProviderStore, noiseSuppressionEnabledStore } from "../Stores/NoiseSuppressionStore";
import { AudioCaptureSession } from "./AudioCaptureSession";

/**
 * Captures our microphone for the automatic recording when the back asks for it (audioCaptureStartMessage), in LiveKit
 * and in P2P alike. What is captured is what the space publishes: nothing while we are not on air.
 */
export class AudioCaptureController {
    private session: { trackId: string; capture: AudioCaptureSession } | undefined;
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
        this.session?.capture.stop().catch((error: unknown) => console.error("Audio capture: stop", error));
    }

    private async start({ gatewayUrl, trackId, token }: { gatewayUrl: string; trackId: string; token: string }) {
        if (this.session?.trackId === trackId) {
            this.session.capture.setToken(token); // The answer to our token request after a cut.
            return;
        }
        if (!(await AudioCaptureSession.isSupported())) {
            // ponytail: no WebCodecs Opus (Safari < 26, old Firefox) = not recorded; a WASM encoder goes behind this check.
            console.warn("Audio capture: this browser cannot encode Opus, the meeting is recorded without us");
            return;
        }
        await this.session?.capture.stop();
        const capture = new AudioCaptureSession({
            gatewayUrl,
            trackId,
            token,
            microphone: this.microphone,
            requestToken: () =>
                this.space.emitBackEvent({
                    event: { $case: "audioCaptureTokenRequestMessage", audioCaptureTokenRequestMessage: { trackId } },
                }),
            onStopped: (reason) => {
                if (reason !== "ENDED" && reason !== "ended") {
                    console.warn(`Audio capture of ${trackId} stopped: ${reason}`);
                }
                if (this.session?.capture === capture) {
                    this.session = undefined;
                }
            },
        });
        this.session = { trackId, capture };
        await capture.start();
        this.space.emitBackEvent({
            event: {
                $case: "audioCaptureStartedMessage",
                audioCaptureStartedMessage: {
                    trackId,
                    language: navigator.language,
                    noiseSuppression: get(noiseSuppressionEnabledStore)
                        ? get(effectiveNoiseSuppressionProviderStore)
                        : "none",
                },
            },
        });
    }
}
