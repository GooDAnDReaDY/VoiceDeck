import i18n from "i18next";
import { initReactI18next } from "react-i18next";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import en from "./locales/en.json";
import ru from "./locales/ru.json";
import de from "./locales/de.json";
import es from "./locales/es.json";
import fr from "./locales/fr.json";
import zh from "./locales/zh.json";
import ja from "./locales/ja.json";
import ar from "./locales/ar.json";
import hi from "./locales/hi.json";
import pt from "./locales/pt.json";

export const UI_LANGUAGES = ["en", "ru", "zh", "hi", "es", "fr", "ar", "pt", "de", "ja"] as const;
export type UiLanguage = (typeof UI_LANGUAGES)[number];

/** Map "de-DE", "zh_CN" etc. to a shipped locale; null when unsupported. */
export function normalizeLanguage(raw: string | null | undefined): UiLanguage | null {
  if (!raw) return null;
  const base = raw.toLowerCase().split(/[-_]/)[0];
  return (UI_LANGUAGES as readonly string[]).includes(base) ? (base as UiLanguage) : null;
}

function systemLanguage(): UiLanguage {
  return normalizeLanguage(navigator.language) ?? "en";
}

const stored = normalizeLanguage(localStorage.getItem("voicedeck.lang")) ?? systemLanguage();

i18n.use(initReactI18next).init({
  resources: {
    en: { translation: en },
    ru: { translation: ru },
    de: { translation: de },
    es: { translation: es },
    fr: { translation: fr },
    zh: { translation: zh },
    ja: { translation: ja },
    ar: { translation: ar },
    hi: { translation: hi },
    pt: { translation: pt },
  },
  lng: stored,
  fallbackLng: "en",
  interpolation: { escapeValue: false },
});

i18n.on("languageChanged", (lng) => localStorage.setItem("voicedeck.lang", lng));

const RTL_LANGUAGES = ["ar"];

function applyDocumentLanguage(lng: string) {
  const normalized = normalizeLanguage(lng) ?? "en";
  document.documentElement.lang = normalized;
  document.documentElement.dir = RTL_LANGUAGES.includes(normalized) ? "rtl" : "ltr";
  localStorage.setItem("voicedeck.lang", normalized);
}

i18n.on("languageChanged", applyDocumentLanguage);
applyDocumentLanguage(stored);

// Other WebView windows share localStorage; keep them in sync immediately.
window.addEventListener("storage", (event) => {
  if (event.key !== "voicedeck.lang" || !event.newValue) return;
  if (event.newValue !== normalizeLanguage(i18n.language)) {
    void i18n.changeLanguage(event.newValue);
  }
});

// The Rust setting is the source of truth so the tray can switch languages
// even while no window is open (#137). "auto" follows the system locale.
function applyFromSettings(code: string) {
  const next = code === "auto" ? systemLanguage() : normalizeLanguage(code);
  if (next && next !== normalizeLanguage(i18n.language)) {
    void i18n.changeLanguage(next);
  }
}

void invoke<string>("get_ui_language").then(applyFromSettings).catch(() => {});
void listen<string>("ui-language-changed", (event) => applyFromSettings(event.payload)).catch(
  () => {},
);

export default i18n;
