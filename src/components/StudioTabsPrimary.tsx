import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { StyleOptions } from "./StyleOptions";
import { listen } from "@tauri-apps/api/event";
import {
  Check,
  Copy,
  Download,
  History as HistoryIcon,
  PanelTop,
  Pause,
  Pencil,
  Play,
  Plus,
  RotateCcw,
  Star,
  Trash2,
  Upload,
  X,
} from "lucide-react";
import { Segmented, Switch, WaveMeter } from "./UiControls";
import { BilingualText } from "./BilingualText";
import type { HistoryEntry, HistoryStats, MachineInfo, RecoveryItem, StudioTab } from "../types";
import { StudioSearch } from "./StudioSearch";
import type { useVoiceDeck } from "../hooks/useVoiceDeck";
import { localizeModelDescription } from "../i18n/modelDescriptions";
import { modelLanguageFromStorage, pickRecommendedModel, scoreModelsForLanguage } from "../lib/modelPick";
import { diffTranscripts, type DiffToken } from "../lib/textDiff";
import { localizeDateFilters } from "../lib/searchQuery";
import { writeClipboardText } from "../lib/clipboard";

type DeckState = ReturnType<typeof useVoiceDeck>;

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value >= 10 ? Math.round(value) : value.toFixed(1)} ${units[unit]}`;
}

function formatTimeSec(sec: number): string {
  if (!Number.isFinite(sec) || sec < 0) return "0:00";
  const m = Math.floor(sec / 60);
  const s = Math.floor(sec % 60);
  return `${m}:${String(s).padStart(2, "0")}`;
}

function TranscriptDiffColumn({
  label,
  model,
  tokens,
  tone,
}: {
  label: string;
  model: string;
  tokens: DiffToken[];
  tone: "left" | "right";
}) {
  const highlight = tone === "left" ? "var(--vd-danger-soft)" : "var(--vd-accent-soft)";
  return (
    <div className="space-y-1.5 min-w-0">
      <div className="text-[11px] truncate" style={{ color: "var(--vd-muted)" }}>
        {label} · <span className="mono">{model}</span>
      </div>
      <div className="vd-subcard p-2.5 text-xs leading-relaxed whitespace-pre-wrap max-h-[240px] overflow-y-auto">
        {tokens.map((token, index) =>
          token.changed ? (
            <mark
              key={`${index}-${token.text}`}
              style={{ background: highlight, color: "inherit", borderRadius: 3 }}
            >
              {token.text}
            </mark>
          ) : (
            <span key={`${index}-${token.text}`}>{token.text}</span>
          ),
        )}
      </div>
    </div>
  );
}

export function OverviewTab({
  deck,
  onNavigate,
  availableTabs,
  onSearchNavigate,
}: {
  deck: DeckState;
  onNavigate: (tab: StudioTab) => void;
  availableTabs: readonly StudioTab[];
  onSearchNavigate: (tab: StudioTab, label: string) => void;
}) {
  const {
    t,
    i18n,
    notice,
    dismissNotice,
    activeModel,
    audio,
    saveAudio,
    output,
    saveOutput,
    writing,
    saveWriting,
    appModes,
    postprocess,
    refreshSettings,
    transcript,
    recording,
    level,
    hotkey,
    stats,
    fileBusy,
    fileEnqueueing,
    fileJobs,
    pickAudioFile,
    cancelFileJob,
    availableUpdate,
    updateInstalling,
    updateError,
    installAvailableUpdate,
    models,
  } = deck;
  const [copied, setCopied] = useState(false);
  const [copyFailed, setCopyFailed] = useState(false);
  const [machineInfo, setMachineInfo] = useState<MachineInfo | null>(null);
  useEffect(() => {
    invoke<MachineInfo>("machine_info").then(setMachineInfo).catch(() => {});
  }, []);
  // First-run recommendation (#398): the best measured model for the user's
  // language and RAM. Nothing is fetched from the network until the user
  // presses the download button.
  const welcomeModel = useMemo(() => {
    const language =
      modelLanguageFromStorage() || (i18n.language?.startsWith("ru") ? "ru" : "en");
    return pickRecommendedModel(models, language, machineInfo?.total_ram_bytes ?? null);
  }, [models, machineInfo, i18n.language]);
  const activeJob = (status: string) => status === "queued" || status === "running";
  const visibleFileJobs = [...fileJobs]
    .sort((a, b) => Number(activeJob(b.status)) - Number(activeJob(a.status)) || b.id - a.id)
    .slice(0, 5);
  // Local calendar date: the backend buckets activity by local midnight (#396).
  const nowDate = new Date();
  const todayKey = `${nowDate.getFullYear()}-${String(nowDate.getMonth() + 1).padStart(2, "0")}-${String(nowDate.getDate()).padStart(2, "0")}`;
  const todayCount = (stats?.daily ?? []).find((d) => d.date === todayKey)?.count ?? 0;
  const daily = stats?.daily ?? [];
  const hasHistory = !!stats && stats.entries > 0;
  const maxDayWords = Math.max(1, ...daily.map((d) => d.words ?? 0));
  const wordsToday = stats?.words_today ?? daily[daily.length - 1]?.words ?? 0;
  const durationSecs = stats?.duration_secs ?? 0;
  // WPM only when the history has a measured speaking duration (#396).
  const avgWpm =
    durationSecs > 0 && stats?.wpm != null && stats.wpm > 0 ? stats.wpm : null;
  // Time saved assumes an average typing speed of 40 WPM against the measured
  // dictation time; it needs real durations too.
  const savedSecs =
    durationSecs > 0 && stats
      ? Math.max(0, Math.round((stats.words / 40) * 60 - durationSecs))
      : null;
  const fmtNumber = (value: number) =>
    value.toLocaleString(i18n.resolvedLanguage || undefined);
  const savedLabel =
    savedSecs === null
      ? "—"
      : savedSecs >= 3600
        ? `${Math.floor(savedSecs / 3600)} ${t("stats.unit_hour")} ${Math.round((savedSecs % 3600) / 60)} ${t("stats.unit_min")}`
        : `${Math.round(savedSecs / 60)} ${t("stats.unit_min")}`;
  useEffect(() => {
    // Opening Overview refreshes availability; the shared deck state updates
    // the Studio badge and the Flyout banner.
    invoke("check_updates_now", { force: false }).catch(() => {});
  }, []);

  const copyLast = async () => {
    if (!transcript) return;
    setCopyFailed(false);
    if (!(await writeClipboardText(transcript))) {
      setCopied(false);
      setCopyFailed(true);
      return;
    }
    setCopied(true);
    setTimeout(() => setCopied(false), 1200);
  };

  const [setup, setSetup] = useState<{
    ready: boolean;
    onboarded: boolean;
    checks: { id: string; ok: boolean; detail: string }[];
  } | null>(null);
  useEffect(() => {
    const refreshSetup = () =>
      invoke<{
        ready: boolean;
        onboarded: boolean;
        checks: { id: string; ok: boolean; detail: string }[];
      } | null>("get_setup_status")
        .then((status) => {
          if (status && Array.isArray(status.checks)) {
            setSetup(status);
          }
        })
        .catch(() => {});
    refreshSetup();
    const unBlocked = listen("dictation-blocked", refreshSetup);
    const unHotkey = listen("hotkey-status", refreshSetup);
    const unSettings = listen("settings-changed", refreshSetup);
    return () => {
      void unBlocked.then((unlisten) => unlisten());
      void unHotkey.then((unlisten) => unlisten());
      void unSettings.then((unlisten) => unlisten());
    };
  }, []);

  const micLabel =
    audio?.mic_device && audio.mic_device.length > 0
      ? audio.mic_device
      : t("general.default_mic");

  return (
    <div className="space-y-4">
      <StudioSearch availableTabs={availableTabs} onNavigate={onSearchNavigate} />
      {setup && !setup.ready && !setup.onboarded && (
        <div
          className="vd-card p-4 space-y-2"
          style={{ borderLeftWidth: 3, borderLeftColor: "var(--vd-accent)" }}
        >
          <div className="flex items-center justify-between gap-2">
            <span className="font-bold text-sm">{t("setup.title")}</span>
            <button
              type="button"
              className="vd-btn"
              onClick={() => {
                const previous = setup;
                setSetup({ ...setup, onboarded: true });
                invoke("dismiss_setup").catch(() => setSetup(previous));
              }}
            >
              {t("setup.dismiss")}
            </button>
          </div>
          <p className="text-xs m-0" style={{ color: "var(--vd-muted)" }}>
            {t("setup.hint")}
          </p>
          {setup.checks.map((check) => (
            <div key={check.id} className="flex items-center justify-between gap-2 text-[11px]">
              <span style={{ color: check.ok ? "var(--vd-success)" : "var(--vd-danger)" }}>
                {check.ok ? "✓" : "•"} {t(`setup.${check.id}`)}
                {check.id === "platform" && check.detail === "wayland"
                  ? ` — ${t("setup.wayland")}`
                  : check.id === "platform" && check.detail === "accessibility"
                    ? ` — ${t("setup.macos_accessibility")}`
                    : check.id === "platform" && check.detail === "microphone"
                      ? ` — ${t("setup.macos_microphone")}`
                      : ""}
              </span>
              {!check.ok && (
                <button
                  type="button"
                  className="vd-btn text-[11px]"
                  onClick={() => {
                    if (
                      check.id === "platform" &&
                      (check.detail === "accessibility" || check.detail === "microphone")
                    ) {
                      invoke("open_permission_settings", { kind: check.detail }).catch(() => {});
                      return;
                    }
                    onNavigate(check.id === "model" ? "models" : "io");
                  }}
                >
                  {t("setup.fix")}
                </button>
              )}
            </div>
          ))}
        </div>
      )}
      {notice && (
        <div
          className="vd-card p-4 space-y-2"
          style={{ borderLeftWidth: 3, borderLeftColor: "var(--vd-accent)" }}
        >
          <div className="flex items-center justify-between gap-3">
            <span className="font-bold text-sm">
              {t(notice.kind === "welcome" ? "onboarding.title" : "whatsnew.title")}
            </span>
            <div className="flex gap-2">
              <button type="button" className="vd-btn" onClick={() => onNavigate("models")}>
                {t("nav.models")}
              </button>
              <button type="button" className="vd-btn-cta" onClick={dismissNotice}>
                {t("onboarding.done")}
              </button>
            </div>
          </div>
          {notice.kind === "whatsnew" ? (
            <div className="space-y-2">
              {(t("whatsnew.highlights", { returnObjects: true }) as unknown as Array<{
                title: string;
                desc: string;
              }>).map((h) => (
                <div key={h.title} className="vd-subcard p-2.5">
                  <div className="text-[12px] font-semibold">{h.title}</div>
                  <div className="text-[11px] mt-0.5" style={{ color: "var(--vd-muted)" }}>
                    {h.desc}
                  </div>
                </div>
              ))}
            </div>
          ) : (
            <p className="text-xs whitespace-pre-line m-0" style={{ color: "var(--vd-muted)" }}>
              {t("onboarding.body")}
            </p>
          )}
          {notice.kind === "welcome" && welcomeModel && (
            <div className="vd-subcard p-2.5 flex items-center justify-between gap-2">
              <div className="text-[11px] min-w-0">
                <span style={{ color: "var(--vd-muted)" }}>
                  {t("onboarding.recommended")}:{" "}
                </span>
                <span className="font-semibold">{welcomeModel.name}</span>
                <span style={{ color: "var(--vd-muted)" }}>
                  {" "}
                  · {formatBytes(welcomeModel.size)}
                </span>
              </div>
              <button
                type="button"
                className="vd-btn-cta text-[11px] shrink-0"
                onClick={() => {
                  invoke("download_model", { id: welcomeModel.id }).catch(() => {});
                  onNavigate("models");
                }}
              >
                {t("onboarding.download_start")}
              </button>
            </div>
          )}
        </div>
      )}

      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-bold tracking-tight m-0">{t("overview.title")}</h1>
          <p className="text-xs m-0 mt-0.5" style={{ color: "var(--vd-muted)" }}>
            {t("status.hint", { hotkey: hotkey?.transcribe ?? "Ctrl+Space" })}
          </p>
        </div>
        <div className="flex flex-col items-end gap-1 shrink-0">
          {availableUpdate && (
            <button
              type="button"
              className="vd-btn-cta flex items-center gap-1.5 shrink-0"
              disabled={updateInstalling}
              onClick={installAvailableUpdate}
            >
              <Download size={14} />
              {updateInstalling
                ? t("overview.update_installing")
                : t("overview.update_available", { version: availableUpdate })}
            </button>
          )}
          {updateError && (
            <span className="text-[10px] max-w-[240px] text-right" style={{ color: "var(--vd-danger, #f87171)" }}>
              {t("overview.update_error", { error: updateError })}
            </span>
          )}
        </div>
      </div>

      <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
        <button
          type="button"
          onClick={() => onNavigate("models")}
          className="vd-card-hero p-3.5 text-left cursor-pointer space-y-1 transition hover:opacity-95"
        >
          <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
            {t("overview.kpi_model")}
          </div>
          <div className="text-sm font-bold truncate">
            {activeModel ? activeModel.name : t("flyout.no_model")}
          </div>
          <div className="text-[11px]" style={{ color: "var(--vd-success)" }}>
            ● {writing?.auto_route ? t("overview.kpi_auto_route") : t("overview.kpi_manual")}
          </div>
        </button>

        <button
          type="button"
          onClick={() => onNavigate("io")}
          className="vd-card p-3.5 text-left cursor-pointer space-y-1 transition hover:opacity-95"
        >
          <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
            {t("overview.kpi_source")}
          </div>
          <div className="text-sm font-bold">
            {(audio?.source ?? "mic") === "system" ? t("overview.system") : t("overview.mic")} ·{" "}
            {audio?.channel === "Left" ? "Left" : audio?.channel === "Right" ? "Right" : "Mono"}
          </div>
          <div className="text-[11px] truncate" style={{ color: "var(--vd-muted)" }}>
            {micLabel}
          </div>
        </button>

        <button
          type="button"
          onClick={() => onNavigate("rules")}
          className="vd-card p-3.5 text-left cursor-pointer space-y-1 transition hover:opacity-95"
        >
          <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
            {t("overview.kpi_paste")}
          </div>
          <div className="text-sm font-bold">
            {output?.paste_method === "direct"
              ? t("general.paste_direct")
              : t("general.paste_clipboard")}
          </div>
          <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
            {t("overview.kpi_rules_count", { count: appModes.length })}
          </div>
        </button>
      </div>

      {stats && stats.entries > 0 && (
        <div className="vd-card p-3.5 grid grid-cols-2 sm:grid-cols-4 gap-3 text-xs">
          <div className="space-y-1">
            <div style={{ color: "var(--vd-muted)" }}>{t("stats.today")}</div>
            <div className="text-sm font-bold mono">{todayCount}</div>
          </div>
          <div className="space-y-1">
            <div style={{ color: "var(--vd-muted)" }}>{t("stats.entries")}</div>
            <div className="text-sm font-bold mono">{stats.entries}</div>
          </div>
          <div className="space-y-1">
            <div style={{ color: "var(--vd-muted)" }}>{t("stats.minutes")}</div>
            <div className="text-sm font-bold mono">{Math.round(stats.duration_secs / 60)}</div>
          </div>
          <div className="space-y-1">
            <div style={{ color: "var(--vd-muted)" }}>{t("stats.favorites")}</div>
            <div className="text-sm font-bold mono">{stats.favorites}</div>
          </div>
        </div>
      )}

      {/* Daily activity (#396): words per local day for the retention window
          (up to 14 days), plus today/total words, average WPM and time saved.
          The block always renders at the same height, so the layout never
          jumps when the first dictation arrives. */}
      <div className="vd-card p-3.5 space-y-3">
        <div className="text-[11px] font-bold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
          {t("stats.activity_title")}
        </div>
        <div
          className="flex items-end gap-1 h-16"
          role={hasHistory ? "img" : undefined}
          aria-label={hasHistory ? t("stats.activity_title") : undefined}
        >
          {hasHistory ? (
            daily.map((d, idx) => {
              const dayWords = d.words ?? 0;
              const pct = Math.round((dayWords / maxDayWords) * 100);
              return (
                <div
                  key={d.date}
                  className="flex-1 h-full flex items-end justify-center"
                  title={t("stats.bar_tooltip", { date: d.date, words: dayWords })}
                >
                  <div
                    className="w-full rounded-t-[3px]"
                    style={{
                      height: dayWords > 0 ? `${Math.max(6, pct)}%` : "2px",
                      background:
                        idx === daily.length - 1 ? "var(--vd-accent)" : "var(--vd-pill-bg)",
                      transition: "height 180ms ease",
                    }}
                  />
                </div>
              );
            })
          ) : (
            <div
              className="w-full h-full flex items-center justify-center text-[11.5px] text-center px-2"
              style={{ color: "var(--vd-muted)" }}
            >
              {t("stats.activity_empty")}
            </div>
          )}
        </div>
        <div className="grid grid-cols-2 sm:grid-cols-4 gap-3 text-xs">
          <div className="space-y-1">
            <div style={{ color: "var(--vd-muted)" }}>{t("stats.words_today")}</div>
            <div className="text-sm font-bold mono">{fmtNumber(wordsToday)}</div>
          </div>
          <div className="space-y-1">
            <div style={{ color: "var(--vd-muted)" }}>{t("stats.words_total")}</div>
            <div className="text-sm font-bold mono">{fmtNumber(stats?.words ?? 0)}</div>
          </div>
          <div className="space-y-1">
            <div style={{ color: "var(--vd-muted)" }}>{t("stats.avg_wpm")}</div>
            <div className="text-sm font-bold mono">{avgWpm !== null ? avgWpm : "—"}</div>
          </div>
          <div className="space-y-1">
            <div style={{ color: "var(--vd-muted)" }}>{t("stats.time_saved")}</div>
            <div className="text-sm font-bold mono">{savedLabel}</div>
          </div>
        </div>
      </div>

      <div className="grid grid-cols-1 lg:grid-cols-12 gap-3">
        <div
          className="lg:col-span-7 vd-card p-4 space-y-2.5"
          style={{ borderLeftWidth: 3, borderLeftColor: "var(--vd-accent)" }}
        >
          <div className="flex items-center justify-between gap-2">
            <span
              className="text-[11px] font-bold uppercase tracking-wider"
              style={{ color: "var(--vd-muted)" }}
            >
              {t("overview.last_transcript")}
            </span>
            <div className="flex gap-1.5">
              <button
                type="button"
                className="vd-btn"
                disabled={!transcript}
                onClick={() => void copyLast()}
              >
                {copied ? <Check size={12} /> : <Copy size={12} />}
                <span>
                  {copied
                    ? t("history.copied")
                    : copyFailed
                      ? t("history.copy_failed")
                      : t("history.copy")}
                </span>
              </button>
              <button type="button" className="vd-btn" onClick={() => onNavigate("history")}>
                {t("nav.history")}
              </button>
            </div>
          </div>
          <p className="text-[13.5px] leading-relaxed m-0 whitespace-pre-wrap min-h-[48px]">
            {transcript || (
              <span style={{ color: "var(--vd-muted)" }}>
                {t("history.emptyHint", { hotkey: hotkey?.transcribe ?? "Ctrl+Space" })}
              </span>
            )}
          </p>
        </div>

        <div className="lg:col-span-5 vd-subcard p-4 border-2 border-dashed flex flex-col items-center justify-center text-center gap-2">
          <Upload size={18} style={{ color: "var(--vd-accent)" }} />
          <div className="text-xs font-semibold">{t("overview.file_drop_title")}</div>
          <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
            {t("overview.file_drop_hint")}
          </div>
          <button
            type="button"
            disabled={fileEnqueueing}
            onClick={() => void pickAudioFile()}
            className="vd-btn mt-1"
          >
            {fileEnqueueing ? t("status.files") : t("overview.file_pick")}
          </button>
          {visibleFileJobs.length > 0 && (
            <div className="mt-2 w-full space-y-1.5 text-left">
              {visibleFileJobs.map((job) => (
                <div
                  key={job.id}
                  className="rounded-md px-2 py-1.5 space-y-1"
                  style={{ border: "1px solid var(--vd-border)" }}
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="truncate text-[11px] font-medium">
                      {job.original_filename}
                    </span>
                    <span className="shrink-0 text-[10px]" style={{ color: "var(--vd-muted)" }}>
                      {t(`overview.file_status_${job.status}`)}
                    </span>
                  </div>
                  {activeJob(job.status) && (
                    <div
                      className="h-1 overflow-hidden rounded"
                      style={{ background: "var(--vd-border)" }}
                    >
                      <div
                        className="h-full transition-all"
                        style={{ width: `${job.progress}%`, background: "var(--vd-accent)" }}
                      />
                    </div>
                  )}
                  <div
                    className="flex items-center justify-between gap-2 text-[10px]"
                    style={{ color: "var(--vd-muted)" }}
                  >
                    <span className="truncate">
                      {job.status === "failed"
                        ? job.error
                        : job.duration_ms > 0
                          ? `${Math.round(job.duration_ms / 1000)} s`
                          : `${job.progress}%`}
                    </span>
                    {activeJob(job.status) ? (
                      <button
                        type="button"
                        className="vd-btn shrink-0 text-[10px]"
                        disabled={job.cancel_requested}
                        onClick={() => void cancelFileJob(job.id)}
                      >
                        {job.cancel_requested
                          ? t("overview.file_cancelling")
                          : t("overview.file_cancel")}
                      </button>
                    ) : job.status === "done" ? (
                      <span className="flex items-center gap-1.5 shrink-0">
                        {job.txt_path && (
                          <button
                            type="button"
                            className="vd-btn text-[10px]"
                            onClick={() =>
                              invoke("reveal_path", { path: job.txt_path }).catch(() => {})
                            }
                          >
                            {t("overview.file_reveal")}
                          </button>
                        )}
                        <button
                          type="button"
                          className="vd-btn text-[10px]"
                          onClick={() => onNavigate("history")}
                        >
                          {t("overview.file_open")}
                        </button>
                      </span>
                    ) : null}
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>
      </div>

      <div className="vd-card p-3.5 space-y-3">
        <div
          className="flex flex-wrap items-center justify-between gap-3 pb-2.5 border-b"
          style={{ borderColor: "var(--vd-border)" }}
        >
          <div className="flex items-center gap-2.5">
            <span className="text-xs font-semibold">{t("overview.signal")}</span>
            <Segmented
              value={(audio?.source ?? "mic") as "mic" | "system"}
              options={[
                { value: "mic", label: t("overview.mic") },
                { value: "system", label: t("overview.system") },
              ]}
              onChange={(source) => saveAudio({ source })}
            />
          </div>
          <WaveMeter recording={recording} level={level} bars={12} />
        </div>

        {/* Two columns so the switches line up regardless of label length. */}
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-x-8 gap-y-2.5 text-xs">
          <div className="text-[10px] uppercase tracking-wider font-semibold sm:col-span-2" style={{ color: "var(--vd-muted)" }}>
            {t("overview.group_translate")}
          </div>
          <div className="flex items-center justify-between gap-2 min-w-0 sm:col-span-2">
            <span className="truncate">{t("general.translate_en")}</span>
            <Switch label={t("general.translate_en")}
              checked={!!output?.translate_to_english}
              onToggle={() => saveOutput({ translate_to_english: !output?.translate_to_english })}
            />
          </div>
          <div className="text-[10px] uppercase tracking-wider font-semibold sm:col-span-2 pt-1" style={{ color: "var(--vd-muted)" }}>
            {t("overview.group_text")}
          </div>
          <div className="flex items-center justify-between gap-2 min-w-0 sm:col-span-2">
            <span className="truncate">{t("general.remove_fillers")}</span>
            <Switch label={t("general.remove_fillers")}
              checked={!!writing?.remove_fillers}
              onToggle={() => saveWriting({ remove_fillers: !writing?.remove_fillers })}
            />
          </div>
          <p className="text-[10.5px] m-0 sm:col-span-2" style={{ color: "var(--vd-muted)" }}>
            {t("general.hint_remove_fillers")}
          </p>
          <div className="flex items-center justify-between gap-2 min-w-0 sm:col-span-2">
            <span className="truncate">{t("general.ai_processing")}</span>
            <div className="flex items-center gap-2">
              {postprocess?.enabled && (
                <select
                  className="vd-input text-[11px] w-28"
                  value={postprocess?.style || "clean"}
                  onChange={(e) =>
                    invoke("set_polish_mode", { enabled: true, style: e.target.value })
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
          <p className="text-[10.5px] m-0 sm:col-span-2" style={{ color: "var(--vd-muted)" }}>
            {t("overview.ai_hint")}
          </p>
          <div className="text-[10px] uppercase tracking-wider font-semibold sm:col-span-2 pt-1" style={{ color: "var(--vd-muted)" }}>
            {t("overview.group_dictation")}
          </div>
          <div className="flex items-center justify-between gap-2 min-w-0 sm:col-span-2">
            <span className="truncate">{t("general.voice_commands").split(" (")[0]}</span>
            <Switch label={t("general.voice_commands")}
              checked={writing?.voice_commands ?? true}
              onToggle={() => saveWriting({ voice_commands: !(writing?.voice_commands ?? true) })}
            />
          </div>
          <div className="flex items-center justify-between gap-2 min-w-0 sm:col-span-2">
            <span className="truncate">{t("overview.auto_model")}</span>
            <Switch label={t("overview.auto_model")}
              checked={writing?.auto_route ?? false}
              onToggle={() => saveWriting({ auto_route: !(writing?.auto_route ?? false) })}
            />
          </div>
          <div className="flex items-center justify-between gap-2 text-xs sm:col-span-2">
            <span className="truncate">{t("general.stop_word")}</span>
            <input
              className="vd-input mono w-32 text-right"
              placeholder={t("general.stop_word_hint")}
              value={writing?.stop_word ?? ""}
              onChange={(e) => saveWriting({ stop_word: e.target.value })}
            />
          </div>
        </div>
      </div>
    </div>
  );
}

export function HistoryTab({ deck }: { deck: DeckState }) {
  const {
    t,
    history,
    historyHasMore,
    historyLoadingMore,
    loadMoreHistory,
    refreshHistory,
    mergeHistoryEntry,
    removeHistoryEntry,
    refreshSettings,
    historyPrefs,
    saveHistoryPrefs,
    hotkey,
    output,
    models,
  } = deck;
  const [historyStats, setHistoryStats] = useState<HistoryStats | null>(null);
  const [recovery, setRecovery] = useState<RecoveryItem[]>([]);
  const refreshRecovery = () =>
    invoke<RecoveryItem[]>("get_recovery_buffer")
      .then((items) => setRecovery(Array.isArray(items) ? items : []))
      .catch(() => {});
  useEffect(() => {
    refreshRecovery();
  }, [history]);
  const [rtModel, setRtModel] = useState<string>("");
  const statsSeq = useRef(0);
  useEffect(() => {
    const seq = ++statsSeq.current;
    let cancelled = false;
    invoke<HistoryStats>("get_history_stats")
      .then((next) => {
        if (!cancelled && seq === statsSeq.current) setHistoryStats(next);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [
    history,
    historyPrefs?.history_limit,
    historyPrefs?.retention_days,
    historyPrefs?.save_dictation_audio,
    historyPrefs?.audio_storage_limit_mb,
  ]);
  const limitValue = historyPrefs?.history_limit ?? 2000;
  const averageEntryBytes =
    historyStats && historyStats.entries > 0
      ? historyStats.recordings_bytes / historyStats.entries
      : 0;
  const estimatedBytes =
    limitValue === 0
      ? historyStats?.recordings_bytes ?? 0
      : averageEntryBytes * limitValue;
  const [search, setSearch] = useState("");
  const [remote, setRemote] = useState<HistoryEntry[] | null>(null);
  const [searchError, setSearchError] = useState("");
  const [searchLoading, setSearchLoading] = useState(false);
  const [tagInput, setTagInput] = useState("");
  const [exportFormat, setExportFormat] = useState("md");
  const [exportStatus, setExportStatus] = useState("");
  const [segmentExportStatus, setSegmentExportStatus] = useState("");
  const speakerLabel = (speaker: string) => {
    if (speaker === "you") return t("meeting.you");
    if (speaker === "them") return t("meeting.them");
    if (speaker.startsWith("speaker_")) {
      return t("meeting.voice", { n: speaker.slice("speaker_".length) });
    }
    return speaker;
  };
  const [assistantBusy, setAssistantBusy] = useState<string | null>(null);
  const [assistantResults, setAssistantResults] = useState<string[]>([]);
  const [assistantIndex, setAssistantIndex] = useState(0);
  const [assistantAction, setAssistantAction] = useState("");
  const [assistantForId, setAssistantForId] = useState<string | null>(null);
  const [assistantError, setAssistantError] = useState("");
  const copyHistoryText = useCallback(async (id: string, text: string) => {
    setCopyErrorId(null);
    if (!(await writeClipboardText(text))) {
      setCopiedId(null);
      setCopyErrorId(id);
      return false;
    }
    setCopiedId(id);
    setTimeout(() => setCopiedId((cur) => (cur === id ? null : cur)), 1200);
    return true;
  }, []);
  const [confirmReplace, setConfirmReplace] = useState(false);
  const assistantSeq = useRef(0);
  const activeEntryRef = useRef<HistoryEntry | null>(null);
  const [tagBusy, setTagBusy] = useState(false);
  const [onlyFav, setOnlyFav] = useState(false);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  useEffect(() => {
    const focus = (id: string) => setSelectedId(id);
    try {
      const pending = sessionStorage.getItem("vd-history-focus");
      if (pending) {
        sessionStorage.removeItem("vd-history-focus");
        focus(pending);
      }
    } catch {
      // Storage can be unavailable in a restricted webview.
    }
    const listener = (event: Event) => {
      const id = (event as CustomEvent).detail;
      if (typeof id === "string" && id) focus(id);
    };
    window.addEventListener("vd-history-focus", listener);
    return () => window.removeEventListener("vd-history-focus", listener);
  }, []);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [copyErrorId, setCopyErrorId] = useState<string | null>(null);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editText, setEditText] = useState("");
  const [editBusy, setEditBusy] = useState(false);
  const [editStatus, setEditStatus] = useState("");
  const [editError, setEditError] = useState("");
  const [retryingId, setRetryingId] = useState<string | null>(null);
  const [retryingVariant, setRetryingVariant] = useState(false);
  const [variantSwitchingId, setVariantSwitchingId] = useState<string | null>(null);
  const [compareVariantId, setCompareVariantId] = useState<string | null>(null);
  const [retryProgress, setRetryProgress] = useState(0);
  const retrySeq = useRef(0);
  const switchSeq = useRef(0);
  const searchSeq = useRef(0);
  const [recoveryError, setRecoveryError] = useState("");
  useEffect(() => {
    const un = listen<{ id: string; progress: number }>(
      "history-retranscribe-progress",
      (event) => {
        if (event.payload.id === retryingId) {
          setRetryProgress(event.payload.progress);
        }
      },
    );
    return () => {
      void un.then((off) => off());
    };
  }, [retryingId]);
  const [audioError, setAudioError] = useState("");
  const [playing, setPlaying] = useState(false);
  const [curTime, setCurTime] = useState(0);
  const [durTime, setDurTime] = useState(0);
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const urlRef = useRef<string | null>(null);
  const clipAudioRef = useRef<HTMLAudioElement | null>(null);
  const clipUrlRef = useRef<string | null>(null);
  /// Latest clip intent (#494): late IPC responses older than this are ignored.
  const clipSeq = useRef(0);
  const audioSeq = useRef(0);
  const [activeClip, setActiveClip] = useState<{
    wordIndex?: number;
    segmentIndex?: number;
  } | null>(null);

  useEffect(() => {
    let cancelled = false;
    const seq = ++searchSeq.current;
    const q = search.trim();
    setRemote(null);
    setSearchError("");
    if (!q) {
      setSearchLoading(false);
      return;
    }
    const backendQuery = localizeDateFilters(
      onlyFav && !/fav(?:orite)?:/i.test(q) ? `${q} fav:true` : q,
    );
    setSearchLoading(true);
    const timer = window.setTimeout(() => {
      invoke<HistoryEntry[]>("search_history", { query: backendQuery, limit: 500 })
        .then((rows) => {
          if (cancelled || seq !== searchSeq.current) return;
          setRemote(Array.isArray(rows) ? rows : []);
          setSearchError("");
          setSearchLoading(false);
        })
        .catch((error) => {
          if (cancelled || seq !== searchSeq.current) return;
          setRemote(null);
          setSearchError(String(error));
          setSearchLoading(false);
        });
    }, 200);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [search, history, onlyFav]);

  const applyUpdatedEntry = useCallback(
    (updated: HistoryEntry) => {
      mergeHistoryEntry(updated);
      setRemote((previous) =>
        previous
          ? previous.map((item) => (item.id === updated.id ? updated : item))
          : previous,
      );
    },
    [mergeHistoryEntry],
  );

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    const ranked = q.length > 0 && remote !== null;
    const base = ranked ? remote : history;
    return base.filter((e) => {
      if (onlyFav && !e.favorite) return false;
      if (!q || ranked) return true;
      return (
        e.text.toLowerCase().includes(q) ||
        (e.translation ?? "").toLowerCase().includes(q) ||
        e.model.toLowerCase().includes(q) ||
        (e.tags ?? []).join(" ").toLowerCase().includes(q)
      );
    });
  }, [remote, history, onlyFav, search]);

  const activeEntry: HistoryEntry | null = useMemo(() => {
    if (filtered.length === 0) return null;
    return filtered.find((e) => e.id === selectedId) ?? filtered[0];
  }, [filtered, selectedId]);
  activeEntryRef.current = activeEntry;
  const variants = activeEntry?.variants ?? [];
  const activeVariant = variants.find((variant) => variant.is_active) ?? variants[0] ?? null;
  // Explicit processing summary (#361): only the rows this entry actually has.
  const processingItems: [string, string][] = [];
  if (activeEntry) {
    if (activeEntry.app) processingItems.push([t("history.proc_app"), activeEntry.app]);
    if (activeEntry.matched_by) {
      const profile = [activeEntry.profile_id, activeEntry.matched_by, activeEntry.host]
        .filter((value) => !!value)
        .join(" · ");
      processingItems.push([t("history.proc_profile"), profile]);
    }
    if (activeEntry.device_id) {
      processingItems.push([t("history.proc_device"), activeEntry.device_id]);
    }
    if (activeEntry.language) {
      processingItems.push([
        t("history.proc_language"),
        activeEntry.language_source
          ? `${activeEntry.language} · ${activeEntry.language_source}`
          : activeEntry.language,
      ]);
    }
    const cleanupApplied = (activeEntry.raw_text ?? "").trim() !== "";
    processingItems.push([
      t("history.proc_cleanup"),
      activeEntry.cleanup_skipped
        ? t("history.proc_cleanup_skipped")
        : cleanupApplied
          ? t("history.proc_cleanup_applied")
          : t("history.proc_cleanup_plain"),
    ]);
    if ((activeEntry.applied_dictionary_rules?.length ?? 0) > 0) {
      processingItems.push([
        t("history.proc_dictionary"),
        String(activeEntry.applied_dictionary_rules?.length ?? 0),
      ]);
    }
    if (activeEntry.assistant_action) {
      processingItems.push([t("history.proc_assistant"), activeEntry.assistant_action]);
    }
    if (activeEntry.insert_status) {
      processingItems.push([
        t("history.proc_insert"),
        activeEntry.insert_reason
          ? `${activeEntry.insert_status} · ${activeEntry.insert_reason}`
          : activeEntry.insert_status,
      ]);
    }
    if (activeEntry.translation) {
      processingItems.push([t("history.proc_translation"), "✓"]);
    }
    if (activeEntry.post_insert_action) {
      processingItems.push([
        t("history.proc_post_insert"),
        activeEntry.post_insert_result
          ? `${activeEntry.post_insert_action} · ${activeEntry.post_insert_result}`
          : activeEntry.post_insert_action,
      ]);
    }
    if (activeVariant?.infer_ms != null) {
      processingItems.push([t("history.proc_asr_time"), `${activeVariant.infer_ms} ms`]);
    }
  }
  const compareVariant =
    variants.find((variant) => variant.id === compareVariantId && variant.id !== activeVariant?.id) ??
    variants.find((variant) => variant.id !== activeVariant?.id) ??
    null;
  const variantDiff = useMemo(
    () =>
      activeVariant && compareVariant
        ? diffTranscripts(activeVariant.text, compareVariant.text)
        : null,
    [activeVariant?.id, activeVariant?.text, compareVariant?.id, compareVariant?.text],
  );

  const stopClip = () => {
    clipSeq.current += 1;
    if (clipAudioRef.current) {
      clipAudioRef.current.onended = null;
      clipAudioRef.current.pause();
      clipAudioRef.current = null;
    }
    if (clipUrlRef.current) {
      URL.revokeObjectURL(clipUrlRef.current);
      clipUrlRef.current = null;
    }
    setActiveClip(null);
  };

  const stopAudio = () => {
    audioSeq.current += 1;
    if (audioRef.current) {
      audioRef.current.pause();
      audioRef.current = null;
    }
    if (urlRef.current) {
      URL.revokeObjectURL(urlRef.current);
      urlRef.current = null;
    }
    setPlaying(false);
    setCurTime(0);
    setDurTime(0);
  };

  useEffect(() => {
    stopAudio();
    stopClip();
    setAudioError("");
    assistantSeq.current += 1;
    setAssistantBusy(null);
    setAssistantResults([]);
    setAssistantIndex(0);
    setAssistantAction("");
    setAssistantForId(null);
    setAssistantError("");
    setConfirmReplace(false);
    setEditingId(null);
    setEditBusy(false);
    setEditStatus("");
    setEditError("");
    setTagBusy(false);
    setTagInput("");
    setCompareVariantId(null);
  }, [activeEntry?.id]);

  useEffect(
    () => () => {
      stopAudio();
      stopClip();
    },
    [],
  );

  const togglePlay = async (entry: HistoryEntry) => {
    if (!entry.audio_file) {
      setAudioError(t("history.audio_removed"));
      return;
    }
    stopClip();
    if (audioRef.current) {
      if (playing) {
        audioRef.current.pause();
        setPlaying(false);
      } else {
        try {
          await audioRef.current.play();
          setPlaying(true);
        } catch {
          setAudioError(t("history.audio_missing"));
        }
      }
      return;
    }
    setAudioError("");
    const seq = ++audioSeq.current;
    const entryId = entry.id;
    try {
      // Long recordings can be hundreds of MB; do not copy them through IPC
      // into the webview. Hand them to the system media player instead.
      if (entry.duration_ms > 5 * 60 * 1000) {
        await invoke("open_history_audio", { id: entryId });
        return;
      }
      const raw = await invoke<ArrayBuffer>("get_history_audio", { id: entryId });
      // A newer click, a row change or unmount owns the player now.
      if (seq !== audioSeq.current || activeEntryRef.current?.id !== entryId) {
        return;
      }
      const blob = new Blob([raw], { type: "audio/wav" });
      const url = URL.createObjectURL(blob);
      urlRef.current = url;
      const el = new Audio(url);
      audioRef.current = el;
      el.onloadedmetadata = () => {
        if (seq === audioSeq.current) setDurTime(el.duration || entry.duration_ms / 1000);
      };
      el.ontimeupdate = () => {
        if (seq === audioSeq.current) setCurTime(el.currentTime);
      };
      el.onended = () => {
        if (seq === audioSeq.current) {
          setPlaying(false);
          setCurTime(0);
        }
      };
      await el.play();
      if (seq !== audioSeq.current || activeEntryRef.current?.id !== entryId) {
        el.pause();
        if (urlRef.current === url) {
          URL.revokeObjectURL(url);
          urlRef.current = null;
        }
        if (audioRef.current === el) audioRef.current = null;
        return;
      }
      setPlaying(true);
    } catch {
      if (seq === audioSeq.current) setAudioError(t("history.audio_missing"));
    }
  };

  const seekAudio = (pct: number) => {
    if (!audioRef.current || !durTime) return;
    audioRef.current.currentTime = Math.max(0, Math.min(durTime, pct * durTime));
    setCurTime(audioRef.current.currentTime);
  };

  // Play a short slice of the entry recording around a word or segment
  // (#461); the backend slices the WAV so long files are never copied.
  const playClip = async (
    entry: HistoryEntry,
    startMs: number,
    endMs: number,
    target: { wordIndex?: number; segmentIndex?: number },
  ) => {
    if (!entry.audio_file) {
      setAudioError(t("history.audio_removed"));
      return;
    }
    const sameTarget =
      target.wordIndex !== undefined
        ? activeClip?.wordIndex === target.wordIndex
        : activeClip?.segmentIndex === target.segmentIndex;
    if (sameTarget && clipAudioRef.current) {
      stopClip();
      return;
    }
    if (audioRef.current) {
      audioRef.current.pause();
      setPlaying(false);
    }
    stopClip();
    setAudioError("");
    const request = ++clipSeq.current;
    const entryId = entry.id;
    try {
      const raw = await invoke<ArrayBuffer>("get_history_audio_clip", {
        id: entryId,
        start_ms: Math.max(0, Math.floor(startMs)),
        end_ms: Math.max(0, Math.ceil(endMs)),
      });
      // A newer click, a row change or unmount owns the player now.
      if (clipSeq.current !== request || activeEntryRef.current?.id !== entryId) {
        return;
      }
      const blob = new Blob([raw], { type: "audio/wav" });
      const url = URL.createObjectURL(blob);
      clipUrlRef.current = url;
      const el = new Audio(url);
      clipAudioRef.current = el;
      setActiveClip(target);
      el.onended = () => {
        if (clipAudioRef.current !== el) return;
        clipAudioRef.current = null;
        if (clipUrlRef.current === url) {
          URL.revokeObjectURL(url);
          clipUrlRef.current = null;
        }
        setActiveClip(null);
      };
      await el.play();
    } catch {
      if (clipSeq.current === request) {
        stopClip();
        setAudioError(t("history.audio_missing"));
      }
    }
  };

  const toggleFav = (entry: HistoryEntry) => {
    const nextFavorite = !entry.favorite;
    invoke("set_history_favorite", { id: entry.id, favorite: nextFavorite })
      .then(() => {
        applyUpdatedEntry({ ...entry, favorite: nextFavorite });
        refreshHistory();
      })
      .catch((e) => setEditError(String(e)));
  };

  const runAssistant = (action: string, variant = 0) => {
    if (!activeEntry || assistantBusy) return;
    const entry = activeEntry;
    const entryId = entry.id;
    const request = ++assistantSeq.current;
    setAssistantForId(entryId);
    setAssistantBusy(action);
    setAssistantError("");
    setConfirmReplace(false);
    if (variant === 0) {
      setAssistantResults([]);
      setAssistantIndex(0);
      setAssistantAction(action);
    }
    const target = action === "translate" ? output?.translate_to ?? "en" : null;
    invoke<string>("assistant_transform", {
      text: entry.text,
      action,
      target_language: target,
      variant,
    })
      .then((res) => {
        if (assistantSeq.current !== request || activeEntryRef.current?.id !== entryId) return;
        if (variant === 0) {
          setAssistantResults([res]);
          setAssistantIndex(0);
        } else {
          setAssistantResults((prev) => [...prev, res]);
          // The variant lands at the end; a stale length closure would
          // point at an older result.
          setAssistantIndex((i) => i + 1);
        }
      })
      .catch((e) => {
        if (assistantSeq.current === request && activeEntryRef.current?.id === entryId) {
          setAssistantError(String(e));
        }
      })
      .finally(() => {
        if (assistantSeq.current === request) setAssistantBusy(null);
      });
  };

  const replaceWithAssistant = () => {
    if (!activeEntry || assistantForId !== activeEntry.id) return;
    if (!assistantResults[assistantIndex]) return;
    invoke("apply_assistant_result", {
      id: activeEntry.id,
      text: assistantResults[assistantIndex],
      action: assistantAction,
    })
      .then(() => {
        setConfirmReplace(false);
        refreshHistory();
      })
      .catch((e) => setAssistantError(String(e)));
  };

  const restoreOriginal = () => {
    if (!activeEntry) return;
    invoke("restore_history_text", { id: activeEntry.id })
      .then(refreshHistory)
      .catch((e) => setAssistantError(String(e)));
  };

  const startEdit = (entry: HistoryEntry) => {
    setEditingId(entry.id);
    setEditText(entry.text);
    setEditStatus("");
    setEditError("");
  };

  const cancelEdit = () => {
    setEditingId(null);
    setEditStatus("");
    setEditError("");
  };

  const saveEdit = (rememberRules: boolean) => {
    if (!activeEntry || editBusy) return;
    const text = editText.trim();
    if (!text) return;
    setEditBusy(true);
    setEditStatus("");
    setEditError("");
    invoke<string[]>("update_history_text", {
      id: activeEntry.id,
      text,
      remember_rules: rememberRules,
    })
      .then((rules) => {
        setEditingId(null);
        if (rememberRules) {
          setEditStatus(
            rules.length > 0
              ? t("history.rules_saved", { count: rules.length, rules: rules.join("; ") })
              : t("history.no_rules"),
          );
        }
        refreshHistory();
        void refreshSettings?.();
      })
      .catch((e) => setEditError(String(e)))
      .finally(() => setEditBusy(false));
  };

  const retryEntry = (entry: HistoryEntry) => {
    if (retryingId || variantSwitchingId) return;
    const token = ++retrySeq.current;
    setRetryProgress(0);
    setRetryingId(entry.id);
    setRetryingVariant(false);
    setEditStatus("");
    setEditError("");
    invoke<HistoryEntry>("retranscribe_history", { id: entry.id, model_id: rtModel || null })
      .then((updated) => {
        if (updated) applyUpdatedEntry(updated);
        refreshHistory();
      })
      .catch((e) => {
        if (retrySeq.current === token) setEditError(String(e));
      })
      .finally(() => {
        if (retrySeq.current !== token) return;
        setRetryingId(null);
        setRetryingVariant(false);
        setRetryProgress(0);
      });
  };

  const addVariant = (entry: HistoryEntry) => {
    if (retryingId || variantSwitchingId || !entry.audio_file) return;
    const token = ++retrySeq.current;
    setRetryProgress(0);
    setRetryingId(entry.id);
    setRetryingVariant(true);
    setEditStatus("");
    setEditError("");
    invoke<HistoryEntry>("retranscribe_history_variant", {
      id: entry.id,
      model_id: rtModel || null,
    })
      .then((updated) => {
        if (!updated) return;
        applyUpdatedEntry(updated);
        const last = updated.variants?.[updated.variants.length - 1];
        if (last && activeEntryRef.current?.id === entry.id) setCompareVariantId(last.id);
        refreshHistory();
      })
      .catch((e) => {
        if (retrySeq.current === token) setEditError(String(e));
      })
      .finally(() => {
        if (retrySeq.current !== token) return;
        setRetryingId(null);
        setRetryingVariant(false);
        setRetryProgress(0);
      });
  };

  const switchVariant = (entry: HistoryEntry, variantId: string) => {
    if (retryingId || variantSwitchingId) return;
    const token = ++switchSeq.current;
    const previousActive = entry.variants?.find((variant) => variant.is_active)?.id ?? null;
    setVariantSwitchingId(variantId);
    setEditStatus("");
    setEditError("");
    invoke<HistoryEntry>("set_history_variant", { id: entry.id, variant_id: variantId })
      .then((updated) => {
        if (!updated) return;
        applyUpdatedEntry(updated);
        const active = updated.variants?.find((variant) => variant.is_active)?.id ?? null;
        if (
          activeEntryRef.current?.id === entry.id &&
          previousActive &&
          previousActive !== active
        ) {
          setCompareVariantId(previousActive);
        }
        refreshHistory();
      })
      .catch((e) => {
        if (switchSeq.current === token) setEditError(String(e));
      })
      .finally(() => {
        if (switchSeq.current === token) setVariantSwitchingId(null);
      });
  };

  const cancelRetry = (id: string) => {
    invoke("cancel_retranscribe", { id }).catch(() => {});
  };

  const addTag = () => {
    if (!activeEntry || tagBusy) return;
    const tag = tagInput.trim();
    if (!tag) return;
    const next = Array.from(new Set([...(activeEntry.tags ?? []), tag]));
    setTagBusy(true);
    invoke("set_history_tags", { id: activeEntry.id, tags: next })
      .then(() => {
        setTagInput("");
        refreshHistory();
      })
      .catch((e) => setEditError(String(e)))
      .finally(() => setTagBusy(false));
  };

  const removeTag = (tag: string) => {
    if (!activeEntry || tagBusy) return;
    const next = (activeEntry.tags ?? []).filter((x) => x !== tag);
    setTagBusy(true);
    invoke("set_history_tags", { id: activeEntry.id, tags: next })
      .then(refreshHistory)
      .catch((e) => setEditError(String(e)))
      .finally(() => setTagBusy(false));
  };

  const exportHistory = async () => {
    try {
      const { save } = await import("@tauri-apps/plugin-dialog");
      const path = await save({
        defaultPath: `voicedeck-history.${exportFormat}`,
        filters: [{ name: exportFormat.toUpperCase(), extensions: [exportFormat] }],
      });
      if (typeof path !== "string") return;
      const count = await invoke<number>("export_history", {
        format: exportFormat,
        path,
        voiceLabel: t("meeting.voice_base"),
      });
      setExportStatus(t("history.export_done", { count }));
    } catch {
      setExportStatus(t("history.export_failed"));
    }
  };

  // Diarized entries (#402) export with speaker labels in MD/SRT/VTT through
  // the same formatter as meetings.
  const exportSegments = async (format: "md" | "srt" | "vtt") => {
    if (!activeEntry) return;
    setSegmentExportStatus("");
    try {
      const { save } = await import("@tauri-apps/plugin-dialog");
      const path = await save({
        defaultPath: `transcript-${activeEntry.id}.${format}`,
        filters: [{ name: format.toUpperCase(), extensions: [format] }],
      });
      if (typeof path !== "string") return;
      await invoke("export_meeting", {
        id: activeEntry.id,
        format,
        path,
        youLabel: t("meeting.you"),
        themLabel: t("meeting.them"),
        voiceLabel: t("meeting.voice_base"),
      });
      setSegmentExportStatus(t("meeting.exported", { path }));
    } catch (error) {
      setSegmentExportStatus(t("meeting.export_failed", { error: String(error) }));
    }
  };

  const deleteEntry = (entry: HistoryEntry) => {
    if (!window.confirm(t("history.delete_confirm"))) return;
    invoke("delete_history", { id: entry.id })
      .then(() => {
        removeHistoryEntry(entry.id);
        setRemote((previous) =>
          previous ? previous.filter((item) => item.id !== entry.id) : previous,
        );
        refreshHistory();
      })
      .catch((e) => setEditError(String(e)));
  };

  const retryRecovery = (item: RecoveryItem) => {
    if (retryingId || !item.has_audio) return;
    const token = ++retrySeq.current;
    setRetryProgress(0);
    setRetryingId(item.id);
    setRecoveryError("");
    invoke<HistoryEntry>("retranscribe_history", { id: item.id, model_id: rtModel || null })
      .then((updated) => {
        if (updated) applyUpdatedEntry(updated);
        refreshHistory();
        refreshRecovery();
      })
      .catch((error) => {
        if (retrySeq.current === token) setRecoveryError(String(error));
      })
      .finally(() => {
        if (retrySeq.current !== token) return;
        setRetryingId(null);
        setRetryProgress(0);
      });
  };

  const dismissRecovery = (item: RecoveryItem) => {
    if (!window.confirm(t("history.recovery_delete_confirm"))) return;
    invoke("delete_history", { id: item.id })
      .then(() => {
        refreshHistory();
        refreshRecovery();
      })
      .catch((e) => setRecoveryError(String(e)));
  };

  return (
    <div className="space-y-3 h-full flex flex-col">
      {recovery.length > 0 && (
        <div className="vd-card p-3 text-xs space-y-1.5">
          <div className="font-semibold">{t("history.recovery_title")}</div>
          {recoveryError && (
            <div className="text-[10px]" style={{ color: "var(--vd-danger)" }}>
              {recoveryError}
            </div>
          )}
          {recovery.slice(0, 8).map((item) => (
            <div key={item.id} className="flex items-center justify-between gap-2">
              <span className="truncate" style={{ color: "var(--vd-muted)" }}>
                {item.status === "failed"
                  ? t("history.recovery_failed")
                  : item.status === "recovered"
                    ? t("history.recovery_recovered")
                    : t("history.recovery_ok")}
                {item.text.trim() ? ` · ${item.text.slice(0, 80)}` : ""}
              </span>
              <div className="flex gap-1.5 shrink-0">
                {item.status !== "ok" && (
                  <>
                    <button
                      type="button"
                      className="vd-btn text-[10px]"
                      disabled={retryingId !== null || !item.has_audio}
                      title={!item.has_audio ? t("history.recovery_no_audio") : undefined}
                      onClick={() => retryRecovery(item)}
                    >
                      {retryingId === item.id
                        ? `${t("history.retrying")} ${retryProgress}%`
                        : t("history.retry")}
                    </button>
                    {retryingId === item.id && (
                      <button
                        type="button"
                        onClick={() => cancelRetry(item.id)}
                        className="vd-btn-danger text-[10px]"
                      >
                        {t("history.cancel_retry")}
                      </button>
                    )}
                  </>
                )}
                {item.text.trim() && (
                  <button
                    type="button"
                    className="vd-btn text-[10px]"
                    onClick={() => void copyHistoryText(item.id, item.text)}
                  >
                    {copyErrorId === item.id
                      ? t("history.copy_failed")
                      : copiedId === item.id
                        ? t("history.copied")
                        : t("history.copy")}
                  </button>
                )}
                <button
                  type="button"
                  className="vd-btn text-[10px]"
                  disabled={retryingId === item.id}
                  onClick={() => dismissRecovery(item)}
                >
                  {t("history.delete")}
                </button>
              </div>
            </div>
          ))}
        </div>
      )}
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h1 className="text-lg font-bold tracking-tight m-0">{t("history.title")}</h1>
        <div className="flex flex-wrap items-center gap-2">
          <input
            type="text"
            className="vd-input w-44"
            placeholder={t("history.search")}
            title={t("history.search_hint")}
            aria-label={t("history.search")}
            aria-describedby="history-search-hint"
            aria-busy={searchLoading}
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
          <span
            id="history-search-hint"
            style={{
              position: "absolute",
              width: 1,
              height: 1,
              overflow: "hidden",
              clip: "rect(0 0 0 0)",
              whiteSpace: "nowrap",
            }}
          >
            {t("history.search_hint")}
          </span>
          <button
            type="button"
            onClick={() => setOnlyFav((v) => !v)}
            aria-pressed={onlyFav}
            className="vd-btn"
            style={onlyFav ? { borderColor: "var(--vd-accent)", color: "var(--vd-accent-text)" } : undefined}
          >
            <Star size={12} fill={onlyFav ? "currentColor" : "none"} />
            <span>{t("history.only_favorites")}</span>
          </button>
          <select
            className="vd-input"
            aria-label={t("history.export")}
            value={exportFormat}
            onChange={(e) => setExportFormat(e.target.value)}
          >
            <option value="md">Markdown</option>
            <option value="json">JSON</option>
            <option value="txt">TXT</option>
          </select>
          <button type="button" className="vd-btn" onClick={() => void exportHistory()}>
            {t("history.export")}
          </button>
          {exportStatus && (
            <span className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
              {exportStatus}
            </span>
          )}
          <select
            className="vd-input"
            aria-label={t("history.limit")}
            disabled={historyPrefs === null}
            value={limitValue}
            onChange={(e) => saveHistoryPrefs({ history_limit: Number(e.target.value) })}
          >
            {[500, 1000, 2000, 5000, 10000].map((n) => (
              <option key={n} value={n}>
                {n}
              </option>
            ))}
            <option value={0}>{t("history.unlimited")}</option>
          </select>
          <select
            className="vd-input"
            aria-label={t("history.retention")}
            disabled={historyPrefs === null}
            value={historyPrefs?.retention_days ?? ""}
            onChange={(e) =>
              saveHistoryPrefs({ retention_days: e.target.value ? Number(e.target.value) : null })
            }
          >
            <option value="">{t("history.retention")}: {t("history.unlimited")}</option>
            {[7, 30, 90, 180].map((n) => (
              <option key={n} value={n}>
                {n} {t("history.days")}
              </option>
            ))}
          </select>
          <div className="flex items-center gap-1.5 text-[11px]" style={{ color: "var(--vd-muted)" }}>
            <Switch
              checked={historyPrefs?.save_dictation_audio ?? true}
              disabled={historyPrefs === null}
              onToggle={() =>
                saveHistoryPrefs({
                  save_dictation_audio: !(historyPrefs?.save_dictation_audio ?? true),
                })
              }
              label={t("history.save_audio")}
            />
            <span>{t("history.save_audio")}</span>
          </div>
          <div className="flex items-center gap-1.5 text-[11px]" style={{ color: "var(--vd-muted)" }}>
            <Switch
              checked={historyPrefs?.save_history ?? true}
              disabled={historyPrefs === null}
              onToggle={() =>
                saveHistoryPrefs({
                  save_history: !(historyPrefs?.save_history ?? true),
                })
              }
              label={t("history.save_history")}
            />
            <span title={t("history.save_history_hint")}>{t("history.save_history")}</span>
          </div>
          <select
            className="vd-input"
            aria-label={t("history.audio_limit")}
            title={t("history.audio_storage_hint")}
            disabled={historyPrefs === null}
            value={historyPrefs?.audio_storage_limit_mb ?? 0}
            onChange={(e) =>
              saveHistoryPrefs({ audio_storage_limit_mb: Number(e.target.value) })
            }
          >
            {[128, 256, 512, 1024, 2048].map((n) => (
              <option key={n} value={n}>
                {t("history.audio_limit_mb", { mb: n })}
              </option>
            ))}
            <option value={0}>{t("history.audio_unlimited")}</option>
          </select>
          <span className="text-[11px] basis-full" style={{ color: "var(--vd-muted)" }}>
            {t("history.limit_hint", { size: formatBytes(estimatedBytes) })}
            {" · "}
            {t("history.audio_storage_hint")}
          </span>
          {historyStats && historyStats.entries > 0 && (
            <span className="text-[11px] basis-full" style={{ color: "var(--vd-muted)" }}>
              {t("history.stats_summary", {
                words: historyStats.words,
                wpm: historyStats.wpm ?? 0,
                days: historyStats.active_days ?? 0,
                streak: historyStats.streak_days ?? 0,
              })}
            </span>
          )}
        </div>
      </div>

      {searchError && filtered.length > 0 && (
        <div
          role="alert"
          className="text-[11px] px-3 py-2 rounded-lg"
          style={{ background: "var(--vd-danger-soft)", color: "var(--vd-danger)" }}
        >
          {t("history.search_failed", { error: searchError })}
        </div>
      )}

      {filtered.length === 0 ? (
        <div className="vd-card p-10 text-center flex-1 flex flex-col items-center justify-center gap-2">
          <HistoryIcon size={36} strokeWidth={1.5} style={{ color: "var(--vd-muted)", opacity: 0.5 }} />
          <div className="text-sm font-semibold">
            {search.trim() || onlyFav ? t("flyout.search_empty") : t("history.empty")}
          </div>
          {!(search.trim() || onlyFav) && (
            <div className="text-xs" style={{ color: "var(--vd-muted)" }}>
              {t("history.emptyHint", { hotkey: hotkey?.transcribe ?? "Ctrl+Space" })}
            </div>
          )}
          {searchError && (
            <div role="alert" className="text-xs" style={{ color: "var(--vd-danger)" }}>
              {t("history.search_failed", { error: searchError })}
            </div>
          )}
          {(search.trim() || onlyFav) && (
            <button
              type="button"
              className="vd-btn"
              onClick={() => {
                setSearch("");
                setOnlyFav(false);
              }}
            >
              {t("history.clear_filters")}
            </button>
          )}
        </div>
      ) : (
        <div className="grid grid-cols-12 gap-3 flex-1 min-h-[420px]">
          <div
            className="col-span-5 vd-card overflow-y-auto divide-y"
            style={{ borderColor: "var(--vd-border)" }}
          >
            {filtered.map((entry) => {
              const active = activeEntry?.id === entry.id;
              return (
                <button
                  key={entry.id}
                  type="button"
                  onClick={() => setSelectedId(entry.id)}
                  aria-current={active ? "true" : undefined}
                  className="w-full text-left p-3 cursor-pointer bg-transparent border-0 border-l-2 transition"
                  style={{
                    borderLeftColor: active ? "var(--vd-accent)" : "transparent",
                    background: active ? "var(--vd-accent-soft)" : "transparent",
                    borderBottom: "1px solid var(--vd-border)",
                  }}
                >
                  <div
                    className="flex items-center justify-between text-[11px]"
                    style={{ color: "var(--vd-muted)" }}
                  >
                    <span className="mono">
                      {new Date(Number(entry.created_at) * 1000).toLocaleTimeString([], {
                        hour: "2-digit",
                        minute: "2-digit",
                      })}{" "}
                      · {(entry.duration_ms / 1000).toFixed(1)}s
                    </span>
                    <span style={{ color: entry.favorite ? "var(--vd-transcribing)" : "var(--vd-muted)" }}>
                      {entry.favorite ? "★" : "☆"}
                    </span>
                  </div>
                  <div className="text-xs font-medium mt-1 line-clamp-2" style={{ color: "var(--vd-text)" }}>
                    {entry.text || "—"}
                  </div>
                </button>
              );
            })}
            {!search.trim() && historyHasMore && (
              <div className="p-2">
                <button
                  type="button"
                  className="vd-btn w-full text-xs"
                  disabled={historyLoadingMore}
                  onClick={() => loadMoreHistory()}
                >
                  {historyLoadingMore ? t("history.loading_more") : t("history.load_more")}
                </button>
              </div>
            )}
          </div>

          <div className="col-span-7 vd-card p-4 flex flex-col justify-between gap-3">
            {activeEntry ? (
              <>
                <div className="space-y-3 overflow-y-auto">
                  {retryingId && retryingId !== activeEntry.id && (
                    <div
                      role="status"
                      className="flex flex-wrap items-center justify-between gap-2 text-[11px] px-3 py-2 rounded-lg"
                      style={{ background: "var(--vd-accent-soft)", color: "var(--vd-muted)" }}
                    >
                      <span>{t("history.other_busy")}</span>
                      <button
                        type="button"
                        className="vd-btn-danger text-[10px]"
                        onClick={() => cancelRetry(retryingId)}
                      >
                        {t("history.cancel_retry")}
                      </button>
                    </div>
                  )}
                  <div
                    className="flex items-center justify-between gap-2 pb-2.5 border-b"
                    style={{ borderColor: "var(--vd-border)" }}
                  >
                    <div className="text-xs" style={{ color: "var(--vd-muted)" }}>
                      {new Date(Number(activeEntry.created_at) * 1000).toLocaleString()} ·{" "}
                      {activeEntry.source === "system"
                        ? t("overview.system")
                        : activeEntry.source === "file"
                          ? "File"
                          : activeEntry.source === "meeting"
                            ? t("nav.meeting")
                            : activeEntry.source === "api"
                              ? "API"
                              : activeEntry.source === "import"
                                ? t("import_hub.history")
                                : t("overview.mic")}{" "}
                      · <span className="mono">{activeEntry.model}</span>
                      {activeEntry.original_filename
                        ? ` · ${activeEntry.original_filename}`
                        : ""}
                      {activeEntry.status === "cancelled"
                        ? ` · ${t("overview.file_status_cancelled")}`
                        : ""}
                      {activeEntry.status === "failed"
                        ? ` · ${t("overview.file_status_failed")}`
                        : ""}
                      {activeEntry.error_code
                        ? ` · ${activeEntry.error_code}`
                        : ""}
                      {activeEntry.status === "cancelled" &&
                      (activeEntry.cancel_reason || activeEntry.cancel_mode)
                        ? ` · ${[activeEntry.cancel_reason, activeEntry.cancel_mode]
                            .filter(Boolean)
                            .join("/")}`
                        : ""}
                      {activeEntry.cleanup_skipped
                        ? ` · ${t("history.cleanup_skipped")}`
                        : ""}
                      {activeEntry.cleanup_skip_warning
                        ? ` · ${t("history.cleanup_warning")}`
                        : ""}
                      {activeEntry.warnings?.length
                        ? ` · ${activeEntry.warnings.join(" · ")}`
                        : ""}
                      {activeEntry.stop_reason
                        ? ` · ${activeEntry.stop_reason}`
                        : ""}
                    </div>
                    <div className="flex items-center gap-1 shrink-0">
                      {activeEntry.delivery === "panel" ? (
                        <button
                          type="button"
                          onClick={() => invoke("result_panel_open", { id: activeEntry.id }).catch(() => {})}
                          className="vd-btn px-2 py-1"
                          title={t("assistant.open_panel")}
                          aria-label={t("assistant.open_panel")}
                        >
                          <PanelTop size={13} />
                        </button>
                      ) : null}
                      <button
                        type="button"
                        onClick={() => (editingId === activeEntry.id ? cancelEdit() : startEdit(activeEntry))}
                        className="vd-btn px-2 py-1"
                        title={t("history.edit")}
                        aria-label={t("history.edit")}
                      >
                        <Pencil size={13} />
                      </button>
                      <button
                        type="button"
                        onClick={() => toggleFav(activeEntry)}
                        className="vd-btn px-2 py-1"
                        style={activeEntry.favorite ? { color: "var(--vd-transcribing)" } : undefined}
                        title={t("history.favorite")}
                      >
                        <Star size={13} fill={activeEntry.favorite ? "currentColor" : "none"} />
                      </button>
                    </div>
                  </div>

                  <div className="flex flex-wrap items-center gap-1.5">
                    {(activeEntry.tags ?? []).map((tag) => (
                      <span
                        key={tag}
                        className="inline-flex items-center gap-1 text-[11px] px-2 py-0.5 rounded-full"
                        style={{ background: "var(--vd-pill-bg)", color: "var(--vd-text)" }}
                      >
                        {tag}
                        <button
                          type="button"
                          onClick={() => removeTag(tag)}
                          className="bg-transparent border-0 p-0 cursor-pointer"
                          style={{ color: "var(--vd-muted)" }}
                          aria-label={t("history.tag_remove")}
                        >
                          ×
                        </button>
                      </span>
                    ))}
                    <input
                      className="vd-input w-28"
                      placeholder={t("history.tag_add")}
                      value={tagInput}
                      onChange={(e) => setTagInput(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") addTag();
                      }}
                    />
                    <button type="button" className="vd-btn" onClick={addTag}>
                      +
                    </button>
                  </div>

                  {processingItems.length > 0 && (
                    <div className="vd-subcard p-2.5 text-[11px] space-y-1">
                      <div
                        className="text-[10px] font-bold uppercase tracking-wider"
                        style={{ color: "var(--vd-muted)" }}
                      >
                        {t("history.processing")}
                      </div>
                      <div className="grid grid-cols-2 gap-x-3 gap-y-1">
                        {processingItems.map(([label, value]) => (
                          <div key={label} className="flex justify-between gap-2 min-w-0">
                            <span style={{ color: "var(--vd-muted)" }}>{label}</span>
                            <span className="truncate text-right" title={value}>
                              {value}
                            </span>
                          </div>
                        ))}
                      </div>
                    </div>
                  )}

                  <div className="vd-subcard p-2.5 flex items-center gap-3">
                    <button
                      type="button"
                      onClick={() => void togglePlay(activeEntry)}
                      disabled={!activeEntry.audio_file}
                      className="vd-btn-cta w-7 h-7 p-0 rounded-full shrink-0"
                      style={{ opacity: activeEntry.audio_file ? 1 : 0.4 }}
                      aria-label={playing ? t("history.pause") : t("history.play")}
                    >
                      {playing ? <Pause size={12} /> : <Play size={12} />}
                    </button>
                    <div
                      role="slider"
                      tabIndex={0}
                      aria-label={t("history.seek")}
                      aria-valuenow={Math.round(curTime)}
                      aria-valuemin={0}
                      aria-valuemax={Math.round(durTime || activeEntry.duration_ms / 1000)}
                      onClick={(e) => {
                        const r = e.currentTarget.getBoundingClientRect();
                        seekAudio((e.clientX - r.left) / r.width);
                      }}
                      onKeyDown={(e) => {
                        const total = durTime || activeEntry.duration_ms / 1000;
                        if (!total) return;
                        const step = e.shiftKey ? 10 : 2;
                        let next = curTime;
                        if (e.key === "ArrowLeft" || e.key === "ArrowDown") {
                          next = Math.max(0, curTime - step);
                        } else if (e.key === "ArrowRight" || e.key === "ArrowUp") {
                          next = Math.min(total, curTime + step);
                        } else if (e.key === "Home") {
                          next = 0;
                        } else if (e.key === "End") {
                          next = total;
                        } else {
                          return;
                        }
                        e.preventDefault();
                        seekAudio(next / total);
                      }}
                      className="flex-1 h-2 rounded-full overflow-hidden cursor-pointer"
                      style={{ background: "var(--vd-border-strong)" }}
                    >
                      <div
                        className="h-full transition-all"
                        style={{
                          width: `${
                            durTime > 0 ? Math.min(100, (curTime / durTime) * 100) : 0
                          }%`,
                          background: "var(--vd-accent)",
                        }}
                      />
                    </div>
                    <span className="mono text-[11px]" style={{ color: "var(--vd-muted)" }}>
                      {formatTimeSec(curTime)} / {formatTimeSec(durTime || activeEntry.duration_ms / 1000)}
                    </span>
                  </div>

                  {!activeEntry.audio_file && (
                    <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                      {t("history.audio_removed")}
                    </div>
                  )}
                  {audioError && (
                    <div className="text-[11px]" style={{ color: "var(--vd-danger)" }}>
                      {audioError}
                    </div>
                  )}

                  {editingId === activeEntry.id ? (
                    <div className="space-y-2">
                      <textarea
                        className="vd-input w-full min-h-[140px] text-[13px] leading-relaxed"
                        value={editText}
                        onChange={(e) => setEditText(e.target.value)}
                        disabled={editBusy}
                        aria-label={t("history.edit")}
                      />
                      <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                        {t("history.edit_hint")}
                      </div>
                      <div className="flex flex-wrap items-center gap-2">
                        <button
                          type="button"
                          className="vd-btn-cta"
                          disabled={editBusy || !editText.trim()}
                          onClick={() => saveEdit(false)}
                        >
                          {t("history.save")}
                        </button>
                        <button
                          type="button"
                          className="vd-btn"
                          disabled={editBusy || !editText.trim()}
                          onClick={() => saveEdit(true)}
                        >
                          {t("history.save_remember")}
                        </button>
                        <button
                          type="button"
                          className="vd-btn"
                          disabled={editBusy}
                          onClick={cancelEdit}
                        >
                          {t("history.cancel")}
                        </button>
                      </div>
                    </div>
                  ) : activeEntry.translation ? (
                    <BilingualText
                      source={activeEntry.text || "—"}
                      translation={activeEntry.translation}
                    />
                  ) : activeEntry.segments && activeEntry.segments.length > 0 ? (
                    <div className="space-y-1.5">
                      {activeEntry.segments.map((segment, index) => (
                        <button
                          key={`${segment.start_ms}-${index}`}
                          type="button"
                          onClick={() =>
                            void playClip(activeEntry, segment.start_ms, segment.end_ms, {
                              segmentIndex: index,
                            })
                          }
                          className="flex w-full gap-2 rounded px-1 -mx-1 text-left text-[13.5px] leading-relaxed"
                          style={{
                            background:
                              activeClip?.segmentIndex === index
                                ? "var(--vd-accent-soft, rgba(128, 128, 128, 0.18))"
                                : undefined,
                          }}
                          title={t("history.play")}
                        >
                          <span
                            className="mono text-[10.5px] shrink-0 pt-0.5"
                            style={{ color: "var(--vd-muted)" }}
                          >
                            {formatTimeSec(segment.start_ms / 1000)}
                          </span>
                          <span
                            className="shrink-0 font-semibold"
                            style={{ color: "var(--vd-accent-text)" }}
                          >
                            {speakerLabel(segment.speaker)}
                          </span>
                          <span className="whitespace-pre-wrap">{segment.text}</span>
                        </button>
                      ))}
                    </div>
                  ) : activeEntry.words &&
                    activeEntry.words.length > 0 &&
                    activeEntry.text.trim().split(/\s+/).length ===
                      activeEntry.words.length ? (
                    <div className="flex flex-wrap gap-x-1 gap-y-0.5 text-[13.5px] leading-relaxed">
                      {activeEntry.words.map((word, index) => (
                        <button
                          key={`${word.start_ms}-${index}`}
                          type="button"
                          onClick={() =>
                            void playClip(activeEntry, word.start_ms, word.end_ms, { wordIndex: index })
                          }
                          className="rounded px-0.5 text-left"
                          style={{
                            color: "var(--vd-text, inherit)",
                            background:
                              activeClip?.wordIndex === index
                                ? "var(--vd-accent-soft, rgba(128, 128, 128, 0.28))"
                                : undefined,
                          }}
                          title={formatTimeSec(word.start_ms / 1000)}
                        >
                          {word.text}
                        </button>
                      ))}
                    </div>
                  ) : (
                    <div className="text-[13.5px] leading-relaxed whitespace-pre-wrap">
                      {activeEntry.text || "—"}
                    </div>
                  )}
                  {editError && (
                    <div role="alert" className="text-[11px]" style={{ color: "var(--vd-danger)" }}>
                      {editError}
                    </div>
                  )}
                  {editStatus && (
                    <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                      {editStatus}
                    </div>
                  )}
                  {segmentExportStatus && (
                    <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                      {segmentExportStatus}
                    </div>
                  )}

                  {variants.length > 1 && activeVariant && compareVariant && variantDiff && (
                    <div className="vd-subcard p-3 space-y-2">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <span
                          className="text-[11px] font-semibold uppercase tracking-wider"
                          style={{ color: "var(--vd-muted)" }}
                        >
                          {t("history.variants")}
                        </span>
                        <label
                          className="flex items-center gap-1.5 text-[11px]"
                          style={{ color: "var(--vd-muted)" }}
                        >
                          <span>{t("history.compare_with")}</span>
                          <select
                            className="vd-input text-[11px]"
                            value={compareVariant.id}
                            onChange={(e) => setCompareVariantId(e.target.value)}
                          >
                            {variants
                              .filter((variant) => variant.id !== activeVariant.id)
                              .map((variant) => (
                                <option key={variant.id} value={variant.id}>
                                  {variant.model}
                                </option>
                              ))}
                          </select>
                        </label>
                      </div>
                      <div className="flex flex-wrap gap-1.5">
                        {variants.map((variant) => (
                          <button
                            key={variant.id}
                            type="button"
                            className="vd-btn text-[10px]"
                            aria-pressed={variant.is_active}
                            disabled={
                              retryingId !== null || variantSwitchingId !== null || variant.is_active
                            }
                            onClick={() => switchVariant(activeEntry, variant.id)}
                            style={
                              variant.is_active
                                ? {
                                    borderColor: "var(--vd-accent)",
                                    color: "var(--vd-accent-text)",
                                  }
                                : undefined
                            }
                          >
                            {variant.model}
                            {variant.is_active ? ` · ${t("history.active_variant")}` : ""}
                            {variant.infer_ms != null ? ` · ${variant.infer_ms} ms` : ""}
                            {Number(variant.created_at) > 0
                              ? ` · ${new Date(Number(variant.created_at) * 1000).toLocaleTimeString([], {
                                  hour: "2-digit",
                                  minute: "2-digit",
                                })}`
                              : ""}
                          </button>
                        ))}
                      </div>
                      <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                        {t("history.diff_summary", {
                          changes: variantDiff.changes,
                          left: variantDiff.wordsLeft,
                          right: variantDiff.wordsRight,
                        })}
                      </div>
                      <div className="grid grid-cols-1 md:grid-cols-2 gap-2">
                        <TranscriptDiffColumn
                          label={t("history.active_label")}
                          model={activeVariant.model}
                          tokens={variantDiff.left}
                          tone="left"
                        />
                        <TranscriptDiffColumn
                          label={t("history.variant_label")}
                          model={compareVariant.model}
                          tokens={variantDiff.right}
                          tone="right"
                        />
                      </div>
                    </div>
                  )}

                  <div className="pt-3 border-t space-y-2" style={{ borderColor: "var(--vd-border)" }}>
                    <div className="flex flex-wrap gap-1.5">
                      {[
                        ["letter", t("assistant.letter")],
                        ["short", t("assistant.short")],
                        ["summary", t("assistant.summary")],
                        ["fix", t("assistant.fix")],
                        ["translate", t("assistant.translate", { lang: (output?.translate_to ?? "en").toUpperCase() })],
                      ].map(([action, label]) => (
                        <button
                          key={action}
                          type="button"
                          className="vd-btn"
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
                    {assistantResults.length > 0 && assistantForId === activeEntry.id && (
                      <div className="vd-subcard p-3 space-y-2">
                        <div className="text-xs whitespace-pre-wrap">{assistantResults[assistantIndex]}</div>
                        <div className="flex flex-wrap items-center gap-2">
                          {assistantResults.length > 1 && (
                            <>
                              <button
                                type="button"
                                className="vd-btn"
                                onClick={() => setAssistantIndex((i) => Math.max(0, i - 1))}
                                disabled={assistantIndex === 0}
                              >
                                ‹
                              </button>
                              <span className="mono text-[11px]" style={{ color: "var(--vd-muted)" }}>
                                {assistantIndex + 1}/{assistantResults.length}
                              </span>
                              <button
                                type="button"
                                className="vd-btn"
                                onClick={() => setAssistantIndex((i) => Math.min(assistantResults.length - 1, i + 1))}
                                disabled={assistantIndex === assistantResults.length - 1}
                              >
                                ›
                              </button>
                            </>
                          )}
                          <button
                            type="button"
                            className="vd-btn"
                            disabled={assistantBusy !== null}
                            onClick={() => runAssistant(assistantAction, assistantResults.length)}
                          >
                            {t("assistant.more")}
                          </button>
                          <button
                            type="button"
                            className="vd-btn"
                            onClick={() => {
                              void writeClipboardText(assistantResults[assistantIndex]).then((ok) => {
                                setAssistantError(ok ? "" : t("history.copy_failed"));
                              });
                            }}
                          >
                            {t("assistant.copy")}
                          </button>
                          {!confirmReplace ? (
                            <button type="button" className="vd-btn" onClick={() => setConfirmReplace(true)}>
                              {t("assistant.replace")}
                            </button>
                          ) : (
                            <>
                              <span className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                                {t("assistant.confirm")}
                              </span>
                              <button type="button" className="vd-btn-cta" onClick={replaceWithAssistant}>
                                {t("assistant.yes")}
                              </button>
                              <button type="button" className="vd-btn" onClick={() => setConfirmReplace(false)}>
                                {t("assistant.no")}
                              </button>
                            </>
                          )}
                        </div>
                      </div>
                    )}
                    {activeEntry.original_text && (
                      <div className="space-y-1.5">
                        <div className="flex items-center justify-between gap-2">
                          <span className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                            {t("assistant.original")}
                          </span>
                          <button type="button" className="vd-btn" onClick={restoreOriginal}>
                            {t("assistant.restore")}
                          </button>
                        </div>
                        <div className="vd-subcard p-3 text-xs whitespace-pre-wrap" style={{ color: "var(--vd-muted)" }}>
                          {activeEntry.original_text}
                        </div>
                      </div>
                    )}
                  </div>
                </div>

                <div
                  className="flex flex-wrap items-center justify-between gap-2 pt-3 border-t"
                  style={{ borderColor: "var(--vd-border)" }}
                >
                  <button
                    type="button"
                    disabled={retryingId !== null || variantSwitchingId !== null}
                    onClick={() => deleteEntry(activeEntry)}
                    className="vd-btn-danger inline-flex items-center gap-1.5"
                  >
                    <Trash2 size={12} />
                    <span>{t("history.delete")}</span>
                  </button>
                  <div className="flex flex-wrap gap-2 min-w-0">
                    {!activeEntry.audio_file && (
                      <span className="text-[11px] self-center" style={{ color: "var(--vd-muted)" }}>
                        {t("history.audio_removed")}
                      </span>
                    )}
                    <select
                      className="vd-input text-[11px] w-36 max-w-full"
                      disabled={!activeEntry.audio_file}
                      value={rtModel}
                      onChange={(e) => setRtModel(e.target.value)}
                      title={t("history.retry_model_hint")}
                    >
                      <option value="">{t("history.retry_current")}</option>
                      {models
                        .filter((m) => m.installed && m.family !== "voxlingua")
                        .map((m) => (
                          <option key={m.id} value={m.id}>
                            {m.name}
                          </option>
                        ))}
                    </select>
                    <button
                      type="button"
                      disabled={
                        retryingId !== null || variantSwitchingId !== null || !activeEntry.audio_file
                      }
                      onClick={() => retryEntry(activeEntry)}
                      className="vd-btn"
                    >
                      <RotateCcw size={12} />
                      <span>
                        {retryingId === activeEntry.id && !retryingVariant
                          ? `${t("history.retrying")} ${retryProgress}%`
                          : t("history.retry")}
                      </span>
                    </button>
                    <button
                      type="button"
                      disabled={
                        retryingId !== null || variantSwitchingId !== null || !activeEntry.audio_file
                      }
                      onClick={() => addVariant(activeEntry)}
                      className="vd-btn"
                    >
                      <Plus size={12} />
                      <span>
                        {retryingId === activeEntry.id && retryingVariant
                          ? `${t("history.adding_variant")} ${retryProgress}%`
                          : t("history.add_variant")}
                      </span>
                    </button>
                    {retryingId === activeEntry.id && (
                      <button
                        type="button"
                        onClick={() => cancelRetry(activeEntry.id)}
                        className="vd-btn-danger"
                      >
                        {t("history.cancel_retry")}
                      </button>
                    )}
                    <button
                      type="button"
                      onClick={() => void copyHistoryText(activeEntry.id, activeEntry.text)}
                      className="vd-btn-cta"
                    >
                      {copiedId === activeEntry.id ? <Check size={12} /> : <Copy size={12} />}
                      <span>
                        {copyErrorId === activeEntry.id
                          ? t("history.copy_failed")
                          : copiedId === activeEntry.id
                            ? t("history.copied")
                            : t("history.copy")}
                      </span>
                    </button>
                    {(activeEntry.segments && activeEntry.segments.length > 0
                      ? (["md", "srt", "vtt"] as const)
                      : activeEntry.words && activeEntry.words.length > 0
                        ? (["srt", "vtt"] as const)
                        : []
                    ).map((format) => (
                      <button
                        key={format}
                        type="button"
                        className="vd-btn"
                        onClick={() => void exportSegments(format)}
                      >
                        {format.toUpperCase()}
                      </button>
                    ))}
                    {((activeEntry.raw_text ?? activeEntry.original_text) ?? "").trim() !==
                      "" && (
                      <button
                        type="button"
                        onClick={() =>
                          invoke("restore_raw_transcript", { id: activeEntry.id }).catch((e) =>
                            setEditError(String(e)),
                          )
                        }
                        className="vd-btn"
                      >
                        <RotateCcw size={12} />
                        <span>{t("history.restore_raw")}</span>
                      </button>
                    )}
                  </div>
                </div>
              </>
            ) : (
              <div className="text-xs m-auto" style={{ color: "var(--vd-muted)" }}>
                {t("history.select_hint")}
              </div>
            )}
          </div>
        </div>
      )}
    </div>
  );
}

export function ModelsTab({ deck }: { deck: DeckState }) {
  const { t, i18n, models, refreshModels, output } = deck;
  const translateWanted = !!output?.translate_to_english;
  const streamingWanted = !!output?.streaming_dictation;
  const activeModel = models.find((m) => m.active);
  const activeModelStreaming = !!activeModel?.capabilities.streaming;
  const [busy, setBusy] = useState<string | null>(null);
  const [modelError, setModelError] = useState("");
  const [showAdd, setShowAdd] = useState(false);
  const [name, setName] = useState("");
  const [url, setUrl] = useState("");
  const [languages, setLanguages] = useState("ru");
  const [sha, setSha] = useState("");
  const [adding, setAdding] = useState(false);
  const [addError, setAddError] = useState("");
  const [query, setQuery] = useState("");
  const [modelLanguage, setModelLanguage] = useState(modelLanguageFromStorage);

  useEffect(() => {
    invoke<string | null>("get_model_language")
      .then((saved) => {
        if (saved != null) {
          setModelLanguage(saved);
          localStorage.setItem("voicedeck.modelLanguage", saved);
        }
      })
      .catch(() => {});
  }, []);

  const changeModelLanguage = (next: string) => {
    setModelLanguage(next);
    localStorage.setItem("voicedeck.modelLanguage", next);
    invoke("set_model_language", { language: next }).catch(() => {});
  };

  const act = (id: string, cmd: string) => {
    setBusy(id);
    setModelError("");
    invoke(cmd, { id })
      .then(refreshModels)
      .catch((e) => setModelError(String(e)))
      .finally(() => setBusy(null));
  };

  useEffect(() => {
    const un = listen<{ id: string; msg?: string }>("model-download-error", (e) => {
      setModelError(e.payload.msg || t("models.loadFailed"));
    });
    return () => {
      un.then((f) => f());
    };
  }, [t]);

  const addModel = () => {
    setAdding(true);
    setAddError("");
    invoke("add_custom_model", {
      name: name.trim(),
      url: url.trim(),
      languages: languages
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean),
      sha256: sha.trim() || null,
    })
      .then(() => {
        setShowAdd(false);
        setName("");
        setUrl("");
        setLanguages("ru");
        setSha("");
        refreshModels();
      })
      .catch((e) => setAddError(String(e)))
      .finally(() => setAdding(false));
  };

  const removeCustom = (id: string) => {
    if (!window.confirm(t("models.removeConfirm"))) return;
    act(id, "remove_custom_model");
  };

  const languageOptions = useMemo(() => {
    const codes = new Set<string>();
    for (const m of models) {
      for (const lang of Object.keys(m.quality_score ?? {})) {
        if (lang) codes.add(lang);
      }
      for (const lang of m.languages) {
        if (lang && lang !== "multilingual" && lang.length <= 8) codes.add(lang);
      }
    }
    if (modelLanguage) codes.add(modelLanguage);
    const priority = ["ru", "en"].filter((lang) => codes.has(lang));
    return [...priority, ...[...codes].filter((lang) => !priority.includes(lang)).sort()];
  }, [models, modelLanguage]);

  const [machineInfo, setMachineInfo] = useState<MachineInfo | null>(null);
  useEffect(() => {
    invoke<MachineInfo>("machine_info").then(setMachineInfo).catch(() => {});
  }, []);

  const recommendedIds = useMemo(() => {
    if (!modelLanguage) return new Set<string>();
    const scored = scoreModelsForLanguage(
      models,
      modelLanguage,
      machineInfo?.total_ram_bytes ?? null,
      {
        translate: translateWanted || undefined,
        streaming: streamingWanted || undefined,
      },
    );
    if (scored.length === 0) return new Set<string>();
    const best = scored[0].score;
    return new Set(
      scored
        .filter((x) => x.score === best)
        .slice(0, 3)
        .map((x) => x.model.id),
    );
  }, [models, modelLanguage, translateWanted, streamingWanted, machineInfo]);

  const heavyIds = useMemo(() => {
    const ramBytes = machineInfo?.total_ram_bytes ?? null;
    if (!ramBytes) return new Set<string>();
    return new Set(models.filter((m) => m.size > ramBytes / 4).map((m) => m.id));
  }, [models, machineInfo]);

  const needle = query.trim().toLowerCase();
  const visible = useMemo(() => {
    const capable = streamingWanted
      ? models.filter((m) => m.capabilities.streaming)
      : models;
    const filtered = needle
      ? capable.filter((m) =>
          `${m.name} ${m.family} ${m.languages.join(" ")} ${Object.keys(m.quality_score ?? {}).join(" ")}`
            .toLowerCase()
            .includes(needle),
        )
      : capable;
    if (!modelLanguage) return filtered;
    return [...filtered].sort((a, b) => {
      const as = typeof a.quality_score?.[modelLanguage] === "number" ? (a.quality_score[modelLanguage] as number) : -1;
      const bs = typeof b.quality_score?.[modelLanguage] === "number" ? (b.quality_score[modelLanguage] as number) : -1;
      if (as !== bs) return bs - as;
      if (a.custom !== b.custom) return a.custom ? 1 : -1;
      return a.size - b.size;
    });
  }, [models, needle, modelLanguage, streamingWanted]);

  return (
    <div className="space-y-4">
      <div className="flex items-start justify-between gap-3">
        <div>
          <h1 className="text-lg font-bold tracking-tight m-0">{t("models.title")}</h1>
          <p className="text-xs m-0 mt-0.5" style={{ color: "var(--vd-muted)" }}>
            {t("models.sub")}
          </p>
          {translateWanted && (
            <p className="text-[11px] m-0 mt-1" style={{ color: "var(--vd-muted)" }}>
              {t("models.translate_hint")}
            </p>
          )}
          {streamingWanted && (
            <p className="text-[11px] m-0 mt-1" style={{ color: "var(--vd-muted)" }}>
              {t("models.live_hint")}
            </p>
          )}
          {streamingWanted && activeModel && !activeModelStreaming && (
            <p className="text-[11px] m-0 mt-1" style={{ color: "var(--vd-danger)" }}>
              {t("models.live_active_missing")}
            </p>
          )}
        </div>
        <button
          type="button"
          className="vd-btn-cta flex items-center gap-1.5 shrink-0"
          onClick={() => setShowAdd((v) => !v)}
        >
          {showAdd ? <X size={14} /> : <Plus size={14} />}
          {showAdd ? t("models.cancelAdd") : t("models.add")}
        </button>
      </div>

      {modelError && (
        <div
          className="text-xs px-3 py-2 rounded-lg"
          style={{ background: "var(--vd-danger-soft)", color: "var(--vd-danger)" }}
        >
          {modelError}
        </div>
      )}

      <div className="flex flex-wrap items-center gap-2">
        <span className="text-[11px] font-semibold" style={{ color: "var(--vd-muted)" }}>
          {t("models.myLanguage")}
        </span>
        <select
          className="vd-input"
          value={modelLanguage}
          onChange={(e) => changeModelLanguage(e.target.value)}
          aria-label={t("models.myLanguage")}
        >
          <option value="">{t("models.allLanguages")}</option>
          {languageOptions.map((lang) => (
            <option key={lang} value={lang}>
              {lang.toUpperCase()}
            </option>
          ))}
        </select>
        {modelLanguage && (
          <span className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
            {t("models.languageHint")}
          </span>
        )}
      </div>

      {showAdd && (
        <div className="vd-card p-4 space-y-3">
          <div>
            <div className="font-bold text-sm">{t("models.addTitle")}</div>
            <p className="text-[11.5px] m-0 mt-0.5" style={{ color: "var(--vd-muted)" }}>
              {t("models.addSub")}
            </p>
          </div>
          <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
            <label className="space-y-1">
              <span className="text-[11px] font-semibold" style={{ color: "var(--vd-muted)" }}>
                {t("models.name")}
              </span>
              <input
                className="vd-input w-full"
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder={t("models.namePlaceholder")}
                maxLength={80}
              />
            </label>
            <label className="space-y-1">
              <span className="text-[11px] font-semibold" style={{ color: "var(--vd-muted)" }}>
                {t("models.languages")}
              </span>
              <input
                className="vd-input w-full"
                value={languages}
                onChange={(e) => setLanguages(e.target.value)}
                placeholder="ru, en"
              />
            </label>
            <label className="space-y-1 md:col-span-2">
              <span className="text-[11px] font-semibold" style={{ color: "var(--vd-muted)" }}>
                {t("models.url")}
              </span>
              <input
                className="vd-input w-full"
                value={url}
                onChange={(e) => setUrl(e.target.value)}
                placeholder="https://huggingface.co/org/repo/resolve/main/model.gguf"
                spellCheck={false}
              />
            </label>
            <label className="space-y-1 md:col-span-2">
              <span className="text-[11px] font-semibold" style={{ color: "var(--vd-muted)" }}>
                {t("models.sha")}
              </span>
              <input
                className="vd-input w-full mono"
                value={sha}
                onChange={(e) => setSha(e.target.value)}
                placeholder={t("models.shaPlaceholder")}
                spellCheck={false}
              />
            </label>
          </div>
          <p className="text-[11px] m-0" style={{ color: "var(--vd-muted)" }}>
            {t("models.addHint")}
          </p>
          <p className="text-[11px] m-0" style={{ color: "var(--vd-danger)" }}>
            {t("models.customRisk")}
          </p>
          {addError && (
            <p className="text-[11.5px] m-0" style={{ color: "var(--vd-danger)" }}>
              {addError}
            </p>
          )}
          <div className="flex justify-end gap-2">
            <button type="button" className="vd-btn" onClick={() => setShowAdd(false)}>
              {t("models.cancelAdd")}
            </button>
            <button
              type="button"
              className="vd-btn-cta"
              disabled={adding || !name.trim() || !url.trim()}
              onClick={addModel}
            >
              {adding ? t("models.adding") : t("models.addAction")}
            </button>
          </div>
        </div>
      )}

      <div className="flex items-center gap-2">
        <input
          className="vd-input flex-1"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder={t("models.search")}
        />
        <span className="mono text-[11px]" style={{ color: "var(--vd-muted)" }}>
          {visible.length}/{models.length}
        </span>
      </div>

      <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
        {visible.map((m) => {
          const pct = m.downloading && m.size > 0 ? Math.min(100, Math.round((m.downloaded_bytes / m.size) * 100)) : 0;
          const werEntries = Object.entries(m.quality_wer_pct ?? {}).filter(([, v]) => v != null) as [
            string,
            number,
          ][];
          const bestWer = werEntries.length > 0 ? Math.min(...werEntries.map(([, v]) => v)) : 10;
          const scoreEntries = Object.entries(m.quality_score ?? {}).filter(([, v]) => v != null) as [
            string,
            number,
          ][];
          const bestScore = scoreEntries.length > 0 ? Math.max(...scoreEntries.map(([, v]) => v)) : null;
          const topScores = [...scoreEntries].sort((a, b) => b[1] - a[1]).slice(0, 3);
          const langScoreRaw = modelLanguage ? m.quality_score?.[modelLanguage] : null;
          const langScore = typeof langScoreRaw === "number" ? langScoreRaw : null;
          const langWerRaw = modelLanguage ? m.quality_wer_pct?.[modelLanguage] : null;
          const langWer = typeof langWerRaw === "number" ? langWerRaw : null;
          const recommended = recommendedIds.has(m.id);
          const qualityPct = bestScore != null ? bestScore * 10 : Math.max(20, Math.min(99, 100 - bestWer));
          const displayPct = modelLanguage ? (langScore != null ? langScore * 10 : 0) : qualityPct;
          const langLabel = m.languages.map((l) => l.toUpperCase()).join(" · ");
          const removeButton = m.custom ? (
            <button
              type="button"
              disabled={busy !== null}
              onClick={() => removeCustom(m.id)}
              className="vd-btn vd-btn-icon"
              title={t("models.remove")}
              aria-label={t("models.remove")}
            >
              <X size={14} />
            </button>
          ) : null;

          return (
            <div
              key={m.id}
              className={m.active ? "vd-card-hero p-4 flex flex-col gap-3 h-full" : "vd-card p-4 flex flex-col gap-3 h-full"}
              style={m.active ? { borderColor: "var(--vd-accent)", borderWidth: 1.5 } : undefined}
            >
              <div className="space-y-2 flex flex-1 flex-col">
                <div className="flex items-start justify-between gap-2">
                  <div className="font-bold text-sm leading-snug min-h-[2.4em]">
                    {m.name}
                    {m.custom && (
                      <span
                        className="ml-2 align-middle px-1.5 py-0.5 rounded text-[10px] font-semibold"
                        style={{ background: "var(--vd-accent-soft)", color: "var(--vd-accent-text)" }}
                      >
                        {t("models.custom")}
                      </span>
                    )}
                  </div>
                  {m.active ? (
                    <span
                      className="px-2 py-0.5 rounded-full text-[11px] font-semibold shrink-0"
                      style={{ background: "var(--vd-success-soft)", color: "var(--vd-success)" }}
                    >
                      ● {t("models.active")}
                    </span>
                  ) : m.installed ? (
                    <span
                      className="vd-subcard px-2 py-0.5 rounded-full text-[11px] shrink-0"
                      style={{ color: "var(--vd-muted)" }}
                    >
                      {t("models.installed")}
                    </span>
                  ) : (
                    <span
                      className="vd-subcard px-2 py-0.5 rounded-full text-[11px] shrink-0"
                      style={{ color: "var(--vd-muted)" }}
                    >
                      {t("models.notInstalled")}
                    </span>
                  )}
                </div>

                <div className="min-h-[22px] flex flex-wrap gap-1">
                {recommended && (
                  <span
                    className="inline-block px-2 py-0.5 rounded-full text-[10.5px] font-semibold"
                    style={{ background: "var(--vd-success-soft)", color: "var(--vd-success)" }}
                  >
                    ★ {t("models.recommendedFor", { lang: (modelLanguage || "").toUpperCase() })}
                    {langScore != null ? ` · ${langScore}/10` : ""}
                    {translateWanted ? ` · ${t("models.cap_translate")}` : ""}
                  </span>
                )}
                {heavyIds.has(m.id) && (
                  <span
                    className="inline-block px-2 py-0.5 rounded-full text-[10.5px] font-semibold"
                    style={{ background: "var(--vd-accent-soft)", color: "var(--vd-accent-text)" }}
                  >
                    {t("models.heavyRam")}
                  </span>
                )}
                {!modelLanguage && m.recommended_for.includes("ru") && m.family === "gigaam" && (
                  <span
                    className="inline-block px-2 py-0.5 rounded-full text-[10.5px] font-semibold"
                    style={{ background: "var(--vd-accent-soft)", color: "var(--vd-accent-text)" }}
                  >
                    {t("models.recommended_ru")}
                  </span>
                )}
                </div>

                <p className="text-[11.5px] m-0 leading-relaxed min-h-[3.4rem] line-clamp-3" style={{ color: "var(--vd-muted)" }}>
                  {m.custom
                    ? t("models.customDescription")
                    : localizeModelDescription("asr", m.id, m.description, i18n.language)}
                </p>

                {(m.capabilities.translate ||
                  m.capabilities.languageDetection ||
                  m.capabilities.streaming) && (
                  <div className="flex flex-wrap gap-1">
                    {m.capabilities.streaming && (
                      <span className="vd-subcard px-1.5 py-0.5 text-[10px]">
                        {t("models.cap_streaming")}
                      </span>
                    )}
                    {m.capabilities.translate && (
                      <span className="vd-subcard px-1.5 py-0.5 text-[10px]">
                        {t("models.cap_translate")}
                      </span>
                    )}
                    {m.capabilities.languageDetection && (
                      <span className="vd-subcard px-1.5 py-0.5 text-[10px]">
                        {t("models.cap_lid")}
                      </span>
                    )}
                  </div>
                )}

                <div className="space-y-1 pt-1 mt-auto">
                  <div className="flex justify-between text-[11px]">
                    <span style={{ color: "var(--vd-muted)" }}>
                      {m.custom
                        ? `${langLabel} · ${t("models.customQuality")}`
                        : modelLanguage
                          ? langScore != null
                            ? `${modelLanguage.toUpperCase()} ${langScore}/10${langWer != null ? ` · ~${langWer}% WER` : ""}`
                            : t("models.notRatedFor", { lang: modelLanguage.toUpperCase() })
                          : topScores.map(([lang, score]) => `${lang.toUpperCase()} ${score}/10`).join(" · ") ||
                            werEntries.slice(0, 3).map(([lang, wer]) => `${lang.toUpperCase()} ~${wer}%`).join(" · ") ||
                            t("models.quality")}
                    </span>
                    <span className="mono font-semibold">
                      {m.custom
                        ? t("models.custom")
                        : modelLanguage
                          ? langScore != null
                            ? `${langScore}/10`
                            : "—"
                          : bestScore != null
                            ? `${bestScore}/10`
                            : `${qualityPct}%`}
                    </span>
                  </div>
                  {!m.custom && (
                    <div
                      className="h-1.5 rounded-full overflow-hidden"
                      style={{ background: "var(--vd-border-strong)" }}
                    >
                      <div
                        className="h-full transition-all"
                        style={{
                          width: `${m.downloading ? pct : displayPct}%`,
                          background: m.downloading
                            ? "var(--vd-transcribing)"
                            : m.active || recommended
                              ? "var(--vd-success)"
                              : "var(--vd-accent)",
                        }}
                      />
                    </div>
                  )}
                </div>
              </div>

              <div
                className="flex flex-wrap items-center justify-between gap-2 pt-2 border-t"
                style={{ borderColor: "var(--vd-border)" }}
              >
                <span
                  className="mono text-[11px] whitespace-nowrap min-w-0 truncate"
                  style={{ color: "var(--vd-muted)" }}
                >
                  {m.custom ? t("models.custom") : m.parameters} ·{" "}
                  {m.size > 0 ? `${Math.round(m.size / 1048576)} MB` : t("models.sizeUnknown")}
                </span>
                <div className="vd-model-actions flex min-w-0 max-w-full flex-wrap items-center justify-end gap-1 ml-auto">
                  {m.downloading ? (
                    <span className="inline-flex items-center gap-1">
                      <button
                        type="button"
                        disabled={busy !== null}
                        onClick={() => act(m.id, "cancel_download")}
                        className="vd-btn"
                      >
                        {m.size > 0
                          ? `${pct}% · ${t("models.cancel")}`
                          : `${(m.downloaded_bytes / 1048576).toFixed(1)} MB · ${t("models.cancel")}`}
                      </button>
                      {removeButton}
                    </span>
                  ) : m.installed ? (
                    <>
                      {!m.active && m.family !== "voxlingua" && (
                        <button
                          type="button"
                          disabled={busy !== null}
                          onClick={() => act(m.id, "use_model")}
                          className="vd-btn-cta"
                        >
                          {busy === m.id ? t("models.loading") : t("models.load")}
                        </button>
                      )}
                      {(busy !== m.id || m.custom) && (
                        <span className="inline-flex items-center gap-1">
                          {busy !== m.id && (
                            <button
                              type="button"
                              disabled={busy !== null}
                              onClick={() => act(m.id, "delete_model")}
                              className="vd-btn-danger"
                            >
                              {t("models.delete")}
                            </button>
                          )}
                          {removeButton}
                        </span>
                      )}
                    </>
                  ) : (
                    <span className="inline-flex items-center gap-1">
                      <button
                        type="button"
                        disabled={busy !== null}
                        onClick={() => act(m.id, "download_model")}
                        className="vd-btn-cta"
                      >
                        {t("models.download")}
                      </button>
                      {removeButton}
                    </span>
                  )}
                </div>
              </div>
            </div>
          );
        })}
      </div>
      {visible.length === 0 && (
        <p className="text-xs m-0 text-center py-8" style={{ color: "var(--vd-muted)" }}>
          {t("models.empty")}
        </p>
      )}
    </div>
  );
}
