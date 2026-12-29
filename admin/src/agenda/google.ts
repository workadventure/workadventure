export interface GoogleConfig {
    clientId: string;
    clientSecret: string;
    /** Overridden in tests only. */
    authUrl: string;
    tokenUrl: string;
    revokeUrl: string;
    apiUrl: string;
}

export interface GoogleEvent {
    id: string;
    status?: string;
    summary?: string;
    description?: string;
    location?: string;
    hangoutLink?: string;
    transparency?: string;
    eventType?: string;
    start?: { date?: string; dateTime?: string };
    end?: { date?: string; dateTime?: string };
    attendees?: { self?: boolean; responseStatus?: string }[];
    conferenceData?: { entryPoints?: { entryPointType?: string; uri?: string }[] };
}

/** The refresh token stopped working: the person has to connect again. */
export class GrantRevokedError extends Error {}

export const CALENDAR_SCOPE = "https://www.googleapis.com/auth/calendar.events.readonly";

export class GoogleCalendar {
    private readonly config: GoogleConfig;

    constructor(config: GoogleConfig) {
        this.config = config;
    }

    consentUrl(redirectUri: string, state: string, codeChallenge: string): string {
        const query = new URLSearchParams({
            client_id: this.config.clientId,
            redirect_uri: redirectUri,
            response_type: "code",
            scope: `openid email ${CALENDAR_SCOPE}`,
            access_type: "offline",
            // Without it, Google returns no refresh token to someone who had already agreed once.
            prompt: "consent select_account",
            state,
            code_challenge: codeChallenge,
            code_challenge_method: "S256",
        });
        return `${this.config.authUrl}?${query}`;
    }

    async exchange(
        code: string,
        redirectUri: string,
        codeVerifier: string,
    ): Promise<{ account: string; refreshToken: string } | undefined> {
        const data = await this.token({
            grant_type: "authorization_code",
            code,
            redirect_uri: redirectUri,
            code_verifier: codeVerifier,
        });
        // Google lets the person untick a permission on the consent screen.
        if (!data.refresh_token || !data.scope?.split(" ").includes(CALENDAR_SCOPE)) {
            return undefined;
        }
        // Received straight from Google over TLS, so its signature need not be checked.
        const payload = data.id_token?.split(".")[1];
        const claims = payload ? (JSON.parse(Buffer.from(payload, "base64url").toString()) as { email?: string }) : {};
        return { account: claims.email ?? "conta Google", refreshToken: data.refresh_token };
    }

    /** The events of the main calendar that end after `from` and start before `to`. */
    async events(refreshToken: string, from: Date, to: Date): Promise<GoogleEvent[]> {
        const { access_token: accessToken } = await this.token({
            grant_type: "refresh_token",
            refresh_token: refreshToken,
        });
        const query = new URLSearchParams({
            singleEvents: "true",
            orderBy: "startTime",
            timeMin: from.toISOString(),
            timeMax: to.toISOString(),
            maxResults: "250",
        });
        const response = await fetch(`${this.config.apiUrl}/calendars/primary/events?${query}`, {
            headers: { authorization: `Bearer ${accessToken}` },
            signal: AbortSignal.timeout(20_000),
        });
        if (!response.ok) {
            throw new Error(`Google Calendar answered ${response.status}: ${(await response.text()).slice(0, 300)}`);
        }
        return ((await response.json()) as { items?: GoogleEvent[] }).items ?? [];
    }

    async revoke(refreshToken: string): Promise<void> {
        await fetch(this.config.revokeUrl, {
            method: "POST",
            body: new URLSearchParams({ token: refreshToken }),
            signal: AbortSignal.timeout(20_000),
        });
    }

    private async token(
        parameters: Record<string, string>,
    ): Promise<{ access_token: string; refresh_token?: string; id_token?: string; scope?: string }> {
        const response = await fetch(this.config.tokenUrl, {
            method: "POST",
            body: new URLSearchParams({
                ...parameters,
                client_id: this.config.clientId,
                client_secret: this.config.clientSecret,
            }),
            signal: AbortSignal.timeout(20_000),
        });
        if (!response.ok) {
            const text = await response.text();
            if (text.includes("invalid_grant")) {
                throw new GrantRevokedError(text.slice(0, 300));
            }
            throw new Error(`Google token endpoint answered ${response.status}: ${text.slice(0, 300)}`);
        }
        return (await response.json()) as { access_token: string };
    }
}
