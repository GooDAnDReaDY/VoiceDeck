import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { Check, Copy, X } from "lucide-react";

interface ResultPayload {
  text: string;
  action: string | null;
  streaming: boolean;
}

export default function ResultPanel() {
  const { t } = useTranslation();
  const [payload, setPayload] = useState<ResultPayload | null>(null);
  const [copied, setCopied] = useState(false);
  const [error, setError] = useState("");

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
    invoke<ResultPayload | null>("get_assistant_result")
      .then((next) => {
        if (next) setPayload(next);
      })
      .catch(() => {});
    const unResult = listen<ResultPayload>("assistant-result", (event) => {
      setPayload(event.payload);
      setCopied(false);
      setError("");
    });
    const unChunk = listen<{ text: string }>("assistant-result-chunk", (event) => {
      setPayload((previous) => ({
        text: `${previous?.text ?? ""}${event.payload.text ?? ""}`,
        action: previous?.action ?? null,
        streaming: true,
      }));
      setCopied(false);
    });
    const unTheme = listen<string>("theme-changed", (event) => {
      const mode = event.payload === "light" ? "light" : "dark";
      document.documentElement.setAttribute("data-theme", mode);
      localStorage.setItem("voicedeck.theme", mode);
    });
    return () => {
      unResult.then((off) => off());
      unChunk.then((off) => off());
      unTheme.then((off) => off());
    };
  }, []);

  if (!payload) return null;

  const copy = () => {
    setError("");
    invoke("result_panel_copy")
      .then(() => {
        setCopied(true);
        window.setTimeout(() => setCopied(false), 1500);
      })
      .catch((reason) => setError(String(reason)));
  };

  return (
    <div className="result-card" role="dialog" aria-label={t("result_panel.title")}>
      <div className="result-head">
        <span>{t("result_panel.title")}</span>
        <button
          type="button"
          className="translation-close"
          title={t("result_panel.close")}
          aria-label={t("result_panel.close")}
          onClick={() => invoke("result_panel_hide").catch(() => {})}
        >
          <X size={14} />
        </button>
      </div>
      <div className="result-body" tabIndex={0}>
        <span>{payload.text}</span>
        {payload.streaming ? (
          <span className="result-streaming" aria-label={t("result_panel.streaming")}>
            …
          </span>
        ) : null}
      </div>
      <div className="result-actions">
        <span className="result-hint">{t("result_panel.copy_hint")}</span>
        <button type="button" className="vd-btn-cta" onClick={copy}>
          {copied ? <Check size={13} /> : <Copy size={13} />}
          {copied ? t("result_panel.copied") : t("result_panel.copy")}
        </button>
      </div>
      {error ? (
        <div className="result-error" role="alert">
          {error}
        </div>
      ) : null}
    </div>
  );
}
