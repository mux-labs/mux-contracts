import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { Address, Keypair, nativeToScVal, scValToNative, xdr } from "@stellar/stellar-sdk";

const directory = dirname(fileURLToPath(import.meta.url));
const source = readFileSync(join(directory, "session-key-usage.ts"), "utf8");

const { calls, mocks } = vi.hoisted(() => {
  const calls: string[] = [];
  return {
    calls,
    mocks: {
      getAccount: vi.fn(async (publicKey: string) => {
        calls.push(`getAccount:${publicKey}`);
        return { accountId: () => publicKey, sequenceNumber: () => "0" };
      }),
      simulateTransaction: vi.fn(async () => {
        calls.push("simulateTransaction");
        return { result: { retval: nativeToScVal(1, { type: "u64" }) } };
      }),
      sendTransaction: vi.fn(async () => {
        calls.push("sendTransaction");
        return { status: "PENDING", hash: "deadbeef" };
      }),
      getTransaction: vi.fn(async () => {
        calls.push("getTransaction");
        return { status: "SUCCESS", returnValue: nativeToScVal(1, { type: "u64" }) };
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
        isSimulationError: () => false,
        GetTransactionStatus: { NOT_FOUND: "NOT_FOUND", SUCCESS: "SUCCESS" },
      },
      assembleTransaction: (tx: unknown) => ({ build: () => tx }),
    },
  };
});

const ENV_KEYS = ["ACCOUNT_CONTRACT", "TARGET_CONTRACT", "SOROBAN_NETWORK"] as const;
const savedEnv: Record<string, string | undefined> = {};

function setValidEnv(): void {
  process.env.ACCOUNT_CONTRACT = Address.fromString(Keypair.random().publicKey()).toString();
  process.env.TARGET_CONTRACT = Address.fromString(Keypair.random().publicKey()).toString();
  process.env.SOROBAN_NETWORK = "testnet";
}

describe("session-key-usage example", () => {
  it("uses the first signer as the transaction source and fee payer", () => {
    expect(source).toContain("async function invoke(");
    expect(source).toContain("const source = signers[0];");
    expect(source).toContain("server.getAccount(source.publicKey())");
    expect(source).toContain("new TransactionBuilder(sourceAccount");
  });

  it("signs with every signer so each require_auth is satisfied", () => {
    expect(source).toContain("for (const signer of signers)");
    expect(source).toContain("prepared.sign(signer)");
  });

  it("keeps the relayer as source on sponsored calls while the session key only authorizes", () => {
    expect(source).toContain("execute_with_session_sponsored");
    expect(source).toContain("[relayer, sessionKey]");
  });

  it("submits direct session calls with the session key as its own source", () => {
    expect(source).toContain("execute_with_session");
    expect(source).toContain("[sessionKey]");
  });

  it("fails closed on simulation, submission, and on-chain errors", () => {
    expect(source).toContain("simulation failed");
    expect(source).toContain("submission failed");
    expect(source).toContain("failed on-chain");
  });
});

describe("session-key-usage executeSponsored", () => {
  beforeEach(() => {
    for (const key of ENV_KEYS) savedEnv[key] = process.env[key];
    calls.length = 0;
    for (const mock of Object.values(mocks)) mock.mockClear();
    vi.spyOn(console, "log").mockImplementation(() => {});
    vi.spyOn(console, "error").mockImplementation(() => {});
    setValidEnv();
  });

  afterEach(() => {
    for (const key of ENV_KEYS) {
      if (savedEnv[key] === undefined) delete process.env[key];
      else process.env[key] = savedEnv[key];
    }
    vi.restoreAllMocks();
  });

  it("documents that the relayer pays while the session key still authorizes", () => {
    expect(source).toContain("The relayer submits the call and pays the fee; the session key still");
    expect(source).toContain("Sponsorship never widens what a session key may do.");
  });

  it("submits the sponsored call with the relayer as fee source and the session key as signer", async () => {
    vi.resetModules();
    const { executeSponsored } = await import("./session-key-usage");

    const relayer = Keypair.random();
    const sessionKey = Keypair.random();
    const target = Address.fromString(Keypair.random().publicKey());

    await executeSponsored(relayer, sessionKey, target, "pay", [], 3n);

    // The relayer is the transaction source (pays the fee) and the session key
    // is still a required signer, so sponsorship never widens its authority.
    expect(calls[0]).toBe(`getAccount:${relayer.publicKey()}`);
    expect(calls).toContain("simulateTransaction");
    expect(calls).toContain("sendTransaction");
    expect(calls).toContain("getTransaction");
  });

  it("fails closed when the sponsored call is rejected on-chain", async () => {
    vi.resetModules();
    mocks.getTransaction.mockResolvedValueOnce({ status: "FAILED" } as never);
    const { executeSponsored } = await import("./session-key-usage");

    const relayer = Keypair.random();
    const sessionKey = Keypair.random();
    const target = Address.fromString(Keypair.random().publicKey());

    await expect(
      executeSponsored(relayer, sessionKey, target, "pay", [], 3n)
    ).rejects.toThrow(/failed on-chain/);
  });
});

describe("session-key-usage allowRelayer (#1345)", () => {
  beforeEach(() => {
    for (const key of ENV_KEYS) savedEnv[key] = process.env[key];
    calls.length = 0;
    for (const mock of Object.values(mocks)) mock.mockClear();
    vi.spyOn(console, "log").mockImplementation(() => {});
    vi.spyOn(console, "error").mockImplementation(() => {});
    setValidEnv();
  });

  afterEach(() => {
    for (const key of ENV_KEYS) {
      if (savedEnv[key] === undefined) delete process.env[key];
      else process.env[key] = savedEnv[key];
    }
    vi.restoreAllMocks();
  });

  function invokedCall(): { method: string; args: unknown[] } {
    const tx = mocks.simulateTransaction.mock.calls[0][0] as unknown as {
      operations: Array<{ func: xdr.HostFunction }>;
    };
    const invoke = tx.operations[0].func.invokeContract();
    return {
      method: invoke.functionName().toString(),
      args: invoke.args().map((arg) => scValToNative(arg)),
    };
  }

  it("owner signs and pays a set_sponsor(relayer, true) call", async () => {
    vi.resetModules();
    const { allowRelayer } = await import("./session-key-usage");

    const owner = Keypair.random();
    const relayer = Address.fromString(Keypair.random().publicKey());

    await allowRelayer(owner, relayer);

    // The owner is the transaction source (only the owner may allowlist).
    expect(calls[0]).toBe(`getAccount:${owner.publicKey()}`);
    expect(calls).toContain("sendTransaction");
    expect(invokedCall()).toEqual({
      method: "set_sponsor",
      args: [relayer.toString(), true],
    });
  });

  it("fails closed when the allowlist call is rejected on-chain", async () => {
    vi.resetModules();
    mocks.getTransaction.mockResolvedValueOnce({ status: "FAILED" } as never);
    const { allowRelayer } = await import("./session-key-usage");

    await expect(
      allowRelayer(Keypair.random(), Address.fromString(Keypair.random().publicKey()))
    ).rejects.toThrow(/set_sponsor failed on-chain/);
  });
});
