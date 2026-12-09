import { describe, expect, it } from "vitest";
import { isPopoutView } from "./popout-view";

describe("isPopoutView", () => {
  it("is true only for view=popout", () => {
    expect(isPopoutView("?view=popout")).toBe(true);
    expect(isPopoutView("view=popout")).toBe(true);
    expect(isPopoutView("")).toBe(false);
    expect(isPopoutView("?view=main")).toBe(false);
    expect(isPopoutView("?view=popoutx")).toBe(false);
    expect(isPopoutView("?camera=popout")).toBe(false);
    expect(isPopoutView("?view=Popout")).toBe(false);
  });
});
