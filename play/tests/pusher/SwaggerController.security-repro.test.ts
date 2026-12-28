import fs from "fs";
import http from "http";
import net from "net";
import type { AddressInfo } from "net";
import os from "os";
import path from "path";
import express from "express";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";

vi.mock("../../src/pusher/enums/EnvironmentVariable", () => import("./mocks/pusherEnvironmentVariableMock"));

import { SwaggerController } from "../../src/pusher/controllers/SwaggerController";

// Security repro (local only): real Express app on 127.0.0.1, raw HTTP requests over a TCP socket so that no client
// normalizes the path. The route resolves "../node_modules/swagger-ui-dist" relative to the cwd, which is play/
// when the tests run from the play package (as the controller expects in production too).

function rawGet(port: number, target: string): Promise<{ status: number; body: string }> {
    return new Promise((resolve, reject) => {
        const socket = net.connect(port, "127.0.0.1", () => {
            socket.write(`GET ${target} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n`);
        });
        let data = "";
        const cleanup = () => {
            socket.removeListener("data", onData);
            socket.removeListener("end", onEnd);
            socket.removeListener("error", onError);
        };
        const onData = (chunk: Buffer) => {
            data += chunk.toString("utf8");
        };
        const onEnd = () => {
            cleanup();
            const [head, ...rest] = data.split("\r\n\r\n");
            const status = Number(head.split(" ")[1]);
            resolve({ status, body: rest.join("\r\n\r\n") });
        };
        const onError = (err: Error) => {
            cleanup();
            reject(err);
        };
        socket.on("data", onData);
        socket.on("end", onEnd);
        socket.on("error", onError);
    });
}

describe("SwaggerController static route (security repro)", () => {
    let server: http.Server;
    let port: number;

    beforeAll(async () => {
        const app = express();
        new SwaggerController(app);
        server = http.createServer(app);
        await new Promise<void>((resolve) => {
            server.listen(0, "127.0.0.1", () => resolve());
        });
        port = (server.address() as AddressInfo).port;
    });

    afterAll(async () => {
        await new Promise<void>((resolve) => {
            server.close(() => resolve());
        });
    });

    it("serves a legitimate swagger-ui-dist file (sanity)", async () => {
        const res = await rawGet(port, "/swagger-ui/swagger-ui.css");
        expect(res.status).toBe(200);
    });

    // Both targets end in an allowed extension (.json). "../../package.json" from node_modules/swagger-ui-dist is the
    // repo root package.json, which is outside swagger-ui-dist.
    it.each([
        ["raw dot-dot", "/swagger-ui/../../package.json"],
        ["encoded dot-dot (%2e%2e)", "/swagger-ui/%2e%2e/%2e%2e/package.json"],
        ["encoded slash (..%2f)", "/swagger-ui/..%2f..%2fpackage.json"],
        ["backslash (..\\)", "/swagger-ui/..\\..\\package.json"],
        ["encoded backslash (%5c)", "/swagger-ui/..%5c..%5cpackage.json"],
        ["double-encoded (%252e%252e)", "/swagger-ui/%252e%252e/%252e%252e/package.json"],
        ["null byte (%00)", "/swagger-ui/swagger-ui.css%00.json"],
        ["sibling-prefix confusion", "/swagger-ui/../swagger-ui-dist-evil/package.json"],
    ])("does not serve a file outside swagger-ui-dist: %s", async (_label, target) => {
        const res = await rawGet(port, target);
        const leaked = res.body.includes('"name": "workadventure"');
        console.log(`[repro:C01-3] ${target} -> status=${res.status} leakedRootPackageJson=${leaked}`);
        expect(leaked).toBe(false);
        expect(res.status).not.toBe(200);
    });

    it("rejects symlink inside swagger-ui-dist pointing outside the package root", async () => {
        const origCwd = process.cwd();
        const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), "wa-swagger-symlink-"));
        try {
            const fakePlayDir = path.join(tmpRoot, "play");
            const fakeDistDir = path.join(tmpRoot, "node_modules", "swagger-ui-dist");
            fs.mkdirSync(fakePlayDir, { recursive: true });
            fs.mkdirSync(fakeDistDir, { recursive: true });
            const secretFile = path.join(tmpRoot, "secret.json");
            fs.writeFileSync(secretFile, JSON.stringify({ secret: "outside-swagger-dist" }));
            fs.symlinkSync(secretFile, path.join(fakeDistDir, "escape.json"));

            process.chdir(fakePlayDir);
            const res = await rawGet(port, "/swagger-ui/escape.json");
            const leaked = res.body.includes("outside-swagger-dist");
            console.log(`[repro:C01-3 symlink] /swagger-ui/escape.json -> status=${res.status} leaked=${leaked}`);
            expect(leaked).toBe(false);
            expect(res.status).toBe(404);
        } finally {
            process.chdir(origCwd);
            fs.rmSync(tmpRoot, { recursive: true, force: true });
        }
    });
});
