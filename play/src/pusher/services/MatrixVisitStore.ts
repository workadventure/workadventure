import { randomUUID } from "node:crypto";
import { setTimeout as delay } from "node:timers/promises";
import { z } from "zod";
import type { RedisClient } from "./RedisClient";
import { getRedisClient } from "./RedisClient";

// Shared with server-rust/crates/server/src/matrix/membership/shared.rs.
const accountSchema = z.object({
    tabs: z.record(z.object({ moderator: z.boolean(), until: z.number().int().nonnegative() })),
    grant: z.object({ previous: z.number().int().nullable() }).nullable(),
    joined: z.boolean(),
});
const roomSchema = z.record(accountSchema);
export type Account = z.infer<typeof accountSchema>;

export function needsRestore(account: Account): boolean {
    return account.grant !== null && !Object.values(account.tabs).some((tab) => tab.moderator);
}

const commit = `
if redis.call('GET',KEYS[1]) ~= ARGV[1] then return 0 end
if ARGV[2] == '' then
    redis.call('DEL',KEYS[2])
    redis.call('ZREM',KEYS[3],ARGV[3])
else
    redis.call('SET',KEYS[2],ARGV[2])
    redis.call('ZADD',KEYS[3],ARGV[4],ARGV[3])
end
return 1`;

async function clock(redis: RedisClient): Promise<number> {
    const [seconds, micros] = z.tuple([z.string(), z.string()]).parse(await redis.sendCommand(["TIME"]));
    return Number(seconds) * 1000 + Math.floor(Number(micros) / 1000);
}

async function connection() {
    const redis = await getRedisClient();
    if (!redis?.isReady) throw new Error("Matrix coordination requires Redis");
    return redis;
}

export interface VisitRoom {
    accounts: Map<string, Account>;
    now: number;
    save(): Promise<void>;
    check: () => Promise<void>;
}

export class MatrixVisitStore {
    private readonly prefix: string;

    constructor(domain: string) {
        this.prefix = `wa:matrix:v1:{${domain}}`;
    }

    async due() {
        const redis = await connection();
        return redis.zRangeByScore(this.prefix + ":due", "-inf", await clock(redis), {
            LIMIT: { offset: 0, count: 32 },
        });
    }

    async update(room: string, change: (state: VisitRoom) => Promise<void>): Promise<void> {
        const redis = await connection();
        const lock = this.prefix + ":lock:" + room;
        const key = this.prefix + ":room:" + room;
        const owner = randomUUID();
        const timeout = Date.now() + 10000;
        const acquire = async (): Promise<void> => {
            if (await redis.set(lock, owner, { NX: true, EX: 30 })) return;
            if (Date.now() >= timeout) throw new Error("Matrix room lease timed out");
            await delay(40);
            return acquire();
        };
        await acquire();

        let lost = false;
        const check = async () => {
            if (lost || (await redis.get(lock)) !== owner) throw new Error("Matrix room lease lost");
        };
        const token = { keys: [lock], arguments: [owner] };
        const renewal = setInterval(() => {
            redis
                .eval("if redis.call('GET',KEYS[1]) == ARGV[1] then return redis.call('EXPIRE',KEYS[1],30) end", token)
                .then((result) => {
                    if (result !== 1) lost = true;
                })
                .catch(() => {
                    lost = true;
                });
        }, 10000);
        try {
            const raw = await redis.get(key);
            const accounts = new Map(Object.entries(roomSchema.parse(raw === null ? {} : JSON.parse(raw))));
            const now = await clock(redis);
            const save = async () => {
                let deadline = Number.MAX_SAFE_INTEGER;
                for (const [id, account] of accounts) {
                    const tabs = Object.values(account.tabs);
                    if (!tabs.length && !account.joined && !account.grant) {
                        accounts.delete(id);
                    } else if (!tabs.length || needsRestore(account)) {
                        deadline = now;
                    } else {
                        for (const tab of tabs) deadline = Math.min(deadline, tab.until);
                    }
                }
                const data = accounts.size ? JSON.stringify(Object.fromEntries(accounts)) : "";
                if (
                    lost ||
                    (await redis.eval(commit, {
                        keys: [lock, key, this.prefix + ":due"],
                        arguments: [owner, data, room, String(deadline)],
                    })) !== 1
                )
                    throw new Error("Matrix room lease lost");
            };
            await check();
            await change({ accounts, now, save, check });
        } finally {
            clearInterval(renewal);
            await redis
                .eval("if redis.call('GET',KEYS[1]) == ARGV[1] then return redis.call('DEL',KEYS[1]) end", token)
                .catch((error) => console.error("Matrix lease release failed", error));
        }
    }
}
