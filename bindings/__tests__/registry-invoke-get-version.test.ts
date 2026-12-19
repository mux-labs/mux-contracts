/**
 * Tests for registry-invoke `getContractVersion` (#1334).
 *
 * Documented behavior: "Read the version of a registered contract. Uses
 * simulation (no fee)." The generated client is stubbed so no network access
 * is required; only the simulate-backed `getVersion` read exists on the stub,
 * so any attempt to submit a fee-paying transaction would fail the test.
 */

import { vi } from "vitest";
import { Keypair } from "@stellar/stellar-sdk";

const { getVersionMock, clientCtorMock } = vi.hoisted(() => ({
  getVersionMock: vi.fn(),
  clientCtorMock: vi.fn(),
}));

vi.mock("../src/generated/mux-registry", () => ({
  MuxRegistryClient: vi.fn((opts: unknown) => {
    clientCtorMock(opts);
    return { getVersion: getVersionMock };
  }),
}));

vi.mock("../src/network", () => ({
  getNetworkConfig: () => ({
    networkPassphrase: "Test SDF Network ; September 2015",
    rpcUrl: "https://soroban-testnet.stellar.org",
  }),
}));

import { getContractVersion } from "../src/examples/registry-invoke";

const CONTRACT_ID = "CMUXREGISTRY000000000000000000000000000000000000000000AA";

describe("registry-invoke example — getContractVersion (#1334)", () => {
  beforeEach(() => {
    getVersionMock.mockReset();
    clientCtorMock.mockReset();
  });

  it("returns the version string read for the named contract", async () => {
    getVersionMock.mockResolvedValue("1.2.3");

    await expect(getContractVersion(CONTRACT_ID, "account")).resolves.toBe("1.2.3");
    expect(getVersionMock).toHaveBeenCalledTimes(1);
    expect(getVersionMock.mock.calls[0][1]).toBe("account");
  });

  it("targets the given registry contract on the active network", async () => {
    getVersionMock.mockResolvedValue("1.0.0");

    await getContractVersion(CONTRACT_ID, "account");
    expect(clientCtorMock).toHaveBeenCalledWith({
      contractId: CONTRACT_ID,
      networkPassphrase: "Test SDF Network ; September 2015",
      rpcUrl: "https://soroban-testnet.stellar.org",
    });
  });

  it("needs no funded signer: simulates with a throwaway keypair each call", async () => {
    getVersionMock.mockResolvedValue("1.0.0");

    await getContractVersion(CONTRACT_ID, "account");
    await getContractVersion(CONTRACT_ID, "account");

    const [first, second] = getVersionMock.mock.calls.map((c) => c[0]);
    expect(first).toBeInstanceOf(Keypair);
    expect(second).toBeInstanceOf(Keypair);
    expect(first.publicKey()).not.toBe(second.publicKey());
  });

  it("propagates simulation failures (e.g. unregistered name)", async () => {
    getVersionMock.mockRejectedValue(new Error("Simulation failed: NotFound"));

    await expect(getContractVersion(CONTRACT_ID, "missing")).rejects.toThrow(
      "Simulation failed: NotFound"
    );
  });
});
