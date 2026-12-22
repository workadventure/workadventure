import type { Config } from "./config.ts";

export type Profile = "admin" | "editor" | "member";
export type Status = "active" | "pending" | "disabled";

export interface Person {
    id: string;
    email: string;
    name: string;
    profile: Profile;
    status: Status;
}

export interface Directory {
    list(): Promise<Person[]>;
    get(id: string): Promise<Person | undefined>;
    create(email: string, firstName: string, lastName: string, profile: Profile): Promise<string>;
    sendInvite(id: string): Promise<void>;
    setEnabled(id: string, enabled: boolean): Promise<void>;
    setProfile(id: string, profile: Profile): Promise<void>;
}

export class DuplicateEmailError extends Error {}

interface Role {
    id: string;
    name: string;
}

interface UserRepresentation {
    id: string;
    username: string;
    email?: string;
    firstName?: string;
    lastName?: string;
    enabled: boolean;
    requiredActions?: string[];
}

/** The realm roles the panel manages. Keycloak's other roles are never touched. */
const MANAGED_ROLES = ["admin", "editor"];
const INVITE_LIFESPAN_SECONDS = 3 * 24 * 3600;

export class KeycloakDirectory implements Directory {
    private readonly config: Config;
    private token: { value: string; expiresAt: number } | undefined;

    constructor(config: Config) {
        this.config = config;
    }

    async list(): Promise<Person[]> {
        // A small team: one page is enough, and the service account is not a user of this listing.
        const users = await this.json<UserRepresentation[]>("GET", "/users?max=200&briefRepresentation=false");
        const people = await Promise.all(users.map((user) => this.toPerson(user)));
        return people.sort((a, b) => a.name.localeCompare(b.name, "pt-BR"));
    }

    async get(id: string): Promise<Person | undefined> {
        const response = await this.request("GET", `/users/${id}`);
        if (response.status === 404) {
            return undefined;
        }
        await assertOk(response);
        return this.toPerson((await response.json()) as UserRepresentation);
    }

    async create(email: string, firstName: string, lastName: string, profile: Profile): Promise<string> {
        const response = await this.request("POST", "/users", {
            username: email,
            email,
            firstName,
            lastName,
            enabled: true,
            requiredActions: ["UPDATE_PASSWORD", "VERIFY_EMAIL"],
        });
        if (response.status === 409) {
            throw new DuplicateEmailError(email);
        }
        await assertOk(response);
        const id = response.headers.get("location")?.split("/").pop();
        if (!id) {
            throw new Error("Keycloak did not return the id of the new user");
        }
        await this.setProfile(id, profile);
        return id;
    }

    async sendInvite(id: string): Promise<void> {
        const user = await this.json<UserRepresentation>("GET", `/users/${id}`);
        const actions = user.requiredActions?.length ? user.requiredActions : ["UPDATE_PASSWORD"];
        const query = new URLSearchParams({
            client_id: this.config.clientId,
            redirect_uri: `${this.config.worldUrl}/`,
            lifespan: String(INVITE_LIFESPAN_SECONDS),
        });
        await assertOk(await this.request("PUT", `/users/${id}/execute-actions-email?${query}`, actions));
    }

    async setEnabled(id: string, enabled: boolean): Promise<void> {
        // Sent back whole: Keycloak validates the profile of a partial update and can drop the other fields.
        const user = await this.json<UserRepresentation>("GET", `/users/${id}`);
        await assertOk(await this.request("PUT", `/users/${id}`, { ...user, enabled }));
        if (!enabled) {
            await assertOk(await this.request("POST", `/users/${id}/logout`));
        }
    }

    async setProfile(id: string, profile: Profile): Promise<void> {
        const path = `/users/${id}/role-mappings/realm`;
        const current = await this.json<Role[]>("GET", path);
        const unwanted = current.filter((role) => MANAGED_ROLES.includes(role.name) && role.name !== profile);
        if (unwanted.length) {
            await assertOk(await this.request("DELETE", path, unwanted));
        }
        if (profile !== "member" && !current.some((role) => role.name === profile)) {
            const role = (await this.json<Role[]>("GET", `${path}/available`)).find((r) => r.name === profile);
            if (!role) {
                throw new Error(`The role "${profile}" does not exist or cannot be assigned`);
            }
            await assertOk(await this.request("POST", path, [role]));
        }
    }

    private async toPerson(user: UserRepresentation): Promise<Person> {
        const roles = (await this.json<Role[]>("GET", `/users/${user.id}/role-mappings/realm`)).map((r) => r.name);
        return {
            id: user.id,
            email: user.email ?? user.username,
            name: [user.firstName, user.lastName].filter(Boolean).join(" ") || user.username,
            profile: roles.includes("admin") ? "admin" : roles.includes("editor") ? "editor" : "member",
            status: !user.enabled ? "disabled" : user.requiredActions?.length ? "pending" : "active",
        };
    }

    private async json<T>(method: string, path: string): Promise<T> {
        const response = await this.request(method, path);
        await assertOk(response);
        return (await response.json()) as T;
    }

    private async request(method: string, path: string, body?: unknown): Promise<Response> {
        const token = await this.serviceToken();
        return fetch(`${this.config.keycloakUrl}/admin/realms/${this.config.realm}${path}`, {
            method,
            headers: {
                authorization: `Bearer ${token}`,
                ...(body === undefined ? {} : { "content-type": "application/json" }),
            },
            body: body === undefined ? undefined : JSON.stringify(body),
            signal: AbortSignal.timeout(20_000),
        });
    }

    private async serviceToken(): Promise<string> {
        if (this.token && this.token.expiresAt > Date.now()) {
            return this.token.value;
        }
        const response = await fetch(
            `${this.config.keycloakUrl}/realms/${this.config.realm}/protocol/openid-connect/token`,
            {
                method: "POST",
                body: new URLSearchParams({
                    grant_type: "client_credentials",
                    client_id: this.config.clientId,
                    client_secret: this.config.clientSecret,
                }),
                signal: AbortSignal.timeout(20_000),
            },
        );
        await assertOk(response);
        const data = (await response.json()) as { access_token: string; expires_in: number };
        this.token = { value: data.access_token, expiresAt: Date.now() + (data.expires_in - 30) * 1000 };
        return data.access_token;
    }
}

async function assertOk(response: Response): Promise<void> {
    if (!response.ok) {
        const detail = (await response.text()).slice(0, 300);
        throw new Error(`Keycloak answered ${response.status} to ${new URL(response.url).pathname}: ${detail}`);
    }
}
