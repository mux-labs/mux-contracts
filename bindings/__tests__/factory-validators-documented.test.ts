/**
 * Pins the documented behavior of `validateFactoryMetadata` and
 * `validateGetAccountsBounds` in the generated factory bindings (#1330, #1331).
 */

import {
  FACTORY_MAX_VERSION_LENGTH,
  FACTORY_MAX_DESCRIPTION_LENGTH,
  FACTORY_MAX_AUTHOR_LENGTH,
  validateFactoryMetadata,
  validateGetAccountsBounds,
} from "../src/generated/mux-account-factory";
import {
  FactoryBoundsError,
  FactoryBoundsErrorCode,
  MAX_ACCOUNTS_PAGE_SIZE,
} from "../src/factory-events";

describe("validateFactoryMetadata (#1330)", () => {
  const ok = (n: number) => "a".repeat(n);

  it("accepts every field exactly at its maximum length", () => {
    expect(() =>
      validateFactoryMetadata(
        ok(FACTORY_MAX_VERSION_LENGTH),
        ok(FACTORY_MAX_DESCRIPTION_LENGTH),
        ok(FACTORY_MAX_AUTHOR_LENGTH)
      )
    ).not.toThrow();
  });

  it("accepts empty fields", () => {
    expect(() => validateFactoryMetadata("", "", "")).not.toThrow();
  });

  it("throws MetadataTooLarge when version exceeds its limit", () => {
    expect(() =>
      validateFactoryMetadata(ok(FACTORY_MAX_VERSION_LENGTH + 1), "", "")
    ).toThrow(/^MetadataTooLarge: version length/);
  });

  it("throws MetadataTooLarge when description exceeds its limit", () => {
    expect(() =>
      validateFactoryMetadata("", ok(FACTORY_MAX_DESCRIPTION_LENGTH + 1), "")
    ).toThrow(/^MetadataTooLarge: description length/);
  });

  it("throws MetadataTooLarge when author exceeds its limit", () => {
    expect(() =>
      validateFactoryMetadata("", "", ok(FACTORY_MAX_AUTHOR_LENGTH + 1))
    ).toThrow(/^MetadataTooLarge: author length/);
  });

  it("reports the offending length and the maximum", () => {
    expect(() =>
      validateFactoryMetadata(ok(FACTORY_MAX_VERSION_LENGTH + 5), "", "")
    ).toThrow(
      `(${FACTORY_MAX_VERSION_LENGTH + 5}) exceeds maximum of ${FACTORY_MAX_VERSION_LENGTH}`
    );
  });
});

describe("validateGetAccountsBounds (#1331)", () => {
  function codeOf(offset: number, limit: number): string | undefined {
    try {
      validateGetAccountsBounds(offset, limit);
      return undefined;
    } catch (err) {
      expect(err).toBeInstanceOf(FactoryBoundsError);
      return (err as FactoryBoundsError).code;
    }
  }

  it("accepts in-range bounds, including the shared maximum page size", () => {
    expect(codeOf(0, 1)).toBeUndefined();
    expect(codeOf(10, MAX_ACCOUNTS_PAGE_SIZE)).toBeUndefined();
  });

  it("rejects a negative or non-integer offset with InvalidOffset", () => {
    expect(codeOf(-1, 1)).toBe(FactoryBoundsErrorCode.InvalidOffset);
    expect(codeOf(1.5, 1)).toBe(FactoryBoundsErrorCode.InvalidOffset);
  });

  it("rejects a non-positive or non-integer limit with InvalidLimit", () => {
    expect(codeOf(0, 0)).toBe(FactoryBoundsErrorCode.InvalidLimit);
    expect(codeOf(0, -3)).toBe(FactoryBoundsErrorCode.InvalidLimit);
    expect(codeOf(0, 2.5)).toBe(FactoryBoundsErrorCode.InvalidLimit);
  });

  it("rejects a limit above MAX_ACCOUNTS_PAGE_SIZE with LimitTooLarge", () => {
    expect(codeOf(0, MAX_ACCOUNTS_PAGE_SIZE + 1)).toBe(
      FactoryBoundsErrorCode.LimitTooLarge
    );
  });
});
