import http from "http";
import type { AddressInfo } from "net";
import { inspect } from "util";
import { describe, expect, it, vi } from "vitest";

const env = vi.hoisted(() => ({
    MAP_STORAGE_API_TOKEN: "secret-map-storage-token",
    WHITELISTED_RESOURCE_URLS: [] as string[],
}));
vi.mock("../../Enum/EnvironmentVariable", () => env);

const { _axios } = await import("../axiosInstance");

describe("_axios", () => {
    it("rejects with an error that does not carry the Authorization header", async () => {
        const server = http.createServer((req, res) => {
            res.statusCode = 500;
            res.end();
        });
        await new Promise<void>((resolve) => {
            server.listen(0, "127.0.0.1", resolve);
        });
        const origin = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
        env.WHITELISTED_RESOURCE_URLS.push(origin);
        try {
            const error: unknown = await _axios.get(`${origin}/hook`).catch((e: unknown) => e);

            expect(String(error)).toContain(`GET ${origin}/hook failed: Request failed with status code 500`);
            expect(inspect(error, { depth: Infinity })).not.toContain(env.MAP_STORAGE_API_TOKEN);
            expect(JSON.stringify(error)).not.toContain(env.MAP_STORAGE_API_TOKEN);
        } finally {
            server.close();
        }
    });
});
