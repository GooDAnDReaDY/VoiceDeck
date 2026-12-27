import { Component, type ErrorInfo, type ReactNode } from "react";
import { useTranslation } from "react-i18next";

type Props = {
  children: ReactNode;
  /** Tight layout for the flyout and the overlay island. */
  compact?: boolean;
  /**
   * Retry on its own after this many milliseconds. For surfaces the user
   * cannot click (the click-through overlay island), where a blank state is
   * better than a broken one and the next backend event redraws the view.
   */
  autoResetMs?: number;
};

type State = { error: Error | null };

function ErrorFallback({
  error,
  compact,
  onRetry,
}: {
  error: Error;
  compact?: boolean;
  onRetry: () => void;
}) {
  const { t } = useTranslation();
  return (
    <div
      role="alert"
      data-testid="error-boundary"
      className="vd-card"
      style={{
        margin: compact ? 8 : 16,
        padding: compact ? "10px 12px" : "16px 18px",
        display: "flex",
        flexDirection: "column",
        gap: 8,
        borderLeftWidth: 3,
        borderLeftColor: "var(--vd-danger)",
      }}
    >
      <div style={{ fontSize: 13, fontWeight: 600, color: "var(--vd-text)" }}>
        {t("error_boundary.title")}
      </div>
      <div style={{ fontSize: 12, color: "var(--vd-muted)" }}>
        {t("error_boundary.body")}
      </div>
      <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
        <button type="button" className="vd-btn" onClick={onRetry}>
          {t("error_boundary.retry")}
        </button>
        <button type="button" className="vd-btn" onClick={() => window.location.reload()}>
          {t("error_boundary.reload")}
        </button>
      </div>
      {!compact && (
        <details style={{ fontSize: 11, color: "var(--vd-muted)" }}>
          <summary>{t("error_boundary.details")}</summary>
          <pre style={{ whiteSpace: "pre-wrap", margin: "6px 0 0" }}>{String(error.message || error)}</pre>
        </details>
      )}
    </div>
  );
}

/**
 * Keeps a rendering error inside the view that caused it (#448): the
 * navigation, the tray and dictation keep working, and the user gets a card
 * with a retry instead of a blank window.
 */
export class ErrorBoundary extends Component<Props, State> {
  state: State = { error: null };
  private timer: number | null = null;

  static getDerivedStateFromError(error: Error): State {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    console.error("VoiceDeck view failed to render", error, info.componentStack);
    if (this.props.autoResetMs) {
      this.timer = window.setTimeout(() => this.setState({ error: null }), this.props.autoResetMs);
    }
  }

  componentWillUnmount() {
    if (this.timer !== null) window.clearTimeout(this.timer);
  }

  render() {
    if (!this.state.error) return this.props.children;
    if (this.props.autoResetMs && this.props.compact) return null;
    return (
      <ErrorFallback
        error={this.state.error}
        compact={this.props.compact}
        onRetry={() => this.setState({ error: null })}
      />
    );
  }
}
