import { describe, expect, it } from "vitest";
import { getErrorMessage } from "./error-message";

describe("getErrorMessage", () => {
  it("reads message from an AppErrorDto object", () => {
    expect(
      getErrorMessage({
        code: "SerialError",
        message: "Failed to open COM3",
        detail: null,
      }),
    ).toBe("Failed to open COM3");
  });

  it("reads Error.message", () => {
    expect(getErrorMessage(new Error("port busy"))).toBe("port busy");
  });

  it("returns a string unchanged", () => {
    expect(getErrorMessage("Discovery is already running")).toBe(
      "Discovery is already running",
    );
  });

  it("does not stringify unknown objects as [object Object]", () => {
    expect(getErrorMessage({ foo: 1 })).toBe("Unknown error");
    expect(getErrorMessage({ code: "Internal" })).toBe("Unknown error");
    expect(getErrorMessage(null)).toBe("Unknown error");
    expect(getErrorMessage(undefined)).toBe("Unknown error");
  });
});
