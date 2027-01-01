import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { MonitorSpeaker, Square, Play } from "lucide-react";
import { Segmented, Switch } from "./UiControls";
import { SettingRow, SettingsCard } from "./SettingsPrimitives";

interface LivePrefs {
  source: string;
  from: string;
  to: string;
  show_original: boolean;
  font_size: number;
  opacity: number;
  save_history: boolean;
}

interface LiveState {
  active: boolean;
  status: string;
  source: string;
  translation: string;
  dropped: number;
  message: string | null;
  active_source?: string | null;
  prefs: LivePrefs;
}

const LANGS = [
  "auto",
  "en",
  "ru",
  "uk",
  "de",
  "fr",
  "es",
  "it",
  "pt",
  "pl",
  "tr",
  "zh",
  "ja",
  "ko",
];

const defaultPrefs: LivePrefs = {
  source: "mic",
  from: "auto",
  to: "ru",
  show_original: true,
  font_size: 20,
  opacity: 80,
  save_history: false,
};

export function LiveCaptionsCard({ simple = false }: { simple?: boolean }) {
  const { t } = useTranslation();
  const [prefs, setPrefs] = useState<LivePrefs>(defaultPrefs);
  // True once the stored preferences arrived: before that, a blur or keyup
  // would save the defaults over them (#688).
  const [loaded, setLoaded] = useState(false);
  const [active, setActive] = useState(false);
  const [activeSource, setActiveSource] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    let alive = true;
    const loadPrefs = () =>
      invoke<LivePrefs>("get_live_captions_prefs")
        .then((next) => {
          if (alive && next) {
            setPrefs(next);
            setLoaded(true);
          }
        })
        .catch(() => {});
    const loadState = () =>
      invoke<LiveState>("get_live_captions_state")
        .then((next) => {
          if (alive && next) {
            setActive(!!next.active);
            setActiveSource(next.active ? next.active_source ?? null : null);
            if (next.prefs) setPrefs(next.prefs);
            if (next.active && next.message) setError(next.message);
          }
        })
        .catch(() => {});
    loadPrefs();
    loadState();
    const unSettings = listen("settings-changed", loadPrefs);
    const unState = listen<LiveState>("live-captions", (event) => {
      if (!alive) return;
      setActive(!!event.payload.active);
      setActiveSource(event.payload.active ? event.payload.active_source ?? null : null);
      if (event.payload.prefs) setPrefs(event.payload.prefs);
      if (event.payload.message) setError(event.payload.message);
    });
    return () => {
      alive = false;
      unSettings.then((off) => off()).catch(() => {});
      unState.then((off) => off()).catch(() => {});
    };
  }, []);

  const save = (patch: Partial<LivePrefs>) => {
    if (!loaded) return;
    const next = { ...prefs, ...patch };
    setPrefs(next);
    setError("");
    invoke<LivePrefs>("set_live_captions_prefs", {
      source: next.source,
      from: next.from,
      to: next.to,
      show_original: next.show_original,
      font_size: next.font_size,
      opacity: next.opacity,
      save_history: next.save_history,
    })
      .then((saved) => {
        if (saved) setPrefs(saved);
      })
      .catch((reason) => {
        setError(String(reason));
        invoke<LivePrefs>("get_live_captions_prefs")
          .then((saved) => {
            if (saved) setPrefs(saved);
          })
          .catch(() => {});
      });
  };

  const start = () => {
    setBusy(true);
    setError("");
    invoke("live_captions_start")
      .then(() => setActive(true))
      .catch((reason) => setError(String(reason)))
      .finally(() => setBusy(false));
  };

  const stop = () => {
    setBusy(true);
    setError("");
    invoke("live_captions_stop")
      .then(() => setActive(false))
      .catch((reason) => setError(String(reason)))
      .finally(() => setBusy(false));
  };

  return (
    <SettingsCard icon={MonitorSpeaker} title={t("live_captions.title")}>
      <p className="text-[11px] m-0" style={{ color: "var(--vd-muted)" }}>
        {t("live_captions.hint")}
      </p>
      <SettingRow label={t("live_captions.source")} hint={t("live_captions.hint_source")}>
        <Segmented
          disabled={active}
          value={(active && activeSource
            ? activeSource
            : prefs.source === "mic"
              ? "mic"
              : "system") as "system" | "mic"}
          options={[
            { value: "system", label: t("overview.system") },
            { value: "mic", label: t("overview.mic") },
          ]}
          onChange={(source) => {
            if (!active) save({ source });
          }}
        />
      </SettingRow>
      <SettingRow label={t("live_captions.from")} hint={t("live_captions.hint_from")}>
        <select
          className="vd-input mono w-28"
          value={prefs.from}
          onChange={(e) => save({ from: e.target.value })}
        >
          {LANGS.map((code) => (
            <option key={code} value={code}>
              {code === "auto" ? t("general.auto") : code.toUpperCase()}
            </option>
          ))}
        </select>
      </SettingRow>
      <SettingRow label={t("live_captions.to")} hint={t("live_captions.hint_to")}>
        <select
          className="vd-input mono w-28"
          value={prefs.to}
          onChange={(e) => save({ to: e.target.value })}
        >
          {LANGS.filter((code) => code !== "auto").map((code) => (
            <option key={code} value={code}>
              {code.toUpperCase()}
            </option>
          ))}
        </select>
      </SettingRow>
      <SettingRow label={t("live_captions.show_original")} hint={t("live_captions.hint_show_original")}>
        <Switch
          checked={prefs.show_original}
          label={t("live_captions.show_original")}
          onToggle={() => save({ show_original: !prefs.show_original })}
        />
      </SettingRow>
      <SettingRow label={t("live_captions.font_size")} hint={t("live_captions.hint_font_size")} hidden={simple}>
        <div className="flex items-center gap-2">
          <input
            type="range"
            min={12}
            max={48}
            step={2}
            aria-label={t("live_captions.font_size")}
            value={prefs.font_size}
            onChange={(e) => setPrefs((prev) => ({ ...prev, font_size: Number(e.target.value) }))}
            onPointerUp={() => save({ font_size: prefs.font_size })}
            onKeyUp={() => save({ font_size: prefs.font_size })}
            onBlur={() => save({ font_size: prefs.font_size })}
          />
          <span className="mono text-[11px] w-6 text-right">{prefs.font_size}</span>
        </div>
      </SettingRow>
      <SettingRow label={t("live_captions.opacity")} hint={t("live_captions.hint_opacity")} hidden={simple}>
        <div className="flex items-center gap-2">
          <input
            type="range"
            min={20}
            max={100}
            step={5}
            aria-label={t("live_captions.opacity")}
            value={prefs.opacity}
            onChange={(e) => setPrefs((prev) => ({ ...prev, opacity: Number(e.target.value) }))}
            onPointerUp={() => save({ opacity: prefs.opacity })}
            onKeyUp={() => save({ opacity: prefs.opacity })}
            onBlur={() => save({ opacity: prefs.opacity })}
          />
          <span className="mono text-[11px] w-8 text-right">{prefs.opacity}%</span>
        </div>
      </SettingRow>
      <SettingRow label={t("live_captions.save_history")} hint={t("live_captions.hint_save_history")} hidden={simple}>
        <Switch
          checked={prefs.save_history}
          label={t("live_captions.save_history")}
          onToggle={() => save({ save_history: !prefs.save_history })}
        />
      </SettingRow>
      <div className="flex flex-wrap items-center gap-2 pt-1">
        {active ? (
          <button type="button" className="vd-btn" disabled={busy} onClick={stop}>
            <Square size={13} /> {busy ? t("live_captions.stopping") : t("live_captions.stop")}
          </button>
        ) : (
          <button type="button" className="vd-btn-cta" disabled={busy} onClick={start}>
            <Play size={13} /> {busy ? t("live_captions.starting") : t("live_captions.start")}
          </button>
        )}
        <span className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
          {active
            ? `${t("live_captions.active")} · ${
                activeSource === "mic" ? t("overview.mic") : t("overview.system")
              }`
            : t("live_captions.inactive")}
        </span>
      </div>
      <p className="text-[11px] m-0" style={{ color: "var(--vd-muted)" }}>
        {t("live_captions.offline_note")}
      </p>
      {error && (
        <p className="text-[11px] m-0" role="alert" style={{ color: "var(--vd-danger)" }}>
          {error}
        </p>
      )}
    </SettingsCard>
  );
}
