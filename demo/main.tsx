import React, { useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import {
  ArrowUpRight,
  Check,
  Copy,
  Download,
  Maximize2,
  Minimize2,
  Pause,
  Play,
  RotateCcw,
} from "lucide-react";
import { LogoMark } from "../src/components/LogoMark";
import { installDemoMock } from "./mock";
import "./demo.css";

const repo = "https://github.com/GooDAnDReaDY/VoiceDeck";
const params = new URLSearchParams(location.search);
const lang = params.get("lang") || navigator.language;
const ru = lang.toLowerCase().startsWith("ru");
const tr = (en: string, russian: string) => (ru ? russian : en);
const runtime = installDemoMock(ru ? "ru" : "en", () =>
  window.dispatchEvent(new Event("sample-file")),
);
const samples = [
  tr(
    "Please send the new prototype to the team before our call tomorrow.",
    "Отправь команде новый прототип до завтрашнего созвона.",
  ),
  tr(
    "Add a reminder to review the final draft on Friday afternoon.",
    "Напомни мне в пятницу после обеда проверить финальный вариант.",
  ),
  tr(
    "The demo starts at ten. Bring your headphones and a laptop.",
    "Демонстрация начнётся в десять. Возьмите с собой наушники и ноутбук.",
  ),
];
const fileSample = tr(
  "Meeting notes. Alex will test the new build and send feedback by Friday.",
  "Итоги встречи. Алексей проверит новую сборку и пришлёт замечания до пятницы.",
);

// A deterministic envelope keeps the waveform stable while the playhead moves.
const bars = Array.from({ length: 145 }, (_, i) => {
  const intensity =
    Math.sin(i * 0.141) ** 2 * 0.69 + Math.cos(i * 0.37) ** 2 * 0.31;
  return 3 + 42 * intensity * (0.32 + 0.68 * Math.cos(i * 2.54) ** 2);
});
function Wave({ progress }: { progress: number }) {
  const ref = useRef<SVGSVGElement>(null);
  const [count, setCount] = useState(bars.length);
  useEffect(() => {
    const observer = new ResizeObserver(([entry]) => {
      setCount(
        Math.max(
          8,
          Math.min(bars.length, Math.round(entry.contentRect.width / 4.5)),
        ),
      );
    });
    observer.observe(ref.current!);
    return () => observer.disconnect();
  }, []);
  return (
    <svg
      ref={ref}
      className="wave"
      viewBox={`0 0 ${count * 5} 48`}
      preserveAspectRatio="none"
      aria-hidden="true"
    >
      {bars.slice(0, count).map((h, i) => (
        <rect
          key={i}
          x={i * 5 + 1}
          y={(48 - h) / 2}
          width="3"
          height={h}
          rx="1.5"
          fill={i / count < progress ? "#ffefe2" : "#ff742f"}
        />
      ))}
    </svg>
  );
}

function Player() {
  const [run, setRun] = useState<{ text: string; file: boolean } | null>(null);
  const [tick, setTick] = useState(0);
  const [paused, setPaused] = useState(false);
  const [next, setNext] = useState(0);
  function start(file: boolean) {
    runtime.start();
    document.querySelector(".studio-content")?.scrollTo(0, 0);
    setTick(0);
    setPaused(false);
    setRun({ text: file ? fileSample : samples[next], file });
    if (!file) setNext((next + 1) % samples.length);
  }
  useEffect(() => {
    const onFile = () => start(true);
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && run) {
        runtime.cancel();
        setPaused(false);
        setTick(0);
        setRun(null);
      }
      if (e.ctrlKey && e.code === "Space" && !e.repeat) {
        e.preventDefault();
        if (!run) start(false);
      }
    };
    window.addEventListener("sample-file", onFile);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("sample-file", onFile);
      window.removeEventListener("keydown", onKey);
    };
  }, [next, run]);
  useEffect(() => {
    if (!run || paused) return;
    if (tick >= 50) {
      runtime.finish(run.text, run.file);
      setRun(null);
      return;
    }
    const words = run.text.split(" ");
    const count = 1 + Math.floor((words.length * tick) / 50);
    runtime.preview(words.slice(0, count).join(" "), bars[tick * 2] / 52);
    const timer = setTimeout(() => setTick(tick + 1), 100);
    return () => clearTimeout(timer);
  }, [run, tick, paused]);
  const playing = run && !paused;
  return (
    <>
      <button
        className="play"
        onClick={() => (run ? setPaused(!paused) : start(false))}
      >
        {playing ? (
          <Pause size={16} fill="currentColor" />
        ) : (
          <Play size={16} fill="currentColor" />
        )}
        {playing
          ? tr("Pause", "Пауза")
          : paused
            ? tr("Resume", "Продолжить")
            : tr("Try dictation", "Диктовка")}
      </button>
      <Wave progress={tick / 50} />
      <span className="duration">
        0:0{Math.floor(tick / 10)} <span>/ 0:05</span>
      </span>
      <span className="sr-only" role="status">
        {run
          ? tr("Sample in progress", "Идёт демонстрация")
          : tick === 50
            ? tr("Added to history", "Добавлено в историю")
            : ""}
      </span>
    </>
  );
}

function Install() {
  const [linux, setLinux] = useState(false);
  const [copied, setCopied] = useState(false);
  const command = linux
    ? "curl -fsSL https://goodandready.github.io/VoiceDeck/install.sh | sh"
    : "irm https://raw.githubusercontent.com/GooDAnDReaDY/VoiceDeck/main/scripts/install.ps1 | iex";
  async function copy() {
    try {
      await navigator.clipboard.writeText(command);
      setCopied(true);
      setTimeout(() => setCopied(false), 1800);
    } catch {
      window.prompt(tr("Copy this command", "Скопируй команду"), command);
    }
  }
  return (
    <section className="install">
      <div className="install-heading">
        <h2>{tr("Install VoiceDeck", "Установить VoiceDeck")}</h2>
        <div>
          {["Windows", "Linux"].map((os, i) => (
            <button
              key={os}
              aria-pressed={linux === !!i}
              onClick={() => {
                setLinux(!!i);
                setCopied(false);
              }}
            >
              {os}
            </button>
          ))}
        </div>
      </div>
      <p>
        {linux
          ? tr("Run in a terminal.", "Выполни в терминале.")
          : tr(
              "Run in PowerShell as a regular user.",
              "Выполни в PowerShell без прав администратора.",
            )}{" "}
        <a href={repo + "/blob/main/scripts/install." + (linux ? "sh" : "ps1")}>
          {tr("Review script", "Посмотреть скрипт")} ↗
        </a>
      </p>
      <div className="command">
        <code>{command}</code>
        <button
          onClick={copy}
          aria-label={tr("Copy command", "Скопировать команду")}
        >
          {copied ? <Check /> : <Copy />}
        </button>
      </div>
    </section>
  );
}

function Demo({ children }: React.PropsWithChildren) {
  const [expanded, expand] = useState(false);
  useEffect(() => {
    const escape = (e: KeyboardEvent) => {
      if (e.key === "Escape") expand(false);
    };
    window.addEventListener("keydown", escape);
    return () => window.removeEventListener("keydown", escape);
  }, []);
  const full = expanded
    ? tr("Exit full screen", "Свернуть")
    : tr("Full screen", "На весь экран");
  const reset = tr("Reset demo", "Сбросить демо");
  return (
    <div className="showcase">
      <header className="mast">
        <h1>
          <LogoMark size={40} />
          VoiceDeck
        </h1>
        <nav>
          <a href={ru ? "?lang=en" : "?lang=ru"} hrefLang={ru ? "en" : "ru"}>
            {ru ? "EN" : "RU"}
          </a>
          <a href={repo}>
            GitHub <ArrowUpRight size={16} />
          </a>
          <a className="download" href={repo + "/releases/latest"}>
            <Download size={16} />
            {tr("Download", "Скачать")}
          </a>
        </nav>
      </header>
      <p className="intro">
        <b>
          {tr(
            "Offline voice typing for Windows and Linux.",
            "Голосовой ввод без интернета для Windows и Linux.",
          )}
        </b>{" "}
        {tr(
          "Explore the real Studio interface with sample data. Your microphone stays off.",
          "Попробуй интерфейс Studio на готовых примерах. Микрофон не используется.",
        )}
      </p>
      <section
        className={"instrument" + (expanded ? " expanded" : "")}
        aria-label={tr("Interactive demo", "Интерактивное демо")}
      >
        <div className="transport" dir="ltr">
          <Player />
          <button
            title={reset}
            aria-label={reset}
            onClick={() => location.reload()}
          >
            <RotateCcw />
          </button>
          <button
            title={full}
            aria-label={full}
            onClick={() => expand(!expanded)}
          >
            {expanded ? <Minimize2 /> : <Maximize2 />}
          </button>
        </div>
        <div
          className="screen"
          onDragOver={(e) => e.preventDefault()}
          onDrop={(e) => e.preventDefault()}
        >
          {children}
        </div>
      </section>
      <div className="shortcuts">
        {(
          [
            ["history", "View history", "История"],
            ["models", "Explore models", "Модели речи"],
            ["rules", "Edit dictionary", "Словарь"],
            ["io", "Input settings", "Настройки ввода"],
          ] as const
        ).map(([tab, en, rus]) => (
          <button
            key={tab}
            onClick={() => {
              runtime.navigate(tab);
              document
                .querySelector(".instrument")
                ?.scrollIntoView({ block: "nearest" });
            }}
          >
            {tr(en, rus)} <ArrowUpRight size={14} />
          </button>
        ))}
      </div>
      <Install />
      <footer>
        <a href={ru ? "https://voicedeck.dev/" : "https://voicedeck.dev/en/"}>
          voicedeck.dev
        </a>
        <a href={repo + "/blob/main/" + (ru ? "README.ru.md" : "README.md")}>
          {tr("Documentation", "Документация")}
        </a>
        <a href={repo + "/blob/main/CHANGELOG.md"}>
          {tr("Changelog", "Изменения")}
        </a>
        <a href={repo + "/blob/main/LICENSE"}>GPL-3.0</a>
      </footer>
    </div>
  );
}

async function start() {
  const { default: i18n } = await import("../src/i18n");
  const standalone = ["main", "studio"].includes(params.get("surface") || "");
  if (!standalone)
    for (const [code, hint, button] of [
      [
        "en",
        "Try the built-in sample. No files are uploaded.",
        "Use sample file",
      ],
      ["ru", "Используется пример. Файлы не загружаются.", "Открыть пример"],
    ]) {
      i18n.addResource(code, "translation", "overview.file_drop_hint", hint);
      i18n.addResource(code, "translation", "overview.file_pick", button);
    }
  const { default: App } = await import("../src/App");
  createRoot(document.getElementById("root")!).render(
    <React.StrictMode>
      {standalone ? (
        <App />
      ) : (
        <Demo>
          <App />
        </Demo>
      )}
    </React.StrictMode>,
  );
}
void start();
