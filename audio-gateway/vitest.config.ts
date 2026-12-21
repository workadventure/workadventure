import { defineConfig } from "vitest/config";

export default defineConfig({
    test: {
        coverage: {
            provider: "v8",
            // main.ts and redisSink.ts only talk to uWS/Redis; the bench (audio-capture/bench) exercises it end to end.
            include: ["src/**/*.ts"],
            exclude: ["src/main.ts", "src/redisSink.ts"],
            thresholds: { lines: 80, branches: 70 },
        },
    },
});
