import { expect, test } from "@playwright/test";
import { resetWamMaps } from "../utils/map-editor/uploader";
import Map from "../utils/map";
import { oidcMatrixUserLogin } from "../utils/oidc";
import { getPage } from "../utils/auth";
import { play_url } from "../utils/urls";
import ChatUtils from "./chatUtils";

test.setTimeout(120000);

// Smoke test of the chat's Matrix login in WebKit. Since Synapse 1.141 the login sets Secure cookies, which
// WebKit (Safari) drops over http: only the https stack (docker-compose.https.yaml) can run it.
test.describe("Matrix chat over https @oidc @matrix", () => {
    test.beforeEach("Needs the https stack", async ({ request }) => {
        test.skip(!play_url.startsWith("https:"), "Run by the WebKit https job (docker-compose.https.yaml)");
        await resetWamMaps(request);
        await ChatUtils.resetMatrixDatabase();
    });

    test("Log in to the chat and send a message", async ({ browser }) => {
        await using page = await getPage(browser, "Alice", Map.url("empty"));
        await oidcMatrixUserLogin(page);
        await ChatUtils.openChat(page);
        await ChatUtils.openCreateRoomDialog(page);
        const roomName = ChatUtils.getRandomName();
        await page.getByTestId("createRoomName").fill(roomName);
        await page.getByTestId("createRoomButton").click();
        await ChatUtils.backToRoomListAfterCreation(page, roomName);
        await page.getByText(roomName).click();
        await ChatUtils.sendMessage(page, "Hello over https");
        await expect(page.getByText("Hello over https")).toBeAttached();
    });
});
