export interface Config {
    port: number;
    /** Public address of this panel, without a trailing slash. */
    panelUrl: string;
    /** Address of the world, where an invited person lands after choosing a password. */
    worldUrl: string;
    /** Public address of Keycloak, without a trailing slash. */
    keycloakUrl: string;
    realm: string;
    clientId: string;
    clientSecret: string;
    sessionSecret: string;
    /** Absent until a Google project is set up: the panel works without the calendar. */
    agenda?: {
        googleClientId: string;
        googleClientSecret: string;
        /** Encrypts the stored Google tokens. */
        key: string;
        dataDir: string;
    };
}

export function loadConfig(env: Record<string, string | undefined>): Config {
    const required = (name: string): string => {
        const value = env[name];
        if (!value) {
            throw new Error(`Missing environment variable ${name}`);
        }
        return value.replace(/\/+$/, "");
    };
    const sessionSecret = required("SESSION_SECRET");
    if (sessionSecret.length < 32) {
        throw new Error("SESSION_SECRET must be at least 32 characters long");
    }
    let agenda: Config["agenda"];
    if (env.GOOGLE_CLIENT_ID) {
        const key = required("AGENDA_KEY");
        if (key.length < 32) {
            throw new Error("AGENDA_KEY must be at least 32 characters long");
        }
        agenda = {
            googleClientId: env.GOOGLE_CLIENT_ID,
            googleClientSecret: required("GOOGLE_CLIENT_SECRET"),
            key,
            dataDir: env.DATA_DIR || "/data",
        };
    }
    return {
        agenda,
        port: Number(env.PORT ?? 3000),
        panelUrl: required("PANEL_URL"),
        worldUrl: required("WORLD_URL"),
        keycloakUrl: required("KEYCLOAK_URL"),
        realm: env.KEYCLOAK_REALM || "workadventure",
        clientId: env.CLIENT_ID || "painel",
        clientSecret: required("CLIENT_SECRET"),
        sessionSecret,
    };
}
