import { expect, test } from "@playwright/test";
import { MockGateway, assistant, openChat, ui, user } from "./mockGateway";

test.describe("turn status", () => {
  test("working shows Stop + activity, and clears the moment the turn ends", async ({ page }) => {
    const gw = new MockGateway();
    gw.session = {
      lifecycle: "working",
      activity: "Running tests",
      turns: [user("u1", "run the tests")],
    };
    await gw.install(page);
    await openChat(page);

    await expect(ui.stop(page)).toBeVisible();
    await expect(ui.activity(page)).toContainText("Running tests");

    gw.setSession({
      lifecycle: "done",
      turns: [user("u1", "run the tests"), assistant("a1", "All green.")],
    });
    await expect(ui.activity(page)).toHaveCount(0);
    await expect(ui.stop(page)).toHaveCount(0);
    await expect(page.getByText("All green.")).toBeVisible();
  });

  test("a background shell left running after the turn does not keep the chat working", async ({
    page,
  }) => {
    const gw = new MockGateway();
    const finished = {
      id: "a1",
      role: "assistant" as const,
      events: [
        {
          kind: "background-tasks",
          tasks: [{ id: "b1", kind: "command", label: "npm run dev", state: "working" }],
        },
        { kind: "assistant", text: "Dev server is up." },
        { kind: "done" },
      ],
    };
    gw.session = { lifecycle: "done", turns: [user("u1", "start the dev server"), finished] };
    await gw.install(page);
    await openChat(page);

    await expect(page.getByText("Dev server is up.")).toBeVisible();
    await expect(ui.stop(page)).toHaveCount(0);
    await expect(ui.activity(page)).toHaveCount(0);

    // The composer sends right away instead of queueing behind the background job.
    await ui.composer(page).fill("now add a health check");
    await ui.send(page).click();
    await expect
      .poll(() => gw.sent("mobile.chat.send").map((c) => c.params.text))
      .toContain("now add a health check");
  });

  test("a send never makes the chat look working by itself (Orca: pending sends are echo only)", async ({
    page,
  }) => {
    await page.clock.install();
    const gw = new MockGateway();
    // Previous turn was interrupted (Esc): no `done` marker, so nothing else would settle a stuck optimistic state.
    gw.session = {
      lifecycle: "idle",
      turns: [user("u1", "refactor it"), assistant("a1", "Starting the", false)],
    };
    await gw.install(page);
    await openChat(page);

    await ui.composer(page).fill("/model");
    await ui.send(page).click();
    await expect(page.getByText("/model")).toBeVisible();
    await expect(ui.stop(page)).toHaveCount(0);

    // The gateway never pushes a new frame (e.g. a slash command that writes nothing to the transcript).
    await page.clock.fastForward(25_000);
    await expect(ui.activity(page)).toHaveCount(0);
    await expect(ui.stop(page)).toHaveCount(0);
  });

  test("a message typed mid-turn goes straight to the agent instead of a client queue", async ({
    page,
  }) => {
    const gw = new MockGateway();
    gw.session = { lifecycle: "working", turns: [user("u1", "build the feature")] };
    await gw.install(page);
    await openChat(page);
    await expect(ui.stop(page)).toBeVisible();

    await ui.composer(page).fill("also add tests");
    await ui.send(page).click();
    await expect
      .poll(() => gw.sent("mobile.chat.send").map((c) => c.params.text))
      .toContain("also add tests");
  });

  test("tapping Stop hides working at once, even before any hook confirms it", async ({ page }) => {
    const gw = new MockGateway();
    gw.session = {
      lifecycle: "working",
      activity: "Editing files",
      turns: [user("u1", "do the thing")],
    };
    await gw.install(page);
    await openChat(page);

    await ui.stop(page).click();
    await expect.poll(() => gw.sent("mobile.chat.interrupt").length).toBe(1);
    // The gateway still says working (Esc produced no hook yet): the chat must not hang on a spinner.
    await expect(ui.activity(page)).toHaveCount(0);
    await expect(ui.stop(page)).toHaveCount(0);
    await expect(ui.send(page)).toBeVisible();
  });

  test("a subagent started this turn keeps the chat working after the lead finished", async ({
    page,
  }) => {
    const gw = new MockGateway();
    const now = Date.now();
    const lead = (state: string) => ({
      id: "a1",
      role: "assistant" as const,
      events: [
        {
          kind: "subagents",
          group_id: "g1",
          agents: [{ id: "sa1", label: "Explore", state, started_at: now + 500 }],
        },
        { kind: "assistant", text: "Spawned a helper." },
        { kind: "done" },
      ],
    });
    gw.session = {
      lifecycle: "done",
      turns: [{ ...user("u1", "investigate"), timestamp: now }, lead("working")],
    };
    await gw.install(page);
    await openChat(page);
    await expect(ui.stop(page)).toBeVisible();

    gw.setSession({ turns: [{ ...user("u1", "investigate"), timestamp: now }, lead("completed")] });
    await expect(ui.stop(page)).toHaveCount(0);
  });

  test("waiting for approval is not shown as working", async ({ page }) => {
    const gw = new MockGateway();
    gw.session = {
      lifecycle: "waiting",
      awaiting_prompt: "Bash: rm -rf build",
      turns: [
        user("u1", "clean the build"),
        {
          id: "a1",
          role: "assistant",
          events: [
            {
              kind: "tool-start",
              tool_id: "t1",
              name: "Bash",
              detail: '{"command":"rm -rf build"}',
            },
          ],
        },
      ],
    };
    await gw.install(page);
    await openChat(page);
    await expect(page.getByText("rm -rf build").first()).toBeVisible();
    await expect(ui.activity(page)).toHaveCount(0);
  });
});
