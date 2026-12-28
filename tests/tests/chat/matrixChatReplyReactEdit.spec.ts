import { expect, test } from "@playwright/test";
import { resetWamMaps } from "../utils/map-editor/uploader";
import Map from "../utils/map";
import { oidcMatrixUserLogin } from "../utils/oidc";
import { getPage } from "../utils/auth";
import ChatUtils from "./chatUtils";

test.setTimeout(120000);

test.describe("Matrix chat tests @oidc @matrix @nowebkit", () => {
    test.beforeEach(
        "Ignore tests on webkit because of issue with camera and microphone",

        async ({ request, browserName }) => {
            // WebKit has issue with camera
            test.skip(browserName === "webkit", "WebKit has issues with camera/microphone");
            await resetWamMaps(request);
            await ChatUtils.resetMatrixDatabase();
        },
    );

    test.afterAll("reset matrix database", async () => {
        await ChatUtils.resetMatrixDatabase();
    });

    test("Reply to message", async ({ browser }) => {
        await using page = await getPage(browser, "Alice", Map.url("empty"));
        await oidcMatrixUserLogin(page);
        await ChatUtils.openChat(page);
        await ChatUtils.openCreateRoomDialog(page);
        const publicChatRoomName = ChatUtils.getRandomName();
        await page.getByTestId("createRoomName").fill(publicChatRoomName);
        await page.getByPlaceholder("Search for people…").click();
        await page.getByPlaceholder("Search for people…").press("Enter");
        await page.getByTestId("createRoomButton").click();
        await page.getByText(publicChatRoomName).click();
        const chatMessageContent = "This is a test message";
        await page.getByTestId("messageInput").fill(chatMessageContent);
        await page.getByTestId("sendMessageButton").click();
        // The options bar only takes the pointer once the message is hovered.
        await page.locator(".message").filter({ hasText: chatMessageContent }).last().hover();
        await page.getByTestId("replyToMessageButton").click();
        await page.getByTestId("messageInput").fill("Sample response");
        await page.getByTestId("sendMessageButton").click();
        await expect(page.getByText(chatMessageContent)).toHaveCount(2);
    });

    test("React to message and remove reaction to message", async ({ browser }) => {
        await using page = await getPage(browser, "Alice", Map.url("empty"));
        await oidcMatrixUserLogin(page);
        await ChatUtils.openChat(page);
        await ChatUtils.openCreateRoomDialog(page);
        const publicChatRoomName = ChatUtils.getRandomName();
        await page.getByTestId("createRoomName").fill(publicChatRoomName);
        await page.getByPlaceholder("Search for people…").click();
        await page.getByPlaceholder("Search for people…").press("Enter");
        await page.getByTestId("createRoomButton").click();
        await page.getByText(publicChatRoomName).click();
        const chatMessageContent = "This is a test message";
        await page.getByTestId("messageInput").fill(chatMessageContent);
        await page.getByTestId("sendMessageButton").click();
        // The options bar only takes the pointer once the message is hovered.
        await page.locator(".message").filter({ hasText: chatMessageContent }).last().hover();
        await page.getByTestId("openEmojiPickerButton").click();
        await page.getByRole("menu", { name: "Favorites" }).getByLabel("❤️, red heart, heart,").click();
        await expect(page.locator(".reactions-bar").getByText("❤️")).toBeVisible();
        await page.locator(".reactions-bar").getByText("❤️").click();
        await expect(page.locator(".reactions-bar").getByText("❤️")).toBeHidden();
    });

    test("Remove message", async ({ browser }) => {
        await using page = await getPage(browser, "Alice", Map.url("empty"));
        await oidcMatrixUserLogin(page);
        await ChatUtils.openChat(page);
        await ChatUtils.openCreateRoomDialog(page);
        const publicChatRoomName = ChatUtils.getRandomName();
        await page.getByTestId("createRoomName").fill(publicChatRoomName);
        await page.getByPlaceholder("Search for people…").click();
        await page.getByPlaceholder("Search for people…").press("Enter");
        await page.getByTestId("createRoomButton").click();
        await page.getByText(publicChatRoomName).click();
        const chatMessageContent = "This is a test message";
        await page.getByTestId("messageInput").fill(chatMessageContent);
        await page.getByTestId("sendMessageButton").click();
        // The options bar only takes the pointer once the message is hovered.
        await page.locator(".message").filter({ hasText: chatMessageContent }).last().hover();
        await page.getByTestId("moreMessageActionsButton").click();
        await page.getByTestId("removeMessageButton").click();
        await page.getByTestId("confirmDialogConfirm").click();
        await expect(page.getByText(chatMessageContent)).not.toBeAttached();
    });

    test("Edit message", async ({ browser }) => {
        await using page = await getPage(browser, "Alice", Map.url("empty"));
        await oidcMatrixUserLogin(page);
        await ChatUtils.openChat(page);
        await ChatUtils.openCreateRoomDialog(page);
        const publicChatRoomName = ChatUtils.getRandomName();
        await page.getByTestId("createRoomName").fill(publicChatRoomName);
        await page.getByPlaceholder("Search for people…").click();
        await page.getByPlaceholder("Search for people…").press("Enter");
        await page.getByTestId("createRoomButton").click();
        await page.getByText(publicChatRoomName).click();
        const chatMessageContent = "This is a test message";
        const chatMessageEdited = "This is a test edited message";
        await page.getByTestId("messageInput").fill(chatMessageContent);
        await page.getByTestId("sendMessageButton").click();
        // The options bar only takes the pointer once the message is hovered.
        await page.locator(".message").filter({ hasText: chatMessageContent }).last().hover();
        await page.getByTestId("moreMessageActionsButton").click();
        await page.getByTestId("editMessageButton").click();
        await page.getByTestId("editMessageInput").fill(chatMessageEdited);
        await page.getByTestId("saveMessageEditionButton").click();
        await expect(page.getByText(chatMessageEdited)).toBeAttached();
        await expect(page.getByText(chatMessageContent)).not.toBeAttached();
    });

    test("Cancel edit message", async ({ browser }) => {
        await using page = await getPage(browser, "Alice", Map.url("empty"));
        await oidcMatrixUserLogin(page);
        await ChatUtils.openChat(page);
        await ChatUtils.openCreateRoomDialog(page);
        const publicChatRoomName = ChatUtils.getRandomName();
        await page.getByTestId("createRoomName").fill(publicChatRoomName);
        await page.getByPlaceholder("Search for people…").click();
        await page.getByPlaceholder("Search for people…").press("Enter");
        await page.getByTestId("createRoomButton").click();
        await page.getByText(publicChatRoomName).click();
        const chatMessageContent = "This is a test message";
        const chatMessageEdited = "This is a test edited message";
        await page.getByTestId("messageInput").fill(chatMessageContent);
        await page.getByTestId("sendMessageButton").click();
        // The options bar only takes the pointer once the message is hovered.
        await page.locator(".message").filter({ hasText: chatMessageContent }).last().hover();
        await page.getByTestId("moreMessageActionsButton").click();
        await page.getByTestId("editMessageButton").click();
        await page.getByTestId("editMessageInput").fill(chatMessageEdited);
        await page.getByTestId("cancelMessageEditionButton").click();
        await expect(page.getByText(chatMessageEdited)).not.toBeAttached();
        await expect(page.getByText(chatMessageContent)).toBeAttached();
    });
});
