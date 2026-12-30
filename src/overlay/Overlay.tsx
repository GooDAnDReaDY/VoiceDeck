import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { islandScaleFactor } from "../lib/islandScale";
import { usePrefersReducedMotion } from "../lib/usePrefersReducedMotion";

interface MicLevel {
  rms: number;
  peak: number;
  speech: boolean;
}

interface OverlayStatePayload {
  state: "recording" | "transcribing" | "done" | "error" | "no_speech" | "hidden";
  chars: number | null;
  msg: string | null;
  island_scale?: string;
  progress?: number | null;
}

// Peak heights in the 40px waveform strip. Each bar follows a slightly
// different moment of the input, keeping the silhouette legible in speech.
const WAVE = [5, 13, 8, 17, 19, 10, 26, 7, 4, 6, 13, 40, 30, 13, 21, 7, 6, 8, 27, 10, 6, 5];
const REST = 4;
const CENTER = Math.floor(WAVE.length / 2);

/**
 * The recording island (DESIGN.md): a compact graphite pill with a live waveform
 * while recording; the same waveform animates while the clip is processed.
 */
export default function Overlay() {
  const [state, setState] = useState<OverlayStatePayload["state"]>("hidden");
  const [progress, setProgress] = useState<number | null>(null);
  const [msg, setMsg] = useState<string>("");
  const [preview, setPreview] = useState<string>("");
  const [levels, setLevels] = useState<number[]>(() => Array(CENTER + 1).fill(0));
  const errorTimer = useRef<number | null>(null);
  const reducedMotion = usePrefersReducedMotion();

  useEffect(() => {
    const initial = localStorage.getItem("voicedeck.theme") === "light" ? "light" : "dark";
    document.documentElement.setAttribute("data-theme", initial);
    invoke<string>("get_theme")
      .then((th) => {
        const mode = th === "light" ? "light" : "dark";
        document.documentElement.setAttribute("data-theme", mode);
        localStorage.setItem("voicedeck.theme", mode);
      })
      .catch(() => {});
    const unTheme = listen<string>("theme-changed", (e) => {
      const mode = e.payload === "light" ? "light" : "dark";
      document.documentElement.setAttribute("data-theme", mode);
      localStorage.setItem("voicedeck.theme", mode);
    });
    return () => {
      unTheme.then((f) => f());
    };
  }, []);

  useEffect(() => {
    const clearErrorTimer = () => {
      if (errorTimer.current !== null) {
        window.clearTimeout(errorTimer.current);
        errorTimer.current = null;
      }
    };
    const unState = listen<OverlayStatePayload>("overlay-state", (e) => {
      const p = e.payload;
      clearErrorTimer();
      // The backend sizes the window for the same multiplier (#401); mirror
      // it in CSS before the next paint so the pill content never clips.
      if (p.island_scale) {
        document.documentElement.style.setProperty(
          "--island-scale",
          String(islandScaleFactor(p.island_scale)),
        );
      }
      setMsg(p.msg ?? "");
      setProgress(
        typeof p.progress === "number"
          ? Math.max(0, Math.min(99, Math.round(p.progress)))
          : null,
      );
      if (p.state === "done") {
        invoke("overlay_hide").catch(() => {});
        setState("hidden");
        return;
      }
      if (p.state === "recording") {
        setLevels(Array(CENTER + 1).fill(0));
      } else {
        setPreview("");
      }
      if (p.state === "error") {
        errorTimer.current = window.setTimeout(() => {
          errorTimer.current = null;
          invoke("overlay_hide").catch(() => {});
          setState("hidden");
        }, 4000);
      }
      if (p.state === "no_speech") {
        errorTimer.current = window.setTimeout(() => {
          errorTimer.current = null;
          invoke("overlay_hide").catch(() => {});
          setState("hidden");
        }, 2500);
      }
      setState(p.state);
    });
    const unPreview = listen<string>("stream-preview", (e) => setPreview(e.payload));
    const unLevel = listen<MicLevel>("mic-level", (e) => {
      // With reduced motion the waveform freezes at rest (#401). Read the
      // media query directly so a setting change takes effect immediately.
      if (
        typeof window.matchMedia === "function" &&
        window.matchMedia("(prefers-reduced-motion: reduce)").matches
      ) {
        return;
      }
      const level = Math.min(1, Math.max(0, e.payload.rms * 14));
      setLevels((previous) => [level, ...previous.slice(0, -1)]);
    });
    return () => {
      clearErrorTimer();
      unState.then((f) => f());
      unPreview.then((f) => f());
      unLevel.then((f) => f());
    };
  }, []);

  if (state === "hidden") {
    return null;
  }
  const ruFallback = (localStorage.getItem("voicedeck.lang") || navigator.language || "")
    .toLowerCase()
    .startsWith("ru");

  return (
    <div
      className={`island island-${state}${progress !== null && state === "transcribing" ? " has-progress" : ""}${preview && state === "recording" ? " island-preview" : ""}`}
      role="status"
    >
      {(state === "recording" || state === "transcribing") && (
        <span className={`bars${state === "transcribing" ? " processing" : ""}`}>
          {WAVE.map((height, i) => {
            const level = reducedMotion ? 0 : levels[Math.abs(i - CENTER)];
            const scale = (REST + (height - REST) * level) / 40;
            return (
              <span
                key={i}
                className="bar"
                style={state === "recording"
                  ? { transform: `scaleY(${scale})` }
                  : { animationDelay: `${-i * 65}ms` }}
              />
            );
          })}
        </span>
      )}
      {state === "transcribing" && progress !== null && (
        <span className="progress">{progress}%</span>
      )}
      {preview && state === "recording" && <span className="preview">{preview}</span>}
      {state === "error" && (
        <span className="label label-error">{msg || (ruFallback ? "Ошибка" : "Error")}</span>
      )}
      {state === "no_speech" && (
        <span className="label">
          {msg || (ruFallback ? "Речь не распознана" : "No speech detected")}
        </span>
      )}
    </div>
  );
}
