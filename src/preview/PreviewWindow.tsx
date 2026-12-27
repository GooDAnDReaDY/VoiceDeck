import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";

interface PreviewPayload {
  original: string;
  corrected: string;
  timeout_ms: number;
}

export default function PreviewWindow() {
  const { t, i18n } = useTranslation();
  const [data, setData] = useState<PreviewPayload | null>(null);
  const [seconds, setSeconds] = useState(0);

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
    invoke<string | null>("get_ui_language")
      .then((language) => {
        if (language) i18n.changeLanguage(language).catch(() => {});
      })
      .catch(() => {});
    invoke<PreviewPayload | null>("get_preview_display")
      .then((payload) => {
        if (payload) {
          setData(payload);
          setSeconds(Math.ceil(payload.timeout_ms / 1000));
        }
      })
      .catch(() => {});
    const un = listen<PreviewPayload>("preview-show", (event) => {
      setData(event.payload);
      setSeconds(Math.ceil(event.payload.timeout_ms / 1000));
    });
    const unTheme = listen<string>("theme-changed", (event) => {
      const mode = event.payload === "light" ? "light" : "dark";
      document.documentElement.setAttribute("data-theme", mode);
      localStorage.setItem("voicedeck.theme", mode);
    });
    return () => {
      un.then((f) => f());
      unTheme.then((f) => f());
    };
  }, [i18n]);

  useEffect(() => {
    if (!data) return;
    const timer = window.setInterval(() => {
      setSeconds((value) => (value > 0 ? value - 1 : 0));
    }, 1000);
    return () => window.clearInterval(timer);
  }, [data]);

  const choose = (choice: "corrected" | "original" | "cancel") => {
    invoke("preview_choose", { choice }).catch(() => {});
  };

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") choose("cancel");
      if (event.key === "Enter") {
        event.preventDefault();
        choose("corrected");
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  if (!data) return null;

  return (
    <div className="translation-card preview-card">
      <div className="translation-head">
        <span>{t("preview.title")}</span>
        <button
          type="button"
          className="translation-close"
          title={t("preview.cancel")}
          aria-label={t("preview.cancel")}
          onClick={() => choose("cancel")}
        >
          <span aria-hidden="true">×</span>
        </button>
      </div>
      <div className="preview-body">
        <div className="preview-block">
          <div className="preview-label">{t("preview.corrected")}</div>
          <div className="preview-text">{data.corrected}</div>
        </div>
        <div className="preview-block preview-original">
          <div className="preview-label">{t("preview.original")}</div>
          <div className="preview-text">{data.original}</div>
        </div>
      </div>
      <div className="preview-actions">
        <button
          type="button"
          className="vd-btn-cta px-3 py-1.5 text-[12px]"
          autoFocus
          onClick={() => choose("corrected")}
        >
          {t("preview.insert_corrected")}
        </button>
        <button
          type="button"
          className="vd-btn px-3 py-1.5 text-[12px]"
          onClick={() => choose("original")}
        >
          {t("preview.insert_original")}
        </button>
        <span className="preview-timeout">
          {t("preview.timeout", { sec: seconds })}
        </span>
      </div>
    </div>
  );
}
