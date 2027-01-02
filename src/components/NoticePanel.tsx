import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import type { Notice } from "../types";

function mergeNotices(snapshot: Notice[], current: Notice[]): Notice[] {
  const byId = new Map(snapshot.map((notice) => [notice.id, notice]));
  for (const notice of current) {
    const old = byId.get(notice.id);
    if (!old || notice.timestamp >= old.timestamp || notice.count > old.count) {
      byId.set(notice.id, notice);
    }
  }
  return [...byId.values()].sort((a, b) => a.id - b.id).slice(-5);
}

/**
 * Notice text in the interface language (#738): a translated message is used
 * when the notice code has a `notices.<code>` entry (with the notice context
 * as variables, e.g. the GPU quarantine reason); otherwise the backend text
 * is shown as before.
 */
function noticeText(
  i18n: { exists: (key: string) => boolean },
  t: (key: string, options?: Record<string, unknown>) => string,
  notice: Notice,
): string {
  const key = `notices.${notice.code}`;
  if (!i18n.exists(key)) return notice.message;
  const context =
    notice.context && typeof notice.context === "object"
      ? (notice.context as Record<string, unknown>)
      : {};
  return t(key, context);
}

/** Version of a staged-update notice ("update.ready"), or null for other
 * notices. The empty string keeps the update layout when the payload has no
 * version. */
function updateVersionOf(notice: Notice): string | null {
  if (notice.code !== "update.ready") return null;
  const version = (notice.context as Record<string, unknown> | null)?.version;
  return typeof version === "string" ? version : "";
}

/** Unified notices (#268): a small stack in the corner, deduplicated by the
 * backend and auto-hidden after each notice's TTL. The staged-update notice
 * stays until dismissed or cleared and offers a Restart action. */
export function NoticePanel() {
  const { t, i18n } = useTranslation();
  const [items, setItems] = useState<Notice[]>([]);
  const [restarting, setRestarting] = useState<number | null>(null);
  const [actionError, setActionError] = useState<{ id: number; message: string } | null>(
    null,
  );
  const generation = useRef(0);

  useEffect(() => {
    let disposed = false;
    const unsubs: (() => void)[] = [];
    void (async () => {
      // Register first so a notice published during the snapshot fetch is
      // merged, not overwritten by an older list.
      const unNotice = await listen<Notice>("notice", (event) => {
        if (!event.payload) return;
        setItems((prev) => mergeNotices([event.payload], prev));
      });
      if (disposed) {
        unNotice();
        return;
      }
      unsubs.push(unNotice);
      const unChanged = await listen<Notice[]>("notices-changed", (event) => {
        generation.current += 1;
        if (Array.isArray(event.payload)) setItems(event.payload.slice(-5));
      });
      if (disposed) {
        unChanged();
        return;
      }
      unsubs.push(unChanged);
      const snapshotGeneration = generation.current;
      try {
        const list = await invoke<Notice[]>("get_notices");
        // A notices-changed event during the fetch invalidates this snapshot;
        // otherwise an old list could resurrect cleared notices.
        if (!disposed && snapshotGeneration === generation.current && Array.isArray(list)) {
          setItems((prev) => mergeNotices(list, prev));
        }
      } catch {
        // The backend may not be ready yet; the listener still updates us.
      }
    })();
    const timer = window.setInterval(() => {
      const now = Date.now();
      setItems((prev) =>
        prev.filter((item) => item.ttl_ms === 0 || now - item.timestamp <= item.ttl_ms),
      );
    }, 1000);
    return () => {
      disposed = true;
      for (const unlisten of unsubs) unlisten();
      window.clearInterval(timer);
    };
  }, []);

  if (items.length === 0) return null;

  const dismiss = (id: number) => {
    generation.current += 1;
    invoke("dismiss_notice", { id }).catch(() => {});
    setItems((prev) => prev.filter((item) => item.id !== id));
  };

  const clear = () => {
    generation.current += 1;
    invoke("clear_notices").catch(() => {});
    setItems([]);
  };

  const restartForUpdate = (id: number) => {
    setRestarting(id);
    setActionError(null);
    invoke("install_available_update")
      .catch((e) => setActionError({ id, message: String(e) }))
      .finally(() => setRestarting(null));
  };

  return (
    <div
      className="fixed bottom-3 right-3 z-50 space-y-2"
      style={{ maxWidth: 360 }}
      role="status"
      aria-live="polite"
    >
      {items.map((item) => {
        const updateVersion = updateVersionOf(item);
        return (
          <div
            key={item.id}
            className="vd-card p-2.5 text-xs space-y-1"
            style={{
              borderColor:
                item.severity === "error" ? "var(--vd-danger)" : "var(--vd-border-strong)",
            }}
          >
            <div className="flex items-center justify-between gap-2">
              <span className="font-semibold">
                {updateVersion !== null ? t("about.updates") : item.code}
                {item.count > 1 ? ` ×${item.count}` : ""}
              </span>
              <button
                type="button"
                className="vd-btn text-[10px]"
                onClick={() => dismiss(item.id)}
              >
                {t("general.notice_dismiss")}
              </button>
            </div>
            <div style={{ color: "var(--vd-muted)" }}>
              {updateVersion
                ? t("about.update_ready", { version: updateVersion })
                : noticeText(i18n, t, item)}
            </div>
            {updateVersion !== null && (
              <div className="space-y-1">
                <button
                  type="button"
                  className="vd-btn text-[10px]"
                  disabled={restarting === item.id}
                  onClick={() => restartForUpdate(item.id)}
                >
                  {t("about.restart_update")}
                </button>
                {actionError?.id === item.id && (
                  <div className="text-[10px]" style={{ color: "var(--vd-danger)" }}>
                    {t("overview.update_error", { error: actionError.message })}
                  </div>
                )}
              </div>
            )}
            {(item.context as Record<string, unknown> | null)?.action ===
              "cancel_meeting_confirm" && (
              <button
                type="button"
                className="vd-btn-danger text-[10px]"
                onClick={() => {
                  invoke("meeting_confirm_cancel").catch(() => {});
                }}
              >
                {t("meeting.cancel")}
              </button>
            )}
          </div>
        );
      })}
      <div className="flex justify-end">
        <button type="button" className="vd-btn text-[10px]" onClick={clear}>
          {t("general.notice_clear")}
        </button>
      </div>
    </div>
  );
}
