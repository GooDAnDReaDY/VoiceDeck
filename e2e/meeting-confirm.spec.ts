import { test, expect } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

test("meeting countdown notice offers a cancel action", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page.evaluate(() => {
    window.dispatchEvent(
      new CustomEvent("vd-test-event", {
        detail: {
          name: "notice",
          payload: {
            id: 7,
            code: "meeting.confirm",
            severity: "warn",
            message: "Meeting recording starts in 5 s — you can cancel",
            context: { action: "cancel_meeting_confirm", token: 1, seconds: 5 },
            timestamp: Date.now(),
            count: 1,
            ttl_ms: 6000,
          },
        },
      }),
    );
  });
  await expect(page.getByText("Meeting recording starts in 5 s")).toBeVisible();
  await page.getByRole("button", { name: "Discard" }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some((call) => call.cmd === "meeting_confirm_cancel"),
    )
    .toBe(true);
});

test("meeting tab shows the awaiting-confirmation countdown and cancels", async ({ page }) => {
  const idle = {
    state: "idle",
    session: 1,
    elapsed_ms: 0,
    mic_level: 0,
    system_level: 0,
    error: null,
    history_id: null,
    trigger: null,
    confirmed: null,
    confirm_remaining_ms: null,
  };
  await installTauriMock(page, "studio", {
    meeting_status: {
      ...idle,
      state: "awaiting_meeting_confirm",
      trigger: "auto-detected",
      confirm_remaining_ms: 5000,
    },
    meeting_cancel: idle,
  });
  await page.goto(root);
  await page
    .getByRole("navigation", { name: "Studio navigation" })
    .getByRole("button", { name: "Meetings" })
    .click();
  await expect(page.getByText("Call detected")).toBeVisible();
  await expect(page.getByText("Recording starts in 5 s")).toBeVisible();
  await page.getByRole("button", { name: "Discard" }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some((call) => call.cmd === "meeting_cancel"),
    )
    .toBe(true);
});
