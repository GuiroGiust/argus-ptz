// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";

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

function refreshButton(): HTMLButtonElement {
  return screen.getByRole("button", { name: /refresh/i }) as HTMLButtonElement;
}

async function clickRefresh() {
  await act(async () => {
    fireEvent.click(refreshButton());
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
  it("click Refresh re-invokes list_webcam_devices when UVC", async () => {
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
    expect(refreshButton().type).toBe("button");

    await clickRefresh();

    expect(await screen.findByRole("option", { name: "Cam B (index 4)" })).toBeTruthy();
    expect(invoke.mock.calls.map((call) => call[0])).toEqual([
      "list_webcam_devices",
      "list_webcam_devices",
    ]);
    expect(deviceSelect().value).toBe("2");
    expect(onChange).not.toHaveBeenCalled();
    expect(onUvcChange).not.toHaveBeenCalled();
  });

  it("click Refresh re-invokes list_ndi_sources_cmd when NDI and not the webcam list", async () => {
    invoke
      .mockResolvedValueOnce(["Desk (a)"])
      .mockResolvedValueOnce(["Desk (a)", "New (b)"]);

    const { onChange } = renderForm("Ndi", "Desk (a)");
    expect(await screen.findByRole("option", { name: "Desk (a)" })).toBeTruthy();
    expect(deviceSelect().value).toBe("Desk (a)");
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith("list_ndi_sources_cmd");
    expect(refreshButton().type).toBe("button");

    await clickRefresh();

    expect(await screen.findByRole("option", { name: "New (b)" })).toBeTruthy();
    expect(invoke.mock.calls.map((call) => call[0])).toEqual([
      "list_ndi_sources_cmd",
      "list_ndi_sources_cmd",
    ]);
    expect(deviceSelect().value).toBe("Desk (a)");
    expect(onChange).not.toHaveBeenCalled();
  });

  it("click Refresh during an in-flight list does not double-invoke", async () => {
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
    expect(refreshButton().disabled).toBe(true);

    await clickRefresh();
    await clickRefresh();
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
    expect(refreshButton().disabled).toBe(false);

    await clickRefresh();
    await flush();
    expect(invoke).toHaveBeenCalledTimes(2);
    expect(await screen.findByRole("option", { name: "Cam B (index 4)" })).toBeTruthy();
    expect(deviceSelect().value).toBe("2");
  });

  it("window focus does not re-invoke either list", async () => {
    const windowAdd = vi.spyOn(window, "addEventListener");
    const documentAdd = vi.spyOn(document, "addEventListener");
    const focusAdds = (spy: { mock: { calls: unknown[][] } }) =>
      spy.mock.calls.filter(([type]) => type === "focus");
    try {
      invoke.mockResolvedValueOnce([{ index: 2, name: "Cam A" }]);
      renderForm("Uvc", "Cam A");
      expect(await screen.findByRole("option", { name: "Cam A (index 2)" })).toBeTruthy();
      expect(invoke).toHaveBeenCalledTimes(1);
      expect(invoke).toHaveBeenCalledWith("list_webcam_devices");
      expect(focusAdds(windowAdd)).toHaveLength(0);
      expect(focusAdds(documentAdd)).toHaveLength(0);

      await focusWindow();
      await flush();
      expect(invoke).toHaveBeenCalledTimes(1);

      cleanup();
      invoke.mockReset();
      windowAdd.mockClear();
      documentAdd.mockClear();

      invoke.mockResolvedValueOnce(["Desk (a)"]);
      renderForm("Ndi", "Desk (a)");
      expect(await screen.findByRole("option", { name: "Desk (a)" })).toBeTruthy();
      expect(invoke).toHaveBeenCalledTimes(1);
      expect(invoke).toHaveBeenCalledWith("list_ndi_sources_cmd");
      expect(focusAdds(windowAdd)).toHaveLength(0);
      expect(focusAdds(documentAdd)).toHaveLength(0);

      await focusWindow();
      await flush();
      expect(invoke).toHaveBeenCalledTimes(1);
      expect(invoke.mock.calls.map((call) => call[0])).toEqual(["list_ndi_sources_cmd"]);
    } finally {
      windowAdd.mockRestore();
      documentAdd.mockRestore();
    }
  });

  it("unmount: late list response does not apply", async () => {
    const pending: Array<(list: WebcamDeviceInfo[]) => void> = [];
    invoke.mockImplementation((command: string) => {
      if (command === "list_ndi_sources_cmd") {
        return Promise.resolve(["Kept (ndi)"]);
      }
      return new Promise<WebcamDeviceInfo[]>((resolve) => {
        pending.push(resolve);
      });
    });

    const onChange = vi.fn();
    const onUvcChange = vi.fn();
    const view = render(
      <VideoConnectionForm
        value={video("Uvc", "Cam A")}
        onChange={onChange}
        uvc={UVC}
        onUvcChange={onUvcChange}
      />,
    );
    await flush();
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(pending).toHaveLength(1);

    view.rerender(
      <VideoConnectionForm
        value={video("Ndi", "Kept (ndi)")}
        onChange={onChange}
      />,
    );
    expect(await screen.findByRole("option", { name: "Kept (ndi)" })).toBeTruthy();
    expect(deviceSelect().value).toBe("Kept (ndi)");

    await act(async () => {
      pending[0]!([{ index: 9, name: "Late Cam" }]);
    });
    await flush();
    expect(screen.queryByRole("option", { name: "Late Cam (index 9)" })).toBeNull();
    expect(deviceSelect().value).toBe("Kept (ndi)");
    expect(onChange).not.toHaveBeenCalled();
    expect(onUvcChange).not.toHaveBeenCalled();

    view.rerender(
      <VideoConnectionForm
        value={video("Uvc", "Cam A")}
        onChange={onChange}
        uvc={UVC}
        onUvcChange={onUvcChange}
      />,
    );
    await flush();
    expect(pending).toHaveLength(2);
    expect(screen.queryByRole("option", { name: "Late Cam (index 9)" })).toBeNull();
    expect(onChange).not.toHaveBeenCalled();
    expect(onUvcChange).not.toHaveBeenCalled();

    view.unmount();
    await act(async () => {
      pending[1]!([{ index: 2, name: "Cam A" }]);
    });
    await flush();
    expect(screen.queryByRole("option", { name: "Cam A (index 2)" })).toBeNull();
    expect(screen.queryByRole("option", { name: "Late Cam (index 9)" })).toBeNull();
    expect(invoke).toHaveBeenCalledTimes(3);
    expect(onChange).not.toHaveBeenCalled();
    expect(onUvcChange).not.toHaveBeenCalled();
  });

  it("a list error on Refresh shows listError and keeps the last list", async () => {
    invoke
      .mockResolvedValueOnce([{ index: 2, name: "Cam A" }])
      .mockRejectedValueOnce(new Error("refresh failed"));

    const uvc = renderForm("Uvc", "Cam A");
    expect(await screen.findByRole("option", { name: "Cam A (index 2)" })).toBeTruthy();
    expect(deviceSelect().value).toBe("2");

    await clickRefresh();

    expect(await screen.findByText("refresh failed")).toBeTruthy();
    expect(screen.getByRole("option", { name: "Cam A (index 2)" })).toBeTruthy();
    expect(deviceSelect().value).toBe("2");
    expect(refreshButton().disabled).toBe(false);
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

    await clickRefresh();

    expect(await screen.findByText("ndi refresh failed")).toBeTruthy();
    expect(screen.getByRole("option", { name: "Studio (desk)" })).toBeTruthy();
    expect(deviceSelect().value).toBe("Studio (desk)");
    expect(screen.queryByText("No sources (enter name below)")).toBeNull();
    expect(refreshButton().disabled).toBe(false);
    expect(ndi.onChange).not.toHaveBeenCalled();
  });

  it("Refresh is disabled when the form is disabled", async () => {
    invoke.mockResolvedValueOnce([{ index: 2, name: "Cam A" }]);
    render(
      <VideoConnectionForm
        value={video("Uvc", "Cam A")}
        onChange={vi.fn()}
        uvc={UVC}
        onUvcChange={vi.fn()}
        disabled
      />,
    );
    expect(await screen.findByRole("option", { name: "Cam A (index 2)" })).toBeTruthy();
    expect(refreshButton().disabled).toBe(true);
  });
});
