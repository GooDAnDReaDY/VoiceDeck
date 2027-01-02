import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import {
  ArrowLeftRight,
  ChevronDown,
  ChevronUp,
  ClipboardPaste,
  Keyboard,
  Languages,
  Mic,
  SlidersHorizontal,
  Volume2,
  X,
} from "lucide-react";
import { Segmented, Switch, useSettingRowLabel } from "./UiControls";
import { AdvancedCard, SettingRow, SettingsCard } from "./SettingsPrimitives";
import { LiveCaptionsCard } from "./LiveCaptionsCard";
import type { DeviceInfo, HotkeyConfig, LanguagePrefs } from "../types";
import type { useVoiceDeck } from "../hooks/useVoiceDeck";

type DeckState = ReturnType<typeof useVoiceDeck>;

const TARGET_LANGS = ["en", "ru", "de", "fr", "es", "it", "pt", "pl", "tr", "uk", "zh", "ja", "ko"];
const DICTATION_LANGS = ["ru", "en", "uk", "de", "fr", "es", "it", "pt", "pl", "tr", "zh", "ja", "ko"];

// Single keys without modifiers are limited to non-typing keys (#401), so a
// USB pedal (F9, F12, Scroll Lock, Caps Lock) can drive dictation without a
// chord while a stray letter never becomes a global shortcut.
const SINGLE_KEY_RE = /^(f([1-9]|1[0-9]|2[0-4])|capslock|scrolllock|numlock|pause|printscreen|space|fn)$/;


const HOTKEY_ROLE_KEYS = [
  "transcribe",
  "cancel",
  "postprocess",
  "translate",
  "paste_last",
  "live_captions",
  "edit",
  "undo",
  "translate_selection",
  "command",
  "search",
  "pause",
] as const;

const HOTKEY_MOD_ALIASES: Record<string, [string, number]> = {
  ctrl: ["c", 0],
  control: ["c", 0],
  lctrl: ["c", 1],
  ctrlleft: ["c", 1],
  leftctrl: ["c", 1],
  rctrl: ["c", 2],
  ctrlright: ["c", 2],
  rightctrl: ["c", 2],
  shift: ["s", 0],
  lshift: ["s", 1],
  shiftleft: ["s", 1],
  leftshift: ["s", 1],
  rshift: ["s", 2],
  shiftright: ["s", 2],
  rightshift: ["s", 2],
  alt: ["a", 0],
  option: ["a", 0],
  lalt: ["a", 1],
  altleft: ["a", 1],
  leftalt: ["a", 1],
  ralt: ["a", 2],
  altright: ["a", 2],
  rightalt: ["a", 2],
  altgr: ["a", 2],
  super: ["w", 0],
  win: ["w", 0],
  cmd: ["w", 0],
  command: ["w", 0],
  meta: ["w", 0],
};

function parseComboForConflict(combo: string): { key: string; mods: [string, number][] } | null {
  const tokens = combo.split("+").map((token) => token.trim()).filter(Boolean);
  if (tokens.length === 0) return null;
  const key = tokens[tokens.length - 1].toLowerCase();
  const mods: [string, number][] = [];
  for (const token of tokens.slice(0, -1)) {
    const pair = HOTKEY_MOD_ALIASES[token.toLowerCase()];
    if (!pair) return null;
    mods.push(pair);
  }
  mods.sort((a, b) => a[0].localeCompare(b[0]));
  return { key, mods };
}

function combosConflict(a: string, b: string): boolean {
  const left = a.trim();
  const right = b.trim();
  if (!left || !right) return false;
  if (left.toLowerCase() === right.toLowerCase()) return true;
  const pa = parseComboForConflict(left);
  const pb = parseComboForConflict(right);
  if (!pa || !pb || pa.key !== pb.key || pa.mods.length !== pb.mods.length) return false;
  for (let i = 0; i < pa.mods.length; i += 1) {
    const [ka, sa] = pa.mods[i];
    const [kb, sb] = pb.mods[i];
    if (ka !== kb) return false;
    if (sa !== 0 && sb !== 0 && sa !== sb) return false;
  }
  return true;
}

function conflictsWithOtherRole(hotkey: HotkeyConfig, role: string, combo: string): boolean {
  return HOTKEY_ROLE_KEYS.some((other) => {
    if (other === role) return false;
    const value = (hotkey as unknown as Record<string, unknown>)[other];
    return typeof value === "string" && combosConflict(combo, value);
  });
}

type HotkeyRole = (typeof HOTKEY_ROLE_KEYS)[number];
type CapturableRole = Exclude<HotkeyRole, "pause">;

/** One shortcut row: the capture button, a Reset-to-default button and, for
 * optional shortcuts, a Clear button that frees the combination. */
function HotkeyRow({
  role,
  label,
  hint,
  hidden,
  clearable,
  value,
  capturing,
  onCapture,
  onReset,
  onClear,
  onFn,
}: {
  role: CapturableRole;
  label: string;
  hint: string;
  hidden?: boolean;
  clearable: boolean;
  value: string;
  capturing: CapturableRole | null;
  onCapture: (role: CapturableRole) => void;
  onReset: () => void;
  onClear: () => void;
  onFn?: () => void;
}) {
  const { t } = useTranslation();
  const active = capturing === role;
  return (
    <SettingRow label={label} hint={hint} hidden={hidden}>
      <div className="flex items-center gap-1">
        <button
          type="button"
          onClick={() => onCapture(role)}
          className="vd-btn mono font-semibold min-w-[118px] justify-center"
          style={
            active
              ? { borderColor: "var(--vd-accent)", color: "var(--vd-accent-text)" }
              : undefined
          }
        >
          {active ? t("general.press_keys") : value}
        </button>
        {active && onFn && (
          <button
            type="button"
            className="vd-btn px-2"
            title="Fn (macOS)"
            onClick={onFn}
          >
            Fn
          </button>
        )}
        <button
          type="button"
          className="vd-btn px-2"
          title={t("general.hotkey_reset")}
          aria-label={`${t("general.hotkey_reset")} ${label}`}
          onClick={onReset}
        >
          ↺
        </button>
        {clearable && (
          <button
            type="button"
            className="vd-btn px-2"
            title={t("general.hotkey_clear")}
            aria-label={`${t("general.hotkey_clear")} ${label}`}
            onClick={onClear}
          >
            ×
          </button>
        )}
      </div>
    </SettingRow>
  );
}

function clampNumber(raw: string, min: number, max: number, fallback: number): number {
  const value = Number(raw);
  if (!Number.isFinite(value)) return fallback;
  return Math.min(max, Math.max(min, value));
}

/** Edit as a local draft and clamp only on blur/Enter so typing "0.7" works. */
function NumberInput({
  value,
  min,
  max,
  step,
  className,
  disabled,
  "aria-label": ariaLabel,
  onCommit,
}: {
  value: number;
  min: number;
  max: number;
  step?: number;
  className?: string;
  disabled?: boolean;
  "aria-label"?: string;
  onCommit: (value: number) => void;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  const rowLabel = useSettingRowLabel();
  return (
    <input
      type="number"
      min={min}
      max={max}
      step={step}
      className={className}
      disabled={disabled}
      aria-label={ariaLabel || rowLabel}
      value={draft ?? String(value)}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={(e) => {
        onCommit(clampNumber(e.target.value, min, max, value));
        setDraft(null);
      }}
      onKeyDown={(e) => {
        if (e.key === "Enter") e.currentTarget.blur();
      }}
    />
  );
}

export function InputOutputTab({
  deck,
  onOpenComponents,
  simple = false,
}: {
  deck: DeckState;
  onOpenComponents?: () => void;
  simple?: boolean;
}) {
  const { t, hotkey, saveHotkey, mics, audio, saveAudio, output, saveOutput, writing, saveWriting } = deck;
  const [capturing, setCapturing] = useState<CapturableRole | null>(null);
  const [hotkeyDefaults, setHotkeyDefaults] = useState<HotkeyConfig | null>(null);
  const [caps, setCaps] = useState<{
    platform?: string;
    mouse_button?: boolean;
    hold_space_mute?: boolean;
  } | null>(null);
  const [captureNotice, setCaptureNotice] = useState("");
  const [language, setLanguage] = useState<LanguagePrefs | null>(null);
  const [detectorBusy, setDetectorBusy] = useState(false);
  const [detectorError, setDetectorError] = useState("");
  const detectorStartedAt = useRef(0);
  const captureMods = useRef<Set<string>>(new Set());
  const [outputs, setOutputs] = useState<DeviceInfo[]>([]);
  const [endWordsText, setEndWordsText] = useState("");
  const [endWordsStatus, setEndWordsStatus] = useState("");
  const endWordsTouched = useRef(false);
  // Punto Switcher rewrites text typed character by character (#683); the
  // insertion card tells the user when it is running.
  const [puntoSwitcher, setPuntoSwitcher] = useState(false);
  // Optional shortcuts another program occupies (#681): shown inline in the
  // hotkeys card instead of a toast at launch.
  const [optionalUnavailable, setOptionalUnavailable] = useState<
    { role: string; combo: string }[]
  >([]);

  const formatEndWords = (map: Record<string, string[]>) =>
    Object.entries(map ?? {})
      .map(([lang, words]) => `${lang}: ${words.join(", ")}`)
      .join("\n");

  useEffect(() => {
    invoke<{ platform?: string; mouse_button?: boolean; hold_space_mute?: boolean }>("platform_caps")
      .then(setCaps)
      .catch(() => {});
  }, []);

  useEffect(() => {
    invoke<boolean>("punto_switcher_detected")
      .then((detected) => setPuntoSwitcher(!!detected))
      .catch(() => {});
  }, []);

  useEffect(() => {
    const load = () =>
      invoke<{ optional_unavailable?: { role: string; combo: string }[] }>("get_hotkey_status")
        .then((status) => setOptionalUnavailable(status?.optional_unavailable ?? []))
        .catch(() => {});
    load();
    const un = listen("hotkey-status", load);
    return () => {
      void un.then((unlisten) => unlisten());
    };
  }, []);

  useEffect(() => {
    let alive = true;
    invoke<Record<string, string[]>>("get_end_words")
      .then((map) => {
        if (!alive || endWordsTouched.current) return;
        setEndWordsText(formatEndWords(map));
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, []);

  const saveEndWords = () => {
    // Blurring an untouched field must not overwrite end words with an empty
    // map before get_end_words has loaded (or after it failed).
    if (!endWordsTouched.current) return;
    const map: Record<string, string[]> = {};
    const invalid: string[] = [];
    endWordsText.split(/\r?\n/).forEach((rawLine, index) => {
      const line = rawLine.trim();
      if (!line) return;
      const separator = line.indexOf(":");
      const lang = separator > 0 ? line.slice(0, separator).trim().toLowerCase() : "";
      const words =
        separator > 0
          ? line
              .slice(separator + 1)
              .split(",")
              .map((word) => word.trim())
              .filter(Boolean)
          : [];
      if (!/^[a-z-]{1,8}$/.test(lang) || words.length === 0) {
        invalid.push(String(index + 1));
        return;
      }
      map[lang] = [...(map[lang] ?? []), ...words];
    });
    if (invalid.length > 0) {
      setEndWordsStatus(t("general.end_words_invalid", { lines: invalid.join(", ") }));
      return;
    }
    invoke<Record<string, string[]>>("set_end_words", { endWords: map })
      .then((clean) => {
        endWordsTouched.current = false;
        setEndWordsText(formatEndWords(clean ?? map));
        setEndWordsStatus(t("general.end_words_saved"));
      })
      .catch((error) => setEndWordsStatus(String(error)));
  };

  useEffect(() => {
    let alive = true;
    invoke<DeviceInfo[]>("list_output_devices")
      .then((v) => alive && setOutputs(v))
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, []);

  useEffect(() => {
    let alive = true;
    const load = () =>
      invoke<LanguagePrefs>("get_language_prefs")
        .then((v) => alive && setLanguage(v))
        .catch(() => {});
    load();
    const listener = listen("settings-changed", load);
    return () => {
      alive = false;
      void listener.then((off) => off());
    };
  }, []);

  useEffect(() => {
    if (!detectorBusy) return;
    const id = window.setInterval(() => {
      invoke<LanguagePrefs>("get_language_prefs")
        .then((v) => {
          setLanguage(v);
          if (v.detector_installed) {
            setDetectorError("");
            setDetectorBusy(false);
          } else if (Date.now() - detectorStartedAt.current > 5 * 60_000) {
            setDetectorError(t("general.detector_timeout"));
            setDetectorBusy(false);
          }
        })
        .catch(() => {});
    }, 2000);
    return () => window.clearInterval(id);
  }, [detectorBusy, t]);

  // The private-apps field edits a draft: splitting on every keystroke
  // would swallow the comma before the next entry is typed.
  const [appsDraft, setAppsDraft] = useState<string | null>(null);
  const [fallbackAppDraft, setFallbackAppDraft] = useState<string | null>(null);
  const [insertionWhitelistDraft, setInsertionWhitelistDraft] = useState<string | null>(null);

  const lang = language ?? {
    dictation_language: output?.dictation_language ?? "auto",
    policy: "when_needed" as const,
    window_secs: 5,
    spoken_languages: [] as string[],
    chinese_script: "simplified" as const,
    detector_installed: false,
  };

  const saveLanguage = (patch: Partial<LanguagePrefs>) => {
    const persist = (base: LanguagePrefs) => {
      const next = { ...base, ...patch };
      setLanguage(next);
      invoke("set_language_prefs", {
        dictation_language: next.dictation_language,
        policy: next.policy,
        window_secs: next.window_secs,
        spoken_languages: next.spoken_languages,
        chinese_script: next.chinese_script,
      }).catch(() => {});
    };
    if (!language) {
      // Do not drop the click silently when the prefs request is still in
      // flight; merge it onto the loaded values instead of defaults.
      invoke<LanguagePrefs>("get_language_prefs")
        .then(persist)
        .catch(() => {});
      return;
    }
    persist(language);
  };

  const toggleSpoken = (code: string) => {
    const active = lang.spoken_languages.includes(code);
    saveLanguage({
      spoken_languages: active
        ? lang.spoken_languages.filter((c) => c !== code)
        : [...lang.spoken_languages, code],
    });
  };

  const installDetector = async () => {
    setDetectorError("");
    detectorStartedAt.current = Date.now();
    setDetectorBusy(true);
    try {
      await invoke("download_model", { id: "lang-id-voxlingua107" });
    } catch (e) {
      setDetectorBusy(false);
      setDetectorError(String(e));
    }
  };

  useEffect(() => {
    invoke<HotkeyConfig>("get_hotkey_defaults")
      .then((defaults) => setHotkeyDefaults(defaults))
      .catch(() => {});
  }, []);

  const assignHotkey = (role: string, combo: string) => {
    if (!hotkey) return;
    if (conflictsWithOtherRole(hotkey, role, combo)) {
      setCaptureNotice(t("general.hotkey_duplicate"));
      return;
    }
    setCaptureNotice("");
    saveHotkey({ ...hotkey, [role]: combo } as HotkeyConfig);
  };

  const resetHotkeyRole = (role: CapturableRole) => {
    if (!hotkey || !hotkeyDefaults) return;
    const value = (hotkeyDefaults[role] as string | undefined) ?? "";
    assignHotkey(role, value);
  };

  const clearHotkeyRole = (role: CapturableRole) => {
    if (!hotkey) return;
    assignHotkey(role, "");
  };

  const resetAllHotkeys = () => {
    if (!hotkey || !hotkeyDefaults) return;
    setCaptureNotice("");
    // Reset only the shortcut strings: mode, hold_threshold_ms, cancel_mode
    // and mouse_button are behaviour settings the user chose separately.
    const current = hotkey as unknown as Record<string, unknown>;
    const defaults = hotkeyDefaults as unknown as Record<string, unknown>;
    const next: Record<string, unknown> = { ...current };
    for (const role of HOTKEY_ROLE_KEYS) {
      next[role] = typeof defaults[role] === "string" ? defaults[role] : "";
    }
    saveHotkey(next as unknown as HotkeyConfig);
  };

  // While a hotkey is being captured, global shortcuts and hooks are
  // suspended so pressing the current dictation, picker or other combination
  // reaches the capture handler instead of starting a recording or opening a
  // window. Resumed on capture end, window blur or unmount.
  const captureActive = capturing !== null;
  useEffect(() => {
    if (!captureActive) return;
    invoke("set_hotkey_capture", { active: true }).catch(() => {});
    return () => {
      invoke("set_hotkey_capture", { active: false }).catch(() => {});
    };
  }, [captureActive]);

  useEffect(() => {
    if (!capturing || !hotkey) return;
    setCaptureNotice("");
    captureMods.current.clear();
    const modifierCodes = [
      "ControlLeft",
      "ControlRight",
      "ShiftLeft",
      "ShiftRight",
      "AltLeft",
      "AltRight",
      "MetaLeft",
      "MetaRight",
    ];
    const onKey = (e: KeyboardEvent) => {
      e.preventDefault();
      const target = capturing;
      const hasModifier = e.ctrlKey || e.altKey || e.shiftKey || e.metaKey;
      // Pressing plain Escape while capturing the cancel shortcut resets it
      // to the default instead of closing the capture.
      if (target === "cancel" && e.key === "Escape" && !hasModifier && hotkey) {
        captureMods.current.clear();
        setCapturing(null);
        assignHotkey("cancel", "escape");
        return;
      }
      if (e.key === "Escape" || !hotkey) {
        captureMods.current.clear();
        setCapturing(null);
        return;
      }
      // Remember which side of each modifier is held so the combo can use
      // lctrl/rctrl/lshift/rshift/lalt/ralt (#476).
      if (modifierCodes.includes(e.code)) {
        captureMods.current.add(e.code);
        return;
      }
      // A modifier alone is not a shortcut: keep listening instead of storing
      // "ctrl+control" (audit 0.1.113) or dropping the capture — a real chord
      // always delivers the modifier keydown before the main key.
      if (["Control", "Shift", "Alt", "Meta"].includes(e.key)) {
        return;
      }
      const key = e.key === " " ? "space" : e.key.toLowerCase();
      if (key === "fn" && target !== "transcribe") {
        setCaptureNotice(t("general.hotkey_single_key_hint"));
        return;
      }
      const held = captureMods.current;
      const sideToken = (
        pressed: boolean,
        left: string,
        right: string,
        leftToken: string,
        rightToken: string,
        generic: string,
      ): string | null => {
        if (!pressed) return null;
        const hasLeft = held.has(left);
        const hasRight = held.has(right);
        if (hasRight && !hasLeft) return rightToken;
        if (hasLeft && !hasRight) return leftToken;
        return generic;
      };
      const mods = [
        sideToken(e.ctrlKey, "ControlLeft", "ControlRight", "lctrl", "rctrl", "ctrl"),
        sideToken(e.altKey, "AltLeft", "AltRight", "lalt", "ralt", "alt"),
        sideToken(e.shiftKey, "ShiftLeft", "ShiftRight", "lshift", "rshift", "shift"),
        e.metaKey && "super",
      ].filter(Boolean) as string[];
      // Single keys without a modifier are limited to non-typing keys (#401:
      // USB pedals emulate F9, F12, Scroll Lock or Caps Lock). Keep listening
      // so a bare letter can never become a global shortcut.
      if (mods.length === 0 && !SINGLE_KEY_RE.test(key)) {
        setCaptureNotice(t("general.hotkey_single_key_hint"));
        return;
      }
      captureMods.current.clear();
      setCapturing(null);
      const combo = [...mods, key].join("+");
      assignHotkey(target, combo);
    };
    const onKeyUp = (e: KeyboardEvent) => {
      captureMods.current.delete(e.code);
    };
    const onBlur = () => {
      captureMods.current.clear();
      setCapturing(null);
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("keyup", onKeyUp);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("keyup", onKeyUp);
      window.removeEventListener("blur", onBlur);
    };
  }, [capturing, hotkey, saveHotkey, t]);

  const hotkeyRows: {
    role: CapturableRole;
    label: string;
    hint: string;
    hidden?: boolean;
    clearable: boolean;
  }[] = [
    {
      role: "transcribe",
      label: t("general.record"),
      hint: t("general.hint_record"),
      clearable: false,
    },
    {
      role: "cancel",
      label: t("general.cancel_shortcut"),
      hint: t("general.hint_cancel_shortcut"),
      hidden: simple,
      clearable: false,
    },
    {
      role: "postprocess",
      label: t("general.record_postprocess"),
      hint: t("general.hint_record_postprocess"),
      clearable: true,
    },
    {
      role: "paste_last",
      label: t("general.paste_last"),
      hint: t("general.hint_paste_last"),
      clearable: true,
    },
    {
      role: "live_captions",
      label: t("live_captions.hotkey"),
      hint: t("live_captions.hint_hotkey"),
      hidden: simple,
      clearable: true,
    },
    {
      role: "translate",
      label: t("general.record_translate"),
      hint: t("general.hint_record_translate"),
      hidden: simple,
      clearable: true,
    },
    {
      role: "edit",
      label: t("general.edit_selection"),
      hint: t("general.hint_edit_selection"),
      hidden: simple,
      clearable: true,
    },
    {
      role: "translate_selection",
      label: t("general.translate_selection"),
      hint: t("general.hint_translate_selection"),
      hidden: simple,
      clearable: true,
    },
    {
      role: "undo",
      label: t("general.undo_last"),
      hint: t("general.hint_undo_last"),
      hidden: simple,
      clearable: true,
    },
    {
      role: "command",
      label: t("general.command_mode"),
      hint: t("general.hint_command_mode"),
      hidden: simple,
      clearable: true,
    },
    {
      role: "search",
      label: t("general.search_hotkey"),
      hint: t("general.hint_search_hotkey"),
      hidden: simple,
      clearable: true,
    },
  ];

  const submitValue = !output?.auto_submit
    ? "off"
    : output.auto_submit_key === "ctrl_enter"
      ? "ctrl_enter"
      : "enter";

  const micPriority = audio?.mic_priority ?? [];
  const spareMics = mics.filter(
    (d) => d.name !== audio?.mic_device && !micPriority.includes(d.name),
  );

  const movePriority = (index: number, delta: number) => {
    const target = index + delta;
    if (target < 0 || target >= micPriority.length) return;
    const next = [...micPriority];
    [next[index], next[target]] = [next[target], next[index]];
    saveAudio({ mic_priority: next });
  };

  return (
    <div className="space-y-4">
      <div>
        <h1 className="text-lg font-bold tracking-tight m-0">{t("nav.io")}</h1>
        <p className="vd-io-subtitle">{t("general.io_subtitle")}</p>
      </div>

      <div className="grid grid-cols-1 md:grid-cols-2 gap-4 items-start">
        <div className="contents md:flex md:min-w-0 md:flex-col md:gap-4">
          <SettingsCard icon={Keyboard} title={t("general.hotkey")} className="order-1 md:order-none">
            {hotkeyRows.map((row) => {
              const value =
                row.role === "transcribe"
                  ? hotkey?.transcribe ?? "ctrl+space"
                  : row.role === "cancel"
                    ? hotkey?.cancel || "escape"
                    : (hotkey?.[row.role] as string | undefined) || "—";
              return (
                <HotkeyRow
                  key={row.role}
                  role={row.role}
                  label={row.label}
                  hint={row.hint}
                  hidden={row.hidden}
                  clearable={row.clearable}
                  value={value}
                  capturing={capturing}
                  onCapture={setCapturing}
                  onReset={() => resetHotkeyRole(row.role)}
                  onClear={() => clearHotkeyRole(row.role)}
                  onFn={
                    caps?.platform === "macos" && row.role === "transcribe"
                      ? () => {
                          setCapturing(null);
                          assignHotkey("transcribe", "fn");
                        }
                      : undefined
                  }
                />
              );
            })}

            {optionalUnavailable.length > 0 && (
              <p
                className="text-[11px] m-0 px-1"
                style={{ color: "var(--vd-danger)" }}
                role="status"
                data-testid="hotkey-optional-unavailable"
              >
                {t("general.hotkey_optional_unavailable", {
                  list: optionalUnavailable
                    .map((item) => {
                      const row = hotkeyRows.find((r) => r.role === item.role);
                      return `${row?.label ?? item.role} (${item.combo})`;
                    })
                    .join(", "),
                })}
              </p>
            )}

            <SettingRow label={t("general.mode")} hint={t("general.hint_mode")}>
              <Segmented
                value={hotkey?.mode ?? "hold_or_toggle"}
                options={[
                  { value: "push_to_talk", label: t("general.mode_ptt") },
                  { value: "toggle", label: t("general.mode_toggle") },
                  { value: "hold_or_toggle", label: t("general.mode_hold") },
                ]}
                onChange={(mode) => hotkey && saveHotkey({ ...hotkey, mode })}
              />
            </SettingRow>

            <SettingRow label={t("general.cancel_mode")} hint={t("general.hint_cancel_mode")}>
              <Segmented
                value={(hotkey?.cancel_mode ?? "instant") as "instant" | "double" | "off"}
                options={[
                  { value: "instant", label: t("general.cancel_mode_instant") },
                  { value: "double", label: t("general.cancel_mode_double") },
                  { value: "off", label: t("general.cancel_mode_off") },
                ]}
                onChange={(cancel_mode) => hotkey && saveHotkey({ ...hotkey, cancel_mode })}
              />
            </SettingRow>

            <SettingRow
              label={t("general.mouse_button")}
              hidden={simple || caps?.mouse_button !== true}
              hint={t("general.hint_mouse")}
            >
              <Segmented
                value={(hotkey?.mouse_button ?? "none") as "none" | "x1" | "x2" | "middle"}
                options={[
                  { value: "none", label: t("general.mouse_none") },
                  { value: "x1", label: "X1" },
                  { value: "x2", label: "X2" },
                  { value: "middle", label: t("general.mouse_middle") },
                ]}
                onChange={(mouse_button) => hotkey && saveHotkey({ ...hotkey, mouse_button })}
              />
            </SettingRow>

            <div className="flex justify-end pt-1">
              <button
                type="button"
                className="vd-btn text-[11px]"
                disabled={!hotkey || !hotkeyDefaults}
                onClick={resetAllHotkeys}
              >
                {t("general.hotkey_reset_all")}
              </button>
            </div>

            {captureNotice && (
              <p className="text-[11px] m-0 px-1" style={{ color: "var(--vd-danger)" }} role="alert">
                {captureNotice}
              </p>
            )}
          </SettingsCard>
          <SettingsCard icon={ClipboardPaste} title={t("general.card_paste")} className="order-3 md:order-none">
            <SettingRow
              label={t("general.paste_method")}
              hint={t("general.hint_paste_method")}
              note={
                (output?.paste_method ?? "clipboard") === "direct" && puntoSwitcher ? (
                  <span data-testid="punto-switcher-hint" role="status">
                    {t("general.hint_punto_switcher")}
                  </span>
                ) : undefined
              }
            >
              <Segmented
                value={(output?.paste_method ?? "clipboard") as "clipboard" | "direct"}
                options={[
                  { value: "clipboard", label: t("general.paste_clipboard") },
                  { value: "direct", label: t("general.paste_direct") },
                ]}
                onChange={(paste_method) => saveOutput({ paste_method })}
              />
            </SettingRow>

            <SettingRow label={t("general.copy_only")} hint={t("general.hint_copy_only")}>
              <Switch label={t("general.copy_only")}
                checked={!!output?.copy_only}
                onToggle={() => saveOutput({ copy_only: !output?.copy_only })}
              />
            </SettingRow>

            <SettingRow
              label={t("general.preview_before_insert")}
              hint={t("general.hint_preview_before_insert")}
            >
              <Switch
                checked={!!writing?.preview_before_insert}
                label={t("general.preview_before_insert")}
                onToggle={() =>
                  saveWriting({ preview_before_insert: !(writing?.preview_before_insert ?? false) })
                }
              />
            </SettingRow>

            <SettingRow label={t("general.streaming_dictation")} hint={t("general.hint_streaming")}>
              <Switch label={t("general.streaming_dictation")}
                checked={!!output?.streaming_dictation}
                onToggle={() =>
                  saveOutput({
                    streaming_dictation: !(output?.streaming_dictation ?? false),
                    auto_submit: false,
                  })
                }
              />
            </SettingRow>

            <SettingRow label={t("general.live_editor")} hint={t("general.hint_live_editor")}>
              <Switch
                checked={!!writing?.live_editor}
                label={t("general.live_editor")}
                onToggle={() => saveWriting({ live_editor: !(writing?.live_editor ?? false) })}
              />
            </SettingRow>

            <SettingRow
              label={t("general.reconcile_tail_words")}
              hidden={simple || !writing?.live_editor}
              hint={t("general.hint_reconcile_tail_words")}
            >
              <NumberInput
                min={1}
                max={12}
                step={1}
                className="vd-input mono w-20 text-right"
                value={writing?.reconcile_tail_words ?? 6}
                onCommit={(reconcile_tail_words) => saveWriting({ reconcile_tail_words })}
              />
            </SettingRow>

            <SettingRow label={t("general.auto_submit")} hint={t("general.hint_auto_submit")}>
              {output?.streaming_dictation ? (
                <span className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
                  {t("general.off")} · {t("general.streaming_no_submit")}
                </span>
              ) : (
                <Segmented
                  value={submitValue as "off" | "enter" | "ctrl_enter"}
                  options={[
                    { value: "off", label: t("general.off") },
                    { value: "enter", label: t("general.enter") },
                    { value: "ctrl_enter", label: t("general.ctrl_enter") },
                  ]}
                  onChange={(k) =>
                    saveOutput({
                      auto_submit: k !== "off",
                      auto_submit_key: k === "off" ? output?.auto_submit_key ?? "enter" : k,
                    })
                  }
                />
              )}
            </SettingRow>

            <SettingRow label={t("general.paste_delay")} hidden={simple} hint={t("general.hint_paste_delay")}>
              <NumberInput
                min={0}
                max={1000}
                step={50}
                className="vd-input mono w-24 text-right"
                value={output?.paste_delay_ms ?? 0}
                onCommit={(paste_delay_ms) => saveOutput({ paste_delay_ms })}
              />
            </SettingRow>

            <SettingRow label={t("general.clipboard_handling")} hidden={simple} hint={t("general.hint_clipboard")}>
              <Segmented
                value={(output?.clipboard_handling ?? "restore") as "restore" | "leave"}
                options={[
                  { value: "restore", label: t("general.clipboard_restore") },
                  { value: "leave", label: t("general.clipboard_leave") },
                ]}
                onChange={(clipboard_handling) => saveOutput({ clipboard_handling })}
              />
            </SettingRow>

            <SettingRow
              label={t("general.paste_fallback_app")}
              hidden={simple}
              hint={t("general.hint_paste_fallback_app")}
            >
              <input
                type="text"
                className="vd-input mono w-44"
                aria-label={t("general.paste_fallback_app")}
                placeholder={t("general.paste_fallback_placeholder")}
                value={fallbackAppDraft ?? output?.paste_fallback_app ?? ""}
                onChange={(e) => setFallbackAppDraft(e.target.value)}
                onBlur={() => {
                  if (fallbackAppDraft === null) return;
                  const next = fallbackAppDraft.trim();
                  if (next !== (output?.paste_fallback_app ?? "")) {
                    saveOutput({ paste_fallback_app: next });
                  }
                  setFallbackAppDraft(null);
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter") e.currentTarget.blur();
                }}
              />
            </SettingRow>

            <SettingRow
              label={t("general.insertion_verify_after_write")}
              hidden={simple}
              hint={t("general.hint_insertion_verify_after_write")}
            >
              <Switch
                checked={output?.insertion_verify_after_write ?? true}
                label={t("general.insertion_verify_after_write")}
                onToggle={() =>
                  saveOutput({
                    insertion_verify_after_write: !(output?.insertion_verify_after_write ?? true),
                  })
                }
              />
            </SettingRow>

            <SettingRow
              label={t("general.insertion_fallback")}
              hidden={simple}
              hint={t("general.hint_insertion_fallback")}
            >
              <Segmented
                value={(output?.insertion_on_unverifiable ?? "clipboard") as "panel" | "clipboard" | "block"}
                options={[
                  { value: "panel", label: t("general.insertion_fallback_panel") },
                  { value: "clipboard", label: t("general.insertion_fallback_clipboard") },
                  { value: "block", label: t("general.insertion_fallback_block") },
                ]}
                onChange={(insertion_on_unverifiable) =>
                  saveOutput({ insertion_on_unverifiable })
                }
              />
            </SettingRow>

            <SettingRow
              label={t("general.insertion_whitelist")}
              hidden={simple}
              hint={t("general.hint_insertion_whitelist")}
            >
              <input
                type="text"
                className="vd-input mono w-44"
                aria-label={t("general.insertion_whitelist")}
                placeholder={t("general.placeholder_insertion_whitelist")}
                value={insertionWhitelistDraft ?? output?.insertion_whitelist ?? ""}
                onChange={(e) => setInsertionWhitelistDraft(e.target.value)}
                onBlur={() => {
                  if (insertionWhitelistDraft === null) return;
                  const next = insertionWhitelistDraft.trim();
                  if (next !== (output?.insertion_whitelist ?? "")) {
                    saveOutput({ insertion_whitelist: next });
                  }
                  setInsertionWhitelistDraft(null);
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter") e.currentTarget.blur();
                }}
              />
            </SettingRow>

            <SettingRow label={t("general.trailing_space")} hint={t("general.hint_trailing_space")}>
              <Switch label={t("general.trailing_space")}
                checked={!!writing?.trailing_space}
                onToggle={() => saveWriting({ trailing_space: !(writing?.trailing_space ?? false) })}
              />
            </SettingRow>
            <SettingRow label={t("general.final_period")} hint={t("general.hint_final_period")}>
              <Switch label={t("general.final_period")}
                checked={!!writing?.final_period}
                onToggle={() => saveWriting({ final_period: !(writing?.final_period ?? false) })}
              />
            </SettingRow>
            <SettingRow label={t("general.sentence_newline")} hint={t("general.hint_sentence_newline")}>
              <Switch label={t("general.sentence_newline")}
                checked={!!writing?.sentence_newline}
                onToggle={() => saveWriting({ sentence_newline: !(writing?.sentence_newline ?? false) })}
              />
            </SettingRow>
            <SettingRow label={t("general.auto_capitalize")} hint={t("general.hint_auto_capitalize")}>
              <Switch label={t("general.auto_capitalize")}
                checked={!!writing?.auto_capitalize}
                onToggle={() => saveWriting({ auto_capitalize: !(writing?.auto_capitalize ?? false) })}
              />
            </SettingRow>
            <SettingRow label={t("general.yo_to_e")} hint={t("general.hint_yo_to_e")} hidden={simple}>
              <Switch
                checked={!!writing?.yo_to_e}
                onToggle={() => saveWriting({ yo_to_e: !(writing?.yo_to_e ?? false) })}
                label={t("general.yo_to_e")}
              />
            </SettingRow>
            <SettingRow
              label={t("general.number_style")}
              hint={t("general.hint_number_style")}
              hidden={simple}
            >
              <Segmented
                value={(writing?.number_style ?? "as_spoken") as "as_spoken" | "digits" | "words"}
                options={[
                  { value: "as_spoken", label: t("general.number_as_spoken") },
                  { value: "digits", label: t("general.number_digits") },
                  { value: "words", label: t("general.number_words") },
                ]}
                onChange={(number_style) => saveWriting({ number_style })}
              />
            </SettingRow>
            <SettingRow
              label={t("general.profanity_filter")}
              hint={t("general.hint_profanity_filter")}
              hidden={simple}
            >
              <Switch
                checked={!!writing?.profanity_filter}
                label={t("general.profanity_filter")}
                onToggle={() =>
                  saveWriting({ profanity_filter: !(writing?.profanity_filter ?? false) })
                }
              />
            </SettingRow>
          </SettingsCard>
          <SettingsCard icon={Languages} title={t("general.card_language")} className="order-5 md:order-none">
            <SettingRow
              label={t("general.dictation_language")}
              hint={t("general.hint_dictation_language")}
            >
              <select
                className="vd-input mono w-28"
                value={lang.dictation_language}
                onChange={(e) => saveLanguage({ dictation_language: e.target.value })}
              >
                <option value="auto">{t("general.auto")}</option>
                {DICTATION_LANGS.map((l) => (
                  <option key={l} value={l}>
                    {l.toUpperCase()}
                  </option>
                ))}
              </select>
            </SettingRow>

            {lang.dictation_language === "zh" && (
              <SettingRow
                label={t("general.chinese_script")}
                hint={t("general.hint_chinese_script")}
                stacked
              >
                <Segmented
                  value={lang.chinese_script}
                  options={[
                    { value: "simplified", label: t("general.chinese_simplified") },
                    { value: "traditional", label: t("general.chinese_traditional") },
                  ]}
                  onChange={(chinese_script) =>
                    saveLanguage({ chinese_script: chinese_script as "simplified" | "traditional" })
                  }
                />
              </SettingRow>
            )}

            <SettingRow label={t("general.language_detection")} hint={t("general.hint_detection")} stacked>
              <Segmented
                value={lang.policy}
                options={[
                  { value: "off", label: t("general.detection_off") },
                  { value: "when_needed", label: t("general.detection_when_needed") },
                  { value: "always", label: t("general.detection_always") },
                ]}
                onChange={(policy) =>
                  saveLanguage({ policy: policy as "off" | "when_needed" | "always" })
                }
              />
            </SettingRow>

            {lang.policy !== "off" && !lang.detector_installed && (
              <SettingRow label={t("general.detector_missing")} hint={t("general.hint_detector")}>
                <div className="flex flex-col items-end gap-1">
                  <button
                    type="button"
                    className="vd-btn"
                    disabled={detectorBusy}
                    onClick={() => void installDetector()}
                  >
                    {detectorBusy ? t("general.detector_installing") : t("general.detector_download")}
                  </button>
                  {detectorError && (
                    <span className="text-[10px]" style={{ color: "var(--vd-danger)" }}>
                      {detectorError}
                    </span>
                  )}
                </div>
              </SettingRow>
            )}
          </SettingsCard>
          <SettingsCard icon={ArrowLeftRight} title={t("general.card_translation")} className="order-7 md:order-none" hidden={simple}>
            <SettingRow label={t("general.translate_en")} hint={t("general.hint_translate_en")}>
              <Switch label={t("general.translate_en")}
                checked={!!output?.translate_to_english}
                onToggle={() => saveOutput({ translate_to_english: !output?.translate_to_english })}
              />
            </SettingRow>

            <SettingRow label={t("general.translate_style")} hint={t("general.hint_translate_style")} stacked>
              <Segmented
                value={(output?.translate_style ?? "neutral") as "neutral" | "formal" | "informal"}
                options={[
                  { value: "neutral", label: t("general.style_neutral") },
                  { value: "formal", label: t("general.style_formal") },
                  { value: "informal", label: t("general.style_informal") },
                ]}
                onChange={(translate_style) => saveOutput({ translate_style })}
              />
            </SettingRow>

            <SettingRow label={t("general.translate_pair")} hint={t("general.hint_translate_pair")}>
              <div className="flex items-center gap-1.5">
                <select
                  className="vd-input mono w-24"
                  disabled={!output?.translate_to_english}
                  value={output?.translate_from ?? "auto"}
                  onChange={(e) => saveOutput({ translate_from: e.target.value })}
                >
                  <option value="auto">{t("general.auto")}</option>
                  {TARGET_LANGS.map((l) => (
                    <option key={l} value={l}>
                      {l.toUpperCase()}
                    </option>
                  ))}
                </select>
                <span style={{ color: "var(--vd-muted)" }}>→</span>
                <select
                  className="vd-input mono w-24"
                  disabled={!output?.translate_to_english}
                  value={output?.translate_to ?? "en"}
                  onChange={(e) => saveOutput({ translate_to: e.target.value })}
                >
                  {TARGET_LANGS.map((l) => (
                    <option key={l} value={l}>
                      {l.toUpperCase()}
                    </option>
                  ))}
                </select>
              </div>
            </SettingRow>

            <SettingRow
              label={t("general.translate_selection_replace")}
              hint={t("general.hint_translate_selection_replace")}
            >
              <Switch
                checked={!!output?.translate_selection_replace}
                label={t("general.translate_selection_replace")}
                onToggle={() =>
                  saveOutput({
                    translate_selection_replace: !(output?.translate_selection_replace ?? false),
                  })
                }
              />
            </SettingRow>

            <SettingRow
              label={t("general.remote_translate_fallback")}
              hint={t("general.hint_remote_translate")}
            >
              <Switch label={t("general.remote_translate_fallback")}
                checked={!!output?.allow_remote_translate_fallback}
                onToggle={() =>
                  saveOutput({
                    allow_remote_translate_fallback: !(
                      output?.allow_remote_translate_fallback ?? false
                    ),
                  })
                }
              />
            </SettingRow>

            <div className="vd-card-footer">
              <p>{t("general.local_mt_hint")}</p>
              {onOpenComponents && (
                <button type="button" className="vd-btn" onClick={onOpenComponents}>
                  {t("general.open_components")}
                </button>
              )}
            </div>
          </SettingsCard>
        </div>
        <div className="contents md:flex md:min-w-0 md:flex-col md:gap-4">
          <SettingsCard icon={Mic} title={t("general.audio_input")} className="order-2 md:order-none">
            <SettingRow label={t("overview.kpi_source")} hint={t("general.hint_source")}>
              <Segmented
                value={(audio?.source ?? "mic") as "mic" | "system"}
                options={[
                  { value: "mic", label: t("overview.mic") },
                  { value: "system", label: t("overview.system") },
                ]}
                onChange={(source) => saveAudio({ source })}
              />
            </SettingRow>

            <SettingRow label={t("general.microphone")} hint={t("general.hint_mic")}>
              <select
                className="vd-input w-[190px] max-w-full"
                value={audio?.mic_device ?? ""}
                onChange={(e) => saveAudio({ mic_device: e.target.value || null })}
              >
                <option value="">{t("general.default_mic")}</option>
                {mics.map((d) => (
                  <option key={d.name} value={d.name}>
                    {d.name}
                  </option>
                ))}
              </select>
            </SettingRow>

            <SettingRow
              label={t("general.mic_priority")}
              hint={t("general.hint_mic_priority")}
              stacked
            >
              <div className="w-full space-y-1.5">
                {micPriority.length === 0 && (
                  <p className="text-[11px] m-0" style={{ color: "var(--vd-muted)" }}>
                    {t("general.mic_priority_empty")}
                  </p>
                )}
                {micPriority.map((name, i) => (
                  <div key={name} className="flex items-center gap-1.5">
                    <span
                      className="mono text-[11px] w-4 text-right shrink-0"
                      style={{ color: "var(--vd-muted)" }}
                    >
                      {i + 1}
                    </span>
                    <span className="flex-1 truncate text-[12px]" title={name}>
                      {name}
                    </span>
                    <button
                      type="button"
                      className="vd-btn px-1.5 py-0.5"
                      disabled={i === 0}
                      title={t("general.move_up")}
                      aria-label={t("general.move_up")}
                      onClick={() => movePriority(i, -1)}
                    >
                      <ChevronUp size={13} />
                    </button>
                    <button
                      type="button"
                      className="vd-btn px-1.5 py-0.5"
                      disabled={i === micPriority.length - 1}
                      title={t("general.move_down")}
                      aria-label={t("general.move_down")}
                      onClick={() => movePriority(i, 1)}
                    >
                      <ChevronDown size={13} />
                    </button>
                    <button
                      type="button"
                      className="vd-btn px-1.5 py-0.5"
                      title={t("general.remove")}
                      aria-label={t("general.remove")}
                      onClick={() =>
                        saveAudio({ mic_priority: micPriority.filter((_, j) => j !== i) })
                      }
                    >
                      <X size={13} />
                    </button>
                  </div>
                ))}
                {spareMics.length > 0 && (
                  <select
                    className="vd-input w-full"
                    value=""
                    onChange={(e) =>
                      e.target.value &&
                      saveAudio({ mic_priority: [...micPriority, e.target.value] })
                    }
                  >
                    <option value="">{t("general.mic_priority_add")}</option>
                    {spareMics.map((d) => (
                      <option key={d.name} value={d.name}>
                        {d.name}
                      </option>
                    ))}
                  </select>
                )}
              </div>
            </SettingRow>

            <SettingRow label={t("general.input_gain")} hidden={simple} hint={t("general.hint_input_gain")}>
              <NumberInput
                min={0.5}
                max={8}
                step={0.1}
                className="vd-input mono w-24 text-right"
                value={audio?.input_gain ?? 1}
                disabled={audio?.input_gain_auto ?? true}
                aria-label={t("general.input_gain")}
                onCommit={(input_gain) => saveAudio({ input_gain })}
              />
            </SettingRow>

            <SettingRow
              label={t("general.input_gain_auto")}
              hidden={simple}
              hint={t("general.hint_input_gain_auto")}
            >
              <Switch
                checked={audio?.input_gain_auto ?? true}
                aria-label={t("general.input_gain_auto")}
                onToggle={() => saveAudio({ input_gain_auto: !(audio?.input_gain_auto ?? true) })}
              />
            </SettingRow>

            <SettingRow label={t("general.vad_enabled")} hidden={simple} hint={t("general.hint_vad")}>
              <Switch label={t("general.vad_enabled")}
                checked={audio?.vad_enabled ?? true}
                onToggle={() => saveAudio({ vad_enabled: !(audio?.vad_enabled ?? true) })}
              />
            </SettingRow>

            <SettingRow label={t("general.vad_sensitivity")} hidden={simple} hint={t("general.hint_vad_sensitivity")} stacked>
              <Segmented
                value={(audio?.vad_sensitivity ?? "normal") as "low" | "normal" | "high"}
                options={[
                  { value: "low", label: t("general.vad_low") },
                  { value: "normal", label: t("general.vad_normal") },
                  { value: "high", label: t("general.vad_high") },
                ]}
                onChange={(vad_sensitivity) => saveAudio({ vad_sensitivity })}
              />
            </SettingRow>

            <SettingRow label={t("general.pause_media")} hint={t("general.hint_pause_media")}>
              <Switch label={t("general.pause_media")}
                checked={audio?.pause_media_while_recording ?? false}
                onToggle={() =>
                  saveAudio({
                    pause_media_while_recording: !(audio?.pause_media_while_recording ?? false),
                  })
                }
              />
            </SettingRow>
            <SettingRow label={t("general.end_words")} hidden={simple} hint={t("general.hint_end_words")} stacked>
              <div className="w-full space-y-1">
                <textarea
                  className="vd-input w-full mono text-[11px]"
                  rows={3}
                  placeholder={"en: over, done\nru: готово"}
                  value={endWordsText}
                  onChange={(event) => {
                    endWordsTouched.current = true;
                    setEndWordsText(event.target.value);
                  }}
                  onBlur={saveEndWords}
                />
                {endWordsStatus && (
                  <div className="text-[10px]" style={{ color: "var(--vd-muted)" }}>
                    {endWordsStatus}
                  </div>
                )}
              </div>
            </SettingRow>
          </SettingsCard>
          <div className="order-4 md:order-none">
            <LiveCaptionsCard simple={simple} />
          </div>
          <SettingsCard icon={Volume2} title={t("general.card_feedback")} className="order-6 md:order-none" hidden={simple}>
            <SettingRow label={t("general.audio_feedback")} hint={t("general.hint_audio_feedback")}>
              <Switch label={t("general.audio_feedback")}
                checked={!!audio?.audio_feedback}
                onToggle={() => saveAudio({ audio_feedback: !(audio?.audio_feedback ?? false) })}
              />
            </SettingRow>

            <SettingRow label={t("general.feedback_theme")} hint={t("general.hint_feedback_theme")}>
              <Segmented
                value={(audio?.audio_feedback_theme ?? "soft") as "soft" | "system"}
                options={[
                  { value: "soft", label: t("general.theme_soft") },
                  { value: "system", label: t("general.theme_system") },
                ]}
                onChange={(audio_feedback_theme) => saveAudio({ audio_feedback_theme })}
              />
            </SettingRow>

            <SettingRow label={t("general.feedback_volume")} hint={t("general.hint_feedback_volume")}>
              <NumberInput
                min={0}
                max={100}
                step={5}
                className="vd-input mono w-24 text-right"
                value={audio?.audio_feedback_volume ?? 60}
                onCommit={(audio_feedback_volume) => saveAudio({ audio_feedback_volume })}
              />
            </SettingRow>

            <SettingRow label={t("general.feedback_device")} hint={t("general.hint_feedback_device")} stacked>
              <select
                className="vd-input w-[190px] max-w-full"
                value={audio?.output_device ?? ""}
                onChange={(e) => saveAudio({ output_device: e.target.value || null })}
              >
                <option value="">{t("general.default_output")}</option>
                {outputs.map((d) => (
                  <option key={d.name} value={d.name}>
                    {d.name}
                  </option>
                ))}
              </select>
            </SettingRow>

            <SettingRow label={t("general.mute_while_recording")} hint={t("general.hint_mute")}>
              <Switch label={t("general.mute_while_recording")}
                checked={!!audio?.mute_while_recording}
                onToggle={() =>
                  saveAudio({ mute_while_recording: !(audio?.mute_while_recording ?? false) })
                }
              />
            </SettingRow>

            <SettingRow
              label={t("general.duck_volume")}
              hint={t("general.hint_duck_volume")}
            >
              <NumberInput
                min={0}
                max={100}
                step={5}
                className="vd-input mono w-24 text-right"
                value={audio?.duck_volume ?? 100}
                onCommit={(duck_volume) => saveAudio({ duck_volume })}
              />
            </SettingRow>

            <SettingRow
              label={t("general.hold_space_mute")}
              hidden={caps?.hold_space_mute !== true}
              hint={t("general.hint_hold_space")}
            >
              <Switch
                label={t("general.hold_space_mute")}
                checked={audio?.hold_space_mute ?? true}
                onToggle={() => saveAudio({ hold_space_mute: !(audio?.hold_space_mute ?? true) })}
              />
            </SettingRow>

            <SettingRow label={t("general.private_apps")} hidden={simple} hint={t("general.hint_private_apps")}>
              <input
                type="text"
                className="vd-input w-52 text-[11px]"
                placeholder="bank.exe, 1password, ..."
                value={appsDraft ?? (audio?.private_apps ?? []).join(", ")}
                onChange={(e) => setAppsDraft(e.target.value)}
                onBlur={() => {
                  if (appsDraft === null) return;
                  saveAudio({
                    private_apps: appsDraft
                      .split(",")
                      .map((s) => s.trim())
                      .filter(Boolean),
                  });
                  setAppsDraft(null);
                }}
              />
            </SettingRow>

            <SettingRow label={t("general.overlay_enabled")} hint={t("general.hint_overlay")}>
              <Switch label={t("general.overlay_enabled")}
                checked={audio?.overlay_enabled ?? true}
                onToggle={() => saveAudio({ overlay_enabled: !(audio?.overlay_enabled ?? true) })}
              />
            </SettingRow>

            <SettingRow label={t("general.island_position")} hidden={simple} hint={t("general.hint_island")}>
              <Segmented
                value={(writing?.island_position ?? "bottom") as "bottom" | "top"}
                options={[
                  { value: "bottom", label: t("general.island_bottom") },
                  { value: "top", label: t("general.island_top") },
                ]}
                onChange={(island_position) => saveWriting({ island_position })}
              />
            </SettingRow>

            <SettingRow label={t("general.island_margin")} hidden={simple} hint={t("general.hint_island_margin")}>
              <NumberInput
                min={0}
                max={500}
                step={4}
                className="vd-input mono w-24 text-right"
                value={writing?.island_margin_px ?? 52}
                onCommit={(island_margin_px) => saveWriting({ island_margin_px })}
              />
            </SettingRow>

            <SettingRow label={t("general.island_scale")} hidden={simple} hint={t("general.hint_island_scale")}>
              <Segmented
                value={(writing?.island_scale ?? "normal") as "compact" | "normal" | "large"}
                options={[
                  { value: "compact", label: t("general.island_scale_compact") },
                  { value: "normal", label: t("general.island_scale_normal") },
                  { value: "large", label: t("general.island_scale_large") },
                ]}
                onChange={(island_scale) => saveWriting({ island_scale })}
              />
            </SettingRow>
          </SettingsCard>
        </div>
      </div>

      <AdvancedCard icon={SlidersHorizontal} title={t("general.advanced")} hidden={simple}>
        <SettingRow label={t("general.threshold")} hint={t("general.hint_threshold")}>
          <NumberInput
            min={100}
            max={1000}
            step={50}
            className="vd-input mono w-24 text-right"
            value={hotkey?.hold_threshold_ms ?? 300}
            onCommit={(hold_threshold_ms) =>
              hotkey && saveHotkey({ ...hotkey, hold_threshold_ms })
            }
          />
        </SettingRow>

        <SettingRow label={t("general.always_on_mic")} hint={t("general.hint_always_on")}>
          <Switch label={t("general.always_on_mic")}
            checked={!!audio?.always_on_microphone}
            onToggle={() =>
              saveAudio({ always_on_microphone: !(audio?.always_on_microphone ?? false) })
            }
          />
        </SettingRow>

        <SettingRow label={t("general.channel")} hint={t("general.hint_channel")}>
          <Segmented
            value={(audio?.channel ?? "Mix") as "Mix" | "Left" | "Right"}
            options={[
              { value: "Mix", label: "Mono" },
              { value: "Left", label: "Left" },
              { value: "Right", label: "Right" },
            ]}
            onChange={(channel) => saveAudio({ channel })}
          />
        </SettingRow>

        <SettingRow label={t("general.vad_backend")} hint={t("general.hint_vad_backend")}>
          <select
            className="vd-input w-28"
            value={audio?.vad_backend ?? "auto"}
            onChange={(e) => saveAudio({ vad_backend: e.target.value })}
          >
            <option value="auto">{t("general.auto")}</option>
            <option value="silero">Silero</option>
            <option value="energy">Energy</option>
          </select>
        </SettingRow>

        <SettingRow label={t("general.extra_buffer")} hint={t("general.hint_extra_buffer")}>
          <NumberInput
            min={0}
            max={2000}
            step={50}
            className="vd-input mono w-24 text-right"
            value={audio?.extra_recording_buffer_ms ?? 0}
            onCommit={(extra_recording_buffer_ms) => saveAudio({ extra_recording_buffer_ms })}
          />
        </SettingRow>

        <SettingRow label={t("general.pre_roll")} hint={t("general.hint_pre_roll")}>
          <NumberInput
            min={0}
            max={3000}
            step={100}
            className="vd-input mono w-24 text-right"
            value={audio?.pre_roll_ms ?? 500}
            onCommit={(pre_roll_ms) => saveAudio({ pre_roll_ms })}
          />
        </SettingRow>

        <SettingRow
          label={t("general.auto_stop_silence")}
          hint={t("general.hint_auto_stop_silence")}
        >
          <NumberInput
            min={0}
            max={30}
            step={1}
            className="vd-input mono w-24 text-right"
            value={Math.round((audio?.auto_stop_silence_ms ?? 5000) / 1000)}
            onCommit={(seconds) => saveAudio({ auto_stop_silence_ms: seconds * 1000 })}
          />
        </SettingRow>

        <SettingRow
          label={t("general.preload_model")}
          hint={t("general.hint_preload_model")}
        >
          <Switch
            checked={audio?.preload_model ?? true}
            aria-label={t("general.preload_model")}
            onToggle={() =>
              saveAudio({ preload_model: !(audio?.preload_model ?? true) })
            }
          />
        </SettingRow>

        <SettingRow
          label={t("general.model_keep_loaded")}
          hint={t("general.hint_model_keep_loaded")}
        >
          <Switch
            checked={audio?.model_keep_loaded ?? false}
            aria-label={t("general.model_keep_loaded")}
            onToggle={() =>
              saveAudio({ model_keep_loaded: !(audio?.model_keep_loaded ?? false) })
            }
          />
        </SettingRow>

        <SettingRow label={t("general.model_unload")} hint={t("general.hint_model_unload")}>
          <NumberInput
            min={30}
            max={3600}
            step={30}
            aria-label={t("general.model_unload")}
            disabled={audio?.model_keep_loaded ?? false}
            className="vd-input mono w-24 text-right"
            value={audio?.model_unload_timeout_secs ?? 300}
            onCommit={(model_unload_timeout_secs) =>
              saveAudio({ model_unload_timeout_secs })
            }
          />
        </SettingRow>

        <SettingRow label={t("general.paste_delay_after")} hidden={simple} hint={t("general.hint_paste_delay_after")}>
          <NumberInput
            min={0}
            max={3000}
            step={50}
            className="vd-input mono w-24 text-right"
            value={output?.paste_delay_after_ms ?? 800}
            onCommit={(paste_delay_after_ms) => saveOutput({ paste_delay_after_ms })}
          />
        </SettingRow>

        <SettingRow label={t("general.terminal_direct")} hint={t("general.hint_terminal_direct")}>
          <Switch label={t("general.terminal_direct")}
            checked={output?.terminal_direct ?? true}
            onToggle={() => saveOutput({ terminal_direct: !(output?.terminal_direct ?? true) })}
          />
        </SettingRow>

        {lang.policy !== "off" && (
          <>
            <SettingRow label={t("general.detection_window")} hint={t("general.hint_detection_window")}>
              <NumberInput
                min={2}
                max={30}
                className="vd-input mono w-20"
                value={lang.window_secs}
                onCommit={(window_secs) => saveLanguage({ window_secs })}
              />
            </SettingRow>

            <SettingRow
              label={t("general.spoken_languages")}
              hint={t("general.hint_spoken_languages")}
              stacked
              className="md:col-span-2"
            >
              <div className="flex flex-wrap gap-1">
                {DICTATION_LANGS.map((code) => {
                  const active = lang.spoken_languages.includes(code);
                  return (
                    <button
                      key={code}
                      type="button"
                      className="vd-chip mono"
                      data-active={active}
                      onClick={() => toggleSpoken(code)}
                    >
                      {code.toUpperCase()}
                    </button>
                  );
                })}
              </div>
            </SettingRow>
          </>
        )}
      </AdvancedCard>
    </div>
  );
}
