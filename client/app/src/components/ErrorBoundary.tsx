import { Component, type ErrorInfo, type ReactNode } from "react";

interface Props {
  children: ReactNode;
}

interface State {
  error: Error | null;
}

export class ErrorBoundary extends Component<Props, State> {
  state: State = { error: null };

  static getDerivedStateFromError(error: Error): State {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    console.error("NovaDesk UI boundary caught error:", error, info.componentStack);
  }

  render() {
    if (this.state.error) {
      const zh = typeof document !== "undefined" && document.documentElement.lang.startsWith("zh");
      return (
        <main className="uu-error-boundary" role="alert">
          <h1>{zh ? "界面遇到异常" : "Something went wrong"}</h1>
          <p>{this.state.error.message || String(this.state.error)}</p>
          <button
            type="button"
            className="primary"
            onClick={() => window.location.reload()}
          >
            {zh ? "重新加载界面" : "Reload interface"}
          </button>
        </main>
      );
    }
    return this.props.children;
  }
}
