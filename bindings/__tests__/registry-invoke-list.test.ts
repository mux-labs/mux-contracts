/**
 * Pins the documented behaviour of `listRegisteredContracts` (#1335):
 * "List all registered contract names. Uses simulation (no fee)."
 *
 * The Soroban RPC server is stubbed so no network is touched.
 */

import { Account, Keypair, SorobanRpc, StrKey } from "@stellar/stellar-sdk";
import { vi } from "vitest";
import { listRegisteredContracts } from "../src/examples/registry-invoke";

const CONTRACT_ID = StrKey.encodeContract(Buffer.alloc(32, 7));

function stubServer(simulation: unknown) {
  const proto = SorobanRpc.Server.prototype;
  const getAccount = vi
    .spyOn(proto, "getAccount")
    .mockImplementation(async (pk: string) => new Account(pk, "1"));
  const simulate = vi
    .spyOn(proto, "simulateTransaction")
    .mockResolvedValue(simulation as never);
  const send = vi.spyOn(proto, "sendTransaction");
  return { getAccount, simulate, send };
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("listRegisteredContracts (#1335)", () => {
  it("returns every registered contract name from a simulation", async () => {
    const names = ["mux-account", "mux-factory", "mux-registry"];
    const { simulate, send } = stubServer({
      result: { retval: { value: () => names } },
    });

    await expect(listRegisteredContracts(CONTRACT_ID)).resolves.toEqual(names);

    expect(simulate).toHaveBeenCalledTimes(1);
    // Simulation only: nothing is ever submitted, so no fee is paid.
    expect(send).not.toHaveBeenCalled();
  });

  it("invokes list_contracts on the given contract with an ephemeral source", async () => {
    const { getAccount, simulate } = stubServer({
      result: { retval: { value: () => [] } },
    });

    await listRegisteredContracts(CONTRACT_ID);

    const source = getAccount.mock.calls[0][0] as string;
    expect(StrKey.isValidEd25519PublicKey(source)).toBe(true);
    const tx = simulate.mock.calls[0][0] as unknown as {
      operations: Array<{ func: { invokeContract: () => any } }>;
    };
    const invoke = tx.operations[0].func.invokeContract();
    expect(invoke.functionName().toString()).toBe("list_contracts");
    expect(StrKey.encodeContract(invoke.contractAddress().contractId())).toBe(
      CONTRACT_ID
    );
  });

  it("returns an empty list when the simulation has no return value", async () => {
    const { send } = stubServer({ result: undefined });
    await expect(listRegisteredContracts(CONTRACT_ID)).resolves.toEqual([]);
    expect(send).not.toHaveBeenCalled();
  });

  it("rejects when the simulation fails", async () => {
    const { send } = stubServer({ error: "HostError: contract missing" });
    await expect(listRegisteredContracts(CONTRACT_ID)).rejects.toThrow(
      /Simulation failed: HostError: contract missing/
    );
    expect(send).not.toHaveBeenCalled();
  });
});
