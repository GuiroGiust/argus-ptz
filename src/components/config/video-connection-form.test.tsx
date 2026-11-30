// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen } from "@testing-library/react";

import type { UvcSettings, VideoConnectionSettings } from "../../lib/constants";
import type { WebcamDeviceInfo } from "../../lib/frame-packet";
import { VideoConnectionForm } from "./video-connection-form";

const invoke = vi.hoisted(() => vi.fn());

vi.mock("@tauri-apps/api/core", () => ({
  invoke,
}));

const UVC: UvcSettings = {
  device_index: 2,
  device_name: "Cam A",
  width: 1280,
  height: 720,
  frame_rate: 30,
};

function video(protocol: string, sourceName = ""): VideoConnectionSettings {
  return { protocol, source_name: sourceName, url: sourceName };
}

function deviceSelect(): HTMLSelectElement {
  const boxes = screen.getAllByRole("combobox");
  return boxes[1] as HTMLSelectElement;
}

function renderForm(protocol: "Uvc" | "Ndi", sourceName = "") {
  const onChange = vi.fn();
  const onUvcChange = vi.fn();
  const view = render(
    <VideoConnectionForm
      value={video(protocol, sourceName)}
      onChange={onChange}
      uvc={protocol === "Uvc" ? UVC : undefined}
      onUvcChange={protocol === "Uvc" ? onUvcChange : undefined}
    />,
  );
  return { ...view, onChange, onUvcChange };
}

async function flush() {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
}

async function focusWindow() {
  await act(async () => {
    window.dispatchEvent(new Event("focus"));
  });
}

beforeEach(() => {
  invoke.mockReset();
});

afterEach(() => {
  cleanup();
});

describe("VideoConnectionForm device lists", () => {
  it("focus re-invokes list_webcam_devices when UVC", async () => {
    invoke
      .mockResolvedValueOnce([{ index: 2, name: "Cam A" }])
      .mockResolvedValueOnce([
        { index: 2, name: "Cam A" },
        { index: 4, name: "Cam B" },
      ]);

    const { onChange, onUvcChange } = renderForm("Uvc", "Cam A");
    expect(await screen.findByRole("option", { name: "Cam A (index 2)" })).toBeTruthy();
    expect(deviceSelect().value).toBe("2");
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith("list_webcam_devices");

    await focusWindow();

    expect(await screen.findByRole("option", { name: "Cam B (index 4)" })).toBeTruthy();
    expect(invoke.mock.calls.map((call) => call[0])).toEqual([
      "list_webcam_devices",
      "list_webcam_devices",
    ]);
    expect(deviceSelect().value).toBe("2");
    expect(onChange).not.toHaveBeenCalled();
    expect(onUvcChange).not.toHaveBeenCalled();
  });

  it("focus re-invokes list_ndi_sources_cmd when NDI and not the webcam list", async () => {
    invoke
      .mockResolvedValueOnce(["Desk (a)"])
      .mockResolvedValueOnce(["Desk (a)", "New (b)"]);

    const { onChange } = renderForm("Ndi", "Desk (a)");
    expect(await screen.findByRole("option", { name: "Desk (a)" })).toBeTruthy();
    expect(deviceSelect().value).toBe("Desk (a)");
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith("list_ndi_sources_cmd");

    await focusWindow();

    expect(await screen.findByRole("option", { name: "New (b)" })).toBeTruthy();
    expect(invoke.mock.calls.map((call) => call[0])).toEqual([
      "list_ndi_sources_cmd",
      "list_ndi_sources_cmd",
    ]);
    expect(deviceSelect().value).toBe("Desk (a)");
    expect(onChange).not.toHaveBeenCalled();
  });

  it("a focus during an in-flight list does not double-invoke", async () => {
    let release: (list: WebcamDeviceInfo[]) => void = () => {};
    invoke.mockImplementation(
      () =>
        new Promise<WebcamDeviceInfo[]>((resolve) => {
          release = resolve;
        }),
    );

    renderForm("Uvc", "Cam A");
    await flush();
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith("list_webcam_devices");

    await focusWindow();
    await focusWindow();
    expect(invoke).toHaveBeenCalledTimes(1);

    invoke.mockResolvedValue([
      { index: 2, name: "Cam A" },
      { index: 4, name: "Cam B" },
    ]);
    await act(async () => {
      release([{ index: 2, name: "Cam A" }]);
    });
    await flush();
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(deviceSelect().value).toBe("2");

    await focusWindow();
    await flush();
    expect(invoke).toHaveBeenCalledTimes(2);
    expect(await screen.findByRole("option", { name: "Cam B (index 4)" })).toBeTruthy();
    expect(deviceSelect().value).toBe("2");
  });

  it("unmount removes the focus listener", async () => {
    let release: (list: WebcamDeviceInfo[]) => void = () => {};
    invoke.mockImplementation(
      () =>
        new Promise<WebcamDeviceInfo[]>((resolve) => {
          release = resolve;
        }),
    );
    const addSpy = vi.spyOn(window, "addEventListener");
    const removeSpy = vi.spyOn(window, "removeEventListener");
    try {
      const view = renderForm("Uvc", "Cam A");
      await flush();
      expect(invoke).toHaveBeenCalledTimes(1);

      const focusAdds = addSpy.mock.calls.filter(([type]) => type === "focus");
      expect(focusAdds).toHaveLength(1);
      const handler = focusAdds[0]?.[1];
      expect(handler).toEqual(expect.any(Function));

      view.unmount();
      expect(removeSpy).toHaveBeenCalledWith("focus", handler);

      await act(async () => {
        release([{ index: 2, name: "Cam A" }]);
      });
      await focusWindow();
      await flush();
      expect(invoke).toHaveBeenCalledTimes(1);
    } finally {
      addSpy.mockRestore();
      removeSpy.mockRestore();
    }
  });

  it("a list error on refresh shows listError and keeps the last list", async () => {
    invoke
      .mockResolvedValueOnce([{ index: 2, name: "Cam A" }])
      .mockRejectedValueOnce(new Error("refresh failed"));

    const uvc = renderForm("Uvc", "Cam A");
    expect(await screen.findByRole("option", { name: "Cam A (index 2)" })).toBeTruthy();
    expect(deviceSelect().value).toBe("2");

    await focusWindow();

    expect(await screen.findByText("refresh failed")).toBeTruthy();
    expect(screen.getByRole("option", { name: "Cam A (index 2)" })).toBeTruthy();
    expect(deviceSelect().value).toBe("2");
    expect(uvc.onChange).not.toHaveBeenCalled();
    expect(uvc.onUvcChange).not.toHaveBeenCalled();

    cleanup();
    invoke.mockReset();
    invoke
      .mockResolvedValueOnce(["Studio (desk)"])
      .mockRejectedValueOnce(new Error("ndi refresh failed"));

    const ndi = renderForm("Ndi", "Studio (desk)");
    expect(await screen.findByRole("option", { name: "Studio (desk)" })).toBeTruthy();
    expect(deviceSelect().value).toBe("Studio (desk)");

    await focusWindow();

    expect(await screen.findByText("ndi refresh failed")).toBeTruthy();
    expect(screen.getByRole("option", { name: "Studio (desk)" })).toBeTruthy();
    expect(deviceSelect().value).toBe("Studio (desk)");
    expect(screen.queryByText("No sources (enter name below)")).toBeNull();
    expect(ndi.onChange).not.toHaveBeenCalled();
  });
});
