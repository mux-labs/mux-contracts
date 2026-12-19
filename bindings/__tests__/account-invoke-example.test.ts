/**
 * Tests for the account-invoke example module (#936).
 *
 * `getOwner` must validate that the simulated `owner()` return value is a
 * well-formed Stellar address and fail loudly (naming the contract) when the
 * client returns an empty string or a malformed value. The generated client is
 * stubbed with vi.mock so no network access is required.
 */

import { vi } from "vitest";
import { Address, Keypair } from "@stellar/stellar-sdk";

const { ownerMock, initializeMock, clientCtorMock } = vi.hoisted(() => ({
  ownerMock: vi.fn(),
  initializeMock: vi.fn(),
  clientCtorMock: vi.fn(),
}));

vi.mock("../src/generated/mux-account", () => ({
  MuxAccountClient: vi.fn((opts: unknown) => {
    clientCtorMock(opts);
    return {
      owner: ownerMock,
      initialize: initializeMock,
    };
  }),
}));

import { getOwner, initializeAccount } from "../src/examples/account-invoke";

const CONTRACT_ID = "CMUXACCOUNT0000000000000000000000000000000000000000000AA";

describe("account-invoke example — getOwner (#936)", () => {
  beforeEach(() => {
    ownerMock.mockReset();
  });

  it("returns the address string unchanged for a valid address", async () => {
    const valid = Keypair.random().publicKey();
    ownerMock.mockResolvedValue(Address.fromString(valid));

    await expect(getOwner(CONTRACT_ID)).resolves.toBe(valid);
    expect(ownerMock).toHaveBeenCalledTimes(1);
  });

  it("throws a descriptive error naming the contract when the client returns an empty string", async () => {
    ownerMock.mockResolvedValue("");

    await expect(getOwner(CONTRACT_ID)).rejects.toThrow(
      `mux-account ${CONTRACT_ID} owner() returned an empty value`
    );
  });

  it("throws a descriptive error naming the contract when the client returns a malformed address", async () => {
    ownerMock.mockResolvedValue("not-a-stellar-address");

    await expect(getOwner(CONTRACT_ID)).rejects.toThrow(
      `mux-account ${CONTRACT_ID} owner() returned a value that is not a valid Stellar address: not-a-stellar-address`
    );
  });

  it("throws when the client returns a non-address object", async () => {
    ownerMock.mockResolvedValue({ garbage: true });

    await expect(getOwner(CONTRACT_ID)).rejects.toThrow(/not a valid Stellar address/);
  });

  it("reads the owner via simulation only: no fee, no signing, throwaway source", async () => {
    const valid = Keypair.random().publicKey();
    ownerMock.mockResolvedValue(Address.fromString(valid));
    clientCtorMock.mockReset();

    await getOwner(CONTRACT_ID);

    expect(clientCtorMock).toHaveBeenCalledTimes(1);
    const opts = clientCtorMock.mock.calls[0][0];
    expect(opts.contractId).toBe(CONTRACT_ID);
    expect(typeof opts.rpcUrl).toBe("string");
    expect(typeof opts.networkPassphrase).toBe("string");

    expect(ownerMock).toHaveBeenCalledTimes(1);
    const args = ownerMock.mock.calls[0];
    expect(args).toHaveLength(1);
    const source = args[0];
    expect(source).toBeInstanceOf(Keypair);
    expect(source.publicKey()).not.toBe(valid);
  });
});

describe("account-invoke example — initializeAccount (#1271)", () => {
  beforeEach(() => {
    initializeMock.mockReset();
    clientCtorMock.mockReset();
  });

  it("initializes the contract with the owner keypair as caller and owner", async () => {
    const ownerKeypair = Keypair.random();
    const ownerAddr = Address.fromString(ownerKeypair.publicKey());
    const guardians = [Address.fromString(Keypair.random().publicKey())];
    initializeMock.mockResolvedValue("tx-hash");

    await initializeAccount(CONTRACT_ID, ownerKeypair, guardians);

    expect(initializeMock).toHaveBeenCalledTimes(1);
    const [sourceKeypair, owner, passedGuardians] = initializeMock.mock.calls[0];
    expect(sourceKeypair).toBe(ownerKeypair);
    expect(String(owner)).toBe(ownerAddr.toString());
    expect(passedGuardians).toEqual(guardians);
  });

  it("builds the client for the active network's rpcUrl and passphrase", async () => {
    const ownerKeypair = Keypair.random();
    initializeMock.mockResolvedValue("tx-hash");

    await initializeAccount(CONTRACT_ID, ownerKeypair, []);

    expect(clientCtorMock).toHaveBeenCalledTimes(1);
    const opts = clientCtorMock.mock.calls[0][0];
    expect(opts.contractId).toBe(CONTRACT_ID);
    expect(typeof opts.rpcUrl).toBe("string");
    expect(typeof opts.networkPassphrase).toBe("string");
  });
});
