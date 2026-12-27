import { describe, expect, it } from "vitest";
import { CommunicationType } from "../src/Model/Types/CommunicationTypes";
import { TransitionPolicy } from "../src/Model/Policies/TransitionPolicy";
import type { LivekitAvailabilityChecker } from "../src/Model/Interfaces/ITransitionPolicy";
import type { IRecordingManager } from "../src/Model/RecordingManager";
import type { ITranscriptionManager } from "../src/Model/TranscriptionManager";

describe("TransitionPolicy", () => {
    // Real implementation of LivekitAvailabilityChecker (no mock)
    const createLivekitChecker = (available: boolean): LivekitAvailabilityChecker => ({
        isAvailable: () => available,
    });

    // Mock recording manager that is not recording by default
    const createRecordingManager = (isRecording = false): IRecordingManager => ({
        getRecordingState: () => ({
            isRecording,
            recorder: null,
            status: isRecording ? "recording" : "idle",
        }),
        startRecording: () => Promise.resolve(),
        stopRecording: () => Promise.resolve(null),
        stopRecordingByServer: () => Promise.resolve(null),
        stopRecordingIfRecorderMatches: () => Promise.resolve(null),
        getRecordingSessionIds: () => [],
        confirmRecordingStartedByWebhook: () => false,
        finishRecordingByWebhook: () => ({
            processed: false,
            recorder: null,
            unexpected: false,
            hasActiveSessions: false,
        }),
        handleAddUser: () => {},
        isRecording,
        destroy: () => {},
    });

    const createTranscriptionManager = (isTranscribing = false): Pick<ITranscriptionManager, "isTranscribing"> => ({
        isTranscribing,
    });

    const MAX_USERS_FOR_WEBRTC = 4;

    describe("shouldTransition", () => {
        describe("from WebRTC state", () => {
            it("should return true when user count exceeds threshold and LiveKit is available", () => {
                const policy = new TransitionPolicy(
                    MAX_USERS_FOR_WEBRTC,
                    createLivekitChecker(true),
                    createRecordingManager(),
                );

                expect(policy.shouldTransition(CommunicationType.WEBRTC, 5)).toBe(true);
                expect(policy.shouldTransition(CommunicationType.WEBRTC, 10)).toBe(true);
                expect(policy.shouldTransition(CommunicationType.WEBRTC, 100)).toBe(true);
            });

            it("should return false when user count is at or below threshold", () => {
                const policy = new TransitionPolicy(
                    MAX_USERS_FOR_WEBRTC,
                    createLivekitChecker(true),
                    createRecordingManager(),
                );

                expect(policy.shouldTransition(CommunicationType.WEBRTC, 4)).toBe(false);
                expect(policy.shouldTransition(CommunicationType.WEBRTC, 3)).toBe(false);
                expect(policy.shouldTransition(CommunicationType.WEBRTC, 1)).toBe(false);
                expect(policy.shouldTransition(CommunicationType.WEBRTC, 0)).toBe(false);
            });

            it("should return false when user count exceeds threshold but LiveKit is unavailable", () => {
                const policy = new TransitionPolicy(
                    MAX_USERS_FOR_WEBRTC,
                    createLivekitChecker(false),
                    createRecordingManager(),
                );

                expect(policy.shouldTransition(CommunicationType.WEBRTC, 5)).toBe(false);
                expect(policy.shouldTransition(CommunicationType.WEBRTC, 10)).toBe(false);
            });

            it("should return false when user count equals threshold regardless of LiveKit availability", () => {
                const policyWithLivekit = new TransitionPolicy(
                    MAX_USERS_FOR_WEBRTC,
                    createLivekitChecker(true),
                    createRecordingManager(),
                );
                const policyWithoutLivekit = new TransitionPolicy(
                    MAX_USERS_FOR_WEBRTC,
                    createLivekitChecker(false),
                    createRecordingManager(),
                );

                expect(policyWithLivekit.shouldTransition(CommunicationType.WEBRTC, 4)).toBe(false);
                expect(policyWithoutLivekit.shouldTransition(CommunicationType.WEBRTC, 4)).toBe(false);
            });
        });

        describe("from LiveKit state", () => {
            it("should return true when user count drops to or below threshold", () => {
                const policy = new TransitionPolicy(
                    MAX_USERS_FOR_WEBRTC,
                    createLivekitChecker(true),
                    createRecordingManager(),
                );

                expect(policy.shouldTransition(CommunicationType.LIVEKIT, 4)).toBe(true);
                expect(policy.shouldTransition(CommunicationType.LIVEKIT, 3)).toBe(true);
                expect(policy.shouldTransition(CommunicationType.LIVEKIT, 1)).toBe(true);
                expect(policy.shouldTransition(CommunicationType.LIVEKIT, 0)).toBe(true);
            });

            it("should return false when user count exceeds threshold", () => {
                const policy = new TransitionPolicy(
                    MAX_USERS_FOR_WEBRTC,
                    createLivekitChecker(true),
                    createRecordingManager(),
                );

                expect(policy.shouldTransition(CommunicationType.LIVEKIT, 5)).toBe(false);
                expect(policy.shouldTransition(CommunicationType.LIVEKIT, 10)).toBe(false);
            });

            it("should return true regardless of LiveKit availability when transitioning back to WebRTC", () => {
                const policyWithLivekit = new TransitionPolicy(
                    MAX_USERS_FOR_WEBRTC,
                    createLivekitChecker(true),
                    createRecordingManager(),
                );
                const policyWithoutLivekit = new TransitionPolicy(
                    MAX_USERS_FOR_WEBRTC,
                    createLivekitChecker(false),
                    createRecordingManager(),
                );

                expect(policyWithLivekit.shouldTransition(CommunicationType.LIVEKIT, 4)).toBe(true);
                expect(policyWithoutLivekit.shouldTransition(CommunicationType.LIVEKIT, 4)).toBe(true);
            });

            it("should return false when recording is not active but transcription is active", () => {
                const policy = new TransitionPolicy(
                    MAX_USERS_FOR_WEBRTC,
                    createLivekitChecker(true),
                    createRecordingManager(false),
                    true,
                    undefined,
                    {},
                    createTranscriptionManager(true),
                );

                expect(policy.shouldTransition(CommunicationType.LIVEKIT, 4)).toBe(false);
                expect(policy.shouldTransition(CommunicationType.LIVEKIT, 0)).toBe(false);
            });
        });

        describe("from NONE state (VoidState)", () => {
            it("should return false regardless of user count when in NONE state", () => {
                const policy = new TransitionPolicy(
                    MAX_USERS_FOR_WEBRTC,
                    createLivekitChecker(true),
                    createRecordingManager(),
                );

                expect(policy.shouldTransition(CommunicationType.NONE, 0)).toBe(false);
                expect(policy.shouldTransition(CommunicationType.NONE, 4)).toBe(false);
                expect(policy.shouldTransition(CommunicationType.NONE, 5)).toBe(false);
                expect(policy.shouldTransition(CommunicationType.NONE, 100)).toBe(false);
            });
        });

        describe("with custom thresholds", () => {
            it("should respect custom threshold value when threshold is 10", () => {
                const policy = new TransitionPolicy(10, createLivekitChecker(true), createRecordingManager());

                expect(policy.shouldTransition(CommunicationType.WEBRTC, 10)).toBe(false);
                expect(policy.shouldTransition(CommunicationType.WEBRTC, 11)).toBe(true);
                expect(policy.shouldTransition(CommunicationType.LIVEKIT, 10)).toBe(true);
                expect(policy.shouldTransition(CommunicationType.LIVEKIT, 11)).toBe(false);
            });

            it("should work correctly when threshold is 1", () => {
                const policy = new TransitionPolicy(1, createLivekitChecker(true), createRecordingManager());

                expect(policy.shouldTransition(CommunicationType.WEBRTC, 1)).toBe(false);
                expect(policy.shouldTransition(CommunicationType.WEBRTC, 2)).toBe(true);
                expect(policy.shouldTransition(CommunicationType.LIVEKIT, 1)).toBe(true);
                expect(policy.shouldTransition(CommunicationType.LIVEKIT, 2)).toBe(false);
            });

            it("should work correctly when threshold is 0", () => {
                const policy = new TransitionPolicy(0, createLivekitChecker(true), createRecordingManager());

                expect(policy.shouldTransition(CommunicationType.WEBRTC, 0)).toBe(false);
                expect(policy.shouldTransition(CommunicationType.WEBRTC, 1)).toBe(true);
                expect(policy.shouldTransition(CommunicationType.LIVEKIT, 0)).toBe(true);
                expect(policy.shouldTransition(CommunicationType.LIVEKIT, 1)).toBe(false);
            });
        });
    });

    describe("getNextStateType", () => {
        it("should return LIVEKIT when current state is WEBRTC", () => {
            const policy = new TransitionPolicy(
                MAX_USERS_FOR_WEBRTC,
                createLivekitChecker(true),
                createRecordingManager(),
            );

            expect(policy.getNextStateType(CommunicationType.WEBRTC, 5)).toBe(CommunicationType.LIVEKIT);
            expect(policy.getNextStateType(CommunicationType.WEBRTC, 4)).toBe(CommunicationType.LIVEKIT);
            expect(policy.getNextStateType(CommunicationType.WEBRTC, 100)).toBe(CommunicationType.LIVEKIT);
        });

        it("should return WEBRTC when current state is LIVEKIT", () => {
            const policy = new TransitionPolicy(
                MAX_USERS_FOR_WEBRTC,
                createLivekitChecker(true),
                createRecordingManager(),
            );

            expect(policy.getNextStateType(CommunicationType.LIVEKIT, 4)).toBe(CommunicationType.WEBRTC);
            expect(policy.getNextStateType(CommunicationType.LIVEKIT, 5)).toBe(CommunicationType.WEBRTC);
            expect(policy.getNextStateType(CommunicationType.LIVEKIT, 0)).toBe(CommunicationType.WEBRTC);
        });

        it("should return null when current state is NONE", () => {
            const policy = new TransitionPolicy(
                MAX_USERS_FOR_WEBRTC,
                createLivekitChecker(true),
                createRecordingManager(),
            );

            expect(policy.getNextStateType(CommunicationType.NONE, 0)).toBe(null);
            expect(policy.getNextStateType(CommunicationType.NONE, 5)).toBe(null);
            expect(policy.getNextStateType(CommunicationType.NONE, 100)).toBe(null);
        });

        it("should return same result regardless of LiveKit availability", () => {
            const policyWithLivekit = new TransitionPolicy(
                MAX_USERS_FOR_WEBRTC,
                createLivekitChecker(true),
                createRecordingManager(),
            );
            const policyWithoutLivekit = new TransitionPolicy(
                MAX_USERS_FOR_WEBRTC,
                createLivekitChecker(false),
                createRecordingManager(),
            );

            expect(policyWithLivekit.getNextStateType(CommunicationType.WEBRTC, 5)).toBe(CommunicationType.LIVEKIT);
            expect(policyWithoutLivekit.getNextStateType(CommunicationType.WEBRTC, 5)).toBe(CommunicationType.LIVEKIT);
        });
    });

    describe("pure function behavior", () => {
        it("should return same result for same inputs when called multiple times (deterministic)", () => {
            const policy = new TransitionPolicy(
                MAX_USERS_FOR_WEBRTC,
                createLivekitChecker(true),
                createRecordingManager(),
            );

            const result1 = policy.shouldTransition(CommunicationType.WEBRTC, 5);
            const result2 = policy.shouldTransition(CommunicationType.WEBRTC, 5);
            const result3 = policy.shouldTransition(CommunicationType.WEBRTC, 5);

            expect(result1).toBe(result2);
            expect(result2).toBe(result3);
        });

        it("should not modify checker state when called multiple times", () => {
            const checker = createLivekitChecker(true);
            const policy = new TransitionPolicy(MAX_USERS_FOR_WEBRTC, checker, createRecordingManager());

            policy.shouldTransition(CommunicationType.WEBRTC, 5);
            policy.shouldTransition(CommunicationType.LIVEKIT, 3);
            policy.getNextStateType(CommunicationType.WEBRTC, 5);

            expect(checker.isAvailable()).toBe(true);
        });
    });

    describe("cpuLimited users", () => {
        const policy = new TransitionPolicy(MAX_USERS_FOR_WEBRTC, createLivekitChecker(true), createRecordingManager());

        it("moves a bubble of more than two to LiveKit below the threshold when a user is CPU-limited", () => {
            expect(policy.shouldTransition(CommunicationType.WEBRTC, 3, 1)).toBe(true);
            expect(policy.shouldTransition(CommunicationType.WEBRTC, 4, 2)).toBe(true);
            // A pair gives one encoder each: LiveKit saves nothing
            expect(policy.shouldTransition(CommunicationType.WEBRTC, 2, 1)).toBe(false);
            expect(policy.shouldTransition(CommunicationType.WEBRTC, 3, 0)).toBe(false);
        });

        it("needs LiveKit to be available", () => {
            const noLivekit = new TransitionPolicy(
                MAX_USERS_FOR_WEBRTC,
                createLivekitChecker(false),
                createRecordingManager(),
            );

            expect(noLivekit.shouldTransition(CommunicationType.WEBRTC, 3, 1)).toBe(false);
        });

        it("stays on LiveKit while a CPU-limited user is present, whatever the count", () => {
            expect(policy.shouldTransition(CommunicationType.LIVEKIT, 3, 1)).toBe(false);
            // Even a pair: only the flagged user leaving brings the bubble back, so a third member coming and going
            // never bounces it
            expect(policy.shouldTransition(CommunicationType.LIVEKIT, 2, 1)).toBe(false);
            expect(policy.shouldTransition(CommunicationType.LIVEKIT, 2, 0)).toBe(true);
        });

        it("ignores the flag when the switch is disabled", () => {
            const disabled = new TransitionPolicy(
                MAX_USERS_FOR_WEBRTC,
                createLivekitChecker(true),
                createRecordingManager(),
                false,
            );

            expect(disabled.shouldTransition(CommunicationType.WEBRTC, 3, 1)).toBe(false);
            expect(disabled.shouldTransition(CommunicationType.LIVEKIT, 2, 1)).toBe(true);
            // The user count threshold still applies
            expect(disabled.shouldTransition(CommunicationType.WEBRTC, 5, 1)).toBe(true);
        });
    });

    describe("edge cases", () => {
        it("should handle negative user count when in WEBRTC state", () => {
            const policy = new TransitionPolicy(
                MAX_USERS_FOR_WEBRTC,
                createLivekitChecker(true),
                createRecordingManager(),
            );

            expect(policy.shouldTransition(CommunicationType.WEBRTC, -1)).toBe(false);
        });

        it("should handle negative user count when in LIVEKIT state", () => {
            const policy = new TransitionPolicy(
                MAX_USERS_FOR_WEBRTC,
                createLivekitChecker(true),
                createRecordingManager(),
            );

            expect(policy.shouldTransition(CommunicationType.LIVEKIT, -1)).toBe(true);
        });

        it("should handle very large user counts when in WEBRTC state", () => {
            const policy = new TransitionPolicy(
                MAX_USERS_FOR_WEBRTC,
                createLivekitChecker(true),
                createRecordingManager(),
            );

            expect(policy.shouldTransition(CommunicationType.WEBRTC, Number.MAX_SAFE_INTEGER)).toBe(true);
        });

        it("should handle very large user counts when in LIVEKIT state", () => {
            const policy = new TransitionPolicy(
                MAX_USERS_FOR_WEBRTC,
                createLivekitChecker(true),
                createRecordingManager(),
            );

            expect(policy.shouldTransition(CommunicationType.LIVEKIT, Number.MAX_SAFE_INTEGER)).toBe(false);
        });
    });

    describe("auto recording", () => {
        const recorded = (livekitAvailable = true) =>
            new TransitionPolicy(
                MAX_USERS_FOR_WEBRTC,
                createLivekitChecker(livekitAvailable),
                createRecordingManager(),
                true,
                { isEnabled: true },
            );

        it("moves a recorded space to LiveKit with its first user", () => {
            expect(recorded().shouldTransition(CommunicationType.WEBRTC, 1)).toBe(true);
        });

        it("leaves an empty recorded space where it is", () => {
            expect(recorded().shouldTransition(CommunicationType.WEBRTC, 0)).toBe(false);
        });

        it("never brings a recorded space back to WebRTC", () => {
            expect(recorded().shouldTransition(CommunicationType.LIVEKIT, 1)).toBe(false);
        });

        it("leaves a recorded space on WebRTC when LiveKit is not available", () => {
            expect(recorded(false).shouldTransition(CommunicationType.WEBRTC, 2)).toBe(false);
        });
    });

    describe("world threshold", () => {
        const withWorld = (world: { maxUsersForWebRTC?: number }) =>
            new TransitionPolicy(
                MAX_USERS_FOR_WEBRTC,
                createLivekitChecker(true),
                createRecordingManager(),
                true,
                { isEnabled: false },
                world,
            );

        it("moves a pair to LiveKit and keeps it there when the world's threshold is 1", () => {
            const policy = withWorld({ maxUsersForWebRTC: 1 });
            expect(policy.shouldTransition(CommunicationType.WEBRTC, 1)).toBe(false);
            expect(policy.shouldTransition(CommunicationType.WEBRTC, 2)).toBe(true);
            expect(policy.shouldTransition(CommunicationType.LIVEKIT, 2)).toBe(false);
            expect(policy.shouldTransition(CommunicationType.LIVEKIT, 1)).toBe(true);
        });

        it("uses the environment's threshold when the world has none", () => {
            const policy = withWorld({});
            expect(policy.shouldTransition(CommunicationType.WEBRTC, 4)).toBe(false);
            expect(policy.shouldTransition(CommunicationType.WEBRTC, 5)).toBe(true);
        });

        it("reads the world's threshold at each decision, as it arrives after the space was created", () => {
            const world: { maxUsersForWebRTC?: number } = {};
            const policy = withWorld(world);
            expect(policy.shouldTransition(CommunicationType.WEBRTC, 2)).toBe(false);
            world.maxUsersForWebRTC = 1;
            expect(policy.shouldTransition(CommunicationType.WEBRTC, 2)).toBe(true);
        });
    });
});
