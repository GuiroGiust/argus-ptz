import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getErrorMessage } from "../../lib/error-message";
import { useControllerStore } from "../../stores/controller-store";
import type { WizardAxisMapping, WizardDpadMapping, WizardButtonMapping, VendorProfile, ControllerInfo } from "../../lib/constants";
import { WizardStepFrame } from "./wizard-step-frame";

interface WizardStepReviewProps {
  controllerId: string;
  displayName: string;
  mappedAxes: WizardAxisMapping[];
  mappedDpad: WizardDpadMapping | null;
  mappedButtons: WizardButtonMapping[];
  onBack: () => void;
  onSaved: (openByteMapper: boolean) => void;
}

function extractVidPid(controllerId: string): string {
  const parts = controllerId.split(":");
  if (parts.length >= 2) return `${parts[0]}:${parts[1].substring(0, 4)}`;
  return controllerId;
}

type MappingRole = "axis" | "button";

interface NameConflict {
  name: string;
  roles: MappingRole[];
}

/** Axes and buttons share `VendorProfile.axes`. Trimmed, case-sensitive. */
function mappingName(raw: string): string {
  return raw.trim();
}

/** Axes and buttons share `VendorProfile.axes`. Dpads use their own map. */
function findNameConflicts(
  axes: WizardAxisMapping[],
  buttons: WizardButtonMapping[],
): NameConflict[] {
  const rolesByName = new Map<string, MappingRole[]>();
  const order: string[] = [];

  const add = (rawName: string, role: MappingRole) => {
    const name = mappingName(rawName);
    const roles = rolesByName.get(name);
    if (roles) {
      roles.push(role);
      return;
    }
    rolesByName.set(name, [role]);
    order.push(name);
  };

  for (const ax of axes) add(ax.name, "axis");
  for (const btn of buttons) add(btn.name, "button");

  const conflicts: NameConflict[] = [];
  for (const name of order) {
    const roles = rolesByName.get(name);
    if (roles && roles.length > 1) conflicts.push({ name, roles });
  }
  return conflicts;
}

function formatNameConflict(conflict: NameConflict): string {
  return `${conflict.name}: ${conflict.roles.join(" + ")}`;
}

export function WizardStepReview({
  controllerId,
  displayName,
  mappedAxes,
  mappedDpad,
  mappedButtons,
  onBack,
  onSaved,
}: WizardStepReviewProps) {
  const setControllers = useControllerStore((s) => s.setControllers);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [profileName, setProfileName] = useState(displayName);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const vidPid = extractVidPid(controllerId);
  const nameConflicts = findNameConflicts(mappedAxes, mappedButtons);
  const conflictNames = new Set(nameConflicts.map((conflict) => conflict.name));
  const nameConflictsWith = (name: string) => conflictNames.has(mappingName(name));

  async function handleSave(openByteMapper: boolean) {
    if (nameConflicts.length > 0) return;

    setSaving(true);
    setSaveError(null);

    const axes: VendorProfile["axes"] = {};
    const dpads: VendorProfile["dpads"] = {};

    for (const ax of mappedAxes) {
      axes[mappingName(ax.name)] = {
        offset: ax.offset,
        logical_min: ax.logicalMin,
        logical_max: ax.logicalMax,
        mapping_type: "axis",
        inverted: ax.inverted,
        bit_size: ax.bitSize !== 8 ? ax.bitSize : undefined,
        rest: typeof ax.rest === "number" ? ax.rest : undefined,
      };
    }

    if (mappedDpad) {
      dpads[mappingName(mappedDpad.name)] = {
        offset: mappedDpad.offset,
        bit_index: mappedDpad.bitIndex,
        logical_min: mappedDpad.logicalMin,
        logical_max: mappedDpad.logicalMax,
        inverted: mappedDpad.inverted,
        encoding: mappedDpad.encoding !== "hat" ? mappedDpad.encoding : undefined,
        direction_bits: mappedDpad.encoding === "bitfield" ? mappedDpad.directionBits : undefined,
      };
    }

    for (const btn of mappedButtons) {
      axes[mappingName(btn.name)] = {
        offset: btn.offset,
        logical_min: 0,
        logical_max: 1,
        mapping_type: "button",
        inverted: btn.inverted,
        bit_index: btn.bitIndex,
      };
    }

    const profile: VendorProfile = {
      name: profileName.trim() || displayName,
      report_id: 0,
      axes,
      dpads: Object.keys(dpads).length > 0 ? dpads : undefined,
    };

    try {
      await invoke("save_vendor_profile", { vidPid, profile });
      const updatedControllers: ControllerInfo[] = await invoke("list_controllers");
      const patchedControllers = updatedControllers.map((c) =>
        c.id.startsWith(vidPid) ? { ...c, has_vendor_profile: true } : c,
      );
      setControllers(patchedControllers);
      if (!mountedRef.current) return;
      onSaved(openByteMapper);
    } catch (err: unknown) {
      if (mountedRef.current) setSaveError(getErrorMessage(err));
    } finally {
      if (mountedRef.current) setSaving(false);
    }
  }

  const totalMapped = mappedAxes.length + (mappedDpad ? 1 : 0) + mappedButtons.length;

  return (
    <WizardStepFrame
      footer={
        <div className="space-y-6">
          {nameConflicts.length > 0 ? (
            <div className="text-xs text-red-400 text-center space-y-1">
              {nameConflicts.map((conflict) => (
                <p key={conflict.name}>{formatNameConflict(conflict)}</p>
              ))}
            </div>
          ) : saveError ? (
            <p className="text-xs text-red-400 text-center">{saveError}</p>
          ) : null}
          <div className="flex justify-center gap-3 flex-wrap">
            <button
              type="button"
              onClick={onBack}
              disabled={saving}
              className="rounded-md px-4 py-2 text-xs font-medium bg-surface-secondary text-content-primary border border-border hover:bg-surface-tertiary transition-colors disabled:opacity-40"
            >
              Back
            </button>
            <button
              type="button"
              onClick={() => handleSave(true)}
              disabled={saving || nameConflicts.length > 0}
              className="rounded-md px-4 py-2 text-xs font-medium bg-surface-secondary text-content-primary border border-border hover:bg-surface-tertiary transition-colors disabled:opacity-40"
            >
              Edit in Byte Mapper
            </button>
            <button
              type="button"
              onClick={() => handleSave(false)}
              disabled={saving || nameConflicts.length > 0}
              className="rounded-md px-6 py-2 text-sm font-medium bg-accent text-white hover:brightness-110 active:brightness-90 transition-all disabled:opacity-40"
            >
              {saving ? "Saving..." : "Save & Close"}
            </button>
          </div>
        </div>
      }
    >
      <div className="text-center space-y-2">
        <p className="text-sm text-content-primary">Review & Save</p>
        <p className="text-xs text-content-secondary">
          Review the detected mappings before saving.
        </p>
      </div>

      <div className="space-y-2">
        <label className="block text-xs text-content-secondary">Profile Name</label>
        <input
          type="text"
          value={profileName}
          onChange={(e) => setProfileName(e.target.value)}
          placeholder={displayName}
          className="w-full bg-surface-secondary border border-border rounded-md px-3 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors placeholder:text-content-secondary/50"
        />
      </div>

      {/* Summary table */}
      <div className="bg-surface-secondary rounded-lg border border-border overflow-hidden">
        <table className="w-full text-xs">
          <thead>
            <tr className="bg-surface-secondary text-content-secondary uppercase tracking-wider">
              <th className="text-left px-3 py-2 font-medium">Name</th>
              <th className="text-left px-3 py-2 font-medium">Type</th>
              <th className="text-left px-3 py-2 font-medium">Offset</th>
              <th className="text-left px-3 py-2 font-medium">Range</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-border/50">
            {mappedAxes.map((ax) => {
              const conflict = nameConflictsWith(ax.name);
              return (
                <tr
                  key={`axis-${ax.offset}-${ax.name}`}
                  data-name-conflict={conflict ? "true" : undefined}
                  className={conflict ? "bg-red-500/10 hover:bg-surface-tertiary/30" : "hover:bg-surface-tertiary/30"}
                >
                  <td className={`px-3 py-2 font-mono ${conflict ? "text-red-400" : "text-accent"}`}>{ax.name}</td>
                  <td className="px-3 py-2 text-content-secondary">axis {ax.bitSize}bit</td>
                  <td className="px-3 py-2 font-mono text-content-secondary">
                    0x{ax.offset.toString(16).padStart(2, "0").toUpperCase()}
                  </td>
                  <td className="px-3 py-2 font-mono text-content-secondary">
                    [{ax.logicalMin}, {ax.logicalMax}]
                  </td>
                </tr>
              );
            })}
            {mappedDpad && (
              <tr className="hover:bg-surface-tertiary/30">
                <td className="px-3 py-2 font-mono text-accent">{mappedDpad.name}</td>
                <td className="px-3 py-2 text-content-secondary">dpad {mappedDpad.encoding}</td>
                <td className="px-3 py-2 font-mono text-content-secondary">
                  0x{mappedDpad.offset.toString(16).padStart(2, "0").toUpperCase()}
                </td>
                <td className="px-3 py-2 font-mono text-content-secondary">
                  [{mappedDpad.logicalMin}, {mappedDpad.logicalMax}]
                </td>
              </tr>
            )}
            {mappedButtons.map((btn) => {
              const conflict = nameConflictsWith(btn.name);
              return (
                <tr
                  key={`btn-${btn.offset}-${btn.bitIndex}`}
                  data-name-conflict={conflict ? "true" : undefined}
                  className={conflict ? "bg-red-500/10 hover:bg-surface-tertiary/30" : "hover:bg-surface-tertiary/30"}
                >
                  <td className={`px-3 py-2 font-mono ${conflict ? "text-red-400" : "text-accent"}`}>{btn.name}</td>
                  <td className="px-3 py-2 text-content-secondary">button</td>
                  <td className="px-3 py-2 font-mono text-content-secondary">
                    0x{btn.offset.toString(16).padStart(2, "0").toUpperCase()}.{btn.bitIndex}
                  </td>
                  <td className="px-3 py-2 font-mono text-content-secondary">
                    [0, 1]
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
        <div className="px-3 py-1.5 text-[10px] text-content-secondary/40 border-t border-border/50">
          {totalMapped} total mapping{totalMapped !== 1 ? "s" : ""}
        </div>
      </div>
    </WizardStepFrame>
  );
}
