import { createServer } from "node:http";
import { GoogleCalendar } from "./agenda/google.ts";
import { createAgendaHandler } from "./agenda/routes.ts";
import { FileConnectionStore } from "./agenda/store.ts";
import { createHandler } from "./app.ts";
import { loadConfig } from "./config.ts";
import { KeycloakDirectory } from "./keycloak.ts";

const config = loadConfig(process.env);
const agenda =
    config.agenda &&
    createAgendaHandler({
        panelUrl: config.panelUrl,
        worldUrl: config.worldUrl,
        sessionSecret: config.sessionSecret,
        google: new GoogleCalendar({
            clientId: config.agenda.googleClientId,
            clientSecret: config.agenda.googleClientSecret,
            authUrl: process.env.GOOGLE_AUTH_URL || "https://accounts.google.com/o/oauth2/v2/auth",
            tokenUrl: process.env.GOOGLE_TOKEN_URL || "https://oauth2.googleapis.com/token",
            revokeUrl: process.env.GOOGLE_REVOKE_URL || "https://oauth2.googleapis.com/revoke",
            apiUrl: process.env.GOOGLE_API_URL || "https://www.googleapis.com/calendar/v3",
        }),
        store: new FileConnectionStore(config.agenda.dataDir, config.agenda.key),
    });
const handler = createHandler(config, new KeycloakDirectory(config), agenda);

const server = createServer((req, res) => {
    handler(req, res).catch((error: unknown) => console.error("Unhandled request error", error));
});
server.listen(config.port, () => console.info(`Painel listening on port ${config.port}`));
process.once("SIGTERM", () => server.close(() => process.exit(0)));
