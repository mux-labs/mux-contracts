/**
 * permissions-invoke buildAndSubmit tests.
 *
 * Pins the documented contract: a build/simulate/submit/poll cycle reports
 * its outcome to the caller and never swallows a failure, so main() can
 * abort and exit non-zero (issue #966).
 */
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { Keypair } from "@stellar/stellar-sdk";

const { mocks } = vi.hoisted(() => ({
  mocks: {
    getAccount: vi.fn(),
    simulateTransaction: vi.fn(),
    sendTransaction: vi.fn(),
    getTransaction: vi.fn(),
    sign: vi.fn(),
  },
}));

vi.mock("@stellar/stellar-sdk", async () => {
  const actual = await vi.importActual<typeof import("@stellar/stellar-sdk")>("@stellar/stellar-sdk");
  class FakeServer {
    getAccount = mocks.getAccount;
    simulateTransaction = mocks.simulateTransaction;
    sendTransaction = mocks.sendTransaction;
    getTransaction = mocks.getTransaction;
  }
  class FakeBuilder {
    addOperation() {
      return this;
    }
    build() {
      return { sign: mocks.sign };
    }
  }
  return {
    ...actual,
    TransactionBuilder: FakeBuilder,
    Operation: { ...actual.Operation, invokeHostFunction: vi.fn(() => ({})) },
    rpc: { ...actual.rpc, SorobanRpc: { Server: FakeServer }, Server: FakeServer },
  };
});

const ENV_KEYS = ["SERVER_SECRET_KEY", "PERMISSIONS_CONTRACT", "SOROBAN_NETWORK"] as const;
const savedEnv: Record<string, string | undefined> = {};

type Mod = typeof import("./permissions-invoke");
let buildAndSubmit: Mod["buildAndSubmit"];

beforeAll(async () => {
  for (const key of ENV_KEYS) savedEnv[key] = process.env[key];
  process.env.SERVER_SECRET_KEY = Keypair.random().secret();
  process.env.PERMISSIONS_CONTRACT = "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
  process.env.SOROBAN_NETWORK = "testnet";
  ({ buildAndSubmit } = await import("./permissions-invoke"));
});

afterAll(() => {
  for (const key of ENV_KEYS) {
    if (savedEnv[key] === undefined) delete process.env[key];
    else process.env[key] = savedEnv[key];
  }
});

describe("permissions-invoke buildAndSubmit", () => {
  beforeEach(() => {
    for (const m of Object.values(mocks)) m.mockReset();
    mocks.getAccount.mockResolvedValue({});
    mocks.simulateTransaction.mockResolvedValue({});
    mocks.sendTransaction.mockResolvedValue({ hash: "abc" });
    vi.spyOn(console, "log").mockImplementation(() => {});
    vi.spyOn(console, "error").mockImplementation(() => {});
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it("reports success with the confirmed ledger", async () => {
    mocks.getTransaction.mockResolvedValue({ status: "SUCCESS", ledger: 42 });
    await expect(buildAndSubmit("initialize", [])).resolves.toEqual({ ok: true, ledger: 42 });
    expect(mocks.sign).toHaveBeenCalledTimes(1);
    expect(mocks.sendTransaction).toHaveBeenCalledTimes(1);
  });

  it("reports a simulation failure to the caller without signing or submitting", async () => {
    mocks.simulateTransaction.mockResolvedValue({ error: "AlreadyInitialized" });
    const result = await buildAndSubmit("initialize", []);
    expect(result).toEqual({ ok: false, reason: "simulation failed: AlreadyInitialized" });
    expect(mocks.sign).not.toHaveBeenCalled();
    expect(mocks.sendTransaction).not.toHaveBeenCalled();
  });

  it("reports an on-chain FAILED status to the caller instead of swallowing it", async () => {
    mocks.getTransaction.mockResolvedValue({ status: "FAILED", resultXdr: "xdr-blob" });
    await expect(buildAndSubmit("grant_role", [])).resolves.toEqual({
      ok: false,
      reason: "transaction FAILED: xdr-blob",
    });
  });

  it("reports a confirmation timeout to the caller after bounded polling", async () => {
    vi.useFakeTimers();
    mocks.getTransaction.mockResolvedValue({ status: "NOT_FOUND" });
    const pending = buildAndSubmit("revoke_role", []);
    await vi.advanceTimersByTimeAsync(31_000);
    await expect(pending).resolves.toEqual({
      ok: false,
      reason: "timed out waiting for confirmation",
    });
    expect(mocks.getTransaction).toHaveBeenCalledTimes(30);
  });

  it("propagates an RPC exception rather than converting it into success", async () => {
    mocks.getAccount.mockRejectedValue(new Error("rpc down"));
    await expect(buildAndSubmit("initialize", [])).rejects.toThrow("rpc down");
  });
});
