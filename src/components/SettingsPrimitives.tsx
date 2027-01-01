import { useId, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { ChevronDown, type LucideIcon } from "lucide-react";
import { SettingRowLabelContext } from "./UiControls";

export function HintLabel({ text, hint }: { text: string; hint?: string }) {
  const ref = useRef<HTMLSpanElement>(null);
  const tooltipId = useId();
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);

  if (!hint) return <span>{text}</span>;

  const show = () => {
    const rect = ref.current?.getBoundingClientRect();
    if (!rect) return;
    const width = 280;
    const left = Math.max(8, Math.min(rect.left, window.innerWidth - width - 8));
    const top = Math.min(rect.bottom + 8, window.innerHeight - 96);
    setPos({ left, top });
  };

  return (
    <>
      <span
        ref={ref}
        className="vd-hint"
        tabIndex={0}
        aria-describedby={pos ? tooltipId : undefined}
        onMouseEnter={show}
        onMouseLeave={() => setPos(null)}
        onFocus={show}
        onBlur={() => setPos(null)}
      >
        {text}
      </span>
      {pos &&
        createPortal(
          <span
            id={tooltipId}
            role="tooltip"
            className="vd-tooltip"
            style={{ left: pos.left, top: pos.top }}
          >
            {hint}
          </span>,
          document.body,
        )}
    </>
  );
}

export function SettingRow({
  label,
  hint,
  children,
  note,
  stacked = false,
  className = "",
  hidden = false,
}: {
  label: string;
  hint?: string;
  children: ReactNode;
  note?: ReactNode;
  stacked?: boolean;
  className?: string;
  hidden?: boolean;
}) {
  if (hidden) return null;
  return (
    <div
      className={`vd-setting-row ${className}`}
      data-stacked={stacked}
      role="group"
      aria-label={label}
    >
      <div className="vd-setting-label">
        <HintLabel text={label} hint={hint} />
      </div>
      <div className="vd-setting-control">
        <SettingRowLabelContext.Provider value={label}>{children}</SettingRowLabelContext.Provider>
      </div>
      {note && <div className="vd-setting-note">{note}</div>}
    </div>
  );
}

export function SettingsCard({
  title,
  icon: Icon,
  children,
  className = "",
  hidden = false,
}: {
  title: string;
  icon?: LucideIcon;
  children: ReactNode;
  className?: string;
  hidden?: boolean;
}) {
  if (hidden) return null;
  return (
    <section className={`vd-card vd-settings-card ${className}`}>
      <div className="vd-settings-head">
        {Icon && (
          <span className="vd-settings-icon" aria-hidden="true">
            <Icon size={14} strokeWidth={1.9} />
          </span>
        )}
        <span className="vd-settings-title">{title}</span>
      </div>
      <div className="vd-settings-body">{children}</div>
    </section>
  );
}

export function AdvancedCard({
  title,
  icon: Icon,
  children,
  hidden = false,
}: {
  title: string;
  icon?: LucideIcon;
  children: ReactNode;
  hidden?: boolean;
}) {
  if (hidden) return null;
  return (
    <details className="vd-card vd-advanced-card">
      <summary>
        {Icon && (
          <span className="vd-settings-icon" aria-hidden="true">
            <Icon size={14} strokeWidth={1.9} />
          </span>
        )}
        <span className="vd-settings-title">{title}</span>
        <ChevronDown className="vd-chevron" size={15} aria-hidden="true" />
      </summary>
      <div className="vd-advanced-body">{children}</div>
    </details>
  );
}
