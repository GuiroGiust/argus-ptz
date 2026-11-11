import { Component, type ErrorInfo, type ReactNode } from "react";

type Props = { children: ReactNode };
type State = { error: Error | null };

export class ErrorBoundary extends Component<Props, State> {
  state: State = { error: null };

  static getDerivedStateFromError(error: Error): State {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo): void {
    console.error(error, info);
  }

  render() {
    if (this.state.error !== null) {
      return (
        <div className="flex h-full w-full items-center justify-center bg-surface-primary">
          <div className="flex flex-col items-center gap-3 px-6 text-center">
            <p className="text-sm text-content-secondary">Something went wrong.</p>
            <button
              type="button"
              className="rounded-md px-5 py-2 text-sm font-medium bg-accent text-white hover:brightness-110 active:brightness-90 transition-all"
              onClick={() => {
                location.reload();
              }}
            >
              Reload
            </button>
          </div>
        </div>
      );
    }

    return this.props.children;
  }
}
