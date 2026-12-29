import { expect, test } from "@playwright/test";
import { clipOf, enter, frame, newPage, putMap, shot } from "../../../tests/docs-screenshots/helpers";
import ChatUtils from "../../../tests/tests/chat/chatUtils";
import { oidcMatrixUserLogin } from "../../../tests/tests/utils/oidc";

test("chat rooms", async ({ browser, request }) => {
    await putMap(request, "docs-chat-rooms/office.wam");
    await ChatUtils.resetMatrixDatabase();
    await using page = await newPage(browser);
    await page.setViewportSize({ width: 1280, height: 900 });
    await enter(page, "docs-chat-rooms/office.wam", "David");
    await oidcMatrixUserLogin(page);

    const chatButton = page.getByTestId("chat-btn");
    // Greyed out until the chat is connected
    await expect(chatButton).not.toHaveClass(/opacity-50/, { timeout: 60_000 });
    await frame(chatButton);
    await shot(page, "chat-button.png", { x: 0, y: 0, width: 640, height: 100 });
    await frame(chatButton, false);

    await ChatUtils.openChat(page);
    const chat = page.locator("#chat");
    const menuButton = page.getByTestId("openOptionToCreateRoomOrFolder");
    await menuButton.click();
    await expect(page.getByTestId("openCreateRoomModalButton")).toBeVisible();
    await frame(menuButton);
    await shot(page, "create-room-button.png", { ...(await clipOf(chat)), height: 420 });
    await frame(menuButton, false);

    await page.getByTestId("openCreateRoomModalButton").click();
    await page.getByTestId("createRoomMoreOptions").click();
    await page.getByTestId("createRoomName").fill("Team lunch");
    await shot(page, "create-room-popup.png", await clipOf(chat));

    await page.getByTestId("createRoomButton").click();
    await expect(page.getByTestId("roomName")).toHaveText("Team lunch");
    await page.getByTestId("addApplicationButton").click();
    await page.getByTestId("createPollButton").click();
    await page.getByTestId("createPollQuestionInput").fill("Where do we hold the team lunch?");
    await page.getByRole("button", { name: "Add answer" }).click();
    await page.getByTestId("createPollAnswerInput-0").fill("Italian place");
    await page.getByTestId("createPollAnswerInput-1").fill("Sushi bar");
    await page.getByTestId("createPollAnswerInput-2").fill("Picnic in the park");
    await shot(page, "polls-create.png", await clipOf(page.locator(".popup, [role=dialog]").first()));
});
