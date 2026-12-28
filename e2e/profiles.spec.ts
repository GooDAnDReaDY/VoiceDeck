import { test, expect } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

test("site profile edits save domains, path and highlight shadowed hosts", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page
    .getByRole("navigation", { name: "Studio navigation" })
    .getByRole("button", { name: "Dictionary & Rules" })
    .click();

  await page.getByRole("button", { name: "Add site profile" }).click();
  await page.getByRole("button", { name: "Add site profile" }).click();
  const types = page.getByLabel("Profile type");
  await expect(types).toHaveCount(2);
  await expect(types.nth(0)).toHaveValue("domain");

  const bundleInputs = page.getByLabel("App IDs (comma-separated)");
  const hostInputs = page.getByLabel("Sites, one per line");
  await bundleInputs.nth(0).fill("chrome, com.google.Chrome");
  await hostInputs.nth(0).fill("chat.example.com");
  await page.getByLabel("Path prefix (optional)").nth(0).fill("/room");
  await bundleInputs.nth(1).fill("chrome");
  await hostInputs.nth(1).fill("chat.example.com");

  await expect(page.getByText(/chat\.example\.com \(#1\) wins/)).toBeVisible();
  await expect
    .poll(async () => {
      const calls = await recordedCalls(page);
      const last = [...calls].reverse().find((call) => call.cmd === "set_app_modes");
      const modes = (last?.args?.["modes"] ?? []) as Array<Record<string, unknown>>;
      return (
        modes.length === 2 &&
        modes[0].match_type === "domain" &&
        JSON.stringify(modes[0].bundle_ids) ===
          JSON.stringify(["chrome", "com.google.Chrome"]) &&
        JSON.stringify(modes[0].host_patterns) === JSON.stringify(["chat.example.com"]) &&
        modes[0].path_prefix === "/room"
      );
    })
    .toBe(true);
});
