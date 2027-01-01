import { createContext, useContext } from "react";
import { useTranslation } from "react-i18next";
import type { MicLevel } from "../types";
import { usePrefersReducedMotion } from "../lib/usePrefersReducedMotion";

/** Label of the surrounding SettingRow so controls get the setting's name
 * instead of a generic "On"/"Off" accessible name. */
export const SettingRowLabelContext = createContext<string | undefined>(undefined);
export function useSettingRowLabel() {
  return useContext(SettingRowLabelContext);
}

export function Switch({
  checked,
  onToggle,
  label,
  disabled,
  "aria-label": ariaLabel,
}: {
  checked: boolean;
  onToggle: () => void;
  label?: string;
  disabled?: boolean;
  "aria-label"?: string;
}) {
  const { t } = useTranslation();
  const rowLabel = useSettingRowLabel();
  return (
    <button
      type="button"
      className={`vd-switch${checked ? " on" : ""}`}
      aria-pressed={checked}
      disabled={disabled}
      aria-label={
        ariaLabel || label || rowLabel || (checked ? t("general.on") : t("general.off"))
      }
      onClick={onToggle}
    >
      <span className="knob" />
    </button>
  );
}

export function Segmented<T extends string>({
  value,
  options,
  onChange,
  disabled = false,
}: {
  value: T;
  options: { value: T; label: string }[];
  onChange: (v: T) => void;
  disabled?: boolean;
}) {
  return (
    <span className="vd-seg">
      {options.map((o) => (
        <button
          key={o.value}
          type="button"
          className={value === o.value ? "active" : ""}
          aria-pressed={value === o.value}
          disabled={disabled}
          onClick={() => onChange(o.value)}
        >
          {o.label}
        </button>
      ))}
    </span>
  );
}

export function StatusPill({
  phase,
  recording,
  busy,
}: {
  phase: string;
  recording: boolean;
  busy: boolean;
}) {
  const bg = recording
    ? "var(--vd-recording-soft)"
    : busy
      ? "var(--vd-transcribing-soft)"
      : "var(--vd-success-soft)";
  const fg = recording
    ? "var(--vd-recording)"
    : busy
      ? "var(--vd-transcribing)"
      : "var(--vd-success)";
  return (
    <span
      className="inline-flex items-center gap-1.5 px-2.5 py-0.5 rounded-full text-[11.5px] font-semibold"
      style={{ background: bg, color: fg }}
    >
      <span
        className={`w-1.5 h-1.5 rounded-full${recording || busy ? " vd-pulse" : ""}`}
        style={{ background: fg }}
      />
      <span>{phase}</span>
    </span>
  );
}

export function WaveMeter({
  recording,
  level,
  bars = 10,
}: {
  recording: boolean;
  level: MicLevel | null;
  bars?: number;
}) {
  // Reduced motion keeps the meter still: the live height changes are motion
  // too, not just CSS transitions (#401).
  const reducedMotion = usePrefersReducedMotion();
  const live = recording && !reducedMotion;
  const amp = live && level ? Math.min(1, level.rms * 10) : 0;
  return (
    <span className={`vd-wave${recording ? " live" : ""}`}>
      {Array.from({ length: bars }, (_, i) => {
        const idleH = 4 + ((i + 1) % 3) * 3;
        const factor = 0.45 + 0.55 * (1 - Math.abs(i - (bars - 1) / 2) / ((bars - 1) / 2 || 1));
        const h = live ? 4 + amp * 15 * factor : idleH;
        return <span key={i} style={{ height: `${h}px`, opacity: live ? (amp > 0.02 ? 1 : 0.45) : 0.4 }} />;
      })}
    </span>
  );
}
