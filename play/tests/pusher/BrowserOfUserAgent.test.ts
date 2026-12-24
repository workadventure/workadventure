import { describe, expect, it } from "vitest";
import { browserOfUserAgent } from "../../src/pusher/services/BrowserOfUserAgent";

describe("browserOfUserAgent", () => {
    it.each([
        [
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
            "Chrome 131",
        ],
        [
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.2903.86",
            "Edge 131",
        ],
        ["Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0", "Firefox 133"],
        [
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Safari/605.1.15",
            "Safari 18",
        ],
        [
            "Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Mobile/15E148 Safari/604.1",
            "Safari 18",
        ],
        [
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) WorkAdventure/1.4.0 Chrome/138.0.0.0 Electron/42.0.0 Safari/537.36",
            "Electron 42",
        ],
        ["curl/8.4.0", "unknown"],
        [undefined, "unknown"],
    ])("%s → %s", (userAgent, browser) => {
        expect(browserOfUserAgent(userAgent)).toBe(browser);
    });
});
