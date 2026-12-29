import { useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";

interface ImportCounts {
  total: number;
  new: number;
  duplicates: number;
}

interface ImportPreview {
  source: string;
  format: string;
  content_sha256: string;
  dictionary: ImportCounts;
  snippets: ImportCounts;
  history: ImportCounts;
  history_evicted_entries: number;
  history_evicted_audio: number;
  history_blocked_reason?: string | null;
  history_repeated_rows?: number;
  malformed_lines?: number[];
}

interface PreviewState extends ImportPreview {
  path: string;
  sourceHint: string | null;
}

interface ImportResult {
  source: string;
  format: string;
  dictionary_imported: number;
  dictionary_skipped: number;
  snippets_imported: number;
  snippets_skipped: number;
  history_imported: number;
  history_skipped: number;
  history_blocked_reason?: string | null;
  history_repeated_rows?: number;
  malformed_lines?: number[];
  errors: string[];
}

const SOURCES = ["auto", "voicedeck", "wispr-flow", "superwhisper", "generic"] as const;

function countsLabel(t: (key: string, values?: Record<string, unknown>) => string, counts: ImportCounts) {
  return t("import_hub.counts", {
    total: counts.total,
    fresh: counts.new,
    duplicates: counts.duplicates,
  });
}

export function ImportHubCard() {
  const { t } = useTranslation();
  const [source, setSource] = useState<string>("auto");
  const [path, setPath] = useState<string | null>(null);
  const [preview, setPreview] = useState<PreviewState | null>(null);
  const [result, setResult] = useState<ImportResult | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  // Monotonic request id: a late preview answer for a previously picked file
  // must never activate Import for the current selection (#506).
  const previewSeq = useRef(0);

  const chooseFile = async () => {
    const seq = ++previewSeq.current;
    setError("");
    setResult(null);
    setPreview(null);
    setPath(null);
    try {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const picked = await open({
        multiple: false,
        filters: [
          {
            name: t("import_hub.file_filter"),
            extensions: ["json", "jsonl", "csv", "txt"],
          },
        ],
      });
      if (typeof picked !== "string" || seq !== previewSeq.current) return;
      setPath(picked);
      const hint = source === "auto" ? null : source;
      const next = await invoke<ImportPreview>("import_hub_preview", {
        path: picked,
        source_hint: hint,
      });
      if (seq !== previewSeq.current) return;
      setPreview({ ...next, path: picked, sourceHint: hint });
    } catch (reason) {
      if (seq === previewSeq.current) setError(String(reason));
    }
  };

  const applyImport = async () => {
    if (!preview || busy || preview.path !== path) return;
    const confirmed = preview;
    setBusy(true);
    setError("");
    try {
      const next = await invoke<ImportResult>("import_hub_apply", {
        path: confirmed.path,
        source_hint: confirmed.sourceHint,
        expected_sha256: confirmed.content_sha256,
      });
      setResult(next);
      setPreview(null);
    } catch (reason) {
      setPreview(null);
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="vd-card p-4 space-y-2 text-xs">
      <div className="text-[11px] font-bold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
        {t("import_hub.title")}
      </div>
      <p className="text-[10.5px] m-0" style={{ color: "var(--vd-muted)" }}>
        {t("import_hub.hint")}
      </p>
      <p className="text-[10px] m-0" style={{ color: "var(--vd-muted)" }}>
        {t("import_hub.legal")}
      </p>
      <div className="flex flex-wrap items-center gap-2">
        <label className="text-[10.5px]" htmlFor="import-hub-source">
          {t("import_hub.source")}
        </label>
        <select
          id="import-hub-source"
          className="vd-input w-40"
          value={source}
          onChange={(event) => {
            previewSeq.current += 1;
            setSource(event.target.value);
            setPreview(null);
            setPath(null);
            setResult(null);
            setError("");
          }}
        >
          {SOURCES.map((value) => (
            <option key={value} value={value}>
              {t(`import_hub.source_${value.replace("-", "_")}`)}
            </option>
          ))}
        </select>
        <button type="button" className="vd-btn" onClick={() => void chooseFile()}>
          {t("import_hub.choose")}
        </button>
      </div>
      <p className="text-[10px] m-0" style={{ color: "var(--vd-muted)" }}>
        {t("import_hub.formats")}
      </p>
      {path ? (
        <p className="text-[10px] mono m-0 break-all" style={{ color: "var(--vd-muted)" }}>
          {path}
        </p>
      ) : null}
      {preview ? (
        <div className="space-y-1" role="status">
          <div className="text-[10.5px]">
            {t("import_hub.preview_title", { source: preview.source, format: preview.format })}
          </div>
          <div>
            {t("import_hub.dictionary")}: {countsLabel(t, preview.dictionary)}
          </div>
          <div>
            {t("import_hub.snippets")}: {countsLabel(t, preview.snippets)}
          </div>
          <div>
            {t("import_hub.history")}: {countsLabel(t, preview.history)}
          </div>
          {preview.history_evicted_entries > 0 || preview.history_evicted_audio > 0 ? (
            <div className="text-[10.5px]" role="alert" style={{ color: "var(--vd-danger)" }}>
              {t("import_hub.evict_warning", {
                entries: preview.history_evicted_entries,
                audio: preview.history_evicted_audio,
              })}
            </div>
          ) : null}
          {preview.history_blocked_reason === "save_history_disabled" ? (
            <div className="text-[10.5px]" role="alert" style={{ color: "var(--vd-danger)" }}>
              {t("import_hub.history_disabled_warning")}
            </div>
          ) : null}
          {(preview.history_repeated_rows ?? 0) > 0 ? (
            <div className="text-[10.5px]" role="alert" style={{ color: "var(--vd-danger)" }}>
              {t("import_hub.history_repeated_warning", {
                count: preview.history_repeated_rows,
              })}
            </div>
          ) : null}
          {(preview.malformed_lines?.length ?? 0) > 0 ? (
            <div className="text-[10.5px]" role="alert" style={{ color: "var(--vd-danger)" }}>
              {t("import_hub.malformed_lines_warning", {
                lines: (preview.malformed_lines ?? []).join(", "),
              })}
            </div>
          ) : null}
          <button type="button" className="vd-btn-cta" disabled={busy} onClick={() => void applyImport()}>
            {busy ? t("import_hub.applying") : t("import_hub.apply")}
          </button>
        </div>
      ) : null}
      {result ? (
        <div className="space-y-1" role="status">
          <div>{t("import_hub.done", { source: result.source, format: result.format })}</div>
          <div>
            {t("import_hub.dictionary")}: {t("import_hub.result_line", {
              fresh: result.dictionary_imported,
              duplicates: result.dictionary_skipped,
            })}
          </div>
          <div>
            {t("import_hub.snippets")}: {t("import_hub.result_line", {
              fresh: result.snippets_imported,
              duplicates: result.snippets_skipped,
            })}
          </div>
          <div>
            {t("import_hub.history")}: {t("import_hub.result_line", {
              fresh: result.history_imported,
              duplicates: result.history_skipped,
            })}
          </div>
          {result.history_blocked_reason === "save_history_disabled" ? (
            <div className="text-[10.5px]" role="alert" style={{ color: "var(--vd-danger)" }}>
              {t("import_hub.history_disabled_warning")}
            </div>
          ) : null}
          {(result.history_repeated_rows ?? 0) > 0 ? (
            <div className="text-[10.5px]" role="alert" style={{ color: "var(--vd-danger)" }}>
              {t("import_hub.history_repeated_warning", {
                count: result.history_repeated_rows,
              })}
            </div>
          ) : null}
          {(result.malformed_lines?.length ?? 0) > 0 ? (
            <div className="text-[10.5px]" role="alert" style={{ color: "var(--vd-danger)" }}>
              {t("import_hub.malformed_lines_warning", {
                lines: (result.malformed_lines ?? []).join(", "),
              })}
            </div>
          ) : null}
          {result.errors.length > 0 ? (
            <div className="text-[10.5px]" role="alert" style={{ color: "var(--vd-danger)" }}>
              {result.errors.join(" · ")}
            </div>
          ) : null}
        </div>
      ) : null}
      {error ? (
        <p className="text-[10.5px] m-0" role="alert" style={{ color: "var(--vd-danger)" }}>
          {error}
        </p>
      ) : null}
    </div>
  );
}
