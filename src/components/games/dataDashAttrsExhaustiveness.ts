/**
 * Compile-time exhaustiveness for INFER_RULE_OPTIONS vs DataCard.
 *
 * This assertion MUST live under src/ and outside src/test.
 * Root tsconfig sets include: ["src"] but excludes src/test and *.test.ts
 * globs, so an assertion placed in the test file is never seen by tsc --noEmit
 * and silently does nothing. See PR #719 review.
 *
 * When typecheck fails naming a field (e.g. Type '"weight"' does not satisfy
 * 'never'):
 * - A trait a hidden rule can be about → add it to INFER_RULE_OPTIONS.
 * - Only for display → add it to the Omit list below AND to DISPLAY_ONLY in
 *   src/components/games/__tests__/dataDashAttributes.test.ts.
 * The Omit list is itself hand-maintained — choose deliberately; don't just
 * silence the red.
 */
import type { DataCard } from "./DataDashSortDiscoverGame";
import type { INFER_RULE_OPTIONS } from "./dataDashAuthoring";

type ComparableCardAttr = keyof Omit<DataCard, "id" | "name" | "plantBed">;

type AssertNever<T extends never> = T;
export type AllComparableAttrsCovered = AssertNever<
  Exclude<ComparableCardAttr, (typeof INFER_RULE_OPTIONS)[number]>
>;
export type NoExtraAttrsListed = AssertNever<
  Exclude<(typeof INFER_RULE_OPTIONS)[number], ComparableCardAttr>
>;
