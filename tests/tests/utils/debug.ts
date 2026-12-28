import fs from "fs";
import axios from "axios";
import type { APIRequestContext, APIResponse } from "@playwright/test";
import { local_world, play_url } from "./urls";

const ADMIN_API_TOKEN = process.env.ADMIN_API_TOKEN;

const inContainer = fs.existsSync("/project");
const pusher = inContainer ? "http://play:3000" : play_url;

async function getDump(origin: string): Promise<string> {
    // Both servers return text/plain. Axios otherwise parses the Rust dump as JSON.
    const response = await axios.get<string>(new URL("/dump", origin).href, {
        params: { token: ADMIN_API_TOKEN },
        responseType: "text",
    });
    return response.data;
}

export function getPusherDump(): Promise<string> {
    return getDump(pusher);
}

const back = process.env.BACK_DEBUG_URL ?? (inContainer ? "http://back:8080" : "http://api.workadventure.localhost");

export function getBackDump(): Promise<string> {
    return getDump(back);
}

export function closeSpaceConnection(request: APIRequestContext, space: string): Promise<APIResponse> {
    return request.post(new URL("/debug/close-space-connection", back).href, {
        params: { spaceName: `${local_world}.${space}`, token: ADMIN_API_TOKEN ?? "123" },
    });
}

export function getPusherRooms(request: APIRequestContext): Promise<APIResponse> {
    return request.get(new URL("/rooms", pusher).href, {
        headers: {
            Authorization: ADMIN_API_TOKEN,
        },
    });
}
