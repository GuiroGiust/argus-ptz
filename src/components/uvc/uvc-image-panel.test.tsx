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
