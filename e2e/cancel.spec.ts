import { test, expect } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

const hotkeyFixture = {
  transcribe: "ctrl+space",
  cancel: "escape",
  cancel_mode: "instant",
  mode: "hold_or_toggle",
  hold_threshold_ms: 300,
};

test("cancel mode selector saves double press policy", async ({ page }) => {
  await installTauriMock(page, "studio", { get_hotkey_config: hotkeyFixture });
  await page.goto(root);
  await page.getByRole("button", { name: "Input & Output" }).click();
  const row = page.getByRole("group", { name: "Escape cancel mode" });
  await expect(row).toBeVisible();
  await row.getByRole("button", { name: "Double press" }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) =>
          c.cmd === "set_hotkey_config" &&
          (c.args?.["config"] as { cancel_mode?: string } | undefined)?.cancel_mode ===
            "double",
      ),
    )
    .toBe(true);
});

test("cancel shortcut capture accepts a single function key and resets to Escape", async ({
  page,
}) => {
  await installTauriMock(page, "studio", { get_hotkey_config: hotkeyFixture });
  await page.goto(root);
  await page.getByRole("button", { name: "Input & Output" }).click();
  const row = page.getByRole("group", { name: "Cancel dictation" });
  // The row now has a Reset button next to the capture button.
  const capture = row.getByRole("button").first();
  await expect(capture).toHaveText("escape");
  await capture.click();
  await page.keyboard.press("F10");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) =>
          c.cmd === "set_hotkey_config" &&
          (c.args?.["config"] as { cancel?: string } | undefined)?.cancel === "f10",
      ),
    )
    .toBe(true);
  await expect(capture).toHaveText("f10");
  await capture.click();
  await page.keyboard.press("Escape");
  await expect
    .poll(async () => {
      const calls = await recordedCalls(page);
      const last = [...calls].reverse().find((c) => c.cmd === "set_hotkey_config");
      return (last?.args?.["config"] as { cancel?: string } | undefined)?.cancel === "escape";
    })
    .toBe(true);
});
