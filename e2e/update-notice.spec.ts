import { test, expect } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

test("staged update notice offers a restart action", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page.evaluate(() => {
    window.dispatchEvent(
      new CustomEvent("vd-test-event", {
        detail: {
          name: "notice",
          payload: {
            id: 21,
            code: "update.ready",
            severity: "info",
            message: "VoiceDeck 0.2.13 was downloaded — it will be installed at the next launch",
            context: { version: "0.2.13", action: "restart_update" },
            timestamp: Date.now(),
            count: 1,
            ttl_ms: 0,
          },
        },
      }),
    );
  });
  await expect(
    page.getByText("Version 0.2.13 is ready; it will install on the next launch."),
  ).toBeVisible();
  await page.getByRole("button", { name: "Restart now" }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some((call) => call.cmd === "install_available_update"),
    )
    .toBe(true);
});
