// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";

const h = vi.hoisted(() => {
  const invoke = vi.fn(async (_cmd: string) => undefined);
  return { invoke };
});

vi.mock("../../lib/safe-window", () => ({
  getAppWindow: () => ({
    minimize: async () => {},
    toggleMaximize: async () => {},
    close: async () => {},
    isMaximized: async () => false,
    onResized: async () => () => {},
  }),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: h.invoke }));

import { TitleBar } from "./menu-bar";
import { resetCameraStoreModuleStateForTests, useCameraStore } from "../../stores/camera-store";
import { useToastStore } from "../../stores/toast-store";
import { useUiStore } from "../../stores/ui-store";

function popoutButton(): HTMLButtonElement {
  return screen.getByRole("button", { name: "popout-active-camera" }) as HTMLButtonElement;
}

beforeEach(() => {
  h.invoke.mockReset();
  h.invoke.mockResolvedValue(undefined);
  useUiStore.setState({ activeNav: "cameras" });
  resetCameraStoreModuleStateForTests();
  useCameraStore.setState({ activeCameraId: null, cameras: [] });
  for (const toast of [...useToastStore.getState().toasts]) {
    useToastStore.getState().dismiss(toast.id);
  }
});

afterEach(() => {
  cleanup();
  for (const toast of [...useToastStore.getState().toasts]) {
    useToastStore.getState().dismiss(toast.id);
  }
});

describe("pop-out button", () => {
  it("invokes open_popout_window", async () => {
    useCameraStore.setState({ activeCameraId: "cam-1" });
    render(<TitleBar />);

    await act(async () => {
      fireEvent.click(popoutButton());
    });

    expect(h.invoke).toHaveBeenCalledTimes(1);
    expect(h.invoke).toHaveBeenCalledWith("open_popout_window");
    expect(popoutButton().getAttribute("title")).toBe("Open active camera in new window");
  });

  it("pushes one error toast when open_popout_window rejects", async () => {
    useCameraStore.setState({ activeCameraId: "cam-1" });
    h.invoke.mockRejectedValue(new Error("no display"));
    render(<TitleBar />);

    await act(async () => {
      fireEvent.click(popoutButton());
      await Promise.resolve();
    });

    expect(useToastStore.getState().toasts).toHaveLength(1);
    expect(useToastStore.getState().toasts[0]).toMatchObject({
      message: "Couldn't open the pop-out window: no display",
      kind: "error",
    });
  });

  it("is disabled when there is no active camera", async () => {
    render(<TitleBar />);
    expect(popoutButton().disabled).toBe(true);

    await act(async () => {
      fireEvent.click(popoutButton());
    });

    expect(h.invoke).not.toHaveBeenCalled();
  });

  it("opens one window for a double click and allows another click once it settles", async () => {
    useCameraStore.setState({ activeCameraId: "cam-1" });
    let release: () => void = () => {};
    h.invoke.mockImplementation(
      () => new Promise<undefined>((resolve) => { release = () => resolve(undefined); }),
    );
    render(<TitleBar />);

    await act(async () => {
      fireEvent.click(popoutButton());
      fireEvent.click(popoutButton());
    });
    expect(h.invoke).toHaveBeenCalledTimes(1);

    await act(async () => {
      release();
    });
    await act(async () => {
      fireEvent.click(popoutButton());
    });
    expect(h.invoke).toHaveBeenCalledTimes(2);
  });

  it("allows a retry after a rejected open", async () => {
    useCameraStore.setState({ activeCameraId: "cam-1" });
    h.invoke.mockRejectedValueOnce(new Error("boom")).mockResolvedValue(undefined);
    render(<TitleBar />);

    await act(async () => {
      fireEvent.click(popoutButton());
    });
    await act(async () => {
      fireEvent.click(popoutButton());
    });

    expect(h.invoke).toHaveBeenCalledTimes(2);
    expect(useToastStore.getState().toasts).toHaveLength(1);
  });
});
