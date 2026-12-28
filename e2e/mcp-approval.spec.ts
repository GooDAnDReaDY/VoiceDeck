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
