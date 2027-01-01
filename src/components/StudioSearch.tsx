import { useEffect, useId, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Search, X } from "lucide-react";
import type { StudioTab } from "../types";
import {
  STUDIO_TAB_LABEL_KEYS,
  buildStudioSearchEntries,
  searchStudioEntries,
  type StudioSearchHit,
} from "../lib/studioSearch";

export function StudioSearch({
  availableTabs,
  onNavigate,
}: {
  availableTabs: readonly StudioTab[];
  onNavigate: (tab: StudioTab, label: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState(false);
  const [activeIndex, setActiveIndex] = useState(0);
  const rootRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const skipFocusOpenRef = useRef(false);
  const listId = useId();
  const optionId = (index: number) => `${listId}-option-${index}`;

  const entries = useMemo(
    () =>
      buildStudioSearchEntries(
        (key) => t(key),
        i18n.language,
        availableTabs,
      ),
    [t, i18n.language, availableTabs],
  );
  const results = useMemo(
    () =>
      searchStudioEntries(entries, query, (tab) =>
        typeof t(STUDIO_TAB_LABEL_KEYS[tab]) === "string"
          ? t(STUDIO_TAB_LABEL_KEYS[tab])
          : tab,
      ),
    [entries, query, t],
  );

  useEffect(() => {
    setActiveIndex(0);
  }, [query]);

  useEffect(() => {
    const onPointerDown = (event: PointerEvent) => {
      if (!rootRef.current?.contains(event.target as Node)) setOpen(false);
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, []);

  const showPanel = open && query.trim().length > 0;
  const showPanelRef = useRef(false);
  showPanelRef.current = showPanel;
  useEffect(() => {
    const onEscape = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || !showPanelRef.current) return;
      event.preventDefault();
      setOpen(false);
      setActiveIndex(0);
      // Focusing the input must not immediately reopen the popup.
      skipFocusOpenRef.current = true;
      inputRef.current?.focus();
      window.setTimeout(() => {
        skipFocusOpenRef.current = false;
      }, 0);
    };
    document.addEventListener("keydown", onEscape);
    return () => document.removeEventListener("keydown", onEscape);
  }, []);

  const choose = (hit: StudioSearchHit) => {
    setOpen(false);
    setQuery("");
    inputRef.current?.blur();
    onNavigate(hit.tab, hit.label);
  };

  const onKeyDown = (event: React.KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "ArrowDown") {
      event.preventDefault();
      if (!results.length) return;
      if (!open) {
        setOpen(true);
        setActiveIndex(0);
        return;
      }
      setActiveIndex((index) => (index + 1) % results.length);
      return;
    }
    if (event.key === "ArrowUp") {
      event.preventDefault();
      if (!results.length) return;
      if (!open) {
        setOpen(true);
        setActiveIndex(results.length - 1);
        return;
      }
      setActiveIndex((index) => (index - 1 + results.length) % results.length);
      return;
    }
    if (event.key === "Enter" && open && results[activeIndex]) {
      event.preventDefault();
      choose(results[activeIndex]);
      return;
    }
  };

  const onRootKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if (event.target === inputRef.current) return;
    if ((event.key === "ArrowDown" || event.key === "ArrowUp") && showPanel) {
      event.preventDefault();
      inputRef.current?.focus();
      if (!results.length) return;
      const delta = event.key === "ArrowDown" ? 1 : -1;
      setActiveIndex((index) => (index + delta + results.length) % results.length);
    }
  };

  const placeholder = t("studio_search.placeholder");
  const tabLabel = (tab: StudioTab) => {
    const value = t(STUDIO_TAB_LABEL_KEYS[tab]);
    return typeof value === "string" ? value : tab;
  };

  return (
    <div
      ref={rootRef}
      className="vd-card p-3 space-y-2"
      data-testid="studio-search"
      onKeyDown={onRootKeyDown}
    >
      <div className="relative flex items-center">
        <Search
          size={15}
          aria-hidden="true"
          className="absolute left-3 pointer-events-none"
          style={{ color: "var(--vd-muted)" }}
        />
        <input
          ref={inputRef}
          type="search"
          role="combobox"
          aria-label={placeholder}
          aria-expanded={showPanel}
          aria-controls={showPanel ? listId : undefined}
          aria-autocomplete="list"
          aria-activedescendant={
            showPanel && results[activeIndex] ? optionId(activeIndex) : undefined
          }
          className="vd-input w-full pl-9 pr-9"
          placeholder={placeholder}
          value={query}
          onChange={(event) => {
            setQuery(event.target.value);
            setOpen(true);
          }}
          onFocus={() => {
            if (skipFocusOpenRef.current) {
              skipFocusOpenRef.current = false;
              return;
            }
            if (query.trim()) setOpen(true);
          }}
          onKeyDown={onKeyDown}
        />
        {query && (
          <button
            type="button"
            className="absolute right-2 inline-flex items-center justify-center rounded p-1 border-0 cursor-pointer"
            style={{ background: "transparent", color: "var(--vd-muted)" }}
            aria-label={t("studio_search.clear")}
            title={t("studio_search.clear")}
            onClick={() => {
              setQuery("");
              setOpen(false);
              inputRef.current?.focus();
            }}
          >
            <X size={14} aria-hidden="true" />
          </button>
        )}
      </div>
      {showPanel && (
        <div
          id={listId}
          role="listbox"
          aria-label={t("studio_search.results")}
          className="max-h-72 overflow-y-auto space-y-0.5"
        >
          {results.length === 0 ? (
            <div
              role="status"
              className="px-2 py-1.5 text-[11px]"
              style={{ color: "var(--vd-muted)" }}
            >
              {t("studio_search.no_results")}
            </div>
          ) : (
            results.map((hit, index) => (
              <button
                key={`${hit.key}-${hit.tab}`}
                id={optionId(index)}
                type="button"
                role="option"
                tabIndex={-1}
                aria-selected={index === activeIndex}
                className="w-full flex items-center justify-between gap-3 px-2 py-1.5 rounded-md border-0 text-left cursor-pointer"
                style={{
                  background:
                    index === activeIndex ? "var(--vd-pill-bg)" : "transparent",
                  color: "var(--vd-text)",
                }}
                onMouseEnter={() => setActiveIndex(index)}
                onClick={() => choose(hit)}
              >
                <span className="text-[12px] truncate">{hit.label}</span>
                <span
                  className="text-[10px] shrink-0"
                  style={{ color: "var(--vd-muted)" }}
                >
                  {tabLabel(hit.tab)}
                </span>
              </button>
            ))
          )}
        </div>
      )}
      <p className="text-[11px] m-0" style={{ color: "var(--vd-muted)" }}>
        {t("studio_search.hint")}
      </p>
    </div>
  );
}
