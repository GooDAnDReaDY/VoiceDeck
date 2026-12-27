import { test, expect } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

test("preview switch reaches writing prefs", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page.getByRole("button", { name: "Input & Output" }).click();
  const toggle = page.getByRole("button", { name: "Preview before inserting" });
  await expect(toggle).toHaveAttribute("aria-pressed", "false");
  await toggle.click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) => c.cmd === "set_writing_prefs" && c.args?.["preview_before_insert"] === true,
      ),
    )
    .toBe(true);
});

test("preview window sends the chosen variant", async ({ page }) => {
  await installTauriMock(page, "preview");
  await page.goto(`${root}preview.html`);
  await expect(page.getByText("Raw text.", { exact: true })).toBeVisible();
  await expect(page.getByText("raw text", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Insert original" }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) => c.cmd === "preview_choose" && c.args?.["choice"] === "original",
      ),
    )
    .toBe(true);
});
