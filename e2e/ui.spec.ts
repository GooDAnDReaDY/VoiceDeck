import { test, expect } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

test("studio shell boots and renders the workspace", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await expect(page.getByRole("button", { name: "Overview & Deck" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Input & Output" })).toBeVisible();
  await expect(page.getByText("Local dictation")).toBeVisible();
});

test("input and output toggles reach the backend", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page.getByRole("button", { name: "Input & Output" }).click();
  await expect(page.getByText(/Hold Space/i)).toBeVisible();
  // Fixture default is on: toggling calls set_audio_prefs with false.
  await page.getByRole("button", { name: /Hold Space/i }).click();
  const calls = await recordedCalls(page);
  expect(
    calls.some(
      (c) => c.cmd === "set_audio_prefs" && c.args?.["hold_space_mute"] === false,
    ),
  ).toBeTruthy();
});

test("flyout surface renders", async ({ page }) => {
  await installTauriMock(page, "main");
  await page.goto(root);
  await expect(page.getByText("Recent dictations")).toBeVisible();
  await expect(page.getByText(/Translate/i)).toBeVisible();
});
