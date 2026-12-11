import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

interface MicLevel {
  rms: number;
  peak: number;
  speech: boolean;
}

interface OverlayStatePayload {
  state: "recording" | "transcribing" | "done" | "error" | "no_speech" | "hidden";
  chars: number | null;
  msg: string | null;
}

const BARS = 14;

/**
 * The recording island (DESIGN.md): a compact themed pill with a live waveform
 * while recording; the same waveform animates while the clip is processed.
 */
export default function Overlay() {
  const [state, setState] = useState<OverlayStatePayload["state"]>("hidden");
  const [msg, setMsg] = useState<string>("");
  const [preview, setPreview] = useState<string>("");
  const [bars, setBars] = useState<number[]>(() => Array(BARS).fill(4));
  const errorTimer = useRef<number | null>(null);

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
      setMsg(p.msg ?? "");
      if (p.state === "done") {
        invoke("overlay_hide").catch(() => {});
        setState("hidden");
        return;
      }
      if (p.state === "recording") {
        setBars(Array(BARS).fill(4));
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
      const amp = Math.min(1, e.payload.rms * 14);
      const center = (BARS - 1) / 2;
      setBars((prev) =>
        prev.map((h, i) => {
          const shape = 0.55 + 0.45 * (1 - Math.abs(i - center) / center);
          const jitter = 0.85 + Math.random() * 0.3;
          const target = 5 + amp * 25 * shape * jitter;
          return h + (target - h) * 0.45;
        }),
      );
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

  return (
    <div
      className={`island island-${state}${preview && state === "recording" ? " island-preview" : ""}`}
      role="status"
    >
      {(state === "recording" || state === "transcribing") && (
        <span className={`bars${state === "transcribing" ? " processing" : ""}`}>
          {bars.map((h, i) => (
            <span
              key={i}
              className="bar"
              style={
                state === "recording"
                  ? { height: h }
                  : { animationDelay: `${i * 70}ms` }
              }
            />
          ))}
        </span>
      )}
      {preview && state === "recording" && <span className="preview">{preview}</span>}
      {state === "error" && <span className="label label-error">{msg || "Ошибка"}</span>}
      {state === "no_speech" && (
        <span className="label">{msg || "No speech detected"}</span>
      )}
    </div>
  );
}
