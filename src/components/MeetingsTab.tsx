import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { save } from "@tauri-apps/plugin-dialog";
import { Check, Copy, Download, Loader2, Mic, RotateCcw, Square, Users, Volume2 } from "lucide-react";
import { writeClipboardText } from "../lib/clipboard";
import type { HistoryEntry, TranscriptSegment } from "../types";
import type { useVoiceDeck } from "../hooks/useVoiceDeck";

type DeckState = ReturnType<typeof useVoiceDeck>;

interface MeetingStatus {
  state: "idle" | "awaiting_meeting_confirm" | "recording" | "processing";
  session: number;
  elapsed_ms: number;
  mic_level: number;
  system_level: number;
  error: string | null;
  history_id: string | null;
  trigger?: string | null;
  confirmed?: string | null;
  confirm_remaining_ms?: number | null;
}

interface MeetingFinishedPayload {
  ok: boolean;
  history_id?: string;
  error?: string;
  entry?: HistoryEntry;
}

const IDLE_STATUS: MeetingStatus = {
  state: "idle",
  session: 0,
  elapsed_ms: 0,
  mic_level: 0,
  system_level: 0,
  error: null,
  history_id: null,
  trigger: null,
  confirmed: null,
  confirm_remaining_ms: null,
};

function formatClock(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  return h > 0
    ? `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`
    : `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

function formatDuration(ms: number): string {
  if (!Number.isFinite(ms) || ms <= 0) return "0:00";
  const total = Math.floor(ms / 1000);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  return h > 0
    ? `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`
    : `${m}:${String(s).padStart(2, "0")}`;
}

function levelPercent(value: number): number {
  return Math.min(100, Math.max(0, Math.round(value * 900)));
}

export function MeetingsTab({ deck }: { deck: DeckState }) {
  const { t, refreshHistory } = deck;
  const [status, setStatus] = useState<MeetingStatus>(IDLE_STATUS);
  const [busy, setBusy] = useState<"start" | "stop" | "cancel" | null>(null);
  const [localError, setLocalError] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [updatedEntries, setUpdatedEntries] = useState<Record<string, HistoryEntry>>({});
  const [summaryBusyId, setSummaryBusyId] = useState<string | null>(null);
  const [retryingId, setRetryingId] = useState<string | null>(null);
  const [actionStatus, setActionStatus] = useState<{ id: string; text: string } | null>(null);
  const [copied, setCopied] = useState(false);
  const [confirmCancel, setConfirmCancel] = useState(false);
  const [meetings, setMeetings] = useState<HistoryEntry[]>([]);
  const [meetingsHasMore, setMeetingsHasMore] = useState(false);
  const [meetingsLoadingMore, setMeetingsLoadingMore] = useState(false);
  const [loadError, setLoadError] = useState("");
  const copyTimer = useRef<number | null>(null);
  const meetingsGeneration = useRef(0);

  const loadMeetings = useCallback(async (offset = 0) => {
    const generation = offset === 0 ? ++meetingsGeneration.current : meetingsGeneration.current;
    try {
      const rows = await invoke<HistoryEntry[]>("list_meeting_history", {
        limit: 100,
        offset,
      });
      if (generation !== meetingsGeneration.current) return;
      const list = Array.isArray(rows) ? rows : [];
      if (offset === 0) {
        setMeetings(list);
      } else {
        setMeetings((previous) => {
          const known = new Set(previous.map((entry) => entry.id));
          return [...previous, ...list.filter((entry) => !known.has(entry.id))];
        });
      }
      setMeetingsHasMore(list.length === 100);
      setLoadError("");
    } catch (error) {
      if (generation === meetingsGeneration.current) setLoadError(String(error));
    }
  }, []);

  useEffect(() => {
    void loadMeetings(0);
    const un = listen("history-updated", () => void loadMeetings(0));
    return () => {
      void un.then((off) => off());
    };
  }, [loadMeetings]);

  useEffect(() => {
    setActionStatus(null);
    setCopied(false);
  }, [selectedId]);

  useEffect(
    () => () => {
      if (copyTimer.current !== null) window.clearTimeout(copyTimer.current);
    },
    [],
  );

  useEffect(() => {
    let disposed = false;
    let eventSeen = false;
    invoke<MeetingStatus>("meeting_status")
      .then((next) => {
        if (!disposed && !eventSeen) setStatus(next ?? IDLE_STATUS);
      })
      .catch(() => {});
    const unUpdated = listen<MeetingStatus>("meeting-updated", (event) => {
      if (disposed) return;
      eventSeen = true;
      setStatus(event.payload);
    });
    const unFinished = listen<MeetingFinishedPayload>("meeting-finished", (event) => {
      if (disposed) return;
      eventSeen = true;
      const payload = event.payload;
      setStatus((previous) => ({
        ...previous,
        state: "idle",
        error: payload.ok ? null : payload.error ?? "Meeting processing failed",
      }));
      setBusy(null);
      if (payload.entry) {
        const entry = payload.entry;
        setUpdatedEntries((previous) => ({ ...previous, [entry.id]: entry }));
      }
      if (payload.history_id) setSelectedId(payload.history_id);
      if (!payload.ok && payload.error) setLocalError(payload.error);
      refreshHistory();
      void loadMeetings(0);
    });
    return () => {
      disposed = true;
      void unUpdated.then((off) => off());
      void unFinished.then((off) => off());
    };
  }, [refreshHistory, loadMeetings]);

  useEffect(() => {
    if (status.state !== "recording") return;
    const id = window.setInterval(() => {
      invoke<MeetingStatus>("meeting_status")
        .then((next) => setStatus(next ?? IDLE_STATUS))
        .catch(() => {});
    }, 400);
    return () => window.clearInterval(id);
  }, [status.state]);

  const activeEntry = meetings.find((entry) => entry.id === selectedId) ?? meetings[0] ?? null;
  const cached = activeEntry ? updatedEntries[activeEntry.id] : undefined;
  const shown =
    activeEntry && cached && cached.text === activeEntry.text ? cached : activeEntry;
  const shownFailed = Boolean(
    shown && (shown.status === "failed" || (shown.tags ?? []).includes("failed")),
  );
  const shownHasTranscript = Boolean(
    shown && (shown.text?.trim() || (shown.segments?.length ?? 0) > 0),
  );

  const loadMoreMeetings = async () => {
    if (meetingsLoadingMore || !meetingsHasMore) return;
    setMeetingsLoadingMore(true);
    try {
      await loadMeetings(meetings.length);
    } finally {
      setMeetingsLoadingMore(false);
    }
  };

  const startMeeting = async () => {
    setBusy("start");
    setLocalError("");
    setActionStatus(null);
    setConfirmCancel(false);
    try {
      const next = await invoke<MeetingStatus>("meeting_start");
      setStatus(next ?? IDLE_STATUS);
    } catch (error) {
      setLocalError(String(error));
    } finally {
      setBusy(null);
    }
  };

  const stopMeeting = async () => {
    setBusy("stop");
    setLocalError("");
    try {
      const next = await invoke<MeetingStatus>("meeting_stop");
      setStatus(next ?? IDLE_STATUS);
    } catch (error) {
      setLocalError(String(error));
    } finally {
      setBusy(null);
    }
  };

  const cancelMeeting = async () => {
    setBusy("cancel");
    setLocalError("");
    try {
      const next = await invoke<MeetingStatus>("meeting_cancel");
      setStatus(next ?? IDLE_STATUS);
      setConfirmCancel(false);
    } catch (error) {
      setLocalError(String(error));
    } finally {
      setBusy(null);
    }
  };

  const speakerLabel = useCallback(
    (speaker: string) => (speaker === "you" ? t("meeting.you") : t("meeting.them")),
    [t],
  );

  const transcriptText = useMemo(() => {
    if (!shown) return "";
    if (shown.segments && shown.segments.length > 0) {
      return shown.segments
        .map(
          (segment) =>
            `[${formatClock(segment.start_ms)}] ${speakerLabel(segment.speaker)}: ${segment.text}`,
        )
        .join("\n");
    }
    return shown.text;
  }, [shown, speakerLabel]);

  const copyTranscript = async () => {
    if (!transcriptText) return;
    if (!(await writeClipboardText(transcriptText))) {
      setCopied(false);
      if (shown) setActionStatus({ id: shown.id, text: t("history.copy_failed") });
      return;
    }
    setCopied(true);
    if (copyTimer.current !== null) window.clearTimeout(copyTimer.current);
    copyTimer.current = window.setTimeout(() => setCopied(false), 1200);
  };

  const exportMeeting = async (format: "md" | "srt" | "vtt") => {
    if (!shown) return;
    const targetId = shown.id;
    setActionStatus(null);
    try {
      const path = await save({
        defaultPath: `meeting-${targetId}.${format}`,
        filters: [{ name: format.toUpperCase(), extensions: [format] }],
      });
      if (!path) return;
      await invoke("export_meeting", {
        id: targetId,
        format,
        path,
        youLabel: t("meeting.you"),
        themLabel: t("meeting.them"),
        voiceLabel: t("meeting.voice_base"),
      });
      setActionStatus({ id: targetId, text: t("meeting.exported", { path }) });
    } catch (error) {
      setActionStatus({ id: targetId, text: t("meeting.export_failed", { error: String(error) }) });
    }
  };

  const generateSummary = async () => {
    if (!shown || summaryBusyId !== null) return;
    const targetId = shown.id;
    setSummaryBusyId(targetId);
    setActionStatus(null);
    try {
      const entry = await invoke<HistoryEntry>("summarize_meeting", { id: targetId });
      setUpdatedEntries((previous) => ({ ...previous, [entry.id]: entry }));
      refreshHistory();
      setActionStatus({ id: targetId, text: t("meeting.summary_done") });
    } catch (error) {
      setActionStatus({
        id: targetId,
        text: t("meeting.summary_failed", { error: String(error) }),
      });
    } finally {
      setSummaryBusyId((current) => (current === targetId ? null : current));
    }
  };

  const retryMeeting = async () => {
    if (!shown || retryingId) return;
    const targetId = shown.id;
    setRetryingId(targetId);
    setLocalError("");
    setActionStatus(null);
    try {
      const entry = await invoke<HistoryEntry>("retranscribe_history", {
        id: targetId,
        model_id: null,
      });
      setUpdatedEntries((previous) => ({ ...previous, [entry.id]: entry }));
      refreshHistory();
      await loadMeetings(0);
    } catch (error) {
      setLocalError(String(error));
    } finally {
      setRetryingId(null);
    }
  };

  return (
    <div className="space-y-4">
      <div>
        <h1 className="text-lg font-bold tracking-tight m-0">{t("meeting.title")}</h1>
        <p className="vd-io-subtitle">{t("meeting.subtitle")}</p>
      </div>

      {localError && (
        <div
          role="alert"
          aria-live="assertive"
          className="px-3.5 py-2 rounded-lg text-xs"
          style={{ background: "var(--vd-danger-soft)", color: "var(--vd-danger)" }}
        >
          {t("meeting.error", { error: localError })}
        </div>
      )}

      {status.state === "awaiting_meeting_confirm" ? (
        <div
          className="vd-card p-4 space-y-2"
          style={{ borderLeftWidth: 3, borderLeftColor: "var(--vd-recording)" }}
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="space-y-1">
              <div className="font-bold text-sm">{t("meeting.confirm_title")}</div>
              <div className="text-xs" style={{ color: "var(--vd-muted)" }}>
                {t("meeting.confirm_countdown", {
                  seconds: Math.max(
                    1,
                    Math.ceil((status.confirm_remaining_ms ?? 0) / 1000),
                  ),
                })}
              </div>
            </div>
            <button
              type="button"
              className="vd-btn-danger"
              disabled={busy !== null}
              aria-busy={busy === "cancel"}
              onClick={() => void cancelMeeting()}
            >
              {busy === "cancel" && (
                <Loader2 size={12} className="animate-spin" aria-hidden="true" />
              )}
              <span>{t("meeting.cancel")}</span>
            </button>
          </div>
        </div>
      ) : status.state === "recording" ? (
        <div
          className="vd-card p-4 space-y-3"
          style={{ borderLeftWidth: 3, borderLeftColor: "var(--vd-recording)" }}
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <span
                aria-hidden="true"
                className="w-2 h-2 rounded-full vd-pulse"
                style={{ background: "var(--vd-recording)" }}
              />
              <span role="status" aria-live="polite" className="font-bold text-sm">
                {t("meeting.recording")}
              </span>
              <span
                aria-hidden="true"
                className="mono text-sm"
                style={{ color: "var(--vd-muted)" }}
              >
                {formatClock(status.elapsed_ms)}
              </span>
            </div>
            <div className="flex gap-2">
              <button
                type="button"
                className="vd-btn-cta"
                disabled={busy !== null}
                aria-busy={busy === "stop"}
                onClick={() => void stopMeeting()}
              >
                {busy === "stop" ? (
                  <Loader2 size={12} className="animate-spin" aria-hidden="true" />
                ) : (
                  <Square size={12} aria-hidden="true" />
                )}
                <span>{t("meeting.stop")}</span>
              </button>
              {confirmCancel ? (
                <>
                  <button
                    type="button"
                    className="vd-btn-danger"
                    disabled={busy !== null}
                    aria-busy={busy === "cancel"}
                    onClick={() => void cancelMeeting()}
                  >
                    {busy === "cancel" && (
                      <Loader2 size={12} className="animate-spin" aria-hidden="true" />
                    )}
                    <span>{t("meeting.confirm_cancel")}</span>
                  </button>
                  <button
                    type="button"
                    className="vd-btn"
                    disabled={busy !== null}
                    onClick={() => setConfirmCancel(false)}
                  >
                    {t("meeting.keep_recording")}
                  </button>
                </>
              ) : (
                <button
                  type="button"
                  className="vd-btn-danger"
                  disabled={busy !== null}
                  onClick={() => setConfirmCancel(true)}
                >
                  {t("meeting.cancel")}
                </button>
              )}
            </div>
          </div>
          <div className="grid grid-cols-1 md:grid-cols-2 gap-2.5">
            {[
              { id: "mic", icon: Mic, label: t("meeting.mic"), level: status.mic_level },
              {
                id: "system",
                icon: Volume2,
                label: t("meeting.system"),
                level: status.system_level,
              },
            ].map(({ id, icon: Icon, label, level }) => (
              <div key={id} className="vd-subcard p-2.5 space-y-1.5">
                <div className="flex items-center gap-1.5 text-[11px]" style={{ color: "var(--vd-muted)" }}>
                  <Icon size={12} />
                  <span>{label}</span>
                </div>
                <div
                  role="progressbar"
                  aria-label={label}
                  aria-valuemin={0}
                  aria-valuemax={100}
                  aria-valuenow={levelPercent(level)}
                  className="h-2 rounded-full overflow-hidden"
                  style={{ background: "var(--vd-border-strong)" }}
                >
                  <div
                    className="h-full transition-all"
                    style={{ width: `${levelPercent(level)}%`, background: "var(--vd-recording)" }}
                  />
                </div>
              </div>
            ))}
          </div>
          {status.error && (
            <div className="text-[11px]" style={{ color: "var(--vd-danger)" }}>
              {t("meeting.error", { error: status.error })}
            </div>
          )}
          <p className="text-[11px] m-0" style={{ color: "var(--vd-muted)" }}>
            {t("meeting.recording_limit")}
          </p>
        </div>
      ) : status.state === "processing" ? (
        <div
          role="status"
          aria-live="polite"
          className="vd-card p-4 flex items-center justify-between gap-3"
          style={{ borderLeftWidth: 3, borderLeftColor: "var(--vd-accent)" }}
        >
          <div className="flex items-center gap-3">
            <Loader2 size={16} className="animate-spin" />
            <div>
              <div className="font-semibold text-sm">{t("meeting.processing")}</div>
              <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                {t("meeting.processing_hint")}
              </div>
            </div>
          </div>
          <button
            type="button"
            className="vd-btn"
            disabled={busy !== null}
            aria-busy={busy === "cancel"}
            onClick={() => void cancelMeeting()}
          >
            {busy === "cancel" && (
              <Loader2 size={12} className="animate-spin" aria-hidden="true" />
            )}
            <span>{t("meeting.cancel_processing")}</span>
          </button>
        </div>
      ) : (
        <div className="vd-card p-4 space-y-3" style={{ borderLeftWidth: 3, borderLeftColor: "var(--vd-accent)" }}>
          <div className="flex flex-wrap items-center gap-3">
            <button
              type="button"
              className="vd-btn-cta"
              disabled={busy !== null}
              aria-busy={busy === "start"}
              onClick={() => void startMeeting()}
            >
              {busy === "start" ? (
                <Loader2 size={14} className="animate-spin" aria-hidden="true" />
              ) : (
                <Users size={14} aria-hidden="true" />
              )}
              <span>{t("meeting.start")}</span>
            </button>
            <p className="text-xs m-0 flex-1 min-w-[220px]" style={{ color: "var(--vd-muted)" }}>
              {t("meeting.idle_hint")}
            </p>
          </div>
          {status.error && (
            <div className="text-[11px]" style={{ color: "var(--vd-danger)" }}>
              {t("meeting.error", { error: status.error })}
            </div>
          )}
        </div>
      )}

      <div className="grid grid-cols-1 lg:grid-cols-3 gap-4 items-start">
        <div className="vd-card p-2 max-h-[540px] overflow-y-auto space-y-1">
          <div className="px-2 py-1 text-[10px] font-bold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
            {t("meeting.history")}
          </div>
          {meetings.length === 0 && loadError && (
            <div role="alert" className="px-2 py-3 text-xs space-y-1.5">
              <div style={{ color: "var(--vd-danger)" }}>
                {t("meeting.error", { error: loadError })}
              </div>
              <button type="button" className="vd-btn text-[10px]" onClick={() => void loadMeetings(0)}>
                {t("meeting.reload")}
              </button>
            </div>
          )}
          {meetings.length === 0 && !loadError && (
            <div className="px-2 py-3 text-xs" style={{ color: "var(--vd-muted)" }}>
              {t("meeting.empty")}
            </div>
          )}
          {meetings.map((entry) => {
            const active = activeEntry?.id === entry.id;
            const preview = entry.segments?.[0]?.text || entry.text || "—";
            return (
              <button
                key={entry.id}
                type="button"
                onClick={() => {
                  setSelectedId(entry.id);
                  setActionStatus(null);
                }}
                aria-current={active ? "true" : undefined}
                className={`w-full text-left rounded-lg px-2.5 py-2 border-0 cursor-pointer ${
                  active ? "vd-item-active" : ""
                }`}
                style={{ background: active ? "var(--vd-accent-soft)" : "transparent" }}
              >
                <div className="flex items-center justify-between gap-2 text-[10.5px]" style={{ color: "var(--vd-muted)" }}>
                  <span>
                    {new Date(Number(entry.created_at) * 1000).toLocaleString()}
                  </span>
                  <span className="mono">{formatDuration(entry.duration_ms)}</span>
                </div>
                <div className="text-xs mt-1 line-clamp-2" style={{ color: "var(--vd-text)" }}>
                  {preview}
                </div>
                {(entry.status === "failed" || entry.status === "partial") && (
                  <div
                    className="text-[10px] mt-0.5"
                    style={{
                      color:
                        entry.status === "failed" ? "var(--vd-danger)" : "var(--vd-muted)",
                    }}
                  >
                    {entry.status === "failed"
                      ? t("meeting.status_failed")
                      : t("meeting.status_partial")}
                  </div>
                )}
              </button>
            );
          })}
          {meetingsHasMore && (
            <div className="p-2">
              <button
                type="button"
                className="vd-btn w-full text-xs"
                disabled={meetingsLoadingMore}
                onClick={() => void loadMoreMeetings()}
              >
                {meetingsLoadingMore ? t("history.loading_more") : t("history.load_more")}
              </button>
            </div>
          )}
        </div>

        <div className="lg:col-span-2 vd-card p-4 space-y-3">
          {shown ? (
            <>
              <div className="flex flex-wrap items-center justify-between gap-2 pb-2.5 border-b" style={{ borderColor: "var(--vd-border)" }}>
                <div className="text-xs" style={{ color: "var(--vd-muted)" }}>
                  {new Date(Number(shown.created_at) * 1000).toLocaleString()} ·{" "}
                  {formatDuration(shown.duration_ms)} · <span className="mono">{shown.model}</span>
                  {shown.status === "failed" && (
                    <span style={{ color: "var(--vd-danger)" }}>
                      {" "}· {t("meeting.status_failed")}
                    </span>
                  )}
                  {shown.status === "partial" && (
                    <span> · {t("meeting.status_partial")}</span>
                  )}
                </div>
                <div className="flex flex-wrap gap-1.5">
                  <button
                    type="button"
                    className="vd-btn"
                    disabled={!shownHasTranscript}
                    onClick={() => void exportMeeting("md")}
                  >
                    <Download size={12} aria-hidden="true" /> MD
                  </button>
                  <button
                    type="button"
                    className="vd-btn"
                    disabled={!shownHasTranscript}
                    onClick={() => void exportMeeting("srt")}
                  >
                    <Download size={12} aria-hidden="true" /> SRT
                  </button>
                  <button
                    type="button"
                    className="vd-btn"
                    disabled={!shownHasTranscript}
                    onClick={() => void exportMeeting("vtt")}
                  >
                    <Download size={12} aria-hidden="true" /> VTT
                  </button>
                </div>
              </div>

              {shown.warnings && shown.warnings.length > 0 && (
                <div
                  role="note"
                  className="text-[11px] px-2.5 py-2 rounded-lg"
                  style={{
                    background: "var(--vd-accent-soft)",
                    color: shownFailed ? "var(--vd-danger)" : "var(--vd-muted)",
                  }}
                >
                  <span className="font-semibold">{t("meeting.warnings")}: </span>
                  {shown.warnings.join(" · ")}
                </div>
              )}

              <div className="flex flex-wrap gap-2">
                <button
                  type="button"
                  className="vd-btn"
                  onClick={copyTranscript}
                  disabled={!transcriptText}
                >
                  {copied ? <Check size={12} aria-hidden="true" /> : <Copy size={12} aria-hidden="true" />}
                  <span>{copied ? t("meeting.copied") : t("meeting.copy")}</span>
                </button>
                <button
                  type="button"
                  className="vd-btn"
                  disabled={summaryBusyId !== null || !shownHasTranscript || shownFailed}
                  onClick={() => void generateSummary()}
                >
                  {summaryBusyId === shown.id
                    ? t("meeting.summary_busy")
                    : t("meeting.summary_make")}
                </button>
                {shownFailed && (
                  <button
                    type="button"
                    className="vd-btn"
                    disabled={retryingId !== null}
                    aria-busy={retryingId === shown.id}
                    onClick={() => void retryMeeting()}
                  >
                    {retryingId === shown.id ? (
                      <Loader2 size={12} className="animate-spin" aria-hidden="true" />
                    ) : (
                      <RotateCcw size={12} aria-hidden="true" />
                    )}
                    <span>
                      {retryingId === shown.id ? t("meeting.retrying") : t("meeting.retry")}
                    </span>
                  </button>
                )}
              </div>
              {actionStatus && actionStatus.id === shown.id && (
                <div
                  role="status"
                  aria-live="polite"
                  className="text-[11px] break-all"
                  style={{ color: "var(--vd-muted)" }}
                >
                  {actionStatus.text}
                </div>
              )}

              <div className="space-y-1.5">
                <div className="font-semibold text-sm">{t("meeting.summary")}</div>
                <div className="vd-subcard p-3 text-xs whitespace-pre-wrap">
                  {shown.summary?.trim() ? shown.summary : t("meeting.summary_empty")}
                </div>
              </div>

              <div className="space-y-2">
                <div className="font-semibold text-sm">{t("meeting.transcript")}</div>
                {shown.segments && shown.segments.length > 0 ? (
                  <div className="max-h-[320px] overflow-y-auto space-y-2 pr-1">
                    {shown.segments.map((segment: TranscriptSegment, index: number) => (
                      <div key={`${segment.start_ms}-${index}`} className="flex items-start gap-2">
                        <span className="mono text-[10px] w-11 pt-0.5 text-right shrink-0" style={{ color: "var(--vd-muted)" }}>
                          {formatClock(segment.start_ms)}
                        </span>
                        <span
                          className="text-[10.5px] font-semibold px-1.5 py-0.5 rounded-full shrink-0"
                          style={{
                            background:
                              segment.speaker === "you"
                                ? "var(--vd-accent-soft)"
                                : "var(--vd-surface-2)",
                            color: "var(--vd-text)",
                          }}
                        >
                          {speakerLabel(segment.speaker)}
                        </span>
                        <span className="text-[13px] leading-relaxed flex-1 whitespace-pre-wrap">{segment.text}</span>
                      </div>
                    ))}
                  </div>
                ) : (
                  <div className="text-[13px] leading-relaxed whitespace-pre-wrap">{shown.text || "—"}</div>
                )}
              </div>
            </>
          ) : (
            <div className="text-xs m-auto py-8 text-center" style={{ color: "var(--vd-muted)" }}>
              {t("meeting.select_hint")}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
