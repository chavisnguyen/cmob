import { expect, test } from "@playwright/test";
import { MockGateway, ui, user } from "./mockGateway";

test("an agent waiting for the user is on top of the home screen, one tap from its chat", async ({
  page,
}) => {
  const gw = new MockGateway();
  gw.session = { lifecycle: "waiting", turns: [user("u1", "deploy it")] };
  await gw.install(page);
  await page.goto("/");

  const needsYou = page.getByRole("region", { name: "Needs you" });
  await needsYou.getByRole("button", { name: /Claude Code/ }).click();
  await expect(ui.composer(page)).toBeVisible();

  // Back returns to where the tap was made, not to the tab list.
  await page.getByRole("button", { name: "Back to cmob" }).click();
  await expect(needsYou).toBeVisible();
});

test("home lists each agent under its workspace and hides Needs you when nothing waits", async ({
  page,
}) => {
  const gw = new MockGateway();
  await gw.install(page);
  await page.goto("/");

  await expect(page.getByRole("button", { name: "Open Claude Code in cmob" })).toBeVisible();
  await expect(page.getByRole("region", { name: "Needs you" })).toHaveCount(0);
  await page.getByRole("button", { name: "Open Claude Code in cmob" }).click();
  await expect(ui.composer(page)).toBeVisible();
});
