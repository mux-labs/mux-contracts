import { U64_MAX, resolveU64 } from "../src/event-decode";

describe("U64_MAX", () => {
  it("is the inclusive upper bound of the unsigned 64-bit range", () => {
    // Documented behavior: inclusive upper bound of the unsigned 64-bit range.
    expect(U64_MAX).toBe((1n << 64n) - 1n);
    expect(U64_MAX).toBe(18446744073709551615n);

    // Boundary behavior: the max value is accepted, one above is not.
    expect(resolveU64(U64_MAX.toString())).toBe(U64_MAX.toString());
    expect(resolveU64((U64_MAX + 1n).toString())).toBeNull();
  });
});
