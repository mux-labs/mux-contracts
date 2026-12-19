/**
 * Locks the documented behavior of three bindings examples (#1332, #1333,
 * #1338). Generated clients are mocked; each test asserts the client is
 * built from the active network config, the documented method is invoked
 * with the documented arguments, and failures propagate to the caller.
 */

import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { Address, Keypair } from "@stellar/stellar-sdk";

const m = vi.hoisted(() => ({
  accountCtor: vi.fn(),
  registryCtor: vi.fn(),
  owner: vi.fn(),
  setSpendLimit: vi.fn(),
  register: vi.fn(),
}));

// index.ts re-exports the committed (broken) mux-delegation client.
vi.mock("../src/generated/mux-delegation", () => ({}));
vi.mock("../src/generated/mux-account", () => ({
  MuxAccountClient: vi.fn((opts: unknown) => {
    m.accountCtor(opts);
    return { owner: m.owner, setSpendLimit: m.setSpendLimit };
  }),
}));
vi.mock("../src/generated/mux-registry", () => ({
  MuxRegistryClient: vi.fn((opts: unknown) => {
    m.registryCtor(opts);
    return { register: m.register };
  }),
}));
vi.mock("../src/generated/mux-wallet-registry", () => ({
  MuxWalletRegistryClient: vi.fn(),
}));

import { fetchAccountOwner } from "../src/examples/frontend-usage";
import { registerContractVersion } from "../src/examples/registry-invoke";
import { setSpendLimit } from "../src/examples/account-invoke";
import { NETWORK_CONFIGS } from "../src/network";

const CONTRACT_ID = "C" + "D".repeat(55);
const originalNetwork = process.env.SOROBAN_NETWORK;

beforeEach(() => {
  vi.clearAllMocks();
  process.env.SOROBAN_NETWORK = "testnet";
});

afterEach(() => {
  if (originalNetwork === undefined) delete process.env.SOROBAN_NETWORK;
  else process.env.SOROBAN_NETWORK = originalNetwork;
});

function expectClientOpts(ctor: ReturnType<typeof vi.fn>) {
  expect(ctor).toHaveBeenCalledWith({
    contractId: CONTRACT_ID,
    networkPassphrase: NETWORK_CONFIGS.testnet.networkPassphrase,
    rpcUrl: NETWORK_CONFIGS.testnet.rpcUrl,
  });
}

describe("fetchAccountOwner (#1332)", () => {
  it("builds the client from { contractId, networkPassphrase, rpcUrl } and returns owner as a string", async () => {
    const ownerKey = Keypair.random().publicKey();
    m.owner.mockResolvedValue(Address.fromString(ownerKey));

    await expect(fetchAccountOwner(CONTRACT_ID)).resolves.toBe(ownerKey);
    expectClientOpts(m.accountCtor);
  });

  it("simulates with a fresh throwaway Keypair on every call", async () => {
    m.owner.mockResolvedValue(Address.fromString(Keypair.random().publicKey()));

    await fetchAccountOwner(CONTRACT_ID);
    await fetchAccountOwner(CONTRACT_ID);

    const [first] = m.owner.mock.calls[0] as [Keypair];
    const [second] = m.owner.mock.calls[1] as [Keypair];
    expect(first).toBeInstanceOf(Keypair);
    expect(second).toBeInstanceOf(Keypair);
    expect(first.publicKey()).not.toBe(second.publicKey());
  });

  it("propagates a failed owner() query", async () => {
    m.owner.mockRejectedValue(new Error("simulation failed"));
    await expect(fetchAccountOwner(CONTRACT_ID)).rejects.toThrow("simulation failed");
  });

  it("fails before building a client when the active network is unknown", async () => {
    process.env.SOROBAN_NETWORK = "nowhere";
    await expect(fetchAccountOwner(CONTRACT_ID)).rejects.toThrow(/Network "nowhere" not found/);
    expect(m.accountCtor).not.toHaveBeenCalled();
  });
});

describe("registerContractVersion (#1333)", () => {
  it("registers name/version signed by the admin keypair", async () => {
    const admin = Keypair.random();
    m.register.mockResolvedValue(undefined);

    await expect(
      registerContractVersion(CONTRACT_ID, admin, "account", "1.0.0")
    ).resolves.toBeUndefined();

    expectClientOpts(m.registryCtor);
    expect(m.register).toHaveBeenCalledTimes(1);
    expect(m.register).toHaveBeenCalledWith(admin, "account", "1.0.0");
  });

  it("propagates the contract's rejection when the caller is not the admin", async () => {
    m.register.mockRejectedValue(new Error("Unauthorized"));
    await expect(
      registerContractVersion(CONTRACT_ID, Keypair.random(), "account", "1.0.0")
    ).rejects.toThrow("Unauthorized");
  });
});

describe("setSpendLimit (#1338)", () => {
  it("sets the limit for the given asset, amount and period, signed by the owner", async () => {
    const owner = Keypair.random();
    const asset = Address.fromString(Keypair.random().publicKey());
    m.setSpendLimit.mockResolvedValue(undefined);

    await expect(
      setSpendLimit(CONTRACT_ID, owner, asset, 1_000_000n, 17_280)
    ).resolves.toBeUndefined();

    expectClientOpts(m.accountCtor);
    expect(m.setSpendLimit).toHaveBeenCalledWith(owner, asset, 1_000_000n, 17_280);
  });

  it("propagates a contract error", async () => {
    m.setSpendLimit.mockRejectedValue(new Error("NotOwner"));
    await expect(
      setSpendLimit(
        CONTRACT_ID,
        Keypair.random(),
        Address.fromString(Keypair.random().publicKey()),
        1n,
        1
      )
    ).rejects.toThrow("NotOwner");
  });
});
