// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

const api = vi.hoisted(() => ({
  exportCameras: vi.fn(),
  importCameras: vi.fn(),
}));

const cameraStore = vi.hoisted(() => ({
  fetchCameras: vi.fn(),
}));

vi.mock("../../hooks/use-tauri", () => ({
  useTauri: () => api,
}));

vi.mock("../../stores/camera-store", () => ({
  useCameraStore: {
    getState: () => ({ fetchCameras: cameraStore.fetchCameras }),
  },
}));

import { CameraImportExport } from "./camera-import-export";
import { clearToastTimers, useToastStore } from "../../stores/toast-store";

let anchorClick: ReturnType<typeof vi.spyOn>;
let createObjectURL: ReturnType<typeof vi.fn>;
let revokeObjectURL: ReturnType<typeof vi.fn>;

function selectFile(json: string) {
  const input = screen.getByTestId("camera-import-input") as HTMLInputElement;
  const file = new File([json], "cams.json", { type: "application/json" });
  fireEvent.change(input, { target: { files: [file] } });
  return input;
}

beforeEach(() => {
  api.exportCameras.mockReset();
  api.importCameras.mockReset();
  cameraStore.fetchCameras.mockReset();
  cameraStore.fetchCameras.mockResolvedValue(undefined);
  for (const toast of [...useToastStore.getState().toasts]) {
    useToastStore.getState().dismiss(toast.id);
  }
  clearToastTimers();
  createObjectURL = vi.fn(() => "blob:mock");
  revokeObjectURL = vi.fn();
  Object.defineProperty(URL, "createObjectURL", { value: createObjectURL, configurable: true });
  Object.defineProperty(URL, "revokeObjectURL", { value: revokeObjectURL, configurable: true });
  anchorClick = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});
});

afterEach(() => {
  cleanup();
  anchorClick.mockRestore();
  for (const toast of [...useToastStore.getState().toasts]) {
    useToastStore.getState().dismiss(toast.id);
  }
  clearToastTimers();
  vi.restoreAllMocks();
});

describe("CameraImportExport", () => {
  it("export downloads the json returned by export_cameras", async () => {
    const json = JSON.stringify([{ id: "a" }]);
    api.exportCameras.mockResolvedValue(json);
    render(<CameraImportExport />);

    fireEvent.click(screen.getByRole("button", { name: "Export" }));

    await waitFor(() => expect(anchorClick).toHaveBeenCalledTimes(1));
    expect(api.exportCameras).toHaveBeenCalledTimes(1);
    const anchor = anchorClick.mock.instances[0] as HTMLAnchorElement;
    expect(anchor.download).toBe("argus-cameras.json");
    expect(createObjectURL).toHaveBeenCalledTimes(1);
    const blob = createObjectURL.mock.calls[0][0] as Blob;
    expect(blob.type).toBe("application/json");
    expect(await blob.text()).toBe(json);
    expect(revokeObjectURL).toHaveBeenCalledWith("blob:mock");
  });

  it("import sends file text to import_cameras and refetches cameras", async () => {
    const json = JSON.stringify([{ id: "a" }, { id: "b" }]);
    api.importCameras.mockResolvedValue(2);
    render(<CameraImportExport />);

    selectFile(json);

    await waitFor(() => expect(cameraStore.fetchCameras).toHaveBeenCalledTimes(1));
    expect(api.importCameras).toHaveBeenCalledWith(json);
    expect(api.importCameras.mock.invocationCallOrder[0]).toBeLessThan(
      cameraStore.fetchCameras.mock.invocationCallOrder[0],
    );
  });

  it("import shows added count toast", async () => {
    api.importCameras.mockResolvedValue(2);
    render(<CameraImportExport />);

    selectFile(JSON.stringify([{ id: "a" }, { id: "b" }]));

    await waitFor(() => expect(useToastStore.getState().toasts).toHaveLength(1));
    const toast = useToastStore.getState().toasts[0];
    expect(toast.message).toBe("Imported 2 cameras");
    expect(toast.kind).toBe("success");
  });

  it("import failure shows error toast and does not refetch", async () => {
    api.importCameras.mockRejectedValue({ code: "x", message: "Failed to parse: boom" });
    render(<CameraImportExport />);

    selectFile("[{bad");

    await waitFor(() => expect(useToastStore.getState().toasts).toHaveLength(1));
    const toast = useToastStore.getState().toasts[0];
    expect(toast.kind).toBe("error");
    expect(toast.message).toContain("Failed to parse: boom");
    expect(toast.message).not.toContain("[object Object]");
    expect(cameraStore.fetchCameras).not.toHaveBeenCalled();
  });

  it("reports skipped entries", async () => {
    api.importCameras.mockResolvedValue(1);
    render(<CameraImportExport />);

    selectFile(JSON.stringify([{ id: "a" }, { id: "b" }, { id: "c" }]));

    await waitFor(() => expect(useToastStore.getState().toasts).toHaveLength(1));
    expect(useToastStore.getState().toasts[0].message).toBe("Imported 1 cameras, 2 skipped");
  });

  it("resets the file input after success and failure", async () => {
    api.importCameras.mockResolvedValue(1);
    render(<CameraImportExport />);
    const input = screen.getByTestId("camera-import-input") as HTMLInputElement;
    Object.defineProperty(input, "value", {
      value: "C:\\fakepath\\cams.json",
      writable: true,
      configurable: true,
    });

    selectFile(JSON.stringify([{ id: "a" }]));
    await waitFor(() => expect(cameraStore.fetchCameras).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(input.value).toBe(""));

    api.importCameras.mockRejectedValue(new Error("bad"));
    Object.defineProperty(input, "value", {
      value: "C:\\fakepath\\cams.json",
      writable: true,
      configurable: true,
    });
    selectFile("{");
    await waitFor(() => expect(useToastStore.getState().toasts.some((t) => t.kind === "error")).toBe(true));
    await waitFor(() => expect(input.value).toBe(""));
  });

  it("export error shows an error toast and does not download", async () => {
    api.exportCameras.mockRejectedValue({ message: "nope" });
    render(<CameraImportExport />);

    fireEvent.click(screen.getByRole("button", { name: "Export" }));

    await waitFor(() => expect(useToastStore.getState().toasts).toHaveLength(1));
    const toast = useToastStore.getState().toasts[0];
    expect(toast.kind).toBe("error");
    expect(toast.message).toContain("nope");
    expect(anchorClick).not.toHaveBeenCalled();
  });

  it("unmount during export does not warn or crash", async () => {
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});
    let resolveExport: (value: string) => void = () => {};
    api.exportCameras.mockImplementation(
      () => new Promise<string>((resolve) => (resolveExport = resolve)),
    );
    const view = render(<CameraImportExport />);

    fireEvent.click(screen.getByRole("button", { name: "Export" }));
    view.unmount();
    await act(async () => {
      resolveExport("[]");
      await Promise.resolve();
    });

    expect(consoleError).not.toHaveBeenCalled();
  });

  it("unmount during import still refetches and pushes toast without warning", async () => {
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});
    let resolveImport: (value: number) => void = () => {};
    api.importCameras.mockImplementation(
      () => new Promise<number>((resolve) => (resolveImport = resolve)),
    );
    const view = render(<CameraImportExport />);

    selectFile(JSON.stringify([{ id: "a" }, { id: "b" }]));
    await waitFor(() => expect(api.importCameras).toHaveBeenCalledTimes(1));
    view.unmount();
    await act(async () => {
      resolveImport(2);
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });

    await waitFor(() => expect(cameraStore.fetchCameras).toHaveBeenCalledTimes(1));
    expect(useToastStore.getState().toasts.some((t) => t.message === "Imported 2 cameras")).toBe(true);
    expect(consoleError).not.toHaveBeenCalled();
  });

  it("single-flight export ignores a second click", async () => {
    let resolveExport: (value: string) => void = () => {};
    api.exportCameras.mockImplementation(
      () => new Promise<string>((resolve) => (resolveExport = resolve)),
    );
    render(<CameraImportExport />);

    fireEvent.click(screen.getByRole("button", { name: "Export" }));
    fireEvent.click(screen.getByRole("button", { name: "Export" }));

    expect(api.exportCameras).toHaveBeenCalledTimes(1);
    await act(async () => {
      resolveExport("[]");
      await Promise.resolve();
    });
  });
});
