import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const directory = dirname(fileURLToPath(import.meta.url));
const source = readFileSync(join(directory, "session-key-usage.ts"), "utf8");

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
