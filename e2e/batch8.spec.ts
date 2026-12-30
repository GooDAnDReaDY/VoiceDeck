import { test, expect } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

const hotkeyFixture = {
  transcribe: "ctrl+space",
  cancel: "escape",
  mode: "hold_or_toggle",
  hold_threshold_ms: 300,
  mouse_button: "none",
  postprocess: "ctrl+alt+space",
  translate: "ctrl+alt+t",
  paste_last: "ctrl+alt+v",
  command: "ctrl+alt+c",
  pause: "ctrl+alt+p",
  search: "ctrl+alt+s",
  edit: "ctrl+alt+e",
  undo: "ctrl+alt+z",
  translate_selection: "ctrl+alt+y",
};

test("ready-made term set toggles words into and out of custom words", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page
    .getByRole("navigation", { name: "Studio navigation" })
    .getByRole("button", { name: "Dictionary & Rules" })
    .click();

  const set = page.getByRole("button", { name: /Russian IT slang/ });
  await expect(set).toHaveAttribute("aria-pressed", "false");
  await set.click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) =>
          c.cmd === "set_writing_prefs" &&
          Array.isArray(c.args?.["custom_words"]) &&
          (c.args?.["custom_words"] as string[]).includes("коммит") &&
          (c.args?.["custom_words"] as string[]).includes("пул-реквест"),
      ),
    )
    .toBe(true);
  await expect(set).toHaveAttribute("aria-pressed", "true");

  await set.click();
  await expect
    .poll(async () => {
      const calls = await recordedCalls(page);
      const last = [...calls].reverse().find((c) => c.cmd === "set_writing_prefs");
      const words = (last?.args?.["custom_words"] ?? []) as string[];
      return words.length === 0;
    })
    .toBe(true);
  await expect(set).toHaveAttribute("aria-pressed", "false");
});

test("translate-selection hotkey is captured into the hotkey config", async ({ page }) => {
  await installTauriMock(page, "studio", { get_hotkey_config: hotkeyFixture });
  await page.goto(root);
  await page.getByRole("button", { name: "Input & Output" }).click();
  const capture = page.getByRole("button", { name: "ctrl+alt+y" });
  await expect(capture).toBeVisible();
  await capture.click();
  await page.keyboard.press("Control+Alt+u");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) =>
          c.cmd === "set_hotkey_config" &&
          (c.args?.["config"] as { translate_selection?: string } | undefined)
            ?.translate_selection === "lctrl+lalt+u",
      ),
    )
    .toBe(true);
});

test("replace-selection translation switch reaches output prefs", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page.getByRole("button", { name: "Input & Output" }).click();
  const toggle = page.getByRole("button", { name: "Replace the selection with the translation" });
  await expect(toggle).toHaveAttribute("aria-pressed", "false");
  await toggle.click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) =>
          c.cmd === "set_output_prefs" && c.args?.["translate_selection_replace"] === true,
      ),
    )
    .toBe(true);
});


test("right Ctrl is captured as rctrl in the hotkey config", async ({ page }) => {
  await installTauriMock(page, "studio", { get_hotkey_config: hotkeyFixture });
  await page.goto(root);
  await page.getByRole("button", { name: "Input & Output" }).click();
  const capture = page.getByRole("button", { name: "ctrl+space", exact: true });
  await expect(capture).toBeVisible();
  await capture.click();
  await page.keyboard.down("ControlRight");
  await page.keyboard.press("Space");
  await page.keyboard.up("ControlRight");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) =>
          c.cmd === "set_hotkey_config" &&
          (c.args?.["config"] as { transcribe?: string } | undefined)?.transcribe ===
            "rctrl+space",
      ),
    )
    .toBe(true);
});

test("capturing a shortcut already assigned to another role is rejected in the UI", async ({ page }) => {
  await installTauriMock(page, "studio", { get_hotkey_config: hotkeyFixture });
  await page.goto(root);
  await page.getByRole("button", { name: "Input & Output" }).click();
  const capture = page.getByRole("button", { name: "ctrl+alt+y" });
  await expect(capture).toBeVisible();
  await capture.click();
  await page.keyboard.press("Control+Alt+t");
  await expect(
    page.getByText("This shortcut is already assigned to another action. Choose a different combination."),
  ).toBeVisible();
  await expect(capture).toHaveText("ctrl+alt+y");
  expect(
    (await recordedCalls(page)).some((c) => c.cmd === "set_hotkey_config"),
  ).toBe(false);
});
