import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import type { Notice } from "../types";

/** Unified notices (#268): a small stack in the corner, deduplicated by the
 * backend and auto-hidden after each notice's TTL. */
export function NoticePanel() {
  const { t } = useTranslation();
  const [items, setItems] = useState<Notice[]>([]);

  useEffect(() => {
    invoke<Notice[]>("get_notices")
      .then((list) => setItems(Array.isArray(list) ? list.slice(-5) : []))
      .catch(() => {});
    const listener = listen<Notice>("notice", (event) => {
      const notice = event.payload;
      if (!notice) return;
      setItems((prev) => {
        const index = prev.findIndex((item) => item.id === notice.id);
        if (index >= 0) {
          const next = [...prev];
          next[index] = notice;
          return next;
        }
        return [...prev.slice(-4), notice];
      });
    });
    const timer = window.setInterval(() => {
      const now = Date.now();
      setItems((prev) =>
        prev.filter((item) => item.ttl_ms === 0 || now - item.timestamp <= item.ttl_ms),
      );
    }, 1000);
    return () => {
      void listener.then((unlisten) => unlisten());
      window.clearInterval(timer);
    };
  }, []);

  if (items.length === 0) return null;

  const dismiss = (id: number) => {
    invoke("dismiss_notice", { id }).catch(() => {});
    setItems((prev) => prev.filter((item) => item.id !== id));
  };

  const clear = () => {
    invoke("clear_notices").catch(() => {});
    setItems([]);
  };

  return (
    <div
      className="fixed bottom-3 right-3 z-50 space-y-2"
      style={{ maxWidth: 360 }}
      role="status"
      aria-live="polite"
    >
      {items.map((item) => (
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
              {item.code}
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
          <div style={{ color: "var(--vd-muted)" }}>{item.message}</div>
        </div>
      ))}
      <div className="flex justify-end">
        <button type="button" className="vd-btn text-[10px]" onClick={clear}>
          {t("general.notice_clear")}
        </button>
      </div>
    </div>
  );
}
