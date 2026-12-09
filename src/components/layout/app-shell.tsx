import { lazy, Suspense, useEffect, useMemo } from "react";
import { useUiStore, type NavSection } from "../../stores/ui-store";
import { useControllerStore } from "../../stores/controller-store";
import { useTauri } from "../../hooks/use-tauri";

// Heavy panels are code-split so the shell (title bar + sidebar) paints first.
const CameraGrid = lazy(() =>
  import("../camera/camera-grid").then((m) => ({ default: m.CameraGrid })),
);
const PtzControlPanel = lazy(() =>
  import("../ptz/ptz-control-panel").then((m) => ({ default: m.PtzControlPanel })),
);
const ControllerRemapDialog = lazy(() =>
  import("../controller/controller-remap-dialog").then((m) => ({
    default: m.ControllerRemapDialog,
  })),
);
const CameraConfigPanel = lazy(() =>
  import("../config/camera-config-dialog").then((m) => ({ default: m.CameraConfigPanel })),
);
const AdvancedFeaturesPanel = lazy(() =>
  import("../advanced/advanced-features-panel").then((m) => ({
    default: m.AdvancedFeaturesPanel,
  })),
);
const HotkeysPanel = lazy(() =>
  import("../hotkeys/hotkeys-panel").then((m) => ({
    default: m.HotkeysPanel,
  })),
);

const SIDEBAR_EXPANDED = 200;
const SIDEBAR_COLLAPSED = 48;

const GRID_STYLES = {
  display: "grid",
  gridTemplateColumns: "repeat(auto-fill, minmax(360px, 1fr))",
  gap: "1rem",
  alignContent: "start" as const,
};

const NAV_ITEMS: { section: NavSection; label: string }[] = [
  { section: "cameras", label: "Cameras" },
  { section: "settings", label: "Settings" },
  { section: "controller", label: "Controller" },
  { section: "hotkeys", label: "Hotkeys" },
  { section: "advanced", label: "Advanced" },
];

export function AppShell() {
  const sidebarOpen = useUiStore((s) => s.sidebarOpen);
  const setSidebarOpen = useUiStore((s) => s.setSidebarOpen);
  const activeNav = useUiStore((s) => s.activeNav);
  const layoutMode = useUiStore((s) => s.layoutMode);
  const remapDialogOpen = useUiStore((s) => s.remapDialogOpen);
  const { setPtzInputArmed } = useMemo(() => useTauri(), []);

  // Sticks + discrete camera actions only on Main Cameras, and never while Remap is open.
  useEffect(() => {
    const armed = activeNav === "cameras" && !remapDialogOpen;
    void setPtzInputArmed(armed).catch(() => { });
  }, [activeNav, remapDialogOpen, setPtzInputArmed]);

  const isHeroLayout =
    (layoutMode === "pip" || layoutMode === "list") && activeNav === "cameras";
  const isList = layoutMode === "list" && activeNav === "cameras";

  return (
    <div className="flex flex-1 min-h-0 overflow-hidden">
      <Sidebar open={sidebarOpen} onToggle={() => setSidebarOpen(!sidebarOpen)} activeNav={activeNav} />

      {isHeroLayout ? (
        <main
          className="flex-1 min-h-0 overflow-hidden p-3 grid gap-3"
          style={{
            // col1 = tiles, col2 = hero + controls. List rows span both rows so 8+ scroll in view.
            gridTemplateColumns: isList
              ? "minmax(200px, 260px) minmax(0, 1fr)"
              : "minmax(160px, 220px) minmax(0, 1fr)",
            gridTemplateRows: isList
              ? "minmax(0, 1fr) minmax(8rem, min(70vh, 520px))"
              : "minmax(0, 1fr) auto",
          }}
        >
          {/*
            Pip keeps one feed per camera (hero Live, tiles Thumbnail).
            List mounts only the hero feed; rows are name/status/protocol.
          */}
          <Suspense fallback={<PanelFallback label="Loading cameras…" />}>
            <CameraGrid mode={isList ? "list" : "pip"} />
          </Suspense>

          {/* Controls under hero. List uses the grid dock's scroll cap so commands are not clipped. */}
          {isList ? (
            <section
              data-testid="list-ptz-dock"
              className="min-h-0 min-w-0 flex h-full w-full flex-col overflow-y-auto overflow-x-hidden rounded-lg border border-border bg-surface-secondary/80 max-h-[min(70vh,520px)]"
              style={{ gridColumn: 2, gridRow: 2 }}
            >
              <Suspense fallback={null}>
                <PtzControlPanel />
              </Suspense>
            </section>
          ) : (
            <section
              className="min-h-0 min-w-0 flex flex-col overflow-hidden rounded-lg border border-border bg-surface-secondary/80 h-[min(36vh,300px)] max-h-[min(36vh,300px)]"
              style={{ gridColumn: 2, gridRow: 2 }}
            >
              <Suspense fallback={null}>
                <PtzControlPanel compact />
              </Suspense>
            </section>
          )}
        </main>
      ) : (
        <main
          className={
            activeNav === "cameras"
              ? "flex-1 min-h-0 overflow-auto p-4 scrollbar-thin"
              : "flex-1 min-h-0 overflow-hidden p-4 flex flex-col"
          }
          style={activeNav === "cameras" ? GRID_STYLES : undefined}
        >
          {activeNav === "cameras" && (
            <Suspense fallback={<PanelFallback label="Loading cameras…" />}>
              <CameraGrid mode="grid" />
            </Suspense>
          )}

          {activeNav === "settings" && (
            <div className="flex-1 min-h-0 min-w-0 overflow-auto scrollbar-thin">
              <Suspense fallback={<PanelFallback label="Loading settings…" />}>
                <CameraConfigPanel />
              </Suspense>
            </div>
          )}

          {activeNav === "controller" && <ControllerNavContent />}

          {activeNav === "hotkeys" && (
            <div className="flex-1 min-h-0 min-w-0 overflow-hidden flex flex-col">
              <Suspense fallback={<PanelFallback label="Loading hotkeys…" />}>
                <HotkeysPanel />
              </Suspense>
            </div>
          )}

          {activeNav === "advanced" && (
            <div className="flex-1 min-h-0 min-w-0 overflow-auto scrollbar-thin">
              <Suspense fallback={<PanelFallback label="Loading advanced…" />}>
                <AdvancedFeaturesPanel />
              </Suspense>
            </div>
          )}

          {activeNav === "cameras" && (
            <div
              data-testid="grid-ptz-dock"
              className="fixed bottom-4 right-4 z-50 w-[min(56rem,calc(100vw-2rem))] max-h-[min(70vh,520px)] overflow-y-auto overflow-x-hidden rounded-xl border border-border bg-surface-secondary/95 shadow-2xl backdrop-blur-sm"
            >
              <Suspense fallback={null}>
                <PtzControlPanel />
              </Suspense>
            </div>
          )}
        </main>
      )}

      {/* Mount remap tree only when open — avoids parsing wizard/byte-mapper on cold start */}
      {remapDialogOpen && (
        <Suspense fallback={null}>
          <ControllerRemapDialog />
        </Suspense>
      )}
    </div>
  );
}

function PanelFallback({ label }: { label: string }) {
  return (
    <div className="flex items-center justify-center h-full text-content-secondary text-sm">
      {label}
    </div>
  );
}

function ControllerNavContent() {
  const controllers = useControllerStore((s) => s.controllers);
  const openRemapDialog = useUiStore((s) => s.openRemapDialog);

  if (controllers.length === 0) {
    return (
      <div className="flex-1 min-h-0 min-w-0 w-full flex flex-col">
        <div className="flex-1 min-h-0 flex flex-col items-center justify-center text-center rounded-lg border border-border bg-surface-secondary/80 px-6 py-8">
          <ControllerIcon className="h-14 w-14 sm:h-16 sm:w-16 text-content-secondary/40 mb-4 shrink-0" />
          <p className="text-content-secondary text-lg">No controllers</p>
        </div>
      </div>
    );
  }

  return (
    <div className="flex-1 min-h-0 min-w-0 w-full flex flex-col gap-3">
      {/* Header strip */}
      <div className="shrink-0 flex flex-wrap items-center justify-between gap-3 rounded-lg border border-border bg-surface-secondary/80 px-4 py-3">
        <div className="flex items-center gap-3 min-w-0">
          <ControllerIcon className="h-9 w-9 text-accent-light shrink-0" />
          <div className="min-w-0 text-left">
            <p className="text-content-primary text-base font-medium truncate">
              Controllers Connected
            </p>
            <p className="text-content-secondary text-xs opacity-70">
              {controllers.length} device{controllers.length === 1 ? "" : "s"}
            </p>
          </div>
        </div>
        <button
          type="button"
          onClick={openRemapDialog}
          className="shrink-0 rounded-lg px-5 py-2 text-sm font-medium bg-accent text-white hover:brightness-110 active:brightness-90 transition-all shadow-md"
        >
          Configure Controller
        </button>
      </div>

      {/* Device list fills remaining main height */}
      <div className="flex-1 min-h-0 rounded-lg border border-border bg-surface-secondary/80 overflow-hidden flex flex-col">
        <div className="shrink-0 px-4 py-2 border-b border-border/60 text-[11px] uppercase tracking-wide text-content-secondary/70 font-medium">
          Connected devices
        </div>
        <ul className="flex-1 min-h-0 overflow-y-auto scrollbar-thin p-2 flex flex-col gap-1.5">
          {controllers.map((c) => (
            <li
              key={c.id}
              className="flex items-center gap-3 rounded-md border border-border/50 bg-surface-primary/40 px-3 py-3 min-h-[3rem]"
            >
              <ControllerIcon className="h-6 w-6 text-content-secondary/50 shrink-0" />
              <div className="min-w-0 flex-1 text-left">
                <p className="text-content-primary text-sm font-medium truncate">
                  {c.display_name}
                </p>
                <p className="text-content-secondary/60 text-xs truncate">
                  {c.controller_type}
                  {c.id ? ` · ${c.id}` : ""}
                </p>
              </div>
              <button
                type="button"
                onClick={openRemapDialog}
                className="shrink-0 text-xs px-2.5 py-1 rounded border border-border text-content-secondary hover:border-accent hover:text-accent transition-colors"
              >
                Configure
              </button>
            </li>
          ))}
          {/* Spacer so the list region still feels full when few devices */}
          <li className="flex-1 min-h-[2rem] rounded-md border border-dashed border-border/30" aria-hidden />
        </ul>
      </div>
    </div>
  );
}

interface SidebarProps {
  open: boolean;
  onToggle: () => void;
  activeNav: NavSection;
}

function Sidebar({ open, onToggle, activeNav }: SidebarProps) {
  const setActiveNav = useUiStore((s) => s.setActiveNav);

  return (
    <aside
      className="flex flex-col bg-sidebar-bg border-r border-sidebar-border transition-all duration-200 shrink-0 overflow-hidden"
      style={{ width: open ? SIDEBAR_EXPANDED : SIDEBAR_COLLAPSED }}
    >
      <nav className="flex flex-col gap-1 p-1.5 pt-3">
        {NAV_ITEMS.map((item) => (
          <SidebarButton
            key={item.section}
            icon={NavIcon[item.section]}
            label={item.label}
            active={activeNav === item.section}
            open={open}
            onClick={() => setActiveNav(item.section)}
          />
        ))}
      </nav>

      <div className="mt-auto p-1.5">
        <button
          type="button"
          onClick={onToggle}
          className="flex w-full items-center justify-center gap-2 rounded-md px-2 py-2 text-content-secondary hover:bg-surface-tertiary hover:text-content-primary transition-colors"
        >
          <ChevronIcon open={open} />
          {open && <span className="text-xs">Collapse</span>}
        </button>
      </div>
    </aside>
  );
}

interface SidebarButtonProps {
  icon: React.ComponentType<{ className?: string }>;
  label: string;
  active: boolean;
  open: boolean;
  onClick: () => void;
}

function SidebarButton({ icon: Icon, label, active, open, onClick }: SidebarButtonProps) {
  return (
    <button
      type="button"
      onClick={onClick}
      className={`flex items-center gap-3 rounded-md px-2 py-2 text-sm transition-colors w-full
        ${active ? "bg-surface-tertiary text-accent-light" : "text-content-secondary hover:bg-surface-tertiary hover:text-content-primary"}`}
    >
      <Icon className="shrink-0 h-5 w-5" />
      {open && <span className="truncate">{label}</span>}
    </button>
  );
}

const NavIcon: Record<NavSection, React.ComponentType<{ className?: string }>> = {
  cameras: CameraIcon,
  settings: SettingsIcon,
  controller: ControllerIcon,
  hotkeys: HotkeysIcon,
  advanced: AdvancedIcon,
};

function CameraIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
      <path d="M23 7l-7 5 7 5V7z" />
      <rect x="1" y="5" width="15" height="14" rx="2" />
      <circle cx="8.5" cy="12" r="2.5" />
    </svg>
  );
}

function SettingsIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
      <circle cx="12" cy="12" r="3" />
      <path d="M12 1v2M12 21v2M4.22 4.22l1.42 1.42M18.36 18.36l1.42 1.42M1 12h2M21 12h2M4.22 19.78l1.42-1.42M18.36 5.64l1.42-1.42" />
    </svg>
  );
}

function AdvancedIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
      <path d="M4 19V5M4 19h16M8 15l3-4 3 2 4-6" />
    </svg>
  );
}

function HotkeysIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
      <rect x="2" y="6" width="20" height="12" rx="2" />
      <path d="M6 10h.01M10 10h.01M14 10h.01M18 10h.01M8 14h8" />
    </svg>
  );
}

/** Xbox-style gamepad silhouette — outline only, no buttons/sticks/d-pad. */
/**
 * Controller nav icon — body outline only.
 * Adapted from a filled gamepad SVG: stick/button subpaths removed; stroke matches sidebar icons.
 * Path is scaled ~82% and centered so stroke is not clipped at the viewBox edges.
 */
function ControllerIcon({ className }: { className?: string }) {
  return (
    <svg
      className={className}
      viewBox="0 0 20 20"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.35"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <g transform="translate(10 10) scale(0.82) translate(-10 -10)">
        <path d="M19.444 9.361c-.882-4.926-2.854-6.379-3.903-6.379-1.637 0-2.057 1.217-5.541 1.258-3.484-.041-3.904-1.258-5.541-1.258-1.049 0-3.022 1.453-3.904 6.379-.503 2.812-1.049 7.01.252 7.514 1.619.627 2.168-.941 3.946-2.266C6.558 13.266 7.424 12.95 10 12.95s3.442.316 5.247 1.659c1.778 1.324 2.327 2.893 3.946 2.266 1.301-.504.755-4.701.251-7.514z" />
      </g>
    </svg>
  );
}

function ChevronIcon({ open }: { open: boolean }) {
  return (
    <svg
      className={`h-4 w-4 transition-transform duration-200 ${open ? "rotate-180" : ""}`}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
    >
      <path d="M18 15l-6-6-6 6" />
    </svg>
  );
}
