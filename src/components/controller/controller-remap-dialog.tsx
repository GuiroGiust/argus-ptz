import { useState, useEffect, useCallback, useRef, useMemo, useId } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTauriEvent } from "../../hooks/use-tauri-event";
import { useUiStore } from "../../stores/ui-store";
import { useControllerStore } from "../../stores/controller-store";
import { useTauri } from "../../hooks/use-tauri";
import { getErrorMessage } from "../../lib/error-message";
import { JoystickPreview } from "../ptz/joystick-preview";
import { BezierCurveEditor } from "./bezier-curve-editor";
import { AxisValueIndicator } from "./axis-value-indicator";
import { ControllerByteMapper } from "./controller-byte-mapper";
import { ControllerSetupWizard } from "./controller-setup-wizard";
import type {
  BezierParams,
  CurveType,
  ControllerProfile,
  ControllerInfo,
  JoystickValues,
  VendorProfile,
  ButtonMapping,
} from "../../lib/constants";
import { DEFAULT_ACTIONS, COMBO_ACTIONS, DPAD_8_WAY, EVENTS, DEFAULTS } from "../../lib/constants";
import {
  normalizeControlName,
  controlNamesEqual,
  formatPressedButtons,
  resolveButtonCommand,
  normalizeButtonMapping,
} from "../../lib/control-names";
import { vendorRestForAxis } from "../../lib/axis-rest";
import { effectiveSpeedMultiplierForAxis } from "../../lib/speed-multiplier";
import { contractTiltFromAxis, vendorAxisInverted } from "../../lib/tilt-contract";

const CURVE_OPTIONS: { value: CurveType; label: string }[] = [
  { value: "Linear", label: "Linear" },
  { value: "Exponential", label: "Exponential" },
  { value: "Bezier", label: "Bezier" },
];

const DEFAULT_BEZIER: BezierParams = { x1: 0, y1: 0, x2: 1, y2: 1 };

function getAxisLiveValue(axisValues: JoystickValues, axisName: string): number {
  if (!axisName) return 0;
  const want = normalizeControlName(axisName);
  // Prefer full named map (includes LT, RT, vendor names) — case-insensitive.
  const named = axisValues.named_axes;
  if (named) {
    if (typeof named[axisName] === "number" && !Number.isNaN(named[axisName])) {
      return named[axisName];
    }
    for (const [k, v] of Object.entries(named)) {
      if (normalizeControlName(k) === want && typeof v === "number" && !Number.isNaN(v)) {
        return v;
      }
    }
  }
  switch (want) {
    case "LEFT_X":
      return axisValues.left_x;
    case "LEFT_Y":
      return axisValues.left_y;
    case "RIGHT_X":
      return axisValues.right_x;
    case "RIGHT_Y":
      return axisValues.right_y;
    case "Z_AXIS":
      return axisValues.z_axis;
    case "PAN":
      return axisValues.pan;
    case "TILT":
      return axisValues.tilt;
    case "ZOOM":
      return axisValues.zoom;
    default:
      return 0;
  }
}

/** Tilt preview source with the TILT-A contract sign (stick up = +), pre-invertTilt.
 *  HID path (named_axes populated): raw named value carries the Byte Map invert -> mirror Rust tilt_from_source.
 *  gilrs path (named_axes empty): left_y/right_y fallbacks are already up = + -> pass through. */
function tiltPreviewSource(axisValues: JoystickValues, tiltAxis: string, vendorProfile: VendorProfile | null): number {
  if (!tiltAxis) return 0;
  const raw = getAxisLiveValue(axisValues, tiltAxis);
  const hasNamed = !!axisValues.named_axes && Object.keys(axisValues.named_axes).length > 0;
  if (!hasNamed) return raw;
  return contractTiltFromAxis(tiltAxis, raw, vendorAxisInverted(vendorProfile, tiltAxis));
}

/** Match backend `process_axis` invert + dead-zone (preview skips curves). */
function applyAxisConfig(raw: number, invert: boolean, deadZone: number): number {
  const v = invert ? -raw : raw;
  if (Math.abs(v) < deadZone) return 0;
  return Math.max(-1, Math.min(1, v));
}

interface DialogProfile {
  name: string;
  controllerId: string;
  panCurve: CurveType;
  tiltCurve: CurveType;
  zoomCurve: CurveType;
  panBezier: BezierParams;
  tiltBezier: BezierParams;
  zoomBezier: BezierParams;
  panAxis: string;
  tiltAxis: string;
  zoomAxis: string;
  panTiltSpeedAxis: string;
  zoomSpeedAxis: string;
  invertPan: boolean;
  invertTilt: boolean;
  invertZoom: boolean;
  panDeadZone: number;
  tiltDeadZone: number;
  zoomDeadZone: number;
  panTiltSpeedDeadZone: number;
  panTiltSpeedCurve: CurveType;
  panTiltSpeedBezier: BezierParams;
  zoomSpeedDeadZone: number;
  zoomSpeedCurve: CurveType;
  zoomSpeedBezier: BezierParams;
}

function defaultProfile(): DialogProfile {
  return {
    name: "",
    controllerId: "",
    panCurve: "Linear",
    tiltCurve: "Exponential",
    zoomCurve: "Linear",
    panBezier: DEFAULT_BEZIER,
    tiltBezier: DEFAULT_BEZIER,
    zoomBezier: DEFAULT_BEZIER,
    panAxis: "",
    tiltAxis: "",
    zoomAxis: "",
    panTiltSpeedAxis: "",
    zoomSpeedAxis: "",
    invertPan: false,
    invertTilt: false,
    invertZoom: false,
    panDeadZone: 0.15,
    tiltDeadZone: 0.15,
    zoomDeadZone: 0.15,
    panTiltSpeedDeadZone: 0.0,
    panTiltSpeedCurve: "Linear",
    panTiltSpeedBezier: DEFAULT_BEZIER,
    zoomSpeedDeadZone: 0.0,
    zoomSpeedCurve: "Linear",
    zoomSpeedBezier: DEFAULT_BEZIER,
  };
}

/** Normalize axis fields on a dialog profile to UPPERCASE. */
function normalizeDialogAxes(p: DialogProfile): DialogProfile {
  return {
    ...p,
    panAxis: p.panAxis ? normalizeControlName(p.panAxis) : "",
    tiltAxis: p.tiltAxis ? normalizeControlName(p.tiltAxis) : "",
    zoomAxis: p.zoomAxis ? normalizeControlName(p.zoomAxis) : "",
    panTiltSpeedAxis: p.panTiltSpeedAxis ? normalizeControlName(p.panTiltSpeedAxis) : "",
    zoomSpeedAxis: p.zoomSpeedAxis ? normalizeControlName(p.zoomSpeedAxis) : "",
  };
}

const FOCUSABLE = "a[href], button, input, select, textarea, [tabindex]";

/** Rendered, enabled, tabbable controls; skips hidden/inert subtrees and disabled fieldsets. */
function tabbables(root: HTMLElement): HTMLElement[] {
  const shown = new Map<HTMLElement, boolean>();
  return [...root.querySelectorAll<HTMLElement>(FOCUSABLE)].filter(
    (el) =>
      el.tabIndex >= 0 &&
      !el.hasAttribute("disabled") &&
      !el.closest("fieldset[disabled], [hidden], [inert]") &&
      isRendered(el, root, shown),
  );
}

/**
 * True when el is displayed and visible. Uses checkVisibility where the engine
 * has it; otherwise walks ancestors once per tabbables() call via `shown`.
 */
function isRendered(el: HTMLElement, root: HTMLElement, shown: Map<HTMLElement, boolean>): boolean {
  if (typeof el.checkVisibility === "function") {
    return el.checkVisibility({ visibilityProperty: true });
  }
  // visibility inherits, so the element's own computed value is enough.
  if (window.getComputedStyle(el).visibility === "hidden") return false;
  return isDisplayed(el, root, shown);
}

function isDisplayed(node: HTMLElement, root: HTMLElement, shown: Map<HTMLElement, boolean>): boolean {
  const cached = shown.get(node);
  if (cached !== undefined) return cached;
  const parent = node.parentElement;
  const result =
    window.getComputedStyle(node).display !== "none" &&
    (node === root || parent === null || isDisplayed(parent, root, shown));
  shown.set(node, result);
  return result;
}

export function ControllerRemapDialog() {
  const titleId = useId();
  const remapDialogOpen = useUiStore((s) => s.remapDialogOpen);
  const closeRemapDialog = useUiStore((s) => s.closeRemapDialog);
  const controllers = useControllerStore((s) => s.controllers);
  const profiles = useControllerStore((s) => s.profiles);
  const refreshProfiles = useControllerStore((s) => s.refreshProfiles);
  const activeProfileId = useControllerStore((s) => s.activeProfileId);
  const setActiveProfile = useControllerStore((s) => s.setActiveProfile);
  const { saveControllerProfile, loadControllerProfile } = useTauri();

  const [profile, setProfile] = useState<DialogProfile>(defaultProfile);
  const [loadOpen, setLoadOpen] = useState(false);
  const [saveMsg, setSaveMsg] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [showByteMapper, setShowByteMapper] = useState(false);
  const [showWizard, setShowWizard] = useState(false);
  const [byteMapperControllerId, setByteMapperControllerId] = useState<string | null>(null);
  const [byteMapperDirty, setByteMapperDirty] = useState(false);
  const [existingVendorProfile, setExistingVendorProfile] = useState<VendorProfile | null>(null);
  const [mappings, setMappings] = useState<ButtonMapping[]>(
    [...COMBO_ACTIONS, ...DEFAULT_ACTIONS].map((action) => ({ action, primary_button: "", secondary_button: null }))
  );
  const [recordMode, setRecordMode] = useState(false);
  const [recordHighlight, setRecordHighlight] = useState<number | null>(null);
  const [recordCombo, setRecordCombo] = useState<string | null>(null);
  const [lastButton, setLastButton] = useState<string>("");
  const [currentCommand, setCurrentCommand] = useState<string>("");
  const [vendorProfile, setVendorProfile] = useState<VendorProfile | null>(null);
  const formGenRef = useRef(0);
  const markFormEdited = () => {
    formGenRef.current += 1;
  };

  // ── Derived: vendor profile button names + reverse map (all UPPERCASE) ──
  const vpButtonNames = useMemo(() => {
    if (!vendorProfile) return [];
    return Object.entries(vendorProfile.axes)
      .filter(([_, def]) => def.mapping_type === "button")
      .map(([name]) => normalizeControlName(name));
  }, [vendorProfile]);

  const reverseButtonMap = useMemo(() => {
    const map = new Map<string, string>();
    if (!vendorProfile) return map;
    for (const [name, def] of Object.entries(vendorProfile.axes)) {
      if (def.mapping_type === "button" && def.bit_index != null) {
        const friendly = normalizeControlName(name);
        // Raw HID bit labels (legacy) + already-friendly UPPERCASE names.
        map.set(`button_${def.offset}_${def.bit_index}`, friendly);
        map.set(normalizeControlName(`button_${def.offset}_${def.bit_index}`), friendly);
        map.set(friendly, friendly);
      }
    }
    return map;
  }, [vendorProfile]);

  /** Button / dpad names from vendor profile only (UPPERCASE). */
  const buttonOptions = useMemo(() => {
    if (!vendorProfile) return [];
    const options = new Set<string>(vpButtonNames);

    const addEightWay = (prefix: string) => {
      const base = normalizeControlName(prefix.replace(/_+$/, "") || "dpad");
      for (const dir of DPAD_8_WAY) {
        options.add(normalizeControlName(`${base}_${dir}`));
      }
    };

    // Explicit dpad entries → full 8-way direction buttons (incl. diagonals).
    if (vendorProfile.dpads && Object.keys(vendorProfile.dpads).length > 0) {
      for (const dpadName of Object.keys(vendorProfile.dpads)) {
        // "dpad" → DPAD_UP; "hat" → HAT_UP
        const raw = dpadName.includes("_") ? dpadName.split("_")[0] : dpadName;
        addEightWay(raw);
      }
    }

    // Axes already named dpad_* / hat (from discover or vendor) → complete the 8-way set.
    const axisNames = Object.keys(vendorProfile.axes).map((n) => n.toLowerCase());
    if (axisNames.some((n) => n.startsWith("dpad_") || n.startsWith("hat_"))) {
      const prefix = axisNames.some((n) => n.startsWith("hat_")) ? "hat" : "dpad";
      addEightWay(prefix);
    }

    return Array.from(options).sort((a, b) => a.localeCompare(b));
  }, [vendorProfile, vpButtonNames]);

  /** Axis names from vendor profile only (mapping_type === "axis"), UPPERCASE. */
  const axisOptions = useMemo(() => {
    if (!vendorProfile) return [];
    return Object.entries(vendorProfile.axes)
      .filter(([, def]) => def.mapping_type === "axis" || def.mapping_type == null)
      .map(([name]) => normalizeControlName(name))
      .sort((a, b) => a.localeCompare(b));
  }, [vendorProfile]);

  function updateProfile(changes: Partial<DialogProfile>) {
    markFormEdited();
    setProfile((prev) => ({ ...prev, ...changes }));
  }

  /** Physical buttons assigned to "Combination Button 1/2" rows (modifiers for combos). */
  function getComboModifiers(): string[] {
    const mods: string[] = [];
    for (const m of mappings) {
      if (COMBO_ACTIONS.includes(m.action as typeof COMBO_ACTIONS[number]) && m.primary_button) {
        mods.push(normalizeControlName(m.primary_button));
      }
    }
    return mods;
  }

  function isComboModifierButton(buttonName: string): boolean {
    if (!buttonName) return false;
    const want = normalizeControlName(buttonName);
    return getComboModifiers().some((m) => m === want);
  }

  function mergeMappings(saved: ButtonMapping[] | undefined): ButtonMapping[] {
    const savedMap = new Map(
      (saved ?? []).map((m) => [m.action, normalizeButtonMapping(m)]),
    );
    const allActions = [...COMBO_ACTIONS, ...DEFAULT_ACTIONS];
    return allActions.map(
      (action) =>
        savedMap.get(action) ?? { action, primary_button: "", secondary_button: null },
    );
  }

  function addMapping() {
    markFormEdited();
    setMappings((prev) => [...prev, { action: DEFAULT_ACTIONS[0], primary_button: "", secondary_button: null }]);
  }

  function removeMapping(index: number) {
    if (COMBO_ACTIONS.includes(mappings[index]?.action as typeof COMBO_ACTIONS[number])) return;
    markFormEdited();
    setMappings((prev) => prev.filter((_, i) => i !== index));
  }

  function updateMapping(index: number, field: keyof ButtonMapping, value: string | null) {
    markFormEdited();
    setMappings((prev) =>
      prev.map((m, i): ButtonMapping => {
        if (i !== index) return m;
        if (field === "primary_button") {
          const nextPrimary = value ? normalizeControlName(value) : "";
          // Button 2 only valid when Button 1 is a combo modifier.
          const stillCombo =
            !!nextPrimary &&
            prev.some(
              (row) =>
                COMBO_ACTIONS.includes(row.action as (typeof COMBO_ACTIONS)[number]) &&
                controlNamesEqual(row.primary_button, nextPrimary),
            );
          return {
            ...m,
            primary_button: nextPrimary,
            secondary_button: stillCombo
              ? m.secondary_button
                ? normalizeControlName(m.secondary_button)
                : null
              : null,
          };
        }
        if (field === "secondary_button") {
          return {
            ...m,
            secondary_button: value ? normalizeControlName(value) : null,
          };
        }
        if (field === "action") {
          return { ...m, action: value ?? m.action };
        }
        return m;
      }),
    );
  }

  // The dialog mounts only while open, so this listener is not re-bound when
  // the byte mapper opens or becomes dirty. Read those flags through refs.
  const showByteMapperRef = useRef(showByteMapper);
  const byteMapperDirtyRef = useRef(byteMapperDirty);
  showByteMapperRef.current = showByteMapper;
  byteMapperDirtyRef.current = byteMapperDirty;

  useEffect(() => {
    if (!remapDialogOpen) return;
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (showByteMapperRef.current && byteMapperDirtyRef.current && !window.confirm("Quit without saving")) return;
        closeRemapDialog();
        setShowByteMapper(false);
        setShowWizard(false);
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [remapDialogOpen, closeRemapDialog]);

  const panelRef = useRef<HTMLDivElement>(null);
  const closeButtonRef = useRef<HTMLButtonElement>(null);

  // Focus moves into the dialog on open and back to the opener on close.
  useEffect(() => {
    if (!remapDialogOpen) return;
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    closeButtonRef.current?.focus();
    return () => {
      if (opener?.isConnected) opener.focus();
    };
  }, [remapDialogOpen]);

  // Tab and Shift+Tab wrap inside the panel. Listens on window so a Tab after
  // the focused control was removed (focus fell to body) still lands inside.
  useEffect(() => {
    if (!remapDialogOpen) return;
    const handleTab = (e: KeyboardEvent) => {
      const panel = panelRef.current;
      if (e.key !== "Tab" || !panel) return;
      const items = tabbables(panel);
      if (items.length === 0) {
        e.preventDefault();
        return;
      }
      const first = items[0];
      const last = items[items.length - 1];
      const active = document.activeElement;
      if (!panel.contains(active)) {
        e.preventDefault();
        (e.shiftKey ? last : first).focus();
      } else if (e.shiftKey && active === first) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && active === last) {
        e.preventDefault();
        first.focus();
      }
    };
    window.addEventListener("keydown", handleTab);
    return () => window.removeEventListener("keydown", handleTab);
  }, [remapDialogOpen]);

  useEffect(() => {
    if (remapDialogOpen && controllers.length > 0 && !profile.controllerId) {
      setProfile((prev) => ({ ...prev, controllerId: controllers[0].id }));
    }
  }, [remapDialogOpen, controllers, profile.controllerId]);

  // When selected controller is deselected or disconnected, clear byte mapper view
  useEffect(() => {
    if (!remapDialogOpen) return;
    const selCtrl = controllers.find((c) => c.id === profile.controllerId);
    if (!selCtrl && showByteMapper) {
      setShowByteMapper(false);
      setByteMapperControllerId(null);
    }
  }, [remapDialogOpen, controllers, profile.controllerId]);

  // Run only when the dialog opens — NOT on every render.
  // (useTauri() returns new function identities each render; including them as
  // deps re-ran this effect and immediately closed the Load Profile menu.)
  useEffect(() => {
    formGenRef.current += 1;
    if (!remapDialogOpen) return;

    setLoadOpen(false);
    setSaveMsg(null);
    setError(null);
    void refreshProfiles();

    // If backend auto-activated a profile (restart/reconnect), hydrate the form.
    const autoName = useControllerStore.getState().activeProfileId;
    if (!autoName) return;

    let cancelled = false;
    const gen = formGenRef.current;
    void invoke<ControllerProfile>("load_controller_profile", { name: autoName })
      .then((cp) => {
        if (cancelled || gen !== formGenRef.current) return;
        const connectedId =
          useControllerStore.getState().controllers[0]?.id || cp.controller_id || "";
        setProfile(
          normalizeDialogAxes({
            name: cp.name,
            controllerId: connectedId,
            panCurve: cp.pan_curve,
            tiltCurve: cp.tilt_curve,
            zoomCurve: cp.zoom_curve,
            panBezier: cp.pan_bezier,
            tiltBezier: cp.tilt_bezier,
            zoomBezier: cp.zoom_bezier,
            panAxis: cp.pan_axis,
            tiltAxis: cp.tilt_axis,
            zoomAxis: cp.zoom_axis,
            panTiltSpeedAxis: cp.pan_tilt_speed_axis,
            zoomSpeedAxis: cp.zoom_speed_axis,
            invertPan: cp.invert_pan,
            invertTilt: cp.invert_tilt,
            invertZoom: cp.invert_zoom,
            panDeadZone: cp.pan_dead_zone,
            tiltDeadZone: cp.tilt_dead_zone,
            zoomDeadZone: cp.zoom_dead_zone,
            panTiltSpeedDeadZone: cp.pan_tilt_speed_dead_zone,
            panTiltSpeedCurve: cp.pan_tilt_speed_curve,
            panTiltSpeedBezier: cp.pan_tilt_speed_bezier,
            zoomSpeedDeadZone: cp.zoom_speed_dead_zone,
            zoomSpeedCurve: cp.zoom_speed_curve,
            zoomSpeedBezier: cp.zoom_speed_bezier,
          }),
        );
        setMappings(mergeMappings(cp.mappings));
      })
      .catch(() => {
        /* missing file — badge still works via store activeProfileId */
      });

    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- only on open transition
  }, [remapDialogOpen]);

  // Load vendor profile when controller changes
  useEffect(() => {
    if (!remapDialogOpen || !profile.controllerId) { setVendorProfile(null); return; }
    let cancelled = false;
    loadVendorProfileForController(profile.controllerId).then((vp) => {
      if (!cancelled) {
        setVendorProfile(vp);
        useControllerStore.getState().applyVendorProfileRests(vp);
      }
    });
    return () => { cancelled = true; };
  }, [remapDialogOpen, profile.controllerId]);

  async function handleByteProfileSaved() {
    const ctrlId = byteMapperControllerId ?? profile.controllerId;
    setShowByteMapper(false);
    setByteMapperControllerId(null);
    setByteMapperDirty(false);
    // Refresh rests so speed bars pick up Capture rest without restart.
    if (ctrlId) {
      const vp = await loadVendorProfileForController(ctrlId);
      setVendorProfile(vp);
      useControllerStore.getState().applyVendorProfileRests(vp);
    }
    markFormEdited();
    setProfile(defaultProfile());
  }

  async function handleSave() {
    setError(null);
    if (!profile.name.trim()) {
      setError("Enter a profile name");
      return;
    }
    const axes = normalizeDialogAxes(profile);
    const cp: ControllerProfile = {
      name: profile.name,
      controller_id: profile.controllerId,
      mappings: mappings
        .filter((m) => m.primary_button)
        .map((m) => normalizeButtonMapping(m)),
      pan_curve: axes.panCurve,
      tilt_curve: axes.tiltCurve,
      zoom_curve: axes.zoomCurve,
      pan_bezier: axes.panBezier,
      tilt_bezier: axes.tiltBezier,
      zoom_bezier: axes.zoomBezier,
      pan_axis: axes.panAxis,
      tilt_axis: axes.tiltAxis,
      zoom_axis: axes.zoomAxis,
      pan_tilt_speed_axis: axes.panTiltSpeedAxis,
      zoom_speed_axis: axes.zoomSpeedAxis,
      invert_pan: axes.invertPan,
      invert_tilt: axes.invertTilt,
      invert_zoom: axes.invertZoom,
      pan_dead_zone: axes.panDeadZone,
      tilt_dead_zone: axes.tiltDeadZone,
      zoom_dead_zone: axes.zoomDeadZone,
      pan_tilt_speed_dead_zone: axes.panTiltSpeedDeadZone,
      pan_tilt_speed_curve: axes.panTiltSpeedCurve,
      pan_tilt_speed_bezier: axes.panTiltSpeedBezier,
      zoom_speed_dead_zone: axes.zoomSpeedDeadZone,
      zoom_speed_curve: axes.zoomSpeedCurve,
      zoom_speed_bezier: axes.zoomSpeedBezier,
    };
    try {
      await saveControllerProfile(cp);
      // Activate so last-used mapping + UI state survive dialog close/reopen.
      if (profile.controllerId) {
        await setActiveProfile(profile.controllerId, profile.name);
      }
      useControllerStore.getState().setSpeedAxisNames({
        panTilt: axes.panTiltSpeedAxis,
        zoom: axes.zoomSpeedAxis,
      });
      setSaveMsg("Saved!");
      await refreshProfiles();
      setTimeout(() => setSaveMsg(null), 1500);
    } catch (err: unknown) {
      setError(getErrorMessage(err));
    }
  }

  async function handleLoad(name: string) {
    markFormEdited();
    const gen = formGenRef.current;
    setError(null);
    setLoadOpen(false);
    try {
      const cp = await loadControllerProfile(name);
      if (gen !== formGenRef.current) return;
      const controllerId =
        controllers.find((c) => c.id === profile.controllerId)?.id ||
        controllers[0]?.id ||
        cp.controller_id;
      useControllerStore.getState().setSpeedAxisNames({
        panTilt: cp.pan_tilt_speed_axis,
        zoom: cp.zoom_speed_axis,
      });
      setProfile(
        normalizeDialogAxes({
          name: cp.name,
          controllerId,
          panCurve: cp.pan_curve,
          tiltCurve: cp.tilt_curve,
          zoomCurve: cp.zoom_curve,
          panBezier: cp.pan_bezier,
          tiltBezier: cp.tilt_bezier,
          zoomBezier: cp.zoom_bezier,
          panAxis: cp.pan_axis,
          tiltAxis: cp.tilt_axis,
          zoomAxis: cp.zoom_axis,
          panTiltSpeedAxis: cp.pan_tilt_speed_axis,
          zoomSpeedAxis: cp.zoom_speed_axis,
          invertPan: cp.invert_pan,
          invertTilt: cp.invert_tilt,
          invertZoom: cp.invert_zoom,
          panDeadZone: cp.pan_dead_zone,
          tiltDeadZone: cp.tilt_dead_zone,
          zoomDeadZone: cp.zoom_dead_zone,
          panTiltSpeedDeadZone: cp.pan_tilt_speed_dead_zone,
          panTiltSpeedCurve: cp.pan_tilt_speed_curve,
          panTiltSpeedBezier: cp.pan_tilt_speed_bezier,
          zoomSpeedDeadZone: cp.zoom_speed_dead_zone,
          zoomSpeedCurve: cp.zoom_speed_curve,
          zoomSpeedBezier: cp.zoom_speed_bezier,
        }),
      );
      setMappings(mergeMappings(cp.mappings));
      // Auto-activate so badge + last-used map stay correct after reopen.
      if (controllerId) {
        await setActiveProfile(controllerId, cp.name);
      }
    } catch (err: unknown) {
      if (gen === formGenRef.current) {
        setError(getErrorMessage(err));
      }
    }
  }

  function handleNew() {
    markFormEdited();
    setError(null);
    setLoadOpen(false);
    setProfile(defaultProfile());
    setMappings([...COMBO_ACTIONS, ...DEFAULT_ACTIONS].map((action) => ({ action, primary_button: "", secondary_button: null })));
    setRecordMode(false);
    setRecordHighlight(null);
    setRecordCombo(null);
  }

  // Record mode: capture controller presses into Button 1 / Button 2.
  // Combo modifiers (buttons assigned to Combination Button 1/2) are never
  // accepted alone — Record waits for a second press (e.g. L1 + X, L1 + R1).
  const recordHighlightTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const handleRecordButton = useCallback(
    (rawButton: string) => {
      if (!recordMode) return;

      // Backend emits UPPERCASE friendly names; keep reverse map for legacy bit labels.
      const normalized = normalizeControlName(rawButton);
      const friendlyName =
        reverseButtonMap.get(rawButton) ??
        reverseButtonMap.get(normalized) ??
        (buttonOptions.includes(normalized) ? normalized : null);
      if (!friendlyName) return;

      const comboMods = mappings
        .filter(
          (m) =>
            COMBO_ACTIONS.includes(m.action as (typeof COMBO_ACTIONS)[number]) &&
            m.primary_button,
        )
        .map((m) => normalizeControlName(m.primary_button));
      const isMod = comboMods.includes(friendlyName);

      // First half of a combo: wait for Button 2 (do not exit record mode).
      if (isMod && !recordCombo) {
        setRecordCombo(friendlyName);
        return;
      }

      // Resolve target row (explicit highlight, or first empty non-combo action).
      let targetIndex = typeof recordHighlight === "number" ? recordHighlight : -1;
      if (targetIndex < 0) {
        targetIndex = mappings.findIndex(
          (m) =>
            !COMBO_ACTIONS.includes(m.action as (typeof COMBO_ACTIONS)[number]) &&
            !m.primary_button,
        );
      }
      if (targetIndex < 0) {
        setRecordMode(false);
        setRecordCombo(null);
        return;
      }

      if (recordCombo) {
        // Complete combo: Button 1 = modifier, Button 2 = this press (may also be a mod).
        markFormEdited();
        setMappings((prev) =>
          prev.map((m, i) =>
            i === targetIndex
              ? {
                  ...m,
                  primary_button: normalizeControlName(recordCombo),
                  secondary_button: friendlyName,
                }
              : m,
          ),
        );
        setRecordCombo(null);
      } else {
        // Non-modifier single press → Button 1 only (Button 2 stays inactive).
        markFormEdited();
        setMappings((prev) =>
          prev.map((m, i) =>
            i === targetIndex
              ? { ...m, primary_button: friendlyName, secondary_button: null }
              : m,
          ),
        );
      }

      setRecordHighlight(targetIndex);
      setRecordMode(false);
      if (recordHighlightTimer.current) clearTimeout(recordHighlightTimer.current);
      recordHighlightTimer.current = setTimeout(() => setRecordHighlight(null), 1000);
    },
    [recordMode, recordHighlight, recordCombo, mappings, reverseButtonMap, buttonOptions],
  );

  const handleRecordButtonRef = useRef(handleRecordButton);
  handleRecordButtonRef.current = handleRecordButton;

  useTauriEvent<{ controller_id: string; button: string }>(
    EVENTS.CONTROLLER_BUTTON_PRESSED,
    (payload) => {
      handleRecordButtonRef.current(payload.button);
    },
    [],
    remapDialogOpen && recordMode,
  );

  // Last Button = full pressed chord; Command = last valid mapping (≤2 buttons).
  const onButtonsChangedRef = useRef<(raw: string[]) => void>(() => {});
  onButtonsChangedRef.current = (raw) => {
    // Map any legacy bit labels → friendly UPPERCASE names.
    const friendly = raw
      .map(
        (b) =>
          reverseButtonMap.get(b) ??
          reverseButtonMap.get(normalizeControlName(b)) ??
          (buttonOptions.includes(normalizeControlName(b))
            ? normalizeControlName(b)
            : null),
      )
      .filter((b): b is string => !!b);

    // Prefer vendor-resolved names; if backend already sent friendly names, use those.
    const display =
      friendly.length > 0
        ? friendly
        : raw.map(normalizeControlName).filter(Boolean);

    setLastButton(formatPressedButtons(display) || "");

    const resolved = resolveButtonCommand(display, mappings);
    if (resolved) {
      setCurrentCommand(`${resolved.action} (${resolved.chord})`);
    } else if (display.length > 2) {
      // Explicitly ignore 3+ (including dpad) for Command.
      setCurrentCommand("");
    } else {
      setCurrentCommand("");
    }
  };

  useTauriEvent<{ controller_id: string; buttons: string[] }>(
    EVENTS.CONTROLLER_BUTTONS_CHANGED,
    (payload) => {
      onButtonsChangedRef.current(payload.buttons ?? []);
    },
    [],
    remapDialogOpen,
  );

  async function loadVendorProfileForController(ctrlId: string): Promise<VendorProfile | null> {
    const parts = ctrlId.split(":");
    const vidPid = parts.length >= 2 ? `${parts[0]}:${parts[1].substring(0, 4)}` : ctrlId;
    try {
      return await invoke("load_vendor_profile", { vidPid });
    } catch {
      return null;
    }
  }

  async function handleRerunWizard() {
    const vp = await loadVendorProfileForController(profile.controllerId);
    setExistingVendorProfile(vp);
    setShowWizard(true);
  }

  const selectedController = controllers.find((c) => c.id === profile.controllerId)
    ?? controllers[0];

  if (!remapDialogOpen) return null;

  const effectiveByteMapperControllerId = byteMapperControllerId ?? profile.controllerId;

  return (
    <div className="fixed inset-0 z-[100] flex items-center justify-center overflow-hidden px-2" onClick={() => {
      if (showByteMapper && byteMapperDirty && !window.confirm("Quit without saving")) return;
      closeRemapDialog();
      setShowByteMapper(false);
      setShowWizard(false);
    }}>
      <div className="fixed inset-0 bg-black/50" />

      <div
        className={[
          "relative z-10 bg-surface-primary border border-border shadow-2xl flex flex-col overflow-hidden min-h-0 min-w-0 max-w-full rounded-xl",
          showByteMapper || showWizard ? "w-max max-h-[calc(100vh-1rem)]" : "w-[820px] max-h-[85vh]",
        ].join(" ")}
        ref={panelRef}
        onClick={(e) => e.stopPropagation()}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
      >
        {/* Header */}
        <div className="flex items-center justify-between px-4 py-3 border-b border-border shrink-0">
          <h2 id={titleId} className="text-base font-semibold text-content-primary">
            {showByteMapper ? "Byte Map" : showWizard ? "Setup" : "Remap"}
          </h2>
          <div className="flex items-center gap-2">
            {(showByteMapper || showWizard) && (
              <button
                type="button"
                onClick={() => {
                  if (showByteMapper && byteMapperDirty && !window.confirm("Quit without saving")) return;
                  setShowByteMapper(false);
                  setShowWizard(false);
                  setByteMapperControllerId(null);
                }}
                className="rounded-md px-3 py-1.5 text-xs font-medium bg-surface-secondary text-content-secondary border border-border hover:bg-surface-tertiary hover:text-content-primary transition-colors"
              >
                Back
              </button>
            )}
            <button
              type="button"
              onClick={() => {
                if (showByteMapper && byteMapperDirty && !window.confirm("Quit without saving")) return;
                closeRemapDialog();
              }}
              className="flex items-center justify-center w-8 h-8 rounded-md text-content-secondary hover:bg-surface-tertiary hover:text-content-primary transition-colors"
              ref={closeButtonRef}
              aria-label="Close dialog"
            >
              <CloseIcon />
            </button>
          </div>
        </div>

        {/* Byte Mapper mode */}
        {showByteMapper && (
          <div className="min-h-0 min-w-0 overflow-hidden p-4 flex flex-col">
            <div className="min-h-0 min-w-0 flex flex-col">
              <ControllerByteMapper
                controllerId={effectiveByteMapperControllerId}
                onProfileSaved={handleByteProfileSaved}
                onDirtyChange={setByteMapperDirty}
              />
            </div>
          </div>
        )}

        {/* Wizard mode */}
        {showWizard && (
          <div className="min-h-0 min-w-0 overflow-hidden p-4 flex flex-col">
            <div className="min-h-0 min-w-0 flex flex-col">
              <ControllerSetupWizard
                controllerId={profile.controllerId}
                existingProfile={existingVendorProfile}
                onComplete={async (openByteMapper) => {
                  setShowWizard(false);
                  setExistingVendorProfile(null);
                  // Idle calibration rest values are on the saved vendor profile.
                  const vp = await loadVendorProfileForController(profile.controllerId);
                  setVendorProfile(vp);
                  useControllerStore.getState().applyVendorProfileRests(vp);
                  if (openByteMapper) {
                    setByteMapperDirty(false);
                    setShowByteMapper(true);
                    setByteMapperControllerId(profile.controllerId);
                  } else {
                    markFormEdited();
                    setProfile(defaultProfile());
                  }
                }}
                onBack={() => { setShowWizard(false); setExistingVendorProfile(null); }}
              />
            </div>
          </div>
        )}

        {/* Normal mode: fixed header rows + scrollable content */}
        {!showByteMapper && !showWizard && (
          <>
            {/* Fixed: Controller + Profile + Last Button/Command */}
            <div data-dialog-footer className="shrink-0 border-b border-border px-6 py-3 space-y-2">
              {/* Row 1: Controller */}
              <div className="flex items-center gap-2">
                <label className="text-xs text-content-secondary shrink-0 w-[72px] text-right">Controller</label>
                <select
                  value={profile.controllerId}
                  onChange={(e) => updateProfile({ controllerId: e.target.value })}
                  className="flex-1 bg-surface-secondary border border-border rounded-md px-3 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors"
                >
                  {controllers.length === 0 && (
                    <option value="">No controllers connected</option>
                  )}
                  {controllers.map((c) => (
                    <option key={c.id} value={c.id}>
                      {c.display_name} ({c.controller_type}) {c.button_count > 0 ? `— ${c.button_count} btn` : ""}
                      {c.has_vendor_profile ? "" : " — no HID map"}
                    </option>
                  ))}
                </select>
                <button
                  type="button"
                  onClick={() => {
                    setByteMapperDirty(false);
                    setShowByteMapper(true);
                    setByteMapperControllerId(profile.controllerId);
                  }}
                  className="shrink-0 rounded-md px-3 py-1.5 text-xs font-medium bg-surface-secondary text-content-secondary border border-border hover:bg-surface-tertiary hover:text-content-primary transition-colors"
                >
                  Edit Byte Map
                </button>
                {selectedController?.has_vendor_profile && (
                  <button
                    type="button"
                    onClick={handleRerunWizard}
                    className="shrink-0 rounded-md px-3 py-1.5 text-xs font-medium bg-surface-secondary text-accent border border-border hover:bg-surface-tertiary transition-colors"
                  >
                    Re-run Quick Setup
                  </button>
                )}
              </div>
              {/* Row 2: Profile Name */}
              <div className="flex items-center gap-2">
                <label className="text-xs text-content-secondary shrink-0 w-[72px] text-right">Profile Name</label>
                <input
                  type="text"
                  value={profile.name}
                  onChange={(e) => updateProfile({ name: e.target.value })}
                  placeholder="My Profile"
                  className="flex-1 min-w-0 bg-surface-secondary border border-border rounded-md px-3 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors placeholder:text-content-secondary/50"
                />
                {activeProfileId &&
                  (activeProfileId === profile.name || !profile.name.trim()) && (
                  <span
                    className="inline-flex items-center gap-1 px-2 py-0.5 text-xs font-medium rounded-full bg-green-500/20 text-green-400 border border-green-500/30 shrink-0"
                    title={activeProfileId}
                  >
                    <span className="w-1.5 h-1.5 rounded-full bg-green-400" />
                    Active
                  </span>
                )}
                <button
                  type="button"
                  onClick={handleNew}
                  className="shrink-0 rounded-md px-3 py-1.5 text-xs font-medium bg-surface-secondary text-content-primary border border-border hover:bg-surface-tertiary transition-colors"
                >
                  New
                </button>
                <div className="relative shrink-0">
                  <button
                    type="button"
                    onClick={() => setLoadOpen((open) => !open)}
                    className="rounded-md px-3 py-1.5 text-xs font-medium bg-surface-secondary text-content-primary border border-border hover:bg-surface-tertiary transition-colors"
                  >
                    Load
                  </button>
                  {loadOpen && (
                    <div className="absolute top-full right-0 mt-1 w-52 bg-surface-primary border border-border rounded-lg shadow-xl max-h-48 overflow-y-auto z-20 scrollbar-thin">
                      {profiles.length === 0 ? (
                        <div className="px-3 py-2 text-sm text-content-secondary/60">
                          No saved profiles found
                        </div>
                      ) : (
                        profiles.map((p) => (
                          <button
                            key={p}
                            type="button"
                            onClick={() => handleLoad(p)}
                            className="w-full text-left px-3 py-2 text-sm text-content-primary hover:bg-surface-tertiary transition-colors"
                          >
                            {p}
                          </button>
                        ))
                      )}
                    </div>
                  )}
                </div>
                <button
                  type="button"
                  onClick={handleSave}
                  className="shrink-0 rounded-md px-3 py-1.5 text-xs font-medium bg-accent text-white hover:brightness-110 active:brightness-90 transition-all"
                >
                  {saveMsg ?? "Save"}
                </button>
                <button
                  type="button"
                  onClick={() => invoke("open_profiles_folder")}
                  className="shrink-0 rounded-md p-1.5 text-content-secondary border border-border hover:bg-surface-tertiary hover:text-content-primary transition-colors"
                  title="Open profiles folder"
                >
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5" className="h-4 w-4">
                    <path d="M22 19a2 2 0 01-2 2H4a2 2 0 01-2-2V5a2 2 0 012-2h5l2 3h9a2 2 0 012 2z" />
                  </svg>
                </button>
              </div>
              {/* Row 3: Last Button + Command */}
              <div className="flex items-center gap-6 text-xs">
                <div className="flex items-center gap-2">
                  <span className="text-content-secondary font-medium">Last Button:</span>
                  <span className="font-mono text-accent font-semibold min-w-[60px]">{lastButton || "—"}</span>
                </div>
                <div className="flex items-center gap-2">
                  <span className="text-content-secondary font-medium">Command:</span>
                  <span className="font-mono text-accent font-semibold min-w-[80px]">{currentCommand || "—"}</span>
                </div>
                {(error || saveMsg) && (
                  <span className={`text-xs ${error ? "text-red-400" : "text-green-400"}`}>
                    {error ?? saveMsg}
                  </span>
                )}
              </div>
            </div>

            {/* Scrollable content */}
            <div data-dialog-body className="min-h-0 overflow-y-auto px-4 py-3 space-y-4 scrollbar-thin">

              {/* Gate screen for controllers without vendor profile */}
              {selectedController && !selectedController.has_vendor_profile && (
                <div className="p-5 bg-surface-secondary rounded-lg border border-border text-center space-y-3">
                  <p className="text-sm font-semibold text-content-primary">
                    No vendor profile
                  </p>
                  <div className="flex justify-center gap-3">
                    <button
                      type="button"
                      onClick={() => setShowWizard(true)}
                      className="rounded-md px-5 py-2 text-sm font-medium bg-accent text-white hover:brightness-110 active:brightness-90 transition-all"
                    >
                      Quick Setup
                    </button>
                    <button
                      type="button"
                      onClick={() => {
                        setByteMapperDirty(false);
                        setShowByteMapper(true);
                        setByteMapperControllerId(profile.controllerId);
                      }}
                      className="rounded-md px-5 py-2 text-sm font-medium bg-surface-secondary text-content-primary border border-border hover:bg-surface-tertiary transition-colors"
                    >
                      Byte Map
                    </button>
                  </div>
                </div>
              )}

              {/* Capabilities: vendor profile when present; else HID auto-detect (full list, sorted) */}
              {selectedController && (vendorProfile || selectedController.axes.length > 0) && (
                <CollapsibleSection label="Capabilities" defaultOpen={false}>
                  <div className="text-xs text-content-secondary space-y-2 p-3 bg-surface-secondary rounded-lg border border-border overflow-x-auto">
                    {vendorProfile ? (
                      <CapabilitiesTable
                        sourceLabel={`Source: vendor profile (${vendorProfile.name})`}
                        headers={["Name", "Type", "Offset", "Logical", "Bits", "Bit idx"]}
                        rows={buildVendorCapabilityRows(vendorProfile)}
                      />
                    ) : (
                      <CapabilitiesTable
                        sourceLabel="Source: HID auto-detect (no vendor profile)"
                        headers={["Name", "Type", "Usage", "Logical", "Bits", "Coll", "RID"]}
                        rows={buildHidCapabilityRows(selectedController)}
                      />
                    )}
                  </div>
                </CollapsibleSection>
              )}

              {/* Button Mappings — compact editable table; Button 1 / Button 2 combos */}
              <CollapsibleSection label="Button Mappings" defaultOpen={false}>
                <p className="text-[11px] text-content-secondary/70 mb-2">
                  Assign actions to buttons. Map physical keys to{" "}
                  <span className="text-content-secondary">Combination Button 1/2</span> first,
                  then use them as Button 1 with another key as Button 2 (shown as{" "}
                  <span className="font-mono text-accent">L1 + X</span>).
                </p>
                <div className="overflow-x-auto border border-border-subtle rounded-lg">
                  <table className="w-full text-xs border-collapse">
                    <thead>
                      <tr className="bg-surface-secondary/50 text-content-secondary uppercase tracking-wider">
                        <th className="text-left font-medium px-2 py-1.5 w-[34%]">Action</th>
                        <th className="text-left font-medium px-2 py-1.5 w-[22%]">Button 1</th>
                        <th className="w-5 px-0 py-1.5 text-center text-content-secondary/20 font-normal">+</th>
                        <th className="text-left font-medium px-2 py-1.5 w-[22%]">Button 2</th>
                        <th className="text-center font-medium px-1 py-1.5 w-[70px]">Record</th>
                        <th className="w-7 px-0 py-1.5" />
                      </tr>
                    </thead>
                    <tbody className="divide-y divide-border-subtle">
                      {/* Combination modifier rows (Button 1 only) */}
                      {mappings
                        .map((m, index) => ({ m, index }))
                        .filter(({ m }) =>
                          COMBO_ACTIONS.includes(m.action as (typeof COMBO_ACTIONS)[number]),
                        )
                        .map(({ m: mapping, index }) => (
                          <tr
                            key={mapping.action}
                            className="bg-surface-secondary/30 hover:bg-surface-secondary/50"
                          >
                            <td className="px-2 py-1 text-content-primary font-medium whitespace-nowrap">
                              {mapping.action}
                            </td>
                            <td className="px-1 py-1" colSpan={3}>
                              <select
                                value={mapping.primary_button}
                                onChange={(e) =>
                                  updateMapping(index, "primary_button", e.target.value)
                                }
                                className="w-full max-w-[200px] bg-surface-secondary border border-border rounded px-1.5 py-0.5 text-xs text-content-primary outline-none focus:border-accent"
                                title="Physical button used as a combo modifier"
                              >
                                <option value="">—</option>
                                {buttonOptions.map((btn) => (
                                  <option key={btn} value={btn}>
                                    {btn}
                                  </option>
                                ))}
                              </select>
                            </td>
                            <td className="px-1 py-1" />
                            <td className="px-0 py-1" />
                          </tr>
                        ))}

                      {/* Action rows */}
                      {mappings
                        .map((m, index) => ({ m, index }))
                        .filter(
                          ({ m }) =>
                            !COMBO_ACTIONS.includes(m.action as (typeof COMBO_ACTIONS)[number]),
                        )
                        .map(({ m: mapping, index }) => {
                          const button2Enabled = isComboModifierButton(mapping.primary_button);
                          const recordingThis = recordMode && recordHighlight === index;
                          const button2Options = buttonOptions.filter(
                            (b) => b !== mapping.primary_button,
                          );
                          return (
                            <tr
                              key={`${mapping.action}-${index}`}
                              className={
                                recordingThis
                                  ? "bg-accent/10"
                                  : "hover:bg-surface-secondary/40"
                              }
                            >
                              <td className="px-1 py-0.5">
                                <select
                                  value={mapping.action}
                                  onChange={(e) => updateMapping(index, "action", e.target.value)}
                                  className="w-full bg-transparent border border-transparent hover:border-border focus:border-accent rounded px-1 py-0.5 text-xs text-content-primary outline-none"
                                >
                                  {DEFAULT_ACTIONS.map((action) => (
                                    <option key={action} value={action}>
                                      {action}
                                    </option>
                                  ))}
                                </select>
                              </td>
                              <td className="px-1 py-0.5">
                                <select
                                  value={mapping.primary_button}
                                  onChange={(e) =>
                                    updateMapping(index, "primary_button", e.target.value)
                                  }
                                  className="w-full bg-surface-secondary border border-transparent hover:border-border rounded px-1 py-0.5 text-xs text-content-primary outline-none focus:border-accent"
                                >
                                  <option value="">—</option>
                                  {buttonOptions.map((btn) => (
                                    <option key={btn} value={btn}>
                                      {btn}
                                    </option>
                                  ))}
                                </select>
                              </td>
                              <td
                                className={[
                                  "px-0 py-0.5 text-center font-semibold select-none",
                                  button2Enabled
                                    ? "text-content-secondary/35"
                                    : "text-transparent",
                                ].join(" ")}
                                aria-hidden={!button2Enabled}
                              >
                                +
                              </td>
                              <td className="px-1 py-0.5">
                                <select
                                  value={mapping.secondary_button ?? ""}
                                  onChange={(e) =>
                                    updateMapping(
                                      index,
                                      "secondary_button",
                                      e.target.value || null,
                                    )
                                  }
                                  disabled={!button2Enabled}
                                  className={[
                                    "w-full rounded px-1 py-0.5 text-xs outline-none",
                                    button2Enabled
                                      ? "bg-surface-secondary border border-transparent hover:border-border text-content-primary focus:border-accent"
                                      : "bg-transparent border-0 text-transparent cursor-not-allowed appearance-none shadow-none",
                                  ].join(" ")}
                                  title={
                                    button2Enabled
                                      ? "Second button in the combination"
                                      : "Set Button 1 to Combination Button 1 or 2 first"
                                  }
                                >
                                  <option value="">—</option>
                                  {button2Enabled &&
                                    button2Options.map((btn) => (
                                      <option key={btn} value={btn}>
                                        {btn}
                                      </option>
                                    ))}
                                </select>
                              </td>
                              <td className="px-1 py-0.5 text-center">
                                <button
                                  type="button"
                                  onClick={() => {
                                    if (recordingThis) {
                                      setRecordMode(false);
                                      setRecordHighlight(null);
                                      setRecordCombo(null);
                                    } else {
                                      setRecordMode(true);
                                      setRecordHighlight(index);
                                      setRecordCombo(null);
                                    }
                                  }}
                                  className={[
                                    "w-full min-w-[64px] rounded px-1 py-0.5 text-[11px] font-medium transition-colors",
                                    recordingThis
                                      ? "bg-accent text-white animate-pulse"
                                      : "bg-surface-secondary text-content-secondary border border-border hover:bg-surface-tertiary",
                                  ].join(" ")}
                                  title={
                                    recordingThis
                                      ? recordCombo
                                        ? `Waiting for Button 2 after ${recordCombo}`
                                        : "Press a button (combo mods need a second press)"
                                      : "Record from controller"
                                  }
                                >
                                  {recordingThis
                                    ? recordCombo
                                      ? `${recordCombo}+…`
                                      : "…"
                                    : "Record"}
                                </button>
                              </td>
                              <td className="px-0 py-0.5 text-center">
                                <button
                                  type="button"
                                  onClick={() => removeMapping(index)}
                                  className="w-5 h-5 inline-flex items-center justify-center rounded text-content-secondary/50 hover:bg-red-500/20 hover:text-red-400"
                                  title="Remove"
                                >
                                  ×
                                </button>
                              </td>
                            </tr>
                          );
                        })}
                    </tbody>
                  </table>
                </div>
                {recordMode && (
                  <p className="text-[11px] text-accent mt-1.5">
                    {recordCombo
                      ? `Listening: ${recordCombo} + (press second button, e.g. X / Circle / R1)…`
                      : "Listening… Combo modifiers wait for a second button; other buttons assign Button 1 alone."}
                  </p>
                )}
                <button
                  type="button"
                  onClick={addMapping}
                  className="text-accent text-xs hover:underline mt-2"
                >
                  + Add Mapping
                </button>
              </CollapsibleSection>

              {/* Pan/Tilt Configuration */}
              <LiveAxisContent
                profile={profile}
                axisOptions={axisOptions}
                updateProfile={updateProfile}
                vendorProfile={vendorProfile}
                section="panTilt"
              />

              {/* Zoom Configuration */}
              <LiveAxisContent
                profile={profile}
                axisOptions={axisOptions}
                updateProfile={updateProfile}
                vendorProfile={vendorProfile}
                section="zoom"
              />

              {/* Joystick Preview */}
              <JoystickPreviewGroup profile={profile} vendorProfile={vendorProfile} />
            </div>
          </>
        )}
      </div>
    </div>
  );
}

/** Sort order: axis → dpad → button → other, then by name. */
function capabilityTypeRank(typeStr: string): number {
  const t = typeStr.toLowerCase();
  if (t.startsWith("axis")) return 0;
  if (t.startsWith("dpad")) return 1;
  if (t.startsWith("button")) return 2;
  return 3;
}

function sortCapabilityRows(rows: string[][], typeCol: number, nameCol = 0): string[][] {
  return [...rows].sort((a, b) => {
    const tr = capabilityTypeRank(a[typeCol] ?? "") - capabilityTypeRank(b[typeCol] ?? "");
    if (tr !== 0) return tr;
    return (a[nameCol] ?? "").localeCompare(b[nameCol] ?? "", undefined, { sensitivity: "base" });
  });
}

function buildVendorCapabilityRows(vp: VendorProfile): string[][] {
  const rows: string[][] = [
    ...Object.entries(vp.axes).map(([name, def]) => [
      normalizeControlName(name),
      def.mapping_type,
      String(def.offset),
      `[${def.logical_min},${def.logical_max}]`,
      def.bit_size != null ? String(def.bit_size) : "—",
      def.bit_index != null ? String(def.bit_index) : "—",
    ]),
    ...Object.entries(vp.dpads ?? {}).map(([name, def]) => [
      normalizeControlName(name),
      `dpad (${def.encoding ?? "hat"})`,
      String(def.offset),
      `[${def.logical_min},${def.logical_max}]`,
      "—",
      String(def.bit_index),
    ]),
  ];
  return sortCapabilityRows(rows, 1, 0);
}

function buildHidCapabilityRows(controller: ControllerInfo): string[][] {
  const rows: string[][] = selectedControllerAxesAsRows(controller);
  return sortCapabilityRows(rows, 1, 0);
}

function selectedControllerAxesAsRows(controller: ControllerInfo): string[][] {
  const rows = controller.axes.map((ax) => {
    const typeHint =
      ax.hat_direction != null
        ? "dpad"
        : ax.name.includes("button") || ax.bit_size === 1
          ? "button"
          : "axis";
    return [
      normalizeControlName(ax.name),
      typeHint,
      `0x${ax.usage_page.toString(16).padStart(4, "0")}:0x${ax.usage.toString(16).padStart(4, "0")}`,
      `[${ax.logical_min},${ax.logical_max}]`,
      String(ax.bit_size),
      String(ax.link_collection),
      String(ax.report_id),
    ];
  });
  if (controller.button_count > 0) {
    rows.push([
      "Buttons",
      "button",
      "0x0009:—",
      `${controller.button_count} detected`,
      "",
      "",
      "",
    ]);
  }
  return rows;
}

/** Full capabilities table — no paging; sorted by type then name. */
function CapabilitiesTable({
  sourceLabel,
  headers,
  rows,
}: {
  sourceLabel: string;
  headers: string[];
  rows: string[][];
}) {
  return (
    <>
      <p className="text-[11px] text-content-secondary/60 mb-1">
        {sourceLabel}
        <span className="ml-2 text-content-secondary/40">({rows.length} rows)</span>
      </p>
      <table className="w-full text-xs">
        <thead>
          <tr className="text-content-secondary/50 uppercase tracking-wider">
            {headers.map((h) => (
              <th key={h} className="text-left pr-3 py-1 font-medium">
                {h}
              </th>
            ))}
          </tr>
        </thead>
        <tbody className="divide-y divide-border-subtle">
          {rows.map((cells, i) => (
            <tr key={`${i}-${cells[0]}-${cells[1]}`} className="hover:bg-surface-tertiary/30">
              {cells.map((cell, j) => (
                <td
                  key={j}
                  className={`pr-3 py-1.5 font-mono ${j === 0 ? "text-accent" : ""}`}
                >
                  {cell}
                </td>
              ))}
            </tr>
          ))}
          {rows.length === 0 && (
            <tr>
              <td colSpan={headers.length} className="py-2 text-content-secondary/50">
                No capabilities
              </td>
            </tr>
          )}
        </tbody>
      </table>
    </>
  );
}

function CollapsibleSection({ label, children, defaultOpen = true }: {
  label: string;
  children: React.ReactNode;
  defaultOpen?: boolean;
}) {
  const [open, setOpen] = useState(defaultOpen);
  return (
    <div>
      <button
        type="button"
        onClick={() => setOpen(!open)}
        className="flex items-center gap-2 w-full text-left mb-3 group"
      >
        <svg
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth="2"
          className={`w-3.5 h-3.5 text-content-secondary transition-transform ${open ? "rotate-90" : ""}`}
        >
          <path d="M9 5l7 7-7 7" />
        </svg>
        <h3 className="text-sm font-semibold text-content-primary group-hover:text-accent transition-colors">
          {label}
        </h3>
      </button>
      {open && children}
    </div>
  );
}

function AxisRow({
  label,
  axis,
  invert,
  deadZone,
  onAxisChange,
  onInvertChange,
  onDeadZoneChange,
  disabled,
  liveValue,
  axisOptions,
  hideInvert,
  hideDeadZone,
}: {
  label: string;
  axis: string;
  invert: boolean;
  deadZone: number;
  onAxisChange: (v: string) => void;
  onInvertChange: (v: boolean) => void;
  onDeadZoneChange: (v: number) => void;
  disabled?: boolean;
  liveValue?: number;
  axisOptions?: string[];
  hideInvert?: boolean;
  hideDeadZone?: boolean;
}) {
  const d = disabled ?? true;
  const options = axisOptions ?? [];
  return (
    <div className="flex items-center gap-3">
      <span className="w-12 text-sm text-content-primary font-medium shrink-0">{label}</span>
      <select
        value={axis === "" || options.includes(axis) ? axis : (options[0] ?? axis)}
        onChange={(e) => onAxisChange(e.target.value)}
        disabled={d}
        aria-label={`${label} axis`}
        className="flex-1 bg-surface-secondary border border-border rounded-md px-2.5 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors disabled:opacity-60 disabled:cursor-not-allowed"
      >
        <option value="">—</option>
        {options.map((o) => (
          <option key={o} value={o}>
            {o}
          </option>
        ))}
      </select>
      {liveValue !== undefined && (
        <AxisValueIndicator value={liveValue} label={label} />
      )}
      {!hideInvert && (
        <label className="flex items-center gap-1.5 text-xs text-content-secondary shrink-0 cursor-pointer">
          <input
            type="checkbox"
            checked={invert}
            onChange={(e) => onInvertChange(e.target.checked)}
            disabled={d}
            className="accent-accent disabled:opacity-60 disabled:cursor-not-allowed"
          />
          Invert
        </label>
      )}
      {!hideDeadZone && (
        <div className="flex items-center gap-2 shrink-0">
          <span className="text-xs text-content-secondary">DZ</span>
          <input
            type="range"
            min={0}
            max={0.5}
            step={0.01}
            value={deadZone}
            onChange={(e) => onDeadZoneChange(parseFloat(e.target.value))}
            disabled={d}
            className="w-20 h-1.5 rounded-full appearance-none bg-border accent-accent disabled:opacity-60 disabled:cursor-not-allowed"
          />
          <span className="text-xs font-mono text-content-secondary w-8 text-right tabular-nums">
            {deadZone.toFixed(2)}
          </span>
        </div>
      )}
    </div>
  );
}

function CurveRow({
  label,
  curveType,
  onCurveChange,
  bezierValue,
  onBezierChange,
}: {
  label: string;
  curveType: CurveType;
  onCurveChange: (v: CurveType) => void;
  bezierValue: BezierParams;
  onBezierChange: (v: BezierParams) => void;
}) {
  return (
    <div className="space-y-2">
      <div className="flex items-center gap-3">
        <span className="w-12 text-sm text-content-primary font-medium shrink-0">{label}</span>
        <select
          value={curveType}
          onChange={(e) => onCurveChange(e.target.value as CurveType)}
          className="w-32 bg-surface-secondary border border-border rounded-md px-2.5 py-1.5 text-sm text-content-primary outline-none focus:border-accent transition-colors"
        >
          {CURVE_OPTIONS.map((o) => (
            <option key={o.value} value={o.value}>
              {o.label}
            </option>
          ))}
        </select>
      </div>

      {curveType === "Bezier" && (
        <div className="ml-12">
          <BezierCurveEditor
            value={bezierValue}
            onChange={onBezierChange}
            curveType={curveType}
            size={200}
            axisLabel={label}
          />
        </div>
      )}
    </div>
  );
}

/**
 * Sub-component that subscribes to 20Hz axisValues without
 * triggering re-renders of the parent dialog or ControllerByteMapper.
 * Renders either Pan/Tilt or Zoom configuration section.
 */
function LiveAxisContent({
  profile,
  axisOptions,
  updateProfile,
  vendorProfile,
  section,
}: {
  profile: DialogProfile;
  axisOptions: string[];
  updateProfile: (changes: Partial<DialogProfile>) => void;
  vendorProfile: VendorProfile | null;
  section: "panTilt" | "zoom";
}) {
  const axisValues = useControllerStore((s) => s.axisValues);

  if (section === "panTilt") {
    return (
      <CollapsibleSection label="Pan/Tilt Configuration" defaultOpen={false}>
        <div className="space-y-3">
          <AxisRow
            label="Pan"
            axis={profile.panAxis}
            invert={profile.invertPan}
            deadZone={profile.panDeadZone}
            onAxisChange={(v) => updateProfile({ panAxis: v })}
            onInvertChange={(v) => updateProfile({ invertPan: v })}
            onDeadZoneChange={(v) => updateProfile({ panDeadZone: v })}
            disabled={false}
            liveValue={applyAxisConfig(
              getAxisLiveValue(axisValues, profile.panAxis),
              profile.invertPan,
              profile.panDeadZone,
            )}
            axisOptions={axisOptions}
          />
          <AxisRow
            label="Tilt"
            axis={profile.tiltAxis}
            invert={profile.invertTilt}
            deadZone={profile.tiltDeadZone}
            onAxisChange={(v) => updateProfile({ tiltAxis: v })}
            onInvertChange={(v) => updateProfile({ invertTilt: v })}
            onDeadZoneChange={(v) => updateProfile({ tiltDeadZone: v })}
            disabled={false}
            liveValue={applyAxisConfig(
              tiltPreviewSource(axisValues, profile.tiltAxis, vendorProfile),
              profile.invertTilt,
              profile.tiltDeadZone,
            )}
            axisOptions={axisOptions}
          />
          <AxisRow
            label="Pan/Tilt Speed"
            axis={profile.panTiltSpeedAxis}
            invert={false}
            deadZone={profile.panTiltSpeedDeadZone}
            onAxisChange={(v) => updateProfile({ panTiltSpeedAxis: v })}
            onInvertChange={() => {}}
            onDeadZoneChange={(v) => updateProfile({ panTiltSpeedDeadZone: v })}
            disabled={false}
            liveValue={getAxisLiveValue(axisValues, profile.panTiltSpeedAxis)}
            axisOptions={axisOptions}
            hideInvert
          />
          <div className="border-t border-border/50 pt-3 mt-3">
            <CurveRow
              label="Pan/Tilt Speed"
              curveType={profile.panTiltSpeedCurve}
              onCurveChange={(v) => updateProfile({ panTiltSpeedCurve: v })}
              bezierValue={profile.panTiltSpeedBezier}
              onBezierChange={(v) => updateProfile({ panTiltSpeedBezier: v })}
            />
          </div>
          <div className="border-t border-border/50 pt-3 mt-3">
            <CurveRow
              label="Pan"
              curveType={profile.panCurve}
              onCurveChange={(v) => updateProfile({ panCurve: v })}
              bezierValue={profile.panBezier}
              onBezierChange={(v) => updateProfile({ panBezier: v })}
            />
            <CurveRow
              label="Tilt"
              curveType={profile.tiltCurve}
              onCurveChange={(v) => updateProfile({ tiltCurve: v })}
              bezierValue={profile.tiltBezier}
              onBezierChange={(v) => updateProfile({ tiltBezier: v })}
            />
          </div>
        </div>
      </CollapsibleSection>
    );
  }

  return (
    <CollapsibleSection label="Zoom Configuration" defaultOpen={false}>
      <div className="space-y-3">
        <AxisRow
          label="Zoom"
          axis={profile.zoomAxis}
          invert={profile.invertZoom}
          deadZone={profile.zoomDeadZone}
          onAxisChange={(v) => updateProfile({ zoomAxis: v })}
          onInvertChange={(v) => updateProfile({ invertZoom: v })}
          onDeadZoneChange={(v) => updateProfile({ zoomDeadZone: v })}
          disabled={false}
          liveValue={applyAxisConfig(
            getAxisLiveValue(axisValues, profile.zoomAxis),
            profile.invertZoom,
            profile.zoomDeadZone,
          )}
          axisOptions={axisOptions}
        />
        <AxisRow
          label="Zoom Speed"
          axis={profile.zoomSpeedAxis}
          invert={false}
          deadZone={profile.zoomSpeedDeadZone}
          onAxisChange={(v) => updateProfile({ zoomSpeedAxis: v })}
          onInvertChange={() => {}}
          onDeadZoneChange={(v) => updateProfile({ zoomSpeedDeadZone: v })}
          disabled={false}
          liveValue={getAxisLiveValue(axisValues, profile.zoomSpeedAxis)}
          axisOptions={axisOptions}
          hideInvert
        />
        <div className="border-t border-border/50 pt-3 mt-3">
          <CurveRow
            label="Zoom Speed"
            curveType={profile.zoomSpeedCurve}
            onCurveChange={(v) => updateProfile({ zoomSpeedCurve: v })}
            bezierValue={profile.zoomSpeedBezier}
            onBezierChange={(v) => updateProfile({ zoomSpeedBezier: v })}
          />
        </div>
        <div className="border-t border-border/50 pt-3 mt-3">
          <CurveRow
            label="Zoom"
            curveType={profile.zoomCurve}
            onCurveChange={(v) => updateProfile({ zoomCurve: v })}
            bezierValue={profile.zoomBezier}
            onBezierChange={(v) => updateProfile({ zoomBezier: v })}
          />
        </div>
      </div>
    </CollapsibleSection>
  );
}

/**
 * Single live preview matching Main Cameras: pan/tilt stick, zoom thumb,
 * pan-tilt speed bar (bowl), zoom speed bar (side track).
 */
function JoystickPreviewGroup({
  profile,
  vendorProfile,
}: {
  profile: DialogProfile;
  vendorProfile: VendorProfile | null;
}) {
  const axisValues = useControllerStore((s) => s.axisValues);
  const pan = applyAxisConfig(
    getAxisLiveValue(axisValues, profile.panAxis),
    profile.invertPan,
    profile.panDeadZone,
  );
  const tilt = applyAxisConfig(
    tiltPreviewSource(axisValues, profile.tiltAxis, vendorProfile),
    profile.invertTilt,
    profile.tiltDeadZone,
  );
  const zoom = applyAxisConfig(
    getAxisLiveValue(axisValues, profile.zoomAxis),
    profile.invertZoom,
    profile.zoomDeadZone,
  );
  // Effective multiplier from distance-from-rest (vendor rest or name heuristic).
  const panTiltSpeed = effectiveSpeedMultiplierForAxis(
    getAxisLiveValue(axisValues, profile.panTiltSpeedAxis),
    profile.panTiltSpeedDeadZone,
    profile.panTiltSpeedAxis || "lt",
    vendorRestForAxis(vendorProfile?.axes, profile.panTiltSpeedAxis),
    DEFAULTS.DEFAULT_SPEED_MULTIPLIER,
  );
  const zoomSpeed = effectiveSpeedMultiplierForAxis(
    getAxisLiveValue(axisValues, profile.zoomSpeedAxis),
    profile.zoomSpeedDeadZone,
    profile.zoomSpeedAxis || "rt",
    vendorRestForAxis(vendorProfile?.axes, profile.zoomSpeedAxis),
    DEFAULTS.DEFAULT_SPEED_MULTIPLIER,
  );

  return (
    <div className="flex flex-col items-center gap-2 pt-2 pb-1">
      <p className="text-xs text-content-secondary font-medium">Live Joystick Preview</p>
      <JoystickPreview
        pan={pan}
        tilt={tilt}
        zoom={zoom}
        panTiltSpeed={panTiltSpeed}
        zoomSpeed={zoomSpeed}
        onMove={() => {}}
        onRelease={() => {}}
        showZoom
        hideSpeedSlider
        size={160}
        disabled
      />
      <p className="text-[10px] font-mono text-content-secondary/60 text-center">
        P {fmtAxis(pan)} · T {fmtAxis(tilt)} · Z {fmtAxis(zoom)}
        {" · "}
        PT spd {panTiltSpeed.toFixed(2)} · Z spd {zoomSpeed.toFixed(2)}
      </p>
    </div>
  );
}

function fmtAxis(v: number): string {
  return `${v >= 0 ? "+" : ""}${v.toFixed(2)}`;
}

function CloseIcon() {
  return (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5" className="h-5 w-5">
      <path d="M7 7l10 10M17 7l-10 10" />
    </svg>
  );
}
