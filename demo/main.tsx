import React from "react";
import ReactDOM from "react-dom/client";
import "../src/styles.css";
import "../src/index.css";
import { installDemoMock } from "./mock";

async function start() {
  installDemoMock();
  await import("../src/i18n");
  const { default: App } = await import("../src/App");
  const banner = document.createElement("div");
  banner.id = "vd-demo-banner";
  banner.textContent =
    "Interactive demo · simulated data · voice input and real transcription are disabled";
  banner.style.cssText =
    "position:fixed;left:50%;bottom:12px;transform:translateX(-50%);z-index:9999;padding:7px 12px;border-radius:999px;background:#111318;color:#eef0f5;border:1px solid rgba(255,255,255,.16);font:500 11px/1.3 system-ui,sans-serif;box-shadow:0 8px 24px rgba(0,0,0,.28);white-space:nowrap;max-width:94vw;overflow:hidden;text-overflow:ellipsis;pointer-events:none";
  document.body.appendChild(banner);
  ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
    <React.StrictMode>
      <App />
    </React.StrictMode>,
  );
}

void start();
