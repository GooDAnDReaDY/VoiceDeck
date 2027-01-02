import ReactDOM from "react-dom/client";
import TranslationWindow from "./TranslationWindow";
import { ErrorBoundary } from "../components/ErrorBoundary";
import "../i18n";
import "../styles.css";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <ErrorBoundary compact>
      <TranslationWindow />
    </ErrorBoundary>,
);
