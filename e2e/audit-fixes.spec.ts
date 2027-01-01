import { test, expect } from "@playwright/test";
import { fixtures, installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

test("focus and blur without edits do not clear output settings", async ({ page }) => {
  const output = {
    ...(fixtures.get_output_prefs as Record<string, unknown>),
    paste_fallback_app: "notepad",
    insertion_whitelist: "edit, richedit20w",
  };
  await installTauriMock(page, "studio", {
    get_ui_mode: "expert",
    get_output_prefs: output,
  });
  await page.goto(root);
  await page
    .getByRole("navigation")
    .getByRole("button", { name: "Input & Output" })
    .click();
  for (const name of ["Open if pasting fails", "Verified controls"]) {
    const input = page.getByRole("textbox", { name });
    await expect(input).toHaveValue(
      name === "Open if pasting fails" ? "notepad" : "edit, richedit20w",
    );
    await input.focus();
    await page.keyboard.press("Tab");
  }
  const outputWrites = (await recordedCalls(page)).filter((call) => call.cmd === "set_output_prefs");
  expect(outputWrites).toHaveLength(0);
});
