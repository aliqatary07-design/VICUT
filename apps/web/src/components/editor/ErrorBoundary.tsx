import { Component, type ReactNode } from "react";
import { t } from "#/lib/editor/index.ts";

/**
 * Mission 24 — error boundaries (route-level + per-panel).
 * A crashed panel shows a friendly fallback with retry/copy instead of a
 * blank screen or a stack trace. The top-level boundary in `__root.tsx`
 * covers router failures; `PanelBoundary` wraps each editor panel so one
 * panel's render bug never takes down the timeline + inspector + preview.
 *
 * Mission 33 — colours come from the editor tokens so the fallback matches the
 * dark shell instead of rendering a light-pink card inside it.
 */
interface BoundaryProps {
  label: string;
  children: ReactNode;
  onReset?: () => void;
}

interface BoundaryState {
  error: Error | null;
}

export class ErrorBoundary extends Component<BoundaryProps, BoundaryState> {
  state: BoundaryState = { error: null };

  static getDerivedStateFromError(error: Error): BoundaryState {
    return { error };
  }

  componentDidCatch(error: Error): void {
    // Intentionally console-only: no telemetry in the open-source client.
    try {
      console.error(`[vicut:${this.props.label}]`, error);
    } catch {
      // Ignore logging failures.
    }
  }

  private handleRetry = (): void => {
    this.setState({ error: null });
    this.props.onReset?.();
  };

  private handleCopy = async (): Promise<void> => {
    const detail = this.state.error ? `${this.state.error.name}: ${this.state.error.message}` : "unknown error";
    try {
      await navigator.clipboard.writeText(`[${this.props.label}] ${detail}`);
    } catch {
      // Clipboard may be unavailable (permissions/SSR) — non-fatal.
    }
  };

  render(): ReactNode {
    if (!this.state.error) return this.props.children;
    const error = this.state.error;
    return (
      <section
        role="alert"
        aria-label={t("error.panelTitle")}
        className="rounded-md border border-destructive/60 bg-destructive/10 p-3"
      >
        <h2 className="m-0 text-[13px] font-semibold">{t("error.panelTitle")}</h2>
        <p className="mt-1 mb-2 text-[11px] text-foreground/80">{t("error.panelHint")}</p>
        <details className="mb-2 text-[11px]">
          <summary style={{ cursor: "pointer" }}>
            {this.props.label} — {error.name}
          </summary>
          <code style={{ wordBreak: "break-word" }}>{error.message}</code>
        </details>
        <div className="flex gap-2">
          <button type="button" onClick={this.handleRetry}>
            {t("error.retry")}
          </button>
          <button type="button" onClick={() => void this.handleCopy()}>
            {t("error.copy")}
          </button>
        </div>
      </section>
    );
  }
}

/** Per-panel boundary with a stable label (used throughout the editor). */
export function PanelBoundary({ label, children }: { label: string; children: ReactNode }) {
  return <ErrorBoundary label={label}>{children}</ErrorBoundary>;
}