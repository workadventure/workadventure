import type { Subscription } from "rxjs";
import { derived, get } from "svelte/store";
import type { SpaceInterface } from "../Space/SpaceInterface";
import { localStreamStoreForPublishing } from "../Stores/MediaStore";
import { deriveSwitchStore } from "../Stores/InterruptorStore";
import { effectiveNoiseSuppressionProviderStore, noiseSuppressionEnabledStore } from "../Stores/NoiseSuppressionStore";
import { AudioCaptureSession, type CaptureEncoder } from "./AudioCaptureSession";

/** The page's one capture: one AudioContext and one microphone stream for the whole page. */
let active: AudioCaptureSession | undefined;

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
        const encoder = await AudioCaptureSession.chooseEncoder();
        if (encoder === "none") {
            // No WebCodecs Opus (old Safari, old Firefox): the WASM fallback comes in its own PR. The back lists us
            // in the manifest with encoder "none".
            console.warn("Audio capture: this browser cannot encode Opus, the meeting is recorded without us");
            this.started(trackId, encoder);
            return;
        }
        // One capture per page: a capture asked by another space takes the place of ours.
        const previous = [active, this.session?.capture];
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
                if (active === capture) {
                    active = undefined;
                }
            },
        });
        this.session = { trackId, capture };
        active = capture;
        await Promise.all(previous.map((session) => session?.stop() ?? Promise.resolve()));
        await capture.start();
        this.started(trackId, encoder);
    }

    private started(trackId: string, encoder: CaptureEncoder): void {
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
                },
            },
        });
    }
}
