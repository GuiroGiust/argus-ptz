// @vitest-environment jsdom
import type { ComponentProps } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

import { getErrorMessage } from "../../lib/error-message";
import { UvcImagePanel, type UvcImageProp } from "./uvc-image-panel";

const invoke = vi.hoisted(() => vi.fn());

vi.mock("@tauri-apps/api/core", () => ({
  invoke,
}));

/** Identity fields the panel must send. deviceName is padded so trim is observable. */
const CAMERA_ID = "cam-9";
const DEVICE_NAME = "  LifeCam  ";
const DEVICE_INDEX = 0;

const capsArgs = {
  cameraId: CAMERA_ID,
  deviceName: "LifeCam",
  deviceIndex: DEVICE_INDEX,
};

function imageProp(
  partial: Pick<UvcImageProp, "id" | "label"> & Partial<UvcImageProp>,
): UvcImageProp {
  return {
    min: 0,
    max: 100,
    step: 1,
    default: 10,
    value: 10,
    supports_auto: false,
    auto: false,
    source: "procamp",
    ...partial,
  };
}

function caps(props: UvcImageProp[]) {
  return { device_name: "LifeCam HD", props };
}

function setCalls(): unknown[][] {
  return invoke.mock.calls.filter((call) => call[0] === "set_uvc_image_prop");
}

async function flush() {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
}

function renderPanel(props: Partial<ComponentProps<typeof UvcImagePanel>> = {}) {
  return render(
    <UvcImagePanel
      cameraId={CAMERA_ID}
      videoProtocol="Uvc"
      deviceName={DEVICE_NAME}
      deviceIndex={DEVICE_INDEX}
      {...props}
    />,
  );
}

beforeEach(() => {
  invoke.mockReset();
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("UvcImagePanel applicability", () => {
  it("renders nothing for a non-UVC protocol", async () => {
    invoke.mockResolvedValue(caps([]));
    const { container } = renderPanel({
      videoProtocol: "Ndi",
      hideWhenInapplicable: false,
    });
    await flush();

    expect(container.firstChild).toBeNull();
    expect(screen.queryByText(/UVC image/)).toBeNull();
    expect(invoke).not.toHaveBeenCalled();
  });

  it("shows the webcam hint when UVC has no device and hiding is off", async () => {
    invoke.mockResolvedValue(caps([]));
    renderPanel({
      cameraId: null,
      deviceName: "   ",
      hideWhenInapplicable: false,
    });

    expect(
      screen.getByText(/Select a UVC webcam in Video Connection/),
    ).toBeTruthy();
    await flush();
    expect(invoke).not.toHaveBeenCalled();
  });
});

describe("UvcImagePanel load", () => {
  it("invokes get_uvc_image_caps with the trimmed device identity", async () => {
    const brightness = imageProp({ id: "brightness", label: "Brightness", value: 10 });
    invoke.mockResolvedValue(caps([brightness]));
    renderPanel();

    expect(await screen.findByRole("slider")).toBeTruthy();
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith("get_uvc_image_caps", capsArgs);
  });

  it("shows getErrorMessage text when caps reject", async () => {
    const err = { code: "Internal", message: "probe failed", detail: null };
    invoke.mockRejectedValue(err);
    renderPanel();

    expect(await screen.findByText(getErrorMessage(err))).toBeTruthy();
    expect(screen.queryByText("[object Object]")).toBeNull();
    expect(document.body.textContent).not.toContain("[object Object]");
    expect(String(err)).toBe("[object Object]");
  });

  it("shows the empty-properties copy when the device exposes none", async () => {
    invoke.mockResolvedValue(caps([]));
    renderPanel();

    expect(await screen.findByText(/No image properties/)).toBeTruthy();
    expect(screen.queryByRole("slider")).toBeNull();
  });
});

describe("UvcImagePanel set", () => {
  const brightness = imageProp({ id: "brightness", label: "Brightness", value: 10 });
  const exposure = imageProp({
    id: "exposure",
    label: "Exposure",
    value: 25,
    supports_auto: true,
    auto: false,
  });

  function echoDevice(initial: ReturnType<typeof caps>) {
    let current = initial;
    invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === "get_uvc_image_caps") return current;
      if (cmd !== "set_uvc_image_prop") throw new Error(`unexpected ${cmd}`);
      const propId = String(args?.propId);
      const value = Number(args?.value);
      const auto = args?.auto;
      current = {
        ...current,
        props: current.props.map((prop) =>
          prop.id === propId
            ? {
                ...prop,
                value,
                auto: typeof auto === "boolean" ? auto : prop.auto,
              }
            : prop,
        ),
      };
      const updated = current.props.find((prop) => prop.id === propId);
      if (!updated) throw new Error(`missing ${propId}`);
      return updated;
    });
  }

  it("commits the slider on pointerup with auto false", async () => {
    echoDevice(caps([brightness]));
    renderPanel();
    const slider = await screen.findByRole("slider");

    fireEvent.change(slider, { target: { value: "40" } });
    fireEvent.pointerUp(slider);
    await flush();

    expect(setCalls()).toEqual([
      [
        "set_uvc_image_prop",
        { ...capsArgs, propId: "brightness", value: 40, auto: false },
      ],
    ]);
  });

  it("commits on keyup after ArrowRight with the same set payload", async () => {
    // jsdom does not step <input type="range"> on ArrowRight; the change event
    // is the value the browser would have applied before keyup.
    echoDevice(caps([brightness]));
    renderPanel();
    const slider = await screen.findByRole("slider");

    fireEvent.keyDown(slider, { key: "ArrowRight" });
    fireEvent.change(slider, { target: { value: "11" } });
    expect(setCalls()).toHaveLength(0);

    fireEvent.keyUp(slider, { key: "ArrowRight" });
    await waitFor(() => expect(setCalls()).toHaveLength(1));

    expect(setCalls()).toEqual([
      [
        "set_uvc_image_prop",
        { ...capsArgs, propId: "brightness", value: 11, auto: false },
      ],
    ]);

    fireEvent.change(slider, { target: { value: "21" } });
    fireEvent.keyUp(slider, { key: "PageUp" });
    await waitFor(() => expect(setCalls()).toHaveLength(2));
    expect(setCalls()[1]?.[1]).toEqual({
      ...capsArgs,
      propId: "brightness",
      value: 21,
      auto: false,
    });

    fireEvent.keyUp(slider, { key: "Tab" });
    await flush();
    expect(setCalls()).toHaveLength(2);
  });

  it("commits the slider value on blur when it changed without pointerup", async () => {
    echoDevice(caps([brightness]));
    renderPanel();
    const slider = await screen.findByRole("slider");

    fireEvent.change(slider, { target: { value: "40" } });
    fireEvent.blur(slider);
    await waitFor(() => expect(setCalls()).toHaveLength(1));

    expect(setCalls()[0]?.[1]).toEqual({ ...capsArgs, propId: "brightness", value: 40, auto: false });
  });

  it("commits on pointercancel after a drag", async () => {
    echoDevice(caps([brightness]));
    renderPanel();
    const slider = await screen.findByRole("slider");

    fireEvent.pointerDown(slider);
    fireEvent.change(slider, { target: { value: "40" } });
    fireEvent.pointerCancel(slider);
    await waitFor(() => expect(setCalls()).toHaveLength(1));

    expect(setCalls()[0]?.[1]).toEqual({ ...capsArgs, propId: "brightness", value: 40, auto: false });
  });

  it("blur after a pointerup commit does not send the same value again", async () => {
    echoDevice(caps([brightness]));
    renderPanel();
    const slider = await screen.findByRole("slider");

    fireEvent.change(slider, { target: { value: "40" } });
    fireEvent.pointerUp(slider);
    await waitFor(() => expect(setCalls()).toHaveLength(1));
    await flush();

    fireEvent.blur(slider);
    await flush();
    expect(setCalls()).toHaveLength(1);
  });

  it("blur without a change sends nothing", async () => {
    echoDevice(caps([brightness]));
    renderPanel();
    const slider = await screen.findByRole("slider");

    fireEvent.blur(slider);
    await flush();
    expect(setCalls()).toHaveLength(0);
  });

  it("a failed set followed by a blur resends the value", async () => {
    const reload = deferred<ReturnType<typeof caps>>();
    let capsCalls = 0;
    let setCount = 0;
    invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === "get_uvc_image_caps") {
        capsCalls += 1;
        return capsCalls === 1 ? caps([brightness]) : reload.promise;
      }
      if (cmd !== "set_uvc_image_prop") throw new Error(`unexpected ${cmd}`);
      setCount += 1;
      if (setCount === 1) throw new Error("device busy");
      return { ...brightness, value: Number(args?.value) };
    });
    renderPanel();
    const slider = await screen.findByRole("slider");

    fireEvent.change(slider, { target: { value: "40" } });
    fireEvent.pointerUp(slider);
    await waitFor(() => expect(capsCalls).toBe(2));

    fireEvent.blur(slider);
    await waitFor(() => expect(setCalls()).toHaveLength(2));
    expect(setCalls()[1]?.[1]).toEqual({ ...capsArgs, propId: "brightness", value: 40, auto: false });

    await act(async () => {
      reload.resolve(caps([brightness]));
    });
  });

  it("sends auto true from the checkbox and disables the slider", async () => {
    echoDevice(caps([exposure]));
    renderPanel();
    const slider = (await screen.findByRole("slider")) as HTMLInputElement;
    const auto = screen.getByRole("checkbox", { name: "Auto" }) as HTMLInputElement;
    expect(slider.disabled).toBe(false);
    expect(auto.checked).toBe(false);

    fireEvent.click(auto);
    await waitFor(() => expect(setCalls()).toHaveLength(1));

    expect(setCalls()[0]?.[1]).toEqual({
      ...capsArgs,
      propId: "exposure",
      value: 25,
      auto: true,
    });
    expect(auto.checked).toBe(true);
    expect(slider.disabled).toBe(true);
  });

  it("shows the set error and puts the slider back on the device value", async () => {
    const err = { code: "DeviceBusy", message: "exclusive open", detail: null };
    const device = caps([brightness]);
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_uvc_image_caps") return Promise.resolve(device);
      return Promise.reject(err);
    });
    renderPanel();
    const slider = (await screen.findByRole("slider")) as HTMLInputElement;

    fireEvent.change(slider, { target: { value: "80" } });
    expect(slider.value).toBe("80");
    fireEvent.pointerUp(slider);

    expect(await screen.findByText(getErrorMessage(err))).toBeTruthy();
    expect(screen.queryByText("[object Object]")).toBeNull();
    expect(slider.value).toBe("10");
    expect(setCalls()).toEqual([
      [
        "set_uvc_image_prop",
        { ...capsArgs, propId: "brightness", value: 80, auto: false },
      ],
    ]);
  });

  it("disables only the controls for the property that is busy", async () => {
    let release: (value: UvcImageProp) => void = () => {};
    const device = caps([brightness, exposure]);
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_uvc_image_caps") return Promise.resolve(device);
      return new Promise<UvcImageProp>((resolve) => {
        release = resolve;
      });
    });
    renderPanel();
    const [brightnessSlider, exposureSlider] = (await screen.findAllByRole(
      "slider",
    )) as HTMLInputElement[];
    const auto = screen.getByRole("checkbox", { name: "Auto" }) as HTMLInputElement;
    if (!brightnessSlider || !exposureSlider) throw new Error("missing sliders");

    fireEvent.pointerUp(brightnessSlider);

    expect(brightnessSlider.disabled).toBe(true);
    expect(exposureSlider.disabled).toBe(false);
    expect(auto.disabled).toBe(false);

    await act(async () => {
      release(brightness);
    });
    await flush();
    expect(brightnessSlider.disabled).toBe(false);
  });
});

type CapsPayload = { device_name: string; props: UvcImageProp[] };

type Deferred<T> = {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (reason?: unknown) => void;
};

function deferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function uvcPanel(cameraId: string, deviceName: string, deviceIndex: number) {
  return (
    <UvcImagePanel
      cameraId={cameraId}
      videoProtocol="Uvc"
      deviceName={deviceName}
      deviceIndex={deviceIndex}
    />
  );
}

function brightnessCaps(deviceName: string, max: number, value: number): CapsPayload {
  return {
    device_name: deviceName,
    props: [imageProp({ id: "brightness", label: "Brightness", max, value })],
  };
}

function capCalls(): unknown[][] {
  return invoke.mock.calls.filter((call) => call[0] === "get_uvc_image_caps");
}

describe("UvcImagePanel latest reply", () => {
  it("an older device's caps resolving last are ignored", async () => {
    const probes: Deferred<CapsPayload>[] = [];
    invoke.mockImplementation((cmd: string) => {
      if (cmd !== "get_uvc_image_caps") throw new Error(`unexpected ${cmd}`);
      const probe = deferred<CapsPayload>();
      probes.push(probe);
      return probe.promise;
    });

    const { rerender } = render(uvcPanel("cam-a", "CamA", 0));
    rerender(uvcPanel("cam-b", "CamB", 1));
    expect(probes).toHaveLength(2);
    expect(capCalls().map((call) => call[1])).toEqual([
      { cameraId: "cam-a", deviceName: "CamA", deviceIndex: 0 },
      { cameraId: "cam-b", deviceName: "CamB", deviceIndex: 1 },
    ]);

    await act(async () => {
      probes[1]!.resolve(brightnessCaps("CamB", 255, 20));
    });
    await flush();
    expect(screen.getByText("CamB")).toBeTruthy();
    expect((screen.getByRole("slider") as HTMLInputElement).max).toBe("255");

    await act(async () => {
      probes[0]!.resolve(brightnessCaps("CamA", 100, 10));
    });
    await flush();

    expect(screen.getByText("CamB")).toBeTruthy();
    expect(screen.queryByText("CamA")).toBeNull();
    expect((screen.getByRole("slider") as HTMLInputElement).max).toBe("255");
    expect((screen.getByRole("slider") as HTMLInputElement).value).toBe("20");
  });

  it("loading stays true until the latest probe settles", async () => {
    const probes: Deferred<CapsPayload>[] = [];
    invoke.mockImplementation((cmd: string) => {
      if (cmd !== "get_uvc_image_caps") throw new Error(`unexpected ${cmd}`);
      const probe = deferred<CapsPayload>();
      probes.push(probe);
      return probe.promise;
    });

    const { rerender } = render(uvcPanel("cam-a", "CamA", 0));
    expect(screen.getByRole("button", { name: "…" })).toBeTruthy();
    expect(screen.getByText("Probing device…")).toBeTruthy();

    rerender(uvcPanel("cam-b", "CamB", 1));
    expect(probes).toHaveLength(2);

    await act(async () => {
      probes[0]!.resolve(brightnessCaps("CamA", 100, 10));
    });
    await flush();

    expect(screen.getByRole("button", { name: "…" })).toBeTruthy();
    expect(screen.getByText("Probing device…")).toBeTruthy();
    expect(screen.queryByRole("slider")).toBeNull();
    expect(screen.queryByText("CamA")).toBeNull();

    await act(async () => {
      probes[1]!.resolve(brightnessCaps("CamB", 255, 20));
    });
    await flush();

    expect(screen.getByRole("button", { name: "Refresh" })).toBeTruthy();
    expect(screen.queryByText("Probing device…")).toBeNull();
    expect(screen.getByText("CamB")).toBeTruthy();
    expect((screen.getByRole("slider") as HTMLInputElement).max).toBe("255");
  });

  it("a set_uvc_image_prop reply after a device switch does not patch the new caps", async () => {
    const probes: Deferred<CapsPayload>[] = [];
    const sets: Deferred<UvcImageProp>[] = [];
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_uvc_image_caps") {
        const probe = deferred<CapsPayload>();
        probes.push(probe);
        return probe.promise;
      }
      if (cmd === "set_uvc_image_prop") {
        const pending = deferred<UvcImageProp>();
        sets.push(pending);
        return pending.promise;
      }
      throw new Error(`unexpected ${cmd}`);
    });

    const { rerender } = render(uvcPanel("cam-a", "CamA", 0));
    await act(async () => {
      probes[0]!.resolve(brightnessCaps("CamA", 100, 10));
    });
    const slider = (await screen.findByRole("slider")) as HTMLInputElement;
    fireEvent.change(slider, { target: { value: "40" } });
    fireEvent.pointerUp(slider);
    expect(sets).toHaveLength(1);

    rerender(uvcPanel("cam-b", "CamB", 1));
    await act(async () => {
      probes[1]!.resolve(brightnessCaps("CamB", 255, 50));
    });
    await flush();
    expect((screen.getByRole("slider") as HTMLInputElement).max).toBe("255");
    expect((screen.getByRole("slider") as HTMLInputElement).value).toBe("50");

    await act(async () => {
      sets[0]!.resolve(
        imageProp({ id: "brightness", label: "Brightness", max: 100, value: 40 }),
      );
    });
    await flush();

    expect(screen.getByText("CamB")).toBeTruthy();
    expect(screen.queryByText("CamA")).toBeNull();
    expect((screen.getByRole("slider") as HTMLInputElement).max).toBe("255");
    expect((screen.getByRole("slider") as HTMLInputElement).value).toBe("50");
  });

  it("a set_uvc_image_prop error after a device switch does not reload the previous device", async () => {
    const err = { code: "DeviceBusy", message: "exclusive open", detail: null };
    const probes: Deferred<CapsPayload>[] = [];
    let rejectSet: (reason?: unknown) => void = () => {};
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_uvc_image_caps") {
        const probe = deferred<CapsPayload>();
        probes.push(probe);
        return probe.promise;
      }
      if (cmd === "set_uvc_image_prop") {
        return new Promise<UvcImageProp>((_resolve, reject) => {
          rejectSet = reject;
        });
      }
      throw new Error(`unexpected ${cmd}`);
    });

    const { rerender } = render(uvcPanel("cam-a", "CamA", 0));
    await act(async () => {
      probes[0]!.resolve(brightnessCaps("CamA", 100, 10));
    });
    const slider = (await screen.findByRole("slider")) as HTMLInputElement;
    fireEvent.pointerUp(slider);

    rerender(uvcPanel("cam-b", "CamB", 1));
    await act(async () => {
      probes[1]!.resolve(brightnessCaps("CamB", 255, 50));
    });
    await flush();
    expect(capCalls()).toHaveLength(2);

    await act(async () => {
      rejectSet(err);
    });
    await flush();

    expect(capCalls()).toHaveLength(2);
    expect(screen.queryByText(getErrorMessage(err))).toBeNull();
    expect(screen.queryByText("CamA")).toBeNull();
    expect(screen.getByText("CamB")).toBeTruthy();
    expect((screen.getByRole("slider") as HTMLInputElement).max).toBe("255");
    expect((screen.getByRole("slider") as HTMLInputElement).value).toBe("50");
  });

  it("two sets on one prop: the older reply resolving last does not rewind the value", async () => {
    const sets: Array<{ value: number } & Deferred<UvcImageProp>> = [];
    invoke.mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === "get_uvc_image_caps") {
        return Promise.resolve(brightnessCaps("LifeCam HD", 100, 10));
      }
      if (cmd !== "set_uvc_image_prop") throw new Error(`unexpected ${cmd}`);
      const value = Number(args?.value);
      const pending = deferred<UvcImageProp>();
      sets.push({ value, ...pending });
      return pending.promise;
    });

    renderPanel();
    const slider = (await screen.findByRole("slider")) as HTMLInputElement;
    fireEvent.change(slider, { target: { value: "40" } });
    fireEvent.pointerUp(slider);
    // Busy disables the range, but pointerup is not a mouse event React
    // swallows, so a second commit can still be in flight.
    fireEvent.change(slider, { target: { value: "80" } });
    fireEvent.pointerUp(slider);
    expect(sets.map((pending) => pending.value)).toEqual([40, 80]);

    await act(async () => {
      sets[1]!.resolve(imageProp({ id: "brightness", label: "Brightness", value: 81 }));
    });
    await flush();
    expect((screen.getByRole("slider") as HTMLInputElement).value).toBe("81");

    await act(async () => {
      sets[0]!.resolve(imageProp({ id: "brightness", label: "Brightness", value: 40 }));
    });
    await flush();
    expect((screen.getByRole("slider") as HTMLInputElement).value).toBe("81");
    expect(screen.getByText("81")).toBeTruthy();
    expect(screen.queryByText("40")).toBeNull();
  });

  it("an older device's caps rejecting last are ignored", async () => {
    const err = { code: "DeviceBusy", message: "exclusive open", detail: null };
    const probes: Deferred<CapsPayload>[] = [];
    invoke.mockImplementation((cmd: string) => {
      if (cmd !== "get_uvc_image_caps") throw new Error(`unexpected ${cmd}`);
      const probe = deferred<CapsPayload>();
      probes.push(probe);
      return probe.promise;
    });

    const { rerender } = render(uvcPanel("cam-a", "CamA", 0));
    rerender(uvcPanel("cam-b", "CamB", 1));
    expect(probes).toHaveLength(2);

    await act(async () => {
      probes[0]!.reject(err);
    });
    await flush();

    expect(screen.getByText("Probing device…")).toBeTruthy();
    expect(screen.queryByText(getErrorMessage(err))).toBeNull();
    expect(screen.queryByRole("slider")).toBeNull();
    expect(screen.queryByText("CamA")).toBeNull();

    await act(async () => {
      probes[1]!.resolve(brightnessCaps("CamB", 255, 20));
    });
    await flush();

    expect(screen.queryByText("Probing device…")).toBeNull();
    expect(screen.queryByText(getErrorMessage(err))).toBeNull();
    expect(screen.getByText("CamB")).toBeTruthy();
    expect((screen.getByRole("slider") as HTMLInputElement).max).toBe("255");
  });

  it("a set on property A does not drop property B's reply", async () => {
    const sets: Array<{ propId: string } & Deferred<UvcImageProp>> = [];
    invoke.mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === "get_uvc_image_caps") {
        return Promise.resolve(
          caps([
            imageProp({ id: "brightness", label: "Brightness", value: 10 }),
            imageProp({ id: "exposure", label: "Exposure", value: 25 }),
          ]),
        );
      }
      if (cmd !== "set_uvc_image_prop") throw new Error(`unexpected ${cmd}`);
      const pending = deferred<UvcImageProp>();
      sets.push({ propId: String(args?.propId), ...pending });
      return pending.promise;
    });

    renderPanel();
    const [brightnessSlider, exposureSlider] = (await screen.findAllByRole(
      "slider",
    )) as HTMLInputElement[];
    if (!brightnessSlider || !exposureSlider) throw new Error("missing sliders");

    fireEvent.change(brightnessSlider, { target: { value: "40" } });
    fireEvent.pointerUp(brightnessSlider);
    fireEvent.change(exposureSlider, { target: { value: "80" } });
    fireEvent.pointerUp(exposureSlider);
    expect(sets.map((pending) => pending.propId)).toEqual(["brightness", "exposure"]);

    await act(async () => {
      sets[0]!.resolve(imageProp({ id: "brightness", label: "Brightness", value: 41 }));
    });
    await flush();
    const slidersAfterA = (screen.getAllByRole("slider") as HTMLInputElement[]);
    expect(slidersAfterA[0]?.value).toBe("41");
    expect(slidersAfterA[1]?.value).toBe("80");

    await act(async () => {
      sets[1]!.resolve(imageProp({ id: "exposure", label: "Exposure", value: 81 }));
    });
    await flush();
    const sliders = screen.getAllByRole("slider") as HTMLInputElement[];
    expect(sliders[0]?.value).toBe("41");
    expect(sliders[1]?.value).toBe("81");
  });

  it("unmount during a caps probe or set does not set state on the late reply", async () => {
    const probe = deferred<CapsPayload>();
    const pendingSet = deferred<UvcImageProp>();
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_uvc_image_caps") return probe.promise;
      if (cmd === "set_uvc_image_prop") return pendingSet.promise;
      throw new Error(`unexpected ${cmd}`);
    });

    const first = render(uvcPanel("cam-a", "CamA", 0));
    first.unmount();
    await act(async () => {
      probe.resolve(brightnessCaps("CamA", 100, 10));
    });

    invoke.mockImplementation((cmd: string) => {
      if (cmd === "get_uvc_image_caps") {
        return Promise.resolve(brightnessCaps("CamB", 255, 20));
      }
      if (cmd === "set_uvc_image_prop") return pendingSet.promise;
      throw new Error(`unexpected ${cmd}`);
    });
    const second = render(uvcPanel("cam-b", "CamB", 1));
    const slider = (await screen.findByRole("slider")) as HTMLInputElement;
    expect(screen.getByText("CamB")).toBeTruthy();
    expect(slider.max).toBe("255");
    expect(slider.value).toBe("20");

    fireEvent.change(slider, { target: { value: "50" } });
    fireEvent.pointerUp(slider);
    second.unmount();
    await act(async () => {
      pendingSet.resolve(imageProp({ id: "brightness", label: "Brightness", max: 255, value: 50 }));
    });

    render(uvcPanel("cam-b", "CamB", 1));
    const remounted = (await screen.findByRole("slider")) as HTMLInputElement;
    expect(screen.getByText("CamB")).toBeTruthy();
    expect(remounted.value).toBe("20");
  });
});
