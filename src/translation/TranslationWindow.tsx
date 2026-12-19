import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { BilingualText } from "../components/BilingualText";

interface TranslationPayload {
  source: string;
  translation: string;
}

export default function TranslationWindow() {
  const { t } = useTranslation();
  const [data, setData] = useState<TranslationPayload | null>(null);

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
    invoke<TranslationPayload | null>("get_translation_display")
      .then((payload) => {
        if (payload) setData(payload);
      })
      .catch(() => {});
    const un = listen<TranslationPayload>("translation-display", (event) => {
      setData(event.payload);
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
  }, []);

  if (!data) return null;

  return (
    <div className="translation-card">
      <div className="translation-head">
        <span>{t("translation.title")}</span>
        <button
          type="button"
          className="translation-close"
          title={t("translation.close")}
          onClick={() => invoke("translation_hide").catch(() => {})}
        >
          <X size={14} />
        </button>
      </div>
      <BilingualText source={data.source} translation={data.translation} compact />
    </div>
  );
}
