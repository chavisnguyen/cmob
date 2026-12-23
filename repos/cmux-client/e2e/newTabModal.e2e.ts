import { expect, test, type Page } from "@playwright/test";
import { MockGateway } from "./mockGateway";

async function openNewTab(page: Page) {
  await page.getByRole("button", { name: "Tab", exact: true }).click();
  return page.getByRole("dialog", { name: "New Tab" });
}

test("reopening New Tab starts on Terminal Shell with no field focused (no surprise keyboard)", async ({
  page,
}) => {
  const gw = new MockGateway();
  await gw.install(page);
  await page.goto("/");
  await page.getByRole("button", { name: /^cmob 1 tab/ }).click();

  let dialog = await openNewTab(page);
  await dialog.getByText("Custom Command").click();
  await expect(dialog.getByPlaceholder("e.g. htop, python3 main.py")).toBeFocused();
  await dialog.getByRole("button", { name: "Cancel" }).click();

  dialog = await openNewTab(page);
  await expect(dialog.getByPlaceholder("e.g. htop, python3 main.py")).toHaveCount(0);
  expect(await page.evaluate(() => document.activeElement?.tagName)).not.toBe("INPUT");
});

test("modals stay inside the visible viewport when the keyboard shrinks it", async ({ page }) => {
  const gw = new MockGateway();
  await gw.install(page);
  await page.goto("/");
  await page.getByRole("button", { name: /^cmob 1 tab/ }).click();
  const dialog = await openNewTab(page);

  // What `useVisualViewportVars` sets when an on-screen keyboard leaves 360px visible.
  await page.evaluate(() => document.documentElement.style.setProperty("--app-height", "360px"));
  const box = await dialog.boundingBox();
  expect(box).not.toBeNull();
  expect(box!.y).toBeGreaterThanOrEqual(0);
  expect(box!.y + box!.height).toBeLessThanOrEqual(360 + 1);
});
