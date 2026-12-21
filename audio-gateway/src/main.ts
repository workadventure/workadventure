// audio-gateway: browsers' WebSockets in, Redis Streams out.
import { readFileSync } from "node:fs";
import { Redis } from "ioredis";
import { Counter, Gauge, Histogram } from "prom-client";
import uWS from "uWebSockets.js";
import { Stop_Reason } from "@workadventure/messages/src/ts-proto-generated/audio_ingest";
import { log, parseEnv, serveMetrics } from "@workadventure/audio-capture-shared";
import { GatewayEnv } from "./env";
import { loadPublicKey, verifyToken } from "./jwt";
import { RedisSink } from "./redisSink";
import { MAX_MESSAGE_BYTES, Session } from "./session";

const connections = new Gauge({
    name: "audio_gateway_connections",
    help: "Open WebSocket connections",
});
const batches = new Counter({
    name: "audio_gateway_batches_total",
    help: "Batches made durable",
});
const ackLatency = new Histogram({
    name: "audio_gateway_ack_latency_seconds",
    help: "Batch received to its ack sent",
    buckets: [0.0005, 0.001, 0.002, 0.005, 0.01, 0.02, 0.05, 0.1, 0.25, 0.5, 1],
});
const rejections = new Counter({
    name: "audio_gateway_rejections_total",
    help: "Stop messages sent, plus upgrades refused with 503 (reason=overloaded)",
    labelNames: ["reason"],
});
const sinkErrors = new Counter({
    name: "audio_gateway_sink_errors_total",
    help: "Redis writes that failed, by call (hello, append, sync, end, touch); the socket is closed and the client resends",
    labelNames: ["op"],
});
const tracksOpened = new Counter({
    name: "audio_gateway_tracks_opened_total",
    help: "Hellos accepted, by how the browser encodes",
    labelNames: ["encoder"],
});

const config = parseEnv(GatewayEnv);

const publicKey = loadPublicKey(readFileSync(config.AUDIO_JWT_PUBLIC_KEY_FILE, "utf8"));
const redis = new Redis(config.REDIS_URL, {
    maxRetriesPerRequest: 2,
});
const sink = new RedisSink(redis);

/** Live session per track on this instance; a newer Hello replaces the older one. */
const byTrack = new Map<string, Session>();
const sessions = new Set<Session>();
let listenSocket: uWS.us_listen_socket | false = false;

interface SocketData {
    session?: Session;
    /** uWS throws on any call on a closed socket: every send checks this first. */
    open: boolean;
}

const app = uWS
    .App()
    .ws<SocketData>("/audio", {
        // Above the contract's 16 KiB, so the Session can answer Stop{PROTOCOL_ERROR} instead of a bare close.
        maxPayloadLength: 4 * MAX_MESSAGE_BYTES,
        idleTimeout: 60,
        maxBackpressure: 1024 * 1024,
        upgrade: (res, req, context) => {
            if (sessions.size >= config.MAX_CONNECTIONS) {
                rejections.inc({ reason: "overloaded" });
                res.writeStatus("503 Service Unavailable").end();
                return;
            }
            res.upgrade<SocketData>(
                { open: true },
                req.getHeader("sec-websocket-key"),
                req.getHeader("sec-websocket-protocol"),
                req.getHeader("sec-websocket-extensions"),
                context,
            );
        },
        open: (ws) => {
            const data = ws.getUserData();
            const session = new Session({
                sink,
                transport: {
                    send: (bytes) => data.open && ws.send(bytes, true),
                    close: () => {
                        if (data.open) ws.end(1000);
                    },
                },
                verify: (token, trackId) => verifyToken(token, trackId, publicKey),
                register: (trackId, s) => {
                    const older = byTrack.get(trackId);
                    byTrack.set(trackId, s);
                    if (older && older !== s) older.replaced();
                },
                unregister: (trackId, s) => {
                    if (byTrack.get(trackId) === s) byTrack.delete(trackId);
                },
                onHello: (encoder) => tracksOpened.inc({ encoder }),
                onStop: (reason) => rejections.inc({ reason: Stop_Reason[reason].toLowerCase() }),
                onAck: (receivedAt) => ackLatency.observe((performance.now() - receivedAt) / 1000),
                onBatchDurable: () => batches.inc(),
                onSinkError: (op) => sinkErrors.inc({ op }),
            });
            data.session = session;
            sessions.add(session);
            connections.inc();
        },
        message: (ws, message) => {
            // uWS reuses the buffer after the callback: copy, the bytes are stored asynchronously.
            ws.getUserData().session?.onMessage(new Uint8Array(message.slice(0)));
        },
        close: (ws) => {
            const data = ws.getUserData();
            data.open = false;
            const session = data.session;
            if (!session) return;
            session.onClose();
            sessions.delete(session);
            connections.dec();
        },
    })
    .any("/*", (res) => {
        res.writeStatus("404 Not Found").end();
    });

const port = config.PORT;
app.listen(port, (socket) => {
    if (!socket) throw new Error(`cannot listen on ${port}`);
    listenSocket = socket;
    log("info", "gateway listening", { port });
});
serveMetrics(config.METRICS_PORT, () => listenSocket !== false && redis.status === "ready");

const touchTimer = setInterval(() => {
    sink.touch([...byTrack.keys()]).catch((error: unknown) => {
        sinkErrors.inc({ op: "touch" });
        log("warn", "touch failed", { error: String(error) });
    });
}, 10_000);

process.on("SIGTERM", () => {
    log("info", "SIGTERM: draining");
    clearInterval(touchTimer);
    if (listenSocket) uWS.us_listen_socket_close(listenSocket);
    const inflight = [...sessions].flatMap((s) => [...s.inflight]);
    const deadline = new Promise((resolve) => {
        setTimeout(resolve, 8_000);
    });
    Promise.race([Promise.allSettled(inflight), deadline])
        .then(() => {
            for (const s of sessions) s.close(); // no Stop: clients reconnect to another instance
            return redis.quit();
        })
        .catch(() => {})
        .finally(() => process.exit(0));
});
