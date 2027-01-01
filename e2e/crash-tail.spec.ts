import { test, expect } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

test("crash report log tail is an explicit off-by-default opt-in", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page.getByRole("navigation").getByRole("button", { name: "System & Logs" }).click();
  const toggle = page.getByRole("button", { name: "Include log tail in crash reports" });
  await expect(toggle).toBeVisible();
  await expect(toggle).toHaveAttribute("aria-pressed", "false");
  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-pressed", "true");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) =>
          call.cmd === "set_app_behavior" && call.args?.["crash_report_log_tail"] === true,
      ),
    )
    .toBe(true);
});
