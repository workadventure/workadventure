import { describe, expect, it, vi } from "vitest";
import { CheckedIframeMessagePort } from "../CheckedIframeMessagePort";
import { Space } from "./Space";
import type { SpaceUser } from "./SpaceUser";

const bob = {
    spaceUserId: "bob",
    name: "Bob",
    playUri: "",
    isLogged: false,
    availabilityStatus: 1,
    tags: [],
    cameraState: false,
    microphoneState: false,
    screenSharingState: false,
    megaphoneState: true,
    uuid: "bob-uuid",
    showVoiceIndicator: false,
};

describe("Space (scripting API)", () => {
    it("does not report an update of a user as a new user", async () => {
        const channel = new MessageChannel();
        const space = new Space(new CheckedIframeMessagePort(channel.port1, "joinSpace"));
        const joined: SpaceUser[] = [];
        const subscription = space.userJoinedObservable.subscribe((user) => joined.push(user));

        // Registered after the Space's own handler, so it runs once the Space has handled each message.
        let count = 0;
        const bothHandled = new Promise<void>((resolve) => {
            function onMessage(): void {
                if (++count === 2) {
                    channel.port1.removeEventListener("message", onMessage);
                    resolve();
                }
            }
            channel.port1.addEventListener("message", onMessage);
        });

        channel.port2.postMessage({ type: "onNewUser", data: bob });
        channel.port2.postMessage({
            type: "onUpdateUser",
            data: { spaceUserId: "bob", changes: { showVoiceIndicator: true }, updateMask: ["showVoiceIndicator"] },
        });
        await bothHandled;

        expect(joined).toHaveLength(1);
        expect(joined[0].showVoiceIndicator).toBe(true);

        subscription.unsubscribe();
        channel.port1.close();
        channel.port2.close();
    });

    it("sends each event to all the subscribers", async () => {
        const channel = new MessageChannel();
        const space = new Space(new CheckedIframeMessagePort(channel.port1, "joinSpace"));
        const received: string[] = [];
        const subscriptions = ["first", "second"].flatMap((name) => [
            space.userJoinedObservable.subscribe((user) => received.push(`${name} joined ${user.spaceUserId}`)),
            space.userLeftObservable.subscribe((user) => received.push(`${name} left ${user.spaceUserId}`)),
            space.metadataObservable.subscribe((metadata) => received.push(`${name} metadata ${metadata.get("key")}`)),
        ]);

        channel.port2.postMessage({ type: "onNewUser", data: bob });
        channel.port2.postMessage({ type: "onSetMetadata", data: { metadata: { key: "value" } } });
        channel.port2.postMessage({ type: "onDeleteUser", data: { spaceUserId: "bob" } });

        await vi.waitFor(() => expect(received).toContain("second left bob"));
        expect(received).toEqual([
            "first joined bob",
            "second joined bob",
            "first metadata value",
            "second metadata value",
            "first left bob",
            "second left bob",
        ]);

        subscriptions.forEach((subscription) => subscription.unsubscribe());
        channel.port1.close();
        channel.port2.close();
    });
});
