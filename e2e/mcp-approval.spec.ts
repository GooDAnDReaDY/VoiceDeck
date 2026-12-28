import { test, expect } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

test("MCP approval card sends the chosen decision", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page.evaluate(() => {
    window.dispatchEvent(
      new CustomEvent("vd-test-event", {
        detail: {
          name: "mcp-approval",
          payload: {
            id: "approval-1",
            tool: "voicedeck_history_search",
            domain: "history.read",
            args_hash: "abcdef123456",
          },
        },
      }),
    );
  });
  const dialog = page.getByRole("dialog", { name: "MCP tool requests permission" });
  await expect(dialog).toBeVisible();
  await expect(dialog.getByText(/voicedeck_history_search/)).toBeVisible();
  await dialog.getByRole("button", { name: "Allow once" }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) =>
          call.cmd === "mcp_approval_decision" &&
          call.args?.["id"] === "approval-1" &&
          call.args?.["decision"] === "once",
      ),
    )
    .toBe(true);
  await expect(dialog).toBeHidden();
});

test("MCP approval panel queues parallel requests independently", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page.evaluate(() => {
    const emit = (payload: Record<string, unknown>) =>
      window.dispatchEvent(new CustomEvent("vd-test-event", { detail: { name: "mcp-approval", payload } }));
    emit({
      id: "approval-a",
      tool: "voicedeck_history_search",
      domain: "history.read",
      args_hash: "aaaaaaaaaaaa",
      expires_in_ms: 60000,
    });
    emit({
      id: "approval-a",
      tool: "voicedeck_history_search",
      domain: "history.read",
      args_hash: "aaaaaaaaaaaa",
      expires_in_ms: 60000,
    });
    emit({
      id: "approval-b",
      tool: "voicedeck_models",
      domain: "models.read",
      args_hash: "bbbbbbbbbbbb",
      expires_in_ms: 60000,
    });
  });
  const dialog = page.getByRole("dialog", { name: "MCP tool requests permission" });
  await expect(dialog.getByRole("group")).toHaveCount(2);
  const first = dialog.getByRole("group", { name: /voicedeck_history_search/ });
  const second = dialog.getByRole("group", { name: /voicedeck_models/ });
  await first.getByRole("button", { name: "Allow once" }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) =>
          call.cmd === "mcp_approval_decision" &&
          call.args?.["id"] === "approval-a" &&
          call.args?.["decision"] === "once",
      ),
    )
    .toBe(true);
  await expect(dialog).toBeVisible();
  await expect(first).toHaveCount(0);
  await expect(second).toBeVisible();
  await second.getByRole("button", { name: "Deny" }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) =>
          call.cmd === "mcp_approval_decision" &&
          call.args?.["id"] === "approval-b" &&
          call.args?.["decision"] === "deny",
      ),
    )
    .toBe(true);
  await expect(dialog).toBeHidden();
});

test("expired MCP approval leaves the queue usable", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page.evaluate(() => {
    window.dispatchEvent(
      new CustomEvent("vd-test-event", {
        detail: {
          name: "mcp-approval",
          payload: {
            id: "approval-expired",
            tool: "voicedeck_history_search",
            domain: "history.read",
            args_hash: "cccccccccccc",
            expires_in_ms: 500,
          },
        },
      }),
    );
  });
  const dialog = page.getByRole("dialog", { name: "MCP tool requests permission" });
  await expect(dialog).toBeVisible();
  await expect(dialog).toBeHidden();
  await page.evaluate(() => {
    window.dispatchEvent(
      new CustomEvent("vd-test-event", {
        detail: {
          name: "mcp-approval",
          payload: {
            id: "approval-fresh",
            tool: "voicedeck_models",
            domain: "models.read",
            args_hash: "dddddddddddd",
            expires_in_ms: 60000,
          },
        },
      }),
    );
  });
  await expect(dialog.getByRole("group", { name: /voicedeck_models/ })).toBeVisible();
  await dialog.getByRole("button", { name: "Allow once" }).click();
  await expect(dialog).toBeHidden();
});
