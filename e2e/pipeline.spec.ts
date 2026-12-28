import { test, expect } from "@playwright/test";
import { installTauriMock, recordedCalls } from "./mock";

const root = "http://127.0.0.1:4173/";

test("output pipeline card toggles steps and previews text", async ({ page }) => {
  await installTauriMock(page, "studio", {
    get_output_pipeline: [
      { id: "snippets", enabled: true },
      { id: "voice_commands", enabled: true },
      { id: "cleanup", enabled: true },
      { id: "dictionary", enabled: true },
      { id: "trailing_space", enabled: true },
    ],
    preview_output_pipeline: {
      original: "докер",
      output: "Docker",
      steps: [{ id: "dictionary", output: "Docker" }],
    },
  });
  await page.goto(root);
  await page.getByRole("button", { name: "Dictionary & Rules" }).click();
  await expect(page.getByText("Output pipeline")).toBeVisible();
  await page.getByRole("checkbox", { name: "Cleanup & fillers" }).click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) =>
          call.cmd === "set_output_pipeline" &&
          Array.isArray(call.args?.["steps"]) &&
          (call.args?.["steps"] as { id: string; enabled: boolean }[]).some(
            (step) => step.id === "cleanup" && step.enabled === false,
          ),
      ),
    )
    .toBe(true);
  await page.getByPlaceholder("Try text…").fill("докер");
  await page.getByRole("button", { name: "Preview" }).click();
  await expect(page.getByText("Docker").first()).toBeVisible();
});
