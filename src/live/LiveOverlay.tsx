import { useEffect, useRef, useState, type CSSProperties } from "react";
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
  active_source?: string | null;
  prefs: LivePrefs;
}

const fallbackPrefs: LivePrefs = {
  source: "mic",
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
  const cardRef = useRef<HTMLDivElement | null>(null);
  const lastHeight = useRef(0);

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

  // #516: grow/shrink the native overlay to the rendered card so large
  // caption fonts are never clipped by the original 140 px height.
  useEffect(() => {
    const card = cardRef.current;
    if (!card || !state) return;
    const apply = () => {
      const height = Math.max(110, Math.min(520, Math.ceil(card.scrollHeight + 16)));
      if (height === lastHeight.current) return;
      lastHeight.current = height;
      invoke("live_captions_set_height", { height }).catch(() => {});
    };
    apply();
    const observer = new ResizeObserver(apply);
    observer.observe(card);
    return () => observer.disconnect();
  }, [state]);

  if (!state) return null;
  if (!state.active && state.status === "stopped") return null;

  const prefs = state.prefs ?? fallbackPrefs;
  const opacity = Math.max(20, Math.min(100, prefs.opacity)) / 100;
  const fontSize = Math.max(12, Math.min(48, prefs.font_size));
  const showSource = prefs.show_original && state.source.trim().length > 0;
  const primaryLine = state.translation.trim() || (prefs.show_original ? "" : state.source);
  const waiting = state.active && !state.source.trim();
  const captureSource =
    state.active_source ?? (state.active ? prefs.source : null);
  const sourceLabel =
    captureSource === "system" ? t("overview.system") : t("overview.mic");

  return (
    <div
      ref={cardRef}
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
          <span className="live-caption-status">
            {t("live_captions.listening")} · {sourceLabel}
          </span>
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
