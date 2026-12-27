import { z } from "zod";
import { Port, PositiveInt, RedisUrl } from "@workadventure/audio-capture-shared";

export const RecorderEnv = z.object({
    METRICS_PORT: Port.default(9090),
    REDIS_URL: RedisUrl,
    S3_ENDPOINT: z.string().url(),
    S3_REGION: z.string().min(1).default("us-east-1"),
    S3_ACCESS_KEY_ID: z.string().min(1),
    S3_SECRET_ACCESS_KEY: z.string().min(1),
    S3_BUCKET: z.string().min(1),
    SEGMENT_SECONDS: PositiveInt.default(60),
    TRACK_IDLE_TIMEOUT_SECONDS: PositiveInt.default(120),
});
