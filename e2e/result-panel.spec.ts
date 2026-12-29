import { test, expect } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

const result = {
  text: "Short summary",
  action: "summary",
  streaming: false,
};

test("assistant result panel renders, copies and closes", async ({ page }) => {
  await page.setViewportSize({ width: 500, height: 340 });
  await installTauriMock(page, "result", { get_assistant_result: result });
  await page.goto(`${root}result.html`);
  await expect(page.locator(".result-body")).toHaveText("Short summary");
  await page.getByRole("button", { name: "Copy", exact: true }).click();
  await expect
    .poll(async () => (await recordedCalls(page)).some((c) => c.cmd === "result_panel_copy"))
    .toBe(true);
  await page.getByRole("button", { name: "Close", exact: true }).click();
  await expect
    .poll(async () => (await recordedCalls(page)).some((c) => c.cmd === "result_panel_hide"))
    .toBe(true);
});

test("assistant result panel renders streamed chunks byte-for-byte", async ({ page }) => {
  await installTauriMock(page, "result", {
    get_assistant_result: { text: "", action: "summary", streaming: true },
  });
  await page.goto(`${root}result.html`);
  const emit = (name: string, payload: unknown) =>
    page.evaluate(
      (detail) => {
        window.dispatchEvent(new CustomEvent("vd-test-event", { detail }));
      },
      { name, payload },
    );
  const chunks = ["Первая часть ", "второго ответа", " — итог."];
  for (const text of chunks) await emit("assistant-result-chunk", { text });
  await expect(page.locator(".result-body")).toHaveText(chunks.join("") + "…");
  await emit("assistant-result", { text: chunks.join(""), action: "summary", streaming: false });
  await expect(page.locator(".result-body")).toHaveText(chunks.join(""));
});

test("rules tab saves the assistant delivery mode", async ({ page }) => {
  await page.setViewportSize({ width: 920, height: 620 });
  await installTauriMock(page, "studio", { get_assistant_delivery: "auto" });
  await page.goto(root);
  await page.getByRole("button", { name: "Dictionary & Rules" }).click();
  const select = page.getByLabel("Assistant answer delivery");
  await expect(select).toHaveValue("auto");
  await select.selectOption("panel");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (c) => c.cmd === "set_assistant_delivery" && c.args?.["mode"] === "panel",
      ),
    )
    .toBe(true);
});
