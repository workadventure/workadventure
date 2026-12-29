import assert from "node:assert/strict";
import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { after, before, beforeEach, describe, it } from "node:test";
import { createHandler } from "../src/app.ts";
import type { Config } from "../src/config.ts";
import { DuplicateEmailError, type Directory, type Person } from "../src/keycloak.ts";
import { csrfToken, seal } from "../src/session.ts";

const ME = "11111111-1111-1111-1111-111111111111";
const OTHER = "22222222-2222-2222-2222-222222222222";
const secret = "test-secret-with-at-least-32-characters";

let people: Person[];
let calls: string[];
const directory: Directory = {
    list: () => Promise.resolve(people),
    get: (id) => Promise.resolve(people.find((person) => person.id === id)),
    create: (email) => {
        if (people.some((person) => person.email === email)) {
            return Promise.reject(new DuplicateEmailError(email));
        }
        calls.push(`create ${email}`);
        return Promise.resolve(OTHER);
    },
    sendInvite: (id) => Promise.resolve(void calls.push(`invite ${id}`)),
    setEnabled: (id, enabled) => Promise.resolve(void calls.push(`enabled ${id} ${enabled}`)),
    setProfile: (id, profile) => Promise.resolve(void calls.push(`profile ${id} ${profile}`)),
};

const config: Config = {
    port: 0,
    panelUrl: "http://painel.test",
    worldUrl: "http://work.test",
    keycloakUrl: "http://auth.test",
    realm: "workadventure",
    clientId: "painel",
    clientSecret: "x",
    sessionSecret: secret,
};

let server: Server;
let base: string;
const session = (id = ME) => seal(secret, "session", id, 60);

function post(path: string, form: Record<string, string>, cookie = session(), csrf = csrfToken(secret, cookie)) {
    return fetch(base + path, {
        method: "POST",
        redirect: "manual",
        headers: { cookie: `painel=${cookie}` },
        body: new URLSearchParams({ csrf, ...form }),
    });
}

before(async () => {
    const handler = createHandler(config, directory);
    server = createServer((req, res) => void handler(req, res));
    await new Promise<void>((resolve) => server.listen(0, resolve));
    base = `http://localhost:${(server.address() as AddressInfo).port}`;
});
after(() => server.close());
beforeEach(() => {
    calls = [];
    people = [
        { id: ME, email: "eu@test.com", name: "Eu", profile: "admin", status: "active" },
        { id: OTHER, email: "ana@test.com", name: "<script>Ana</script>", profile: "member", status: "pending" },
    ];
});

describe("access", () => {
    it("sends a visitor without a session to Keycloak", async () => {
        const response = await fetch(base, { redirect: "manual" });
        assert.equal(response.status, 303);
        assert.match(
            response.headers.get("location") ?? "",
            /^http:\/\/auth\.test\/realms\/workadventure\/.*code_challenge=/,
        );
    });

    it("refuses someone who is not an administrator", async () => {
        const response = await fetch(base, { headers: { cookie: `painel=${session(OTHER)}` } });
        assert.equal(response.status, 403);
    });

    it("refuses an administrator who was disabled, even with a valid session", async () => {
        people[0].status = "disabled";
        assert.equal((await post(`/users/${OTHER}/disable`, {})).status, 403);
        assert.deepEqual(calls, []);
    });

    it("refuses a forged session", async () => {
        const forged = seal("another-secret-with-32-characters!!", "session", ME, 60);
        assert.equal((await post(`/users/${OTHER}/disable`, {}, forged)).status, 401);
        assert.deepEqual(calls, []);
    });

    it("refuses a form without the right token", async () => {
        assert.equal((await post(`/users/${OTHER}/disable`, {}, session(), "wrong")).status, 403);
        assert.deepEqual(calls, []);
    });
});

describe("people", () => {
    it("lists them with their names escaped", async () => {
        const body = await (await fetch(base, { headers: { cookie: `painel=${session()}` } })).text();
        assert.ok(body.includes("ana@test.com"));
        assert.ok(!body.includes("<script>"));
    });

    it("creates and invites", async () => {
        const response = await post("/users", {
            firstName: "Bia",
            lastName: "Lima",
            email: "Bia@Test.com",
            profile: "editor",
        });
        assert.equal(response.headers.get("location"), "/?m=invited");
        assert.deepEqual(calls, ["create bia@test.com", `invite ${OTHER}`]);
    });

    it("reports a repeated e-mail and invalid data", async () => {
        const data = { firstName: "Ana", lastName: "Silva", profile: "member" };
        assert.equal(
            (await post("/users", { ...data, email: "ana@test.com" })).headers.get("location"),
            "/?m=duplicate",
        );
        assert.equal((await post("/users", { ...data, email: "ana" })).headers.get("location"), "/?m=invalid");
        assert.deepEqual(calls, []);
    });

    it("disables and changes the profile of another person", async () => {
        await post(`/users/${OTHER}/disable`, {});
        await post(`/users/${OTHER}/profile`, { profile: "editor" });
        assert.deepEqual(calls, [`enabled ${OTHER} false`, `profile ${OTHER} editor`]);
    });

    it("never lets an administrator disable or demote themselves", async () => {
        assert.equal((await post(`/users/${ME}/disable`, {})).headers.get("location"), "/?m=self");
        assert.equal((await post(`/users/${ME}/profile`, { profile: "member" })).headers.get("location"), "/?m=self");
        assert.deepEqual(calls, []);
    });
});
