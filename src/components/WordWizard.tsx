import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Check, Mic, RefreshCw, RotateCw, Square } from "lucide-react";
import type { useVoiceDeck } from "../hooks/useVoiceDeck";
import type { WizardTake, WordMeta } from "../types";

type DeckState = ReturnType<typeof useVoiceDeck>;

type Phase = "idle" | "starting" | "recording" | "transcribing" | "review" | "saving" | "done";

/** Must match `mic_take::MAX_TAKE_SECONDS` on the Rust side. */
const MAX_RECORD_MS = 8000;

const RULES = 5;

/**
 * The five phrases the user says. Two isolated takes show the model the word
 * on its own, three carriers show how it is heard in normal speech. The
 * carrier language follows the dictation language: rules are only useful when
 * the phrase is the one the recogniser will actually meet.
 */
function buildPhrases(word: string, russian: boolean): string[] {
  if (russian) {
    return [word, word, `запишите слово ${word}`, `это ${word}`, `про ${word}`];
  }
  return [word, word, `write the word ${word}`, `this is ${word}`, `about ${word}`];
}

export function WordWizard({ deck }: { deck: DeckState }) {
  const { t, i18n } = useTranslation();
  const { writing, saveWriting } = deck;
  const [target, setTarget] = useState("");
  const [takes, setTakes] = useState<WizardTake[]>([]);
  const [phase, setPhase] = useState<Phase>("idle");
  const [variants, setVariants] = useState<string[]>([]);
  const [picked, setPicked] = useState<boolean[]>([]);
  const [saved, setSaved] = useState(0);
  const [error, setError] = useState("");
  const [elapsed, setElapsed] = useState(0);
  const [known, setKnown] = useState<[string, WordMeta][]>([]);
  const startedAt = useRef(0);
  const phaseRef = useRef<Phase>("idle");
  const stopRef = useRef<() => void>(() => {});
  phaseRef.current = phase;

  const russian =
    (i18n.language || "en").startsWith("ru") ||
    deck.output?.dictation_language === "ru";
  const phrases = useMemo(
    () => (target.trim() ? buildPhrases(target.trim(), russian) : []),
    [target, russian],
  );

  const loadKnown = useCallback(() => {
    invoke<Record<string, WordMeta>>("get_word_meta")
      .then((meta) =>
        setKnown(
          Object.entries(meta).filter(([, item]) => item.source !== "manual"),
        ),
      )
      .catch(() => {});
  }, []);
  useEffect(() => {
    loadKnown();
  }, [loadKnown, writing?.custom_words]);

  // Leaving the tab mid-take must not leave the microphone open.
  useEffect(
    () => () => {
      if (phaseRef.current === "recording") {
        invoke("wizard_record_cancel").catch(() => {});
      }
    },
    [],
  );

  const restart = () => {
    setTakes([]);
    setVariants([]);
    setPicked([]);
    setSaved(0);
    setError("");
    setElapsed(0);
    setPhase("idle");
  };

  const suggest = async (all: WizardTake[], word: string) => {
    const rules = await invoke<string[]>("wizard_suggest_rules", {
      target: word,
      takes: all,
    });
    setVariants(rules);
    setPicked(rules.map(() => true));
    setPhase("review");
  };

  const startTake = async () => {
    setError("");
    setElapsed(0);
    setPhase("starting");
    try {
      await invoke("wizard_record_start");
      startedAt.current = Date.now();
      setPhase("recording");
    } catch (e) {
      setPhase("idle");
      setError(String(e));
    }
  };

  const stopTake = async () => {
    if (phaseRef.current !== "recording") return;
    setPhase("transcribing");
    try {
      const path = await invoke<string>("wizard_record_stop");
      const recognized = await invoke<string>("wizard_transcribe_take", {
        path,
      });
      const next = [
        ...takes,
        { expected: phrases[takes.length] ?? target.trim(), recognized },
      ];
      setTakes(next);
      if (next.length >= RULES) {
        await suggest(next, target.trim());
      } else {
        setPhase("idle");
      }
    } catch (e) {
      setPhase("idle");
      setError(String(e));
    }
  };
  stopRef.current = () => {
    void stopTake();
  };

  useEffect(() => {
    if (phase !== "recording") return;
    const timer = window.setInterval(() => {
      const ms = Date.now() - startedAt.current;
      setElapsed(ms);
      if (ms >= MAX_RECORD_MS) stopRef.current();
    }, 100);
    return () => window.clearInterval(timer);
  }, [phase]);

  const save = async () => {
    const chosen = variants.filter((_, index) => picked[index]);
    setError("");
    if (chosen.length === 0) {
      setSaved(0);
      setPhase("done");
      return;
    }
    setPhase("saving");
    try {
      const changed = await invoke<number>("wizard_apply_rules", {
        rules: chosen,
      });
      const words = [...(writing?.custom_words ?? [])];
      for (const rule of chosen) {
        const heard = (rule.split("=>")[0] ?? "").trim().toLowerCase();
        const index = words.findIndex(
          (word) => (word.split("=>")[0] ?? "").trim().toLowerCase() === heard,
        );
        if (index >= 0) words[index] = rule;
        else words.push(rule);
      }
      saveWriting({ custom_words: words });
      setSaved(changed);
      setPhase("done");
      loadKnown();
    } catch (e) {
      setPhase("review");
      setError(String(e));
    }
  };

  const step = takes.length;
  const busy = phase === "starting" || phase === "transcribing" || phase === "saving";
  const badge = (source: WordMeta["source"]) =>
    source === "voice" ? t("wizard.badge_voice") : t("wizard.badge_learned");

  return (
    <div className="vd-card p-4 space-y-3 text-xs">
      <div>
        <div
          className="text-[11px] font-bold uppercase tracking-wider"
          style={{ color: "var(--vd-muted)" }}
        >
          {t("wizard.title")}
        </div>
        <p className="text-[11px] m-0 mt-1" style={{ color: "var(--vd-muted)" }}>
          {t("wizard.subtitle")}
        </p>
      </div>

      {(phase === "idle" || phase === "starting" || phase === "recording" || phase === "transcribing") && (
        <>
          {step === 0 && (
            <input
              type="text"
              className="vd-input w-full"
              placeholder={t("wizard.word_placeholder")}
              value={target}
              disabled={busy}
              onChange={(e) => setTarget(e.target.value)}
            />
          )}
          {phrases.length > 0 && (
            <div
              className="rounded-lg px-3 py-2 space-y-1"
              style={{ background: "var(--vd-surface-2)" }}
            >
              <div
                className="text-[10px] uppercase tracking-wider"
                style={{ color: "var(--vd-muted)" }}
              >
                {t("wizard.step", {
                  n: Math.min(step + 1, RULES),
                  total: RULES,
                })}
              </div>
              <div className="text-[13px] font-semibold">
                {t("wizard.say", {
                  phrase: phrases[Math.min(step, RULES - 1)],
                })}
              </div>
              {step > 0 && (
                <div
                  className="text-[10.5px]"
                  style={{ color: "var(--vd-muted)" }}
                >
                  {t("wizard.heard", { text: takes[step - 1].recognized })}
                </div>
              )}
            </div>
          )}
          <div className="flex flex-wrap gap-2">
            {phase === "idle" && (
              <button
                type="button"
                className="vd-btn-cta"
                onClick={() => void startTake()}
                disabled={!target.trim()}
              >
                <Mic size={13} />
                <span>{t("wizard.record")}</span>
              </button>
            )}
            {phase === "starting" && (
              <button type="button" className="vd-btn" disabled>
                <RefreshCw size={13} className="animate-spin" />
                <span>{t("wizard.starting")}</span>
              </button>
            )}
            {phase === "recording" && (
              <button
                type="button"
                className="vd-btn-cta"
                style={{ background: "var(--vd-danger)" }}
                onClick={() => void stopTake()}
              >
                <Square size={13} />
                <span>
                  {t("wizard.stop")} · {(elapsed / 1000).toFixed(1)} s
                </span>
              </button>
            )}
            {phase === "transcribing" && (
              <button type="button" className="vd-btn" disabled>
                <RefreshCw size={13} className="animate-spin" />
                <span>{t("wizard.transcribing")}</span>
              </button>
            )}
            {(step > 0 || target.trim().length > 0) && phase === "idle" && (
              <button
                type="button"
                className="vd-btn"
                onClick={() => {
                  if (phaseRef.current === "recording") {
                    invoke("wizard_record_cancel").catch(() => {});
                  }
                  restart();
                }}
              >
                <RotateCw size={13} />
                <span>{t("wizard.restart")}</span>
              </button>
            )}
          </div>
        </>
      )}

      {(phase === "review" || phase === "saving") && (
        <div className="space-y-2">
          <div
            className="text-[11px] font-bold uppercase tracking-wider"
            style={{ color: "var(--vd-muted)" }}
          >
            {t("wizard.review_title")}
          </div>
          {variants.length === 0 ? (
            <p className="text-[11px] m-0" style={{ color: "var(--vd-muted)" }}>
              {t("wizard.correct")}
            </p>
          ) : (
            <>
              <p className="text-[11px] m-0" style={{ color: "var(--vd-muted)" }}>
                {t("wizard.review_hint", { word: target.trim() })}
              </p>
              {variants.map((rule, index) => (
                <label
                  key={rule}
                  className="flex items-center gap-2 rounded-lg px-3 py-2 cursor-pointer"
                  style={{ background: "var(--vd-surface-2)" }}
                >
                  <input
                    type="checkbox"
                    checked={picked[index] ?? false}
                    disabled={phase === "saving"}
                    onChange={() =>
                      setPicked((prev) =>
                        prev.map((value, i) => (i === index ? !value : value)),
                      )
                    }
                  />
                  <span className="mono text-[12px]">
                    {rule.replace("=>", "→")}
                  </span>
                </label>
              ))}
            </>
          )}
          <div className="flex flex-wrap gap-2">
            <button
              type="button"
              className="vd-btn-cta"
              onClick={() => void save()}
              disabled={phase === "saving"}
            >
              <Check size={13} />
              <span>{t("wizard.save")}</span>
            </button>
            <button
              type="button"
              className="vd-btn"
              onClick={restart}
              disabled={phase === "saving"}
            >
              <RotateCw size={13} />
              <span>{t("wizard.restart")}</span>
            </button>
          </div>
        </div>
      )}

      {phase === "done" && (
        <div className="space-y-2">
          <p className="text-[11px] m-0">
            {variants.length === 0
              ? t("wizard.correct")
              : t("wizard.done", { n: saved })}
          </p>
          <button type="button" className="vd-btn" onClick={restart}>
            <RotateCw size={13} />
            <span>{t("wizard.restart")}</span>
          </button>
        </div>
      )}

      {error && (
        <p className="text-[10.5px] m-0" style={{ color: "var(--vd-danger)" }}>
          {t("wizard.error", { error })}
        </p>
      )}

      {known.length > 0 && (
        <div className="space-y-1.5 pt-1">
          <div
            className="text-[10px] uppercase tracking-wider"
            style={{ color: "var(--vd-muted)" }}
          >
            {t("wizard.known_title")}
          </div>
          <div className="flex flex-wrap gap-1.5">
            {known.map(([rule, meta]) => (
              <span
                key={rule}
                className="vd-subcard px-2.5 py-1 inline-flex items-center gap-1.5 text-[11px]"
              >
                <span className="mono">{rule.replace("=>", "→")}</span>
                <span className="vd-chip" style={{ cursor: "default" }}>
                  {badge(meta.source)}
                </span>
              </span>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
