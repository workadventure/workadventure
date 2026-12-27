import { isIOS } from "../WebRtc/DeviceUtils";

// First match wins: Edge and Firefox before Chrome, whose token they may carry; Android and ChromeOS before Linux
const BROWSERS = [
    ["edge", /EdgA?\//],
    ["firefox", /Firefox\//],
    ["chrome", /Chrome\//],
    ["safari", /Safari\//],
] as const;
const OPERATING_SYSTEMS = [
    ["android", /Android/],
    ["chromeos", /CrOS/],
    ["windows", /Windows/],
    ["mac", /Mac/],
    ["linux", /Linux/],
] as const;

/** Browser family, from the user agent: the `browser` field of analytics events. */
export function clientBrowser(): (typeof BROWSERS)[number][0] | "other" {
    const userAgent = navigator.userAgent;
    return BROWSERS.find(([, pattern]) => pattern.test(userAgent))?.[0] ?? "other";
}

/** Operating system family, from the user agent: the `os` field of analytics events. */
export function clientOs(): (typeof OPERATING_SYSTEMS)[number][0] | "ios" | "other" {
    // Before the list: an iPhone says "like Mac OS X", an iPad passes for a Mac
    if (isIOS()) {
        return "ios";
    }
    const userAgent = navigator.userAgent;
    return OPERATING_SYSTEMS.find(([, pattern]) => pattern.test(userAgent))?.[0] ?? "other";
}
