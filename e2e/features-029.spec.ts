import { test, expect } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

test("meeting records, confirms discard, stops and reports finish errors", async ({ page }) => {
  await installTauriMock(page, "studio", { meeting_status: {
    state: "idle", session: 0, elapsed_ms: 0, mic_level: 0, system_level: 0, error: null, history_id: null,
  } });
  await page.goto(root);
  await page.evaluate(() => {
    const w = window as unknown as { __VD_HANDLERS__: Record<string, unknown> };
    const recording = {
      state: "recording", session: 1, elapsed_ms: 125000, mic_level: 0.05, system_level: 0.02,
      error: null, history_id: null,
    };
    const idle = {
      state: "idle", session: 1, elapsed_ms: 0, mic_level: 0, system_level: 0, error: null, history_id: null,
    };
    let started = false;
    w.__VD_HANDLERS__.meeting_start = () => {
      started = true;
      return recording;
    };
    w.__VD_HANDLERS__.meeting_status = () => (started ? recording : idle);
    w.__VD_HANDLERS__.meeting_stop = () => {
      started = false;
      return { ...recording, state: "processing", elapsed_ms: 0, mic_level: 0, system_level: 0 };
    };
    w.__VD_HANDLERS__.meeting_cancel = () => {
      started = false;
      return idle;
    };
  });
  await page.getByRole("button", { name: "Meetings" }).click();
  await page.getByRole("button", { name: "Start meeting" }).click();
  await expect(page.getByText("Recording meeting")).toBeVisible();
  await expect(page.getByText("02:05")).toBeVisible();
  const bars = page.getByRole("progressbar");
  await expect(bars.nth(0)).toHaveAttribute("aria-valuenow", "45");
  await expect(bars.nth(1)).toHaveAttribute("aria-valuenow", "18");
  await page.getByRole("button", { name: "Discard", exact: true }).click();
  await expect(page.getByRole("button", { name: "Discard recording" })).toBeVisible();
  await page.getByRole("button", { name: "Keep recording" }).click();
  await expect(page.getByRole("button", { name: "Discard recording" })).toHaveCount(0);
  await page.getByRole("button", { name: "Discard", exact: true }).click();
  await page.getByRole("button", { name: "Discard recording" }).click();
  await expect(page.getByRole("button", { name: "Start meeting" })).toBeVisible();
  let calls = await recordedCalls(page);
  expect(calls.some((call) => call.cmd === "meeting_start")).toBeTruthy();
  expect(calls.some((call) => call.cmd === "meeting_cancel")).toBeTruthy();

  await page.getByRole("button", { name: "Start meeting" }).click();
  await expect(page.getByText("Recording meeting")).toBeVisible();
  await page.getByRole("button", { name: "Stop & transcribe" }).click();
  await expect(page.getByText(/Transcribing meeting/)).toBeVisible();
  calls = await recordedCalls(page);
  expect(calls.some((call) => call.cmd === "meeting_stop")).toBeTruthy();
  await page.evaluate(() => {
    window.dispatchEvent(new CustomEvent("vd-test-event", {
      detail: { name: "meeting-finished", payload: { ok: false, error: "Microphone unavailable" } },
    }));
  });
  await expect(page.getByRole("alert")).toContainText("Microphone unavailable");
});

test("meeting summary, export and failed retry use the backend", async ({ page }) => {
  const created = String(Math.floor(Date.now() / 1000));
  const entry = {
    id: "m1", created_at: created, duration_ms: 125000, source: "meeting", model: "gigaam",
    text: "You: Hello - Them: Hi", audio_file: "vd-m1.wav", summary: null,
    warnings: ["short_utterance"], status: "partial", tags: [], favorite: false,
    segments: [
      { start_ms: 0, end_ms: 1000, speaker: "you", text: "Hello" },
      { start_ms: 1000, end_ms: 2000, speaker: "them", text: "Hi" },
    ],
  };
  const summarized = { ...entry, summary: "Agreed to ship." };
  await installTauriMock(page, "studio", { list_meeting_history: [entry] });
  await page.goto(root);
  await page.getByRole("button", { name: "Meetings" }).click();
  await expect(page.getByText(/short_utterance/)).toBeVisible();
  await page.evaluate((updated) => {
    const w = window as unknown as { __VD_HANDLERS__: Record<string, unknown> };
    w.__VD_HANDLERS__.summarize_meeting = () =>
      new Promise((resolve) => setTimeout(() => resolve(updated), 120));
    w.__VD_HANDLERS__["plugin:dialog|save"] = () => "/tmp/meeting-m1.md";
  }, summarized);
  await page.getByRole("button", { name: "Generate summary" }).click();
  await expect(page.getByText("Generating summary…")).toBeVisible();
  await expect(page.getByText("Agreed to ship.")).toBeVisible();
  await expect(page.getByText("Summary generated")).toBeVisible();
  let calls = await recordedCalls(page);
  expect(calls.some((call) => call.cmd === "summarize_meeting" && call.args?.["id"] === "m1")).toBeTruthy();

  await page.getByRole("button", { name: "MD", exact: true }).click();
  await expect(page.getByText("Exported: /tmp/meeting-m1.md")).toBeVisible();
  calls = await recordedCalls(page);
  const exported = calls.find((call) => call.cmd === "export_meeting");
  expect(exported?.args?.["id"]).toBe("m1");
  expect(exported?.args?.["format"]).toBe("md");
  expect(exported?.args?.["path"]).toBe("/tmp/meeting-m1.md");

  const failed = {
    ...entry, id: "m2", status: "failed", text: "", segments: null,
    warnings: ["meeting_processing_failed"], summary: null,
  };
  const recovered = {
    ...failed, status: "done", text: "Recovered meeting text", warnings: [],
    segments: [{ start_ms: 0, end_ms: 1000, speaker: "you", text: "Recovered meeting text" }],
  };
  await installTauriMock(page, "studio", { list_meeting_history: [failed] });
  await page.goto(root);
  await page.getByRole("button", { name: "Meetings" }).click();
  await page.evaluate((updated) => {
    const w = window as unknown as {
      __VD_HANDLERS__: Record<string, unknown>;
      __VD_FIXTURES__: Record<string, unknown>;
    };
    w.__VD_HANDLERS__.retranscribe_history = () => {
      w.__VD_FIXTURES__.list_meeting_history = [updated];
      return updated;
    };
  }, recovered);
  await page.getByRole("button", { name: "Retry transcription" }).click();
  await expect(page.getByText("Recovered meeting text").first()).toBeVisible();
  calls = await recordedCalls(page);
  expect(calls.some((call) =>
    call.cmd === "retranscribe_history" && call.args?.["id"] === "m2" && call.args?.["model_id"] === null,
  )).toBeTruthy();
});

test("history adds variants, handles search errors, dates, favorites and audio limits", async ({ page }) => {
  const created = String(Math.floor(Date.now() / 1000));
  const base = {
    id: "var-e1", created_at: created, duration_ms: 2000,
    text: "alpha beta gamma delta", translation: null, audio_file: "vd-var-e1.wav",
    favorite: true, tags: [], model: "model-a", source: "mic", language: "en",
    variants: [
      { id: "base-v1", model: "model-a", text: "alpha beta gamma delta", raw_text: "alpha beta gamma delta", created_at: "100", is_active: true },
      { id: "variant-v2", model: "model-b", text: "alpha beta epsilon delta", raw_text: "alpha beta epsilon delta", created_at: "101", is_active: false },
    ],
  };
  const withThird = {
    ...base,
    variants: [
      ...base.variants,
      { id: "variant-v3", model: "model-c", text: "alpha beta zeta delta", raw_text: "alpha beta zeta delta", created_at: "102", is_active: false },
    ],
  };
  await installTauriMock(page, "studio", {
    list_history: [base],
    search_history: [base],
    get_history_prefs: { history_limit: 2000, retention_days: null, save_dictation_audio: true, audio_storage_limit_mb: 0 },
  });
  await page.goto(root);
  await page.getByRole("navigation").getByRole("button", { name: "History", exact: true }).click();
  await expect(page.getByText("Words: 1234 · WPM: 45.2 · Active days: 4 · Streak: 2 d")).toBeVisible();

  await page.evaluate((updated) => {
    const w = window as unknown as {
      __VD_HANDLERS__: Record<string, unknown>;
      __VD_FIXTURES__: Record<string, unknown>;
    };
    w.__VD_HANDLERS__.retranscribe_history_variant = () => {
      w.__VD_FIXTURES__.list_history = [updated];
      return updated;
    };
  }, withThird);
  await page.getByRole("button", { name: "Add variant" }).click();
  await expect(page.getByRole("button", { name: /model-c/ }).first()).toBeVisible();
  let calls = await recordedCalls(page);
  expect(calls.some((call) =>
    call.cmd === "retranscribe_history_variant" && call.args?.["id"] === "var-e1",
  )).toBeTruthy();

  await page.evaluate(() => {
    const w = window as unknown as { __VD_HANDLERS__: Record<string, unknown> };
    w.__VD_HANDLERS__.search_history = () => Promise.reject("offline");
  });
  const search = page.getByRole("textbox", { name: "Search transcripts…" });
  await search.fill("alpha");
  await expect(page.getByRole("alert")).toContainText("Search failed: offline");

  await page.evaluate((row) => {
    const w = window as unknown as { __VD_HANDLERS__: Record<string, unknown> };
    w.__VD_HANDLERS__.search_history = () => [row];
  }, base);
  await search.fill("from:2024-02-29 alpha");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) =>
          call.cmd === "search_history" &&
          typeof call.args?.["query"] === "string" &&
          /^fromts:\d+ alpha$/.test(call.args["query"] as string),
      ),
    )
    .toBe(true);

  await page.getByRole("button", { name: "Favorites" }).click();
  await search.fill("fav:false alpha");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) => call.cmd === "search_history" && call.args?.["query"] === "fav:false alpha",
      ),
    )
    .toBe(true);
  await search.fill("alpha");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) => call.cmd === "search_history" && call.args?.["query"] === "alpha fav:true",
      ),
    )
    .toBe(true);

  await page.getByRole("combobox", { name: "Recording storage limit" }).selectOption("512");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) => call.cmd === "set_history_prefs" && call.args?.["audio_storage_limit_mb"] === 512,
      ),
    )
    .toBe(true);
  await page.getByRole("combobox", { name: "Recording storage limit" }).selectOption("0");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) => call.cmd === "set_history_prefs" && call.args?.["audio_storage_limit_mb"] === 0,
      ),
    )
    .toBe(true);
});

test("simple mode redirects expert tabs and expert mode restores navigation", async ({ page }) => {
  await installTauriMock(page, "studio", { get_ui_mode: "expert" });
  await page.goto(root);
  await page.getByRole("button", { name: "System & Logs" }).click();
  await expect(page.getByRole("button", { name: "Import settings" })).toBeVisible();
  await page.getByRole("button", { name: "Simple", exact: true }).click();
  await expect(page.getByRole("button", { name: "System & Logs" })).toHaveCount(0);
  await expect(page.getByText("Local dictation")).toBeVisible();
  await page.getByRole("button", { name: "Expert", exact: true }).click();
  await expect(page.getByRole("button", { name: "System & Logs" })).toBeVisible();
  const calls = await recordedCalls(page);
  expect(
    calls.some((call) => call.cmd === "set_ui_mode" && call.args?.["mode"] === "simple"),
  ).toBeTruthy();
  expect(
    calls.some((call) => call.cmd === "set_ui_mode" && call.args?.["mode"] === "expert"),
  ).toBeTruthy();
});

test("flyout search localizes dates, inserts results and ignores stale answers", async ({ page }) => {
  const now = String(Math.floor(Date.now() / 1000));
  const row = (id: string, text: string) => ({ ...baseRow, id, text });
  const baseRow = {
    created_at: now, duration_ms: 1500, translation: null, audio_file: null,
    favorite: false, tags: [], model: "m", source: "mic", language: "en",
  };
  await installTauriMock(page, "main", { list_history: [row("h0", "recent note")] });
  await page.goto(root);
  await page.evaluate((result) => {
    const w = window as unknown as { __VD_HANDLERS__: Record<string, unknown> };
    w.__VD_HANDLERS__.search_history = () => [result];
  }, row("h1", "alpha flyout result"));
  const search = page.getByPlaceholder("Search transcripts…");
  await search.fill("from:2024-02-29 alpha");
  await expect(page.getByText("alpha flyout result")).toBeVisible();
  let calls = await recordedCalls(page);
  expect(
    calls.some(
      (call) =>
        call.cmd === "search_history" &&
        typeof call.args?.["query"] === "string" &&
        /^fromts:\d+ alpha$/.test(call.args["query"] as string) &&
        call.args?.["limit"] === 8,
    ),
  ).toBeTruthy();
  await search.press("Enter");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) => call.cmd === "assistant_insert" && call.args?.["text"] === "alpha flyout result",
      ),
    )
    .toBe(true);

  await page.evaluate((fresh) => {
    const w = window as unknown as { __VD_HANDLERS__: Record<string, unknown> };
    w.__VD_HANDLERS__.search_history = (args: unknown) => {
      const query = (args as { query?: string })?.query ?? "";
      if (query === "old") {
        return new Promise((resolve) =>
          setTimeout(() => resolve([{ ...fresh, id: "stale", text: "stale old" }]), 300),
        );
      }
      if (query === "new") {
        return [{ ...fresh, id: "fresh", text: "fresh new" }];
      }
      return Promise.reject("offline");
    };
  }, row("unused", ""));
  await search.fill("old");
  await page.waitForTimeout(220);
  await search.fill("new");
  await expect(page.getByText("fresh new")).toBeVisible();
  await page.waitForTimeout(350);
  await expect(page.getByText("stale old")).toHaveCount(0);
  await search.fill("fail");
  await expect(page.getByRole("alert")).toContainText("Search failed: offline");
});
