import { defineConfig } from "vitest/config";

export default defineConfig({
    test: {
        coverage: {
            provider: "v8",
            // main.ts only wires I/O together; the bench (audio-capture/bench) exercises it end to end.
            include: ["src/**/*.ts"],
            exclude: ["src/main.ts"],
            thresholds: { lines: 80, branches: 70 },
        },
    },
});
