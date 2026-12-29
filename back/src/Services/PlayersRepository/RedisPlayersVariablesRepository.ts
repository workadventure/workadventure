import * as Sentry from "@sentry/node";
import type { RedisClient } from "../RedisClient";
import type {
    LoadVariablesReturn,
    PlayersVariablesRepositoryInterface,
    VariableWithScope,
} from "./PlayersVariablesRepositoryInterface";

// Match SAVE_PLAYER_VARIABLE in server-rust. A tab's snapshot cannot determine the lifetime
// of fields written by other sessions. Change the field and its hash deadline atomically.
const SAVE_PLAYER_VARIABLE = `
local key = KEYS[1]
if ARGV[2] == '' then
    redis.call('HDEL', key, ARGV[1])
else
    redis.call('HSET', key, ARGV[1], ARGV[2])
    if string.sub(ARGV[2], 1, 1) == ':' then
        return redis.call('PERSIST', key)
    end
end
local deadline = 0
for _, value in ipairs(redis.call('HVALS', key)) do
    local expires = tonumber(string.match(value, '^(%d+):'))
    if not expires then return redis.call('PERSIST', key) end
    deadline = math.max(deadline, expires)
end
return redis.call('PEXPIREAT', key, deadline)
`;

// A different session can replace a field between HGETALL and cleanup.
const REMOVE_EXPIRED = `
for i = 1, #ARGV, 2 do
    if redis.call('HGET', KEYS[1], ARGV[i]) == ARGV[i + 1] then
        redis.call('HDEL', KEYS[1], ARGV[i])
    end
end
return 1
`;

export class RedisPlayersVariablesRepository implements PlayersVariablesRepositoryInterface {
    constructor(private readonly redisClient: RedisClient) {}

    async loadVariables(hashKey: string): LoadVariablesReturn {
        const fields = await this.redisClient.hGetAll(hashKey);
        const variables = new Map<string, VariableWithScope>();
        const expired: string[] = [];
        const now = Date.now();
        for (const [key, raw] of Object.entries(fields)) {
            const match = /^(\d*):([01]):([\s\S]*)$/.exec(raw);
            if (!match) {
                Sentry.captureException(new Error("Invalid Redis player variable format"));
                continue;
            }
            const [, deadline, visibility, value] = match;
            const expiresAt = deadline ? Number(deadline) : undefined;
            if (expiresAt !== undefined && expiresAt <= now) {
                expired.push(key, raw);
                continue;
            }
            variables.set(key, { value, isPublic: visibility === "1", expiresAt });
        }
        if (expired.length) {
            await this.redisClient
                .eval(REMOVE_EXPIRED, { keys: [hashKey], arguments: expired })
                .catch((error: unknown) => {
                    Sentry.captureException(error);
                });
        }
        return variables;
    }

    public async saveVariable(
        redisKey: string,
        key: string,
        value: string,
        isPublic: boolean,
        expire?: number,
    ): Promise<void> {
        const stored = value === "" ? "" : `${expire ?? ""}:${isPublic ? "1" : "0"}:${value}`;
        await this.redisClient.eval(SAVE_PLAYER_VARIABLE, { keys: [redisKey], arguments: [key, stored] });
    }
}
