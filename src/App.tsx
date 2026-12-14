import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { FlyoutView } from "./components/FlyoutView";
import { NoticePanel } from "./components/NoticePanel";
import { StudioView } from "./components/StudioView";
import { useVoiceDeck } from "./hooks/useVoiceDeck";
import type { StudioTab, Surface } from "./types";

function detectSurface(): Surface {
  try {
    const label = getCurrentWebviewWindow().label;
    if (label === "studio") return "studio";
  } catch {
    // Fallback to query string in browser preview
  }
  const params = new URLSearchParams(window.location.search);
  return params.get("surface") === "studio" ? "studio" : "flyout";
}

const VALID_TABS: StudioTab[] = ["overview", "history", "chat", "io", "rules", "vocab", "models", "slm", "components", "system"];

function App() {
  const [surface] = useState<Surface>(() => detectSurface());
  const [studioTab, setStudioTab] = useState<StudioTab>("overview");
  const [checkTick, setCheckTick] = useState(0);

  const onFileTranscribed = useCallback(() => {
    if (surface === "studio") {
      setStudioTab("history");
    }
  }, [surface]);

  const deck = useVoiceDeck(onFileTranscribed);

  useEffect(() => {
    if (surface !== "studio") return;
    const unNav = listen<string>("studio-navigate", (e) => {
      if (VALID_TABS.includes(e.payload as StudioTab)) {
        setStudioTab(e.payload as StudioTab);
      }
    });
    const unUpd = listen("check-updates", () => {
      setStudioTab("system");
      setCheckTick((n) => n + 1);
    });
    const unBlocked = listen<unknown>("ai-request-blocked", (e) => {
      try {
        sessionStorage.setItem("vd-ai-blocked", JSON.stringify(e.payload));
      } catch {
        // Storage can be unavailable in a restricted webview.
      }
    });
    return () => {
      unNav.then((f) => f());
      unUpd.then((f) => f());
      unBlocked.then((f) => f());
    };
  }, [surface]);

  if (surface === "studio") {
    return (
      <>
        <NoticePanel />
        <StudioView
          deck={deck}
          tab={studioTab}
          setTab={setStudioTab}
          checkTick={checkTick}
        />
      </>
    );
  }

  return (
    <>
      <NoticePanel />
      <FlyoutView deck={deck} />
    </>
  );
}

export default App;
