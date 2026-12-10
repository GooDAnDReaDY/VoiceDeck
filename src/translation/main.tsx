import ReactDOM from "react-dom/client";
import TranslationWindow from "./TranslationWindow";
import "../i18n";
import "../styles.css";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <TranslationWindow />,
);
