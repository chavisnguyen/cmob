import { expect, test } from "@playwright/test";
import { MockGateway, assistant, openChat, user } from "./mockGateway";

// 1x1 PNG.
const PNG =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

test("tool screenshots render as tappable thumbnails, fetched lazily by id", async ({ page }) => {
  const gw = new MockGateway();
  gw.on("mobile.chat.readImage", () => ({ media_type: "image/png", data: PNG }));
  gw.session = {
    lifecycle: "done",
    turns: [
      user("u1", "check the login page"),
      {
        id: "a1",
        role: "assistant",
        events: [
          {
            kind: "tool-start",
            tool_id: "t1",
            name: "mcp__browser__computer",
            detail: '{"action":"screenshot"}',
          },
          { kind: "tool-end", tool_id: "t1", ok: true, detail: "Took a screenshot" },
          { kind: "tool-image", tool_id: "t1", image_id: "r-1#0", media_type: "image/png" },
          { kind: "assistant", text: "The login page renders fine." },
          { kind: "done" },
        ],
      },
    ],
  };
  await gw.install(page);
  await openChat(page);

  const thumb = page.getByRole("button", { name: "View attached image" });
  await expect(thumb.locator("img")).toBeVisible();
  expect(gw.sent("mobile.chat.readImage")[0]?.params.image_id).toBe("r-1#0");

  await thumb.click();
  await expect(page.getByRole("dialog", { name: "Image preview" })).toBeVisible();
});

test("the composer shows the chat provider's 5h and 7d quota", async ({ page }) => {
  const gw = new MockGateway();
  gw.usage = {
    updated_at: Date.now(),
    providers: [
      {
        provider: "claude",
        display_name: "Claude Code",
        status: "ok",
        session: { used_percent: 42, window_minutes: 300 },
        weekly: { used_percent: 81, window_minutes: 10080 },
        updated_at: Date.now(),
      },
      {
        provider: "codex",
        display_name: "Codex",
        status: "ok",
        session: { used_percent: 7, window_minutes: 300 },
        updated_at: Date.now(),
      },
    ],
  };
  gw.session = { lifecycle: "done", turns: [user("u1", "hi"), assistant("a1", "Hello!")] };
  await gw.install(page);
  await openChat(page);

  await expect(page.getByText(/5h\s*42%/)).toBeVisible();
  await expect(page.getByText(/7d\s*81%/)).toBeVisible();
  await expect(page.getByText(/5h\s*7%/)).toHaveCount(0);
});
