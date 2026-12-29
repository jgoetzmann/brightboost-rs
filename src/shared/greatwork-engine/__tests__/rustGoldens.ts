import fs from "node:fs";
import type { TestProject } from "vitest/node";

/**
 * What the server's engine answers for the 14 shipped machines. A Rust test holds the file
 * (`crates/engine/tests/goldens.rs`), so a browser that agrees with it agrees with the server.
 */
const file = new URL(
  "../../../../crates/engine/tests/goldens.tsv",
  import.meta.url,
);

export interface RustGolden {
  name: string;
  /** `{ level, program }`, as JSON. */
  machine: string;
  result: string;
  trace: string;
}

export default function setup(project: TestProject) {
  const lines = fs.readFileSync(file, "utf8").trimEnd().split("\n");
  project.provide(
    "rustGoldens",
    lines.map((line) => {
      const [name, machine, result, trace] = line.split("\t");
      return { name, machine, result, trace };
    }),
  );
}
