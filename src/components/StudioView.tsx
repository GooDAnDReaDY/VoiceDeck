import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Activity, BookOpen, Cpu, History as HistoryIcon, Languages, LayoutGrid, MessageSquare, Package, Sliders, Sparkles, Users } from "lucide-react";
import { LogoMark } from "./LogoMark";
import { Segmented, StatusPill } from "./UiControls";
import { ErrorBoundary } from "./ErrorBoundary";
import { HistoryTab, ModelsTab, OverviewTab } from "./StudioTabsPrimary";
import { ChatTab, InputOutputTab, RulesTab, SystemTab, ComponentsTab, VocabTab } from "./StudioTabsConfig";
import { MeetingsTab } from "./MeetingsTab";
import { LocalLlmCard } from "./LocalLlmCard";
import type { StudioTab } from "../types";
import type { useVoiceDeck } from "../hooks/useVoiceDeck";
import { findStudioSearchTarget } from "../lib/studioSearch";

type DeckState = ReturnType<typeof useVoiceDeck>;

const SIMPLE_TABS: StudioTab[] = ["overview", "meeting", "history", "io", "models"];

export function StudioView({
  deck,
  tab,
  setTab,
  checkTick,
}: {
  deck: DeckState;
  tab: StudioTab;
  setTab: (t: StudioTab) => void;
  checkTick: number;
}) {
  const { t, theme, setTheme, phase, recording, transcribing, fileBusy, version, error } = deck;
  // Hidden until the backend confirms support; an IPC failure keeps the safe
  // default instead of showing a tab that cannot work.
  const [meetingSupported, setMeetingSupported] = useState(false);
  const [searchTarget, setSearchTarget] = useState<{
    tab: StudioTab;
    label: string;
    nonce: number;
  } | null>(null);
  const highlightedSearchTarget = useRef<HTMLElement | null>(null);
  useEffect(() => {
    invoke<{ meetings?: boolean }>("platform_caps")
      .then((caps) => setMeetingSupported(caps.meetings === true))
      .catch(() => {});
  }, []);

  const openComponents = () => {
    setTab("components");
  };

  const simple = deck.uiMode !== "expert";
  const simpleTabs = SIMPLE_TABS;
  const availableTabs = useMemo(
    () =>
      (
        [
          "overview",
          "meeting",
          "history",
          "chat",
          "io",
          "rules",
          "vocab",
          "models",
          "slm",
          "components",
          "system",
        ] as StudioTab[]
      ).filter((candidate) => candidate !== "meeting" || meetingSupported),
    [meetingSupported],
  );
  type NavGroup = {
    label: string;
    items: { id: StudioTab; icon: typeof LayoutGrid; title: string }[];
  };
  const rawGroups: NavGroup[] = simple
    ? [
        {
          label: t("nav.work"),
          items: [
            { id: "overview", icon: LayoutGrid, title: t("nav.overview") },
            { id: "meeting", icon: Users, title: t("nav.meeting") },
            { id: "history", icon: HistoryIcon, title: t("nav.history") },
          ],
        },
        {
          label: t("nav.config"),
          items: [
            { id: "io", icon: Sliders, title: t("nav.io") },
            { id: "models", icon: Cpu, title: t("nav.models") },
          ],
        },
      ]
    : [
        {
          label: t("nav.work"),
          items: [
            { id: "overview", icon: LayoutGrid, title: t("nav.overview") },
            { id: "meeting", icon: Users, title: t("nav.meeting") },
            { id: "history", icon: HistoryIcon, title: t("nav.history") },
            { id: "chat", icon: MessageSquare, title: t("nav.chat") },
          ],
        },
        {
          label: t("nav.config"),
          items: [
            { id: "io", icon: Sliders, title: t("nav.io") },
            { id: "rules", icon: BookOpen, title: t("nav.rules") },
            { id: "vocab", icon: Languages, title: t("nav.vocab") },
          ],
        },
        {
          label: t("nav.engine"),
          items: [
            { id: "models", icon: Cpu, title: t("nav.models") },
            { id: "slm", icon: Sparkles, title: t("nav.slm") },
            { id: "components", icon: Package, title: t("nav.components") },
            { id: "system", icon: Activity, title: t("nav.system") },
          ],
        },
      ];
  const groups: NavGroup[] = rawGroups.map((group) => ({
    ...group,
    items: group.items.filter((item) => item.id !== "meeting" || meetingSupported),
  }));
  const effectiveTab =
    (tab === "meeting" && !meetingSupported) || (simple && !simpleTabs.includes(tab))
      ? "overview"
      : tab;
  const changeMode = (next: "simple" | "expert") => {
    deck.setUiMode(next);
    if (next === "simple" && !simpleTabs.includes(tab)) setTab("overview");
  };
  useEffect(() => {
    if (tab === "meeting" && !meetingSupported) {
      setTab("overview");
      return;
    }
    if (!simple || simpleTabs.includes(tab)) return;
    const fallback: StudioTab =
      tab === "rules" || tab === "vocab"
        ? "io"
        : tab === "chat"
          ? "history"
          : tab === "components" || tab === "slm"
            ? "models"
            : "overview";
    setTab(fallback);
  }, [simple, simpleTabs, setTab, tab, meetingSupported]);
  useEffect(() => {
    if (!searchTarget || effectiveTab !== searchTarget.tab) return;
    let cancelled = false;
    let tries = 0;
    let timer = 0;
    const attempt = () => {
      if (cancelled) return;
      const root = document.querySelector(".studio-content");
      const target = root ? findStudioSearchTarget(root, searchTarget.label) : null;
      if (target) {
        const details = target.closest("details");
        if (details) details.open = true;
        highlightedSearchTarget.current?.classList.remove("vd-search-target");
        highlightedSearchTarget.current = target;
        target.classList.add("vd-search-target");
        target.scrollIntoView({ block: "center", behavior: "smooth" });
        timer = window.setTimeout(() => {
          if (highlightedSearchTarget.current === target) {
            target.classList.remove("vd-search-target");
            highlightedSearchTarget.current = null;
          }
          setSearchTarget(null);
        }, 2600);
        return;
      }
      if (tries++ < 20) {
        timer = window.setTimeout(attempt, 100);
      } else {
        setSearchTarget(null);
      }
    };
    // Give the newly selected tab one frame to render its cards.
    timer = window.setTimeout(attempt, 60);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
      if (highlightedSearchTarget.current) {
        highlightedSearchTarget.current.classList.remove("vd-search-target");
        highlightedSearchTarget.current = null;
      }
    };
  }, [searchTarget, effectiveTab]);
  const navigateFromSearch = (nextTab: StudioTab, label: string) => {
    if (nextTab === "meeting" && !meetingSupported) return;
    if (simple && !simpleTabs.includes(nextTab)) deck.setUiMode("expert");
    setTab(nextTab);
    setSearchTarget({ tab: nextTab, label, nonce: Date.now() });
  };
  const meetingActive = deck.meetingState !== "idle";
  return (
    <div className="studio-shell">
      <aside className="studio-sidebar">
        <div className="flex items-center gap-2.5 px-2 pb-5">
          <LogoMark size={28} />
          <div>
            <div className="font-bold text-sm leading-tight">{t("app.title")}</div>
            <div className="text-[11px]" style={{ color: "var(--vd-muted)" }}>
              {t("app.subtitle")}
            </div>
          </div>
        </div>

        <nav className="space-y-4 flex-1 overflow-y-auto" aria-label={t("nav.menu")}>
          {groups.map((grp) => (
            <div key={grp.label}>
              <div
                className="px-2.5 mb-1 text-[10px] font-bold uppercase tracking-wider"
                style={{ color: "var(--vd-muted)" }}
              >
                {grp.label}
              </div>
              <div className="space-y-0.5">
                {grp.items.map(({ id, icon: Icon, title }) => (
                  <button
                    key={id}
                    type="button"
                    onClick={() => setTab(id)}
                    aria-current={effectiveTab === id ? "page" : undefined}
                    className={`vd-nav-btn${effectiveTab === id ? " active" : ""}`}
                  >
                    <Icon size={15} strokeWidth={1.9} aria-hidden="true" />
                    <span>{title}</span>
                  </button>
                ))}
              </div>
            </div>
          ))}
        </nav>

        <div className="pt-3 border-t space-y-2.5" style={{ borderColor: "var(--vd-border)" }}>
          <div className="flex items-center justify-between px-1">
            <StatusPill
              phase={
                meetingActive
                  ? deck.meetingState === "recording"
                    ? t("meeting.recording")
                    : t("meeting.processing")
                  : phase
              }
              recording={recording || deck.meetingState === "recording"}
              busy={transcribing || fileBusy || deck.meetingState === "processing"}
            />
            <span className="mono text-[11px]" style={{ color: "var(--vd-muted)" }}>
              v{version}
            </span>
          </div>
          <div className="space-y-1">
            <div
              className="px-1 text-[10px] font-bold uppercase tracking-wider"
              style={{ color: "var(--vd-muted)" }}
            >
              {t("nav.interface")}
            </div>
            <Segmented
              value={deck.uiMode}
              options={[
                { value: "simple", label: t("nav.simple") },
                { value: "expert", label: t("nav.expert") },
              ]}
              onChange={changeMode}
            />
          </div>
          <div className="vd-subcard p-1 grid grid-cols-2 gap-1">
            <button
              type="button"
              onClick={() => setTheme("dark")}
              aria-pressed={theme === "dark"}
              className="py-1 rounded-md text-[11px] font-semibold border-0 cursor-pointer"
              style={{
                background: theme === "dark" ? "var(--vd-pill-bg)" : "transparent",
                color: theme === "dark" ? "var(--vd-text)" : "var(--vd-muted)",
              }}
            >
              {t("theme.dark")}
            </button>
            <button
              type="button"
              onClick={() => setTheme("light")}
              aria-pressed={theme === "light"}
              className="py-1 rounded-md text-[11px] font-semibold border-0 cursor-pointer"
              style={{
                background: theme === "light" ? "var(--vd-pill-bg)" : "transparent",
                color: theme === "light" ? "var(--vd-text)" : "var(--vd-muted)",
              }}
            >
              {t("theme.light")}
            </button>
          </div>
        </div>
      </aside>

      <main className="studio-content">
        <div className="view-fade h-full" key={effectiveTab}>
          {error && (
            <div
              className="mb-3 px-3.5 py-2 rounded-lg text-xs"
              style={{ background: "var(--vd-danger-soft)", color: "var(--vd-danger)" }}
            >
              {error}
            </div>
          )}
          {meetingActive && effectiveTab !== "meeting" && (
            <div
              className="mb-3 vd-card px-3.5 py-2 flex items-center justify-between gap-2 text-xs"
              style={{ borderLeftWidth: 3, borderLeftColor: "var(--vd-recording)" }}
            >
              <span>
                {deck.meetingState === "recording"
                  ? t("meeting.recording")
                  : t("meeting.processing")}
              </span>
              <button type="button" className="vd-btn" onClick={() => setTab("meeting")}>
                {t("nav.meeting")}
              </button>
            </div>
          )}
          <ErrorBoundary>
            {effectiveTab === "overview" && (
              <OverviewTab
                deck={deck}
                onNavigate={setTab}
                availableTabs={availableTabs}
                onSearchNavigate={navigateFromSearch}
              />
            )}
            {effectiveTab === "meeting" && <MeetingsTab deck={deck} />}
            {effectiveTab === "history" && <HistoryTab deck={deck} />}
            {effectiveTab === "chat" && <ChatTab deck={deck} />}
            {effectiveTab === "io" && <InputOutputTab deck={deck} onOpenComponents={openComponents} simple={simple} />}
            {effectiveTab === "rules" && <RulesTab deck={deck} />}
            {effectiveTab === "vocab" && <VocabTab deck={deck} />}
            {effectiveTab === "models" && <ModelsTab deck={deck} />}
            {effectiveTab === "slm" && <LocalLlmCard />}
            {effectiveTab === "components" && <ComponentsTab />}
            {effectiveTab === "system" && <SystemTab deck={deck} checkTick={checkTick} />}
          </ErrorBoundary>
        </div>
      </main>
    </div>
  );
}
