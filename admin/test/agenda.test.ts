import assert from "node:assert/strict";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, describe, it } from "node:test";
import { toAgendaEvents } from "../src/agenda/events.ts";
import { CALENDAR_SCOPE, GoogleCalendar } from "../src/agenda/google.ts";
import { createAgendaHandler } from "../src/agenda/routes.ts";
import { FileConnectionStore } from "../src/agenda/store.ts";

const secret = "test-secret-with-at-least-32-characters";

/** Stands for both WorkAdventure's /me and Google. */
let fake: Server;
let service: Server;
let fakeUrl: string;
let serviceUrl: string;
let directory: string;
let grantRevoked = false;

const listen = async (server: Server): Promise<string> => {
    await new Promise<void>((resolve) => server.listen(0, resolve));
    return `http://localhost:${(server.address() as AddressInfo).port}`;
};

before(async () => {
    fake = createServer((req, res) => {
        const url = new URL(req.url ?? "/", "http://fake");
        const send = (status: number, body: unknown) => {
            res.writeHead(status, { "content-type": "application/json" });
            res.end(JSON.stringify(body));
        };
        if (url.pathname === "/me") {
            const token = url.searchParams.get("token");
            if (token === "ana") return send(200, { email: "Ana@test.com", sub: "1" });
            if (token === "anonymous") return send(200, { email: "1234-uuid" });
            return send(401, {});
        }
        if (url.pathname === "/token") {
            if (grantRevoked) return send(400, { error: "invalid_grant" });
            const claims = Buffer.from(JSON.stringify({ email: "ana@gmail.com" })).toString("base64url");
            return send(200, {
                access_token: "access",
                refresh_token: "refresh-secret",
                id_token: `x.${claims}.y`,
                scope: `openid ${CALENDAR_SCOPE}`,
            });
        }
        if (url.pathname === "/calendars/primary/events") {
            return send(200, {
                items: [
                    {
                        id: "1",
                        summary: "Daily",
                        start: { dateTime: "2030-01-01T10:00:00-03:00" },
                        end: { dateTime: "2030-01-01T10:30:00-03:00" },
                    },
                ],
            });
        }
        return send(200, {});
    });
    fakeUrl = await listen(fake);
    directory = await mkdtemp(join(tmpdir(), "agenda-"));
    let handle: ReturnType<typeof createAgendaHandler>["handle"];
    service = createServer((req, res) => void handle(req, res, new URL(req.url ?? "/", "http://service")));
    serviceUrl = await listen(service);
    handle = createAgendaHandler({
        panelUrl: serviceUrl,
        worldUrl: fakeUrl,
        sessionSecret: secret,
        google: new GoogleCalendar({
            clientId: "id",
            clientSecret: "secret",
            authUrl: `${fakeUrl}/auth`,
            tokenUrl: `${fakeUrl}/token`,
            revokeUrl: `${fakeUrl}/revoke`,
            apiUrl: fakeUrl,
        }),
        store: new FileConnectionStore(directory, secret),
    }).handle;
});
after(async () => {
    fake.close();
    service.close();
    await rm(directory, { recursive: true });
});

const call = (path: string, token: string, method = "GET") =>
    fetch(serviceUrl + path, { method, headers: { authorization: `Bearer ${token}` } });

async function consent(): Promise<{ id: string; cookie: string; body: string }> {
    const { url } = (await (await call("/agenda/connect", "ana", "POST")).json()) as { url: string };
    const state = new URL(url).searchParams.get("state") ?? "";
    const response = await fetch(`${serviceUrl}/agenda/callback?code=c&state=${encodeURIComponent(state)}`);
    const body = await response.text();
    return { id: /name="id" value="([^"]+)"/.exec(body)?.[1] ?? "", cookie: response.headers.getSetCookie()[0], body };
}

const confirm = (id: string, cookie: string) =>
    fetch(`${serviceUrl}/agenda/confirm`, {
        method: "POST",
        headers: { cookie: cookie.split(";")[0] },
        body: new URLSearchParams({ id }),
    });

const events = async () =>
    (await (await call("/agenda/events", "ana")).json()) as { connected: boolean; events: { title: string }[] };

describe("agenda", () => {
    it("refuses callers WorkAdventure does not recognise", async () => {
        assert.equal((await call("/agenda/events", "forged")).status, 401);
        assert.equal((await call("/agenda/events", "anonymous")).status, 401);
        assert.equal((await fetch(`${serviceUrl}/agenda/events`)).status, 401);
    });

    it("answers the browser's preflight for the world only", async () => {
        const response = await fetch(`${serviceUrl}/agenda/events`, { method: "OPTIONS" });
        assert.equal(response.status, 204);
        assert.equal(response.headers.get("access-control-allow-origin"), fakeUrl);
    });

    it("connects only once the person confirms, in the same browser", async () => {
        const { id, cookie, body } = await consent();
        assert.ok(body.includes("ana@gmail.com") && body.includes("ana@test.com"));
        assert.equal((await events()).connected, false);
        assert.equal((await confirm(id, "agenda=forged")).status, 400);
        assert.equal((await confirm(id, cookie)).status, 200);
        const after = await events();
        assert.equal(after.connected, true);
        assert.equal(after.events[0].title, "Daily");
    });

    it("stores the Google token encrypted", async () => {
        const stored = await readFile(join(directory, "calendars.json"), "utf8");
        assert.ok(stored.includes("ana@gmail.com"));
        assert.ok(!stored.includes("refresh-secret"));
    });

    it("forgets a connection Google revoked, and one the person removes", async () => {
        grantRevoked = true;
        assert.equal((await events()).connected, false);
        grantRevoked = false;
        const { id, cookie } = await consent();
        await confirm(id, cookie);
        await call("/agenda/disconnect", "ana", "POST");
        assert.equal((await events()).connected, false);
    });
});

describe("events", () => {
    const at = { start: { dateTime: "2030-01-01T10:00:00Z" }, end: { dateTime: "2030-01-01T11:00:00Z" } };

    it("drops what is not a meeting of the person", () => {
        const items = [
            { id: "cancelled", status: "cancelled", ...at },
            { id: "declined", attendees: [{ self: true, responseStatus: "declined" }], ...at },
            { id: "place", eventType: "workingLocation", ...at },
        ];
        assert.deepEqual(toAgendaEvents(items, "https://work.test"), []);
    });

    it("marks who is busy and where the meeting is", () => {
        const [free, meet, office, day] = toAgendaEvents(
            [
                { id: "free", transparency: "transparent", ...at },
                { id: "meet", hangoutLink: "https://meet.google.com/abc", ...at },
                {
                    id: "office",
                    location: "https://work.test/_/global/map",
                    hangoutLink: "https://meet.google.com/x",
                    ...at,
                },
                { id: "day", start: { date: "2030-01-01" }, end: { date: "2030-01-02" } },
            ],
            "https://work.test",
        );
        assert.equal(free.busy, false);
        assert.deepEqual([meet.busy, meet.joinUrl, meet.isWorkAdventure], [true, "https://meet.google.com/abc", false]);
        assert.deepEqual([office.joinUrl, office.isWorkAdventure], ["https://work.test/_/global/map", true]);
        assert.deepEqual([day.allDay, day.busy], [true, false]);
    });
});
