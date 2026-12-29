import { createHash, randomBytes } from "node:crypto";
import type { IncomingMessage, ServerResponse } from "node:http";
import { readForm } from "../http.ts";
import { parseCookies, safeEqual, seal, unseal } from "../session.ts";
import { escapeHtml, page } from "../views.ts";
import { toAgendaEvents } from "./events.ts";
import { GrantRevokedError, type GoogleCalendar } from "./google.ts";
import type { Connection, ConnectionStore } from "./store.ts";

export interface AgendaOptions {
    panelUrl: string;
    worldUrl: string;
    sessionSecret: string;
    google: GoogleCalendar;
    store: ConnectionStore;
}

const CONSENT_SECONDS = 600;
const IDENTITY_CACHE_MS = 5 * 60_000;
const DAYS_AHEAD = 8;

export function createAgendaHandler(options: AgendaOptions) {
    const { panelUrl, worldUrl, sessionSecret, google, store } = options;
    const secure = panelUrl.startsWith("https://");
    const cookieName = secure ? "__Host-agenda" : "agenda";
    const redirectUri = `${panelUrl}/agenda/callback`;
    const worldOrigin = new URL(worldUrl).origin;
    const identities = new Map<string, { email: string; expiresAt: number }>();
    /** Consents waiting for the person to confirm. Lost on a restart, which only means connecting again. */
    const pending = new Map<string, { email: string; connection: Connection; expiresAt: number }>();

    const cookie = (value: string, maxAge: number): string =>
        `${cookieName}=${value}; Path=/; HttpOnly; SameSite=Lax; Max-Age=${maxAge}${secure ? "; Secure" : ""}`;

    /**
     * Who is calling: WorkAdventure is asked about the caller's own token, so this service holds none of its
     * secrets, and someone disabled in Keycloak is refused there.
     */
    async function identify(req: IncomingMessage): Promise<string | undefined> {
        const token = /^Bearer (\S+)$/.exec(req.headers.authorization ?? "")?.[1];
        if (!token) {
            return undefined;
        }
        const key = createHash("sha256").update(token).digest("hex");
        const cached = identities.get(key);
        if (cached && cached.expiresAt > Date.now()) {
            return cached.email;
        }
        const query = new URLSearchParams({ token, playUri: `${worldUrl}/_/global/agenda/map.json` });
        const response = await fetch(`${worldUrl}/me?${query}`, { signal: AbortSignal.timeout(20_000) });
        if (!response.ok) {
            return undefined;
        }
        const me = (await response.json()) as { email?: string; sub?: string };
        // "sub" comes from the OpenID provider: it is absent for an anonymous visitor.
        if (!me.sub || !me.email?.includes("@")) {
            return undefined;
        }
        const email = me.email.toLowerCase();
        for (const [hash, identity] of identities) {
            if (identity.expiresAt <= Date.now()) {
                identities.delete(hash);
            }
        }
        identities.set(key, { email, expiresAt: Date.now() + IDENTITY_CACHE_MS });
        return email;
    }

    function json(res: ServerResponse, status: number, body: unknown): void {
        res.writeHead(status, { "content-type": "application/json" });
        res.end(JSON.stringify(body));
    }

    function html(res: ServerResponse, status: number, title: string, body: string, cookies: string[] = []): void {
        res.writeHead(status, { "content-type": "text/html; charset=utf-8", "set-cookie": cookies });
        res.end(page(title, `<h1>${escapeHtml(title)}</h1>${body}`));
    }

    function failure(res: ServerResponse, text: string): void {
        html(res, 400, "Não foi possível conectar", `<p>${escapeHtml(text)}</p>`);
    }

    async function callback(res: ServerResponse, url: URL): Promise<void> {
        const state = unseal<{ email: string; verifier: string }>(
            sessionSecret,
            "google",
            url.searchParams.get("state") ?? undefined,
        );
        const code = url.searchParams.get("code");
        if (!state || !code) {
            failure(res, "O pedido expirou ou foi cancelado. Feche esta janela e tente de novo.");
            return;
        }
        const connection = await google.exchange(code, redirectUri, state.verifier);
        if (!connection) {
            failure(res, "A permissão de ver a agenda não foi marcada. Feche esta janela e tente de novo.");
            return;
        }
        for (const [id, entry] of pending) {
            if (entry.expiresAt <= Date.now()) {
                pending.delete(id);
            }
        }
        const id = randomBytes(24).toString("base64url");
        pending.set(id, { email: state.email, connection, expiresAt: Date.now() + CONSENT_SECONDS * 1000 });
        // A consent link can be sent to someone else: they must see whose office account would read their calendar.
        html(
            res,
            200,
            "Confirmar a conexão",
            `<p>A agenda de <strong>${escapeHtml(connection.account)}</strong> poderá ser lida pelo usuário
<strong>${escapeHtml(state.email)}</strong> do escritório virtual.</p>
<p>Se este não é o seu usuário, feche esta janela.</p>
<form method="post" action="/agenda/confirm"><input type="hidden" name="id" value="${id}"><button>Confirmar</button></form>`,
            [cookie(seal(sessionSecret, "confirm", id, CONSENT_SECONDS), CONSENT_SECONDS)],
        );
    }

    async function confirm(req: IncomingMessage, res: ServerResponse): Promise<void> {
        const id = (await readForm(req)).get("id") ?? "";
        const bound = unseal<string>(sessionSecret, "confirm", parseCookies(req.headers.cookie)[cookieName]);
        const entry = pending.get(id);
        if (!entry || entry.expiresAt <= Date.now() || !bound || !safeEqual(bound, id)) {
            failure(res, "O pedido expirou. Feche esta janela e tente de novo.");
            return;
        }
        pending.delete(id);
        await store.set(entry.email, entry.connection);
        html(res, 200, "Agenda conectada", "<p>Pode fechar esta janela e voltar ao escritório.</p>", [cookie("", 0)]);
    }

    async function events(res: ServerResponse, email: string): Promise<void> {
        const connection = await store.get(email);
        if (!connection) {
            json(res, 200, { connected: false, events: [] });
            return;
        }
        const now = new Date();
        try {
            const items = await google.events(
                connection.refreshToken,
                now,
                new Date(now.getTime() + DAYS_AHEAD * 24 * 3600_000),
            );
            json(res, 200, { connected: true, account: connection.account, events: toAgendaEvents(items, worldUrl) });
        } catch (error) {
            if (!(error instanceof GrantRevokedError)) {
                throw error;
            }
            await store.delete(email);
            json(res, 200, { connected: false, events: [] });
        }
    }

    async function disconnect(email: string): Promise<void> {
        const connection = await store.get(email);
        if (connection) {
            await store.delete(email);
            await google.revoke(connection.refreshToken).catch((error: unknown) => {
                console.warn("Could not revoke the Google token", error);
            });
        }
    }

    /** The routes called by the module, from the world's origin. */
    async function api(req: IncomingMessage, res: ServerResponse, path: string): Promise<void> {
        res.setHeader("access-control-allow-origin", worldOrigin);
        res.setHeader("vary", "origin");
        if (req.method === "OPTIONS") {
            res.writeHead(204, {
                "access-control-allow-methods": "GET, POST",
                "access-control-allow-headers": "authorization",
                "access-control-max-age": "600",
            });
            res.end();
            return;
        }
        const email = await identify(req);
        if (!email) {
            json(res, 401, { error: "unauthorized" });
            return;
        }
        if (req.method === "GET" && path === "/agenda/events") {
            await events(res, email);
        } else if (req.method === "POST" && path === "/agenda/connect") {
            const verifier = randomBytes(32).toString("base64url");
            const state = seal(sessionSecret, "google", { email, verifier }, CONSENT_SECONDS);
            const challenge = createHash("sha256").update(verifier).digest("base64url");
            json(res, 200, { url: google.consentUrl(redirectUri, state, challenge) });
        } else if (req.method === "POST" && path === "/agenda/disconnect") {
            await disconnect(email);
            json(res, 200, { connected: false });
        } else {
            json(res, 404, { error: "not found" });
        }
    }

    return {
        disconnect,
        async handle(req: IncomingMessage, res: ServerResponse, url: URL): Promise<void> {
            if (req.method === "GET" && url.pathname === "/agenda/callback") {
                await callback(res, url);
            } else if (req.method === "POST" && url.pathname === "/agenda/confirm") {
                await confirm(req, res);
            } else {
                await api(req, res, url.pathname);
            }
        },
    };
}

export type AgendaHandler = ReturnType<typeof createAgendaHandler>;
