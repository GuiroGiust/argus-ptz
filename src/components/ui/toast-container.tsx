import { useEffect } from "react";
import {
  armToastTimers,
  clearToastTimers,
  useToastStore,
  type ToastKind,
} from "../../stores/toast-store";

const KIND_LABEL: Record<ToastKind, string> = {
  error: "Error",
  warning: "Warning",
  success: "Success",
  info: "Notice",
};

/**
 * Spec §7.3 / §9.3: top-right stack. Theme colors come from the CSS variables
 * (`bg-surface-*`, `text-content-*`, `border`, `accent`), so light and dark both apply.
 */
export function ToastContainer() {
  const toasts = useToastStore((s) => s.toasts);
  const dismiss = useToastStore((s) => s.dismiss);

  useEffect(() => {
    armToastTimers();
    return () => {
      clearToastTimers();
    };
  }, []);

  return (
    <div
      role="status"
      aria-live="polite"
      // Title bar is h-10. Sit just under it so an error does not cover the window controls.
      className="fixed top-12 right-4 z-[250] flex w-max max-w-[min(24rem,calc(100vw-2rem))] flex-col gap-2 text-content-primary"
    >
      {toasts.map((toast) => (
        <div
          key={toast.id}
          data-toast-kind={toast.kind}
          className={`pointer-events-auto rounded-lg border bg-surface-primary px-3 py-2 shadow-lg ${
            toast.kind === "error" ? "border-accent border-l-4" : "border-border"
          }`}
        >
          <div className="flex items-start gap-3">
            <div className="min-w-0 flex-1">
              <p className="text-[10px] font-semibold uppercase tracking-wide text-accent">
                {KIND_LABEL[toast.kind]}
              </p>
              <p className="mt-0.5 text-xs leading-snug break-words">{toast.message}</p>
            </div>
            <button
              type="button"
              aria-label="Dismiss"
              onClick={() => dismiss(toast.id)}
              className="shrink-0 text-sm leading-none text-content-secondary hover:text-content-primary"
            >
              ×
            </button>
          </div>
        </div>
      ))}
    </div>
  );
}
