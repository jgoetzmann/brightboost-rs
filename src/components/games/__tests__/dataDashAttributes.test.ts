import { describe, expect, it } from "vitest";
import {
  DATA_DASH_CARDS,
  SORT_RULES,
} from "@/components/games/DataDashSortDiscoverGame";
import {
  INFER_RULE_OPTIONS,
  SORT_RULE_KEYS,
} from "@/components/games/dataDashAuthoring";

/** Shown and never compared. The same as in dataDashAttrsExhaustiveness.ts. */
const DISPLAY_ONLY = new Set(["id", "name", "plantBed"]);

describe("what a Data Dash rule can be about", () => {
  it("is every trait of every card", () => {
    const traits = [...INFER_RULE_OPTIONS].sort();
    expect(DATA_DASH_CARDS.length).toBeGreaterThan(0);
    for (const card of DATA_DASH_CARDS) {
      const keys = Object.keys(card).filter((k) => !DISPLAY_ONLY.has(k));
      expect(keys.sort()).toEqual(traits);
    }
  });

  it("is, for sorting, what the game can sort by", () => {
    expect([...SORT_RULE_KEYS].sort()).toEqual(Object.keys(SORT_RULES).sort());
  });
});
