import { test, expect } from "@playwright/test";
import { installTauriMock } from "./mock";

const root = "http://127.0.0.1:4173/";

test.use({ locale: "ru-RU" });

test("preview window follows the system language when ui_language is auto", async ({ page }) => {
  await installTauriMock(page, "preview", { get_ui_language: "auto" });
  await page.goto(`${root}preview.html`);
  await expect(page.getByText("Вставить текст?", { exact: true })).toBeVisible();
  await expect(page.getByTestId("error-boundary")).toHaveCount(0);
  const stored = await page.evaluate(() => localStorage.getItem("voicedeck.lang"));
  expect(stored).toBe("ru");
});
