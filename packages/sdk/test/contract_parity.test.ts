import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";

import {
  FIRST_ACCOUNT_ID,
  MAX_ACCOUNTS_PER_OWNER,
  MAX_BATCH_SIZE,
  MAX_LABEL_LEN,
  MAX_PAGE_LIMIT,
  MAX_PAYOUT_DESTINATIONS,
  MAX_SPLIT_FEE_BPS,
  MAX_TRACKED_TOKENS,
  TREASURY_EVENTS,
  TreasuryErrorCode,
} from "../src/index.js";

const CONTRACT_SRC = new URL("../../../../contracts/treasury/src/", import.meta.url);

function camelToSnake(identifier: string): string {
  return identifier
    .replace(/([a-z0-9])([A-Z])/g, "$1_$2")
    .toLowerCase();
}

describe("Rust <-> TypeScript treasury ABI parity", () => {
  it("matches every #[contracterror] variant and discriminant in errors.rs", () => {
    const rustErrors = readFileSync(new URL("errors.rs", CONTRACT_SRC), "utf8");
    const variantRegex = /^\s*([A-Z][A-Za-z0-9]*)\s*=\s*(\d+)\s*,/gm;
    const parsedRust = new Map<string, number>();
    let match: RegExpExecArray | null;
    while ((match = variantRegex.exec(rustErrors)) !== null) {
      parsedRust.set(match[1]!, Number(match[2]!));
    }

    assert.ok(parsedRust.size >= 27, "expected error variants in errors.rs");
    const sdkEntries = new Map<string, number>(Object.entries(TreasuryErrorCode));
    assert.deepEqual(sdkEntries, parsedRust);
  });

  it("matches every #[contractevent] struct, topic list and data field list in events.rs", () => {
    const rustEvents = readFileSync(new URL("events.rs", CONTRACT_SRC), "utf8");
    const blockRegex =
      /#\[contractevent\][\s\S]*?pub\s+struct\s+([A-Z][A-Za-z0-9]*)\s*\{([\s\S]*?)\}/g;

    const parsedStructs = new Map<
      string,
      { topic0: string; indexedTopics: string[]; dataFields: string[] }
    >();

    let block: RegExpExecArray | null;
    while ((block = blockRegex.exec(rustEvents)) !== null) {
      const structName = block[1]!;
      const body = block[2]!;
      const indexedTopics: string[] = [];
      const dataFields: string[] = [];

      const lines = body
        .split("\n")
        .map((line) => line.trim())
        .filter((line) => line.length > 0 && !line.startsWith("//"));

      let nextIsTopic = false;
      for (const line of lines) {
        if (line === "#[topic]") {
          nextIsTopic = true;
          continue;
        }
        const fieldMatch = /^pub\s+([a-z_][a-z0-9_]*)\s*:/.exec(line);
        if (fieldMatch) {
          if (nextIsTopic) {
            indexedTopics.push(fieldMatch[1]!);
          } else {
            dataFields.push(fieldMatch[1]!);
          }
          nextIsTopic = false;
        }
      }

      const topic0 = camelToSnake(structName);
      parsedStructs.set(topic0, { topic0, indexedTopics, dataFields });
    }

    const sdkEvents = new Map(
      Object.entries(TREASURY_EVENTS).map(([key, spec]) => [
        key,
        {
          topic0: spec.topic0,
          indexedTopics: [...spec.indexedTopics],
          dataFields: [...spec.dataFields],
        },
      ]),
    );
    assert.deepEqual(sdkEvents, parsedStructs);
  });

  it("matches storage capacity constants in storage.rs", () => {
    const rustStorage = readFileSync(new URL("storage.rs", CONTRACT_SRC), "utf8");
    const readConst = (name: string): number => {
      const hit = new RegExp(`pub\\s+const\\s+${name}\\s*:[^=]+=\\s*([0-9_]+)\\s*;`).exec(
        rustStorage,
      );
      assert.ok(hit !== null, `missing constant ${name} in storage.rs`);
      return Number(hit[1]!.replace(/_/g, ""));
    };

    assert.equal(Number(FIRST_ACCOUNT_ID), readConst("FIRST_ACCOUNT_ID"));
    assert.equal(MAX_LABEL_LEN, readConst("MAX_LABEL_LEN"));
    assert.equal(MAX_ACCOUNTS_PER_OWNER, readConst("MAX_ACCOUNTS_PER_OWNER"));
    assert.equal(MAX_PAGE_LIMIT, readConst("MAX_PAGE_LIMIT"));
    assert.equal(MAX_BATCH_SIZE, readConst("MAX_BATCH_SIZE"));
    assert.equal(MAX_PAYOUT_DESTINATIONS, readConst("MAX_PAYOUT_DESTINATIONS"));
    assert.equal(MAX_TRACKED_TOKENS, readConst("MAX_TRACKED_TOKENS"));
    const rustSplit = readFileSync(new URL("split.rs", CONTRACT_SRC), "utf8");
    const fee = /pub const MAX_SPLIT_FEE_BPS: u32 = ([0-9_]+);/.exec(rustSplit);
    assert.ok(fee !== null);
    assert.equal(MAX_SPLIT_FEE_BPS, Number(fee[1]!.replace(/_/g, "")));
  });
});
