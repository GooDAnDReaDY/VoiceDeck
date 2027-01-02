import ReactDOM from "react-dom/client";
import ResultPanel from "./ResultPanel";
import { ErrorBoundary } from "../components/ErrorBoundary";
import "../i18n";
import "../styles.css";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(<ErrorBoundary compact>
      <ResultPanel />
    </ErrorBoundary>);
