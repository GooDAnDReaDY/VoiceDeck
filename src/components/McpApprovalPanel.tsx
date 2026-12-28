import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";

interface ApprovalRequest {
  id: string;
  tool: string;
  domain: string;
  args_hash: string;
}

/** In-app card for sensitive MCP tool calls (#317). */
export function McpApprovalPanel() {
  const { t } = useTranslation();
  const [request, setRequest] = useState<ApprovalRequest | null>(null);

  useEffect(() => {
    let disposed = false;
    const unsubs: (() => void)[] = [];
    void (async () => {
      const unlisten = await listen<ApprovalRequest>("mcp-approval", (event) => {
        if (event.payload) setRequest(event.payload);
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

  if (!request) return null;

  const decide = (decision: "once" | "session" | "always" | "deny") => {
    const current = request;
    setRequest(null);
    invoke("mcp_approval_decision", { id: current.id, decision }).catch(() => {});
  };

  return (
    <div
      role="dialog"
      aria-label={t("mcp.approval_title")}
      className="fixed top-3 right-3 z-50 vd-card p-3 text-xs space-y-2"
      style={{ maxWidth: 380, borderColor: "var(--vd-border-strong)" }}
    >
      <div className="font-semibold">{t("mcp.approval_title")}</div>
      <div>{t("mcp.approval_request", { tool: request.tool, domain: request.domain })}</div>
      <div className="mono text-[10px] break-all" style={{ color: "var(--vd-muted)" }}>
        {request.args_hash}
      </div>
      <div className="flex flex-wrap gap-2">
        <button type="button" className="vd-btn-cta text-[11px]" onClick={() => decide("once")}>
          {t("mcp.allow_once")}
        </button>
        <button type="button" className="vd-btn text-[11px]" onClick={() => decide("session")}>
          {t("mcp.allow_session")}
        </button>
        <button type="button" className="vd-btn text-[11px]" onClick={() => decide("always")}>
          {t("mcp.allow_always")}
        </button>
        <button type="button" className="vd-btn-danger text-[11px]" onClick={() => decide("deny")}>
          {t("mcp.deny")}
        </button>
      </div>
    </div>
  );
}
