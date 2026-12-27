import { describe, expect, it, vi } from "vitest";

vi.mock("../../src/pusher/enums/EnvironmentVariable", () => import("./mocks/pusherEnvironmentVariableMock"));

import { PusherRoom } from "../../src/pusher/models/PusherRoom";
import type { PusherWebSocket } from "../../src/pusher/services/PusherWebSocket";
import type { ZoneEventListener } from "../../src/pusher/models/Zone";

describe("PusherRoom.isEmpty", () => {
    it("is not empty while a joined socket has not sent its viewport yet", () => {
        const room = new PusherRoom("/_/global/map.example.com/map.tmj", {} as ZoneEventListener);
        const socket = {
            getUserData: () => ({ listenedZones: new Set<string>(), pusherRoom: undefined }),
        } as unknown as PusherWebSocket;

        expect(room.isEmpty()).toBe(true);

        // Joined, but the first viewport (and therefore the first zone) has not arrived yet.
        room.join(socket);
        expect(room.isEmpty()).toBe(false);

        room.leave(socket);
        expect(room.isEmpty()).toBe(true);
    });

    it("ignores setViewport for a socket that already left the room", () => {
        const room = new PusherRoom("/_/global/map.example.com/map.tmj", {} as ZoneEventListener);
        const userData = { listenedZones: new Set<string>(), pusherRoom: undefined };
        const socket = {
            getUserData: () => userData,
        } as unknown as PusherWebSocket;

        room.join(socket);
        room.leave(socket);
        expect(room.isEmpty()).toBe(true);

        room.setViewport(socket, { top: 0, bottom: 100, left: 0, right: 100 });

        expect(userData.listenedZones.size).toBe(0);
        expect(room.isEmpty()).toBe(true);
    });

    it("ignores setViewport for a departed socket when the room is closing", () => {
        const room = new PusherRoom("/_/global/map.example.com/map.tmj", {} as ZoneEventListener);
        const userData = { listenedZones: new Set<string>(), pusherRoom: undefined };
        const socket = {
            getUserData: () => userData,
        } as unknown as PusherWebSocket;

        room.join(socket);
        room.leave(socket);
        (room as unknown as { backConnection: { cancel: () => void } }).backConnection = { cancel: vi.fn() };
        room.close();

        expect(() => room.setViewport(socket, { top: 0, bottom: 100, left: 0, right: 100 })).not.toThrow();
        expect(userData.listenedZones.size).toBe(0);
    });
});
