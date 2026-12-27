import { test, expect } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

test("yo-to-e and the number style reach writing prefs", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page.getByRole("button", { name: "Input & Output" }).click();

  const yo = page.getByRole("button", { name: "Write «е» instead of «ё»" });
  await expect(yo).toHaveAttribute("aria-pressed", "false");
  await yo.click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) => c.cmd === "set_writing_prefs" && c.args?.["yo_to_e"] === true,
      ),
    )
    .toBe(true);

  // The number style segmented control sends the chosen mode together
  // with the current yo_to_e value.
  const numbers = page.getByRole("group", { name: "Numbers in text" });
  await numbers.getByRole("button", { name: "Words" }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) =>
          c.cmd === "set_writing_prefs" &&
          c.args?.["number_style"] === "words" &&
          c.args?.["yo_to_e"] === true,
      ),
    )
    .toBe(true);
  await expect(numbers.getByRole("button", { name: "Words" })).toHaveAttribute(
    "aria-pressed",
    "true",
  );
});

test("save to History switch reaches history prefs", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page
    .getByRole("navigation", { name: "Studio navigation" })
    .getByRole("button", { name: "History" })
    .click();
  const save = page.getByRole("button", { name: "Save to History" });
  await expect(save).toHaveAttribute("aria-pressed", "true");
  await save.click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) => c.cmd === "set_history_prefs" && c.args?.["save_history"] === false,
      ),
    )
    .toBe(true);
});
