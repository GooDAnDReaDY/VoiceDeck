import { test, expect } from "@playwright/test";
import { installTauriMock } from "./mock";

const root = "http://127.0.0.1:4173/";

const customModel = {
  id: "gigaam-v3-e2e-rnnt-Q8_0",
  name: "gigaam-v3-e2e-rnnt-Q8_0",
  description: "",
  family: "custom",
  license: "custom",
  parameters: "",
  languages: ["ru"],
  capabilities: {
    translate: false,
    languageDetection: false,
    streaming: false,
    punctuation: true,
    capitalization: true,
  },
  quality_wer_pct: {},
  quality_score: {},
  recommended_for: [],
  filename: "gigaam-v3-e2e-rnnt-Q8_0.gguf",
  size: 273678336,
  installed: true,
  active: false,
  downloading: false,
  downloaded_bytes: 0,
  custom: true,
  url: "https://example.com/gigaam-v3-e2e-rnnt-Q8_0.gguf",
};

test("custom model card keeps its remove button inside the card", async ({ page }) => {
  await page.setViewportSize({ width: 920, height: 620 });
  await installTauriMock(page, "studio", {
    get_ui_language: "ru",
    get_model_language: "ru",
    list_models: [customModel],
  });
  await page.goto(root);
  await page.getByRole("button", { name: "Модели STT" }).click();
  const card = page.locator(".vd-card, .vd-card-hero").filter({ hasText: "gigaam-v3-e2e-rnnt-Q8_0" }).first();
  await expect(card).toBeVisible();
  const close = card.getByRole("button", { name: "Удалить свою модель" });
  const load = card.getByRole("button", { name: "Загрузить" });
  const removeFile = card.getByRole("button", { name: "Удалить", exact: true });
  await expect(close).toBeVisible();
  const cardBox = await card.boundingBox();
  const closeBox = await close.boundingBox();
  const loadBox = await load.boundingBox();
  const deleteBox = await removeFile.boundingBox();
  if (!cardBox || !closeBox || !loadBox || !deleteBox) throw new Error("missing button geometry");
  for (const box of [loadBox, deleteBox, closeBox]) {
    expect(box.x).toBeGreaterThanOrEqual(cardBox.x + 8);
    expect(box.x + box.width).toBeLessThanOrEqual(cardBox.x + cardBox.width - 8);
  }
  expect(closeBox.x).toBeGreaterThanOrEqual(deleteBox.x + deleteBox.width);
  const centerY = (box: { y: number; height: number }) => box.y + box.height / 2;
  // Subpixel font metrics differ across CI runners (seen up to ~2.8px);
  // 4px still proves the buttons share one row without being brittle.
  expect(Math.abs(centerY(closeBox) - centerY(deleteBox))).toBeLessThanOrEqual(4);
  expect(Math.abs(centerY(closeBox) - centerY(loadBox))).toBeLessThanOrEqual(4);
});
