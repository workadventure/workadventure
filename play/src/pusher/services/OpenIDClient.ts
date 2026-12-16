import crypto from "crypto";
import type { Client, IntrospectionResponse, OpenIDCallbackChecks } from "openid-client";
import { Issuer, generators, custom } from "openid-client";
import { v4 } from "uuid";
import type { Request, Response } from "express";
import {
    OPID_CLIENT_ID,
    OPID_CLIENT_SECRET,
    OPID_CLIENT_ISSUER,
    OPID_CLIENT_REDIRECT_URL,
    OPID_USERNAME_CLAIM,
    OPID_LOCALE_CLAIM,
    OPID_SCOPE,
    OPID_PROMPT,
    OPID_ACCESS_TYPE,
    SECRET_KEY,
    OPID_TAGS_CLAIM,
    OPID_CLIENT_REDIRECT_LOGOUT_URL,
} from "../enums/EnvironmentVariable";

const OIDC_COOKIE_OPTIONS = {
    httpOnly: true,
    path: "/",
    sameSite: "lax" as const,
    maxAge: 10 * 60 * 1000,
};

custom.setHttpOptionsDefaults({
    timeout: 50000,
});

class OpenIDClient {
    private issuerPromise: Promise<Client> | null = null;
    private secret: string;

    constructor() {
        this.secret = crypto.createHash("sha256").update(String(SECRET_KEY)).digest("base64").substring(0, 32);
    }

    private initClient(): Promise<Client> {
        if (!this.issuerPromise) {
            this.issuerPromise = Issuer.discover(OPID_CLIENT_ISSUER)
                .then((issuer) => {
                    return new issuer.Client({
                        client_id: OPID_CLIENT_ID,
                        client_secret: OPID_CLIENT_SECRET,
                        redirect_uris: [OPID_CLIENT_REDIRECT_URL],
                        response_types: ["code"],
                    });
                })
                .catch((e) => {
                    // If this fails, let's try with only the openid-configuration configuration.
                    console.info(
                        "Failed to fetch OIDC configuration for both .well-known/openid-configuration and oauth-authorization-server. Trying .well-known/openid-configuration only.",
                    );
                    this.issuerPromise = Issuer.discover(OPID_CLIENT_ISSUER + "/.well-known/openid-configuration")
                        .then((issuer) => {
                            return new issuer.Client({
                                client_id: OPID_CLIENT_ID,
                                client_secret: OPID_CLIENT_SECRET,
                                redirect_uris: [OPID_CLIENT_REDIRECT_URL],
                                response_types: ["code"],
                            });
                        })
                        .catch((e) => {
                            this.issuerPromise = null;
                            throw e;
                        });
                    return this.issuerPromise;
                });
        }
        return this.issuerPromise;
    }

    public authorizationUrl(
        res: Response,
        playUri: string,
        req: Request,
        manuallyTriggered: "true" | undefined,
        chatRoomId: string | undefined,
        providerId: string | undefined,
        providerScopes: string[] | undefined,
        loginHint?: string,
        desktop?: "true",
    ): Promise<{ loginUri: string; state: string; codeVerifier: string }> {
        return this.initClient().then((client) => {
            if (!OPID_SCOPE.includes("email") || !OPID_SCOPE.includes("openid")) {
                throw new Error("Invalid scope, 'email' and 'openid' are required in OPID_SCOPE.");
            }

            const codeVerifier = generators.codeVerifier();
            // store the code_verifier in your framework's session mechanism, if it is a cookie based solution
            // it should be httpOnly (not readable by javascript) and encrypted.
            res.cookie("code_verifier", this.encrypt(codeVerifier), {
                ...OIDC_COOKIE_OPTIONS,
                secure: req.secure,
            });

            // We also store the state in cookies. The state should not be needed, except for older OpenID client servers that
            // don't understand PKCE
            const state = v4();
            res.cookie("oidc_state", state, {
                ...OIDC_COOKIE_OPTIONS,
                secure: req.secure,
            });

            const code_challenge = generators.codeChallenge(codeVerifier);

            const loginUri = client.authorizationUrl({
                scope: OPID_SCOPE,
                prompt: OPID_PROMPT,
                access_type: OPID_ACCESS_TYPE,
                state: state,
                //nonce: nonce,
                playUri,
                // Whether the login was triggered by clicking on the "sign in" button (in which case the user was
                // anonymous) or whether the login was triggered because user was not authenticated and authentication
                // is mandatory.
                manuallyTriggered,
                chatRoomId,
                providerId,
                providerScopes,
                // Standard OIDC: the provider pre-fills the email on its login page.
                login_hint: loginHint,
                // A sign-in from the desktop app: the WorkAdventure administration then answers "Anonymous"
                // with prompt=none (login_required), which /openid-callback hands back to the app.
                desktop,
                code_challenge,
                code_challenge_method: "S256",
            });
            return {
                loginUri,
                state,
                codeVerifier,
            };
        });
    }

    public getUserInfo(
        req: Request,
        res: Response,
        playUri: string,
        desktopTransaction?: {
            state: string;
            codeVerifier: string;
        },
    ): Promise<{
        tags: string[] | undefined;
        email: string;
        sub: string;
        access_token: string;
        encrypted_refresh_token: string | undefined;
        id_token: string | undefined;
        username: string;
        locale: string;
        matrix_url: string | undefined;
        matrix_identity_provider: string | undefined;
        matrix_local_part: string | undefined;
    }> {
        const fullUrl = req.url;
        const cookies = req.cookies;

        if (!desktopTransaction && typeof cookies?.code_verifier !== "string") {
            throw new Error("code verifier doesn't exist");
        }

        const code_verifier = desktopTransaction?.codeVerifier ?? this.decrypt(cookies.code_verifier);
        const state = desktopTransaction?.state ?? cookies.oidc_state;

        return this.initClient().then((client) => {
            const params = client.callbackParams(fullUrl);

            const checks: OpenIDCallbackChecks = {
                code_verifier,
            };

            if (state && params.state && typeof state === "string") {
                checks.state = state;
            }

            return client.callback(OPID_CLIENT_REDIRECT_URL, params, checks).then((tokenSet) => {
                res.clearCookie("code_verifier");
                res.clearCookie("oidc_state");

                return client
                    .userinfo(tokenSet, {
                        params: {
                            playUri,
                        },
                    })
                    .then((res) => {
                        return {
                            ...res,
                            email: res.email ?? "",
                            sub: res.sub,
                            access_token: tokenSet.access_token ?? "",
                            encrypted_refresh_token: tokenSet.refresh_token
                                ? this.encrypt(tokenSet.refresh_token)
                                : undefined,
                            id_token: tokenSet.id_token,
                            ...userClaims(res),
                            matrix_url: res.matrix_url as string | undefined,
                            matrix_identity_provider: res.matrix_identity_provider as string | undefined,
                            // Matrix localpart of the user, in the id_token when OPID_SCOPE includes "matrix"
                            // (WorkAdventure admin). Lets the chat login refuse a session of another account.
                            matrix_local_part: getMatrixLocalPart(
                                tokenSet.id_token ? tokenSet.claims().matrix_local_part : undefined,
                            ),
                        };
                    });
            });
        });
    }

    public async logoutUser(token: string, encryptedRefreshToken?: string): Promise<void> {
        const client = await this.initClient();
        if (!client.metadata.revocation_endpoint) {
            return;
        }
        await client.revoke(token);

        if (!encryptedRefreshToken) {
            return;
        }
        await client.revoke(this.decrypt(encryptedRefreshToken), "refresh_token").catch((err) => {
            console.warn("Could not revoke the OpenID Connect refresh token on logout", err);
        });
    }

    /**
     * The provider's sign-out (OpenID Connect RP-Initiated Logout), if it has one: it sends the user back to
     * /logout-callback with the state.
     */
    public async endSessionUrl(idTokenHint: string | undefined, state: string): Promise<string | undefined> {
        const client = await this.initClient();
        if (!client.issuer.metadata.end_session_endpoint) {
            return undefined;
        }
        return client.endSessionUrl({
            id_token_hint: idTokenHint,
            post_logout_redirect_uri: OPID_CLIENT_REDIRECT_LOGOUT_URL,
            state,
        });
    }

    public checkTokenAuth(token: string): Promise<IntrospectionResponse> {
        return this.initClient().then((client) => {
            return client.userinfo(token);
        });
    }

    public async checkTokenAuthWithRefresh(
        accessToken: string,
        encryptedRefreshToken: string | undefined,
    ): Promise<{
        userInfo: IntrospectionResponse;
        claims: ReturnType<typeof userClaims>;
        accessToken: string;
        encryptedRefreshToken: string | undefined;
        refreshed: boolean;
    }> {
        try {
            const userInfo = await this.checkTokenAuth(accessToken);
            return {
                userInfo,
                claims: userClaims(userInfo),
                accessToken,
                encryptedRefreshToken,
                refreshed: false,
            };
        } catch (err) {
            if (!encryptedRefreshToken || !isExpiredTokenError(err)) {
                throw err;
            }

            const client = await this.initClient();
            const tokenSet = await client.refresh(this.decrypt(encryptedRefreshToken));
            if (!tokenSet.access_token) {
                throw new Error("The OpenID Connect provider returned no access token when refreshing", {
                    cause: err,
                });
            }

            const userInfo = await this.checkTokenAuth(tokenSet.access_token);
            return {
                userInfo,
                claims: userClaims(userInfo),
                accessToken: tokenSet.access_token,
                encryptedRefreshToken: tokenSet.refresh_token
                    ? this.encrypt(tokenSet.refresh_token)
                    : encryptedRefreshToken,
                refreshed: true,
            };
        }
    }

    private encrypt(text: string): string {
        const iv = crypto.randomBytes(16);
        // @ts-ignore Required because of a bug in svelte-check that is typechecking pusher for some reason
        const cipher = crypto.createCipheriv("aes-256-cbc", Buffer.from(this.secret), iv);
        let encrypted = cipher.update(text);
        // @ts-ignore Required because of a bug in svelte-check that is typechecking pusher for some reason
        encrypted = Buffer.concat([encrypted, cipher.final()]);
        return iv.toString("hex") + "::" + encrypted.toString("hex");
    }

    private decrypt(data: string): string {
        const parts = data.split("::");
        if (parts.length !== 2) {
            throw new Error("Unexpected encrypted data: " + data);
        }
        const ivStr = parts[0];
        const encryptedData = parts[1];
        const iv = Buffer.from(ivStr, "hex");
        const encryptedText = Buffer.from(encryptedData, "hex");
        // @ts-ignore Required because of a bug in svelte-check that is typechecking pusher for some reason
        const decipher = crypto.createDecipheriv("aes-256-cbc", Buffer.from(this.secret), iv);
        // @ts-ignore Required because of a bug in svelte-check that is typechecking pusher for some reason
        let decrypted = decipher.update(encryptedText);
        // @ts-ignore Required because of a bug in svelte-check that is typechecking pusher for some reason
        decrypted = Buffer.concat([decrypted, decipher.final()]);
        return decrypted.toString();
    }
}

function userClaims(userInfo: Record<string, unknown>) {
    return {
        username: userInfo[OPID_USERNAME_CLAIM] as string,
        locale: userInfo[OPID_LOCALE_CLAIM] as string,
        tags: userInfo[OPID_TAGS_CLAIM] as string[],
    };
}

function isExpiredTokenError(err: unknown): boolean {
    if (typeof err !== "object" || err === null) {
        return false;
    }
    const { error, response } = err as { error?: unknown; response?: { statusCode?: unknown } };
    return error === "invalid_token" || error === "invalid_grant" || response?.statusCode === 401;
}

export const openIDClient = new OpenIDClient();

function getMatrixLocalPart(claim: unknown): string | undefined {
    return typeof claim === "string" && claim !== "" ? claim : undefined;
}
