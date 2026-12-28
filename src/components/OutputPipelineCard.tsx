import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";

interface PipelineStep {
  id: string;
  enabled: boolean;
}

interface PreviewStep {
  id: string;
  output: string;
}

interface Preview {
  original: string;
  output: string;
  steps: PreviewStep[];
}

/** Ordered deterministic output pipeline editor with a Try preview (#359). */
export function OutputPipelineCard() {
  const { t } = useTranslation();
  const [steps, setSteps] = useState<PipelineStep[]>([]);
  const [tryText, setTryText] = useState("");
  const [preview, setPreview] = useState<Preview | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    invoke<PipelineStep[]>("get_output_pipeline")
      .then((list) => setSteps(Array.isArray(list) ? list : []))
      .catch(() => {});
  }, []);

  const save = (next: PipelineStep[]) => {
    setSteps(next);
    invoke<PipelineStep[]>("set_output_pipeline", { steps: next })
      .then((saved) => setSteps(sanitize(saved)))
      .catch((e) => setError(String(e)));
  };

  const sanitize = (list: PipelineStep[]) =>
    list.map((step) => ({ id: step.id, enabled: step.enabled }));
  const label = (id: string) => {
    const key = `pipeline.step_${id}`;
    return t(key, { defaultValue: id });
  };
  const toggle = (index: number) =>
    save(steps.map((step, i) => (i === index ? { ...step, enabled: !step.enabled } : step)));
  const move = (index: number, delta: number) => {
    const target = index + delta;
    if (target < 0 || target >= steps.length) return;
    const next = [...steps];
    const [item] = next.splice(index, 1);
    next.splice(target, 0, item);
    save(next);
  };
  const runPreview = () => {
    setBusy(true);
    setError("");
    invoke<Preview>("preview_output_pipeline", { text: tryText, steps })
      .then(setPreview)
      .catch((e) => setError(String(e)))
      .finally(() => setBusy(false));
  };

  return (
    <div className="vd-card p-4 space-y-3 text-xs">
      <div className="text-[11px] font-bold uppercase tracking-wider" style={{ color: "var(--vd-muted)" }}>
        {t("pipeline.title")}
      </div>
      <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
        {t("pipeline.hint")}
      </div>
      <div className="space-y-1.5">
        {steps.map((step, index) => (
          <div key={step.id} className="flex items-center gap-2">
            <input
              type="checkbox"
              checked={step.enabled}
              aria-label={label(step.id)}
              onChange={() => toggle(index)}
            />
            <span className="flex-1">{label(step.id)}</span>
            <button
              type="button"
              className="vd-btn text-[11px]"
              disabled={index === 0}
              onClick={() => move(index, -1)}
            >
              ↑
            </button>
            <button
              type="button"
              className="vd-btn text-[11px]"
              disabled={index === steps.length - 1}
              onClick={() => move(index, 1)}
            >
              ↓
            </button>
          </div>
        ))}
      </div>
      <textarea
        className="vd-input w-full text-xs"
        rows={3}
        placeholder={t("pipeline.try_placeholder")}
        value={tryText}
        onChange={(e) => setTryText(e.target.value)}
      />
      <div className="flex items-center gap-2">
        <button
          type="button"
          className="vd-btn-cta text-[11px]"
          disabled={busy}
          onClick={runPreview}
        >
          {t("pipeline.try_button")}
        </button>
        {error && <span className="text-[11px] text-red-500">{error}</span>}
      </div>
      {preview && (
        <div className="space-y-2">
          <div className="vd-subcard p-2">
            <div className="text-[10px]" style={{ color: "var(--vd-muted)" }}>
              {t("pipeline.preview_result")}
            </div>
            <div className="whitespace-pre-wrap">{preview.output || "—"}</div>
          </div>
          <div className="space-y-1">
            {preview.steps.map((step) => (
              <div key={step.id} className="text-[11px]">
                <span className="font-semibold">{label(step.id)}:</span>{" "}
                <span className="whitespace-pre-wrap">{step.output || "—"}</span>
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
