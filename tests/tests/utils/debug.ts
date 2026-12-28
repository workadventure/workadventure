import fs from "fs";
import axios from "axios";
import type { APIRequestContext, APIResponse } from "@playwright/test";
import { play_url } from "./urls";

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

export function getBackDump(): Promise<string> {
    return getDump(inContainer ? "http://back:8080" : "http://api.workadventure.localhost");
}

export function getPusherRooms(request: APIRequestContext): Promise<APIResponse> {
    return request.get(new URL("/rooms", pusher).href, {
        headers: {
            Authorization: ADMIN_API_TOKEN,
        },
    });
}
