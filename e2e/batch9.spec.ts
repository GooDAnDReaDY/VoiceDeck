import { test, expect } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

test("paste fallback app is saved through output prefs", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page.getByRole("button", { name: "Input & Output" }).click();
  const field = page.getByRole("textbox", { name: "Open if pasting fails" });
  await expect(field).toBeVisible();
  await field.fill("notepad");
  await field.press("Enter");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) =>
          c.cmd === "set_output_prefs" &&
          c.args?.["paste_fallback_app"] === "notepad",
      ),
    )
    .toBe(true);
});

test("download limit is saved through app behavior", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page
    .getByRole("navigation", { name: "Studio navigation" })
    .getByRole("button", { name: "System & Logs" })
    .click();
  const field = page.getByRole("spinbutton", { name: "Download limit, KB/s" });
  await expect(field).toBeVisible();
  await field.fill("256");
  await field.press("Enter");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) =>
          c.cmd === "set_app_behavior" && c.args?.["download_limit_kbps"] === 256,
      ),
    )
    .toBe(true);
});
