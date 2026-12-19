import {
  BATCHER_CONTRACT_TAG,
  BATCHER_EVENT_DECODE_ERROR_CODES,
  BATCHER_EVENT_TOPICS,
  BatcherEventDecodeError,
  correlateBatcherEvents,
  decodeBatcherEvent,
  decodeBatcherEvents,
  decodeBatchOutcome,
  decodeBatcherFeeEvent,
  parseBatcherEvent,
  type BatcherEvent,
  type BatcherEventDecodeErrorCode,
  type BatcherRawEvent,
} from "../src/batcher-events";
import { makeRawEvent } from "./event-fixtures";

describe("BATCHER_CONTRACT_TAG", () => {
  it("equals 'mux_bat'", () => {
    expect(BATCHER_CONTRACT_TAG).toBe("mux_bat");
  });
});

describe("BATCHER_EVENT_TOPICS", () => {
  it("contains all documented actions", () => {
    expect(BATCHER_EVENT_TOPICS.init).toBe("init");
    expect(BATCHER_EVENT_TOPICS.bat_start).toBe("bat_start");
    expect(BATCHER_EVENT_TOPICS.executed).toBe("executed");
    expect(BATCHER_EVENT_TOPICS.bat_ok).toBe("bat_ok");
    expect(BATCHER_EVENT_TOPICS.bat_abort).toBe("bat_abort");
    expect(BATCHER_EVENT_TOPICS.sim_done).toBe("sim_done");
  });

  it("all topic values are valid Soroban action names", () => {
    for (const v of Object.values(BATCHER_EVENT_TOPICS)) {
      expect(typeof v).toBe("string");
      expect(v.length).toBeGreaterThan(0);
    }
  });
});

describe("parseBatcherEvent — init", () => {
  it("parses init event", () => {
    const event = makeRawEvent(BATCHER_CONTRACT_TAG, BATCHER_EVENT_TOPICS.init, [ADMIN]);
    const result = parseBatcherEvent(event);
    expect(result).not.toBeNull();
    expect(result?.action).toBe("init");
    expect((result as any)?.admin).toBe(ADMIN);
  });
});

describe("parseBatcherEvent — bat_start", () => {
  it("parses bat_start event", () => {
    const event = makeRawEvent(BATCHER_CONTRACT_TAG, BATCHER_EVENT_TOPICS.bat_start, [
      CALLER,
      OP_COUNT,
    ]);
    const result = parseBatcherEvent(event);
    expect(result).not.toBeNull();
    expect(result?.action).toBe("bat_start");
    expect((result as any)?.caller).toBe(CALLER);
  });
});

describe("parseBatcherEvent — executed", () => {
  it("parses executed event", () => {
    const event = makeRawEvent(BATCHER_CONTRACT_TAG, BATCHER_EVENT_TOPICS.executed, [
      CALLER,
      SUCCESS_COUNT,
      FAILURE_COUNT,
    ]);
    const result = parseBatcherEvent(event);
    expect(result).not.toBeNull();
    expect(result?.action).toBe("executed");
  });
});

describe("parseBatcherEvent — bat_ok", () => {
  it("parses bat_ok event", () => {
    const event = makeRawEvent(BATCHER_CONTRACT_TAG, BATCHER_EVENT_TOPICS.bat_ok, [
      CALLER,
      SUCCESS_COUNT,
    ]);
    const result = parseBatcherEvent(event);
    expect(result).not.toBeNull();
    expect(result?.action).toBe("bat_ok");
  });
});

describe("parseBatcherEvent — bat_abort", () => {
  it("parses bat_abort event", () => {
    const event = makeRawEvent(BATCHER_CONTRACT_TAG, BATCHER_EVENT_TOPICS.bat_abort, [CALLER]);
    const result = parseBatcherEvent(event);
    expect(result).not.toBeNull();
    expect(result?.action).toBe("bat_abort");
  });
});

describe("parseBatcherEvent — sim_done", () => {
  it("parses sim_done event", () => {
    const event = makeRawEvent(BATCHER_CONTRACT_TAG, BATCHER_EVENT_TOPICS.sim_done, [
      CALLER,
      SUCCESS_COUNT,
    ]);
    const result = parseBatcherEvent(event);
    expect(result).not.toBeNull();
    expect(result?.action).toBe("sim_done");
  });
});

describe("parseBatcherEvent — fail-closed value validation", () => {
  describe("bat_start", () => {
    it("returns null for non-numeric op count", () => {
      const event = makeRawEvent(BATCHER_CONTRACT_TAG, BATCHER_EVENT_TOPICS.bat_start, [CALLER, "abc"]);
      expect(parseBatcherEvent(event)).toBeNull();
    });

    it("returns null for negative op count", () => {
      const event = makeRawEvent(BATCHER_CONTRACT_TAG, BATCHER_EVENT_TOPICS.bat_start, [CALLER, "-1"]);
      expect(parseBatcherEvent(event)).toBeNull();
    });

    it("returns null for empty caller", () => {
      const event = makeRawEvent(BATCHER_CONTRACT_TAG, BATCHER_EVENT_TOPICS.bat_start, ["", OP_COUNT]);
      expect(parseBatcherEvent(event)).toBeNull();
    });

    it("parses valid bat_start event as control", () => {
      const event = makeRawEvent(BATCHER_CONTRACT_TAG, BATCHER_EVENT_TOPICS.bat_start, [CALLER, OP_COUNT]);
      expect(parseBatcherEvent(event)).not.toBeNull();
    });
  });

  describe("executed", () => {
    it("returns null for non-numeric success count", () => {
      const event = makeRawEvent(BATCHER_CONTRACT_TAG, BATCHER_EVENT_TOPICS.executed, [CALLER, "abc", FAILURE_COUNT]);
      expect(parseBatcherEvent(event)).toBeNull();
    });

    it("returns null for negative success count", () => {
      const event = makeRawEvent(BATCHER_CONTRACT_TAG, BATCHER_EVENT_TOPICS.executed, [CALLER, "-1", FAILURE_COUNT]);
      expect(parseBatcherEvent(event)).toBeNull();
    });

    it("returns null for empty caller", () => {
      const event = makeRawEvent(BATCHER_CONTRACT_TAG, BATCHER_EVENT_TOPICS.executed, ["", SUCCESS_COUNT, FAILURE_COUNT]);
      expect(parseBatcherEvent(event)).toBeNull();
    });

    it("parses valid executed event as control", () => {
      const event = makeRawEvent(BATCHER_CONTRACT_TAG, BATCHER_EVENT_TOPICS.executed, [CALLER, SUCCESS_COUNT, FAILURE_COUNT]);
      expect(parseBatcherEvent(event)).not.toBeNull();
    });
  });

  describe("bat_ok", () => {
    it("returns null for non-numeric success count", () => {
      const event = makeRawEvent(BATCHER_CONTRACT_TAG, BATCHER_EVENT_TOPICS.bat_ok, [CALLER, "abc"]);
      expect(parseBatcherEvent(event)).toBeNull();
    });

    it("returns null for negative success count", () => {
      const event = makeRawEvent(BATCHER_CONTRACT_TAG, BATCHER_EVENT_TOPICS.bat_ok, [CALLER, "-1"]);
      expect(parseBatcherEvent(event)).toBeNull();
    });

    it("returns null for empty caller", () => {
      const event = makeRawEvent(BATCHER_CONTRACT_TAG, BATCHER_EVENT_TOPICS.bat_ok, ["", SUCCESS_COUNT]);
      expect(parseBatcherEvent(event)).toBeNull();
    });

    it("parses valid bat_ok event as control", () => {
      const event = makeRawEvent(BATCHER_CONTRACT_TAG, BATCHER_EVENT_TOPICS.bat_ok, [CALLER, SUCCESS_COUNT]);
      expect(parseBatcherEvent(event)).not.toBeNull();
    });
  });

  describe("sim_done", () => {
    it("returns null for non-numeric success count", () => {
      const event = makeRawEvent(BATCHER_CONTRACT_TAG, BATCHER_EVENT_TOPICS.sim_done, [CALLER, "abc"]);
      expect(parseBatcherEvent(event)).toBeNull();
    });

    it("returns null for negative success count", () => {
      const event = makeRawEvent(BATCHER_CONTRACT_TAG, BATCHER_EVENT_TOPICS.sim_done, [CALLER, "-1"]);
      expect(parseBatcherEvent(event)).toBeNull();
    });

    it("returns null for empty caller", () => {
      const event = makeRawEvent(BATCHER_CONTRACT_TAG, BATCHER_EVENT_TOPICS.sim_done, ["", SUCCESS_COUNT]);
      expect(parseBatcherEvent(event)).toBeNull();
    });

    it("parses valid sim_done event as control", () => {
      const event = makeRawEvent(BATCHER_CONTRACT_TAG, BATCHER_EVENT_TOPICS.sim_done, [CALLER, SUCCESS_COUNT]);
      expect(parseBatcherEvent(event)).not.toBeNull();
    });
  });
});

// ── Strict decoder (#793) ──────────────────────────────────────────────────────

const ACCOUNT_CALLER = `G${"A".repeat(55)}`;
const TX_A = "a".repeat(64);
const TX_B = "B".repeat(64);
const TX_B_LOWER = "b".repeat(64);

function rpcEvent(
  action: unknown,
  value: unknown,
  extra: Partial<BatcherRawEvent> = {},
): BatcherRawEvent {
  return { topic: [BATCHER_CONTRACT_TAG, action], value, txHash: TX_A, ...extra };
}

function expectDecodeError(
  fn: () => unknown,
  code: BatcherEventDecodeErrorCode,
  fields: { action?: string; field?: string } = {},
): BatcherEventDecodeError {
  let caught: unknown;
  try {
    fn();
  } catch (err) {
    caught = err;
  }
  expect(caught).toBeInstanceOf(BatcherEventDecodeError);
  const err = caught as BatcherEventDecodeError;
  expect(err.name).toBe("BatcherEventDecodeError");
  expect(err.code).toBe(code);
  expect(err.message.length).toBeGreaterThan(0);
  if (fields.action !== undefined) expect(err.action).toBe(fields.action);
  if (fields.field !== undefined) expect(err.field).toBe(fields.field);
  return err;
}

describe("decodeBatcherEvent — happy paths", () => {
  it("decodes every action with typed fields and tx metadata", () => {
    const cases: Array<[string, unknown, BatcherEvent]> = [
      ["init", ADMIN, { action: "init", admin: ADMIN }],
      ["bat_start", [CALLER, 5], { action: "bat_start", caller: CALLER, opCount: "5" }],
      [
        "executed",
        [CALLER, 4, 1],
        { action: "executed", caller: CALLER, successCount: "4", failureCount: "1" },
      ],
      ["bat_ok", [CALLER, 4], { action: "bat_ok", caller: CALLER, successCount: "4" }],
      ["bat_abort", CALLER, { action: "bat_abort", caller: CALLER }],
      ["sim_done", [CALLER, 3], { action: "sim_done", caller: CALLER, successCount: "3" }],
    ];
    for (const [action, value, expected] of cases) {
      expect(decodeBatcherEvent(rpcEvent(action, value))).toEqual({
        ...expected,
        txHash: TX_A,
        correlationId: TX_A,
      });
    }
  });

  it("accepts bare scalar and single-element payloads for single-value events", () => {
    expect(decodeBatcherEvent(rpcEvent("init", ADMIN))).toMatchObject({ admin: ADMIN });
    expect(decodeBatcherEvent(rpcEvent("bat_abort", [CALLER]))).toMatchObject({ caller: CALLER });
  });

  it("accepts ScVal-style topics and payload wrappers", () => {
    const event: BatcherRawEvent = {
      topic: [{ symbol: BATCHER_CONTRACT_TAG }, { symbol: "executed" }],
      value: { vec: [{ address: CALLER }, { u32: 2 }, { u32: "0" }] },
      txHash: TX_A,
    };
    expect(decodeBatcherEvent(event)).toMatchObject({
      action: "executed",
      caller: CALLER,
      successCount: "2",
      failureCount: "0",
    });
  });

  it("accepts account (G…) callers and bigint / u32-max counts", () => {
    const decoded = decodeBatcherEvent(rpcEvent("bat_start", [ACCOUNT_CALLER, 4294967295n]));
    expect(decoded).toMatchObject({ caller: ACCOUNT_CALLER, opCount: "4294967295" });
  });

  it("carries event id, ledger, and contract id from the RPC record", () => {
    const decoded = decodeBatcherEvent(
      rpcEvent("bat_ok", [CALLER, 1], { id: "0000123-0001", ledger: 123, contractId: ADMIN }),
    );
    expect(decoded).toMatchObject({ eventId: "0000123-0001", ledger: 123, contractId: ADMIN });
  });

  it("normalises the tx hash to lowercase and lets context override it", () => {
    expect(decodeBatcherEvent(rpcEvent("bat_abort", CALLER, { txHash: TX_B })).txHash).toBe(
      TX_B_LOWER,
    );
    const decoded = decodeBatcherEvent(rpcEvent("bat_abort", CALLER), {
      txHash: TX_B,
      correlationId: "batch-42",
    });
    expect(decoded.txHash).toBe(TX_B_LOWER);
    expect(decoded.correlationId).toBe("batch-42");
  });
});

describe("decodeBatcherEvent — negative paths (fail-closed)", () => {
  it("rejects events from another contract", () => {
    expectDecodeError(
      () => decodeBatcherEvent({ topic: ["mux_pol", "init"], value: ADMIN, txHash: TX_A }),
      BATCHER_EVENT_DECODE_ERROR_CODES.NotBatcherEvent,
    );
    expectDecodeError(
      () => decodeBatcherEvent({ topic: [], value: ADMIN, txHash: TX_A }),
      BATCHER_EVENT_DECODE_ERROR_CODES.NotBatcherEvent,
    );
  });

  it("rejects wrong topic arity", () => {
    expectDecodeError(
      () => decodeBatcherEvent({ topic: [BATCHER_CONTRACT_TAG], value: ADMIN, txHash: TX_A }),
      BATCHER_EVENT_DECODE_ERROR_CODES.MalformedTopics,
    );
    expectDecodeError(
      () =>
        decodeBatcherEvent({
          topic: [BATCHER_CONTRACT_TAG, "init", "extra"],
          value: ADMIN,
          txHash: TX_A,
        }),
      BATCHER_EVENT_DECODE_ERROR_CODES.MalformedTopics,
    );
  });

  it("rejects a non-symbol action topic", () => {
    expectDecodeError(
      () => decodeBatcherEvent(rpcEvent(42, ADMIN)),
      BATCHER_EVENT_DECODE_ERROR_CODES.MalformedTopics,
    );
  });

  it("rejects undocumented actions", () => {
    expectDecodeError(
      () => decodeBatcherEvent(rpcEvent("fee_paid", [CALLER, 1])),
      BATCHER_EVENT_DECODE_ERROR_CODES.UnknownAction,
      { action: "fee_paid" },
    );
  });

  it("rejects missing or wrong-arity payloads", () => {
    for (const value of [null, undefined, [], [CALLER], [CALLER, 1, 2, 3], "not-json"]) {
      expectDecodeError(
        () => decodeBatcherEvent(rpcEvent("executed", value)),
        BATCHER_EVENT_DECODE_ERROR_CODES.MalformedPayload,
        { action: "executed" },
      );
    }
    expectDecodeError(
      () => decodeBatcherEvent(rpcEvent("init", [ADMIN, ADMIN])),
      BATCHER_EVENT_DECODE_ERROR_CODES.MalformedPayload,
    );
  });

  it("rejects corrupted addresses", () => {
    const bad: unknown[] = ["", "C123", CALLER.toLowerCase(), `M${CALLER.slice(1)}`, 7, { address: 1 }];
    for (const caller of bad) {
      expectDecodeError(
        () => decodeBatcherEvent(rpcEvent("bat_abort", [caller])),
        BATCHER_EVENT_DECODE_ERROR_CODES.InvalidAddress,
        { action: "bat_abort", field: "caller" },
      );
    }
    expectDecodeError(
      () => decodeBatcherEvent(rpcEvent("init", "garbage")),
      BATCHER_EVENT_DECODE_ERROR_CODES.InvalidAddress,
      { field: "admin" },
    );
  });

  it("rejects out-of-range or non-integer u32 values", () => {
    const bad: unknown[] = [
      -1,
      1.5,
      4294967296,
      "4294967296",
      "12abc",
      "-3",
      NaN,
      2n ** 40n,
      { u32: -1 },
      null,
    ];
    for (const count of bad) {
      expectDecodeError(
        () => decodeBatcherEvent(rpcEvent("sim_done", [CALLER, count])),
        BATCHER_EVENT_DECODE_ERROR_CODES.InvalidU32,
        { action: "sim_done", field: "successCount" },
      );
    }
    expectDecodeError(
      () => decodeBatcherEvent(rpcEvent("executed", [CALLER, 1, "x"])),
      BATCHER_EVENT_DECODE_ERROR_CODES.InvalidU32,
      { field: "failureCount" },
    );
  });

  it("requires a transaction hash for correlation", () => {
    expectDecodeError(
      () => decodeBatcherEvent({ topic: [BATCHER_CONTRACT_TAG, "bat_abort"], value: CALLER }),
      BATCHER_EVENT_DECODE_ERROR_CODES.MissingTxHash,
      { action: "bat_abort" },
    );
  });

  it("rejects malformed transaction hashes", () => {
    for (const txHash of ["abc", "g".repeat(64), `${TX_A}0`]) {
      expectDecodeError(
        () => decodeBatcherEvent(rpcEvent("bat_abort", CALLER, { txHash })),
        BATCHER_EVENT_DECODE_ERROR_CODES.InvalidTxHash,
      );
    }
  });

  it("includes event id and tx hash on errors for triage", () => {
    const err = expectDecodeError(
      () => decodeBatcherEvent(rpcEvent("bat_ok", [CALLER, "bad"], { id: "evt-9" })),
      BATCHER_EVENT_DECODE_ERROR_CODES.InvalidU32,
    );
    expect(err.eventId).toBe("evt-9");
    expect(err.txHash).toBe(TX_A);
  });

  it("parseBatcherEvent stays lenient for the same malformed inputs", () => {
    expect(
      parseBatcherEvent({ topic: [BATCHER_CONTRACT_TAG, "sim_done"], value: [CALLER, -1] }),
    ).toBeNull();
    expect(
      parseBatcherEvent({ topic: [BATCHER_CONTRACT_TAG, "bat_abort"], value: "garbage" }),
    ).toBeNull();
  });
});

describe("decodeBatcherEvents / correlateBatcherEvents", () => {
  it("skips foreign events, decodes batcher events, and groups by correlation id", () => {
    const stream: BatcherRawEvent[] = [
      rpcEvent("bat_start", [CALLER, 2]),
      { topic: ["mux_pol", "spent"], value: [CALLER, "1"], txHash: TX_A },
      rpcEvent("bat_start", [ACCOUNT_CALLER, 1], { txHash: TX_B }),
      rpcEvent("executed", [CALLER, 2, 0]),
      rpcEvent("bat_ok", [CALLER, 2]),
      rpcEvent("bat_abort", ACCOUNT_CALLER, { txHash: TX_B }),
    ];
    const decoded = decodeBatcherEvents(stream);
    expect(decoded.map((e) => e.action)).toEqual([
      "bat_start",
      "bat_start",
      "executed",
      "bat_ok",
      "bat_abort",
    ]);

    const groups = correlateBatcherEvents(decoded);
    expect([...groups.keys()]).toEqual([TX_A, TX_B_LOWER]);
    expect(groups.get(TX_A)?.map((e) => e.action)).toEqual(["bat_start", "executed", "bat_ok"]);
    expect(groups.get(TX_B_LOWER)?.map((e) => e.action)).toEqual(["bat_start", "bat_abort"]);
  });

  it("throws on the first malformed batcher event instead of dropping it", () => {
    expectDecodeError(
      () =>
        decodeBatcherEvents([rpcEvent("bat_start", [CALLER, 1]), rpcEvent("executed", [CALLER])]),
      BATCHER_EVENT_DECODE_ERROR_CODES.MalformedPayload,
    );
  });
});

// ── Stable-ABI literal-value assertions (closes #918) ─────────────────────────

describe("BATCHER_CONTRACT_TAG literal value (closes #918)", () => {
  it("equals exactly 'mux_bat'", () => {
    expect(BATCHER_CONTRACT_TAG).toBe("mux_bat");
  });
});

describe("BATCHER_EVENT_TOPICS literal values (closes #918)", () => {
  it("deep-equals the seven documented key/value pairs", () => {
    expect(BATCHER_EVENT_TOPICS).toEqual({
      init: "init",
      bat_start: "bat_start",
      executed: "executed",
      bat_ok: "bat_ok",
      bat_abort: "bat_abort",
      sim_done: "sim_done",
      fee_chg: "fee_chg",
    });
  });
});

// ── Batch outcome decoder (closes #953) ───────────────────────────────────────

describe("decodeBatchOutcome (closes #953)", () => {
  it("decodes bat_ok into a discriminated success outcome", () => {
    const outcome = decodeBatchOutcome(rpcEvent("bat_ok", [CALLER, 4]));
    expect(outcome).toEqual({
      outcome: "success",
      caller: CALLER,
      successCount: "4",
      txHash: TX_A,
      correlationId: TX_A,
    });
  });

  it("decodes bat_abort into a discriminated abort outcome", () => {
    const outcome = decodeBatchOutcome(rpcEvent("bat_abort", CALLER));
    expect(outcome).toEqual({
      outcome: "abort",
      caller: CALLER,
      txHash: TX_A,
      correlationId: TX_A,
    });
  });

  it("honours caller-supplied correlation metadata", () => {
    const outcome = decodeBatchOutcome(rpcEvent("bat_ok", [CALLER, 1]), {
      correlationId: "batch-7",
    });
    expect(outcome.correlationId).toBe("batch-7");
  });

  it("fails closed for an unknown action topic", () => {
    expectDecodeError(
      () => decodeBatchOutcome(rpcEvent("fee_paid", [CALLER, 1])),
      BATCHER_EVENT_DECODE_ERROR_CODES.UnknownAction,
      { action: "fee_paid" },
    );
  });

  it("fails closed for a malformed payload", () => {
    expectDecodeError(
      () => decodeBatchOutcome(rpcEvent("bat_ok", [CALLER])),
      BATCHER_EVENT_DECODE_ERROR_CODES.MalformedPayload,
      { action: "bat_ok" },
    );
    expectDecodeError(
      () => decodeBatchOutcome(rpcEvent("bat_abort", [CALLER, 9])),
      BATCHER_EVENT_DECODE_ERROR_CODES.MalformedPayload,
      { action: "bat_abort" },
    );
  });

  it("fails closed for a corrupted caller address", () => {
    expectDecodeError(
      () => decodeBatchOutcome(rpcEvent("bat_abort", "not-an-address")),
      BATCHER_EVENT_DECODE_ERROR_CODES.InvalidAddress,
      { action: "bat_abort", field: "caller" },
    );
  });

  it("fails closed for valid non-outcome batcher actions", () => {
    for (const action of ["init", "bat_start", "executed", "sim_done"]) {
      const value =
        action === "init"
          ? ADMIN
          : action === "executed"
            ? [CALLER, 1, 0]
            : [CALLER, 1];
      expectDecodeError(
        () => decodeBatchOutcome(rpcEvent(action, value)),
        BATCHER_EVENT_DECODE_ERROR_CODES.NotBatchOutcome,
        { action },
      );
    }
  });

  it("fails closed for events from another contract and for a missing tx hash", () => {
    expectDecodeError(
      () =>
        decodeBatchOutcome({
          topic: ["mux_pol", "bat_ok"],
          value: [CALLER, 1],
          txHash: TX_A,
        }),
      BATCHER_EVENT_DECODE_ERROR_CODES.NotBatcherEvent,
    );
    expectDecodeError(
      () => decodeBatchOutcome({ topic: [BATCHER_CONTRACT_TAG, "bat_ok"], value: [CALLER, 1] }),
      BATCHER_EVENT_DECODE_ERROR_CODES.MissingTxHash,
    );
  });
});

// ── decodeBatcherFeeEvent (closes #950) ───────────────────────────────────────

describe("decodeBatcherFeeEvent (closes #950)", () => {
  it("holds decodeBatcherFeeEvent to its documented behavior", () => {
    // Decodes a raw mux-batcher fee_chg event into a typed { caller, opCount, fee } object.
    const decoded = decodeBatcherFeeEvent(rpcEvent("fee_chg", [CALLER, OP_COUNT, "300"])) as unknown as {
      caller: string;
      opCount: string;
      fee: string;
    };
    expect(decoded.caller).toBe(CALLER);
    expect(decoded.opCount).toBe(OP_COUNT);
    expect(decoded.fee).toBe("300");

    // Fail-closed: wrong topics/action, wrong arity, or wrong payload type throw.
    expect(() => decodeBatcherFeeEvent(rpcEvent("bat_ok", [CALLER, 4]))).toThrow(BatcherEventDecodeError);
    expect(() => decodeBatcherFeeEvent(rpcEvent("fee_chg", [CALLER, OP_COUNT]))).toThrow(BatcherEventDecodeError);
    expect(() =>
      decodeBatcherFeeEvent(rpcEvent("fee_chg", ["not-an-address", OP_COUNT, "300"])),
    ).toThrow(BatcherEventDecodeError);
  });

  it("decodes a valid fee_chg event into typed caller/opCount/fee", () => {
    const event = rpcEvent("fee_chg", [CALLER, OP_COUNT, "300"]);
    const result = decodeBatcherFeeEvent(event);
    expect(result.caller).toBe(CALLER);
    expect(result.opCount).toBe(OP_COUNT);
    expect(result.fee).toBe("300");
    expect(result.txHash).toBe(TX_A);
    expect(result.correlationId).toBe(TX_A);
  });

  it("fails closed for a wrong action topic", () => {
    expectDecodeError(
      () => decodeBatcherFeeEvent(rpcEvent("bat_ok", [CALLER, 4])),
      BATCHER_EVENT_DECODE_ERROR_CODES.UnknownAction,
      { action: "bat_ok" },
    );
  });

  it("fails closed for a truncated payload", () => {
    expectDecodeError(
      () => decodeBatcherFeeEvent(rpcEvent("fee_chg", [CALLER])),
      BATCHER_EVENT_DECODE_ERROR_CODES.MalformedPayload,
      { action: "fee_chg" },
    );
    expectDecodeError(
      () => decodeBatcherFeeEvent(rpcEvent("fee_chg", [CALLER, OP_COUNT])),
      BATCHER_EVENT_DECODE_ERROR_CODES.MalformedPayload,
      { action: "fee_chg" },
    );
  });

  it("fails closed for payload with wrong element types", () => {
    expectDecodeError(
      () => decodeBatcherFeeEvent(rpcEvent("fee_chg", ["not-an-address", OP_COUNT, "300"])),
      BATCHER_EVENT_DECODE_ERROR_CODES.InvalidAddress,
      { action: "fee_chg", field: "caller" },
    );
    expectDecodeError(
      () => decodeBatcherFeeEvent(rpcEvent("fee_chg", [CALLER, "not-a-u32", "300"])),
      BATCHER_EVENT_DECODE_ERROR_CODES.InvalidU32,
      { action: "fee_chg", field: "opCount" },
    );
    expectDecodeError(
      () => decodeBatcherFeeEvent(rpcEvent("fee_chg", [CALLER, OP_COUNT, "not-a-u32"])),
      BATCHER_EVENT_DECODE_ERROR_CODES.InvalidU32,
      { action: "fee_chg", field: "fee" },
    );
  });

  it("fails closed for events from another contract", () => {
    expectDecodeError(
      () =>
        decodeBatcherFeeEvent({
          topic: ["mux_pol", "fee_chg"],
          value: [CALLER, OP_COUNT, "300"],
          txHash: TX_A,
        }),
      BATCHER_EVENT_DECODE_ERROR_CODES.NotBatcherEvent,
    );
  });

  it("fails closed for a missing tx hash", () => {
    expectDecodeError(
      () => decodeBatcherFeeEvent({ topic: [BATCHER_CONTRACT_TAG, "fee_chg"], value: [CALLER, OP_COUNT, "300"] }),
      BATCHER_EVENT_DECODE_ERROR_CODES.MissingTxHash,
    );
  });
});
