import { Counter, Histogram } from "prom-client";

export const batches = new Counter({
    name: "audio_gateway_batches_total",
    help: "Batches made durable",
});
export const samples = new Counter({
    name: "audio_gateway_samples_total",
    help: "Samples of the batches made durable, by kind: audio (Opus packets) or silence (muted, or no speech)",
    labelNames: ["kind"],
});
export const ackLatency = new Histogram({
    name: "audio_gateway_ack_latency_seconds",
    help: "Batch received to its ack sent",
    buckets: [0.0005, 0.001, 0.002, 0.005, 0.01, 0.02, 0.05, 0.1, 0.25, 0.5, 1],
});
export const rejections = new Counter({
    name: "audio_gateway_rejections_total",
    help: "Stop messages sent, plus upgrades refused with 503 (reason=overloaded)",
    labelNames: ["reason"],
});
export const sinkErrors = new Counter({
    name: "audio_gateway_sink_errors_total",
    help: "Redis writes that failed, by call (hello, append, sync, end, touch); the socket is closed and the client resends",
    labelNames: ["op"],
});
export const tracksOpened = new Counter({
    name: "audio_gateway_tracks_opened_total",
    help: "Hellos accepted, by how the browser encodes",
    labelNames: ["encoder"],
});
