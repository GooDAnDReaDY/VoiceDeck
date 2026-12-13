import { Activity, BookOpen, Cpu, History as HistoryIcon, Languages, LayoutGrid, MessageSquare, Package, Sliders, Sparkles } from "lucide-react";
import { LogoMark } from "./LogoMark";
import { StatusPill } from "./UiControls";
import { HistoryTab, ModelsTab, OverviewTab } from "./StudioTabsPrimary";
import { ChatTab, InputOutputTab, RulesTab, SystemTab, ComponentsTab, VocabTab } from "./StudioTabsConfig";
import { LocalLlmCard } from "./LocalLlmCard";
import type { StudioTab } from "../types";
import type { useVoiceDeck } from "../hooks/useVoiceDeck";

type DeckState = ReturnType<typeof useVoiceDeck>;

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

  const openComponents = () => {
    setTab("components");
  };

  const groups: { label: string; items: { id: StudioTab; icon: typeof LayoutGrid; title: string }[] }[] = [
    {
      label: t("nav.work"),
      items: [
        { id: "overview", icon: LayoutGrid, title: t("nav.overview") },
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

        <nav className="space-y-4 flex-1 overflow-y-auto">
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
                    className={`vd-nav-btn${tab === id ? " active" : ""}`}
                  >
                    <Icon size={15} strokeWidth={1.9} />
                    <span>{title}</span>
                  </button>
                ))}
              </div>
            </div>
          ))}
        </nav>

        <div className="pt-3 border-t space-y-2.5" style={{ borderColor: "var(--vd-border)" }}>
          <div className="flex items-center justify-between px-1">
            <StatusPill phase={phase} recording={recording} busy={transcribing || fileBusy} />
            <span className="mono text-[11px]" style={{ color: "var(--vd-muted)" }}>
              v{version}
            </span>
          </div>
          <div className="vd-subcard p-1 grid grid-cols-2 gap-1">
            <button
              type="button"
              onClick={() => setTheme("dark")}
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
        <div className="view-fade h-full" key={tab}>
          {error && (
            <div
              className="mb-3 px-3.5 py-2 rounded-lg text-xs"
              style={{ background: "var(--vd-danger-soft)", color: "var(--vd-danger)" }}
            >
              {error}
            </div>
          )}
          {tab === "overview" && <OverviewTab deck={deck} onNavigate={setTab} />}
          {tab === "history" && <HistoryTab deck={deck} />}
          {tab === "chat" && <ChatTab deck={deck} />}
          {tab === "io" && <InputOutputTab deck={deck} onOpenComponents={openComponents} />}
          {tab === "rules" && <RulesTab deck={deck} />}
          {tab === "vocab" && <VocabTab deck={deck} />}
          {tab === "models" && <ModelsTab deck={deck} />}
          {tab === "slm" && <LocalLlmCard />}
          {tab === "components" && <ComponentsTab />}
          {tab === "system" && <SystemTab deck={deck} checkTick={checkTick} />}
        </div>
      </main>
    </div>
  );
}
