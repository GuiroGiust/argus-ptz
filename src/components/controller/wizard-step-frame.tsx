import type { ReactNode } from "react";

/**
 * Wizard step shell. The body scrolls; the action row is a sibling, so it
 * stays on screen when the dialog is capped at the viewport.
 */
export function WizardStepFrame({
  children,
  footer,
}: {
  children: ReactNode;
  footer?: ReactNode;
}) {
  return (
    <div className="flex flex-col min-h-0">
      <div data-dialog-body className="min-h-0 overflow-y-auto px-6 pt-6 scrollbar-thin">
        <div className="space-y-6">{children}</div>
      </div>
      {footer != null && (
        <div data-dialog-footer className="shrink-0 px-6 pb-6 pt-6">
          {footer}
        </div>
      )}
    </div>
  );
}
