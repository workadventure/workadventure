import { expect, test } from "vitest";
import { networkErrorCode } from "./network-error-policy";

test("a request without an answer gives its Chromium code", () => {
    expect(networkErrorCode(new Error("net::ERR_CONNECTION_RESET"))).toBe("ERR_CONNECTION_RESET");
    expect(networkErrorCode(new Error("net::ERR_NETWORK_IO_SUSPENDED"))).toBe("ERR_NETWORK_IO_SUSPENDED");
});

test("our own timeout counts as a request without an answer", async () => {
    const signal = AbortSignal.timeout(1);
    await new Promise((resolve) => signal.addEventListener("abort", resolve));
    expect(networkErrorCode(signal.reason)).toBe("ERR_TIMED_OUT");
});

test("an answer that is not the expected one is not a network error", () => {
    expect(networkErrorCode(new SyntaxError("Unexpected token '<'"))).toBe(undefined);
    expect(networkErrorCode(new Error("HTTP 500"))).toBe(undefined);
    expect(networkErrorCode("net::ERR_FAILED")).toBe(undefined);
});
