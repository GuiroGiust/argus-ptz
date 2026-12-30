// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { useState } from "react";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";

import type { ControlConnectionSettings } from "../../lib/constants";
import { ControlConnectionForm } from "./control-connection-form";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

const PORT_ERROR = "Port must be 1-65535";

function settings(
  overrides: Partial<ControlConnectionSettings> = {},
): ControlConnectionSettings {
  return {
    protocol: "ViscaUdp",
    ip_address: "192.168.1.50",
    port: 1259,
    serial_port: "",
    default_pan_tilt_speed: 0.3,
    default_zoom_speed: 0.5,
    ...overrides,
  };
}

function portField(): HTMLInputElement {
  const input = screen.getByRole("spinbutton", { name: "Port" });
  if (!(input instanceof HTMLInputElement)) {
    throw new Error("Port is not an input");
  }
  return input;
}

function ProtocolHarness({
  initial,
  onChange,
}: {
  initial: ControlConnectionSettings;
  onChange: (value: ControlConnectionSettings) => void;
}) {
  const [value, setValue] = useState(initial);
  return (
    <ControlConnectionForm
      value={value}
      onChange={(next) => {
        onChange(next);
        setValue(next);
      }}
    />
  );
}

afterEach(() => {
  cleanup();
});

describe("ControlConnectionForm port", () => {
  it("port 70000 shows an inline error and does not call onChange", () => {
    const onChange = vi.fn();
    render(<ControlConnectionForm value={settings()} onChange={onChange} />);

    fireEvent.change(portField(), { target: { value: "70000" } });

    expect(screen.getByText(PORT_ERROR)).toBeTruthy();
    expect(onChange).not.toHaveBeenCalled();
    expect(portField().value).toBe("70000");
  });

  it("port -5 is rejected", () => {
    const onChange = vi.fn();
    render(<ControlConnectionForm value={settings()} onChange={onChange} />);

    fireEvent.change(portField(), { target: { value: "-5" } });

    expect(screen.getByText(PORT_ERROR)).toBeTruthy();
    expect(onChange).not.toHaveBeenCalled();
    expect(portField().value).toBe("-5");
  });

  it("empty port sends 0", () => {
    const onChange = vi.fn();
    const initial = settings({ port: 52381 });
    render(<ControlConnectionForm value={initial} onChange={onChange} />);

    fireEvent.change(portField(), { target: { value: "" } });

    expect(onChange).toHaveBeenCalledTimes(1);
    expect(onChange).toHaveBeenCalledWith({ ...initial, port: 0 });
    expect(portField().value).toBe("");
    expect(screen.queryByText(PORT_ERROR)).toBeNull();
  });

  it("port 52381 sends 52381", () => {
    const onChange = vi.fn();
    const initial = settings({ port: 1259 });
    render(<ControlConnectionForm value={initial} onChange={onChange} />);

    fireEvent.change(portField(), { target: { value: "52381" } });

    expect(onChange).toHaveBeenCalledTimes(1);
    expect(onChange).toHaveBeenCalledWith({ ...initial, port: 52381 });
    expect(portField().value).toBe("52381");
    expect(screen.queryByText(PORT_ERROR)).toBeNull();
  });

  it("switching protocol keeps the placeholder default", () => {
    const onChange = vi.fn();
    const initial = settings({ protocol: "ViscaUdp", port: 0 });
    render(<ProtocolHarness initial={initial} onChange={onChange} />);

    expect(portField().value).toBe("");
    expect(portField().getAttribute("placeholder")).toBe("52381");

    fireEvent.change(screen.getByRole("combobox"), { target: { value: "ObsbotOsc" } });

    expect(portField().getAttribute("placeholder")).toBe("16284");
    expect(portField().value).toBe("");
    expect(onChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ protocol: "ObsbotOsc", port: 0 }),
    );

    fireEvent.change(screen.getByRole("combobox"), { target: { value: "ViscaUdp" } });

    expect(portField().getAttribute("placeholder")).toBe("52381");
    expect(portField().value).toBe("");
    expect(onChange).toHaveBeenLastCalledWith(
      expect.objectContaining({ protocol: "ViscaUdp", port: 0 }),
    );
    expect(onChange.mock.calls.every((call) => call[0].port === 0)).toBe(true);
  });

  it("switching cameras with the same form instance shows the new camera's port", () => {
    const onChange = vi.fn();
    const camA = settings({ ip_address: "10.0.0.8", port: 1259 });
    const camB = settings({ ip_address: "10.0.0.9", port: 52381 });
    const { rerender } = render(<ControlConnectionForm value={camA} onChange={onChange} />);

    fireEvent.change(portField(), { target: { value: "70000" } });
    expect(portField().value).toBe("70000");

    rerender(<ControlConnectionForm value={camB} onChange={onChange} />);

    expect(portField().value).toBe("52381");
    expect(screen.queryByText(PORT_ERROR)).toBeNull();
    expect(onChange).not.toHaveBeenCalled();
  });

  it("switching to a camera with the same port still replaces a dirty draft", () => {
    const onChange = vi.fn();
    const camA = settings({ ip_address: "10.0.0.8", port: 52381 });
    const camB = settings({ ip_address: "10.0.0.9", port: 52381 });
    const { rerender } = render(
      <ControlConnectionForm key="cam-a" value={camA} onChange={onChange} />,
    );

    fireEvent.change(portField(), { target: { value: "70000" } });
    expect(screen.getByText(PORT_ERROR)).toBeTruthy();

    rerender(<ControlConnectionForm key="cam-b" value={camB} onChange={onChange} />);

    expect(portField().value).toBe("52381");
    expect(screen.queryByText(PORT_ERROR)).toBeNull();
    expect(onChange).not.toHaveBeenCalled();
  });

  it("editing IP keeps an invalid port draft and its error", () => {
    const onChange = vi.fn();
    render(
      <ProtocolHarness
        initial={settings({ port: 52381, ip_address: "10.0.0.8" })}
        onChange={onChange}
      />,
    );

    fireEvent.change(portField(), { target: { value: "70000" } });
    expect(screen.getByText(PORT_ERROR)).toBeTruthy();

    fireEvent.change(screen.getByPlaceholderText("192.168.1.100"), {
      target: { value: "10.1.1.9" },
    });

    expect(portField().value).toBe("70000");
    expect(screen.getByText(PORT_ERROR)).toBeTruthy();
    expect(screen.getByPlaceholderText("192.168.1.100")).toHaveProperty("value", "10.1.1.9");
    expect(onChange).toHaveBeenCalledTimes(1);
    expect(onChange).toHaveBeenCalledWith(
      expect.objectContaining({ ip_address: "10.1.1.9", port: 52381 }),
    );
  });

  it("an external value.port change replaces the draft", () => {
    const onChange = vi.fn();
    const initial = settings({ ip_address: "10.0.0.8", port: 1259 });
    const { rerender } = render(<ControlConnectionForm value={initial} onChange={onChange} />);

    fireEvent.change(portField(), { target: { value: "70000" } });
    expect(screen.getByText(PORT_ERROR)).toBeTruthy();

    rerender(
      <ControlConnectionForm value={{ ...initial, port: 52381 }} onChange={onChange} />,
    );

    expect(portField().value).toBe("52381");
    expect(screen.queryByText(PORT_ERROR)).toBeNull();
    expect(onChange).not.toHaveBeenCalled();
  });

  it("a valid draft equal to value.port is kept on re-render", () => {
    const onChange = vi.fn();
    render(<ProtocolHarness initial={settings({ port: 1259 })} onChange={onChange} />);

    fireEvent.change(portField(), { target: { value: "052381" } });

    expect(onChange).toHaveBeenCalledTimes(1);
    expect(onChange).toHaveBeenCalledWith(expect.objectContaining({ port: 52381 }));
    expect(portField().value).toBe("052381");
    expect(screen.queryByText(PORT_ERROR)).toBeNull();
  });

  it("an unchanged prop re-render does not wipe a draft in progress", () => {
    const onChange = vi.fn();
    const initial = settings({ port: 1259 });
    const { rerender } = render(<ControlConnectionForm value={initial} onChange={onChange} />);

    fireEvent.change(portField(), { target: { value: "70000" } });
    rerender(<ControlConnectionForm value={initial} onChange={onChange} />);
    rerender(<ControlConnectionForm value={{ ...initial }} onChange={onChange} />);

    expect(portField().value).toBe("70000");
    expect(screen.getByText(PORT_ERROR)).toBeTruthy();
    expect(onChange).not.toHaveBeenCalled();
  });
});

describe("ControlConnectionForm serial port scan", () => {
  type Scan = { resolve: (ports: unknown) => void; reject: (reason: unknown) => void };

  function queueScans(): Scan[] {
    const scans: Scan[] = [];
    vi.mocked(invoke).mockImplementation(
      () =>
        new Promise((resolve, reject) => {
          scans.push({ resolve, reject });
        }),
    );
    return scans;
  }

  function setProtocol(protocol: string) {
    fireEvent.change(screen.getAllByRole("combobox")[0], { target: { value: protocol } });
  }

  async function settle(fn: () => void) {
    await act(async () => {
      fn();
      await Promise.resolve();
      await Promise.resolve();
    });
  }

  function serialToOtherToSerial(): Scan[] {
    const scans = queueScans();
    render(<ProtocolHarness initial={settings({ protocol: "ViscaSerial" })} onChange={vi.fn()} />);
    setProtocol("ViscaUdp");
    setProtocol("ViscaSerial");
    expect(scans).toHaveLength(2);
    return scans;
  }

  it("a stale serial port list reply does not replace the newer list", async () => {
    const [older, newer] = serialToOtherToSerial();

    await settle(() => newer.resolve([{ name: "COM4", port_type: "usb" }]));
    await settle(() => older.resolve([{ name: "COM1", port_type: "usb" }]));

    expect(screen.getByRole("option", { name: /COM4/ })).toBeTruthy();
    expect(screen.queryByRole("option", { name: /COM1/ })).toBeNull();
  });

  it("a stale serial port scan failure does not wipe the newer list", async () => {
    const [older, newer] = serialToOtherToSerial();

    await settle(() => newer.resolve([{ name: "COM4", port_type: "usb" }]));
    await settle(() => older.reject({ code: "Internal", message: "scan failed", detail: null }));

    expect(screen.getByRole("option", { name: /COM4/ })).toBeTruthy();
    expect(screen.queryByText("scan failed")).toBeNull();
  });
});
