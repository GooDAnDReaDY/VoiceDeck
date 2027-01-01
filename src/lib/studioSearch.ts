import type { StudioTab } from "../types";
import { STUDIO_SEARCH_TABS } from "./studioSearchIndex";

export interface StudioSearchEntry {
  key: string;
  tab: StudioTab;
  label: string;
}

export const STUDIO_TAB_LABEL_KEYS: Record<StudioTab, string> = {
  overview: "nav.overview",
  meeting: "nav.meeting",
  history: "nav.history",
  chat: "nav.chat",
  io: "nav.io",
  rules: "nav.rules",
  vocab: "nav.vocab",
  models: "nav.models",
  slm: "nav.slm",
  components: "nav.components",
  system: "nav.system",
};

const STUDIO_TABS: ReadonlySet<string> = new Set(Object.keys(STUDIO_TAB_LABEL_KEYS));

function isStudioTab(value: string): value is StudioTab {
  return STUDIO_TABS.has(value);
}

/** Normalize text for case/ё-insensitive substring search. */
export function normalizeStudioSearch(value: string): string {
  return value
    .toLocaleLowerCase()
    .replace(/ё/g, "е")
    .replace(/[_\-.]+/g, " ")
    .replace(/\s+/g, " ")
    .trim();
}

/**
 * Build the live search index from locale strings and the generated
 * key-to-tab map. Only tabs available in the current UI mode are indexed.
 */
export function buildStudioSearchEntries(
  t: (key: string) => string,
  language: string,
  availableTabs: readonly StudioTab[],
): StudioSearchEntry[] {
  const allowed = new Set(availableTabs);
  const seen = new Set<string>();
  const entries: StudioSearchEntry[] = [];
  for (const [key, rawTabs] of Object.entries(STUDIO_SEARCH_TABS)) {
    const tabs = (Array.isArray(rawTabs) ? rawTabs : [rawTabs]).filter(isStudioTab);
    for (const tab of tabs) {
      if (!allowed.has(tab)) continue;
      const label = t(key);
      if (typeof label !== "string" || !label.trim() || label === key) continue;
      const id = `${tab}\u0000${label.toLocaleLowerCase()}`;
      if (seen.has(id)) continue;
      seen.add(id);
      entries.push({ key, tab, label });
    }
  }
  // Re-read once so changing the interface language rebuilds labels even when
  // the hook keeps the same callback identity.
  void language;
  return entries;
}

export interface StudioSearchHit extends StudioSearchEntry {
  tabLabel: string;
  score: number;
}

export function searchStudioEntries(
  entries: readonly StudioSearchEntry[],
  query: string,
  tabLabel: (tab: StudioTab) => string,
): StudioSearchHit[] {
  const phrase = normalizeStudioSearch(query);
  if (!phrase) return [];
  const tokens = phrase.split(" ").filter(Boolean);
  const hits: StudioSearchHit[] = [];
  for (const entry of entries) {
    const label = normalizeStudioSearch(entry.label);
    const keyText = normalizeStudioSearch(entry.key);
    const tabText = normalizeStudioSearch(tabLabel(entry.tab));
    let score = 0;
    if (label === phrase) score = 1000;
    else if (label.startsWith(phrase)) score = 800;
    else if (label.includes(phrase)) score = 600;
    else if (keyText.includes(phrase)) score = 500;
    else if (tokens.every((token) => label.includes(token))) score = 420;
    else if (tokens.every((token) => `${label} ${keyText} ${tabText}`.includes(token))) score = 300;
    else if (tabText.includes(phrase)) score = 120;
    if (score === 0) continue;
    // Prefer short, specific labels and put the current language's exact hits
    // ahead of incidental full-text matches.
    score -= Math.min(label.length, 80) / 20;
    hits.push({ ...entry, tabLabel: tabLabel(entry.tab), score });
  }
  hits.sort((a, b) => b.score - a.score || a.label.localeCompare(b.label));
  return hits.slice(0, 12);
}

/**
 * Find the rendered setting/card that corresponds to a search result. Works
 * across SettingsCard titles, AdvancedCard summaries and SettingRow groups.
 */
export function findStudioSearchTarget(
  root: ParentNode,
  label: string,
): HTMLElement | null {
  const wanted = normalizeStudioSearch(label);
  if (!wanted) return null;
  const candidates = Array.from(
    root.querySelectorAll<HTMLElement>(
      '[aria-label], .vd-settings-title, .vd-advanced-card > summary, .vd-hint, label, h2, h3, [role="heading"], button',
    ),
  );
  let best: HTMLElement | null = null;
  let bestScore = 0;
  for (const element of candidates) {
    const aria = element.getAttribute("aria-label");
    const raw = (aria || element.textContent || "").trim();
    const text = normalizeStudioSearch(raw);
    if (!text) continue;
    let score = 0;
    if (text === wanted) score = 1000;
    else if (text.startsWith(wanted) && wanted.length >= 3) score = 800;
    else if (text.includes(wanted) && wanted.length >= 3) score = 650;
    else if (wanted.includes(text) && text.length >= 4) score = 520;
    if (score === 0) continue;
    // A SettingRow group has the exact accessible label; keep it over a
    // shorter nested text node. Otherwise prefer the most specific match.
    if (element.getAttribute("role") === "group") score += 10;
    if (element.classList.contains("vd-settings-title")) score += 8;
    if (element.hasAttribute("aria-label")) score += 6;
    score -= Math.min(text.length, 120) / 100;
    if (score > bestScore) {
      bestScore = score;
      best = element;
    }
  }
  return best;
}
