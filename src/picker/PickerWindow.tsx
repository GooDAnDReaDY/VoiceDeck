import { useCallback, useEffect, useRef, useState, type KeyboardEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { Copy, CornerDownLeft, Search, X } from "lucide-react";

interface PickerEntry {
  id: string;
  created_at: string;
  cleaned: string;
  raw: string;
  has_raw: boolean;
  app: string | null;
  source: string;
}

function formatTime(createdAt: string): string {
  const raw = createdAt.trim();
  if (!raw) return createdAt;
  // Native VoiceDeck history stores Unix seconds as a string; imported
  // entries use ISO dates. Treat pure digits as seconds, not as a date string.
  const date = /^\d+$/.test(raw) ? new Date(Number(raw) * 1000) : new Date(raw);
  if (Number.isNaN(date.getTime())) return createdAt;
  return date.toLocaleString();
}

export default function PickerWindow() {
  const { t } = useTranslation();
  const [query, setQuery] = useState("");
  const [raw, setRaw] = useState(false);
  const [entries, setEntries] = useState<PickerEntry[]>([]);
  const [loadedQuery, setLoadedQuery] = useState<string | null>(null);
  const [selected, setSelected] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const busyRef = useRef(false);
  // #517: only the answer to the newest query may replace the visible list.
  const loadSeq = useRef(0);

  const load = useCallback((search: string) => {
    const seq = ++loadSeq.current;
    invoke<PickerEntry[]>("picker_entries", { query: search, limit: 50 })
      .then((list) => {
        if (seq !== loadSeq.current) return;
        setEntries(Array.isArray(list) ? list : []);
        setLoadedQuery(search.trim());
        setSelected(0);
        setError("");
      })
      .catch((reason) => {
        if (seq === loadSeq.current) setError(String(reason));
      });
  }, []);

  useEffect(() => {
    const initial = localStorage.getItem("voicedeck.theme") === "light" ? "light" : "dark";
    document.documentElement.setAttribute("data-theme", initial);
    invoke<string>("get_theme")
      .then((theme) => {
        const mode = theme === "light" ? "light" : "dark";
        document.documentElement.setAttribute("data-theme", mode);
        localStorage.setItem("voicedeck.theme", mode);
      })
      .catch(() => {});
    load("");
    inputRef.current?.focus();
    const unOpen = listen("picker-open", () => {
      loadSeq.current += 1;
      setQuery("");
      setRaw(false);
      setError("");
      setEntries([]);
      setLoadedQuery(null);
      setSelected(0);
      setBusy(false);
      busyRef.current = false;
      load("");
      window.requestAnimationFrame(() => inputRef.current?.focus());
    });
    const unTheme = listen<string>("theme-changed", (event) => {
      const mode = event.payload === "light" ? "light" : "dark";
      document.documentElement.setAttribute("data-theme", mode);
      localStorage.setItem("voicedeck.theme", mode);
    });
    return () => {
      unOpen.then((off) => off());
      unTheme.then((off) => off());
    };
  }, [load]);

  useEffect(() => {
    // #517: an answer to a previous query must not stay selectable while the
    // debounced fetch for the new query is still in flight.
    loadSeq.current += 1;
    setEntries([]);
    setSelected(0);
    setLoadedQuery(null);
    setError("");
    const search = query.trim();
    const timer = window.setTimeout(() => load(search), 120);
    return () => window.clearTimeout(timer);
  }, [query, load]);

  useEffect(() => {
    const row = listRef.current?.querySelector<HTMLElement>(`[data-index="${selected}"]`);
    row?.scrollIntoView({ block: "nearest" });
  }, [selected]);

  const displayText = (entry: PickerEntry) => (raw && entry.has_raw ? entry.raw : entry.cleaned);

  const choose = useCallback(
    (entry: PickerEntry | undefined, action: "insert" | "copy") => {
      if (!entry || busy || busyRef.current) return;
      // The visible list must belong to the current query.
      if (loadedQuery !== query.trim()) return;
      busyRef.current = true;
      setBusy(true);
      setError("");
      invoke("picker_choose", { id: entry.id, raw, action }).catch((reason) => {
        // #519: a temporary failure must leave the picker retryable.
        busyRef.current = false;
        setBusy(false);
        setError(String(reason));
      });
    },
    [busy, raw, loadedQuery, query],
  );

  const hide = () => {
    invoke("picker_hide").catch(() => {});
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key === "Escape") {
      event.preventDefault();
      hide();
      return;
    }
    if (event.key === "ArrowDown") {
      event.preventDefault();
      const next = Math.min(entries.length - 1, selected + 1);
      setSelected(next);
      if ((event.target as HTMLElement | null)?.closest("[data-picker-row]")) {
        window.requestAnimationFrame(() => {
          listRef.current
            ?.querySelector<HTMLElement>(`[data-index="${next}"]`)
            ?.focus();
        });
      }
      return;
    }
    if (event.key === "ArrowUp") {
      event.preventDefault();
      const next = Math.max(0, selected - 1);
      setSelected(next);
      if ((event.target as HTMLElement | null)?.closest("[data-picker-row]")) {
        window.requestAnimationFrame(() => {
          listRef.current
            ?.querySelector<HTMLElement>(`[data-index="${next}"]`)
            ?.focus();
        });
      }
      return;
    }
    if (event.key === "Enter") {
      // #518: let a focused action button (Copy, Insert, Close, mode toggle)
      // perform its own native activation. A focused row chooses itself even
      // when Tab moved focus without changing the arrow-key selection (#578).
      const target = event.target as HTMLElement | null;
      const row = target?.closest<HTMLElement>("button[data-picker-row]");
      if (row) {
        const index = Number(row.dataset.index);
        if (Number.isInteger(index) && entries[index]) {
          event.preventDefault();
          setSelected(index);
          choose(entries[index], "insert");
        }
        return;
      }
      const button = target?.closest("button");
      if (button) return;
      event.preventDefault();
      choose(entries[selected], "insert");
    }
  };

  return (
    <div className="picker-card" role="dialog" aria-label={t("picker.title")} onKeyDown={onKeyDown}>
      <div className="picker-head">
        <span className="picker-title">{t("picker.title")}</span>
        <button
          type="button"
          className="translation-close"
          title={t("picker.close")}
          aria-label={t("picker.close")}
          onClick={hide}
        >
          <X size={14} />
        </button>
      </div>
      <div className="picker-search">
        <Search size={14} aria-hidden="true" />
        <input
          ref={inputRef}
          type="search"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          placeholder={t("picker.placeholder")}
          aria-label={t("picker.placeholder")}
        />
      </div>
      <div className="picker-toggle" role="group" aria-label={t("picker.mode")}>
        <button
          type="button"
          className={`picker-mode${!raw ? " is-active" : ""}`}
          aria-pressed={!raw}
          onClick={() => setRaw(false)}
        >
          {t("picker.cleaned")}
        </button>
        <button
          type="button"
          className={`picker-mode${raw ? " is-active" : ""}`}
          aria-pressed={raw}
          onClick={() => setRaw(true)}
        >
          {t("picker.raw")}
        </button>
      </div>
      {error ? (
        <div className="picker-error" role="alert">
          {error}
        </div>
      ) : null}
      <div className="picker-list" ref={listRef} role="listbox" aria-label={t("picker.title")}>
        {entries.length === 0 ? (
          <div className="picker-empty">
            {query.trim() ? t("picker.empty_search") : t("picker.empty")}
          </div>
        ) : (
          entries.map((entry, index) => (
            <button
              type="button"
              key={entry.id}
              role="option"
              data-picker-row="true"
              aria-selected={index === selected}
              data-index={index}
              className={`picker-row${index === selected ? " is-selected" : ""}`}
              onFocus={() => setSelected(index)}
              onMouseEnter={() => setSelected(index)}
              onClick={() => setSelected(index)}
              onDoubleClick={() => choose(entry, "insert")}
            >
              <div className="picker-row-meta">
                <span>{formatTime(entry.created_at)}</span>
                {entry.app ? <span className="picker-app">{entry.app}</span> : null}
                {raw && !entry.has_raw ? (
                  <span className="picker-no-raw">{t("picker.raw_missing")}</span>
                ) : null}
              </div>
              <div className="picker-row-text">{displayText(entry)}</div>
            </button>
          ))
        )}
      </div>
      <div className="picker-actions">
        <span className="picker-hint">{t("picker.keyboard_hint")}</span>
        <button
          type="button"
          className="vd-btn"
          disabled={entries.length === 0 || busy}
          onClick={() => choose(entries[selected], "copy")}
        >
          <Copy size={13} /> {t("picker.copy")}
        </button>
        <button
          type="button"
          className="vd-btn-cta"
          disabled={entries.length === 0 || busy}
          onClick={() => choose(entries[selected], "insert")}
        >
          <CornerDownLeft size={13} /> {t("picker.insert")}
        </button>
      </div>
    </div>
  );
}
