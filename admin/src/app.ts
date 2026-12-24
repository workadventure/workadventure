import { createHash, randomBytes } from "node:crypto";
import type { IncomingMessage, ServerResponse } from "node:http";
import type { AgendaHandler } from "./agenda/routes.ts";
import type { Config } from "./config.ts";
import { readForm } from "./http.ts";
import { DuplicateEmailError, type Directory, type Profile } from "./keycloak.ts";
import { csrfToken, parseCookies, safeEqual, seal, unseal } from "./session.ts";
import { escapeHtml, page, peoplePage } from "./views.ts";

const SESSION_SECONDS = 3600;
const USER_ROUTE =
    /^\/users\/([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})\/(invite|disable|enable|profile)$/;
const EMAIL = /^[^\s@<>"']+@[^\s@<>"']+\.[^\s@<>"']+$/;

export function createHandler(config: Config, directory: Directory, agenda?: AgendaHandler) {
    const secure = config.panelUrl.startsWith("https://");
    const sessionCookie = secure ? "__Host-painel" : "painel";
    const loginCookie = secure ? "__Host-painel-login" : "painel-login";
    const oidc = `${config.keycloakUrl}/realms/${config.realm}/protocol/openid-connect`;
    const redirectUri = `${config.panelUrl}/callback`;

    const cookie = (name: string, value: string, maxAge: number): string =>
        `${name}=${value}; Path=/; HttpOnly; SameSite=Lax; Max-Age=${maxAge}${secure ? "; Secure" : ""}`;

    function redirect(res: ServerResponse, location: string, cookies: string[] = []): void {
        res.writeHead(303, { location, "set-cookie": cookies });
        res.end();
    }

    function html(res: ServerResponse, status: number, body: string): void {
        res.writeHead(status, { "content-type": "text/html; charset=utf-8" });
        res.end(body);
    }

    function notice(res: ServerResponse, status: number, title: string, text: string): void {
        html(
            res,
            status,
            page(title, `<h1>${escapeHtml(title)}</h1><p>${escapeHtml(text)}</p><p><a href="/login">Entrar</a></p>`),
        );
    }

    function login(res: ServerResponse): void {
        const state = randomBytes(16).toString("base64url");
        const verifier = randomBytes(32).toString("base64url");
        const query = new URLSearchParams({
            client_id: config.clientId,
            response_type: "code",
            scope: "openid email",
            redirect_uri: redirectUri,
            state,
            code_challenge: createHash("sha256").update(verifier).digest("base64url"),
            code_challenge_method: "S256",
        });
        redirect(res, `${oidc}/auth?${query}`, [
            cookie(loginCookie, seal(config.sessionSecret, "login", { state, verifier }, 600), 600),
        ]);
    }

    async function callback(res: ServerResponse, url: URL, cookies: Record<string, string>): Promise<void> {
        const pending = unseal<{ state: string; verifier: string }>(
            config.sessionSecret,
            "login",
            cookies[loginCookie],
        );
        const code = url.searchParams.get("code");
        if (!pending || !code || !safeEqual(url.searchParams.get("state") ?? "", pending.state)) {
            notice(res, 400, "Login expirado", "Tente entrar de novo.");
            return;
        }
        const tokenResponse = await fetch(`${oidc}/token`, {
            method: "POST",
            body: new URLSearchParams({
                grant_type: "authorization_code",
                client_id: config.clientId,
                client_secret: config.clientSecret,
                code,
                redirect_uri: redirectUri,
                code_verifier: pending.verifier,
            }),
            signal: AbortSignal.timeout(20_000),
        });
        if (!tokenResponse.ok) {
            throw new Error(`Token exchange failed with status ${tokenResponse.status}`);
        }
        const { access_token: accessToken } = (await tokenResponse.json()) as { access_token: string };
        const userInfoResponse = await fetch(`${oidc}/userinfo`, {
            headers: { authorization: `Bearer ${accessToken}` },
            signal: AbortSignal.timeout(20_000),
        });
        if (!userInfoResponse.ok) {
            throw new Error(`Userinfo failed with status ${userInfoResponse.status}`);
        }
        const { sub } = (await userInfoResponse.json()) as { sub: string };
        if (!(await isAdmin(sub))) {
            notice(res, 403, "Sem permissão", "Só administradores usam este painel.");
            return;
        }
        redirect(res, "/", [
            cookie(sessionCookie, seal(config.sessionSecret, "session", sub, SESSION_SECONDS), SESSION_SECONDS),
            cookie(loginCookie, "", 0),
        ]);
    }

    /** Asked on every request, so that removing someone's admin profile takes effect at once. */
    async function isAdmin(id: string): Promise<boolean> {
        const person = await directory.get(id);
        return person?.profile === "admin" && person.status !== "disabled";
    }

    async function invite(form: URLSearchParams): Promise<string> {
        const firstName = form.get("firstName")?.trim() ?? "";
        const lastName = form.get("lastName")?.trim() ?? "";
        const email = form.get("email")?.trim().toLowerCase() ?? "";
        const profile = asProfile(form.get("profile"));
        if (
            !firstName ||
            !lastName ||
            firstName.length > 60 ||
            lastName.length > 60 ||
            email.length > 120 ||
            !EMAIL.test(email) ||
            !profile
        ) {
            return "invalid";
        }
        let id: string;
        try {
            id = await directory.create(email, firstName, lastName, profile);
        } catch (error) {
            if (error instanceof DuplicateEmailError) {
                return "duplicate";
            }
            throw error;
        }
        try {
            await directory.sendInvite(id);
        } catch (error) {
            console.error("The invitation e-mail could not be sent", error);
            return "email-failed";
        }
        return "invited";
    }

    async function userAction(me: string, id: string, action: string, form: URLSearchParams): Promise<string> {
        if (id === me) {
            return "self";
        }
        if (action === "invite") {
            await directory.sendInvite(id);
            return "resent";
        }
        if (action === "profile") {
            const profile = asProfile(form.get("profile"));
            if (!profile) {
                return "invalid";
            }
            await directory.setProfile(id, profile);
            return "profile";
        }
        await directory.setEnabled(id, action === "enable");
        if (action === "disable" && agenda) {
            const person = await directory.get(id);
            if (person) {
                await agenda.disconnect(person.email);
            }
        }
        return action === "enable" ? "enabled" : "disabled";
    }

    async function route(req: IncomingMessage, res: ServerResponse): Promise<void> {
        const url = new URL(req.url ?? "/", config.panelUrl);
        const cookies = parseCookies(req.headers.cookie);

        if (req.method === "GET" && url.pathname === "/health") {
            res.end("ok");
            return;
        }
        if (agenda && url.pathname.startsWith("/agenda/")) {
            await agenda.handle(req, res, url);
            return;
        }
        if (req.method === "GET" && url.pathname === "/login") {
            login(res);
            return;
        }
        if (req.method === "GET" && url.pathname === "/callback") {
            await callback(res, url, cookies);
            return;
        }

        const session = cookies[sessionCookie];
        const me = unseal<string>(config.sessionSecret, "session", session);
        if (!session || !me) {
            if (req.method === "GET" && url.pathname === "/") {
                login(res);
            } else {
                notice(res, 401, "Sessão expirada", "Entre de novo para continuar.");
            }
            return;
        }
        if (!(await isAdmin(me))) {
            notice(res, 403, "Sem permissão", "Só administradores usam este painel.");
            return;
        }

        const csrf = csrfToken(config.sessionSecret, session);
        if (req.method === "GET" && url.pathname === "/") {
            html(res, 200, peoplePage(await directory.list(), me, csrf, url.searchParams.get("m")));
            return;
        }
        if (req.method !== "POST") {
            notice(res, 404, "Página não encontrada", "O endereço não existe.");
            return;
        }
        const form = await readForm(req);
        if (!safeEqual(form.get("csrf") ?? "", csrf)) {
            notice(res, 403, "Pedido recusado", "Recarregue a página e tente de novo.");
            return;
        }
        if (url.pathname === "/logout") {
            const query = new URLSearchParams({
                client_id: config.clientId,
                post_logout_redirect_uri: `${config.panelUrl}/login`,
            });
            redirect(res, `${oidc}/logout?${query}`, [cookie(sessionCookie, "", 0)]);
            return;
        }
        const match = USER_ROUTE.exec(url.pathname);
        if (url.pathname !== "/users" && !match) {
            notice(res, 404, "Página não encontrada", "O endereço não existe.");
            return;
        }
        let result: string;
        try {
            result = match ? await userAction(me, match[1], match[2], form) : await invite(form);
        } catch (error) {
            console.error(`${url.pathname} failed`, error);
            result = "failed";
        }
        redirect(res, `/?m=${result}`);
    }

    return async (req: IncomingMessage, res: ServerResponse): Promise<void> => {
        res.setHeader("cache-control", "no-store");
        res.setHeader("x-content-type-options", "nosniff");
        res.setHeader("referrer-policy", "same-origin");
        // Signing out posts to this panel, which redirects to Keycloak: form-action has to allow both.
        res.setHeader(
            "content-security-policy",
            `default-src 'none'; style-src 'unsafe-inline'; form-action 'self' ${new URL(config.keycloakUrl).origin}; frame-ancestors 'none'; base-uri 'none'`,
        );
        try {
            await route(req, res);
        } catch (error) {
            console.error(`${req.method} ${req.url?.split("?")[0]} failed`, error);
            if (!res.headersSent) {
                notice(res, 500, "Algo deu errado", "Tente de novo em instantes.");
            }
        }
    };
}

function asProfile(value: string | null): Profile | undefined {
    return value === "admin" || value === "editor" || value === "member" ? value : undefined;
}
