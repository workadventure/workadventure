import { z } from "zod";
import {
    AbsoluteOrRelativeUrl,
    BoolAsString,
    emptyStringToUndefined,
    PositiveIntAsString,
    toBool,
    toNumber,
} from "@workadventure/shared-utils/src/EnvironmentVariables/EnvironmentVariableUtils";

export const EnvironmentVariables = z.object({
    PLAY_URL: z.string().url().describe("Public URL of the play/frontend service"),
    MINIMUM_DISTANCE: PositiveIntAsString.optional()
        .transform((val) => toNumber(val, 64))
        .describe("Minimum distance (in pixels) before users are considered to be in proximity. Defaults to 64"),
    GROUP_RADIUS: PositiveIntAsString.optional()
        .transform((val) => toNumber(val, 48))
        .describe("Radius (in pixels) of a group/bubble. Defaults to 48"),
    ADMIN_API_URL: AbsoluteOrRelativeUrl.optional()
        .transform(emptyStringToUndefined)
        .describe("URL of the admin API for centralized configuration"),
    ADMIN_API_TOKEN: z
        .string()
        .optional()
        .transform(emptyStringToUndefined)
        .describe("Authentication token for the admin API"),
    CPU_OVERHEAT_THRESHOLD: PositiveIntAsString.optional()
        .transform((val) => toNumber(val, 80))
        .describe(
            "CPU usage threshold (in %) that triggers dropping intermediate movement packets to ease to CPU load. Defaults to 80",
        ),
    JITSI_URL: z
        .string()
        .optional()
        .transform(emptyStringToUndefined)
        .describe("URL of the Jitsi Meet server for video conferencing"),
    JITSI_ISS: z.string().optional().transform(emptyStringToUndefined).describe("Jitsi JWT issuer for authentication"),
    SECRET_JITSI_KEY: z
        .string()
        .optional()
        .transform(emptyStringToUndefined)
        .describe("Secret key for Jitsi JWT token generation"),
    BBB_URL: z
        .string()
        .url()
        .or(z.literal(""))
        .optional()
        .transform(emptyStringToUndefined)
        .describe("BigBlueButton server URL for video conferencing"),
    BBB_SECRET: z
        .string()
        .optional()
        .transform(emptyStringToUndefined)
        .describe("BigBlueButton shared secret for API authentication"),
    ENABLE_MAP_EDITOR: BoolAsString.optional()
        .transform((val) => toBool(val, false))
        .describe("Enable the built-in map editor. Defaults to false"),
    HTTP_PORT: PositiveIntAsString.optional()
        .transform((val) => toNumber(val, 8080))
        .describe("HTTP port for the back service. Defaults to 8080"),
    GRPC_PORT: PositiveIntAsString.optional()
        .transform((val) => toNumber(val, 50051))
        .describe("gRPC port for the back service. Defaults to 50051"),
    GRPC_BIND_HOST: z
        .string()
        .optional()
        .transform(emptyStringToUndefined)
        .describe(
            "Bind host for the back gRPC server. Defaults to `[::]` (all IPv6 and IPv4 addresses). Set to `0.0.0.0` if the kernel of the host has no IPv6, or the server fails to start. This server has no authentication: its port must not be reachable from outside your internal network, over IPv6 as well as IPv4.",
        ),
    MAX_PER_GROUP: PositiveIntAsString.optional()
        .or(z.string().max(0))
        .transform((val) => toNumber(val, 4))
        .describe("Maximum number of users in a bubble/group. Defaults to 4"),
    REDIS_HOST: z.string().optional().transform(emptyStringToUndefined).describe("Redis server hostname or IP address"),
    REDIS_PORT: PositiveIntAsString.optional()
        .transform((val) => toNumber(val, 6379))
        .describe("Redis server port. Defaults to 6379"),
    REDIS_PASSWORD: z.string().optional().transform(emptyStringToUndefined).describe("Redis authentication password"),
    STORE_VARIABLES_FOR_LOCAL_MAPS: BoolAsString.optional()
        .transform((val) => toBool(val, false))
        .describe(
            "If true, store player variables even for local maps (not recommended for production). Defaults to false",
        ),
    PROMETHEUS_AUTHORIZATION_TOKEN: z.string().optional().describe("The token to access the Prometheus metrics."),
    PROMETHEUS_PORT: PositiveIntAsString.optional()
        .transform((val) => toNumber(val, 0))
        .describe(
            "The port to access the Prometheus metrics. If not set, the default port is used AND an authorization token is required.",
        ),
    MAP_STORAGE_URL: z
        .string()
        .optional()
        .transform(emptyStringToUndefined)
        .describe(
            'The URL to the gRPC endpoint of the map-storage server (for instance: "map-storage.example.com:50053")',
        ),
    PUBLIC_MAP_STORAGE_URL: z
        .string()
        .url()
        .optional()
        .transform(emptyStringToUndefined)
        .describe('The public URL to the map-storage server (for instance: "https://map-storage.example.com")'),
    INTERNAL_MAP_STORAGE_URL: AbsoluteOrRelativeUrl.optional()
        .transform(emptyStringToUndefined)
        .describe('The internal URL to the map-storage server (for instance: "https://map-storage:3000")'),
    PLAYER_VARIABLES_MAX_TTL: z
        .string()
        .optional()
        .transform((val) => toNumber(val, -1))
        .describe(`The maximum time to live of player variables for logged players, expressed in seconds (no limit by default).
Use "-1" for infinity.
Note that anonymous players don't have any TTL limit because their data is stored in local storage, not in Redis database.
`),
    ENABLE_CHAT: BoolAsString.optional()
        .transform((val) => toBool(val, true))
        .describe("Enable/disable the chat feature. Defaults to true"),
    ENABLE_CHAT_UPLOAD: BoolAsString.optional()
        .transform((val) => toBool(val, true))
        .describe("Enable/disable file upload in chat. Defaults to true"),
    ENABLE_TELEMETRY: BoolAsString.optional()
        .transform((val) => toBool(val, true))
        .describe(
            "By default, WorkAdventure will send telemetry usage once a day. This data contains the version of WorkAdventure used and very rough usage (max number of users...). The statistics collected through telemetry can provide developers valuable insights into WorkAdventure versions that are actually used. No personal user data is sent. Please keep this setting to true unless your WorkAdventure installation is 'secret'.",
        ),
    SECURITY_EMAIL: z
        .string()
        .email()
        .optional()
        .describe(
            'This email address will be notified if your WorkAdventure version contains a known security flaw. ENABLE_TELEMETRY must be set to "true" for this.',
        ),
    TELEMETRY_URL: z
        .string()
        .optional()
        .default("https://stats.workadventu.re")
        .describe("URL where telemetry data is sent."),
    SENTRY_DSN: z.string().optional().describe("If set, WorkAdventure will send errors to Sentry"),
    SENTRY_RELEASE: z
        .string()
        .optional()
        .describe("The Sentry release we target. Only used if SENTRY_DSN is configured."),
    SENTRY_TRACES_SAMPLE_RATE: z
        .string()
        .optional()
        .transform((val) => toNumber(val, 0.1))
        .describe("The Sentry traces sample rate. Only used if SENTRY_DSN is configured. Defaults to 0.1"),
    SENTRY_ENVIRONMENT: z
        .string()
        .optional()
        .describe("The Sentry environnement we target. Only used if SENTRY_DSN is configured."),
    GRPC_MAX_MESSAGE_SIZE: PositiveIntAsString.optional()
        .or(z.string().max(0))
        .transform((val) => toNumber(val, 20 * 1024 * 1024)) // Default to 20 MB
        .describe("The maximum size of a gRPC message. Defaults to 20 MB."),
    LIVEKIT_HOST: z.string().optional().describe("The Livekit host."),
    LIVEKIT_API_KEY: z.string().optional().describe("The Livekit API key."),
    LIVEKIT_API_SECRET: z.string().optional().describe("The Livekit API secret."),
    MAX_USERS_FOR_WEBRTC: PositiveIntAsString.optional()
        .or(z.string().max(0))
        .transform((val) => toNumber(val, 4))
        .describe("The maximum number of users for WebRTC."),
    LIVEKIT_SWITCH_ON_CPU_LIMITATION: BoolAsString.optional()
        .transform((val) => toBool(val, true))
        .describe(
            "Move a bubble of more than two users to LiveKit as soon as one of them reports that its video encoders cannot keep up in WebRTC (one encoder per peer), even below MAX_USERS_FOR_WEBRTC, and keep it there while that user is present. Costs LiveKit bandwidth for bubbles that would have stayed peer-to-peer. Defaults to true",
        ),

    LIVEKIT_RECORDING_S3_ENDPOINT: z
        .string()
        .url()
        .or(z.literal(""))
        .optional()
        .transform(emptyStringToUndefined)
        .describe("The S3 endpoint for Livekit recording."),
    LIVEKIT_RECORDING_S3_ACCESS_KEY: z.string().optional().describe("The S3 access key for Livekit recording."),
    LIVEKIT_RECORDING_S3_SECRET_KEY: z.string().optional().describe("The S3 secret key for Livekit recording."),
    LIVEKIT_RECORDING_S3_REGION: z.string().optional().describe("The S3 region for Livekit recording."),
    LIVEKIT_RECORDING_S3_BUCKET: z.string().optional().describe("The S3 bucket for Livekit recording."),
    AUTO_RECORDING_CAPTURE: z
        .enum(["egress", "browser", "both"])
        .optional()
        .transform((val) => val ?? "egress")
        .describe(
            'Who records the microphones of an automatically recorded world: "egress" (a LiveKit track egress per microphone; the space stays on LiveKit), "browser" (each browser streams its microphone to the audio gateway, P2P included; needs AUDIO_CAPTURE_GATEWAY_URL and AUDIO_CAPTURE_PRIVATE_KEY) or "both" (the two side by side, the browsers\' copy under auto-recordings-browser/, to compare them). Defaults to "egress".',
        ),
    AUDIO_CAPTURE_GATEWAY_URL: z
        .string()
        .url()
        .or(z.literal(""))
        .optional()
        .transform(emptyStringToUndefined)
        .describe(
            "WebSocket URL the browsers open to the audio gateway, path included (e.g. wss://audio.example.com/audio). Used when AUTO_RECORDING_CAPTURE is browser or both.",
        ),
    AUDIO_CAPTURE_PRIVATE_KEY: z
        .string()
        .optional()
        .transform(emptyStringToUndefined)
        .describe(
            "PEM (PKCS#8) ES256 private key signing the audio gateway tokens (\\n for line breaks is accepted). The gateway holds the public key. Used when AUTO_RECORDING_CAPTURE is browser or both.",
        ),
    AUDIO_CAPTURE_VAD: BoolAsString.optional()
        .transform((val) => toBool(val, true))
        .describe(
            "Voice activity detection in the browsers that capture their microphone: the moments without speech go to the audio gateway as silence (the files keep their length). Defaults to true. Used when AUTO_RECORDING_CAPTURE is browser or both.",
        ),
});

export const ValidatedEnvironmentVariables = EnvironmentVariables.superRefine((env, context) => {
    if (env.AUTO_RECORDING_CAPTURE !== "egress") {
        for (const name of ["AUDIO_CAPTURE_GATEWAY_URL", "AUDIO_CAPTURE_PRIVATE_KEY"] as const) {
            if (!env[name]) {
                context.addIssue({
                    code: z.ZodIssueCode.custom,
                    path: [name],
                    message: `Required when AUTO_RECORDING_CAPTURE is ${env.AUTO_RECORDING_CAPTURE}`,
                });
            }
        }
    }
});

export type EnvironmentVariables = z.infer<typeof EnvironmentVariables>;
