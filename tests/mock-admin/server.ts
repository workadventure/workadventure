// The smallest admin the back needs to record a world automatically in the E2E tests (the OSS stack has no admin):
// - /api/capabilities: the back then asks /api/livekit/credentials for each space;
// - /api/livekit/credentials: the stack's own LiveKit, and autoRecording for the rooms under /_/auto-recording*/;
// - /api/map: what the back computes itself without an admin (GameRoom.getMapDetails);
// - anything else (analytics events): 204.
// Run as is by Node (type stripping): no build, no dependency.
import { createServer, type ServerResponse } from "node:http";
import { extname } from "node:path";

const env = (name: string, fallback: string): string => process.env[name] || fallback;
const json = (res: ServerResponse, status: number, body: object): void => {
    res.writeHead(status, { "Content-Type": "application/json" });
    res.end(JSON.stringify(body));
};

function mapDetails(playUri: string): object | undefined {
    const url = new URL(playUri);
    const storage = /\/~\/(.+)/.exec(url.pathname);
    const publicMapStorageUrl = env("PUBLIC_MAP_STORAGE_URL", "http://map-storage.workadventure.localhost");
    const common = {
        authenticationMandatory: null,
        group: null,
        showPoweredBy: true,
        enableChat: true,
        enableChatUpload: true,
    };
    if (storage) {
        const file = `${publicMapStorageUrl}/${storage[1]}`;
        return extname(url.pathname) === ".tmj"
            ? { ...common, mapUrl: file, editable: true }
            : { ...common, wamUrl: file, editable: true };
    }
    const map = /\/_\/[^/]+\/(.+)/.exec(url.pathname);
    if (!map) {
        return undefined;
    }
    return { ...common, mapUrl: `${url.protocol}//${map[1]}`, editable: false };
}

createServer((req, res) => {
    const url = new URL(req.url ?? "/", "http://mock-admin");
    const playUri = url.searchParams.get("playUri") ?? "";
    switch (url.pathname) {
        case "/api/capabilities":
            return json(res, 200, { "api/livekit/credentials": "v1" });
        case "/api/livekit/credentials":
            return json(res, 200, {
                livekitHost: env("LIVEKIT_HOST", "http://livekit.workadventure.localhost"),
                livekitApiKey: env("LIVEKIT_API_KEY", "devkey"),
                livekitApiSecret: env("LIVEKIT_API_SECRET", "12345678901234567890123456789012"),
                autoRecording: /\/_\/auto-recording[^/]*\//.test(playUri),
            });
        case "/api/map": {
            const details = mapDetails(playUri);
            return details ? json(res, 200, details) : json(res, 404, { message: `Unexpected room ${playUri}` });
        }
        default:
            req.resume();
            res.writeHead(204);
            res.end();
    }
}).listen(80, () => console.log("Mock admin listening on 80"));
