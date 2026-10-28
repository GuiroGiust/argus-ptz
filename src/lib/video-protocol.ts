/**
 * SSOT for video protocol strings (US-004-4.1).
 * Canonical values match Rust `normalize_video_protocol` / control-style PascalCase.
 */

export type CanonicalVideoProtocol = "Uvc" | "Ndi" | "Rtmp" | "None" | "Unknown";

/** Normalize any casing/alias to canonical form. */
export function normalizeVideoProtocol(protocol: string | null | undefined): string {
  const p = (protocol ?? "").trim();
  if (!p) return "Uvc";
  switch (p.toLowerCase()) {
    case "uvc":
    case "usb":
    case "webcam":
      return "Uvc";
    case "ndi":
      return "Ndi";
    case "rtmp":
      return "Rtmp";
    case "none":
      return "None";
    default:
      // Preserve unknown custom tokens but trim
      return p;
  }
}

export function isUvcProtocol(protocol: string | null | undefined): boolean {
  return normalizeVideoProtocol(protocol) === "Uvc";
}

export function isNdiProtocol(protocol: string | null | undefined): boolean {
  return normalizeVideoProtocol(protocol) === "Ndi";
}
