import { useState, useEffect, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import "../../src/index.css";
import "../../src/styles/styles.css";
import { ControllerRemapDialog } from "../../src/components/controller/controller-remap-dialog";
import { WizardStepAxis } from "../../src/components/controller/wizard-step-axis";
import { WizardStepButton } from "../../src/components/controller/wizard-step-button";
import { WizardStepDpad } from "../../src/components/controller/wizard-step-dpad";
import { WizardStepIdle } from "../../src/components/controller/wizard-step-idle";
import { WizardStepReview } from "../../src/components/controller/wizard-step-review";
import { ByteCellPopover } from "../../src/components/controller/byte-cell-popover";
import { HAT_NAMES } from "../../src/lib/constants";
import type {
  AxisDetail,
  ControllerInfo,
  VendorProfile,
  WizardAxisMapping,
  WizardButtonMapping,
  WizardDpadMapping,
} from "../../src/lib/constants";
import { useControllerStore } from "../../src/stores/controller-store";
import { useUiStore } from "../../src/stores/ui-store";
import { emit } from "./tauri-mock";

const CONTROLLER_ID = "054C:09CC:audit";
const AXIS_NAMES = ["left_x", "left_y", "right_x", "right_y", "lt", "rt"] as const;

function axisDetail(name: string, offset: number, extra: Partial<AxisDetail> = {}): AxisDetail {
  return {
    name,
    usage_page: 1,
    usage: 0x30,
    link_collection: 0,
    report_id: 1,
    logical_min: 0,
    logical_max: 255,
    bit_size: 8,
    byte_offset: offset,
    ...extra,
  };
}

function makeController(hasVendorProfile: boolean): ControllerInfo {
  return {
    id: CONTROLLER_ID,
    display_name: "DualSense Edge Wireless Controller",
    controller_type: "gamepad",
    available_axes: [...AXIS_NAMES],
    button_count: 16,
    axes: [
      ...AXIS_NAMES.map((name, index) => axisDetail(name, index + 1)),
      axisDetail("hat", 7, { hat_direction: 0, logical_min: 0, logical_max: 7, bit_size: 4 }),
    ],
    has_vendor_profile: hasVendorProfile,
    button_byte_offsets: [8, 9, 10, 11],
  };
}

const vendorAxes = Object.fromEntries(
  AXIS_NAMES.map((name, index) => [
    name,
    {
      offset: index + 1,
      logical_min: 0,
      logical_max: 255,
      mapping_type: "axis" as const,
      inverted: false,
      bit_size: name === "left_x" ? 16 : 8,
      rest: 0,
    },
  ]),
);

const buttonNames = ["cross", "circle", "square", "triangle", "l1", "r1", "l2", "r2", "share", "options", "l3", "r3"];

const vendorProfile: VendorProfile = {
  name: "DualSense Edge",
  report_id: 1,
  axes: {
    ...vendorAxes,
    ...Object.fromEntries(
      buttonNames.map((name, index) => [
        name,
        {
          offset: 8 + Math.floor(index / 8),
          logical_min: 0,
          logical_max: 1,
          mapping_type: "button" as const,
          inverted: false,
          bit_index: index % 8,
        },
      ]),
    ),
  },
  dpads: {
    dpad: { offset: 7, bit_index: 0, logical_min: 0, logical_max: 7, inverted: false, encoding: "hat" },
  },
};

const mappedAxes: WizardAxisMapping[] = AXIS_NAMES.map((name, index) => ({
  name,
  offset: index + 1,
  logicalMin: 0,
  logicalMax: 255,
  mappingType: "axis",
  inverted: false,
  bitSize: name === "left_x" ? 16 : 8,
  rest: 0,
}));

const mappedButtons: WizardButtonMapping[] = buttonNames.map((name, index) => ({
  name,
  offset: 8 + Math.floor(index / 8),
  bitIndex: index % 8,
  mappingType: "button",
  logicalMin: 0,
  logicalMax: 1,
  inverted: false,
}));

const mappedDpad: WizardDpadMapping = {
  name: "dpad",
  offset: 7,
  bitIndex: 0,
  logicalMin: 0,
  logicalMax: 7,
  inverted: false,
  encoding: "hat",
};

const screen = new URLSearchParams(location.search).get("screen") ?? "remap-collapsed";
const vendorScreens = new Set(["remap-collapsed", "remap-open", "remap-load", "byte-map", "byte-map-popover"]);
const controller = makeController(vendorScreens.has(screen));
const profileNames = Array.from({ length: 12 }, (_, i) => `Show profile ${i + 1} — long name`);

(window as unknown as { __AUDIT__: Record<string, unknown> }).__AUDIT__ = {
  vendorProfile: controller.has_vendor_profile ? vendorProfile : null,
  profiles: profileNames,
  controllers: [controller],
};

useControllerStore.setState({
  controllers: [controller],
  profiles: profileNames,
  activeProfileId: null,
});
useUiStore.getState().openRemapDialog();

function clickNamed(label: string) {
  const button = [...document.querySelectorAll("button")].find((el) =>
    (el.textContent ?? "").replace(/\s+/g, " ").includes(label),
  );
  button?.dispatchEvent(new MouseEvent("click", { bubbles: true }));
}

function setBezierCurves() {
  for (const select of document.querySelectorAll("select")) {
    if (![...select.options].some((item) => item.value === "Bezier")) continue;
    Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value")?.set?.call(select, "Bezier");
    select.dispatchEvent(new Event("change", { bubbles: true }));
  }
}

function emitReport() {
  emit("controller-raw-report", {
    controller_id: CONTROLLER_ID,
    report_id: 1,
    bytes: Array.from({ length: 64 }, (_, index) => (index * 17) % 256),
    deltas: [{ offset: 1, is_active: true }],
  });
}

function wait(ms: number) {
  return new Promise((resolve) => window.setTimeout(resolve, ms));
}

function useAuditReady(prepare: () => Promise<void> | void) {
  useEffect(() => {
    let cancelled = false;
    document.documentElement.removeAttribute("data-audit-ready");
    void (async () => {
      await prepare();
      if (!cancelled) document.documentElement.dataset.auditReady = "1";
    })();
    return () => {
      cancelled = true;
    };
  }, []);
}

/** Matches the production dialog chrome. Keep aligned with controller-remap-dialog.tsx. */
function WizardChrome({ children }: { children: ReactNode }) {
  return (
    <div className="fixed inset-0 z-[100] flex items-center justify-center overflow-hidden px-2">
      <div className="fixed inset-0 bg-black/50" />
      <div className="relative z-10 bg-surface-primary border border-border shadow-2xl flex flex-col overflow-hidden min-h-0 min-w-0 max-h-[calc(100vh-1rem)] max-w-full rounded-xl w-max">
        <div className="flex items-center justify-between px-4 py-3 border-b border-border shrink-0">
          <h2 className="text-base font-semibold text-content-primary">Setup</h2>
          <button type="button" className="rounded-md px-3 py-1.5 text-xs font-medium bg-surface-secondary text-content-secondary border border-border">
            Back
          </button>
        </div>
        <div className="min-h-0 min-w-0 overflow-hidden p-4 flex flex-col">
          <div className="min-h-0 min-w-0 flex flex-col">
            <div className="flex flex-col min-h-0">
              <div className="flex items-center gap-2 px-4 py-3 border-b border-border shrink-0 overflow-x-auto">
                {["Idle Calibration", "Axis Mapping", "D-pad Mapping", "Button Mapping", "Review & Save"].map(
                  (label, index) => (
                    <div key={label} className="flex items-center gap-1 shrink-0">
                      <span className="text-xs font-medium text-content-secondary/40">{index + 1}.</span>
                      <span className="text-xs text-content-secondary/30">{label}</span>
                      {index < 4 && <span className="text-content-secondary/20 mx-1">→</span>}
                    </div>
                  ),
                )}
              </div>
              <div className="min-h-0 flex flex-col">{children}</div>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

function AuditApp() {
  useAuditReady(async () => {
    await wait(40);
    if (screen === "remap-open") {
      clickNamed("Capabilities");
      clickNamed("Button Mappings");
      clickNamed("Pan/Tilt Configuration");
      clickNamed("Zoom Configuration");
      await wait(30);
      setBezierCurves();
      await wait(30);
    }
    if (screen === "remap-load") clickNamed("Load");
    if (screen === "byte-map" || screen === "byte-map-popover") {
      clickNamed("Edit Byte Map");
      for (let i = 0; i < 8; i += 1) {
        emitReport();
        await wait(40);
      }
      if (screen === "byte-map-popover") {
        const cell = [...document.querySelectorAll("td")].find((td) =>
          (td.getAttribute("title") ?? "").startsWith("Byte 63"),
        );
        cell?.dispatchEvent(new MouseEvent("click", { bubbles: true }));
        await wait(40);
      }
    }
    if (screen === "wizard-idle-live") clickNamed("Quick Setup");
  });

  if (screen === "wizard-idle") {
    return (
      <WizardChrome>
        <WizardStepIdle controllerId={CONTROLLER_ID} onComplete={() => {}} />
      </WizardChrome>
    );
  }
  if (screen === "wizard-axis") {
    return (
      <WizardChrome>
        <WizardStepAxis
          controllerId={CONTROLLER_ID}
          noisyBits={new Set()}
          reportLength={64}
          axisIndex={0}
          totalAxes={AXIS_NAMES.length}
          suggestedName="left_x"
          suggestedBitSize={8}
          mappedOffsets={new Set()}
          onBack={() => {}}
          onComplete={() => {}}
          onSkip={() => {}}
        />
      </WizardChrome>
    );
  }
  if (screen === "wizard-axis-verify") {
    return (
      <WizardChrome>
        <WizardStepAxis
          controllerId={CONTROLLER_ID}
          noisyBits={new Set()}
          reportLength={64}
          axisIndex={0}
          totalAxes={AXIS_NAMES.length}
          suggestedName="left_x"
          suggestedBitSize={16}
          mappedOffsets={new Set([1])}
          onBack={() => {}}
          onComplete={() => {}}
          onSkip={() => {}}
          existingMapping={mappedAxes[0]}
        />
      </WizardChrome>
    );
  }
  if (screen === "wizard-dpad") {
    return (
      <WizardChrome>
        <WizardStepDpad
          controllerId={CONTROLLER_ID}
          noisyBits={new Set()}
          reportLength={64}
          defaultDpadLogicalMin={0}
          dpadInfo={{ byteOffset: 7, logicalMin: 0, logicalMax: 7, bitSize: 4 }}
          onBack={() => {}}
          onComplete={() => {}}
          onSkip={() => {}}
        />
      </WizardChrome>
    );
  }
  if (screen === "wizard-dpad-verify") {
    return (
      <WizardChrome>
        <WizardStepDpad
          controllerId={CONTROLLER_ID}
          noisyBits={new Set()}
          reportLength={64}
          defaultDpadLogicalMin={0}
          dpadInfo={{ byteOffset: 7, logicalMin: 0, logicalMax: 7, bitSize: 4 }}
          onBack={() => {}}
          onComplete={() => {}}
          onSkip={() => {}}
          existingMapping={mappedDpad}
        />
      </WizardChrome>
    );
  }
  if (screen === "wizard-button") {
    return (
      <WizardChrome>
        <WizardStepButton
          controllerId={CONTROLLER_ID}
          noisyBits={new Set()}
          reportLength={64}
          mappedOffsets={new Set([1, 2, 3, 4, 5, 6, 7])}
          buttonIndex={0}
          totalButtons={16}
          onBack={() => {}}
          onComplete={() => {}}
          onFinish={() => {}}
        />
      </WizardChrome>
    );
  }
  if (screen === "wizard-button-confirm") {
    return (
      <WizardChrome>
        <WizardStepButton
          controllerId={CONTROLLER_ID}
          noisyBits={new Set()}
          reportLength={64}
          mappedOffsets={new Set([1, 2, 3, 4, 5, 6, 7])}
          buttonIndex={0}
          totalButtons={16}
          onBack={() => {}}
          onComplete={() => {}}
          onFinish={() => {}}
          existingMapping={mappedButtons[0]}
        />
      </WizardChrome>
    );
  }
  if (screen === "wizard-review") {
    return (
      <WizardChrome>
        <WizardStepReview
          controllerId={CONTROLLER_ID}
          displayName="DualSense Edge Wireless Controller"
          mappedAxes={mappedAxes}
          mappedDpad={mappedDpad}
          mappedButtons={mappedButtons}
          onBack={() => {}}
          onSaved={() => {}}
        />
      </WizardChrome>
    );
  }
  if (screen === "popover-low" || screen === "popover-corner") {
    return <PopoverProbe corner={screen === "popover-corner"} />;
  }
  return <ControllerRemapDialog />;
}

function PopoverProbe({ corner }: { corner: boolean }) {
  const [anchor, setAnchor] = useState<HTMLElement | null>(null);
  return (
    <div className="fixed inset-0 bg-black">
      <div
        ref={setAnchor}
        className="fixed w-8 h-8 bg-accent"
        style={corner ? { right: 12, bottom: 12 } : { left: 40, top: 420 }}
      />
      {anchor && (
        <ByteCellPopover
          offset={7}
          bitIndex={0}
          currentName=""
          currentMappingType="dpad"
          suggestions={[...HAT_NAMES]}
          byteValue={0x12}
          logicalMin={0}
          logicalMax={7}
          nibbleValue={2}
          currentBitSize={4}
          currentEncoding="bitfield"
          currentDirectionBits={{ dpad_up: 0, dpad_right: 2, dpad_down: 4, dpad_left: 6 }}
          nibbleLogicalMin={0}
          onSave={() => {}}
          onClose={() => {}}
          anchorRef={anchor}
        />
      )}
    </div>
  );
}

createRoot(document.getElementById("root")!).render(<AuditApp />);
