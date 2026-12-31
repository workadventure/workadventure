import { z } from "zod";

const REQUEST_TIMEOUT_MS = 5_000;
// ponytail: MAS keeps the expired sessions, one a day for the pushers that share a Redis. Revoke them if they pile up.
const ACCESS_TOKEN_TTL_SECONDS = 24 * 60 * 60;
// Always the same device: MAS keeps it as long as one session uses it, so a new token does not disturb the previous one.
const DEVICE_ID = "WORKADVENTURE_PUSHER";

const TokenResponse = z.object({ access_token: z.string() });
const UserResponse = z.object({ data: z.object({ id: z.string() }) });
const PersonalSessionResponse = z.object({
    data: z.object({ attributes: z.object({ access_token: z.string() }) }),
});

export class MasAdminApiError extends Error {
    /**
     * @param status HTTP status of the answer, undefined when MAS did not answer.
     */
    constructor(
        message: string,
        public readonly status: number | undefined,
        options?: ErrorOptions,
    ) {
        super(message, options);
        this.name = "MasAdminApiError";
    }
}

/**
 * Admin API of the Matrix Authentication Service (MAS), which issues the tokens of the homeserver.
 * See https://element-hq.github.io/matrix-authentication-service/topics/admin-api.html
 */
export class MasAdminApi {
    /**
     * @param baseUri URL of a MAS listener that serves both the "adminapi" and "oauth" resources, with a trailing slash.
     */
    constructor(
        private readonly baseUri: string,
        private readonly clientId: string,
        private readonly clientSecret: string,
    ) {}

    /**
     * Issues an access token that acts as this user on the homeserver, with the rights of a Synapse administrator.
     */
    public async issueSynapseAdminToken(username: string): Promise<string> {
        const authorization = `Bearer ${await this.getAdminApiToken()}`;

        const user = await this.request(
            `api/admin/v1/users/by-username/${encodeURIComponent(username)}`,
            { headers: { Authorization: authorization } },
            UserResponse,
        );

        const session = await this.request(
            "api/admin/v1/personal-sessions",
            {
                method: "POST",
                headers: { Authorization: authorization, "Content-Type": "application/json" },
                body: JSON.stringify({
                    actor_user_id: user.data.id,
                    human_name: "WorkAdventure pusher",
                    // Synapse fails to send a message with a token that has no device.
                    scope: `urn:matrix:client:api:* urn:matrix:client:device:${DEVICE_ID} urn:synapse:admin:*`,
                    expires_in: ACCESS_TOKEN_TTL_SECONDS,
                }),
            },
            PersonalSessionResponse,
        );

        return session.data.attributes.access_token;
    }

    private async getAdminApiToken(): Promise<string> {
        // MAS does not decode the credentials: percent-encoding them, as RFC 6749 asks, breaks a secret with a "+" or a "/".
        const credentials = `${this.clientId}:${this.clientSecret}`;
        const response = await this.request(
            "oauth2/token",
            {
                method: "POST",
                headers: { Authorization: `Basic ${Buffer.from(credentials).toString("base64")}` },
                body: new URLSearchParams({ grant_type: "client_credentials", scope: "urn:mas:admin" }),
            },
            TokenResponse,
        );
        return response.access_token;
    }

    // fetch rather than axios: the errors of axios carry the request, so logging one would log the client secret.
    private async request<T>(path: string, init: RequestInit, schema: z.ZodType<T>): Promise<T> {
        const name = `${init.method ?? "GET"} ${this.baseUri}${path}`;
        let response: Response;
        try {
            response = await fetch(this.baseUri + path, { ...init, signal: AbortSignal.timeout(REQUEST_TIMEOUT_MS) });
        } catch (error) {
            throw new MasAdminApiError(`MAS did not answer to ${name}`, undefined, { cause: error });
        }
        if (!response.ok) {
            throw new MasAdminApiError(
                `MAS answered ${response.status} to ${name}: ${await response.text()}`,
                response.status,
            );
        }
        return schema.parse(await response.json());
    }
}
