import { test, expect } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

test("profanity filter switch reaches writing prefs", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page.getByRole("button", { name: "Input & Output" }).click();
  const toggle = page.getByRole("button", { name: "Mask swear words" });
  await expect(toggle).toHaveAttribute("aria-pressed", "false");
  await toggle.click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) => c.cmd === "set_writing_prefs" && c.args?.["profanity_filter"] === true,
      ),
    )
    .toBe(true);
});

test("pre-roll audio size reaches audio prefs", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page.getByRole("button", { name: "Input & Output" }).click();
  await page.locator("details.vd-advanced-card summary").click();
  const row = page.getByRole("group", { name: "Audio before the hotkey, ms" });
  const field = row.getByRole("spinbutton");
  await expect(field).toHaveValue("500");
  await field.fill("2000");
  await field.press("Enter");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) => c.cmd === "set_audio_prefs" && c.args?.["pre_roll_ms"] === 2000,
      ),
    )
    .toBe(true);
});
