import { expect, test } from "@playwright/test";
import axios from "axios";
import Map from "../utils/map";
import { oidcMatrixUserLogin } from "../utils/oidc";
import { getPage } from "../utils/auth";
import { isMobile } from "../utils/isMobile";
import { matrix_domain, matrix_server_url } from "../utils/urls";
import ChatUtils from "./chatUtils";

test.setTimeout(120000);

const PASSWORD = "MediaSenderPassword1";
// 2x2 red PNG.
const PNG = Buffer.from(
    "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAFklEQVR4nGP8z8DAwMDAxMDAwMDAAAANHQEDasKb6QAAAABJRU5ErkJggg==",
    "base64",
);
const FILE_CONTENT = "Matrix authenticated media check\n";

async function login(user: string, password: string): Promise<string> {
    const response = await axios.post<{ access_token: string }>(`${matrix_server_url}/_matrix/client/v3/login`, {
        type: "m.login.password",
        identifier: { type: "m.id.user", user },
        password,
    });
    return response.data.access_token;
}

function authHeaders(token: string, contentType?: string) {
    return { headers: { Authorization: `Bearer ${token}`, ...(contentType ? { "Content-Type": contentType } : {}) } };
}

async function upload(token: string, data: Buffer, contentType: string, filename: string): Promise<string> {
    const response = await axios.post<{ content_uri: string }>(
        `${matrix_server_url}/_matrix/media/v3/upload?filename=${encodeURIComponent(filename)}`,
        data,
        authHeaders(token, contentType),
    );
    return response.data.content_uri;
}

test.describe("Matrix chat media @oidc @matrix @nowebkit @nomobile", () => {
    // Media are fetched with the access token and shown through blob: URLs (spec v1.11, authenticated media): a plain
    // <img src> or <a href> to the homeserver would get a 401 once enable_authenticated_media is on.
    test("shows images, room avatars and downloads files sent by someone else", async ({ browser }) => {
        const suffix = Date.now().toString(36);
        const sender = `media_sender_${suffix}`;
        const roomName = `Media_${suffix}`;

        const adminToken = await login("admin", "MySecretPassword");
        await axios.put(
            `${matrix_server_url}/_synapse/admin/v2/users/${encodeURIComponent(`@${sender}:${matrix_domain}`)}`,
            { password: PASSWORD, displayname: "Media Sender" },
            authHeaders(adminToken),
        );
        const senderToken = await login(sender, PASSWORD);

        const imageUri = await upload(senderToken, PNG, "image/png", "red.png");
        const fileUri = await upload(senderToken, Buffer.from(FILE_CONTENT), "text/plain", "notes.txt");

        const roomId = (
            await axios.post<{ room_id: string }>(
                `${matrix_server_url}/_matrix/client/v3/createRoom`,
                {
                    name: roomName,
                    preset: "public_chat",
                    initial_state: [{ type: "m.room.avatar", state_key: "", content: { url: imageUri } }],
                },
                authHeaders(senderToken),
            )
        ).data.room_id;
        const encodedRoomId = encodeURIComponent(roomId);
        const send = (txnId: string, content: object) =>
            axios.put(
                `${matrix_server_url}/_matrix/client/v3/rooms/${encodedRoomId}/send/m.room.message/${txnId}`,
                content,
                authHeaders(senderToken),
            );
        await send("image", {
            msgtype: "m.image",
            body: "red.png",
            url: imageUri,
            info: { mimetype: "image/png", size: PNG.length, w: 2, h: 2 },
        });
        await send("file", {
            msgtype: "m.file",
            body: "notes.txt",
            url: fileUri,
            info: { mimetype: "text/plain", size: FILE_CONTENT.length },
        });

        await using page = await getPage(browser, "Alice", Map.url("empty"));
        test.skip(isMobile(page), "The room list layout differs on mobile");

        // Every media read must go through the authenticated endpoint, with the access token. Uploads are left out:
        // spec v1.11 keeps them on /_matrix/media/v3/upload, and the client uploads its own Woka avatar on login.
        const mediaRequests: { url: string; authorization: string | undefined }[] = [];
        page.on("request", (request) => {
            const url = request.url();
            if (url.includes("/_matrix/") && url.includes("/media/") && !url.includes("/media/v3/upload")) {
                mediaRequests.push({ url: request.url(), authorization: request.headers()["authorization"] });
            }
        });

        await oidcMatrixUserLogin(page);
        await ChatUtils.openChat(page);
        let myUserId: string | null = null;
        await expect
            .poll(async () => (myUserId = await page.evaluate(() => localStorage.getItem("matrixUserId"))))
            .toBeTruthy();
        await axios.post(
            `${matrix_server_url}/_synapse/admin/v1/join/${encodedRoomId}`,
            { user_id: myUserId },
            authHeaders(adminToken),
        );

        // The room avatar in the room list.
        const roomEntry = page.getByTestId(roomName);
        await expect(roomEntry.locator('img[src^="blob:"]')).toBeVisible({ timeout: 60_000 });

        await roomEntry.click();
        const timeline = page.getByTestId("roomTimeline");

        // The image, actually decoded by the browser.
        const image = timeline.locator('img[alt="red.png"]');
        await expect(image).toHaveAttribute("src", /^blob:/, { timeout: 30_000 });
        await expect.poll(() => image.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBe(2);

        // The file, downloaded byte for byte through its blob: link.
        const fileLink = timeline.locator("a[download]", { hasText: "notes.txt" });
        await expect(fileLink).toHaveAttribute("href", /^blob:/, { timeout: 30_000 });
        const downloadPromise = page.waitForEvent("download");
        await fileLink.click();
        const download = await downloadPromise;
        expect(download.suggestedFilename()).toBe("notes.txt");
        const stream = await download.createReadStream();
        const chunks: Buffer[] = [];
        for await (const chunk of stream) chunks.push(chunk as Buffer);
        expect(Buffer.concat(chunks).toString()).toBe(FILE_CONTENT);

        expect(mediaRequests.length).toBeGreaterThan(0);
        for (const request of mediaRequests) {
            expect(request.url).toContain("/_matrix/client/v1/media/");
            expect(request.authorization).toMatch(/^Bearer /);
        }
    });
});
