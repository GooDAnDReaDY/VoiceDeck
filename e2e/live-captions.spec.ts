import { test, expect } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

const prefs = {
  source: "system",
  from: "en",
  to: "ru",
  show_original: true,
  font_size: 24,
  opacity: 50,
  save_history: false,
};

const captionState = {
  active: true,
  status: "caption",
  source: "Hello world",
  translation: "Привет мир",
  dropped: 0,
  message: null,
  prefs,
};

test("live captions overlay shows both lines and follows events", async ({ page }) => {
  await page.setViewportSize({ width: 860, height: 140 });
  await installTauriMock(page, "live", { get_live_captions_state: captionState });
  await page.goto(`${root}live.html`);
  await expect(page.getByText("Hello world", { exact: true })).toBeVisible();
  await expect(page.getByText("Привет мир", { exact: true })).toBeVisible();
  const card = page.locator(".live-caption-card");
  await expect(card).toHaveCSS("font-size", "24px");
  expect(
    await card.evaluate((el) => getComputedStyle(el).getPropertyValue("--live-opacity").trim()),
  ).toBe("0.5");

  const emit = (name: string, payload: unknown) =>
    page.evaluate(
      (detail) => {
        window.dispatchEvent(new CustomEvent("vd-test-event", { detail }));
      },
      { name, payload },
    );
  await emit("live-captions", {
    ...captionState,
    source: "Good morning",
    translation: "Доброе утро",
    prefs: { ...prefs, show_original: false },
  });
  await expect(page.getByText("Доброе утро", { exact: true })).toBeVisible();
  await expect(page.getByText("Good morning", { exact: true })).toHaveCount(0);
});

test("studio live captions card starts and stops the session", async ({ page }) => {
  await page.setViewportSize({ width: 920, height: 620 });
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page.getByRole("button", { name: "Input & Output" }).click();
  await expect(page.getByText("Live captions & translation", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Start live captions", exact: true }).click();
  await expect
    .poll(async () => (await recordedCalls(page)).some((c) => c.cmd === "live_captions_start"))
    .toBe(true);

  const emit = (name: string, payload: unknown) =>
    page.evaluate(
      (detail) => {
        window.dispatchEvent(new CustomEvent("vd-test-event", { detail }));
      },
      { name, payload },
    );
  await emit("live-captions", { ...captionState, active: true });
  await page.getByRole("button", { name: "Stop live captions", exact: true }).click();
  await expect
    .poll(async () => (await recordedCalls(page)).some((c) => c.cmd === "live_captions_stop"))
    .toBe(true);
});
