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

test("bottom tab bar stays anchored at the bottom if visualViewport stays shrunk with no input focused", async ({
  page,
}) => {
  const gw = new MockGateway();
  await gw.install(page);
  await page.goto("/");

  const nav = page.getByRole("navigation", { name: "Primary navigation" });
  await expect(nav).toBeVisible();

  // Simulate iOS Standalone PWA leaving visualViewport.height stuck at keyboard height after
  // switching back from another app or leaving chat.
  await page.evaluate(() => {
    const vv = window.visualViewport;
    if (vv) {
      Object.defineProperty(vv, "height", { configurable: true, get: () => 500 });
      vv.dispatchEvent(new Event("resize"));
    }
    window.dispatchEvent(new Event("focus"));
  });

  const viewportHeight = page.viewportSize()!.height;
  await expect
    .poll(async () => {
      const box = await nav.boundingBox();
      return box ? Math.round(box.y + box.height) : 0;
    })
    .toBe(viewportHeight);
  expect(
    await page.evaluate(() => document.documentElement.style.getPropertyValue("--app-height")),
  ).toBe("");

  // Simulate opening chat, focusing the composer so the keyboard shrinks visualViewport,
  // then navigating Back while WebKit leaves visualViewport.height stuck at 500px.
  await page.getByRole("button", { name: "Open Claude Code in cmob" }).click();
  await expect(ui.composer(page)).toBeVisible();
  await ui.composer(page).focus();
  await page.evaluate(() => {
    window.visualViewport?.dispatchEvent(new Event("resize"));
  });
  await expect
    .poll(() =>
      page.evaluate(() => document.documentElement.style.getPropertyValue("--app-height")),
    )
    .toBe("500px");

  await page.getByRole("button", { name: "Back to cmob" }).click();
  await expect(nav).toBeVisible();
  await expect
    .poll(async () => {
      const box = await nav.boundingBox();
      return box ? Math.round(box.y + box.height) : 0;
    })
    .toBe(viewportHeight);
  expect(
    await page.evaluate(() => document.documentElement.style.getPropertyValue("--app-height")),
  ).toBe("");
});
