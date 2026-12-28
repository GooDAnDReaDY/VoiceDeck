import { test, expect } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

test("dictionary bias and soundsLike entry reach writing prefs", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page
    .getByRole("navigation", { name: "Studio navigation" })
    .getByRole("button", { name: "Dictionary & Rules" })
    .click();

  const bias = page.getByLabel("Dictionary hint while recognizing");
  await expect(bias).toHaveValue("normal");
  await bias.selectOption("off");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) => c.cmd === "set_writing_prefs" && c.args?.["vocabulary_bias"] === "off",
      ),
    )
    .toBe(true);

  const input = page.getByPlaceholder(/Word, name, replacement/);
  await input.fill("Docker <~ докер | доккер");
  await input.press("Enter");
  await expect
    .poll(async () => {
      const calls = await recordedCalls(page);
      const last = [...calls].reverse().find((c) => c.cmd === "set_writing_prefs");
      const words = (last?.args?.["custom_words"] ?? []) as string[];
      return words.includes("Docker <~ докер | доккер");
    })
    .toBe(true);
});

test("dictionary import previews changes and can be undone", async ({ page }) => {
  await installTauriMock(page, "studio", {
    "plugin:dialog|open": "/tmp/voicedeck-dictionary.json",
    preview_dict_import: {
      terms: 2,
      replacements: 1,
      fillers: 0,
      dismissed: 0,
      snippets: 0,
      prompts: 0,
      total: 3,
      fresh: 2,
      conflicts: 1,
    },
    import_dict_bundle: {
      words: 2,
      updated: 0,
      fillers: 0,
      dismissed: 0,
      snippets: 0,
      prompts: 0,
      skipped: 1,
    },
    undo_dict_import: true,
  });
  await page.goto(root);
  await page
    .getByRole("navigation", { name: "Studio navigation" })
    .getByRole("button", { name: "Dictionary & Rules" })
    .click();

  await page.getByRole("button", { name: "Import dictionary" }).click();
  await expect(
    page.getByText("In file: 3 items; new: 2, already present: 1"),
  ).toBeVisible();
  await page.getByRole("button", { name: "Import", exact: true }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) =>
          c.cmd === "import_dict_bundle" &&
          c.args?.["path"] === "/tmp/voicedeck-dictionary.json",
      ),
    )
    .toBe(true);
  await expect(page.getByText("Imported 2 new items")).toBeVisible();

  await page.getByRole("button", { name: "Undo import" }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some((c) => c.cmd === "undo_dict_import"),
    )
    .toBe(true);
  await expect(page.getByText("Import undone")).toBeVisible();
});
