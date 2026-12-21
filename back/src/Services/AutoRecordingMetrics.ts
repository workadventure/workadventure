import { Counter } from "prom-client";

/**
 * How many of the members the automatic recording asks to capture really do. The gateway only sees the browsers that
 * connect: a refused microphone, a browser without an Opus encoder or a blocked WebSocket never reaches it, and only
 * the back knows who should have been recorded. Exposed by PrometheusController with the rest of the registry.
 */
export const autoRecordingMetrics = {
    captureExpected: new Counter({
        name: "auto_recording_capture_expected_total",
        help: "Captures the back asked of a member's browser (AudioCaptureStartMessage, not counting token renewals)",
        labelNames: ["mode"] as const,
    }),
    captureStarted: new Counter({
        name: "auto_recording_capture_started_total",
        help: 'Browsers that answered a capture request, by encoder; "none" when the browser cannot capture',
        labelNames: ["encoder"] as const,
    }),
    captureFailed: new Counter({
        name: "auto_recording_capture_failed_total",
        help: "Captures a browser reported it could not make, or lost, by reason",
        labelNames: ["reason"] as const,
    }),
    manifestsWritten: new Counter({
        name: "auto_recording_manifests_written_total",
        help: "Meeting manifests written, by who recorded the meeting's files (egress or browser)",
        labelNames: ["mode"] as const,
    }),
};

/** The reasons a front may give: anything else is counted as "other", so the label set stays bounded. */
export const CAPTURE_FAILURE_REASONS = new Set([
    "permission_denied",
    "no_encoder",
    "gateway_unreachable",
    "token",
    "other",
]);
const ENCODERS = new Set(["webcodecs", "wasm", "none"]);

export const encoderLabel = (encoder: string): string => (ENCODERS.has(encoder) ? encoder : "unknown");
export const failureLabel = (reason: string): string => (CAPTURE_FAILURE_REASONS.has(reason) ? reason : "other");
