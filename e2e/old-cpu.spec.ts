import { test, expect } from "@playwright/test";
import { installTauriMock } from "./mock";

const root = "http://127.0.0.1:4173/";

test("the AI card shows the rule-based fallback on a CPU without SSE4.2", async ({ page }) => {
  await installTauriMock(page, "studio", {
    cleanup_model_status: {
      installed: null,
      bundled: "ru-v37",
      last_check: null,
      error: null,
      models: [],
      neural_supported: false,
    },
  });
  await page.goto(root);
  await page
    .getByRole("navigation", { name: "Studio navigation" })
    .getByRole("button", { name: "Dictionary & Rules" })
    .click();
  await expect(
    page.getByText("CPU without SSE4.2: rule-based Polish runs without the neural model"),
  ).toBeVisible();
});
