import { defineConfig } from "@playwright/test";
import base from "../playwright.config";

const chromium = base.projects?.find((project) => project.name === "chromium");

// Documentation screenshots, not tests: outside the E2E testDir (./tests) so CI never runs them. See README.md.
export default defineConfig({
    ...base,
    testDir: "../../docs",
    testMatch: /\.shots\.mts$/,
    outputDir: "../test-results",
    timeout: 300_000,
    retries: 0,
    reporter: "line",
    projects: [
        {
            ...chromium,
            use: {
                ...chromium?.use,
                launchOptions: {
                    ...chromium?.use?.launchOptions,
                    // For machines that cannot download Playwright's browser but have their own
                    executablePath: process.env.CHROME_PATH,
                },
            },
        },
    ],
});
