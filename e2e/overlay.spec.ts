import { expect, test } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

test("island follows audio and preserves live preview and status messages", async ({ page }) => {
  await page.setViewportSize({ width: 142, height: 52 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await installTauriMock(page, "overlay", { get_theme: "light" });
  await page.goto("/overlay.html");
  await expect.poll(async () => (await recordedCalls(page)).map(c => c.args?.event)).toContain("mic-level");
  const emit = (name: string, payload: unknown) => page.evaluate(
    detail => { window.dispatchEvent(new CustomEvent("vd-test-event", { detail })); },
    { name, payload },
  );
  const state = (state: string, msg = "") => emit("overlay-state", { state, msg });
  const island = page.locator(".island");
  const bars = island.locator(".bar");
  await expect(island).toHaveCount(0);
  await state("recording");
  await expect(bars).toHaveCount(22);
  await expect(island).toHaveText("");
  await expect(island).toHaveCSS("background-color", "rgb(34, 34, 33)");
  await expect(bars.first()).toHaveCSS("background-color", "rgb(255, 118, 45)");
  const height = () => bars.nth(11).evaluate(el => el.getBoundingClientRect().height);
  await expect.poll(height).toBeCloseTo(4);
  // Reduced motion freezes the JS-driven waveform at rest (#401).
  for (let i = 0; i < 12; i++) await emit("mic-level", { rms: 0.1 });
  await page.waitForTimeout(100);
  await expect.poll(height).toBeCloseTo(4);
  await expect(island).toHaveCSS("height", "52px");
  await page.setViewportSize({ width: 360, height: 64 });
  await expect(island).toHaveCSS("width", "142px");
  await emit("stream-preview", "Live text");
  await expect(island).toHaveText("Live text");
  await state("transcribing");
  await expect(island).toHaveText("");
  await emit("overlay-state", { state: "transcribing", msg: "", progress: 42 });
  await expect(island).toHaveText("42%");
  await state("transcribing");
  await expect(island).toHaveText("");
  await expect(bars.first()).toHaveCSS("animation-name", "none");
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await expect(bars.first()).toHaveCSS("animation-name", "island-wave");
  // Without reduced motion the live waveform follows the mic level again.
  await state("recording");
  for (let i = 0; i < 12; i++) await emit("mic-level", { rms: 0.1 });
  await expect.poll(height).toBeCloseTo(40);
  await emit("mic-level", { rms: 0 });
  await expect.poll(height).toBeCloseTo(4);
  await state("no_speech", "No speech");
  await expect(island).toHaveText("No speech");
  await state("error", "Error");
  await expect(island).toHaveText("Error");
  await state("done");
  await expect(island).toHaveCount(0);
});
