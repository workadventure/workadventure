import crypto from "crypto";
import { Status } from "@grpc/grpc-js/build/src/constants";
import { FRONT_URL, ROOM_API_SECRET_KEY } from "../../pusher/enums/EnvironmentVariable";
import { GuardError } from "../types/GuardError";
import type { AuthenticatorInterface } from "./AuthenticatorInterface";

function secretEquals(provided: string, expected: string): boolean {
    const a = crypto.createHash("sha256").update(provided).digest();
    const b = crypto.createHash("sha256").update(expected).digest();
    return crypto.timingSafeEqual(a, b);
}

function isRoomUnderFrontUrl(room: string, frontUrl: string): boolean {
    if (frontUrl === "/") {
        return true;
    }
    try {
        const parsedFront = new URL(frontUrl);
        const parsedRoom = new URL(room);
        if (parsedRoom.origin !== parsedFront.origin) {
            return false;
        }
        const basePath = parsedFront.pathname.replace(/\/+$/, "");
        if (basePath === "") {
            return true;
        }
        return parsedRoom.pathname === basePath || parsedRoom.pathname.startsWith(`${basePath}/`);
    } catch {
        return false;
    }
}

const authenticator: AuthenticatorInterface = (apiKey, room) => {
    return new Promise((resolve, reject) => {
        if (!ROOM_API_SECRET_KEY || ROOM_API_SECRET_KEY.trim() === "" || !secretEquals(apiKey, ROOM_API_SECRET_KEY)) {
            reject(new GuardError(Status.UNAUTHENTICATED, "Wrong API key"));
            return;
        }

        if (!isRoomUnderFrontUrl(room, FRONT_URL)) {
            reject(new GuardError(Status.PERMISSION_DENIED, "You cannot interact with this room!"));
            return;
        }

        resolve();
        return;
    });
};

export default authenticator;
