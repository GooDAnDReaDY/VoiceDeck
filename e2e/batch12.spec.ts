import { test, expect } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

test("preview switch reaches writing prefs", async ({ page }) => {
  await installTauriMock(page, "studio");
  await page.goto(root);
  await page.getByRole("button", { name: "Input & Output" }).click();
  const toggle = page.getByRole("button", { name: "Preview before inserting" });
  await expect(toggle).toHaveAttribute("aria-pressed", "false");
  await toggle.click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) => c.cmd === "set_writing_prefs" && c.args?.["preview_before_insert"] === true,
      ),
    )
    .toBe(true);
});

test("preview window sends the chosen variant", async ({ page }) => {
  await installTauriMock(page, "preview");
  await page.goto(`${root}preview.html`);
  await expect(page.getByText("Raw text.", { exact: true })).toBeVisible();
  await expect(page.getByText("raw text", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Insert original" }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) => c.cmd === "preview_choose" && c.args?.["choice"] === "original",
      ),
    )
    .toBe(true);
});

test("live editor keeps edits, shows review and finishes with the edited text", async ({
  page,
}) => {
  await installTauriMock(page, "preview");
  await page.goto(`${root}preview.html`);
  const emit = (name: string, payload: unknown) =>
    page.evaluate(
      (detail) => {
        window.dispatchEvent(new CustomEvent("vd-test-event", { detail }));
      },
      { name, payload },
    );
  await emit("live-editor-show", {
    text: "Привет",
    status: "recording",
    review: false,
    suggestion: null,
  });
  const editor = page.getByRole("textbox", { name: "Live dictation" });
  await expect(editor).toHaveValue("Привет");
  // Manual edit arrives at the backend and is not overwritten by the next
  // server update once the backend reconciled it.
  await editor.fill("Привет, мир");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) => c.cmd === "live_editor_edit" && c.args?.["text"] === "Привет, мир",
      ),
    )
    .toBe(true);
  await emit("live-editor-update", {
    text: "Привет, мир!",
    status: "done",
    review: true,
    suggestion: "Привет, мир?",
  });
  await expect(page.getByText("Recognition proposed a revision — review it")).toBeVisible();
  await page.getByRole("button", { name: "Use recognition" }).click();
  await expect(editor).toHaveValue("Привет, мир?");
  await page.getByRole("button", { name: "Insert", exact: true }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) =>
          c.cmd === "live_editor_finish" &&
          c.args?.["action"] === "insert" &&
          c.args?.["text"] === "Привет, мир?",
      ),
    )
    .toBe(true);
});
