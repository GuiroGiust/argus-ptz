import { describe, expect, it } from "vitest";
import tailwindConfig from "../../tailwind.config.js?raw";

export function findVarColorEntries(
  source: string,
): { key: string; value: string }[] {
  const entries: { key: string; value: string }[] = [];
  for (const rawLine of source.split("\n")) {
    const line = rawLine.replace(/\/\/.*$/, "");
    const re = /(?:(["']?)([\w-]+)\1\s*:\s*)?(["'])([^"']*var\(--[^"']*)\3/g;
    for (const match of line.matchAll(re)) {
      const key = match[2] ?? "unknown";
      const value = match[4];
      entries.push({ key, value });
    }
  }
  return entries;
}

export function missingAlphaValue(
  entries: { key: string; value: string }[],
): { key: string; value: string }[] {
  return entries.filter((entry) => !entry.value.includes("<alpha-value>"));
}

describe("tailwind theme color alpha", () => {
  const entries = findVarColorEntries(tailwindConfig);

  it("tailwind.config.js has at least one var(--...) color entry", () => {
    expect(entries.length).toBeGreaterThan(0);
  });

  it("every var(--...) color in tailwind.config.js includes <alpha-value>", () => {
    const offenders = missingAlphaValue(entries);
    expect(
      offenders,
      offenders
        .map(
          ({ key, value }) =>
            `${key}: "${value}" is missing <alpha-value>; wrap it as color-mix(in srgb, var(--x) calc(<alpha-value> * 100%), transparent)`,
        )
        .join("\n"),
    ).toEqual([]);
  });

  it("flags bare var(--...) values and accepts wrapped ones", () => {
    const snippet = `
      export default {
        theme: {
          extend: {
            colors: {
              primary: "var(--bg-primary)",
              secondary: "color-mix(in srgb, var(--bg-secondary) calc(<alpha-value> * 100%), transparent)",
            },
          },
        },
      };
    `;
    const found = findVarColorEntries(snippet);
    expect(found).toEqual([
      { key: "primary", value: "var(--bg-primary)" },
      {
        key: "secondary",
        value:
          "color-mix(in srgb, var(--bg-secondary) calc(<alpha-value> * 100%), transparent)",
      },
    ]);
    expect(missingAlphaValue(found)).toEqual([
      { key: "primary", value: "var(--bg-primary)" },
    ]);
  });
});
