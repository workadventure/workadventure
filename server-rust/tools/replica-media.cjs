const { chromium } = require("playwright");
const { loadSync } = require("@grpc/proto-loader");
const WebSocket = require("ws");
const { setTimeout: delay } = require("node:timers/promises");
const { randomUUID } = require("node:crypto");
const proto = loadSync("messages/protos/services.proto", { defaults: true });
const sockets = [];

function host(slot) {
    return "play-" + slot + ".moderation.test";
}

async function join(slot, map, name) {
    let response;
    for (let attempt = 0; attempt < 50; attempt++) {
        response = await fetch("http://" + host(slot) + ":3100/anonymLogin", { method: "POST" }).catch(() => null);
        if (response?.ok) break;
        await delay(200);
    }
    if (!response?.ok) throw Error("login");
    const { authToken } = await response.json();
    const params = new URLSearchParams({
        roomId: "http://play.test/~/room%20" + map + ".wam",
        characterTextureIds: "male1",
        version: "dev",
        chatID: "",
        roomName: "",
        cameraState: "false",
        microphoneState: "false",
        tabId: randomUUID(),
        connectionId: randomUUID(),
    });
    const socket = new WebSocket("ws://" + host(slot) + ":3001/ws/room?" + params, [authToken]);
    sockets.push(socket);
    let nonce = 0;
    function send(message) {
        socket.send(proto.FrontToPusherWebSocketMessage.serialize({ nonce: ++nonce, message }));
    }
    return new Promise((resolve, reject) => {
        let identity, invitation;
        socket.on("error", reject);
        socket.on("close", () => reject(Error("closed")));
        socket.on("message", (data) => {
            const { message } = proto.PusherToFrontWebSocketMessage.deserialize(data);
            if (message.roomConnectedMessage)
                send({
                    joinRoomFrontMessage: {
                        name,
                        positionMessage: { x: 100, y: 100 },
                        availabilityStatus: 1,
                        viewportMessage: { left: 0, top: 0, right: 1000, bottom: 1000 },
                    },
                });
            if (message.roomJoinedMessage)
                send({
                    queryMessage: {
                        id: 1,
                        joinSpaceQuery: {
                            spaceName: "meeting.hall1",
                            filterType: 0,
                            propertiesToSync: ["cameraState", "microphoneState", "screenSharingState"],
                        },
                    },
                });
            if (message.answerMessage?.id === 1) {
                identity = message.answerMessage.joinSpaceAnswer?.spaceUserId;
                if (!identity) reject(Error("missing space identity"));
            }
            for (const item of message.batchMessage?.payload ?? []) {
                invitation ??= item.privateEvent?.spaceEvent?.livekitInvitationMessage;
            }
            if (identity && invitation) resolve({ identity, invitation, roomId: params.get("roomId") });
        });
    });
}

async function checkOwner(slot, participant) {
    const response = await fetch("http://" + host(slot) + ":3100/dump?token=fixture");
    if (!response.ok) throw Error("room snapshot unavailable");
    const rooms = await response.json();
    const [room] = rooms;
    if (rooms.length !== 1 || room.roomUrl !== participant.roomId) throw Error("unexpected room owner");
    const [user] = room.users;
    if (room.users.length !== 1 || user.spaceUserId !== participant.identity) throw Error("unexpected participant");
    if (!room.spacesComplete || !user.spaces.includes("http://play.test.meeting.hall1")) {
        throw Error("missing membership");
    }
}

async function publish(browser, invitation) {
    const page = await browser.newPage();
    await page.context().grantPermissions(["local-network-access", "camera", "microphone"]);
    await page.route("http://127.0.0.1/", (route) =>
        route.fulfill({ contentType: "text/html", body: "<body></body>" }),
    );
    await page.goto("http://127.0.0.1/");
    await page.addScriptTag({ path: "node_modules/livekit-client/dist/livekit-client.umd.js" });
    await page.evaluate(async ({ serverUrl, token }) => {
        window.room = new LivekitClient.Room();
        room.on(LivekitClient.RoomEvent.TrackSubscribed, (track) => document.body.append(track.attach()));
        await room.connect(serverUrl, token);
        await room.localParticipant.enableCameraAndMicrophone();
    }, invitation);
    return page;
}

function sample(page, identity) {
    return page.evaluate(async (identity) => {
        const peer = room.remoteParticipants.get(identity);
        const counts = { audio: 0, video: 0, frames: 0 };
        for (const publication of peer?.trackPublications.values() ?? []) {
            if (!publication.track) continue;
            const stats = await publication.track.receiver.getStats();
            for (const report of stats.values()) {
                if (report.type !== "inbound-rtp") continue;
                counts[report.kind] += report.bytesReceived;
                if (report.kind === "video") counts.frames += report.framesDecoded;
            }
        }
        return counts;
    }, identity);
}

async function verify(page, peer) {
    let previous = await sample(page, peer.identity);
    for (let attempt = 0; attempt < 20; attempt++) {
        await delay(500);
        const current = await sample(page, peer.identity);
        if (Object.keys(previous).every((key) => previous[key] > 0 && current[key] > previous[key])) return current;
        previous = current;
    }
    console.log("Last inbound counters", previous);
    throw Error("stalled");
}

let phase = "browser startup";
async function main() {
    const browser = await chromium.launch({
        args: [
            "--use-fake-device-for-media-stream",
            "--use-fake-ui-for-media-stream",
            "--autoplay-policy=no-user-gesture-required",
        ],
    });
    try {
        phase = "LiveKit invitations";
        // The encoded room URLs hash to owners 0 and 1. Both join a space owned by replica 1.
        // Enter through the opposite replica to exercise WebSocket forwarding in both directions.
        const [alice, bob] = await Promise.all([join(1, "A", "Alice"), join(0, "C", "Bob")]);
        if (alice.identity === bob.identity) throw Error("duplicate identity");
        phase = "room ownership";
        await Promise.all([checkOwner(0, alice), checkOwner(1, bob)]);
        phase = "publishing";
        const [first, second] = await Promise.all([
            publish(browser, alice.invitation),
            publish(browser, bob.invitation),
        ]);
        phase = "remote media";
        console.log("Inbound counters", await Promise.all([verify(first, bob), verify(second, alice)]));
    } finally {
        for (const socket of sockets) socket.terminate();
        await browser.close();
    }
}
const timer = setTimeout(() => {
    console.error("Timeout during", phase);
    process.exit(1);
}, 60000);
main()
    .catch((error) => {
        console.error("Failed during", phase, error.name, error.code ?? "");
        process.exitCode = 1;
    })
    .finally(() => clearTimeout(timer));
