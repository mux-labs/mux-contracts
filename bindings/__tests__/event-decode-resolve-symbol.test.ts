import { resolveSymbol, SYMBOL_SHORT_MAX_LENGTH } from "../src/event-decode";

describe("resolveSymbol — documented behavior (#1328)", () => {
  it("accepts a plain string or {symbol}/{sym} object shapes", () => {
    expect(resolveSymbol("transfer")).toBe("transfer");
    expect(resolveSymbol({ symbol: "approve" })).toBe("approve");
    expect(resolveSymbol({ sym: "burn" })).toBe("burn");
  });

  it("returns null when the value exceeds the 8-character symbol_short limit", () => {
    const oversized = "a".repeat(SYMBOL_SHORT_MAX_LENGTH + 1);
    expect(oversized.length).toBe(9);
    expect(resolveSymbol(oversized)).toBeNull();
    expect(resolveSymbol({ symbol: oversized })).toBeNull();
    expect(resolveSymbol({ sym: oversized })).toBeNull();
  });
});
