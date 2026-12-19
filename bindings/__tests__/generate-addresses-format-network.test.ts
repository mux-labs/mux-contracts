import { describe, it, expect } from "vitest";
import { formatNetwork } from "../../scripts/generate-addresses";

/**
 * Pins `formatNetwork` (issue #1347): it formats a single network's address
 * map as TypeScript source — a `name: { ... },` object literal with one
 * quoted `key: "value",` line per contract, keys in alphabetical order.
 */
const A = "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const B = "CBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";

describe("formatNetwork", () => {
  it("emits a network object literal with indented, quoted entries", () => {
    expect(formatNetwork("testnet", { muxAccount: A }, "  ")).toBe(
      ["  testnet: {", `    muxAccount: "${A}",`, "  },"].join("\n")
    );
  });

  it("sorts contract keys alphabetically regardless of input order", () => {
    const out = formatNetwork("mainnet", { zeta: B, alpha: A }, "");
    expect(out.split("\n")).toEqual([
      "mainnet: {",
      `  alpha: "${A}",`,
      `  zeta: "${B}",`,
      "},",
    ]);
  });

  it("is deterministic for the same input", () => {
    const book = { b: B, a: A };
    expect(formatNetwork("localnet", book, "  ")).toBe(
      formatNetwork("localnet", { a: A, b: B }, "  ")
    );
  });

  it("renders an empty address map as an empty object", () => {
    expect(formatNetwork("localnet", {}, "  ")).toBe("  localnet: {\n  },");
  });

  it("renders a missing value as an empty string rather than 'undefined'", () => {
    const out = formatNetwork("testnet", { muxAccount: undefined as unknown as string }, "");
    expect(out).toContain('muxAccount: "",');
    expect(out).not.toContain("undefined");
  });

  it("produces valid TypeScript object source", () => {
    const src = `({\n${formatNetwork("testnet", { a: A, b: B }, "  ")}\n})`;
    // eslint-disable-next-line no-new-func
    const value = new Function(`return ${src};`)();
    expect(value).toEqual({ testnet: { a: A, b: B } });
  });
});
