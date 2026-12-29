import { test, expect } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

const entries = [
  {
    id: "entry-1",
    created_at: "2026-12-29T12:00:00+03:00",
    cleaned: "Clean text one",
    raw: "raw text one",
    has_raw: true,
    app: "code",
    source: "mic",
  },
  {
    id: "entry-2",
    created_at: "2026-12-29T11:00:00+03:00",
    cleaned: "Clean text two",
    raw: "Clean text two",
    has_raw: false,
    app: null,
    source: "mic",
  },
];

test("picker filters, switches Cleaned/Raw and inserts with the keyboard", async ({ page }) => {
  await page.setViewportSize({ width: 440, height: 520 });
  await installTauriMock(page, "picker", { picker_entries: entries });
  await page.goto(`${root}picker.html`);
  await expect(page.getByText("Clean text one", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Raw", exact: true }).click();
  await expect(page.getByText("raw text one", { exact: true })).toBeVisible();
  await expect(page.getByText("no raw text", { exact: true })).toBeVisible();
  // #518: a focused action button keeps its own Enter activation; the
  // default insert shortcut belongs to the search field / a row.
  await page.getByRole("searchbox").focus();
  await page.keyboard.press("Enter");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) =>
          c.cmd === "picker_choose" &&
          c.args?.["id"] === "entry-1" &&
          c.args?.["raw"] === true &&
          c.args?.["action"] === "insert",
      ),
    )
    .toBe(true);
});

test("picker search reaches the backend and copy uses the selected entry", async ({ page }) => {
  await installTauriMock(page, "picker", { picker_entries: entries });
  await page.goto(`${root}picker.html`);
  await expect(page.getByText("Clean text two", { exact: true })).toBeVisible();
  await page.getByRole("searchbox").fill("two");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) => c.cmd === "picker_entries" && c.args?.["query"] === "two",
      ),
    )
    .toBe(true);
  await page.getByRole("button", { name: "Copy", exact: true }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) =>
          c.cmd === "picker_choose" &&
          c.args?.["id"] === "entry-1" &&
          c.args?.["action"] === "copy",
      ),
    )
    .toBe(true);
});

test("picker closes with Escape", async ({ page }) => {
  await installTauriMock(page, "picker", { picker_entries: entries });
  await page.goto(`${root}picker.html`);
  await expect(page.getByText("Clean text one", { exact: true })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect
    .poll(async () => (await recordedCalls(page)).some((c) => c.cmd === "picker_hide"))
    .toBe(true);
});
