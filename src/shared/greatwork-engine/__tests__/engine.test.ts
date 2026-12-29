import { describe, it, expect, inject } from "vitest";
import { runMachine, runMachineTraced } from "@shared/greatwork-engine";
import { cases } from "./contract-cases";
import { GOLDENS, traceBytes } from "./fixtures";
import type { RustGolden } from "./rustGoldens";
declare module "vitest" {
  export interface ProvidedContext {
    rustGoldens: RustGolden[];
  }
}
describe("#720 deterministic engine", () => {
  for (const fixture of cases) it(fixture.name, fixture.run);
});
describe("the same machine on the server, in Rust", () => {
  const rust = inject("rustGoldens");
  it("has an answer for every golden, and no other", () => {
    expect(rust.map((r) => r.name)).toEqual(GOLDENS.map((g) => g.name));
  });
  for (const { name, level, program } of GOLDENS) {
    it(`${name}: the result and every tick are the same bytes`, () => {
      const answer = rust.find((r) => r.name === name)!;
      expect(JSON.stringify({ level, program })).toBe(answer.machine);
      expect(JSON.stringify(runMachine(level, program))).toBe(answer.result);
      expect(traceBytes(runMachineTraced(level, program))).toBe(answer.trace);
    });
  }
});
