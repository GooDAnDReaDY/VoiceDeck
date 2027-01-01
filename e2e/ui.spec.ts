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

test("studio renders when history stats have no daily or models fields", async ({ page }) => {
  await installTauriMock(page, "studio", { get_history_stats: {} });
  await page.goto(root);
  await expect(page.getByRole("button", { name: "Overview & Deck" })).toBeVisible();
  await page.getByRole("button", { name: "System & Logs" }).click();
  await expect(page.getByRole("button", { name: "Import settings" })).toBeVisible();
});

test("staged update can be restarted from Studio", async ({ page }) => {
  await installTauriMock(page, "studio", {
    get_pending_update: "0.2.8",
    get_available_update: "0.2.8",
    get_update_silent: true,
  });
  await page.goto(root);
  await page.getByRole("button", { name: "System & Logs" }).click();
  await expect(page.getByText(/Version 0\.2\.8 is ready/)).toBeVisible();
  await page.getByRole("button", { name: "Restart now" }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some((c) => c.cmd === "install_available_update"),
    )
    .toBe(true);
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

test("mobile input and output keeps the original card order", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(root);
  await page.getByRole("button", { name: "Input & Output" }).click();
  const order = [
    "Hotkeys & Capture",
    "Audio input",
    "Paste",
    "Live captions & translation",
    "Language",
    "Sound & overlay",
    "Translation",
  ];
  const visualOrder = await page.locator(".vd-settings-card").evaluateAll((cards) =>
    cards
      .map((card) => ({
        title: card.querySelector(".vd-settings-title")?.textContent?.trim() ?? "",
        top: card.getBoundingClientRect().top,
      }))
      .sort((a, b) => a.top - b.top)
      .map((card) => card.title),
  );
  expect(visualOrder).toEqual(order);
});

test("settings a platform cannot use stay hidden", async ({ page }) => {
  await installTauriMock(page, "studio", {
    platform_caps: {
      platform: "macos",
      mouse_button: false,
      hold_space_mute: false,
      side_modifiers: false,
      meetings: false,
      system_audio: false,
      media_pause: false,
      local_cleanup: false,
      local_translation: false,
      local_assistant: false,
    },
  });
  await page.goto(root);
  await page.getByRole("button", { name: "Input & Output" }).click();
  await expect(page.getByText(/Hold Space/i)).toHaveCount(0);
  await expect(page.getByText("Mouse button")).toHaveCount(0);
});

test("keep model loaded switch disables the idle unload timeout", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page.getByRole("button", { name: "Input & Output" }).click();
  // The switch lives in the collapsed "Advanced" card.
  await page
    .locator("details.vd-advanced-card", { hasText: "Advanced" })
    .locator("summary")
    .click();
  const toggle = page.getByRole("button", { name: "Keep model loaded" });
  const timeout = page.getByRole("spinbutton", { name: "Model unload, s" });
  await expect(toggle).toHaveAttribute("aria-pressed", "false");
  await expect(timeout).toBeEnabled();
  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-pressed", "true");
  await expect(timeout).toBeDisabled();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) => c.cmd === "set_audio_prefs" && c.args?.["model_keep_loaded"] === true,
      ),
    )
    .toBe(true);
  // Switching it back re-enables the timeout field.
  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-pressed", "false");
  await expect(timeout).toBeEnabled();
});

test("flyout surface renders", async ({ page }) => {
  await installTauriMock(page, "main");
  await page.goto(root);
  await expect(page.getByText("Recent dictations")).toBeVisible();
  await expect(page.getByText(/Translate/i)).toBeVisible();
});

test("settings import says which executable settings a file cannot set", async ({ page }) => {
  await installTauriMock(page, "studio", {
    "plugin:dialog|open": "C:/tmp/voicedeck-settings.json",
    import_settings_bundle: {
      applied: 2,
      skipped: ["post_transcript_hook", "post_transcript_hook_timeout_ms"],
    },
  });
  await page.goto(root);
  await page.getByRole("button", { name: "System & Logs" }).click();
  await page.getByRole("button", { name: "Import settings" }).click();
  const status = page.getByRole("status");
  await expect(status).toContainText("Imported 2 settings");
  await expect(status).toContainText("post-transcription hook");
});

test("private apps are shown as the stored list", async ({ page }) => {
  await installTauriMock(page, "studio", {
    get_audio_prefs: { private_apps: ["bank.exe", "1password"] },
  });
  await page.goto(root);
  await page.getByRole("button", { name: "Input & Output" }).click();
  await expect(page.getByPlaceholder("bank.exe, 1password, ...")).toHaveValue(
    "bank.exe, 1password",
  );
});

test("private apps reach the backend with every entry", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page.getByRole("button", { name: "Input & Output" }).click();
  const field = page.getByPlaceholder("bank.exe, 1password, ...");
  await field.fill("bank.exe, 1password");
  // Typing keeps the comma: the field becomes a list only when it is left.
  await expect(field).toHaveValue("bank.exe, 1password");
  await field.blur();
  const calls = await recordedCalls(page);
  expect(
    calls.some(
      (c) =>
        c.cmd === "set_audio_prefs" &&
        JSON.stringify(c.args?.["private_apps"]) ===
          JSON.stringify(["bank.exe", "1password"]),
    ),
  ).toBeTruthy();
});


test("the silence auto-stop timeout survives a reload and other saves", async ({ page }) => {
  // Stored value is 0 (off): the UI shows 0, and saving another setting
  // must not send the 5 s default.
  await installTauriMock(page, "studio", {
    get_audio_prefs: { auto_stop_silence_ms: 0 },
  });
  await page.goto(root);
  await page.getByRole("button", { name: "Input & Output" }).click();
  // The auto-stop field is the only number input capped at 30 s.
  const autoStop = page.locator('input[type="number"][max="30"][step="1"]');
  await expect(autoStop).toHaveValue("0");
  await page.getByRole("button", { name: /Hold Space/i }).click();
  const calls = await recordedCalls(page);
  expect(
    calls.some(
      (c) => c.cmd === "set_audio_prefs" && c.args?.["auto_stop_silence_ms"] === 0,
    ),
  ).toBeTruthy();
});

test("SLM models tab shows per-language ratings and the RAM estimate", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page.getByRole("button", { name: "SLM models" }).click();
  await expect(page.getByText("T-lite IT 1.0 (8B)")).toBeVisible();
  await expect(page.getByText("RU 9")).toBeVisible();
  await expect(page.getByText("EN 6").first()).toBeVisible();
  await expect(page.getByText(/GB RAM while running/).first()).toBeVisible();
  // Components no longer hosts the models; the runtime stays there.
  await page.getByRole("button", { name: "Components" }).click();
  await expect(page.getByText("T-lite IT 1.0 (8B)")).toHaveCount(0);
});

test("file queue shows progress, cancellation and the history link", async ({ page }) => {
  await installTauriMock(page, "studio", { get_file_jobs: [] });
  await page.goto(root);
  await expect(page.getByText("Transcribe audio file")).toBeVisible();
  const job = {
    id: 1,
    path: "/tmp/meeting.m4a",
    original_filename: "meeting.m4a",
    status: "running",
    progress: 42,
    duration_ms: 0,
    error: null,
    history_id: null,
    created_at: "2026-12-14T12:00:00Z",
    cancel_requested: false,
  };
  await page.evaluate(
    (detail) => {
      window.dispatchEvent(new CustomEvent("vd-test-event", { detail }));
    },
    { name: "file-job-updated", payload: job },
  );
  await expect(page.getByText("meeting.m4a")).toBeVisible();
  await expect(page.getByText("42%")).toBeVisible();
  await expect(page.getByRole("button", { name: "Cancel" })).toBeVisible();
  await page.evaluate(
    (detail) => {
      window.dispatchEvent(new CustomEvent("vd-test-event", { detail }));
    },
    {
      name: "file-job-updated",
      payload: {
        ...job,
        status: "done",
        progress: 100,
        duration_ms: 65000,
        history_id: "h1",
      },
    },
  );
  // A finished file switches Studio to the history entry it produced.
  await expect(page.locator(".vd-nav-btn.active")).toHaveText("History");
});

test("AI processing card exposes the master switch and blocked onboarding", async ({ page }) => {
  await installTauriMock(page, "studio", {
    postprocess_providers: [],
    get_ai_status: {
      master: false,
      polish: true,
      commands: true,
      llm: false,
      translation: false,
      provider: "custom",
      model: "",
      cloud_remote: true,
      cloud_consent: "never",
      cloud_allowed: false,
      missing: ["master"],
    },
  });
  await page.goto(root);
  // The event arrives while another tab is open; Studio remembers it until
  // the Rules tab mounts and can scroll to the master switch.
  await page.evaluate(
    (detail) => {
      window.dispatchEvent(new CustomEvent("vd-test-event", { detail }));
    },
    { name: "ai-request-blocked", payload: { intent: "calculate", reason: "master" } },
  );
  await page.getByRole("button", { name: "Dictionary & Rules" }).click();
  await expect(page.getByText("AI processing").first()).toBeVisible();
  await expect(page.getByText(/AI was not applied/)).toBeVisible();
  await expect(page.getByRole("button", { name: "Enable AI processing" })).toBeVisible();
  await expect(page.getByText("Cloud provider: custom")).toBeVisible();
  await expect(page.getByRole("button", { name: "This session" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Always" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Never" })).toBeVisible();
});

test("cleanup skip controls save their state and threshold", async ({ page }) => {
  await installTauriMock(page, "studio", { postprocess_providers: [] });
  await page.goto(root);
  await page.getByRole("button", { name: "Dictionary & Rules" }).click();
  const toggle = page.getByRole("button", { name: "Skip AI cleanup for short text" });
  const threshold = page.getByLabel("Short-text threshold (chars)");
  await expect(toggle).toBeVisible();
  await expect(threshold).toHaveValue("80");

  await toggle.click();
  await threshold.fill("150");
  await threshold.blur();

  const calls = await recordedCalls(page);
  expect(
    calls.some(
      (c) =>
        c.cmd === "set_postprocess_prefs" && c.args?.["cleanup_skip_enabled"] === false,
    ),
  ).toBeTruthy();
  expect(
    calls.some(
      (c) =>
        c.cmd === "set_postprocess_prefs" && c.args?.["cleanup_skip_max_chars"] === 150,
    ),
  ).toBeTruthy();
});

test("history edit saves corrected text and remembers replacement rules", async ({ page }) => {
  const entry = {
    id: "edit-e1",
    created_at: String(Math.floor(Date.now() / 1000)),
    duration_ms: 1500,
    text: "Проверь файл Config YAML и отправь отчёт.",
    translation: null,
    audio_file: null,
    favorite: false,
    tags: [],
    model: "mock",
    source: "mic",
    language: "ru",
  };
  await installTauriMock(page, "studio", {
    list_history: [entry],
    update_history_text: ["Config YAML => config.yaml"],
  });
  await page.goto(root);
  await page.getByRole("navigation").getByRole("button", { name: "History", exact: true }).click();
  await expect(page.getByText(entry.text).first()).toBeVisible();
  await page.getByRole("button", { name: "Edit text" }).click();
  const editor = page.getByRole("textbox", { name: "Edit text" });
  await expect(editor).toHaveValue(entry.text);
  await editor.fill("Проверь файл config.yaml и отправь отчёт.");
  await page.getByRole("button", { name: "Save & remember" }).click();
  await expect(page.getByText(/Remembered rules \(1\)/)).toBeVisible();
  const calls = await recordedCalls(page);
  const update = calls.find((call) => call.cmd === "update_history_text");
  expect(update?.args).toMatchObject({
    id: "edit-e1",
    text: "Проверь файл config.yaml и отправь отчёт.",
    remember_rules: true,
  });
});

test("simple mode shows basic navigation and persists switching to expert", async ({ page }) => {
  await installTauriMock(page, "studio", { get_ui_mode: "simple" });
  await page.goto(root);
  await expect(page.getByRole("button", { name: "Meetings" })).toBeVisible();
  await expect(page.getByRole("button", { name: "System & Logs" })).toHaveCount(0);
  await page.getByRole("button", { name: "Expert", exact: true }).click();
  await expect(page.getByRole("button", { name: "System & Logs" })).toBeVisible();
  const calls = await recordedCalls(page);
  expect(
    calls.some((call) => call.cmd === "set_ui_mode" && call.args?.["mode"] === "expert"),
  ).toBeTruthy();
});

test("meeting tab renders speaker segments and summary actions", async ({ page }) => {
  const entry = {
    id: "m1",
    created_at: String(Math.floor(Date.now() / 1000)),
    duration_ms: 120000,
    source: "meeting",
    model: "gigaam-v4",
    text: "You: Hello from the meeting - Them: Hi there",
    audio_file: "vd-m1.wav",
    summary: "Agreed to ship the meeting mode.",
    segments: [
      { start_ms: 1000, end_ms: 2500, speaker: "you", text: "Hello from the meeting" },
      { start_ms: 3000, end_ms: 4500, speaker: "them", text: "Hi there" },
    ],
  };
  await installTauriMock(page, "studio", { list_meeting_history: [entry] });
  await page.goto(root);
  await page.getByRole("button", { name: "Meetings" }).click();
  await expect(page.getByText("Start meeting")).toBeVisible();
  await expect(page.getByText("Hello from the meeting").first()).toBeVisible();
  await expect(page.getByText("Agreed to ship the meeting mode.")).toBeVisible();
  await expect(page.getByRole("button", { name: "Generate summary" })).toBeVisible();
});

test("history compares transcript variants, ranks search and toggles audio retention", async ({ page }) => {
  const entry = {
    id: "var-e1",
    created_at: String(Math.floor(Date.now() / 1000)),
    duration_ms: 2000,
    text: "alpha beta gamma delta",
    translation: null,
    audio_file: "vd-var-e1.wav",
    favorite: false,
    tags: [],
    model: "model-a",
    source: "mic",
    language: "en",
    variants: [
      {
        id: "base-v1",
        model: "model-a",
        text: "alpha beta gamma delta",
        raw_text: "alpha beta gamma delta",
        created_at: "100",
        is_active: true,
      },
      {
        id: "variant-v2",
        model: "model-b",
        text: "alpha beta epsilon delta",
        raw_text: "alpha beta epsilon delta",
        infer_ms: 420,
        rtf: 0.21,
        created_at: "101",
        is_active: false,
      },
    ],
  };
  const updated = {
    ...entry,
    text: "alpha beta epsilon delta",
    model: "model-b",
    variants: [
      { ...entry.variants[0], is_active: false },
      { ...entry.variants[1], is_active: true },
    ],
  };
  await installTauriMock(page, "studio", {
    list_history: [entry],
    search_history: [entry],
    set_history_variant: updated,
  });
  await page.goto(root);
  await page.getByRole("navigation").getByRole("button", { name: "History", exact: true }).click();
  await expect(page.getByText("Transcript variants")).toBeVisible();
  await expect(page.getByText(/Changed words: 1/)).toBeVisible();

  await page.evaluate((next) => {
    (window as unknown as { __VD_FIXTURES__: Record<string, unknown> }).__VD_FIXTURES__.list_history = [next];
  }, updated);
  await page.getByRole("button", { name: /model-b/ }).click();
  await expect(page.getByRole("button", { name: /model-b · active/ })).toBeVisible();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) =>
          call.cmd === "set_history_variant" &&
          call.args?.["id"] === "var-e1" &&
          call.args?.["variant_id"] === "variant-v2",
      ),
    )
    .toBe(true);

  const search = page.getByRole("textbox", { name: "Search transcripts…" });
  await search.fill("alpha");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) => call.cmd === "search_history" && call.args?.["query"] === "alpha",
      ),
    )
    .toBe(true);

  await page.getByRole("button", { name: "Keep recordings" }).click();
  const calls = await recordedCalls(page);
  expect(
    calls.some(
      (call) =>
        call.cmd === "set_history_prefs" &&
        call.args?.["save_dictation_audio"] === false,
    ),
  ).toBeTruthy();
});

test("AI style menu groups the scenarios and keeps custom prompts on top", async ({
  page,
}) => {
  await installTauriMock(page, "studio", {
    postprocess_providers: [],
    get_ai_status: { master: true, polish: true, commands: true, llm: true },
    get_postprocess_prefs: {
      enabled: true,
      provider: "custom",
      url: "",
      model: "",
      style: "letter",
      profiles: [],
      prompts: [{ id: "mine", name: "Мой промт", prompt: "Сделай коротко" }],
      api_key: "",
      has_api_key: false,
      fallback_enabled: false,
      fallback_provider: "openai",
      fallback_url: "",
      fallback_model: "",
      fallback_has_api_key: false,
      cleanup_skip_enabled: true,
      cleanup_skip_max_chars: 80,
    },
  });
  await page.goto(root);
  await page.getByRole("button", { name: "Dictionary & Rules" }).click();
  const style = page.locator("select").filter({ has: page.locator("optgroup") }).first();
  await expect(style).toBeVisible();
  const groups = style.locator("optgroup");
  await expect(groups).toHaveCount(4);
  await expect(groups.nth(0)).toHaveAttribute("label", "My prompts");
  await expect(groups.nth(1)).toHaveAttribute("label", "Text for people");
  await expect(groups.nth(2)).toHaveAttribute("label", "Work");
  await expect(groups.nth(3)).toHaveAttribute("label", "Development");
  await expect(style.locator("optgroup[label=\"Text for people\"] option")).toHaveCount(8);
  await expect(style.locator("optgroup[label=\"Work\"] option")).toHaveCount(4);
  await expect(style.locator("optgroup[label=\"Development\"] option")).toHaveCount(4);
  await expect(style.locator("option", { hasText: "Clean up" })).toHaveCount(0);
});

test("polish model list names the installed models and how they are chosen", async ({
  page,
}) => {
  await installTauriMock(page, "studio", {
    postprocess_providers: [],
    cleanup_model_status: {
      installed: "ru-v38",
      bundled: "ru-v38",
      last_check: null,
      error: null,
      models: [
        {
          model: "ru-v38",
          display: "VoiceDeck_RUv38",
          language: "ru",
          bundled: true,
          bytes: 82000000,
        },
        {
          model: "en-v3",
          display: "VoiceDeck_ENv3",
          language: "en",
          bundled: true,
          bytes: 23000000,
        },
      ],
    },
  });
  await page.goto(root);
  await page.getByRole("button", { name: "Dictionary & Rules" }).click();
  await expect(page.getByText("VoiceDeck_RUv38")).toBeVisible();
  await expect(page.getByText("VoiceDeck_ENv3")).toBeVisible();
  await expect(
    page.getByText("Chosen automatically by the text language"),
  ).toBeVisible();
});

test("overview shows daily activity, words, WPM and time saved", async ({ page }) => {
  const now = new Date();
  const dateKey = (back: number) => {
    const d = new Date(now.getFullYear(), now.getMonth(), now.getDate() - back);
    return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
  };
  await installTauriMock(page, "studio", {
    get_history_stats: {
      entries: 4,
      recordings_bytes: 0,
      words: 300,
      words_today: 40,
      duration_secs: 120,
      wpm: 150,
      favorites: 0,
      models: {},
      sources: {},
      daily: [
        { date: dateKey(2), count: 1, words: 100 },
        { date: dateKey(1), count: 1, words: 160 },
        { date: dateKey(0), count: 2, words: 40 },
      ],
    },
  });
  await page.goto(root);
  const card = page.locator(".vd-card", { hasText: "Daily activity" });
  await expect(card).toBeVisible();
  await expect(card.getByText("Words today")).toBeVisible();
  await expect(card.getByText("40", { exact: true })).toBeVisible();
  await expect(card.getByText("300", { exact: true })).toBeVisible();
  await expect(card.getByText("150", { exact: true })).toBeVisible();
  // 300 words at 40 WPM (450 s) minus 120 s spoken ≈ 6 min saved.
  await expect(card.getByText("6 min")).toBeVisible();
});

test("overview activity shows an empty state without history", async ({ page }) => {
  await installTauriMock(page, "studio", {
    get_history_stats: {
      entries: 0,
      recordings_bytes: 0,
      words: 0,
      words_today: 0,
      duration_secs: 0,
      wpm: 0,
      favorites: 0,
      models: {},
      sources: {},
      daily: [],
    },
  });
  await page.goto(root);
  const card = page.locator(".vd-card", { hasText: "Daily activity" });
  await expect(card).toBeVisible();
  await expect(card.getByText(/No dictations yet/)).toBeVisible();
  // WPM and time saved stay an em dash instead of a fake zero.
  await expect(card.getByText("—", { exact: true })).toHaveCount(2);
});

test("island scale and single-key pedal hotkey reach the backend", async ({ page }) => {
  await installTauriMock(page, "studio", {
    get_hotkey_config: {
      transcribe: "ctrl+space",
      cancel: "escape",
      mode: "hold_or_toggle",
      hold_threshold_ms: 300,
      mouse_button: "none",
      postprocess: "ctrl+alt+space",
      translate: "ctrl+alt+t",
      paste_last: "ctrl+alt+v",
      command: "ctrl+alt+c",
      pause: "ctrl+alt+p",
      search: "ctrl+alt+s",
      edit: "ctrl+alt+e",
      undo: "ctrl+alt+z",
    },
  });
  await page.goto(root);
  await page.getByRole("button", { name: "Input & Output" }).click();
  await page.getByRole("button", { name: "Large" }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) => c.cmd === "set_writing_prefs" && c.args?.["island_scale"] === "large",
      ),
    )
    .toBe(true);
  await page.getByRole("button", { name: "ctrl+space" }).click();
  await page.keyboard.press("a");
  await expect(page.getByText(/A single key must be/)).toBeVisible();
  await page.keyboard.press("F9");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) =>
          c.cmd === "set_hotkey_config" &&
          (c.args?.["config"] as { transcribe?: string } | undefined)?.transcribe === "f9",
      ),
    )
    .toBe(true);
});

test("history renders diarized speakers and a processing summary", async ({ page }) => {
  const entry = {
    id: "diar-e1",
    created_at: String(Math.floor(Date.now() / 1000)),
    duration_ms: 4000,
    text: "Привет\nЗдравствуйте",
    translation: null,
    audio_file: "vd-diar-e1.wav",
    favorite: false,
    tags: [],
    model: "gigaam",
    source: "file",
    app: "telegram",
    language: "ru",
    language_source: "model",
    raw_text: "привет здравствуйте",
    segments: [
      { start_ms: 0, end_ms: 1800, speaker: "speaker_1", text: "Привет" },
      { start_ms: 1900, end_ms: 4000, speaker: "speaker_2", text: "Здравствуйте" },
    ],
  };
  await installTauriMock(page, "studio", { list_history: [entry] });
  await page.goto(root);
  await page.getByRole("navigation").getByRole("button", { name: "History", exact: true }).click();
  await expect(page.getByText("Voice 1")).toBeVisible();
  await expect(page.getByText("Voice 2")).toBeVisible();
  await expect(page.getByText("Processing")).toBeVisible();
  await expect(page.getByText("telegram")).toBeVisible();
  await expect(page.getByRole("button", { name: "SRT" })).toBeVisible();
  await expect(page.getByRole("button", { name: "VTT" })).toBeVisible();
});

test("experimental diarization toggle reaches the backend and shows model state", async ({ page }) => {
  await installTauriMock(page, "studio", {
    get_app_behavior: {
      show_tray_icon: true,
      start_hidden: true,
      log_level: "info",
      status_file: "auto",
      experimental_enabled: true,
      file_transcription_enabled: true,
      file_save_txt: true,
      file_copy_text: true,
      diarize_files: false,
      lazy_stream_close: true,
      stream_preview: false,
      update_checks_enabled: true,
      show_whats_new_on_update: false,
      crash_report_log_tail: false,
    },
    list_runtime_packages: [
      {
        id: "diarization-sortformer",
        name: "Speaker diarization (experimental)",
        description: "",
        version: "2.1",
        size: 139310336,
        installed: true,
        system: false,
        downloading: false,
        downloaded_bytes: 0,
      },
    ],
  });
  await page.goto(root);
  await page.getByRole("navigation").getByRole("button", { name: "System & Logs" }).click();
  const label = page.getByText("Label speakers in files (experimental)");
  await expect(label).toBeVisible();
  await expect(page.getByText("Diarization model installed.")).toBeVisible();
  await label.locator("..").getByRole("button").click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) => c.cmd === "set_app_behavior" && c.args?.["diarize_files"] === true,
      ),
    )
    .toBe(true);
});

test("project context card shows index status and saves folder roots", async ({ page }) => {
  await installTauriMock(page, "studio", {
    get_writing_prefs: {
      custom_words: [],
      remove_fillers: true,
      stop_word: "",
      custom_filler_words: [],
      word_correction_threshold: 0.18,
      long_form_chunking: true,
      chunk_overlap_secs: 1,
      trailing_space: false,
      final_period: false,
      sentence_newline: false,
      auto_capitalize: false,
      auto_route: false,
      island_position: "bottom",
      island_margin_px: 52,
      island_scale: "normal",
      context_enabled: true,
      context_roots: ["/work/alpha"],
      context_at_prefix: true,
      voice_commands: true,
      assistant_voice_commands: true,
      post_transcript_hook: "",
      post_transcript_hook_timeout_ms: 5000,
    },
    get_context_status: {
      enabled: true,
      roots: ["/work/alpha"],
      active_root: "/work/alpha",
      branch: "main",
      files: 12,
      symbols: 34,
      skipped_secrets: 2,
      error: null,
    },
  });
  await page.goto(root);
  await page
    .getByRole("navigation")
    .getByRole("button", { name: "Dictionary & Rules" })
    .click();
  await expect(page.getByText("Project context (IDE)")).toBeVisible();
  await expect(page.getByText(/Root: \/work\/alpha/)).toBeVisible();
  await page.getByPlaceholder(/Projects/).fill("/work/beta");
  await page.getByRole("button", { name: "Add project folder" }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) =>
          c.cmd === "set_writing_prefs" &&
          Array.isArray(c.args?.["context_roots"]) &&
          (c.args["context_roots"] as string[]).includes("/work/beta"),
      ),
    )
    .toBe(true);
});


test("history word click requests the matching audio clip", async ({ page }) => {
  const entry = {
    id: "words-e1",
    created_at: String(Math.floor(Date.now() / 1000)),
    duration_ms: 2000,
    text: "Привет, мир.",
    translation: null,
    audio_file: "vd-words-e1.wav",
    favorite: false,
    tags: [],
    model: "gigaam",
    source: "file",
    words: [
      { start_ms: 100, end_ms: 600, text: "Привет," },
      { start_ms: 700, end_ms: 1500, text: "мир." },
    ],
  };
  await installTauriMock(page, "studio", {
    list_history: [entry],
    get_history_audio_clip: new ArrayBuffer(44),
  });
  await page.goto(root);
  await page.getByRole("navigation").getByRole("button", { name: "History", exact: true }).click();
  await page.getByRole("button", { name: "Привет,", exact: true }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) =>
          call.cmd === "get_history_audio_clip" &&
          call.args?.start_ms === 100 &&
          call.args?.end_ms === 600,
      ),
    )
    .toBe(true);
  await expect(page.getByRole("button", { name: "SRT" })).toBeVisible();
  await expect(page.getByRole("button", { name: "VTT" })).toBeVisible();
});


test("preload model switch reaches the audio prefs", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page.getByRole("button", { name: "Input & Output" }).click();
  await page.locator("details.vd-advanced-card summary").click();
  const toggle = page.getByRole("button", { name: "Preload model at startup" });
  await expect(toggle).toBeVisible();
  await expect(toggle).toHaveAttribute("aria-pressed", "true");
  await toggle.click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) => call.cmd === "set_audio_prefs" && call.args?.["preload_model"] === false,
      ),
    )
    .toBe(true);
});


test("file picker queues every selected file in one batch", async ({ page }) => {
  await installTauriMock(page, "studio", {
    "plugin:dialog|open": ["/tmp/lecture-1.mp3", "/tmp/lecture-2.m4a", "/tmp/lecture-3.wav"],
  });
  await page.goto(root);
  await page.getByRole("button", { name: "Choose file…" }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).filter((call) => call.cmd === "enqueue_file_transcription")
        .length,
    )
    .toBe(3);
});

test("incompatible CUDA package shows the reason and can remove partial files", async ({
  page,
}) => {
  const blocked =
    "CUDA 13 is not supported on this PC: NVIDIA GeForce GTX 980 Ti has compute capability 5.2";
  await installTauriMock(page, "studio", {
    list_runtime_packages: [
      {
        id: "cuda-runtime",
        name: "NVIDIA CUDA runtime",
        description: "CUDA runtime libraries",
        version: "13.5",
        size: 554_363_512,
        installed: false,
        system: false,
        downloading: false,
        downloaded_bytes: 0,
        blocked_reason: blocked,
        has_files: true,
      },
    ],
  });
  await page.goto(root);
  await page.getByRole("navigation").getByRole("button", { name: "Components" }).click();
  await expect(page.getByText(blocked)).toBeVisible();
  await expect(page.getByRole("button", { name: "Install" })).toBeDisabled();
  await page.getByRole("button", { name: "Remove" }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) => call.cmd === "remove_runtime_package" && call.args?.["id"] === "cuda-runtime",
      ),
    )
    .toBe(true);
});
