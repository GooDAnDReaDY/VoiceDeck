import ReactDOM from "react-dom/client";
import { ErrorBoundary } from "../components/ErrorBoundary";
import Overlay from "./Overlay";
import "../styles.css";

// Overlay window: transparent, never focusable; state is driven by Tauri
// events in later milestones (#4, #10). Static idle/recording stub for now.
ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  // The island cannot be clicked: a failed render leaves it empty and it
  // comes back by itself, in time for the next state event (#448).
  <ErrorBoundary compact autoResetMs={2000}>
    <Overlay />
  </ErrorBoundary>,
);
