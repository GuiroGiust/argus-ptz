# Implementation Plan — Task B-021-1

## Goal

One click on a discovered device yields a saveable `CameraSource` with correct video **or** control fields.

## Current bug

```ts
// camera-config-dialog.tsx — wrong for webcams
newCam.control.protocol = device.protocol; // Uvc → control form
// video.protocol / uvc.device_index never set from discovery
```

Discovery UVC payload (Rust):

```rust
DiscoveredDevice {
  protocol: CameraProtocol::Uvc,
  address: index.to_string(), // e.g. "0"
  ...
}
```

## Target `applyDiscoveredDevice`

```ts
function applyDiscoveredDevice(deviceId: string) {
  const device = discoveryDevices.find((d) => d.id === deviceId);
  if (!device) return;

  const newCam = emptyCameraSource();
  newCam.source_name = device.name;
  newCam.video.source_name = device.name;

  switch (device.protocol) {
    case "Uvc": {
      newCam.video.protocol = "Uvc";
      const idx = Number.parseInt(device.address, 10);
      newCam.uvc.device_index = Number.isFinite(idx) ? idx : 0;
      // control left at emptyCameraSource defaults (ViscaUdp)
      break;
    }
    case "ViscaSerial": {
      newCam.control.protocol = "ViscaSerial";
      newCam.control.serial_port = device.address;
      newCam.control.ip_address = "";
      break;
    }
    case "ViscaUdp":
    case "ObsbotOsc": {
      newCam.control.protocol = device.protocol;
      newCam.control.ip_address = device.address;
      if (device.port != null) newCam.control.port = device.port;
      break;
    }
    default:
      // Unknown: name only
      break;
  }

  setEditSource(newCam);
  setIsNew(true);
  setSelectedId(null);
}
```

## Video form SSOT

```ts
const PROTOCOL_OPTIONS = [
  { value: "Uvc", label: "UVC", disabled: false },
  { value: "Ndi", label: "NDI (Coming Soon)", disabled: true },
  { value: "Rtmp", label: "RTMP (Coming Soon)", disabled: true },
];
```

Ensure `<select value={value.protocol}>` always matches an option (normalize legacy `"UVC"` on load if needed).

## Optional UX

- Highlight which column was filled (toast: “Applied webcam index 0”).
- If user had an existing edit and selects discovery, confirm overwrite — not required for bug fix.

## Verification

1. Scan → Webcam row → form: Video protocol UVC, device index matches address.  
2. Save → Cameras tab shows feed cell (after B-022 if still blank).  
3. Scan → VISCA UDP → control IP/port set; video still Uvc.  
4. `tsc --noEmit`
