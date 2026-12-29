import { test, expect } from "@playwright/test";
import { installTauriMock } from "./mock";

test("import hub card is available in System & Logs", async ({ page }) => {
  await page.setViewportSize({ width: 920, height: 620 });
  await installTauriMock(page, "studio");
  await page.goto("http://127.0.0.1:4173/");
  await page.getByRole("button", { name: "System & Logs" }).click();
  await expect(page.getByText("Import Hub", { exact: true })).toBeVisible();
  await expect(page.getByLabel("Source")).toHaveValue("auto");
  await expect(page.getByText(/Supported: JSON/)).toBeVisible();
});
