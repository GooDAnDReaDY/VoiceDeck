import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";

interface ApprovalRequest {
  id: string;
  tool: string;
  domain: string;
  args_hash: string;
  args_preview?: string;
  expires_in_ms?: number;
}

interface QueuedApproval extends ApprovalRequest {
  expiresAt: number;
}

const DEFAULT_APPROVAL_TTL_MS = 60_000;

/** In-app queue for sensitive MCP tool calls (#317, #491). */
export function McpApprovalPanel() {
  const { t } = useTranslation();
  const [requests, setRequests] = useState<QueuedApproval[]>([]);
  const [busyIds, setBusyIds] = useState<Set<string>>(() => new Set());
  const [errors, setErrors] = useState<Record<string, string>>({});

  useEffect(() => {
    let disposed = false;
    const unsubs: (() => void)[] = [];
    void (async () => {
      const unlisten = await listen<ApprovalRequest>("mcp-approval", (event) => {
        const incoming = event.payload;
        if (!incoming?.id) return;
        const ttl = Math.max(0, incoming.expires_in_ms ?? DEFAULT_APPROVAL_TTL_MS);
        setRequests((previous) => {
          // Duplicate ids update nothing and never duplicate the queue entry.
          if (previous.some((item) => item.id === incoming.id)) return previous;
          return [...previous, { ...incoming, expiresAt: Date.now() + ttl }];
        });
      });
      if (disposed) {
        unlisten();
        return;
      }
      unsubs.push(unlisten);
    })();
    return () => {
      disposed = true;
      for (const unsub of unsubs) unsub();
    };
  }, []);

  useEffect(() => {
    if (requests.length === 0) return;
    const timers = requests.map((item) =>
      window.setTimeout(
        () => {
          setRequests((previous) => previous.filter((entry) => entry.id !== item.id));
        },
        Math.max(0, item.expiresAt - Date.now()),
      ),
    );
    return () => {
      for (const timer of timers) window.clearTimeout(timer);
    };
  }, [requests]);

  if (requests.length === 0) return null;

  const decide = async (
    id: string,
    decision: "once" | "session" | "always" | "deny",
  ) => {
    if (busyIds.has(id)) return;
    setBusyIds((previous) => new Set(previous).add(id));
    setErrors((previous) => {
      const next = { ...previous };
      delete next[id];
      return next;
    });
    try {
      // Keep the card until the backend actually accepted the decision
      // (including writing settings for "always"): an IPC error must leave
      // retry and deny available instead of leaving the caller waiting.
      await invoke("mcp_approval_decision", { id, decision });
      setRequests((previous) => previous.filter((item) => item.id !== id));
    } catch (reason) {
      setErrors((previous) => ({ ...previous, [id]: String(reason) }));
    } finally {
      setBusyIds((previous) => {
        const next = new Set(previous);
        next.delete(id);
        return next;
      });
    }
  };

  return (
    <div
      role="dialog"
      aria-label={t("mcp.approval_title")}
      className="fixed top-3 right-3 z-50 vd-card p-3 text-xs space-y-3"
      style={{
        maxWidth: 380,
        maxHeight: "80vh",
        overflowY: "auto",
        borderColor: "var(--vd-border-strong)",
      }}
    >
      <div className="font-semibold">{t("mcp.approval_title")}</div>
      {requests.map((request) => (
        <div
          key={request.id}
          role="group"
          aria-label={`${request.tool} (${request.domain})`}
          data-request-id={request.id}
          className="space-y-2 pt-2 border-t"
          style={{ borderColor: "var(--vd-border)" }}
        >
          <div>{t("mcp.approval_request", { tool: request.tool, domain: request.domain })}</div>
          {request.args_preview && (
            <div
              className="mono text-[10px] break-all"
              data-testid="mcp-approval-args"
              style={{ color: "var(--vd-text)" }}
            >
              {t("mcp.approval_args", { args: request.args_preview })}
            </div>
          )}
          <div className="mono text-[10px] break-all" style={{ color: "var(--vd-muted)" }}>
            {request.args_hash}
          </div>
          {errors[request.id] && (
            <div role="alert" className="text-[11px]" style={{ color: "var(--vd-danger)" }}>
              {t("mcp.approval_save_failed", { error: errors[request.id] })}
            </div>
          )}
          <div className="flex flex-wrap gap-2">
            <button
              type="button"
              className="vd-btn-cta text-[11px]"
              disabled={busyIds.has(request.id)}
              onClick={() => void decide(request.id, "once")}
            >
              {t("mcp.allow_once")}
            </button>
            <button
              type="button"
              className="vd-btn text-[11px]"
              disabled={busyIds.has(request.id)}
              onClick={() => void decide(request.id, "session")}
            >
              {t("mcp.allow_session")}
            </button>
            <button
              type="button"
              className="vd-btn text-[11px]"
              disabled={busyIds.has(request.id)}
              onClick={() => void decide(request.id, "always")}
            >
              {t("mcp.allow_always")}
            </button>
            <button
              type="button"
              className="vd-btn-danger text-[11px]"
              disabled={busyIds.has(request.id)}
              onClick={() => void decide(request.id, "deny")}
            >
              {t("mcp.deny")}
            </button>
          </div>
        </div>
      ))}
    </div>
  );
}
