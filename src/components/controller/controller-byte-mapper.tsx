import { useState, useEffect, useCallback, useMemo, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { useControllerStore } from "../../stores/controller-store";
import { RawBytesGrid } from "./raw-bytes-grid";
import { ByteCellPopover } from "./byte-cell-popover";
import { OverviewTable } from "./overview-table";
import { HAT_NAMES_SET } from "../../lib/constants";
import type { ControllerInfo, RawReportPayload, VendorProfile, MappingType, DpadEncoding } from "../../lib/constants";
import { meanByteBaseline, restFromBaseline } from "../../lib/axis-rest";

const COMMON_AXIS_NAMES = [
  "left_x", "left_y", "right_x", "right_y",
  "lt", "rt", "dpad_x", "dpad_y",
  "left_stick_x", "left_stick_y",
  "right_stick_x", "right_stick_y",
  "accel_x", "accel_y", "accel_z",
  "gyro_x", "gyro_y", "gyro_z",
  "touch_x", "touch_y",
  "battery", "temperature",
];

function extractVidPid(controllerId: string): string {
  const parts = controllerId.split(":");
  if (parts.length >= 2) {
    return `${parts[0]}:${parts[1].substring(0, 4)}`;
  }
  return controllerId;
}

interface NamedByteInfo {
  name: string;
  logicalMin: number;
  logicalMax: number;
  mappingType: MappingType;
  inverted: boolean;
  bitIndex?: number;
  bitSize?: number;
  encoding?: DpadEncoding;
  directionBits?: Record<string, number>;
  /** Normalized idle rest [-1, 1] from Capture rest / Quick Setup. */
  rest?: number;
}

interface ControllerByteMapperProps {
  controllerId: string;
  onProfileSaved: () => void;
  onDirtyChange?: (dirty: boolean) => void;
}

export function ControllerByteMapper({ controllerId, onProfileSaved, onDirtyChange }: ControllerByteMapperProps) {
  const controllers = useControllerStore((s) => s.controllers);
  const setControllers = useControllerStore((s) => s.setControllers);

  const [bytes, setBytes] = useState<number[]>([]);
  const [deltas, setDeltas] = useState<RawReportPayload["deltas"]>([]);
  const [reportId, setReportId] = useState(0);
  const [namedAxes, setNamedAxes] = useState<Record<number, NamedByteInfo>>({});
  const [popoverOffset, setPopoverOffset] = useState<number | null>(null);
  const [selectedBit, setSelectedBit] = useState<number | undefined>(undefined);
  const [expandedBitByte, setExpandedBitByte] = useState<number | null>(null);
  const [cellAnchor, setCellAnchor] = useState<HTMLElement | null>(null);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [saveSuccess, setSaveSuccess] = useState(false);
  const [profileName, setProfileName] = useState("");
  const [namedBits, setNamedBits] = useState<Record<string, { name: string; inverted: boolean }>>({});
  const [observedRange, setObservedRange] = useState<Record<number, { min: number; max: number }>>({});
  const [recentBitChanges, setRecentBitChanges] = useState<Set<string>>(new Set());
  const recentBitTimeouts = useRef<Map<string, number>>(new Map());
  const [loadingProfile, setLoadingProfile] = useState(true);
  const [capturingRest, setCapturingRest] = useState(false);
  const [restCaptureMsg, setRestCaptureMsg] = useState<string | null>(null);

  const unlistenRef = useRef<UnlistenFn | null>(null);
  const restSnapshotsRef = useRef<number[][]>([]);
  const capturingRestRef = useRef(false);
  const prevBytesRef = useRef<number[]>([]);
  const saveTimeoutRef = useRef<number | null>(null);
  const isDirtyRef = useRef(false);
  const rafRef = useRef<number | null>(null);
  const pendingPayloadRef = useRef<RawReportPayload | null>(null);

  function markDirty() {
    if (!isDirtyRef.current) {
      isDirtyRef.current = true;
      onDirtyChange?.(true);
    }
  }

  function markClean() {
    if (isDirtyRef.current) {
      isDirtyRef.current = false;
      onDirtyChange?.(false);
    }
  }

  const vidPid = extractVidPid(controllerId);
  const selectedController = controllers.find((c) => c.id === controllerId);

  // Load existing vendor profile on mount, or pre-populate from runtime-discovered axes
  useEffect(() => {
    let cancelled = false;
    setLoadingProfile(true);
    setBytes([]);
    setDeltas([]);
    setPopoverOffset(null);
    setSelectedBit(undefined);
    setExpandedBitByte(null);
    setSaveError(null);
    setSaveSuccess(false);
    setObservedRange({});
    setNamedBits({});
    setRecentBitChanges(new Set());
    setProfileName("");
    for (const [, id] of recentBitTimeouts.current) clearTimeout(id);
    recentBitTimeouts.current.clear();
    prevBytesRef.current = [];
    if (saveTimeoutRef.current) clearTimeout(saveTimeoutRef.current);
    saveTimeoutRef.current = null;
    const load = async () => {
      if (!selectedController?.has_vendor_profile) {
        if (!cancelled && selectedController?.axes && selectedController.axes.length > 0) {
          const preloaded: Record<number, NamedByteInfo> = {};
          const preloadedBits: Record<string, { name: string; inverted: boolean }> = {};
          for (const ax of selectedController.axes) {
            if (preloaded[ax.byte_offset]) continue;
            if (HAT_NAMES_SET.has(ax.name)) {
              preloaded[ax.byte_offset] = {
                name: "dpad",
                logicalMin: ax.logical_min,
                logicalMax: ax.logical_max,
                mappingType: "dpad",
                inverted: false,
                bitIndex: 0,
              };
              continue;
            }
            preloaded[ax.byte_offset] = {
              name: ax.name,
              logicalMin: ax.logical_min,
              logicalMax: ax.logical_max,
              mappingType: "axis",
              inverted: false,
              bitSize: ax.bit_size,
            };
          }
          // Pre-populate individual bits within each button byte
          const axisOffsets = new Set(selectedController.axes.map((a) => a.byte_offset));
          const btnOffsets = selectedController.button_byte_offsets ?? [];
          for (const btnOff of btnOffsets) {
            if (axisOffsets.has(btnOff)) continue;
            for (let bit = 0; bit < 8; bit++) {
              const key = `${btnOff}:${bit}`;
              if (!preloadedBits[key]) {
                preloadedBits[key] = {
                  name: `btn_0x${btnOff.toString(16).padStart(2, "0").toUpperCase()}_b${bit}`,
                  inverted: false,
                };
              }
            }
          }
          // Fallback: if no button byte offsets from HID parser, try bytes adjacent to axes
          if (Object.keys(preloadedBits).length === 0 && selectedController.axes.length > 0) {
            const maxOff = Math.max(...selectedController.axes.map((a) => a.byte_offset));
            for (let off = maxOff + 1; off <= maxOff + 3; off++) {
              if (axisOffsets.has(off)) continue;
              for (let bit = 0; bit < 8; bit++) {
                const key = `${off}:${bit}`;
                if (!preloadedBits[key]) {
                  preloadedBits[key] = {
                    name: `btn_0x${off.toString(16).padStart(2, "0").toUpperCase()}_b${bit}`,
                    inverted: false,
                  };
                }
              }
            }
          }
          setNamedAxes(preloaded);
          setNamedBits(preloadedBits);
          if (selectedController.axes[0].report_id !== 0) {
            setReportId(selectedController.axes[0].report_id);
          }
        }
        if (!cancelled) { markClean(); setLoadingProfile(false); }
        return;
      }
      try {
        const profile = await invoke<VendorProfile>("load_vendor_profile", { vidPid });
        if (!cancelled) {
          const loaded: Record<number, NamedByteInfo> = {};
          const loadedBits: Record<string, { name: string; inverted: boolean }> = {};
          for (const [name, def] of Object.entries(profile.axes)) {
            if (def.bit_index != null) {
              loadedBits[`${def.offset}:${def.bit_index}`] = { name, inverted: def.inverted };
            } else {
              loaded[def.offset] = {
                name,
                logicalMin: def.logical_min,
                logicalMax: def.logical_max,
                mappingType: def.mapping_type,
                inverted: def.inverted,
                bitSize: def.bit_size,
                rest: typeof def.rest === "number" ? def.rest : undefined,
              };
            }
          }
          for (const [name, dpad] of Object.entries(profile.dpads ?? {})) {
            loaded[dpad.offset] = {
              name,
              logicalMin: dpad.logical_min,
              logicalMax: dpad.logical_max,
              mappingType: "dpad",
              inverted: dpad.inverted,
              bitIndex: dpad.bit_index,
              encoding: dpad.encoding ?? "hat",
              directionBits: dpad.direction_bits,
            };
          }
          // Also seed button entries from runtime-discovered button byte offsets,
          // so users have starting points even when a vendor profile exists.
          const profileAxisOffsets = new Set([
            ...Object.values(profile.axes).map((d) => d.offset),
            ...Object.values(profile.dpads ?? {}).map((d) => d.offset),
          ]);
          const btnOffsets = selectedController?.button_byte_offsets ?? [];
          for (const btnOff of btnOffsets) {
            if (profileAxisOffsets.has(btnOff)) continue;
            for (let bit = 0; bit < 8; bit++) {
              const key = `${btnOff}:${bit}`;
              if (!loadedBits[key]) {
                loadedBits[key] = {
                  name: `btn_0x${btnOff.toString(16).padStart(2, "0").toUpperCase()}_b${bit}`,
                  inverted: false,
                };
              }
            }
          }
          setNamedAxes(loaded);
          setNamedBits(loadedBits);
          setReportId(profile.report_id);
          setProfileName(profile.name);
        }
        if (!cancelled) markClean();
      } catch {
        // No existing profile or load failed — start fresh
        if (!cancelled) markClean();
      } finally {
        if (!cancelled) setLoadingProfile(false);
      }
    };
    load();
    return () => { cancelled = true; };
  }, [controllerId]);

  const applyPayloadToUi = useCallback((payload: RawReportPayload) => {
    if (capturingRestRef.current) {
      restSnapshotsRef.current.push([...payload.bytes]);
    }
    const prev = prevBytesRef.current;
    prevBytesRef.current = payload.bytes;
    setBytes(payload.bytes);
    setDeltas(payload.deltas);
    if (payload.report_id !== 0) setReportId(payload.report_id);

    // Bit flash highlights — only for backend "signal" deltas (noise already stripped).
    // Cap work: never schedule more than 24 bit timers per frame.
    if (payload.deltas.length > 0 && prev.length === payload.bytes.length) {
      const newChanges: string[] = [];
      for (const d of payload.deltas) {
        if (!d.is_active || d.offset >= payload.bytes.length) continue;
        const xored = prev[d.offset] ^ payload.bytes[d.offset];
        if (xored === 0) continue;
        for (let b = 0; b < 8; b++) {
          if ((xored >> b) & 1) {
            newChanges.push(`${d.offset}:${b}`);
            if (newChanges.length >= 24) break;
          }
        }
        if (newChanges.length >= 24) break;
      }
      if (newChanges.length > 0) {
        setRecentBitChanges((s) => {
          const next = new Set(s);
          for (const key of newChanges) next.add(key);
          return next;
        });
        for (const key of newChanges) {
          const existing = recentBitTimeouts.current.get(key);
          if (existing) clearTimeout(existing);
          const id = window.setTimeout(() => {
            recentBitTimeouts.current.delete(key);
            setRecentBitChanges((s) => {
              const next = new Set(s);
              next.delete(key);
              return next;
            });
          }, 300);
          recentBitTimeouts.current.set(key, id);
        }
      }
    }

    setObservedRange((prevRange) => {
      let changed = false;
      const next = { ...prevRange };
      for (const d of payload.deltas) {
        if (!d.is_active) continue;
        const v = payload.bytes[d.offset] ?? 0;
        const existing = next[d.offset];
        if (!existing) {
          next[d.offset] = { min: v, max: v };
          changed = true;
        } else {
          const min = Math.min(existing.min, v);
          const max = Math.max(existing.max, v);
          if (min !== existing.min || max !== existing.max) {
            next[d.offset] = { min, max };
            changed = true;
          }
        }
      }
      return changed ? next : prevRange;
    });
  }, []);

  const handleRawReport = useCallback(
    (payload: RawReportPayload) => {
      // Coalesce bursts to one React update per animation frame.
      pendingPayloadRef.current = payload;
      if (rafRef.current != null) return;
      rafRef.current = requestAnimationFrame(() => {
        rafRef.current = null;
        const p = pendingPayloadRef.current;
        pendingPayloadRef.current = null;
        if (p) applyPayloadToUi(p);
      });
    },
    [applyPayloadToUi],
  );

  // Subscribe to raw report event
  useEffect(() => {
    let cancelled = false;
    const setup = async () => {
      const unlisten = await listen<RawReportPayload>("controller-raw-report", (e) => {
        if (!cancelled && e.payload.controller_id === controllerId) {
          handleRawReport(e.payload);
        }
      });
      if (!cancelled) {
        unlistenRef.current = unlisten;
      } else {
        unlisten();
      }
    };
    setup().catch((err) => {
      console.warn("ControllerByteMapper: listen failed", err);
    });
    return () => {
      cancelled = true;
      if (rafRef.current != null) {
        cancelAnimationFrame(rafRef.current);
        rafRef.current = null;
      }
      if (unlistenRef.current) {
        unlistenRef.current();
        unlistenRef.current = null;
      }
    };
  }, [controllerId, handleRawReport]);

  const namedOffsets = new Set(Object.keys(namedAxes).map(Number));
  const namedBitKeys = new Set(Object.keys(namedBits));
  const dpadNibbles = useMemo(() => {
    const map = new Map<number, number>();
    for (const [offsetStr, info] of Object.entries(namedAxes)) {
      if (info.mappingType === "dpad" && info.bitIndex !== undefined) {
        map.set(Number(offsetStr), info.bitIndex);
      }
    }
    return map;
  }, [namedAxes]);

  const defaultDpadLogicalMin = useMemo(() => {
    for (const ax of selectedController?.axes ?? []) {
      if (ax.hat_direction != null) return ax.logical_min;
    }
    return 0;
  }, [selectedController?.axes]);

  const pairedOffsets = useMemo(() => {
    const set = new Set<number>();
    for (const [offsetStr, info] of Object.entries(namedAxes)) {
      if ((info.bitSize ?? 8) > 8) {
        const offset = Number(offsetStr);
        set.add(offset);
        set.add(offset + 1);
      }
    }
    return set;
  }, [namedAxes]);

  function handleCellClick(offset: number, element: HTMLElement) {
    setPopoverOffset(offset);
    setSelectedBit(undefined);
    setExpandedBitByte(null);
    setCellAnchor(element);
  }

  function handleBitClick(byteOffset: number, bitIndex: number, element: HTMLElement) {
    setPopoverOffset(byteOffset);
    setSelectedBit(bitIndex);
    setCellAnchor(element);
  }

  function handleExpandBits() {
    if (popoverOffset !== null) {
      setExpandedBitByte(popoverOffset);
      setPopoverOffset(null);
      setSelectedBit(undefined);
    }
  }

  function handleNameSave(offset: number, name: string, mappingType: MappingType, bitIndex?: number, bitSize?: number, encoding?: DpadEncoding, directionBits?: Record<string, number>, logicalMin?: number, logicalMax?: number) {
    if (!name.trim()) return;
    markDirty();
    if (bitIndex != null) {
    if (mappingType === "dpad") {
      const nibbleStart = Math.max(0, bitIndex - 3);
      setNamedBits((prev) => {
        const next = { ...prev };
        for (let b = nibbleStart; b < nibbleStart + 4 && b < 8; b++) {
          delete next[`${offset}:${b}`];
        }
        return next;
      });
      setNamedAxes((prev) => ({
        ...prev,
        [offset]: {
          name: name.trim(),
          logicalMin: prev[offset]?.logicalMin ?? logicalMin ?? 0,
          logicalMax: prev[offset]?.logicalMax ?? logicalMax ?? 7,
          mappingType: "dpad",
          inverted: prev[offset]?.inverted ?? false,
          bitIndex: nibbleStart,
          encoding: encoding ?? prev[offset]?.encoding ?? "hat",
          directionBits: directionBits ?? prev[offset]?.directionBits,
        },
      }));
        setPopoverOffset(null);
        setSelectedBit(undefined);
        return;
      }
      const existingAx = namedAxes[offset];
      if (existingAx?.mappingType === "dpad" && existingAx.bitIndex !== undefined &&
          bitIndex >= existingAx.bitIndex && bitIndex < existingAx.bitIndex + 4) {
        setNamedAxes((prev) => Object.fromEntries(Object.entries(prev).filter(([k]) => Number(k) !== offset)));
      }
      const key = `${offset}:${bitIndex}`;
      setNamedBits((prev) => ({ ...prev, [key]: { name: name.trim(), inverted: prev[key]?.inverted ?? false } }));
      setPopoverOffset(null);
      setSelectedBit(undefined);
      return;
    }
    // Byte-level dpad not supported — only bit-level dpad is valid
    if (mappingType === "dpad") {
      setPopoverOffset(null);
      return;
    }
    const range = observedRange[offset] ?? { min: 0, max: 255 };
    setNamedAxes((prev) => ({
      ...prev,
      [offset]: {
        name: name.trim(),
        logicalMin: prev[offset]?.logicalMin ?? range.min,
        logicalMax: prev[offset]?.logicalMax ?? range.max,
        mappingType,
        inverted: prev[offset]?.inverted ?? false,
        bitSize: bitSize ?? prev[offset]?.bitSize,
      },
    }));
    setPopoverOffset(null);
  }

  function handleNameRemove(offset: number, bitIndex?: number) {
    markDirty();
    if (bitIndex != null) {
      setNamedAxes((prev) => {
        const existing = prev[offset];
        if (existing && existing.mappingType === "dpad") {
          return Object.fromEntries(Object.entries(prev).filter(([k]) => Number(k) !== offset));
        }
        return prev;
      });
      const key = `${offset}:${bitIndex}`;
      setNamedBits((prev) => Object.fromEntries(Object.entries(prev).filter(([k]) => k !== key)));
      return;
    }
    setNamedAxes((prev) => Object.fromEntries(Object.entries(prev).filter(([k]) => Number(k) !== offset)));
  }

  function handleToggleInvert(offset: number, bitIndex?: number) {
    markDirty();
    if (bitIndex != null) {
      setNamedAxes((prev) => {
        const entry = prev[offset];
        if (entry && entry.mappingType === "dpad") {
          return { ...prev, [offset]: { ...entry, inverted: !entry.inverted } };
        }
        return prev;
      });
      const key = `${offset}:${bitIndex}`;
      setNamedBits((prev) => {
        const entry = prev[key];
        if (!entry) return prev;
        return { ...prev, [key]: { ...entry, inverted: !entry.inverted } };
      });
      return;
    }
    setNamedAxes((prev) => {
      const entry = prev[offset];
      if (!entry) return prev;
      return {
        ...prev,
        [offset]: { ...entry, inverted: !entry.inverted },
      };
    });
  }

  function handleSelectOffset(offset: number, bitIndex?: number) {
    setPopoverOffset(offset);
    setSelectedBit(bitIndex);
    setExpandedBitByte(bitIndex != null ? offset : null);
  }

  const continuousAxesMissingRest = useMemo(() => {
    return Object.values(namedAxes).some(
      (info) => info.mappingType === "axis" && typeof info.rest !== "number",
    );
  }, [namedAxes]);

  function handleCaptureRest() {
    if (capturingRest || Object.keys(namedAxes).length === 0) return;
    setCapturingRest(true);
    setRestCaptureMsg(null);
    restSnapshotsRef.current = [];
    capturingRestRef.current = true;

    window.setTimeout(() => {
      capturingRestRef.current = false;
      setCapturingRest(false);
      const snapshots = restSnapshotsRef.current;
      restSnapshotsRef.current = [];
      if (snapshots.length < 2) {
        setRestCaptureMsg("Not enough idle samples — try again with controller still.");
        return;
      }
      const baseline = meanByteBaseline(snapshots);
      let updated = 0;
      setNamedAxes((prev) => {
        const next = { ...prev };
        for (const [offStr, info] of Object.entries(next)) {
          if (info.mappingType !== "axis") continue;
          const rest = restFromBaseline(
            baseline,
            Number(offStr),
            info.logicalMin,
            info.logicalMax,
            info.bitSize ?? 8,
          );
          if (rest == null) continue;
          next[Number(offStr)] = { ...info, rest };
          updated++;
        }
        return next;
      });
      markDirty();
      setRestCaptureMsg(
        updated > 0
          ? `Rest calibrated on ${updated} axis${updated !== 1 ? "es" : ""}. Save to keep.`
          : "No continuous axes to calibrate.",
      );
    }, 1500);
  }

  async function handleSaveProfile() {
    setSaving(true);
    setSaveError(null);
    setSaveSuccess(false);

    const name = profileName.trim() || `vendor_${vidPid.replace(":", "_")}`;
    const axes: Record<
      string,
      {
        offset: number;
        logical_min: number;
        logical_max: number;
        mapping_type: MappingType;
        inverted: boolean;
        bit_index?: number;
        bit_size?: number;
        rest?: number;
      }
    > = {};
    const dpads: Record<string, { offset: number; bit_index: number; logical_min: number; logical_max: number; inverted: boolean; encoding?: DpadEncoding; direction_bits?: Record<string, number> }> = {};
    for (const [offsetStr, info] of Object.entries(namedAxes)) {
      if (info.mappingType === "dpad" && info.bitIndex !== undefined) {
        const dpadEntry: typeof dpads[string] = {
          offset: Number(offsetStr),
          bit_index: info.bitIndex,
          logical_min: info.logicalMin,
          logical_max: info.logicalMax,
          inverted: info.inverted,
        };
        if (info.encoding && info.encoding !== "hat") {
          dpadEntry.encoding = info.encoding;
        }
        if (info.directionBits && Object.keys(info.directionBits).length > 0) {
          dpadEntry.direction_bits = info.directionBits;
        }
        dpads[info.name] = dpadEntry;
      } else {
        const entry: typeof axes[string] = {
          offset: Number(offsetStr),
          logical_min: info.logicalMin,
          logical_max: info.logicalMax,
          mapping_type: info.mappingType,
          inverted: info.inverted,
        };
        if (info.bitIndex !== undefined) {
          entry.bit_index = info.bitIndex;
        }
        if (info.bitSize !== undefined && info.bitSize !== 8) {
          entry.bit_size = info.bitSize;
        }
        if (info.mappingType === "axis" && typeof info.rest === "number") {
          entry.rest = info.rest;
        }
        axes[info.name] = entry;
      }
    }
    // Merge bit-level mappings
    for (const [key, bitInfo] of Object.entries(namedBits)) {
      const [byteOff, bitIdx] = key.split(":").map(Number);
      axes[bitInfo.name] = {
        offset: byteOff,
        logical_min: 0,
        logical_max: 1,
        mapping_type: "button",
        inverted: bitInfo.inverted,
        bit_index: bitIdx,
      };
    }

    const profile: VendorProfile = {
      name,
      report_id: reportId,
      axes: axes as VendorProfile["axes"],
      dpads: dpads as VendorProfile["dpads"],
    };

    try {
      await invoke("save_vendor_profile", { vidPid, profile });
      markClean();
      setSaveSuccess(true);
      setSaveError(null);
      // Re-fetch controller list so has_vendor_profile updates
      const updatedControllers: ControllerInfo[] = await invoke("list_controllers");
      setControllers(updatedControllers);
      if (saveTimeoutRef.current) clearTimeout(saveTimeoutRef.current);
      saveTimeoutRef.current = window.setTimeout(() => {
        saveTimeoutRef.current = null;
        onProfileSaved();
      }, 1200);
    } catch (err: unknown) {
      setSaveError(String(err));
    } finally {
      setSaving(false);
    }
  }

  const hasBytes = bytes.length > 0;

  if (loadingProfile) {
    return (
      <div className="flex items-center justify-center py-12 text-sm text-content-secondary/60">
        Loading profile...
      </div>
    );
  }

  return (
    <div className="flex gap-4 h-full">
      {/* Left pane: full raw bytes grid (perf: backend noise-mask + rAF; full table is fine) */}
      <div className="w-[600px] shrink-0 overflow-auto space-y-3">
        <div className="flex items-center justify-between gap-2">
          <h3 className="text-sm font-semibold text-content-primary">HID Byte Mapper</h3>
          <div className="text-xs text-content-secondary/60 font-mono shrink-0">
            RID 0x{reportId.toString(16).padStart(2, "0").toUpperCase()}
            {" · "}
            {bytes.length} B
          </div>
        </div>

        {!hasBytes && (
          <div className="text-sm text-content-secondary/60 text-center py-8">
            Waiting for HID report data…
          </div>
        )}

        {hasBytes && (
          <RawBytesGrid
            bytes={bytes}
            deltas={deltas}
            namedOffsets={namedOffsets}
            onCellClick={(offset, element) => handleCellClick(offset, element)}
            highlightOffset={popoverOffset}
            expandedByteOffset={expandedBitByte}
            recentBitChanges={recentBitChanges}
            onBitClick={(byteOffset, bitIndex, element) =>
              handleBitClick(byteOffset, bitIndex, element)
            }
            onDismissBitBar={() => setExpandedBitByte(null)}
            namedBitKeys={namedBitKeys}
            dpadNibbles={dpadNibbles}
            pairedOffsets={pairedOffsets}
          />
        )}
      </div>

      {/* Right pane: save + overview — scrollable independently */}
      <div className="flex-1 flex flex-col h-full min-h-0">
        {/* Save section — always visible */}
        <div className="shrink-0 bg-surface-secondary rounded-lg border border-border p-4 mb-4">
          <div className="flex items-end gap-4 flex-wrap">
            <div className="flex-1 min-w-[10rem]">
              <label className="block text-xs text-content-secondary mb-1">Profile Name</label>
              <input
                type="text"
                value={profileName}
                onChange={(e) => { setProfileName(e.target.value); markDirty(); }}
                placeholder={`vendor_${vidPid.replace(":", "_")}`}
                className="w-full bg-surface-secondary border border-border rounded-md px-3 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors placeholder:text-content-secondary/50"
              />
            </div>
            <button
              type="button"
              onClick={handleCaptureRest}
              disabled={capturingRest || Object.keys(namedAxes).length === 0}
              title="Leave sticks and triggers released, then capture idle rest for speed axes"
              className={[
                "rounded-md px-4 py-2 text-sm font-medium transition-all disabled:opacity-40 disabled:cursor-not-allowed",
                continuousAxesMissingRest
                  ? "bg-accent text-white ring-2 ring-accent/60 ring-offset-1 ring-offset-surface-secondary hover:brightness-110"
                  : "bg-surface-tertiary text-content-primary border border-border hover:bg-surface-primary",
              ].join(" ")}
            >
              {capturingRest ? "Capturing…" : continuousAxesMissingRest ? "Capture rest ★" : "Capture rest"}
            </button>
            <button
              type="button"
              onClick={handleSaveProfile}
              disabled={saving || Object.keys(namedAxes).length === 0}
              className="rounded-md px-6 py-2 text-sm font-medium bg-accent text-white hover:brightness-110 active:brightness-90 transition-all disabled:opacity-40 disabled:cursor-not-allowed"
            >
              {saving ? "Saving..." : saveSuccess ? "Saved! ✓" : "Save"}
            </button>
          </div>
          {continuousAxesMissingRest && !capturingRest && (
            <p className="text-[11px] text-accent mt-2">
              Rest values missing — leave controller idle and click Capture rest (needed for speed bars).
            </p>
          )}
          {restCaptureMsg && (
            <p className="text-xs text-content-secondary mt-2">{restCaptureMsg}</p>
          )}
          {saveError && (
            <p className="text-xs text-red-400 mt-2">{saveError}</p>
          )}
          {saveSuccess && (
            <p className="text-xs text-green-400 mt-2">
              Profile saved. Switching to remap view...
            </p>
          )}
        </div>

        {/* Overview table — scrollable when entries overflow */}
        <div className="flex-1 overflow-y-auto min-h-0">
          <OverviewTable
            namedAxes={namedAxes as Record<number, { name: string; logicalMin: number; logicalMax: number; mappingType: MappingType; inverted: boolean; bitIndex?: number; bitSize?: number; encoding?: DpadEncoding; directionBits?: Record<string, number> }>}
            namedBits={namedBits as Record<string, { name: string; inverted: boolean }>}
            bytes={bytes}
            deltas={deltas}
            onRemove={handleNameRemove}
            onSelect={handleSelectOffset}
            onToggleInvert={handleToggleInvert}
          />
        </div>
      </div>

      {/* Byte naming popover — rendered globally so it can overflow */}
      {popoverOffset !== null && (() => {
        const axEntry = namedAxes[popoverOffset];
        const dpadHidAxis = selectedController?.axes?.find(
          (a) => a.byte_offset === popoverOffset && a.hat_direction != null
        );
        const isBitDpad = selectedBit !== undefined &&
          axEntry?.mappingType === "dpad" &&
          axEntry?.bitIndex !== undefined &&
          selectedBit >= axEntry.bitIndex &&
          selectedBit < axEntry.bitIndex + 4;
        const bitCurrentName = selectedBit !== undefined
          ? (namedBits[`${popoverOffset}:${selectedBit}`]?.name ?? (isBitDpad ? axEntry?.name ?? "" : ""))
          : (axEntry?.name ?? "");
        return (
          <ByteCellPopover
            offset={popoverOffset}
            bitIndex={selectedBit}
            currentName={bitCurrentName}
            currentMappingType={selectedBit !== undefined
              ? (isBitDpad ? "dpad" : "button")
              : (axEntry?.mappingType ?? "axis")}
            suggestions={COMMON_AXIS_NAMES}
            byteValue={bytes[popoverOffset] ?? 0}
            logicalMin={observedRange[popoverOffset]?.min ?? 0}
            logicalMax={observedRange[popoverOffset]?.max ?? 255}
            nibbleValue={selectedBit !== undefined ? ((bytes[popoverOffset] ?? 0) >> Math.max(0, selectedBit - 3)) & 0x0F : undefined}
            currentBitSize={axEntry?.bitSize ?? 8}
            currentEncoding={axEntry?.encoding}
            currentDirectionBits={axEntry?.directionBits}
            nibbleLogicalMin={axEntry?.mappingType === "dpad"
              ? axEntry?.logicalMin
              : (dpadHidAxis?.logical_min ?? defaultDpadLogicalMin)}
            onSave={(name, mappingType, bitIndex, bitSize, encoding, directionBits, logicalMin, logicalMax) => handleNameSave(popoverOffset, name, mappingType, bitIndex, bitSize, encoding, directionBits, logicalMin, logicalMax)}
            onExpandBits={selectedBit === undefined ? handleExpandBits : undefined}
            onClose={() => { setPopoverOffset(null); setSelectedBit(undefined); }}
            anchorRef={cellAnchor}
          />
        );
      })()}
    </div>
  );
}
