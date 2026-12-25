import type { ModelStatus } from "../types";

/**
 * The dictation language recommendations are scored against. First-run picks
 * the system locale (ru/en), otherwise the saved choice from the Models tab.
 */
export function modelLanguageFromStorage(): string {
  const saved = localStorage.getItem("voicedeck.modelLanguage");
  if (saved != null) return saved;
  const nav = (navigator.language || "").toLowerCase();
  return nav.startsWith("ru") ? "ru" : nav.startsWith("en") ? "en" : "";
}

export type ScoredModel = { model: ModelStatus; score: number };

/**
 * The recommendation rule (#140): the model's quality score for the language,
 * minus three points when the model does not fit a quarter of the machine's
 * RAM. A model without a measured score for the language is never proposed.
 */
export function scoreModelsForLanguage(
  models: ModelStatus[],
  language: string,
  ramBytes: number | null,
  opts?: { translate?: boolean; streaming?: boolean },
): ScoredModel[] {
  const heavy = (size: number) => !!ramBytes && size > ramBytes / 4;
  return models
    .filter((m) => !opts?.translate || m.capabilities.translate)
    .filter((m) => !opts?.streaming || m.capabilities.streaming)
    .map((m) => {
      const score = m.quality_score?.[language];
      return {
        model: m,
        score: typeof score === "number" ? score - (heavy(m.size) ? 3 : 0) : -1,
      };
    })
    .filter((x) => x.score >= 8)
    .sort((a, b) => b.score - a.score || a.model.size - b.model.size);
}

/** The single model to offer on the first-run banner, or null. */
export function pickRecommendedModel(
  models: ModelStatus[],
  language: string,
  ramBytes: number | null,
): ModelStatus | null {
  return scoreModelsForLanguage(models, language, ramBytes)[0]?.model ?? null;
}
