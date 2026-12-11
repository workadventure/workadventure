import path from "path";
import { fileURLToPath } from "url";
import type { Plugin } from "vite";
import { defineConfig, loadEnv } from "vite";
import { svelte, vitePreprocess } from "@sveltejs/vite-plugin-svelte";
import { sentryVitePlugin } from "@sentry/vite-plugin";
import { noiseSuppressionAudioWorkletVitePlugin } from "@workadventure/noise-suppression/vite";
import tailwindcss from "@tailwindcss/vite";
import Icons from "unplugin-icons/vite";
import tsconfigPaths from "vite-tsconfig-paths";
import { nodePolyfills } from "vite-plugin-node-polyfills";
import { apiVersionHash } from "../libs/messages/src/JsonMessages/ApiVersion";
import { precompressPlugin } from "./vite/precompress";

// Matrix is only for logged-in users (GameManager loads it with import()): keep the SDK out of the chunks every
// visitor downloads. A single value import of it anywhere on the startup path would silently bring it all back.
const matrixStaysLazy: Plugin = {
    name: "workadventure-matrix-stays-lazy",
    apply: "build",
    generateBundle(_options, bundle) {
        const visited = new Set<string>();
        const visit = (fileName: string) => {
            const chunk = bundle[fileName];
            if (visited.has(fileName) || chunk?.type !== "chunk") {
                return;
            }
            visited.add(fileName);
            // EventType (lib/@types/event.js, with its NamespacedValue import) is tiny and allowed.
            const leak = chunk.moduleIds.find((id) =>
                /\/matrix-js-sdk\/lib\/(?!@types\/|NamespacedValue\.js)/.test(id),
            );
            if (leak) {
                this.error(`${leak} is in the startup chunk ${fileName}: load Matrix code with import().`);
            }
            chunk.imports.forEach(visit);
        };
        for (const chunk of Object.values(bundle)) {
            if (chunk.type === "chunk" && chunk.isEntry) {
                visit(chunk.fileName);
            }
        }
    },
};

// https://vitejs.dev/config/
export default defineConfig(({ mode }) => {
    // Load env file based on `mode` in the current working directory.
    // Set the third parameter to '' to load all env regardless of the `VITE_` prefix.
    const env = loadEnv(mode, process.cwd(), "");
    const config = {
        // Relative base: every URL Vite emits resolves against the file that references it, so the build can be
        // served from any origin (the pusher itself, or an assets domain set at runtime with ASSETS_URL).
        base: "./",
        server: {
            host: "0.0.0.0",
            port: 8080,
            // When the page loads its modules from another origin (ASSETS_URL), asset URLs must be absolute.
            origin: env.ASSETS_URL || undefined,
            ws: {
                // workaround for development in docker
                // 443 with the https dev stack (docker-compose.https.yaml)
                clientPort: Number(env.VITE_HMR_CLIENT_PORT || 80),
                // The dev module graph is served same-origin under the play host (see the
                // `play-vite` Traefik router in docker-compose.yaml), so pin the HMR websocket to
                // the Vite host explicitly. Otherwise the client opens the HMR socket against the
                // play host, which routes to the pusher instead of Vite and HMR fails to connect.
                host: "front.workadventure.localhost",
            },
            watch: {
                ignored: ["./src/pusher"],
            },
        },
        build: {
            sourcemap: env.GENERATE_SOURCEMAP !== "false",
            outDir: "./dist/public",
            rollupOptions: {
                input: {
                    main: path.resolve(process.cwd(), "index.html"),
                },
                // external: ["@mediapipe/tasks-vision"],
                //plugins: [inject({ Buffer: ["buffer/", "Buffer"] })],
            },
            assetsInclude: ["**/*.tflite", "**/*.wasm"],
        },
        plugins: [
            {
                // The pusher only uses an index.html built for the same protocol as its own (see FrontAssets.ts).
                name: "workadventure-api-version",
                transformIndexHtml: () => [
                    { tag: "meta", attrs: { name: "wa-api-version", content: apiVersionHash }, injectTo: "head" },
                ],
            },
            matrixStaysLazy,
            tailwindcss(),
            noiseSuppressionAudioWorkletVitePlugin(),
            // Not in tests: Node needs none of them, and the plugin replaces Node's own modules (`node:fs` comes back
            // empty in a test) and takes 7 s to scan Phaser.
            mode !== "test" &&
                nodePolyfills({
                    include: ["events", "buffer"],
                    globals: {
                        Buffer: true,
                    },
                }),
            svelte({
                preprocess: vitePreprocess(),
                onwarn(warning, defaultHandler) {
                    // don't warn on:
                    if (warning.code === "a11y-click-events-have-key-events") return;
                    if (warning.code === "security-anchor-rel-noreferrer") return;
                    if (warning.code === "Unknown at rule @container (css)") return;
                    if (warning.message.includes("Unknown at rule @container")) return;

                    // handle all other warnings normally
                    if (defaultHandler) {
                        defaultHandler(warning);
                    }
                },
            }),
            Icons({
                compiler: "svelte",
            }),
            tsconfigPaths(),
        ],
        resolve: {
            // Without this, vitest resolves Svelte to its server build and mount() is unavailable.
            conditions: mode === "test" ? ["browser"] : undefined,
            alias: {
                events: "events",
                "@wa-icons": fileURLToPath(new URL("./src/front/Components/Icons.ts", import.meta.url)),
                "@wa-modals": fileURLToPath(new URL("./src/front/Components/Modal/modalManager.ts", import.meta.url)),
            },
        },
        test: {
            // Starting jsdom takes about 1 s per test file, so a test that needs a DOM asks for it:
            // `// @vitest-environment jsdom` on its first line.
            environment: "node",
            server: {
                deps: {
                    // Vitest inlines every `*.esm.js`, and transforming the 9 MB of Phaser takes about 25 s. Node can load
                    // it as it is.
                    external: [/\/node_modules\/phaser\//],
                },
            },
            globals: true,
            setupFiles: ["./tests/setup/vitest.setup.ts"],
            coverage: {
                all: true,
                include: ["src/*.ts", "src/**/*.ts"],
                exclude: ["src/i18n", "src/enum"],
            },
        },
        optimizeDeps: {
            exclude: ["svelte-modals"],
            esbuildOptions: {
                define: {
                    global: "globalThis",
                },
            },
        },
    };

    if (env.SENTRY_ORG && env.SENTRY_PROJECT && env.SENTRY_AUTH_TOKEN && env.SENTRY_RELEASE && env.SENTRY_ENVIRONMENT) {
        console.info("Sentry plugin enabled");
        config.plugins.push(
            sentryVitePlugin({
                url: env.SENTRY_URL || "https://sentry.io/",
                org: env.SENTRY_ORG,
                project: env.SENTRY_PROJECT,
                // Specify the directory containing build artifacts
                sourcemaps: {
                    assets: "./dist/public/**",
                },
                // Auth tokens can be obtained from https://sentry.io/settings/account/api/auth-tokens/
                // and needs the `project:releases` and `org:read` scopes
                authToken: env.SENTRY_AUTH_TOKEN,
                // Optionally uncomment the line below to override automatic release name detection
                release: {
                    name: env.SENTRY_RELEASE,
                    deploy: {
                        env: env.SENTRY_ENVIRONMENT,
                    },
                    finalize: true,
                },
            }),
        );
    } else {
        console.info("Sentry plugin disabled");
    }
    // Last, after Sentry reads source maps and the output is complete.
    config.plugins.push(precompressPlugin());
    return config;
});
