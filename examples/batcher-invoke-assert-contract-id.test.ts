/**
 * Behavioral test for `assertContractId` in batcher-invoke.ts (#1340).
 *
 * The example is a top-level script (it reads env vars and talks to RPC on
 * import), so the helper is lifted out of the source verbatim and evaluated
 * in isolation with the real `Address` and stubbed `console` / `process`.
 * Changing the helper's documented behavior — accept only well-formed
 * contract StrKeys (C...), otherwise `console.error` + `process.exit(1)` —
 * fails this test.
 */

import { describe, it, expect, vi } from "vitest";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { Address, Keypair, StrKey } from "@stellar/stellar-sdk";

const directory = dirname(fileURLToPath(import.meta.url));
const source = readFileSync(join(directory, "batcher-invoke.ts"), "utf8");

const SIGNATURE =
  "function assertContractId(name: string, value: string | undefined): string {";

class ExitCalled extends Error {
  constructor(readonly code: number | undefined) {
    super(`process.exit(${code})`);
  }
}

function loadAssertContractId() {
  const start = source.indexOf(SIGNATURE);
  expect(start, "assertContractId signature changed").toBeGreaterThanOrEqual(0);
  const end = source.indexOf("\n}\n", start);
  const body = source
    .slice(start, end + 2)
    .replace(SIGNATURE, "function assertContractId(name, value) {");

  const errors: string[] = [];
  const fakeConsole = { error: vi.fn((msg: string) => errors.push(msg)) };
  const fakeProcess = {
    exit: vi.fn((code?: number) => {
      throw new ExitCalled(code);
    }),
  };
  const fn = new Function(
    "Address",
    "console",
    "process",
    `${body}\nreturn assertContractId;`
  )(Address, fakeConsole, fakeProcess) as (
    name: string,
    value: string | undefined
  ) => string;
  return { fn, errors, fakeProcess };
}

function expectExit(run: () => unknown): ExitCalled {
  try {
    run();
  } catch (error) {
    expect(error).toBeInstanceOf(ExitCalled);
    return error as ExitCalled;
  }
  throw new Error("expected process.exit to be called");
}

const VALID_CONTRACT = StrKey.encodeContract(Buffer.alloc(32, 7));

describe("batcher-invoke assertContractId (#1340)", () => {
  it("returns a well-formed contract StrKey unchanged", () => {
    const { fn, fakeProcess } = loadAssertContractId();
    expect(fn("BATCHER_CONTRACT_ID", VALID_CONTRACT)).toBe(VALID_CONTRACT);
    expect(fakeProcess.exit).not.toHaveBeenCalled();
  });

  it.each([undefined, ""])("exits(1) when the variable is missing (%s)", (value) => {
    const { fn, errors } = loadAssertContractId();
    expect(expectExit(() => fn("BATCHER_CONTRACT_ID", value)).code).toBe(1);
    expect(errors).toEqual(["BATCHER_CONTRACT_ID is required"]);
  });

  it("exits(1) on a malformed StrKey instead of leaking an SDK stack trace", () => {
    const { fn, errors } = loadAssertContractId();
    expect(expectExit(() => fn("TARGET_CONTRACT_ID", "CNOTAREALKEY")).code).toBe(1);
    expect(errors).toEqual([
      "Invalid TARGET_CONTRACT_ID: CNOTAREALKEY is not a valid contract address (C... StrKey)",
    ]);
  });

  it("exits(1) on a valid account address (G...) that is not a contract", () => {
    const { fn, errors } = loadAssertContractId();
    const account = Keypair.random().publicKey();
    expect(expectExit(() => fn("TARGET_CONTRACT_ID", account)).code).toBe(1);
    expect(errors[0]).toContain(`${account} is not a valid contract address`);
  });
});
