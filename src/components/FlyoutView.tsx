import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Settings2, Upload, ArrowRight, Copy, Check, Download } from "lucide-react";
import { LogoMark } from "./LogoMark";
import { Segmented, StatusPill, Switch, WaveMeter } from "./UiControls";
import { StyleOptions } from "./StyleOptions";
import type { useVoiceDeck } from "../hooks/useVoiceDeck";
import type { HistoryEntry } from "../types";
import { localizeDateFilters } from "../lib/searchQuery";
import { writeClipboardText } from "../lib/clipboard";

type DeckState = ReturnType<typeof useVoiceDeck>;

export function FlyoutView({ deck }: { deck: DeckState }) {
  const { t, phase, recording, transcribing, fileBusy, fileEnqueueing, level, audio, saveAudio, postprocess, hotkey, output, saveOutput, writing, saveWriting, activeModel, history, stats, error, pickAudioFile, transcript, availableUpdate, updateInstalling, updateError, installAvailableUpdate, refreshSettings } = deck;
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [copyError, setCopyError] = useState("");
  const [assistantBusy, setAssistantBusy] = useState<string | null>(null);
  const [assistantResults, setAssistantResults] = useState<string[]>([]);
  const [assistantIndex, setAssistantIndex] = useState(0);
  const [assistantAction, setAssistantAction] = useState("");
  const [assistantError, setAssistantError] = useState("");
  const [searchQuery, setSearchQuery] = useState("");
  const [searchResults, setSearchResults] = useState<{
    query: string;
    rows: HistoryEntry[];
  } | null>(null);
  const [searchLoading, setSearchLoading] = useState(false);
  const [searchError, setSearchError] = useState("");
  const searchSeq = useRef(0);
  const searchRef = useRef<HTMLInputElement>(null);

  // The tray "Search dictations" item opens the flyout focused here.
  useEffect(() => {
    const un = listen("open-search", () => {
      setSearchQuery("");
      setSearchResults(null);
      setSearchLoading(false);
      setSearchError("");
      requestAnimationFrame(() => searchRef.current?.focus());
    });
    return () => {
      void un.then((off) => off());
    };
  }, []);

  useEffect(() => {
    const seq = ++searchSeq.current;
    const q = searchQuery.trim();
    setSearchError("");
    if (!q) {
      setSearchResults(null);
      setSearchLoading(false);
      return;
    }
    setSearchLoading(true);
    const timer = setTimeout(() => {
      invoke<HistoryEntry[]>("search_history", { query: localizeDateFilters(q), limit: 8 })
        .then((rows) => {
          if (seq !== searchSeq.current) return;
          setSearchResults({ query: q, rows: Array.isArray(rows) ? rows : [] });
          setSearchLoading(false);
        })
        .catch((error) => {
          if (seq !== searchSeq.current) return;
          setSearchResults({ query: q, rows: [] });
          setSearchError(String(error));
          setSearchLoading(false);
        });
    }, 150);
    return () => clearTimeout(timer);
  }, [searchQuery]);

  const trimmedSearch = searchQuery.trim();
  const currentResults =
    searchResults && searchResults.query === trimmedSearch ? searchResults.rows : [];

  const insertItem = (text: string) => {
    invoke("assistant_insert", { text }).catch(() => {});
  };

  // Exact 24h volume comes from the backend over the full history, not just
  // the slice loaded into the UI.
  const dayStats = {
    count: stats?.last_24h_count ?? 0,
    minutes: Math.round((stats?.last_24h_duration_ms ?? 0) / 60_000),
  };

  const runAssistant = (action: string, variant = 0) => {
    if (!transcript || assistantBusy) return;
    setAssistantBusy(action);
    setAssistantError("");
    if (variant === 0) {
      setAssistantResults([]);
      setAssistantIndex(0);
      setAssistantAction(action);
    }
    const target = action === "translate" ? output?.translate_to ?? "en" : null;
    invoke<string>("assistant_transform", {
      text: transcript,
      action,
      target_language: target,
      variant,
    })
      .then((res) => {
        if (variant === 0) {
          setAssistantResults([res]);
          setAssistantIndex(0);
        } else {
          setAssistantResults((prev) => [...prev, res]);
          setAssistantIndex(assistantResults.length);
        }
      })
      .catch((e) => setAssistantError(String(e)))
      .finally(() => setAssistantBusy(null));
  };

  const copyItem = async (id: string, text: string) => {
    setCopyError("");
    if (!(await writeClipboardText(text))) {
      setCopiedId(null);
      setCopyError(t("history.copy_failed"));
      return;
    }
    setCopiedId(id);
    setTimeout(() => setCopiedId((cur) => (cur === id ? null : cur)), 1200);
  };

  const openStudio = (tab?: string) => {
    invoke("open_studio", { tab: tab ?? null }).catch(() => {});
  };

  const recent = history.slice(0, 2);
  const targetLang = (output?.translate_to ?? "en").toUpperCase();

  return (
    <div className="flyout-shell">
      {/* Header */}
      <header
        data-tauri-drag-region=""
        className="px-4 py-3 border-b flex items-center justify-between shrink-0"
        style={{ background: "var(--vd-header)", borderColor: "var(--vd-border)" }}
      >
        <div className="flex items-center gap-2">
          <LogoMark size={24} />
          <span className="font-bold text-[14px] tracking-tight">{t("app.title")}</span>
        </div>
        <StatusPill phase={phase} recording={recording} busy={transcribing || fileBusy} />
      </header>
      {dayStats.count > 0 && (
        <div className="px-4 pb-1.5 text-[10px] mono" style={{ color: "var(--vd-muted)" }}>
          {t("flyout.day_stats", { count: dayStats.count, minutes: dayStats.minutes })}
        </div>
      )}

      {/* Body */}
      <div className="flex-1 overflow-y-auto p-3.5 space-y-2.5">
        {/* Active Model & Live Signal */}
        <div className="vd-card-hero p-3 space-y-2.5">
          <div className="flex items-center justify-between gap-2">
            <div className="min-w-0">
              <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                {t("overview.kpi_model")}
              </div>
              <div className="text-xs font-semibold truncate flex items-center gap-1.5 mt-0.5">
                <span className="w-1.5 h-1.5 rounded-full shrink-0" style={{ background: "var(--vd-accent)" }} />
                <span className="truncate">
                  {activeModel ? activeModel.name : t("flyout.no_model")}
                  {writing?.auto_route ? " · Auto" : ""}
                </span>
              </div>
            </div>
            <button
              type="button"
              onClick={() => openStudio("models")}
              className="vd-btn text-[11px] shrink-0"
            >
              {t("nav.models")}
            </button>
          </div>

          <div className="vd-subcard px-2.5 py-1.5 flex items-center gap-2.5">
            <Segmented
              value={(audio?.source ?? "mic") as "mic" | "system"}
              options={[
                { value: "mic", label: t("flyout.mic_short") },
                { value: "system", label: t("flyout.sys_short") },
              ]}
              onChange={(source) => saveAudio({ source })}
            />
            <div className="flex-1">
              <WaveMeter recording={recording} level={level} bars={9} />
            </div>
            <span className="mono text-[11px]" style={{ color: "var(--vd-muted)" }}>
              {hotkey?.transcribe ?? "ctrl+space"}
            </span>
          </div>
        </div>

        {/* Quick toggles, grouped by what they actually do. */}
        <div className="vd-card px-3 py-2 space-y-1.5 text-xs">
          <div
            className="text-[9.5px] uppercase tracking-wider font-semibold"
            style={{ color: "var(--vd-muted)" }}
          >
            {t("overview.group_translate")}
          </div>
          <div className="flex items-center justify-between gap-2">
            <span className="truncate">{t("flyout.translate_short", { lang: targetLang })}</span>
            <Switch
              checked={!!output?.translate_to_english}
              onToggle={() => saveOutput({ translate_to_english: !output?.translate_to_english })}
              label={t("general.translate_en")}
            />
          </div>
          <div
            className="text-[9.5px] uppercase tracking-wider font-semibold pt-1"
            style={{ color: "var(--vd-muted)" }}
          >
            {t("overview.group_text")}
          </div>
          <div className="flex items-center justify-between gap-2">
            <span className="truncate">{t("general.remove_fillers")}</span>
            <Switch
              checked={!!writing?.remove_fillers}
              onToggle={() => saveWriting({ remove_fillers: !writing?.remove_fillers })}
              label={t("general.remove_fillers")}
            />
          </div>
          <div className="flex items-center justify-between gap-2">
            <span className="truncate">{t("general.ai_processing")}</span>
            <div className="flex items-center gap-1.5">
              {postprocess?.enabled && (
                <select
                  className="vd-input text-[10px] w-24"
                  value={postprocess?.style || "clean"}
                  onChange={(e) =>
                    invoke("set_polish_mode", {
                      enabled: true,
                      style: e.target.value,
                    })
                      .then(refreshSettings)
                      .catch(() => {})
                  }
                >
                  <StyleOptions
                    prompts={postprocess?.prompts}
                    current={postprocess?.style || "clean"}
                  />
                </select>
              )}
              <Switch
                checked={!!postprocess?.enabled}
                onToggle={() =>
                  invoke("set_polish_mode", { enabled: !postprocess?.enabled, style: postprocess?.style || "clean" })
                    .then(refreshSettings)
                    .catch(() => {})
                }
                label={t("general.ai_processing")}
              />
            </div>
          </div>
          <div
            className="text-[9.5px] uppercase tracking-wider font-semibold pt-1"
            style={{ color: "var(--vd-muted)" }}
          >
            {t("overview.group_dictation")}
          </div>
          <div className="flex items-center justify-between gap-2">
            <span className="truncate">{t("overview.auto_model")}</span>
            <Switch
              checked={writing?.auto_route ?? false}
              onToggle={() => saveWriting({ auto_route: !(writing?.auto_route ?? false) })}
              label={t("overview.auto_model")}
            />
          </div>
        </div>

        {error && (
          <div
            className="px-3 py-2 rounded-lg text-[11.5px]"
            style={{ background: "var(--vd-danger-soft)", color: "var(--vd-danger)" }}
          >
            {error}
          </div>
        )}

        {transcript && (
          <div className="vd-card p-3 space-y-2">
            <div className="text-[11px] font-semibold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
              {t("assistant.title")}
            </div>
            <div className="flex flex-wrap gap-1.5">
              {([
                ["letter", t("assistant.letter")],
                ["short", t("assistant.short")],
                ["summary", t("assistant.summary")],
                ["fix", t("assistant.fix")],
                ["translate", t("assistant.translate", { lang: (output?.translate_to ?? "en").toUpperCase() })],
              ] as const).map(([action, label]) => (
                <button
                  key={action}
                  type="button"
                  className="vd-btn text-[11px]"
                  disabled={assistantBusy !== null}
                  onClick={() => runAssistant(action)}
                >
                  {assistantBusy === action ? "…" : label}
                </button>
              ))}
            </div>
            {assistantError && (
              <div className="text-[11px]" style={{ color: "var(--vd-danger)" }}>
                {assistantError}
              </div>
            )}
            {assistantResults.length > 0 && (
              <div className="vd-subcard p-2 space-y-1.5">
                <div className="text-xs whitespace-pre-wrap">{assistantResults[assistantIndex]}</div>
                <div className="flex flex-wrap items-center gap-1.5">
                  {assistantResults.length > 1 && (
                    <>
                      <button type="button" className="vd-btn text-[11px]" onClick={() => setAssistantIndex((i) => Math.max(0, i - 1))} disabled={assistantIndex === 0}>‹</button>
                      <span className="mono text-[10px]" style={{ color: "var(--vd-muted)" }}>{assistantIndex + 1}/{assistantResults.length}</span>
                      <button type="button" className="vd-btn text-[11px]" onClick={() => setAssistantIndex((i) => Math.min(assistantResults.length - 1, i + 1))} disabled={assistantIndex === assistantResults.length - 1}>›</button>
                    </>
                  )}
                  <button type="button" className="vd-btn text-[11px]" disabled={assistantBusy !== null} onClick={() => runAssistant(assistantAction, assistantResults.length)}>
                    {t("assistant.more")}
                  </button>
                  <button
                    type="button"
                    className="vd-btn text-[11px]"
                    onClick={() => {
                      void writeClipboardText(assistantResults[assistantIndex]).then((ok) => {
                        setAssistantError(ok ? "" : t("history.copy_failed"));
                      });
                    }}
                  >
                    {t("assistant.copy")}
                  </button>
                  <button type="button" className="vd-btn-cta text-[11px]" onClick={() => invoke("assistant_insert", { text: assistantResults[assistantIndex] }).catch((e) => setAssistantError(String(e)))}>
                    {t("assistant.insert")}
                  </button>
                </div>
              </div>
            )}
          </div>
        )}

        <div className="space-y-1.5">
          <input
            ref={searchRef}
            type="text"
            className="vd-input w-full"
            placeholder={t("history.search")}
            aria-busy={searchLoading}
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") setSearchQuery("");
              if (e.key === "Enter" && !searchLoading && trimmedSearch && currentResults[0]) {
                insertItem(currentResults[0].text);
              }
            }}
          />
        </div>
        {copyError && (
          <div role="alert" className="text-[11px]" style={{ color: "var(--vd-danger)" }}>
            {copyError}
          </div>
        )}

        {/* Recent Dictations */}
        <div className="space-y-1.5">
          <div className="flex items-center justify-between px-0.5">
            <span className="text-[11px] font-semibold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
              {t("flyout.recent")}
            </span>
            <button
              type="button"
              onClick={() => openStudio("history")}
              className="inline-flex items-center gap-1 text-[11.5px] font-semibold cursor-pointer bg-transparent border-0 p-0"
              style={{ color: "var(--vd-accent-text)" }}
            >
              <span>{t("nav.all")}</span>
              <ArrowRight size={12} />
            </button>
          </div>

          {trimmedSearch ? (
            searchError ? (
              <div
                role="alert"
                className="vd-card p-3 text-center text-xs"
                style={{ color: "var(--vd-danger)" }}
              >
                {t("history.search_failed", { error: searchError })}
              </div>
            ) : searchLoading && currentResults.length === 0 ? (
              <div
                aria-busy="true"
                className="vd-card p-3 text-center text-xs"
                style={{ color: "var(--vd-muted)" }}
              >
                …
              </div>
            ) : currentResults.length === 0 ? (
              <div className="vd-card p-3 text-center text-xs" style={{ color: "var(--vd-muted)" }}>
                {t("flyout.search_empty")}
              </div>
            ) : (
              currentResults.map((item) => (
                <div key={item.id} className="vd-card p-2.5 space-y-1">
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                      {new Date(Number(item.created_at) * 1000).toLocaleString()}
                    </span>
                    <div className="flex items-center gap-1.5">
                      <button
                        type="button"
                        onClick={() => void copyItem(item.id, item.text)}
                        className="vd-btn px-2 py-0.5 text-[11px]"
                        aria-label={
                          copiedId === item.id ? t("history.copied") : t("history.copy")
                        }
                        title={
                          copiedId === item.id ? t("history.copied") : t("history.copy")
                        }
                      >
                        {copiedId === item.id ? <Check size={11} /> : <Copy size={11} />}
                      </button>
                      <button
                        type="button"
                        onClick={() => insertItem(item.text)}
                        className="vd-btn px-2 py-0.5 text-[11px]"
                      >
                        <span>{t("assistant.insert")}</span>
                      </button>
                    </div>
                  </div>
                  <p className="text-xs m-0 line-clamp-2">{item.text || "—"}</p>
                </div>
              ))
            )
          ) : recent.length === 0 ? (
            <div className="vd-card p-3 text-center text-xs" style={{ color: "var(--vd-muted)" }}>
              {t("history.emptyHint", { hotkey: hotkey?.transcribe ?? "Ctrl+Space" })}
            </div>
          ) : (
            recent.map((item, idx) => (
              <div
                key={item.id}
                className="vd-card p-2.5 space-y-1"
                style={idx === 0 ? { borderLeftWidth: 2, borderLeftColor: "var(--vd-accent)" } : undefined}
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                    {new Date(Number(item.created_at) * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })} ·{" "}
                    {(item.duration_ms / 1000).toFixed(1)}s
                  </span>
                  <button
                    type="button"
                    onClick={() => void copyItem(item.id, item.text)}
                    className="vd-btn px-2 py-0.5 text-[11px]"
                  >
                    {copiedId === item.id ? <Check size={11} /> : <Copy size={11} />}
                    <span>{copiedId === item.id ? t("history.copied") : t("history.copy")}</span>
                  </button>
                </div>
                <p className="text-xs m-0 line-clamp-2">{item.text || "—"}</p>
              </div>
            ))
          )}
        </div>
      </div>

      {/* Update availability, same action as the Overview badge. */}
      {availableUpdate && (
        <button
          type="button"
          disabled={updateInstalling}
          onClick={() => void installAvailableUpdate()}
          className="vd-btn-cta mx-3.5 mb-2 text-xs justify-center shrink-0"
        >
          <Download size={13} />
          {updateInstalling
            ? t("overview.update_installing")
            : t("overview.update_available", { version: availableUpdate })}
        </button>
      )}
      {updateError && (
        <p className="mx-3.5 mb-2 text-[10px]" style={{ color: "var(--vd-danger)" }}>
          {t("overview.update_error", { error: updateError })}
        </p>
      )}

      {/* Footer */}
      <footer
        className="px-3.5 py-2.5 border-t flex items-center justify-between shrink-0"
        style={{ background: "var(--vd-header)", borderColor: "var(--vd-border)" }}
      >
        <button
          type="button"
          disabled={fileEnqueueing}
          onClick={() => void pickAudioFile()}
          className="vd-btn text-xs"
        >
          <Upload size={13} />
          <span>{t("flyout.pick_file")}</span>
        </button>

        <button
          type="button"
          onClick={() => openStudio("overview")}
          className="vd-btn-cta text-xs"
        >
          <Settings2 size={13} />
          <span>{t("nav.open_studio")}</span>
        </button>
      </footer>
    </div>
  );
}
