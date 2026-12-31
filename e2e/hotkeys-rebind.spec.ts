import { test, expect } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

const defaults = {
  transcribe: "ctrl+space",
  cancel: "escape",
  cancel_mode: "instant",
  mode: "hold_or_toggle",
  hold_threshold_ms: 300,
  mouse_button: "none",
  postprocess: "ctrl+alt+space",
  translate: "ctrl+alt+t",
  paste_last: "ctrl+alt+v",
  command: "ctrl+alt+c",
  search: "ctrl+alt+s",
  pause: "ctrl+alt+p",
  edit: "ctrl+alt+e",
  undo: "ctrl+alt+z",
  translate_selection: "ctrl+alt+y",
  live_captions: "ctrl+alt+l",
};

async function openHotkeys(
  page: import("@playwright/test").Page,
  hotkey: Record<string, unknown>,
  overrides: Record<string, unknown> = {},
) {
  await installTauriMock(page, "studio", {
    get_hotkey_config: hotkey,
    get_hotkey_defaults: defaults,
    ...overrides,
  });
  await page.goto(root);
  await page.getByRole("button", { name: "Input & Output" }).click();
}

test("capturing a shortcut suspends hotkeys and resumes when it ends", async ({ page }) => {
  await openHotkeys(page, { ...defaults, transcribe: "alt+d" });
  await page.getByRole("button", { name: "alt+d" }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) => c.cmd === "set_hotkey_capture" && c.args?.["active"] === true,
      ),
    )
    .toBe(true);
  // Pressing the current dictation combination while capturing must not
  // start a recording or change the shortcut.
  await page.keyboard.press("Alt+d");
  const duringCapture = await recordedCalls(page);
  expect(
    duringCapture.some((c) => c.cmd === "capture_start" || c.cmd === "toggle_capture_pause"),
  ).toBe(false);
  expect(
    duringCapture.some((c) => {
      if (c.cmd !== "set_hotkey_config") return false;
      const transcribe = (c.args?.["config"] as { transcribe?: string } | undefined)
        ?.transcribe;
      return transcribe !== undefined && transcribe !== "alt+d" && transcribe !== "lalt+d";
    }),
  ).toBe(false);
  // Escape cancels the capture and hotkeys come back.
  await page.keyboard.press("Escape");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) => c.cmd === "set_hotkey_capture" && c.args?.["active"] === false,
      ),
    )
    .toBe(true);
  await expect(page.getByRole("button", { name: "alt+d" })).toBeVisible();
});

test("capturing the current dictation combo assigns instead of recording", async ({ page }) => {
  await openHotkeys(page, { ...defaults, transcribe: "alt+d" });
  await page.getByRole("button", { name: "alt+d" }).click();
  await page.keyboard.press("Control+Alt+k");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) =>
          c.cmd === "set_hotkey_config" &&
          (c.args?.["config"] as { transcribe?: string } | undefined)?.transcribe ===
            "lctrl+lalt+k",
      ),
    )
    .toBe(true);
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) => c.cmd === "set_hotkey_capture" && c.args?.["active"] === false,
      ),
    )
    .toBe(true);
});

test("macOS capture offers the Fn key for dictation", async ({ page }) => {
  await openHotkeys(
    page,
    { ...defaults, transcribe: "alt+d" },
    {
      platform_caps: {
        platform: "macos",
        mouse_button: false,
        hold_space_mute: false,
      },
    },
  );
  await page.getByRole("button", { name: "alt+d" }).click();
  await page.getByRole("button", { name: "Fn", exact: true }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) =>
          c.cmd === "set_hotkey_config" &&
          (c.args?.["config"] as { transcribe?: string } | undefined)?.transcribe === "fn",
      ),
    )
    .toBe(true);
});

test("reset, clear and reset-all buttons change the hotkey config", async ({ page }) => {
  await openHotkeys(page, {
    ...defaults,
    transcribe: "alt+d",
    mode: "toggle",
    hold_threshold_ms: 750,
    cancel_mode: "double",
    mouse_button: "middle",
  });
  // Reset one row back to its default.
  await page.getByRole("button", { name: "Reset Shortcut" }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) =>
          c.cmd === "set_hotkey_config" &&
          (c.args?.["config"] as { transcribe?: string } | undefined)?.transcribe ===
            "ctrl+space",
      ),
    )
    .toBe(true);
  // Clear an optional shortcut: the combination is freed.
  await page.getByRole("button", { name: "Clear Dictate + post-process" }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) =>
          c.cmd === "set_hotkey_config" &&
          (c.args?.["config"] as { postprocess?: string } | undefined)?.postprocess === "",
      ),
    )
    .toBe(true);
  await expect(page.getByText("—", { exact: true }).first()).toBeVisible();
  // Reset every hotkey to the defaults.
  await page.getByRole("button", { name: "Reset all hotkeys" }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some((c) => {
        if (c.cmd !== "set_hotkey_config") return false;
        const config = c.args?.["config"] as Record<string, unknown> | undefined;
        return (
          config?.["transcribe"] === "ctrl+space" &&
          config?.["postprocess"] === "ctrl+alt+space" &&
          config?.["live_captions"] === "ctrl+alt+l" &&
          config?.["mode"] === "toggle" &&
          config?.["hold_threshold_ms"] === 750 &&
          config?.["cancel_mode"] === "double" &&
          config?.["mouse_button"] === "middle"
        );
      }),
    )
    .toBe(true);
});
