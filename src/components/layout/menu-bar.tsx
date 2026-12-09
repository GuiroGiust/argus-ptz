import { useEffect, useState, useCallback, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { nextLayoutMode, useUiStore, type LayoutMode } from "../../stores/ui-store";
import { useCameraStore } from "../../stores/camera-store";
import { useToastStore } from "../../stores/toast-store";
import { getErrorMessage } from "../../lib/error-message";
import { getAppWindow } from "../../lib/safe-window";

const RESIZE_COALESCE_MS = 100;

const appWindow = getAppWindow();

function SunIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
      <circle cx="12" cy="12" r="5" />
      <path d="M12 1v2M12 21v2M4.22 4.22l1.42 1.42M18.36 18.36l1.42 1.42M1 12h2M21 12h2M4.22 19.78l1.42 1.42M18.36 5.64l1.42 1.42" />
    </svg>
  );
}

function MoonIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
      <path d="M21 12.79A9 9 0 1111.21 3 7 7 0 0021 12.79z" />
    </svg>
  );
}

function CrosshairIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
      <circle cx="12" cy="12" r="4" />
      <path d="M12 2v4M12 18v4M2 12h4M18 12h4" />
    </svg>
  );
}

function GridIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
      <rect x="3" y="3" width="7" height="7" rx="1" />
      <rect x="14" y="3" width="7" height="7" rx="1" />
      <rect x="3" y="14" width="7" height="7" rx="1" />
      <rect x="14" y="14" width="7" height="7" rx="1" />
    </svg>
  );
}

function PipIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
      <rect x="2" y="3" width="20" height="18" rx="2" />
      <rect x="11" y="11" width="9" height="8" rx="1" fill="currentColor" className="text-surface-secondary" stroke="currentColor" />
    </svg>
  );
}

function PopoutIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
      <rect x="3" y="4" width="12" height="10" rx="1.5" />
      <path d="M13 14h6a1.5 1.5 0 0 0 1.5-1.5V8" />
      <path d="M16 6l4 4M20 6v4h-4" />
    </svg>
  );
}

function ListIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
      <path d="M8 6h13M8 12h13M8 18h13" />
      <path d="M4 6h.01M4 12h.01M4 18h.01" />
    </svg>
  );
}

function layoutToggleLabel(mode: LayoutMode): string {
  const next = nextLayoutMode(mode);
  if (next === "grid") return "Switch to grid";
  if (next === "list") return "Switch to list";
  return "Switch to PiP";
}

function LayoutToggleIcon({ mode }: { mode: LayoutMode }) {
  const next = nextLayoutMode(mode);
  if (next === "grid") return <GridIcon className="h-4 w-4" />;
  if (next === "list") return <ListIcon className="h-4 w-4" />;
  return <PipIcon className="h-4 w-4" />;
}

function MinimizeIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
      <rect x="6" y="14" width="12" height="2" rx="1" />
    </svg>
  );
}

function MaximizeIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
      <rect x="6" y="7" width="12" height="12" rx="1.5" />
    </svg>
  );
}

function RestoreIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
      <rect x="7" y="9" width="10" height="10" rx="1" fill="none" />
      <rect x="9" y="7" width="10" height="10" rx="1" fill="currentColor" className="text-surface-secondary" />
    </svg>
  );
}

function CloseIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
      <path d="M7 7l10 10M17 7l-10 10" />
    </svg>
  );
}

export function TitleBar() {
  const [maximized, setMaximized] = useState(false);
  const theme = useUiStore((s) => s.theme);
  const toggleTheme = useUiStore((s) => s.toggleTheme);
  const layoutMode = useUiStore((s) => s.layoutMode);
  const toggleLayoutMode = useUiStore((s) => s.toggleLayoutMode);
  const activeNav = useUiStore((s) => s.activeNav);
  const activeCameraId = useCameraStore((s) => s.activeCameraId);

  // Single-flight: a second click while the window is being built would race the same label.
  const openingPopoutRef = useRef(false);
  const openPopout = useCallback(() => {
    if (openingPopoutRef.current) return;
    openingPopoutRef.current = true;
    invoke("open_popout_window")
      .catch((err: unknown) => {
        useToastStore
          .getState()
          .push(`Couldn't open the pop-out window: ${getErrorMessage(err)}`, "error");
      })
      .finally(() => {
        openingPopoutRef.current = false;
      });
  }, []);

  useEffect(() => {
    let cancelled = false;
    let seq = 0;
    // Resize-driven reads only. The mount read can still be outstanding;
    // seq drops it if a newer reply lands first.
    let inFlight = false;
    let queued = false;
    let timer: ReturnType<typeof setTimeout> | null = null;

    const clearTimer = () => {
      if (timer !== null) {
        clearTimeout(timer);
        timer = null;
      }
    };

    const readMaximized = () => {
      const mySeq = ++seq;
      return appWindow
        .isMaximized()
        .then((isMax) => {
          if (!cancelled && mySeq === seq) setMaximized(isMax);
        })
        .catch((error: unknown) => {
          console.error(error);
        });
    };

    void readMaximized();

    // A drag emits onResized on every pointer move. One trailing read per
    // quiet window, and at most one of those reads in flight.
    const readAfterResize = () => {
      if (cancelled) return;
      if (inFlight) {
        queued = true;
        seq += 1;
        return;
      }
      inFlight = true;
      queued = false;
      void readMaximized().finally(() => {
        inFlight = false;
        if (cancelled || !queued) return;
        queued = false;
        if (timer !== null) return;
        readAfterResize();
      });
    };

    const unlistenPromise = appWindow.onResized(() => {
      if (cancelled) return;
      clearTimer();
      timer = setTimeout(() => {
        timer = null;
        readAfterResize();
      }, RESIZE_COALESCE_MS);
    });

    return () => {
      cancelled = true;
      clearTimer();
      unlistenPromise.then((unlisten) => unlisten()).catch(console.error);
    };
  }, []);

  const handleMaximizeToggle = useCallback(() => {
    // onResized updates the icon after the window actually changes size.
    appWindow.toggleMaximize().catch(console.error);
  }, []);

  return (
    // Tauri 2.11 drag.js: "deep" drags non-clickable descendants (label + SVG icon).
    // A bare attribute is self-only, so the icon never hit-tests as a drag target.
    // Double-click maximize stays in drag.js (internal_toggle_maximize).
    <header
      data-tauri-drag-region="deep"
      className="flex h-10 shrink-0 items-center justify-between bg-surface-secondary select-none"
    >
      <div className="flex h-full items-center gap-2 px-4">
        <CrosshairIcon className="h-5 w-5 text-accent" />
        <span className="text-sm font-semibold text-content-primary tracking-wide">
          Argus PTZ
        </span>
      </div>

      <nav className="flex h-full" data-tauri-drag-region="false">
        <div className="mx-1 w-px bg-border" />
        <WindowButton
          onClick={toggleTheme}
          label={theme === "dark" ? "Switch to light" : "Switch to dark"}
          ariaLabel="toggle-theme"
        >
          {theme === "dark" ? <SunIcon className="h-4 w-4" /> : <MoonIcon className="h-4 w-4" />}
        </WindowButton>
        {activeNav === "cameras" && (
          <>
            <div className="mx-1 w-px bg-border" />
            <WindowButton
              onClick={toggleLayoutMode}
              label={layoutToggleLabel(layoutMode)}
              ariaLabel="toggle-layout"
            >
              <LayoutToggleIcon mode={layoutMode} />
            </WindowButton>
            <WindowButton
              onClick={openPopout}
              label="Open active camera in new window"
              ariaLabel="popout-active-camera"
              disabled={!activeCameraId}
            >
              <PopoutIcon className="h-4 w-4" />
            </WindowButton>
          </>
        )}
        <div className="mx-1 w-px bg-border" />

        <WindowButton onClick={() => { appWindow.minimize().catch(console.error); }} label="Minimize" ariaLabel="minimize">
          <MinimizeIcon className="h-[14px] w-[14px]" />
        </WindowButton>

        <WindowButton
          onClick={handleMaximizeToggle}
          label={maximized ? "Restore" : "Maximize"}
          ariaLabel={maximized ? "restore" : "maximize"}
        >
          {maximized ? <RestoreIcon className="h-[14px] w-[14px]" /> : <MaximizeIcon className="h-[14px] w-[14px]" />}
        </WindowButton>

        <WindowButton
          onClick={() => { appWindow.close().catch(console.error); }}
          label="Close"
          ariaLabel="close"
          className="hover:bg-red-600 hover:text-white active:bg-red-700"
        >
          <CloseIcon className="h-[14px] w-[14px]" />
        </WindowButton>
      </nav>
    </header>
  );
}

interface WindowButtonProps {
  onClick: () => void;
  label: string;
  ariaLabel: string;
  children: React.ReactNode;
  className?: string;
  disabled?: boolean;
}

function WindowButton({
  onClick,
  label,
  ariaLabel,
  children,
  className = "",
  disabled = false,
}: WindowButtonProps) {
  return (
    <button
      type="button"
      data-tauri-drag-region="false"
      aria-label={ariaLabel}
      title={label}
      disabled={disabled}
      onClick={() => {
        if (!disabled) onClick();
      }}
      className={`flex h-full w-11 items-center justify-center text-content-secondary outline-none transition-colors
        hover:bg-surface-tertiary hover:text-content-primary active:brightness-90
        disabled:cursor-default disabled:opacity-40 disabled:hover:bg-transparent disabled:hover:text-content-secondary ${className}`}
    >
      {children}
    </button>
  );
}
