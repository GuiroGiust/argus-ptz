import type { VendorProfile } from "./constants";

/** Mirrors Rust input_service::is_stick_y_axis: LEFT_Y / RIGHT_Y, case-insensitive, spaces as "_". */
export function isStickYAxis(name: string): boolean {
  const n = name.trim().replace(/ /g, "_").toUpperCase();
  return n === "LEFT_Y" || n === "RIGHT_Y";
}

/** Mirrors Rust VendorMappings::axis_inverted: Byte Map `inverted` of the axis `name`
 *  (case-insensitive, spaces as "_"), ignoring entries with mapping_type "dpad"; false when absent or vp null. */
export function vendorAxisInverted(vp: VendorProfile | null | undefined, name: string): boolean {
  if (!vp) return false;
  const want = name.trim().replace(/ /g, "_").toUpperCase();
  for (const [axisName, def] of Object.entries(vp.axes)) {
    if (def.mapping_type === "dpad") continue;
    if (axisName.trim().replace(/ /g, "_").toUpperCase() === want) {
      return def.inverted === true;
    }
  }
  return false;
}

/** Mirrors Rust input_service::tilt_from_source. For a stick-Y axis: undo vendor invert, then negate
 *  the HID value (HID stick up = -1 -> contract up = +1). Any other axis passes through. */
export function contractTiltFromAxis(axisName: string, raw: number, vendorInverted: boolean): number {
  if (!isStickYAxis(axisName)) return raw;
  const hid = vendorInverted ? -raw : raw;
  return hid === 0 ? 0 : -hid;
}
