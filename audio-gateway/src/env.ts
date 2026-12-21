import { z } from "zod";
import { Port, PositiveInt, RedisUrl } from "@workadventure/audio-capture-shared";

export const GatewayEnv = z.object({
    PORT: Port.default(8080),
    METRICS_PORT: Port.default(9090),
    REDIS_URL: RedisUrl,
    AUDIO_JWT_PUBLIC_KEY_FILE: z.string().min(1),
    // Past this many sockets an instance refuses new ones with a 503: the browser retries with backoff and the load
    // balancer sends it elsewhere. Sized from the bench: 1000 tracks used ~31 % of one CPU.
    MAX_CONNECTIONS: PositiveInt.default(2000),
});
