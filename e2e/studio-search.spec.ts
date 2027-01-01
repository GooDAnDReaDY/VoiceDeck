import { test, expect } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

test("Studio search navigates to a matching setting and highlights it", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await expect(page.getByRole("combobox", { name: "Search settings and features…" })).toBeVisible();

  const search = page.getByRole("combobox", { name: "Search settings and features…" });
  await search.fill("Dictation language");
  const option = page.getByRole("option").filter({ hasText: "Dictation language" }).first();
  await expect(option).toBeVisible();
  await option.click();

  await expect(
    page.getByRole("navigation").getByRole("button", { name: "Input & Output" }),
  ).toHaveAttribute("aria-current", "page");
  const row = page.getByRole("group", { name: "Dictation language" });
  await expect(row).toBeVisible();
  await expect(row).toHaveClass(/vd-search-target/);
});

test("Studio search keyboard navigation selects a result", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  const search = page.getByRole("combobox", { name: "Search settings and features…" });
  await search.fill("no such studio setting xyz");
  await expect(page.getByText("No matching settings", { exact: true })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("listbox")).toHaveCount(0);

  await search.fill("Dictation language");
  await expect(page.getByRole("option").first()).toBeVisible();
  await page.keyboard.press("Enter");
  await expect(
    page.getByRole("navigation").getByRole("button", { name: "Input & Output" }),
  ).toHaveAttribute("aria-current", "page");
});

test("Studio search works with the Russian interface", async ({ page }) => {
  await installTauriMock(page, "studio", { get_ui_language: "ru" });
  await page.goto(root);
  const search = page.getByRole("combobox", { name: "Поиск по настройкам и функциям…" });
  await expect(search).toBeVisible();
  await search.fill("Язык диктовки");
  const option = page.getByRole("option").filter({ hasText: "Язык диктовки" }).first();
  await expect(option).toBeVisible();
  await option.click();
  await expect(
    page.getByRole("navigation").getByRole("button", { name: "Ввод и вывод" }),
  ).toHaveAttribute("aria-current", "page");
  await expect(page.getByRole("group", { name: "Язык диктовки" })).toHaveClass(/vd-search-target/);
});

test("searching an expert-only setting switches simple mode to expert", async ({ page }) => {
  await installTauriMock(page, "studio", { get_ui_mode: "simple" });
  await page.goto(root);
  const search = page.getByRole("combobox", { name: "Search settings and features…" });
  await search.fill("Dictionary hint while recognizing");
  const option = page.getByRole("option").filter({ hasText: "Dictionary hint while recognizing" }).first();
  await expect(option).toBeVisible();
  await option.click();

  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) => call.cmd === "set_ui_mode" && call.args?.["mode"] === "expert",
      ),
    )
    .toBe(true);
  await expect(
    page.getByRole("navigation").getByRole("button", { name: "Rules" }),
  ).toHaveAttribute("aria-current", "page");
  await expect(page.getByRole("combobox", { name: "Dictionary hint while recognizing" })).toHaveClass(
    /vd-search-target/,
  );
});

test("Studio search reopens on the first result after Escape and handles Tab+Escape", async ({
  page,
}) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  const search = page.getByRole("combobox", { name: "Search settings and features…" });
  await search.fill("Dictation language");
  await expect(page.getByRole("option").first()).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("listbox")).toHaveCount(0);
  await page.keyboard.press("ArrowDown");
  await expect(page.getByRole("option").first()).toHaveAttribute("aria-selected", "true");

  await page.keyboard.press("Tab");
  await page.keyboard.press("Escape");
  await expect(page.getByRole("listbox")).toHaveCount(0);
  await expect(search).toBeFocused();
});

test("Studio search finds the crash log tail opt-in", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  const search = page.getByRole("combobox", { name: "Search settings and features…" });
  await search.fill("log tail");
  const option = page.getByRole("option").filter({ hasText: "Include log tail in crash reports" }).first();
  await expect(option).toBeVisible();
  await option.click();
  await expect(
    page.getByRole("navigation").getByRole("button", { name: "System & Logs" }),
  ).toHaveAttribute("aria-current", "page");
  await expect(
    page.getByRole("group", { name: "Include log tail in crash reports" }),
  ).toHaveClass(/vd-search-target/);
});
