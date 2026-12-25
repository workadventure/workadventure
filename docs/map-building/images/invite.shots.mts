import { expect, test } from "@playwright/test";
import { badge, enter, newPage, putMap, shot } from "../../../tests/docs-screenshots/helpers";

test("invite", async ({ browser, request }) => {
    await putMap(request, "docs-invite/office.wam");
    await using page = await newPage(browser);
    await page.setViewportSize({ width: 1280, height: 720 });
    await enter(page, "docs-invite/office.wam", "David");

    const share = page.getByRole("button", { name: "Share", exact: true });
    await share.click();
    const copy = page.getByRole("button", { name: "Copy", exact: true });
    await expect(copy).toBeVisible();
    await page.locator("label[for=showZoneSelect]").first().click();
    await expect(page.getByText("Select the entry point")).toBeVisible();

    await badge(page, share, 1);
    await badge(page, copy, 2);
    await badge(page, page.locator("label[for=showZoneSelect]").first(), 3);
    await shot(page, "invite.png");
});
