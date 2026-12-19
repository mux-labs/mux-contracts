/**
 * Unit tests for factory-events.ts helpers.
 *
 * Tests cover:
 *  - FACTORY_CONTRACT_TAG and FACTORY_EVENT_TOPICS constants
 *  - parseFactoryEvent: deployed event (array-style and object-style data)
 *  - parseFactoryEvent: meta_set event
 *  - parseFactoryEvent: returns null for unknown tags, unknown actions, bad data
 *  - Event catalog completeness: all documented actions are present in FACTORY_EVENT_TOPICS
 *  - Schema freeze: stable topic names, payload shapes, and fail-closed validation
 */

import {
  FACTORY_CONTRACT_TAG,
  FACTORY_EVENT_TOPICS,
  factoryEventCorrelationId,
  parseFactoryEvent,
  type FactoryDeployedEvent,
  type FactoryMetaSetEvent,
  type FactoryEvent,
  type RawSorobanEvent,
} from "../src/factory-events";
import { makeRawEvent } from "./event-fixtures";
import { FACTORY_MAX_VERSION_LENGTH } from "../src/generated/mux-account-factory";

/** `deployed` event with array-style data. */
const DEPLOYED_ARRAY: RawSorobanEvent = makeRawEvent(
  FACTORY_CONTRACT_TAG,
  FACTORY_EVENT_TOPICS.deployed,
  [OWNER, ACCOUNT],
);

/** `deployed` event with object-style data (XDR-decoded struct). */
const DEPLOYED_OBJECT: RawSorobanEvent = makeRawEvent(
  FACTORY_CONTRACT_TAG,
  FACTORY_EVENT_TOPICS.deployed,
  { vec: [{ address: OWNER }, { address: ACCOUNT }] },
);

/** `meta_set` event with array-style data. */
const META_SET_ARRAY: RawSorobanEvent = makeRawEvent(
  FACTORY_CONTRACT_TAG,
  FACTORY_EVENT_TOPICS.meta_set,
  [OWNER, ACCOUNT, VERSION],
);

/** `meta_set` event with object-style data. */
const META_SET_OBJECT: RawSorobanEvent = makeRawEvent(
  FACTORY_CONTRACT_TAG,
  FACTORY_EVENT_TOPICS.meta_set,
  { vec: [{ address: OWNER }, { address: ACCOUNT }, { string: VERSION }] },
);

// ── Constants ────────────────────────────────────────────────────────────────

describe("FACTORY_CONTRACT_TAG", () => {
  it("equals 'mux_fac'", () => {
    expect(FACTORY_CONTRACT_TAG).toBe("mux_fac");
  });

  it("is a string literal (no accidental widening)", () => {
    expect(typeof FACTORY_CONTRACT_TAG).toBe("string");
  });
});

describe("FACTORY_EVENT_TOPICS", () => {
  it("contains 'deployed'", () => {
    expect(FACTORY_EVENT_TOPICS.deployed).toBe("deployed");
  });

  it("contains 'meta_set'", () => {
    expect(FACTORY_EVENT_TOPICS.meta_set).toBe("meta_set");
  });

  it("exposes exactly the two documented action topics", () => {
    const keys = Object.keys(FACTORY_EVENT_TOPICS).sort();
    expect(keys).toEqual(["deployed", "meta_set"]);
  });

  it("all topic values are strings of ≤8 characters (Soroban symbol_short limit)", () => {
    for (const v of Object.values(FACTORY_EVENT_TOPICS)) {
      expect(v.length).toBeLessThanOrEqual(8);
    }
  });

  it("FACTORY_CONTRACT_TAG is ≤8 characters", () => {
    expect(FACTORY_CONTRACT_TAG.length).toBeLessThanOrEqual(8);
  });
});

// ── factoryEventCorrelationId ────────────────────────────────────────────────

describe("factoryEventCorrelationId", () => {
  it("holds factoryEventCorrelationId to its documented behavior", () => {
    const input = {
      ledger: 12345,
      txHash: "a".repeat(64),
      eventIndex: 2,
    };

    const id = factoryEventCorrelationId(input);
    const replay = factoryEventCorrelationId({ ...input });

    // Stable across replays of the same event.
    expect(replay).toBe(id);
    expect(id).toBe(`12345:${"a".repeat(64)}:2`);

    // Unique across events in a transaction (different event index).
    const otherInTx = factoryEventCorrelationId({ ...input, eventIndex: 3 });
    expect(otherInTx).not.toBe(id);
  });
});

// ── parseFactoryEvent: deployed ──────────────────────────────────────────────

describe("parseFactoryEvent — deployed (array-style data)", () => {
  let result: FactoryEvent | null;

  beforeEach(() => {
    result = parseFactoryEvent(DEPLOYED_ARRAY);
  });

  it("returns a non-null event", () => {
    expect(result).not.toBeNull();
  });

  it("sets action to 'deployed'", () => {
    expect(result?.action).toBe("deployed");
  });

  it("extracts owner address", () => {
    expect((result as FactoryDeployedEvent).owner).toBe(OWNER);
  });

  it("extracts accountAddress", () => {
    expect((result as FactoryDeployedEvent).accountAddress).toBe(ACCOUNT);
  });
});

describe("parseFactoryEvent — deployed (object/XDR-style data)", () => {
  let result: FactoryEvent | null;

  beforeEach(() => {
    result = parseFactoryEvent(DEPLOYED_OBJECT);
  });

  it("returns a non-null event", () => {
    expect(result).not.toBeNull();
  });

  it("sets action to 'deployed'", () => {
    expect(result?.action).toBe("deployed");
  });

  it("extracts owner from object-style address wrapper", () => {
    expect((result as FactoryDeployedEvent).owner).toBe(OWNER);
  });

  it("extracts accountAddress from object-style address wrapper", () => {
    expect((result as FactoryDeployedEvent).accountAddress).toBe(ACCOUNT);
  });
});

// ── parseFactoryEvent: meta_set ──────────────────────────────────────────────

describe("parseFactoryEvent — meta_set (array-style data)", () => {
  let result: FactoryEvent | null;

  beforeEach(() => {
    result = parseFactoryEvent(META_SET_ARRAY);
  });

  it("returns a non-null event", () => {
    expect(result).not.toBeNull();
  });

  it("sets action to 'meta_set'", () => {
    expect(result?.action).toBe("meta_set");
  });

  it("extracts owner", () => {
    expect((result as FactoryMetaSetEvent).owner).toBe(OWNER);
  });

  it("extracts accountAddress", () => {
    expect((result as FactoryMetaSetEvent).accountAddress).toBe(ACCOUNT);
  });

  it("extracts version string", () => {
    expect((result as FactoryMetaSetEvent).version).toBe(VERSION);
  });
});

describe("parseFactoryEvent — meta_set (object/XDR-style data)", () => {
  let result: FactoryEvent | null;

  beforeEach(() => {
    result = parseFactoryEvent(META_SET_OBJECT);
  });

  it("returns a non-null event", () => {
    expect(result).not.toBeNull();
  });

  it("sets action to 'meta_set'", () => {
    expect(result?.action).toBe("meta_set");
  });

  it("extracts owner from nested object", () => {
    expect((result as FactoryMetaSetEvent).owner).toBe(OWNER);
  });

  it("extracts accountAddress from nested object", () => {
    expect((result as FactoryMetaSetEvent).accountAddress).toBe(ACCOUNT);
  });

  it("extracts version from { string: '...' } wrapper", () => {
    expect((result as FactoryMetaSetEvent).version).toBe(VERSION);
  });
});

describe("parseFactoryEvent — meta_set version validation", () => {
  it("returns null for missing version", () => {
    const e = makeRawEvent(FACTORY_CONTRACT_TAG, FACTORY_EVENT_TOPICS.meta_set, [OWNER, ACCOUNT]);
    expect(parseFactoryEvent(e)).toBeNull();
  });

  it("returns null for empty-string version", () => {
    const e = makeRawEvent(FACTORY_CONTRACT_TAG, FACTORY_EVENT_TOPICS.meta_set, [OWNER, ACCOUNT, ""]);
    expect(parseFactoryEvent(e)).toBeNull();
  });

  it("returns null for numeric version", () => {
    const e = makeRawEvent(FACTORY_CONTRACT_TAG, FACTORY_EVENT_TOPICS.meta_set, [OWNER, ACCOUNT, 42]);
    expect(parseFactoryEvent(e)).toBeNull();
  });

  it("returns null for version of FACTORY_MAX_VERSION_LENGTH + 1 characters", () => {
    const longVersion = "a".repeat(FACTORY_MAX_VERSION_LENGTH + 1);
    const e = makeRawEvent(FACTORY_CONTRACT_TAG, FACTORY_EVENT_TOPICS.meta_set, [OWNER, ACCOUNT, longVersion]);
    expect(parseFactoryEvent(e)).toBeNull();
  });

  it("parses meta_set with version at exactly FACTORY_MAX_VERSION_LENGTH as control", () => {
    const maxVersion = "a".repeat(FACTORY_MAX_VERSION_LENGTH);
    const e = makeRawEvent(FACTORY_CONTRACT_TAG, FACTORY_EVENT_TOPICS.meta_set, [OWNER, ACCOUNT, maxVersion]);
    const result = parseFactoryEvent(e);
    expect(result).not.toBeNull();
    expect((result as FactoryMetaSetEvent).version).toBe(maxVersion);
  });
});
  it("returns null when topics[0] is a different contract tag", () => {
    const e = makeRawEvent("mux_acct", "init", [OWNER]);
    expect(parseFactoryEvent(e)).toBeNull();
  });

  it("returns null when topics[0] is empty", () => {
    const e: RawSorobanEvent = { topic: [], value: [OWNER, ACCOUNT] };
    expect(parseFactoryEvent(e)).toBeNull();
  });

  it("returns null for an unrecognised action with the correct tag", () => {
    const e = makeRawEvent(FACTORY_CONTRACT_TAG, "unknown_action", [OWNER, ACCOUNT]);
    expect(parseFactoryEvent(e)).toBeNull();
  });

  it("returns null when deployed data has fewer than two elements", () => {
    const e = makeRawEvent(FACTORY_CONTRACT_TAG, FACTORY_EVENT_TOPICS.deployed, [OWNER]);
    expect(parseFactoryEvent(e)).toBeNull();
  });

  it("returns null when meta_set data is missing the version field", () => {
    const e = makeRawEvent(FACTORY_CONTRACT_TAG, FACTORY_EVENT_TOPICS.meta_set, [OWNER, ACCOUNT]);
    expect(parseFactoryEvent(e)).toBeNull();
  });

  it("returns null when data is null", () => {
    const e = makeRawEvent(FACTORY_CONTRACT_TAG, FACTORY_EVENT_TOPICS.deployed, null);
    expect(parseFactoryEvent(e)).toBeNull();
  });

  it("returns null when data is an empty array", () => {
    const e = makeRawEvent(FACTORY_CONTRACT_TAG, FACTORY_EVENT_TOPICS.deployed, []);
    expect(parseFactoryEvent(e)).toBeNull();
  });

  it("returns null when data is an unparseable string", () => {
    const e = makeRawEvent(FACTORY_CONTRACT_TAG, FACTORY_EVENT_TOPICS.deployed, "not-json");
    expect(parseFactoryEvent(e)).toBeNull();
  });
});

// ── Schema freeze: fail-closed validation ────────────────────────────────────

describe("schema freeze — fail-closed validation", () => {
  it("rejects deployed payload with non-string owner (fail-closed)", () => {
    const e = makeRawEvent(FACTORY_CONTRACT_TAG, FACTORY_EVENT_TOPICS.deployed, [42, ACCOUNT]);
    expect(parseFactoryEvent(e)).toBeNull();
  });

  it("rejects deployed payload with non-string accountAddress (fail-closed)", () => {
    const e = makeRawEvent(FACTORY_CONTRACT_TAG, FACTORY_EVENT_TOPICS.deployed, [OWNER, 42]);
    expect(parseFactoryEvent(e)).toBeNull();
  });

  it("rejects meta_set payload with non-string version (fail-closed)", () => {
    const e = makeRawEvent(FACTORY_CONTRACT_TAG, FACTORY_EVENT_TOPICS.meta_set, [
      OWNER,
      ACCOUNT,
      42,
    ]);
    expect(parseFactoryEvent(e)).toBeNull();
  });

  it("rejects oversized deployed payload (griefing guard)", () => {
    const oversized = new Array(1024).fill(OWNER);
    const e = makeRawEvent(FACTORY_CONTRACT_TAG, FACTORY_EVENT_TOPICS.deployed, oversized);
    expect(parseFactoryEvent(e)).toBeNull();
  });

  it("rejects oversized meta_set payload (griefing guard)", () => {
    const oversized = new Array(1024).fill(OWNER);
    const e = makeRawEvent(FACTORY_CONTRACT_TAG, FACTORY_EVENT_TOPICS.meta_set, oversized);
    expect(parseFactoryEvent(e)).toBeNull();
  });

  it("rejects deployed payload with empty-string owner (fail-closed)", () => {
    const e = makeRawEvent(FACTORY_CONTRACT_TAG, FACTORY_EVENT_TOPICS.deployed, ["", ACCOUNT]);
    expect(parseFactoryEvent(e)).toBeNull();
  });

  it("rejects meta_set payload with empty-string version (fail-closed)", () => {
    const e = makeRawEvent(FACTORY_CONTRACT_TAG, FACTORY_EVENT_TOPICS.meta_set, [
      OWNER,
      ACCOUNT,
      "",
    ]);
    expect(parseFactoryEvent(e)).toBeNull();
  });

  it("rejects deployed payload with extra unexpected fields (strict shape)", () => {
    const e = makeRawEvent(FACTORY_CONTRACT_TAG, FACTORY_EVENT_TOPICS.deployed, [
      OWNER,
      ACCOUNT,
      "extra",
      "more",
    ]);
    expect(parseFactoryEvent(e)).toBeNull();
  });

  it("rejects meta_set payload with extra unexpected fields (strict shape)", () => {
    const e = makeRawEvent(FACTORY_CONTRACT_TAG, FACTORY_EVENT_TOPICS.meta_set, [
      OWNER,
      ACCOUNT,
      VERSION,
      "extra",
    ]);
    expect(parseFactoryEvent(e)).toBeNull();
  });
});

// ── Schema freeze: decode round-trips ────────────────────────────────────────

describe("schema freeze — decode round-trips", () => {
  it("array-style and object-style deployed decode to identical payloads", () => {
    const a = parseFactoryEvent(DEPLOYED_ARRAY) as FactoryDeployedEvent;
    const b = parseFactoryEvent(DEPLOYED_OBJECT) as FactoryDeployedEvent;
    expect(a).not.toBeNull();
    expect(b).not.toBeNull();
    expect(a.action).toBe(b.action);
    expect(a.owner).toBe(b.owner);
    expect(a.accountAddress).toBe(b.accountAddress);
  });

  it("array-style and object-style meta_set decode to identical payloads", () => {
    const a = parseFactoryEvent(META_SET_ARRAY) as FactoryMetaSetEvent;
    const b = parseFactoryEvent(META_SET_OBJECT) as FactoryMetaSetEvent;
    expect(a).not.toBeNull();
    expect(b).not.toBeNull();
    expect(a.action).toBe(b.action);
    expect(a.owner).toBe(b.owner);
    expect(a.accountAddress).toBe(b.accountAddress);
    expect(a.version).toBe(b.version);
  });

  it("decoded events are stable across repeated parses (deterministic)", () => {
    const first = parseFactoryEvent(DEPLOYED_ARRAY);
    const second = parseFactoryEvent(DEPLOYED_ARRAY);
    expect(first).toEqual(second);
  });
});

// ── Field order: position-sensitive decoding ─────────────────────────────────

describe("parseFactoryEvent — deployed field order", () => {
  const ADDR_A = "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAFCT4";
  const ADDR_B = "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAHK3M";

  it("maps data[0] to owner and data[1] to accountAddress (exact tuple position)", () => {
    const e = makeRawEvent(FACTORY_CONTRACT_TAG, FACTORY_EVENT_TOPICS.deployed, [
      ADDR_A,
      ADDR_B,
    ]);
    const result = parseFactoryEvent(e) as FactoryDeployedEvent;
    expect(result.owner).toBe(ADDR_A);
    expect(result.accountAddress).toBe(ADDR_B);
  });

  it("detects a swapped payload: swapping field order swaps the decoded output rather than being silently absorbed", () => {
    const forward = parseFactoryEvent(
      makeRawEvent(FACTORY_CONTRACT_TAG, FACTORY_EVENT_TOPICS.deployed, [ADDR_A, ADDR_B]),
    ) as FactoryDeployedEvent;
    const swapped = parseFactoryEvent(
      makeRawEvent(FACTORY_CONTRACT_TAG, FACTORY_EVENT_TOPICS.deployed, [ADDR_B, ADDR_A]),
    ) as FactoryDeployedEvent;

    // A swapped payload must NOT decode to the same owner/accountAddress pair
    // as the forward payload — the parser must reflect field position exactly,
    // never normalise or ignore the order.
    expect(swapped.owner).toBe(ADDR_B);
    expect(swapped.accountAddress).toBe(ADDR_A);
    expect(swapped.owner).not.toBe(forward.owner);
    expect(swapped.accountAddress).not.toBe(forward.accountAddress);
  });
});

// ── Event catalog completeness ────────────────────────────────────────────────

describe("event catalog completeness", () => {
  it("all entries in FACTORY_EVENT_TOPICS are handled by parseFactoryEvent (deployed)", () => {
    const e = makeRawEvent(FACTORY_CONTRACT_TAG, FACTORY_EVENT_TOPICS.deployed, [OWNER, ACCOUNT]);
    expect(parseFactoryEvent(e)).not.toBeNull();
  });

  it("all entries in FACTORY_EVENT_TOPICS are handled by parseFactoryEvent (meta_set)", () => {
    const e = makeRawEvent(FACTORY_CONTRACT_TAG, FACTORY_EVENT_TOPICS.meta_set, [
      OWNER,
      ACCOUNT,
      VERSION,
    ]);
    expect(parseFactoryEvent(e)).not.toBeNull();
  });
});
