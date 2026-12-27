import { test, expect } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

test("models folder card shows the current folder and moves models", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page
    .getByRole("navigation", { name: "Studio navigation" })
    .getByRole("button", { name: "System & Logs" })
    .click();
  await expect(page.getByText("/data/models")).toBeVisible();
  const field = page.getByRole("textbox", { name: "Path to models folder" });
  await field.fill("/data/new-models");
  await page.getByRole("button", { name: "Move models" }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) => c.cmd === "set_models_dir" && c.args?.["path"] === "/data/new-models",
      ),
    )
    .toBe(true);
});
