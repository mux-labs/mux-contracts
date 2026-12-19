/**
 * Pins the documented behavior of `registerNamedWallet` and
 * `lookupNamedWallet` in the registry-invoke example (#1336, #1337).
 * The generated wallet-registry client is stubbed so no network is needed.
 */

import { vi } from "vitest";
import { Address, Keypair } from "@stellar/stellar-sdk";

const { registerWalletMock, getWalletMock } = vi.hoisted(() => ({
  registerWalletMock: vi.fn(),
  getWalletMock: vi.fn(),
}));

vi.mock("../src/generated/mux-wallet-registry", () => ({
  MuxWalletRegistryClient: vi.fn(() => ({
    registerWallet: registerWalletMock,
    getWallet: getWalletMock,
  })),
}));

import {
  registerNamedWallet,
  lookupNamedWallet,
  RegistryInvokeError,
  RegistryErrorCode,
} from "../src/examples/registry-invoke";

const CONTRACT_ID = "CMUXWALLETREGISTRY000000000000000000000000000000000000AA";

beforeEach(() => {
  registerWalletMock.mockReset();
  getWalletMock.mockReset();
});

describe("registerNamedWallet (#1336)", () => {
  it("submits with the owner role and returns an owner record", async () => {
    const owner = Keypair.random();
    const wallet = Keypair.random().publicKey();
    registerWalletMock.mockResolvedValue(undefined);

    const record = await registerNamedWallet(CONTRACT_ID, owner, "alice", wallet, {
      correlationId: "corr-1",
    });

    expect(registerWalletMock).toHaveBeenCalledTimes(1);
    const [signer, name, address, authz] = registerWalletMock.mock.calls[0];
    expect(signer).toBe(owner);
    expect(name).toBe("alice");
    expect((address as Address).toString()).toBe(wallet);
    expect(authz).toEqual({ role: "Owner", correlationId: "corr-1" });
    expect(record).toEqual({
      name: "alice",
      address: wallet,
      role: "owner",
      correlationId: "corr-1",
    });
  });

  it("propagates the contract's rejection of a non-owner caller", async () => {
    registerWalletMock.mockRejectedValue(new Error("Unauthorized"));
    await expect(
      registerNamedWallet(CONTRACT_ID, Keypair.random(), "alice", Keypair.random().publicKey(), {
        correlationId: "corr-2",
      })
    ).rejects.toThrow("Unauthorized");
  });

  it("fails closed before submitting when correlationId is blank", async () => {
    await expect(
      registerNamedWallet(CONTRACT_ID, Keypair.random(), "alice", Keypair.random().publicKey(), {
        correlationId: "  ",
      })
    ).rejects.toMatchObject({ code: RegistryErrorCode.InvalidOptions });
    expect(registerWalletMock).not.toHaveBeenCalled();
  });
});

describe("lookupNamedWallet (#1337)", () => {
  it("reads via getWallet (simulation) and echoes the caller role", async () => {
    const caller = Keypair.random();
    const wallet = Keypair.random().publicKey();
    getWalletMock.mockResolvedValue(Address.fromString(wallet));

    const record = await lookupNamedWallet(CONTRACT_ID, caller, "alice", "guardian", {
      correlationId: "corr-3",
    });

    expect(getWalletMock).toHaveBeenCalledWith(caller, "alice");
    expect(registerWalletMock).not.toHaveBeenCalled();
    expect(record).toEqual({
      name: "alice",
      address: wallet,
      role: "guardian",
      correlationId: "corr-3",
    });
  });

  it("echoes whichever role the caller declares", async () => {
    getWalletMock.mockResolvedValue(Address.fromString(Keypair.random().publicKey()));
    for (const role of ["owner", "delegate", "guardian"] as const) {
      const record = await lookupNamedWallet(CONTRACT_ID, Keypair.random(), "bob", role, {
        correlationId: `c-${role}`,
      });
      expect(record.role).toBe(role);
    }
  });

  it("fails closed before reading when options are invalid", async () => {
    await expect(
      lookupNamedWallet(CONTRACT_ID, Keypair.random(), "alice", "owner", {
        correlationId: "ok",
        idempotencyKey: " ",
      })
    ).rejects.toBeInstanceOf(RegistryInvokeError);
    expect(getWalletMock).not.toHaveBeenCalled();
  });

  it("propagates a lookup failure from the contract", async () => {
    getWalletMock.mockRejectedValue(new Error("WalletNotFound"));
    await expect(
      lookupNamedWallet(CONTRACT_ID, Keypair.random(), "ghost", "owner", {
        correlationId: "corr-4",
      })
    ).rejects.toThrow("WalletNotFound");
  });
});
