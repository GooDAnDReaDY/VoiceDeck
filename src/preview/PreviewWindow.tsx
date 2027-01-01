import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";

interface PreviewPayload {
  original: string;
  corrected: string;
  timeout_ms: number;
}

interface LiveEditorPayload {
  text: string;
  status: "recording" | "done";
  review: boolean;
  suggestion: string | null;
}

export default function PreviewWindow() {
  const { t } = useTranslation();
  const [data, setData] = useState<PreviewPayload | null>(null);
  const [seconds, setSeconds] = useState(0);
  const [editorMode, setEditorMode] = useState(false);
  const [editorText, setEditorText] = useState("");
  const [editorStatus, setEditorStatus] = useState<"recording" | "done">("recording");
  const [editorReview, setEditorReview] = useState(false);
  const [editorSuggestion, setEditorSuggestion] = useState<string | null>(null);
  const [editorBusy, setEditorBusy] = useState(false);
  const editorRef = useRef<HTMLTextAreaElement | null>(null);
  const pendingSelection = useRef<{ start: number; end: number } | null>(null);
  const editorActiveRef = useRef(false);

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
    invoke<PreviewPayload | null>("get_preview_display")
      .then((payload) => {
        if (payload && !editorActiveRef.current) {
          setEditorMode(false);
          setData(payload);
          setSeconds(Math.ceil(payload.timeout_ms / 1000));
        }
      })
      .catch(() => {});
    const un = listen<PreviewPayload>("preview-show", (event) => {
      editorActiveRef.current = false;
      setEditorMode(false);
      setData(event.payload);
      setSeconds(Math.ceil(event.payload.timeout_ms / 1000));
    });
    const unEditorShow = listen<LiveEditorPayload>("live-editor-show", (event) => {
      editorActiveRef.current = true;
      setData(null);
      setEditorMode(true);
      setEditorText(event.payload.text);
      setEditorStatus(event.payload.status);
      setEditorReview(event.payload.review);
      setEditorSuggestion(event.payload.suggestion);
      setEditorBusy(false);
    });
    const unEditorUpdate = listen<LiveEditorPayload>("live-editor-update", (event) => {
      const textarea = editorRef.current;
      if (textarea) {
        pendingSelection.current = {
          start: textarea.selectionStart,
          end: textarea.selectionEnd,
        };
      }
      setEditorMode(true);
      setEditorText(event.payload.text);
      setEditorStatus(event.payload.status);
      setEditorReview(event.payload.review);
      setEditorSuggestion(event.payload.suggestion);
    });
    const unTheme = listen<string>("theme-changed", (event) => {
      const mode = event.payload === "light" ? "light" : "dark";
      document.documentElement.setAttribute("data-theme", mode);
      localStorage.setItem("voicedeck.theme", mode);
    });
    return () => {
      un.then((f) => f());
      unEditorShow.then((f) => f());
      unEditorUpdate.then((f) => f());
      unTheme.then((f) => f());
    };
  }, []);

  useEffect(() => {
    if (!data) return;
    const timer = window.setInterval(() => {
      setSeconds((value) => (value > 0 ? value - 1 : 0));
    }, 1000);
    return () => window.clearInterval(timer);
  }, [data]);

  useLayoutEffect(() => {
    if (!editorMode) return;
    const textarea = editorRef.current;
    if (!textarea) return;
    const selection = pendingSelection.current;
    pendingSelection.current = null;
    if (selection) {
      const length = textarea.value.length;
      textarea.setSelectionRange(
        Math.min(selection.start, length),
        Math.min(selection.end, length),
      );
    }
  }, [editorText, editorMode]);

  useEffect(() => {
    if (!editorMode) return;
    if (editorStatus === "done") {
      editorRef.current?.focus();
    }
  }, [editorMode, editorStatus]);

  const choose = (choice: "corrected" | "original" | "cancel") => {
    invoke("preview_choose", { choice }).catch(() => {});
  };

  const editLive = (text: string) => {
    setEditorText(text);
    invoke("live_editor_edit", { text }).catch(() => {});
  };

  const finishLive = (action: "insert" | "cancel") => {
    if (editorBusy) return;
    setEditorBusy(true);
    const payload =
      action === "insert"
        ? { action, text: editorText }
        : { action };
    invoke("live_editor_finish", payload)
      .then(() => {
        // Cancel is acknowledged immediately; Insert keeps busy until the
        // window hides on delivery. A recording cancel must not leave the
        // controls permanently disabled if the stream takes a moment to close.
        if (action === "cancel") setEditorBusy(false);
      })
      .catch(() => setEditorBusy(false));
  };

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (editorMode) {
        if (event.key === "Escape") {
          event.preventDefault();
          finishLive("cancel");
        } else if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
          event.preventDefault();
          if (editorStatus === "done") finishLive("insert");
        }
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        choose("cancel");
      }
      if (event.key === "Enter") {
        // Let focused buttons (Insert original / Cancel) activate natively
        // with their own choice; Enter outside buttons keeps the default.
        const target = event.target as HTMLElement | null;
        if (target?.closest("button")) return;
        event.preventDefault();
        choose("corrected");
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  if (editorMode) {
    return (
      <div className="translation-card preview-card">
        <div className="translation-head">
          <span>{t("preview.live_title")}</span>
          <button
            type="button"
            className="translation-close"
            title={t("preview.cancel")}
            aria-label={t("preview.cancel")}
            onClick={() => finishLive("cancel")}
          >
            <span aria-hidden="true">×</span>
          </button>
        </div>
        <div className="preview-body">
          <textarea
            ref={editorRef}
            className="preview-editor"
            aria-label={t("preview.live_title")}
            value={editorText}
            onChange={(event) => editLive(event.target.value)}
            style={{
              flex: 1,
              minHeight: 0,
              resize: "none",
              width: "100%",
              boxSizing: "border-box",
              background: "transparent",
              color: "var(--vd-text)",
              border: "1px solid var(--vd-border-strong)",
              borderRadius: 8,
              padding: 8,
              font: "inherit",
              fontSize: 13,
              lineHeight: 1.35,
              whiteSpace: "pre-wrap",
              outline: "none",
            }}
          />
        </div>
        {editorReview && editorSuggestion !== null && (
          <div
            className="preview-review"
            role="alert"
            style={{
              display: "flex",
              flexWrap: "wrap",
              alignItems: "center",
              gap: 6,
              fontSize: 11,
            }}
          >
            <span style={{ color: "var(--vd-danger)", flex: "1 1 100%" }}>
              {t("preview.live_review")}
            </span>
            <button
              type="button"
              className="vd-btn px-2 py-1 text-[11px]"
              onClick={() => {
                setEditorReview(false);
                setEditorSuggestion(null);
                editLive(editorSuggestion);
              }}
            >
              {t("preview.live_accept_suggestion")}
            </button>
            <button
              type="button"
              className="vd-btn px-2 py-1 text-[11px]"
              onClick={() => {
                setEditorReview(false);
                setEditorSuggestion(null);
                editLive(editorText);
              }}
            >
              {t("preview.live_keep_mine")}
            </button>
          </div>
        )}
        <div className="preview-actions">
          {editorStatus === "done" ? (
            <>
              <button
                type="button"
                className="vd-btn-cta px-3 py-1.5 text-[12px]"
                disabled={editorBusy}
                onClick={() => finishLive("insert")}
              >
                {t("preview.live_insert")}
              </button>
              <button
                type="button"
                className="vd-btn px-3 py-1.5 text-[12px]"
                disabled={editorBusy}
                onClick={() => finishLive("cancel")}
              >
                {t("preview.cancel")}
              </button>
            </>
          ) : (
            <span className="preview-timeout" style={{ marginLeft: 0 }}>
              {t("preview.live_recording")}
            </span>
          )}
          {editorStatus === "done" && (
            <span className="preview-timeout">{t("preview.live_done")}</span>
          )}
        </div>
      </div>
    );
  }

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
