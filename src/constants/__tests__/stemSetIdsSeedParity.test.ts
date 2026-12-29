/**
 * #855 root-cause guard.
 *
 * The defect was not "two lists disagree" in the abstract — it was that a
 * required set ID (`set3-game-1`, `set3-game-3`) corresponded to no seeded
 * activity at all, so the gate that required it could never open. Nothing
 * checked that, because the list and the seed live in different trees.
 *
 * All canonical games must have real curriculum activities: those of
 * seed/curriculum.json, which the server writes to a new database.
 */
import { describe, expect, it } from "vitest";
import {
  STEM_SET_1_IDS,
  STEM_SET_2_IDS,
  STEM_SET_3_IDS,
} from "@shared/progression/stemSetIds";
import { ADVANCED_ACTIVITIES } from "@shared/progression/advanced";
import curriculum from "../../../seed/curriculum.json";

type Activity = { id?: string; order: number; kind: string; content?: unknown };
type Module = {
  slug: string;
  level: string;
  lesson: { id?: string };
  activities: Activity[];
};
const modules = curriculum.modules as Module[];
const seeded = new Set(modules.flatMap((m) => m.activities.map((a) => a.id)));

const CANONICAL_IDS = [
  ...STEM_SET_1_IDS,
  ...STEM_SET_2_IDS,
  ...STEM_SET_3_IDS,
] as readonly string[];

describe("canonical IDs vs the seeded curriculum", () => {
  it("seeds every canonical set activity", () => {
    expect(CANONICAL_IDS.length).toBeGreaterThan(0);
    const missing = CANONICAL_IDS.filter((id) => !seeded.has(id));
    expect(missing).toEqual([]);
  });

  it("seeds every advanced activity in its own module and lesson", () => {
    expect(ADVANCED_ACTIVITIES.length).toBeGreaterThan(0);
    for (const advanced of ADVANCED_ACTIVITIES) {
      const module = modules.find((m) => m.slug === advanced.slug);
      expect(module, advanced.slug).toMatchObject({
        level: "K-2",
        lesson: { id: advanced.lessonId },
        activities: [
          {
            id: advanced.activityId,
            order: 1,
            kind: "INTERACT",
            content: {
              gameKey:
                "gameKey" in advanced ? advanced.gameKey : advanced.activityId,
            },
          },
        ],
      });
      expect(module!.activities).toHaveLength(1);
    }
  });
});
