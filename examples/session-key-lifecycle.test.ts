import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Address, Contract, Keypair, scValToNative, xdr, nativeToScVal } from "@stellar/stellar-sdk";

/**
 * Pins the documented behaviour of the session-key flow in
 * `session-key-usage.ts`:
 *   - registerSessionKey (#1343): owner-signed grant of `methods` until
 *     `expiresAt` (Unix seconds); an empty scope list is not "fixed up"
 *     client-side, the contract's rejection surfaces as an error.
 *   - executeWithSession (#1344): the dApp calls with the session key alone.
 *   - revokeSessionKey (#1346): owner-signed revoke; later session calls fail
 *     closed.
 */

const { calls, state, mocks } = vi.hoisted(() => {
  const calls: string[] = [];
  const state: { simulationError: string | null; onChainStatus: string } = {
    simulationError: null,
    onChainStatus: "SUCCESS",
  };
  return {
    calls,
    state,
    mocks: {
      getAccount: vi.fn(async (publicKey: string) => {
        calls.push(`getAccount:${publicKey}`);
        return { accountId: () => publicKey, sequenceNumber: () => "0" };
      }),
      simulateTransaction: vi.fn(async () => {
        calls.push("simulateTransaction");
        if (state.simulationError) return { error: state.simulationError };
        return { result: { retval: undefined } };
      }),
      sendTransaction: vi.fn(async () => {
        calls.push("sendTransaction");
        return { status: "PENDING", hash: "deadbeef" };
      }),
      getTransaction: vi.fn(async () => {
        calls.push("getTransaction");
        return { status: state.onChainStatus, returnValue: undefined as unknown };
      }),
    },
  };
});

vi.mock("@stellar/stellar-sdk", async () => {
  const actual = await vi.importActual<typeof import("@stellar/stellar-sdk")>("@stellar/stellar-sdk");
  class FakeServer {
    getAccount = mocks.getAccount;
    simulateTransaction = mocks.simulateTransaction;
    sendTransaction = mocks.sendTransaction;
    getTransaction = mocks.getTransaction;
  }
  return {
    ...actual,
    rpc: {
      ...actual.rpc,
      Server: FakeServer,
      Api: {
        ...actual.rpc.Api,
        isSimulationError: (sim: { error?: string }) => typeof sim.error === "string",
        GetTransactionStatus: { NOT_FOUND: "NOT_FOUND", SUCCESS: "SUCCESS" },
      },
      assembleTransaction: (tx: unknown) => ({ build: () => tx }),
    },
  };
});

const ENV_KEYS = ["ACCOUNT_CONTRACT", "TARGET_CONTRACT", "SOROBAN_NETWORK"] as const;
const savedEnv: Record<string, string | undefined> = {};
let invoked: { method: string; args: xdr.ScVal[] }[] = [];

async function load() {
  vi.resetModules();
  return import("./session-key-usage");
}

function addr(): Address {
  return Address.fromString(Keypair.random().publicKey());
}

beforeEach(() => {
  for (const key of ENV_KEYS) savedEnv[key] = process.env[key];
  process.env.ACCOUNT_CONTRACT = addr().toString();
  process.env.TARGET_CONTRACT = addr().toString();
  process.env.SOROBAN_NETWORK = "testnet";
  calls.length = 0;
  state.simulationError = null;
  state.onChainStatus = "SUCCESS";
  invoked = [];
  const realCall = Contract.prototype.call;
  vi.spyOn(Contract.prototype, "call").mockImplementation(function (
    this: Contract,
    method: string,
    ...args: xdr.ScVal[]
  ) {
    invoked.push({ method, args });
    return realCall.call(this, method, ...args);
  });
  vi.spyOn(console, "log").mockImplementation(() => {});
});

afterEach(() => {
  for (const key of ENV_KEYS) {
    if (savedEnv[key] === undefined) delete process.env[key];
    else process.env[key] = savedEnv[key];
  }
  vi.restoreAllMocks();
});

describe("registerSessionKey", () => {
  it("submits an owner-signed grant of the methods until expiresAt (seconds)", async () => {
    const { registerSessionKey } = await load();
    const owner = Keypair.random();
    const session = addr();
    const expiresAt = 1_900_000_000;

    await registerSessionKey(owner, session, expiresAt, ["pay", "swap"]);

    expect(calls[0]).toBe(`getAccount:${owner.publicKey()}`);
    expect(invoked).toHaveLength(1);
    const { method, args } = invoked[0];
    expect(method).toBe("register_session_key");
    expect(scValToNative(args[0])).toBe(session.toString());
    expect(args[1].switch().name).toBe("scvU64");
    expect(scValToNative(args[1])).toBe(BigInt(expiresAt));
    expect(scValToNative(args[2])).toEqual([{ method: "pay" }, { method: "swap" }]);
  });

  it("does not invent a scope for an empty method list and surfaces the rejection", async () => {
    const { registerSessionKey } = await load();
    state.simulationError = "HostError: Error(Contract, #empty_scope)";

    await expect(registerSessionKey(Keypair.random(), addr(), 1_900_000_000, [])).rejects.toThrow(
      /register_session_key simulation failed/
    );
    expect(scValToNative(invoked[0].args[2])).toEqual([]);
    expect(calls).not.toContain("sendTransaction");
  });
});

describe("executeWithSession", () => {
  it("calls the target with only the session key as source and signer", async () => {
    const { executeWithSession } = await load();
    const session = Keypair.random();
    const target = addr();
    const callArgs = [nativeToScVal(5, { type: "i128" })];

    await executeWithSession(session, target, "pay", callArgs, 7n);

    expect(calls.filter((c) => c.startsWith("getAccount:"))).toEqual([
      `getAccount:${session.publicKey()}`,
    ]);
    const { method, args } = invoked[0];
    expect(method).toBe("execute_with_session");
    expect(scValToNative(args[0])).toBe(session.publicKey());
    expect(scValToNative(args[1])).toBe(target.toString());
    expect(scValToNative(args[2])).toBe("pay");
    expect(scValToNative(args[3])).toEqual([5n]);
    expect(scValToNative(args[4])).toBe(7n);
  });

  it("fails closed when the call fails on-chain", async () => {
    const { executeWithSession } = await load();
    state.onChainStatus = "FAILED";
    await expect(
      executeWithSession(Keypair.random(), addr(), "pay", [], 1n)
    ).rejects.toThrow(/execute_with_session failed on-chain/);
  });
});

describe("revokeSessionKey", () => {
  it("submits an owner-signed revoke for the session key", async () => {
    const { revokeSessionKey } = await load();
    const owner = Keypair.random();
    const session = addr();

    await revokeSessionKey(owner, session);

    expect(calls[0]).toBe(`getAccount:${owner.publicKey()}`);
    expect(invoked[0].method).toBe("revoke_session_key");
    expect(invoked[0].args.map((a) => scValToNative(a))).toEqual([session.toString()]);
    expect(calls).toContain("sendTransaction");
  });

  it("later session calls fail closed instead of silently succeeding", async () => {
    const { revokeSessionKey, executeWithSession } = await load();
    const owner = Keypair.random();
    const session = Keypair.random();
    await revokeSessionKey(owner, Address.fromString(session.publicKey()));

    state.simulationError = "HostError: session key revoked";
    calls.length = 0;
    await expect(
      executeWithSession(session, addr(), "pay", [], 2n)
    ).rejects.toThrow(/execute_with_session simulation failed/);
    expect(calls).not.toContain("sendTransaction");
  });
});
