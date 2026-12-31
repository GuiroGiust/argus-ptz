// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";

import { resetCameraStoreModuleStateForTests, useCameraStore } from "../../stores/camera-store";
import { ObsSettingsPanel } from "./obs-settings-panel";

const invoke = vi.hoisted(() => vi.fn());

vi.mock("@tauri-apps/api/core", () => ({
  invoke,
}));

const PORT_ERROR = "Port must be an integer from 1 to 65535";

const LOADED = {
  enabled: true,
  host: "10.0.0.8",
  port: 4444,
  password: "secret",
  scene_by_camera: { "cam-1": "Wide" },
  controller_select_switches_obs_scene: false,
};

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

function field(name: string): HTMLInputElement {
  const input = screen.getByLabelText(name);
  if (!(input instanceof HTMLInputElement)) {
    throw new Error(`${name} is not an input`);
  }
  return input;
}

function resetCameraStore() {
  resetCameraStoreModuleStateForTests();
  useCameraStore.setState({
    cameras: [],
    activeCameraId: null,
    loading: false,
    error: null,
  });
}

beforeEach(() => {
  invoke.mockReset();
  resetCameraStore();
});

afterEach(() => {
  cleanup();
  resetCameraStore();
});

describe("ObsSettingsPanel", () => {
  it("keeps a host typed before get_obs_settings resolves", async () => {
    const pending = deferred<typeof LOADED>();
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_obs_settings") return pending.promise;
      return Promise.resolve();
    });

    render(<ObsSettingsPanel />);
    fireEvent.change(field("Host"), { target: { value: "192.168.1.9" } });

    await act(async () => {
      pending.resolve(LOADED);
      await pending.promise;
    });

    expect(field("Host").value).toBe("192.168.1.9");
    expect(field("Enabled").checked).toBe(false);
    expect(field("Password").value).toBe("");
  });

  it("shows an empty string when the port is cleared", async () => {
    const pending = deferred<typeof LOADED>();
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_obs_settings") return pending.promise;
      return Promise.resolve();
    });

    render(<ObsSettingsPanel />);
    const port = field("Port");
    fireEvent.change(port, { target: { value: "" } });
    expect(port.value).toBe("");

    await act(async () => {
      pending.resolve({ ...LOADED, port: 4455 });
      await pending.promise;
    });

    expect(field("Port").value).toBe("");
  });

  it("rejects port 70000 on save and test without calling set_obs_settings", async () => {
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_obs_settings") return Promise.resolve(LOADED);
      if (cmd === "test_obs_connection") return Promise.resolve("connected");
      return Promise.resolve();
    });

    render(<ObsSettingsPanel />);
    expect(await screen.findByDisplayValue("10.0.0.8")).toBeTruthy();

    fireEvent.change(field("Port"), { target: { value: "70000" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));

    expect(await screen.findByText(PORT_ERROR)).toBeTruthy();
    expect(invoke.mock.calls.some((call) => call[0] === "set_obs_settings")).toBe(false);

    fireEvent.click(screen.getByRole("button", { name: "Test connection" }));
    await act(async () => {
      await Promise.resolve();
    });

    expect(screen.getByText(PORT_ERROR)).toBeTruthy();
    expect(invoke.mock.calls.map((call) => call[0])).toEqual(["get_obs_settings"]);
  });

  it("saves a valid draft with a matching set_obs_settings payload", async () => {
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_obs_settings") return Promise.resolve(LOADED);
      return Promise.resolve();
    });

    render(<ObsSettingsPanel />);
    expect(await screen.findByDisplayValue("10.0.0.8")).toBeTruthy();

    fireEvent.click(field("Enabled"));
    fireEvent.change(field("Host"), { target: { value: "obs.local" } });
    fireEvent.change(field("Port"), { target: { value: "4456" } });
    fireEvent.change(field("Password"), { target: { value: "pw" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));

    expect(await screen.findByText("Saved")).toBeTruthy();
    expect(invoke).toHaveBeenCalledWith("set_obs_settings", {
      settings: {
        enabled: false,
        host: "obs.local",
        port: 4456,
        password: "pw",
        scene_by_camera: { "cam-1": "Wide" },
        controller_select_switches_obs_scene: false,
      },
    });
  });

  it("saves before testing and says so in the status", async () => {
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_obs_settings") return Promise.resolve(LOADED);
      if (cmd === "test_obs_connection") return Promise.resolve("connected");
      return Promise.resolve();
    });

    render(<ObsSettingsPanel />);
    expect(await screen.findByDisplayValue("10.0.0.8")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Test connection" }));

    expect(await screen.findByText("Saved. connected")).toBeTruthy();
    expect(invoke.mock.calls.map((call) => call[0])).toEqual([
      "get_obs_settings",
      "set_obs_settings",
      "test_obs_connection",
    ]);
    expect(invoke).toHaveBeenCalledWith("set_obs_settings", {
      settings: LOADED,
    });
  });

  function mockWrites(write: Promise<unknown>) {
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_obs_settings") return Promise.resolve(LOADED);
      if (cmd === "set_obs_settings") return write;
      if (cmd === "test_obs_connection") return Promise.resolve("connected");
      return Promise.resolve();
    });
  }

  function setCalls() {
    return invoke.mock.calls.filter((call) => call[0] === "set_obs_settings").length;
  }

  it("test connection is blocked while a save is in flight", async () => {
    const write = deferred<undefined>();
    mockWrites(write.promise);
    render(<ObsSettingsPanel />);
    expect(await screen.findByDisplayValue("10.0.0.8")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    fireEvent.click(screen.getByRole("button", { name: "Test connection" }));
    expect(setCalls()).toBe(1);

    await act(async () => {
      write.resolve(undefined);
      await write.promise;
    });
    expect(screen.getByText("Saved")).toBeTruthy();
  });

  it("save is blocked while a test connection is in flight", async () => {
    const write = deferred<undefined>();
    mockWrites(write.promise);
    render(<ObsSettingsPanel />);
    expect(await screen.findByDisplayValue("10.0.0.8")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Test connection" }));
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(setCalls()).toBe(1);

    await act(async () => {
      write.resolve(undefined);
      await write.promise;
    });
    expect(await screen.findByText("Saved. connected")).toBeTruthy();
  });

  it("a save that finishes after the draft changed does not show Saved", async () => {
    const write = deferred<undefined>();
    mockWrites(write.promise);
    render(<ObsSettingsPanel />);
    expect(await screen.findByDisplayValue("10.0.0.8")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    fireEvent.change(field("Host"), { target: { value: "obs.local" } });

    await act(async () => {
      write.resolve(undefined);
      await write.promise;
    });
    expect(screen.queryByText("Saved")).toBeNull();
    expect(field("Host").value).toBe("obs.local");
  });

  it("a test connection that finishes after the draft changed does not show Saved", async () => {
    const probe = deferred<string>();
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_obs_settings") return Promise.resolve(LOADED);
      if (cmd === "test_obs_connection") return probe.promise;
      return Promise.resolve();
    });
    render(<ObsSettingsPanel />);
    expect(await screen.findByDisplayValue("10.0.0.8")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Test connection" }));
    fireEvent.change(field("Host"), { target: { value: "obs.local" } });

    await act(async () => {
      probe.resolve("connected");
      await probe.promise;
    });
    expect(screen.queryByText("Saved. connected")).toBeNull();
    expect(screen.queryByText("Testing…")).toBeNull();
    expect(field("Host").value).toBe("obs.local");
  });

  function controllerToggle(): HTMLInputElement {
    const input = screen.getByRole("checkbox", { name: /controller selects a camera/ });
    if (!(input instanceof HTMLInputElement)) throw new Error("toggle is not an input");
    return input;
  }

  it("the controller scene toggle is off by default and for settings without the field", async () => {
    const { controller_select_switches_obs_scene: _omit, ...legacy } = LOADED;
    const pending = deferred<typeof legacy>();
    invoke.mockImplementation((cmd: string) =>
      cmd === "get_obs_settings" ? pending.promise : Promise.resolve(),
    );
    render(<ObsSettingsPanel />);
    expect(controllerToggle().checked).toBe(false);

    await act(async () => {
      pending.resolve(legacy);
      await pending.promise;
    });
    expect(field("Host").value).toBe("10.0.0.8");
    expect(controllerToggle().checked).toBe(false);
  });

  it("a save keeps the controller scene toggle true", async () => {
    invoke.mockImplementation((cmd: string) =>
      cmd === "get_obs_settings"
        ? Promise.resolve({ ...LOADED, controller_select_switches_obs_scene: true })
        : Promise.resolve(),
    );
    render(<ObsSettingsPanel />);
    expect(await screen.findByDisplayValue("10.0.0.8")).toBeTruthy();
    expect(controllerToggle().checked).toBe(true);

    fireEvent.click(screen.getByRole("button", { name: "Save" }));

    expect(await screen.findByText("Saved")).toBeTruthy();
    expect(invoke).toHaveBeenCalledWith("set_obs_settings", {
      settings: { ...LOADED, controller_select_switches_obs_scene: true },
    });
  });

  it("toggling the controller scene setting marks the draft changed", async () => {
    const write = deferred<undefined>();
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_obs_settings") return Promise.resolve(LOADED);
      if (cmd === "set_obs_settings") return write.promise;
      return Promise.resolve();
    });
    render(<ObsSettingsPanel />);
    expect(await screen.findByDisplayValue("10.0.0.8")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    fireEvent.click(controllerToggle());

    await act(async () => {
      write.resolve(undefined);
      await write.promise;
    });
    expect(screen.queryByText("Saved")).toBeNull();
    expect(controllerToggle().checked).toBe(true);
  });
});
