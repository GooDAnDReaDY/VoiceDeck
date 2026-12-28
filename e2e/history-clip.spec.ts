import { test, expect } from "@playwright/test";
import { installTauriMock } from "./mock";

const root = "http://127.0.0.1:4173/";

const entry = {
  id: "clip-e1",
  created_at: String(Math.floor(Date.now() / 1000)),
  duration_ms: 2000,
  text: "Привет, мир.",
  translation: null,
  audio_file: "vd-clip-e1.wav",
  favorite: false,
  tags: [],
  model: "gigaam",
  source: "file",
  words: [
    { start_ms: 100, end_ms: 600, text: "Привет," },
    { start_ms: 700, end_ms: 1500, text: "мир." },
  ],
};

test("late word clip responses cannot overlap the latest click", async ({ page }) => {
  await installTauriMock(page, "studio", {
    list_history: [entry],
    get_history_audio_clip: new ArrayBuffer(44),
  });
  await page.addInitScript(() => {
    const log = { plays: [] as string[], pauses: 0, instances: 0 };
    (window as unknown as { __audioLog: typeof log }).__audioLog = log;
    class FakeAudio {
      src: string;
      onended: (() => void) | null = null;
      onloadedmetadata: (() => void) | null = null;
      ontimeupdate: (() => void) | null = null;
      currentTime = 0;
      duration = 1;
      paused = true;
      constructor(src = "") {
        this.src = src;
        log.instances += 1;
      }
      play() {
        log.plays.push(this.src);
        this.paused = false;
        return Promise.resolve();
      }
      pause() {
        log.pauses += 1;
        this.paused = true;
      }
    }
    (window as unknown as { Audio: typeof FakeAudio }).Audio = FakeAudio;
    URL.createObjectURL = () => "blob:fake-clip";
    URL.revokeObjectURL = () => {};
  });
  await page.goto(root);
  await page.getByRole("navigation").getByRole("button", { name: "History", exact: true }).click();
  await page.evaluate(() => {
    const internals = (
      window as unknown as {
        __TAURI_INTERNALS__: { invoke: (cmd: string, args?: unknown) => Promise<unknown> };
      }
    ).__TAURI_INTERNALS__;
    const original = internals.invoke;
    const pending = new Map<number, () => void>();
    (window as unknown as { __resolveClip: (ms: number) => void }).__resolveClip = (ms) => {
      const resolve = pending.get(ms);
      if (resolve) {
        pending.delete(ms);
        resolve();
      }
    };
    internals.invoke = (cmd: string, args?: unknown) => {
      if (cmd === "get_history_audio_clip") {
        const ms = Number((args as { start_ms?: number } | undefined)?.start_ms ?? 0);
        return new Promise((resolve) => {
          pending.set(ms, () => resolve(new ArrayBuffer(44)));
        });
      }
      return original(cmd, args);
    };
  });
  const audioLog = () =>
    page.evaluate(
      () =>
        (
          window as unknown as {
            __audioLog: { plays: string[]; pauses: number; instances: number };
          }
        ).__audioLog,
    );
  const resolveClip = (ms: number) =>
    page.evaluate((value) => {
      (window as unknown as { __resolveClip: (ms: number) => void }).__resolveClip(value);
    }, ms);

  await page.getByRole("button", { name: "Привет,", exact: true }).click();
  await page.getByRole("button", { name: "мир.", exact: true }).click();
  await resolveClip(700);
  await expect.poll(async () => (await audioLog()).instances).toBe(1);
  await resolveClip(100);
  await page.waitForTimeout(50);
  let log = await audioLog();
  expect(log.instances).toBe(1);
  expect(log.plays.length).toBe(1);

  // A later click stops the playing clip before starting its own.
  await page.getByRole("button", { name: "Привет,", exact: true }).click();
  await resolveClip(100);
  await expect.poll(async () => (await audioLog()).instances).toBe(2);
  await page.getByRole("button", { name: "мир.", exact: true }).click();
  await expect.poll(async () => (await audioLog()).pauses).toBeGreaterThanOrEqual(1);
  await resolveClip(700);
  await expect.poll(async () => (await audioLog()).instances).toBe(3);
  log = await audioLog();
  expect(log.plays.length).toBe(3);
});
