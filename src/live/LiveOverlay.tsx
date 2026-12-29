import { useEffect, useState, type CSSProperties } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";

interface LivePrefs {
  source: string;
  from: string;
  to: string;
  show_original: boolean;
  font_size: number;
  opacity: number;
  save_history: boolean;
}

interface LiveState {
  active: boolean;
  status: string;
  source: string;
  translation: string;
  dropped: number;
  message: string | null;
  prefs: LivePrefs;
}

const fallbackPrefs: LivePrefs = {
  source: "system",
  from: "en",
  to: "ru",
  show_original: true,
  font_size: 20,
  opacity: 80,
  save_history: false,
};

export default function LiveOverlay() {
  const { t } = useTranslation();
  const [state, setState] = useState<LiveState | null>(null);

  useEffect(() => {
    const initial = localStorage.getItem("voicedeck.theme") === "light" ? "light" : "dark";
    document.documentElement.setAttribute("data-theme", initial);
    invoke<string>("get_theme")
      .then((theme) => {
        const mode = theme === "light" ? "light" : "dark";
        document.documentElement.setAttribute("data-theme", mode);
        localStorage.setItem("voicedeck.theme", mode);
      })
      .catch(() => {});
    invoke<LiveState>("get_live_captions_state")
      .then((next) => {
        if (next) setState(next);
      })
      .catch(() => {});
    const un = listen<LiveState>("live-captions", (event) => setState(event.payload));
    const unTheme = listen<string>("theme-changed", (event) => {
      const mode = event.payload === "light" ? "light" : "dark";
      document.documentElement.setAttribute("data-theme", mode);
      localStorage.setItem("voicedeck.theme", mode);
    });
    return () => {
      un.then((off) => off());
      unTheme.then((off) => off());
    };
  }, []);

  if (!state) return null;
  if (!state.active && state.status === "stopped") return null;

  const prefs = state.prefs ?? fallbackPrefs;
  const opacity = Math.max(20, Math.min(100, prefs.opacity)) / 100;
  const fontSize = Math.max(12, Math.min(48, prefs.font_size));
  const showSource = prefs.show_original && state.source.trim().length > 0;
  const primaryLine = state.translation.trim() || (prefs.show_original ? "" : state.source);
  const waiting = state.active && !state.source.trim();

  return (
    <div
      className="live-caption-card"
      role="status"
      aria-live="polite"
      style={
        {
          "--live-opacity": opacity,
          fontSize: `${fontSize}px`,
        } as CSSProperties
      }
    >
      <div className="live-caption-head">
        <span className={`live-caption-dot${state.active ? " is-active" : ""}`} aria-hidden="true" />
        <span>{t("live_captions.title")}</span>
        {state.active ? (
          <span className="live-caption-status">{t("live_captions.listening")}</span>
        ) : null}
      </div>
      {state.message ? <div className="live-caption-message">{state.message}</div> : null}
      {waiting ? <div className="live-caption-waiting">{t("live_captions.waiting")}</div> : null}
      {showSource ? (
        <div className="live-caption-source" dir="auto">
          {state.source}
        </div>
      ) : null}
      {primaryLine ? (
        <div className="live-caption-translation" dir="auto">
          {primaryLine}
        </div>
      ) : null}
    </div>
  );
}
