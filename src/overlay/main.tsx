import ReactDOM from "react-dom/client";
import Overlay from "./Overlay";
import "../styles.css";

// Overlay window: transparent, never focusable; state is driven by Tauri
// events in later milestones (#4, #10). Static idle/recording stub for now.
ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <Overlay />,
);
