import { describe, it, expect } from "vitest";
import {
  BEGIN_SENTINEL,
  END_SENTINEL,
  buildBlock,
  spliceBlock,
} from "../../scripts/generate-addresses";

/**
 * Documented-contract tests for scripts/generate-addresses.ts:
 *  - buildBlock: "Build the full generated block (including sentinels)."
 *  - spliceBlock: "Splice the generated block into the existing file content."
 */

const C1 = "C".repeat(56);
const C2 = "D".repeat(56);

const DATA = {
  $schema: "./schema.json",
  _review: { by: "someone" },
  mainnet: { muxAccount: C2 },
  testnet: { zeta: C1, alpha: C2 },
  localnet: { muxAccount: C1 },
};

describe("buildBlock (documented contract)", () => {
  const block = buildBlock(DATA as never);
  const lines = block.split("\n");

  it("starts with BEGIN_SENTINEL and ends with END_SENTINEL", () => {
    expect(lines[0]).toBe(BEGIN_SENTINEL);
    expect(lines[lines.length - 1]).toBe(END_SENTINEL);
    expect(block.split(BEGIN_SENTINEL)).toHaveLength(2);
    expect(block.split(END_SENTINEL)).toHaveLength(2);
  });

  it("contains a full DEFAULT_ADDRESSES declaration between the sentinels", () => {
    expect(lines).toContain("export const DEFAULT_ADDRESSES = {");
    expect(lines[lines.length - 2]).toBe("};");
    expect(block).toMatch(/DO NOT EDIT/);
  });

  it("emits networks in localnet, testnet, mainnet order with sorted keys", () => {
    const iLocal = block.indexOf("  localnet: {");
    const iTest = block.indexOf("  testnet: {");
    const iMain = block.indexOf("  mainnet: {");
    expect(iLocal).toBeGreaterThan(-1);
    expect(iLocal).toBeLessThan(iTest);
    expect(iTest).toBeLessThan(iMain);
    expect(block.indexOf(`alpha: "${C2}"`)).toBeLessThan(
      block.indexOf(`zeta: "${C1}"`)
    );
  });

  it("does not emit non-network metadata keys", () => {
    expect(block).not.toContain("$schema");
    expect(block).not.toContain("_review");
  });

  it("omits a network that is absent from the input", () => {
    const partial = buildBlock({ testnet: { a: C1 } } as never);
    expect(partial).toContain("  testnet: {");
    expect(partial).not.toContain("localnet");
    expect(partial).not.toContain("mainnet");
  });
});

describe("spliceBlock (documented contract)", () => {
  const block = buildBlock(DATA as never);

  it("is idempotent: splicing the same block twice yields the same file", () => {
    const original = `// header\n${BEGIN_SENTINEL}\nold\n${END_SENTINEL}\n// footer\n`;
    const once = spliceBlock(original, block);
    expect(spliceBlock(once, block)).toBe(once);
    expect(once).toBe(`// header\n${block}\n// footer\n`);
  });

  it("leaves exactly one generated block in the output", () => {
    const out = spliceBlock(`${BEGIN_SENTINEL}\nstale\n${END_SENTINEL}`, block);
    expect(out.split(BEGIN_SENTINEL)).toHaveLength(2);
    expect(out).not.toContain("stale");
  });

  it("does not treat out-of-order sentinels as a block (falls back to prepend)", () => {
    const reversed = `${END_SENTINEL}\nkeep me\n${BEGIN_SENTINEL}\n`;
    expect(spliceBlock(reversed, block)).toBe(block + "\n\n" + reversed);
  });

  it("prepends to an empty file", () => {
    expect(spliceBlock("", block)).toBe(block + "\n\n");
  });
});
