import { test, expect } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

const model = {
  id: "test-model",
  name: "Test Model",
  description: "Fixture model",
  family: "gigaam",
  license: "MIT",
  parameters: "100M",
  languages: ["en", "ru"],
  capabilities: {
    translate: false,
    languageDetection: false,
    streaming: false,
    punctuation: true,
    capitalization: true,
  },
  quality_wer_pct: { en: 5, ru: 5 },
  quality_score: { en: 9, ru: 9 },
  recommended_for: ["en", "ru"],
  filename: "test-model.gguf",
  size: 100_000_000,
  installed: false,
  active: false,
  downloading: false,
  downloaded_bytes: 0,
  custom: false,
  url: null,
};

const historyEntry = {
  id: "batch13-entry",
  created_at: String(Math.floor(Date.now() / 1000)),
  duration_ms: 1500,
  text: "Batch 13 transcript",
  translation: null,
  audio_file: null,
  favorite: false,
  tags: [],
  model: "test-model",
  source: "mic",
  language: "en",
};

test("preview: focused buttons keep their own keyboard choice", async ({ page }) => {
  await installTauriMock(page, "preview");
  await page.goto(`${root}preview.html`);
  await expect(page.getByText("Raw text.", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Insert original" }).focus();
  await page.keyboard.press("Enter");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) => call.cmd === "preview_choose" && call.args?.["choice"] === "original",
      ),
    )
    .toBe(true);
  expect(
    (await recordedCalls(page)).some(
      (call) => call.cmd === "preview_choose" && call.args?.["choice"] === "corrected",
    ),
  ).toBe(false);

  await page.reload();
  await expect(page.getByText("Raw text.", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Cancel", exact: true }).focus();
  await page.keyboard.press("Space");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) => call.cmd === "preview_choose" && call.args?.["choice"] === "cancel",
      ),
    )
    .toBe(true);
  expect(
    (await recordedCalls(page)).some(
      (call) => call.cmd === "preview_choose" && call.args?.["choice"] === "corrected",
    ),
  ).toBe(false);

  await page.reload();
  await expect(page.getByText("Raw text.", { exact: true })).toBeVisible();
  await page.locator("body").click({ position: { x: 5, y: 5 } });
  await page.keyboard.press("Enter");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) => call.cmd === "preview_choose" && call.args?.["choice"] === "corrected",
      ),
    )
    .toBe(true);
});

const pickerEntries = [
  {
    id: "row-1",
    created_at: "2026-12-29T12:00:00+03:00",
    cleaned: "First row",
    raw: "First raw",
    has_raw: true,
    app: null,
    source: "mic",
  },
  {
    id: "row-2",
    created_at: "1798552800",
    cleaned: "Second row",
    raw: "Second raw",
    has_raw: false,
    app: null,
    source: "mic",
  },
];

test("picker: Tab focus and Enter choose the focused row; native timestamp is formatted", async ({
  page,
}) => {
  await page.setViewportSize({ width: 440, height: 520 });
  await installTauriMock(page, "picker", { picker_entries: pickerEntries });
  await page.goto(`${root}picker.html`);
  await expect(page.getByText("Second row", { exact: true })).toBeVisible();
  await expect(page.getByText("1798552800", { exact: true })).toHaveCount(0);
  const second = page.getByRole("option").nth(1);
  await page.getByRole("searchbox").focus();
  for (let step = 0; step < 20; step += 1) {
    const focused = await second.evaluate((el) => el === document.activeElement);
    if (focused) break;
    await page.keyboard.press("Tab");
  }
  await expect(second).toBeFocused();
  await page.keyboard.press("Enter");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) =>
          call.cmd === "picker_choose" &&
          call.args?.["id"] === "row-2" &&
          call.args?.["action"] === "insert",
      ),
    )
    .toBe(true);
});

test("picker: arrows from search still choose the selected row", async ({ page }) => {
  await installTauriMock(page, "picker", { picker_entries: pickerEntries });
  await page.goto(`${root}picker.html`);
  await expect(page.getByText("First row", { exact: true })).toBeVisible();
  await page.getByRole("searchbox").focus();
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) =>
          call.cmd === "picker_choose" &&
          call.args?.["id"] === "row-2" &&
          call.args?.["action"] === "insert",
      ),
    )
    .toBe(true);
});

for (const [language, recommended, download] of [
  ["en", "Recommended", "Download and start"],
  ["ru", "Рекомендуем", "Скачать и начать"],
] as const) {
  test(`onboarding recommendation is translated (${language})`, async ({ page }) => {
    await installTauriMock(page, "studio", {
      get_ui_language: language,
      get_onboarding_state: {
        onboarded: false,
        last_seen_version: "",
        version: "0.2.14",
        show_whats_new: false,
      },
      list_models: [model],
      machine_info: { total_ram_bytes: 34_359_738_368 },
    });
    await page.goto(root);
    await expect(page.getByText(new RegExp(recommended))).toBeVisible();
    await expect(page.getByRole("button", { name: download })).toBeVisible();
    await expect(page.getByText("onboarding.recommended", { exact: false })).toHaveCount(0);
    await expect(page.getByText("onboarding.download_start", { exact: false })).toHaveCount(0);
  });
}

test("history refresh ignores a late older response", async ({ page }) => {
  await installTauriMock(page, "studio", { list_history: [] });
  await page.goto(root);
  await page.getByRole("navigation").getByRole("button", { name: "History", exact: true }).click();
  await page.evaluate(() => {
    const internals = (
      window as unknown as {
        __TAURI_INTERNALS__: { invoke: (cmd: string, args?: unknown) => Promise<unknown> };
      }
    ).__TAURI_INTERNALS__;
    const original = internals.invoke;
    const pending: ((rows: unknown[]) => void)[] = [];
    (window as unknown as { __resolveHistory: typeof pending }).__resolveHistory = pending;
    internals.invoke = (cmd: string, args?: unknown) => {
      if (cmd === "list_history") {
        return new Promise((resolve) => pending.push(resolve));
      }
      return original(cmd, args);
    };
    const emit = () =>
      window.dispatchEvent(
        new CustomEvent("vd-test-event", { detail: { name: "history-updated", payload: null } }),
      );
    emit();
    emit();
  });
  await expect
    .poll(async () =>
      page.evaluate(
        () =>
          (window as unknown as { __resolveHistory: unknown[] }).__resolveHistory.length,
      ),
    )
    .toBe(2);
  await page.evaluate((entry) => {
    const pending = (window as unknown as { __resolveHistory: ((rows: unknown[]) => void)[] })
      .__resolveHistory;
    pending[1]([entry]);
  }, historyEntry);
  await expect(page.getByText("Batch 13 transcript", { exact: true }).first()).toBeVisible();
  await page.evaluate(() => {
    const pending = (window as unknown as { __resolveHistory: ((rows: unknown[]) => void)[] })
      .__resolveHistory;
    pending[0]([]);
  });
  await page.waitForTimeout(80);
  await expect(page.getByText("Batch 13 transcript", { exact: true }).first()).toBeVisible();
});

test("MCP approval keeps the request after a save failure and allows retry", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page.evaluate(() => {
    const internals = (
      window as unknown as {
        __TAURI_INTERNALS__: { invoke: (cmd: string, args?: unknown) => Promise<unknown> };
      }
    ).__TAURI_INTERNALS__;
    const original = internals.invoke;
    let fail = true;
    (window as unknown as { __allowMcpDecision: () => void }).__allowMcpDecision = () => {
      fail = false;
    };
    internals.invoke = (cmd: string, args?: unknown) => {
      if (cmd === "mcp_approval_decision" && fail) {
        return Promise.reject(new Error("settings write failed"));
      }
      return original(cmd, args);
    };
  });
  await page.evaluate(() => {
    window.dispatchEvent(
      new CustomEvent("vd-test-event", {
        detail: {
          name: "mcp-approval",
          payload: {
            id: "approval-fail",
            tool: "voicedeck_history_search",
            domain: "history.read",
            args_hash: "eeeeeeeeeeee",
            expires_in_ms: 60_000,
          },
        },
      }),
    );
  });
  const dialog = page.getByRole("dialog", { name: "MCP tool requests permission" });
  const group = dialog.getByRole("group", { name: /voicedeck_history_search/ });
  await expect(group).toBeVisible();
  await group.getByRole("button", { name: "Always allow" }).click();
  await expect(group).toBeVisible();
  await expect(group.getByRole("alert")).toContainText("settings write failed");
  await page.evaluate(() => {
    (window as unknown as { __allowMcpDecision: () => void }).__allowMcpDecision();
  });
  await group.getByRole("button", { name: "Allow once" }).click();
  await expect(dialog).toBeHidden();
});

test("light and dark Ready badges meet 4.5:1 contrast", async ({ page }) => {
  for (const theme of ["light", "dark"]) {
    await page.addInitScript((mode) => {
      localStorage.setItem("voicedeck.theme", mode);
    }, theme);
    await installTauriMock(page, "studio", { get_theme: theme });
    await page.goto(root);
    const pill = page.locator("span.inline-flex").filter({ hasText: /^(Ready|Готово)$/ }).first();
    await expect(pill).toBeVisible();
    const ratio = await pill.evaluate((element) => {
      const parse = (value: string) => {
        const match = value.match(/rgba?\(([^)]+)\)/);
        if (!match) return [0, 0, 0, 1] as const;
        const parts = match[1].split(",").map((part) => part.trim());
        return [
          Number(parts[0]),
          Number(parts[1]),
          Number(parts[2]),
          parts[3] === undefined ? 1 : Number(parts[3]),
        ] as const;
      };
      const blend = (top: readonly [number, number, number, number], bottom: readonly [number, number, number, number]) => {
        const alpha = top[3];
        return [
          top[0] * alpha + bottom[0] * (1 - alpha),
          top[1] * alpha + bottom[1] * (1 - alpha),
          top[2] * alpha + bottom[2] * (1 - alpha),
          1,
        ] as const;
      };
      let background = [255, 255, 255, 1] as readonly [number, number, number, number];
      const chain: HTMLElement[] = [];
      for (let node: HTMLElement | null = element as HTMLElement; node; node = node.parentElement) {
        chain.push(node);
      }
      for (const node of chain.reverse()) {
        const layer = parse(getComputedStyle(node).backgroundColor);
        if (layer[3] > 0) background = blend(layer, background);
      }
      const foreground = parse(getComputedStyle(element).color);
      const fg = blend(foreground, background);
      const luminance = (rgb: readonly [number, number, number, number]) => {
        const channel = (value: number) => {
          const c = value / 255;
          return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
        };
        return 0.2126 * channel(rgb[0]) + 0.7152 * channel(rgb[1]) + 0.0722 * channel(rgb[2]);
      };
      const a = luminance(fg);
      const b = luminance(background);
      return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
    });
    expect(ratio).toBeGreaterThanOrEqual(4.5);
    await page.reload();
  }
});

test("copy failure is visible in Studio and Flyout and can be retried", async ({ page }) => {
  await installTauriMock(page, "studio", { list_history: [historyEntry] });
  await page.goto(root);
  await page.evaluate(() => {
    let fail = true;
    const spy = { calls: 0 };
    (window as unknown as { __clipboardSpy: typeof spy }).__clipboardSpy = spy;
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: {
        writeText: (text: string) => {
          spy.calls += 1;
          return fail ? Promise.reject(new Error("denied")) : Promise.resolve(text);
        },
      },
    });
    (window as unknown as { __allowClipboard: () => void }).__allowClipboard = () => {
      fail = false;
    };
  });
  const copy = page
    .locator(".vd-card")
    .filter({ hasText: "Last transcript" })
    .getByRole("button")
    .first();
  await copy.click();
  await expect(copy).toContainText("Could not copy");
  await expect(copy).not.toContainText("Copied");
  await page.evaluate(() => {
    (window as unknown as { __allowClipboard: () => void }).__allowClipboard();
  });
  await copy.click();
  await expect(copy).toContainText("Copied");
});

test("Flyout search Copy has an accessible name and reports clipboard failure", async ({ page }) => {
  await installTauriMock(page, "main", {
    list_history: [historyEntry],
    search_history: [historyEntry],
  });
  await page.goto(root);
  await page.evaluate(() => {
    let fail = true;
    const spy = { calls: 0 };
    (window as unknown as { __clipboardSpy: typeof spy }).__clipboardSpy = spy;
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: {
        writeText: (text: string) => {
          spy.calls += 1;
          return fail ? Promise.reject(new Error("denied")) : Promise.resolve(text);
        },
      },
    });
    (window as unknown as { __allowClipboard: () => void }).__allowClipboard = () => {
      fail = false;
    };
  });
  const search = page.getByRole("textbox").first();
  await search.fill("Batch 13");
  const result = page.locator(".vd-card").filter({ hasText: "Batch 13 transcript" }).first();
  await expect(result).toBeVisible();
  const copy = result.getByRole("button", { name: "Copy" });
  await expect(copy).toBeVisible();
  await copy.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("alert").filter({ hasText: "Could not copy" })).toBeVisible();
  expect(
    await page.evaluate(
      () => (window as unknown as { __clipboardSpy: { calls: number } }).__clipboardSpy.calls,
    ),
  ).toBe(1);
  await page.evaluate(() => {
    (window as unknown as { __allowClipboard: () => void }).__allowClipboard();
  });
  await copy.focus();
  await page.keyboard.press("Enter");
  await expect
    .poll(async () =>
      page.evaluate(
        () => (window as unknown as { __clipboardSpy: { calls: number } }).__clipboardSpy.calls,
      ),
    )
    .toBe(2);
});
