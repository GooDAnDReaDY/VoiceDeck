import { test, expect } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

test("flyout saves the translate toggle through set_output_prefs (#654)", async ({
  page,
}) => {
  await installTauriMock(page, "main");
  await page.goto(root);
  const toggle = page.getByRole("button", { name: "Translate speech" });
  await expect(toggle).toHaveAttribute("aria-pressed", "false");
  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-pressed", "true");
  const writes = (await recordedCalls(page)).filter(
    (call) => call.cmd === "set_output_prefs",
  );
  expect(writes).toHaveLength(1);
  expect(writes[0].args?.["translate_to_english"]).toBe(true);
  // A Studio-only gate on this command rolled the switch back with an error.
  await expect(page.getByText("only available in the Studio window")).toHaveCount(0);
});

test("the mock rejects a Studio-only command from the flyout like the application", async ({
  page,
}) => {
  await installTauriMock(page, "main");
  await page.goto(root);
  const invokeResult = (cmd: string) =>
    page.evaluate(async (name) => {
      const internals = (window as unknown as { __TAURI_INTERNALS__: {
        invoke: (command: string, args?: unknown) => Promise<unknown>;
      } }).__TAURI_INTERNALS__;
      try {
        await internals.invoke(name, {});
        return "resolved";
      } catch (error) {
        return String(error);
      }
    }, cmd);
  expect(await invokeResult("set_app_behavior")).toContain(
    "this action is only available in the Studio window",
  );
  expect(await invokeResult("set_output_prefs")).toBe("resolved");
});

test("the mock rejects a desktop-only command from a narrow window", async ({
  page,
}) => {
  await installTauriMock(page, "preview");
  await page.goto(root);
  const outcome = await page.evaluate(async () => {
    const internals = (window as unknown as { __TAURI_INTERNALS__: {
      invoke: (command: string, args?: unknown) => Promise<unknown>;
    } }).__TAURI_INTERNALS__;
    try {
      await internals.invoke("cancel_file_job", { id: 1 });
      return "resolved";
    } catch (error) {
      return String(error);
    }
  });
  expect(outcome).toContain("this command requires the flyout or Studio window");
});
