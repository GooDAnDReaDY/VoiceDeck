import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { Download, Play, Square, Trash2 } from "lucide-react";
import type { LocalLlmStatus, MachineInfo } from "../types";
import { localizeModelDescription } from "../i18n/modelDescriptions";

const ratingChip = (lang: string, score: number) => lang.toUpperCase() + " " + score;

export function LocalLlmCard() {
  const { t, i18n } = useTranslation();
  const [machine, setMachine] = useState<MachineInfo | null>(null);
  const [status, setStatus] = useState<LocalLlmStatus | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [message, setMessage] = useState("");
  const [runtimeProgress, setRuntimeProgress] = useState(0);
  const [runtimeTotal, setRuntimeTotal] = useState(0);
  const [caseFilter, setCaseFilter] = useState("all");

  const refresh = () =>
    invoke<LocalLlmStatus>("list_local_llm")
      .then(setStatus)
      .catch(() => {});

  // The built-in llama.cpp server runs on the CPU (-ngl 0), so a model
  // needs roughly its own size plus working memory to be usable.
  const ramFits = (ramBytes: number) => {
    const ram = machine?.total_ram_bytes ?? null;
    if (!ram) return null;
    return ram * 0.7 > ramBytes * 1.4 + 536870912;
  };

  useEffect(() => {
    invoke<MachineInfo>("machine_info").then(setMachine).catch(() => {});
  }, []);

  useEffect(() => {
    refresh();
    const listeners = [
      listen("local-llm-refresh", refresh),
      listen<{ id: string; downloaded: number; total?: number }>("local-llm-progress", (event) => {
        if (event.payload.id === "runtime") {
          setRuntimeProgress(event.payload.downloaded);
          if (event.payload.total && event.payload.total > 0) setRuntimeTotal(event.payload.total);
        }
        setStatus((prev) =>
          prev
            ? {
                ...prev,
                models: prev.models.map((model) =>
                  model.id === event.payload.id
                    ? {
                        ...model,
                        downloading: true,
                        downloaded_bytes: event.payload.downloaded,
                      }
                    : model,
                ),
              }
            : prev,
        );
      }),
      listen<{ msg?: string }>("local-llm-error", (event) => {
        refresh();
        setMessage(event.payload.msg || t("local_llm.error"));
      }),
    ];
    return () => {
      listeners.forEach((un) => un.then((fn) => fn()));
    };
  }, [t]);

  const run = (id: string, command: string, args?: Record<string, unknown>) => {
    setBusy(id);
    setMessage("");
    invoke(command, args)
      .then(refresh)
      .catch((e) => setMessage(String(e)))
      .finally(() => setBusy(null));
  };

  if (!status) return null;
  const runtimePct = runtimeProgress;

  return (
    <div className="vd-card p-4 space-y-3 text-xs">
      <div className="flex items-center justify-between gap-2">
        <div>
          <div className="font-bold text-sm">{t("local_llm.title")}</div>
          <div className="text-[10px]" style={{ color: "var(--vd-muted)" }}>
            {t("local_llm.sub")}
          </div>
          <div className="text-[10px]" style={{ color: "var(--vd-muted)" }}>
            {t("local_llm.rating_hint")}
          </div>
        </div>
        <span style={{ color: "var(--vd-muted)" }}>
          {status.runtime_installed
            ? `${t("local_llm.runtime_installed")} · ${status.runtime_version}`
            : t("local_llm.runtime_missing")}
        </span>
      </div>

      {!status.runtime_installed && (
        <div className="vd-subcard p-3 space-y-2">
          <div className="text-[10.5px]" style={{ color: "var(--vd-muted)" }}>
            {t("local_llm.runtime_hint")}
          </div>
          <button
            type="button"
            className="vd-btn text-[11px]"
            disabled={!status.supported || busy === "runtime"}
            onClick={() => {
              setRuntimeProgress(0);
              setRuntimeTotal(0);
              run("runtime", "install_local_llm_runtime");
            }}
          >
            <Download size={13} />
            {busy === "runtime" ? t("local_llm.downloading") : t("local_llm.install_runtime")}
          </button>
          {runtimePct > 0 && runtimeTotal > 0 && (
            <div className="h-1.5 rounded-full overflow-hidden" style={{ background: "var(--vd-border-strong)" }}>
              <div
                className="h-full"
                style={{
                  width: `${Math.min(100, (runtimePct / runtimeTotal) * 100)}%`,
                  background: "var(--vd-transcribing)",
                }}
              />
            </div>
          )}
        </div>
      )}

      <div className="flex flex-wrap gap-1.5">
        {["all", "polish", "translate", "bilingual"].map((value) => (
          <button
            key={value}
            type="button"
            className={caseFilter === value ? "vd-btn-cta text-[10px]" : "vd-btn text-[10px]"}
            onClick={() => setCaseFilter(value)}
          >
            {t(`general.ai_cat_${value}`)}
          </button>
        ))}
      </div>

      <div className="space-y-2">
        {status.models
          .filter((model) => caseFilter === "all" || (model.use_cases ?? []).includes(caseFilter))
          .map((model) => {
          const pct =
            model.downloading && model.size_bytes > 0
              ? Math.min(100, Math.round((model.downloaded_bytes / model.size_bytes) * 100))
              : 0;
          const active = status.active_model === model.id && status.running;
          return (
            <div key={model.id} className="vd-subcard p-3 space-y-2">
              <div className="flex items-start justify-between gap-2">
                <div>
                  <div className="font-semibold flex items-center gap-2 flex-wrap">
                    {model.name}
                    {active && <span className="vd-subcard px-2 py-0.5 rounded-full text-[10px]">{t("local_llm.active")}</span>}
                    {(model.use_cases ?? []).includes("translate") && (
                      <span className="vd-subcard px-2 py-0.5 rounded-full text-[10px]">
                        {t("general.ai_badge_translate")}
                      </span>
                    )}
                    {ramFits(model.ram_bytes) === false && (
                      <span className="vd-subcard px-2 py-0.5 rounded-full text-[10px]" style={{ color: "var(--vd-accent-text)" }}>
                        {t("models.heavyRam")}
                      </span>
                    )}
                  </div>
                  <div className="flex items-center gap-1.5 flex-wrap pt-0.5">
                    {[...model.ratings]
                      .sort((a, b) => b[1] - a[1])
                      .map(([lang, score]) => (
                        <span
                          key={lang}
                          className="px-1.5 py-0.5 rounded-full text-[10px] font-semibold"
                          style={{
                            background: "var(--vd-border)",
                            color: score >= 8 ? "var(--vd-accent-text)" : "var(--vd-muted)",
                          }}
                        >
                          {ratingChip(lang, score)}
                        </span>
                      ))}
                  </div>
                  <div className="text-[10px]" style={{ color: "var(--vd-muted)" }}>
                    {model.params} · {model.license} · {(model.size_bytes / 1073741824).toFixed(1)} GB ·{" "}
                    {t("local_llm.ram_line", { gb: (model.ram_bytes / 1073741824).toFixed(1) })}
                  </div>
                  <div className="text-[10px]" style={{ color: "var(--vd-muted)" }}>
                    {localizeModelDescription("llm", model.id, model.description, i18n.language)}
                  </div>
                </div>
                <div className="flex gap-1.5 shrink-0">
                  {model.installed ? (
                    <>
                      <button
                        type="button"
                        className="vd-btn text-[10px]"
                        disabled={busy !== null}
                        onClick={() => run(model.id, "start_local_llm", { id: model.id })}
                      >
                        <Play size={12} />
                        {busy === model.id ? t("local_llm.starting") : t("local_llm.start")}
                      </button>
                      <button
                        type="button"
                        className="vd-btn text-[10px]"
                        disabled={busy !== null || !status.running}
                        onClick={() => run(model.id, "stop_local_llm")}
                      >
                        <Square size={12} />
                      </button>
                      <button
                        type="button"
                        className="vd-btn text-[10px]"
                        disabled={
                          busy !== null ||
                          (status.running && status.active_model === model.id)
                        }
                        onClick={() => run(model.id, "remove_local_llm_model", { id: model.id })}
                      >
                        <Trash2 size={12} />
                      </button>
                    </>
                  ) : (
                    <button
                      type="button"
                      className="vd-btn text-[10px]"
                      disabled={busy !== null || model.downloading || !status.runtime_installed}
                      onClick={() => run(model.id, "install_local_llm_model", { id: model.id })}
                    >
                      <Download size={12} />
                      {model.downloading ? `${pct}%` : t("local_llm.download")}
                    </button>
                  )}
                </div>
              </div>
              {model.downloading && (
                <div className="h-1.5 rounded-full overflow-hidden" style={{ background: "var(--vd-border-strong)" }}>
                  <div className="h-full" style={{ width: `${pct}%`, background: "var(--vd-transcribing)" }} />
                </div>
              )}
            </div>
          );
        })}
      </div>

      {message && (
        <div className="text-[10.5px]" style={{ color: "var(--vd-danger)" }}>
          {message}
        </div>
      )}
    </div>
  );
}
