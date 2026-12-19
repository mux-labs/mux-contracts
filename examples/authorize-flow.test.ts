import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { Address, Keypair } from "@stellar/stellar-sdk";

const directory = dirname(fileURLToPath(import.meta.url));
const source = readFileSync(join(directory, "authorize-flow.ts"), "utf8");

const { calls, mocks } = vi.hoisted(() => {
  const calls: string[] = [];
  return {
    calls,
    mocks: {
      registerSessionKey: vi.fn(async () => {
        calls.push("registerSessionKey");
      }),
      executeWithSession: vi.fn(async () => {
        calls.push("executeWithSession");
        return "direct-ok";
      }),
      allowRelayer: vi.fn(async () => {
        calls.push("allowRelayer");
      }),
      executeSponsored: vi.fn(async () => {
        calls.push("executeSponsored");
        return "sponsored-ok";
      }),
      revokeSessionKey: vi.fn(async () => {
        calls.push("revokeSessionKey");
      }),
      readNonce: vi.fn(async () => {
        calls.push("readNonce");
        return 7n;
      }),
    },
  };
});

vi.mock("./session-key-usage", () => mocks);

const ENV_KEYS = [
  "OWNER_SECRET_KEY",
  "SESSION_SECRET_KEY",
  "ACCOUNT_CONTRACT",
  "TARGET_CONTRACT",
  "RELAYER_SECRET_KEY",
  "AUTHORIZE_METHOD",
] as const;

const savedEnv: Record<string, string | undefined> = {};

function setValidEnv(): void {
  process.env.OWNER_SECRET_KEY = Keypair.random().secret();
  process.env.SESSION_SECRET_KEY = Keypair.random().secret();
  process.env.ACCOUNT_CONTRACT = Address.fromString(Keypair.random().publicKey()).toString();
  process.env.TARGET_CONTRACT = Address.fromString(Keypair.random().publicKey()).toString();
  process.env.RELAYER_SECRET_KEY = Keypair.random().secret();
  delete process.env.AUTHORIZE_METHOD;
}

async function runExample(): Promise<void> {
  vi.resetModules();
  await import("./authorize-flow");
  // Let the fire-and-forget `main()` promise chain settle.
  await new Promise((resolve) => setTimeout(resolve, 0));
}

describe("authorize-flow example", () => {
  beforeEach(() => {
    for (const key of ENV_KEYS) savedEnv[key] = process.env[key];
    calls.length = 0;
    for (const mock of Object.values(mocks)) mock.mockClear();
    vi.spyOn(console, "log").mockImplementation(() => {});
    vi.spyOn(console, "error").mockImplementation(() => {});
    process.exitCode = undefined;
  });

  afterEach(() => {
    for (const key of ENV_KEYS) {
      if (savedEnv[key] === undefined) delete process.env[key];
      else process.env[key] = savedEnv[key];
    }
    vi.restoreAllMocks();
    process.exitCode = undefined;
  });

  it("covers registration, direct execution, sponsorship, and revocation", () => {
    expect(source).toContain("registerSessionKey");
    expect(source).toContain("executeWithSession");
    expect(source).toContain("executeSponsored");
    expect(source).toContain("revokeSessionKey");
  });

  it("fails closed when configuration or revoked authorization is invalid", () => {
    expect(source).toContain("refusing to run without explicit configuration");
    expect(source).toContain("revoked session unexpectedly executed");
    expect(source).toContain("process.exitCode = 1");
  });

  it("runs the documented end-to-end flow in order", async () => {
    setValidEnv();
    await runExample();

    expect(calls).toEqual([
      "registerSessionKey",
      "readNonce",
      "executeWithSession",
      "allowRelayer",
      "readNonce",
      "executeSponsored",
      "revokeSessionKey",
      "readNonce",
      "executeWithSession",
    ]);
    expect(mocks.registerSessionKey).toHaveBeenCalledTimes(1);
    expect(mocks.executeWithSession).toHaveBeenCalledTimes(2);
    expect(mocks.executeSponsored).toHaveBeenCalledTimes(1);
    expect(mocks.revokeSessionKey).toHaveBeenCalledTimes(1);
    expect(process.exitCode).toBeUndefined();
  });

  it("fails closed when the revoked session key still executes", async () => {
    setValidEnv();
    mocks.executeWithSession.mockImplementation(async () => {
      calls.push("executeWithSession");
      return "unexpected-ok";
    });

    await runExample();

    expect(mocks.revokeSessionKey).toHaveBeenCalledTimes(1);
    expect(mocks.executeWithSession).toHaveBeenCalledTimes(2);
    expect(process.exitCode).toBe(1);
  });

  it("refuses to run when a required environment variable is missing", async () => {
    setValidEnv();
    delete process.env.OWNER_SECRET_KEY;

    await runExample();

    expect(mocks.registerSessionKey).not.toHaveBeenCalled();
    expect(process.exitCode).toBe(1);
  });
});
