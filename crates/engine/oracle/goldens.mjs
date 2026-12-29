// The 14 goldens with their results and tick traces, as `tests/goldens.tsv` keeps them so that a plain
// `cargo test` needs no Node. Run directly, this rewrites the file; `run.mjs` fails when it is out of date.
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundle, root } from "./bundle.mjs";

const file = path.join(root, "crates/engine/tests/goldens.tsv");

const text = (ts) =>
  ts.GOLDENS.map(({ name, level, program }) =>
    [
      name,
      JSON.stringify({ level, program }),
      JSON.stringify(ts.runMachine(level, program)),
      ts.traceBytes(ts.runMachineTraced(level, program)),
    ].join("\t"),
  ).join("\n") + "\n";

export const goldensAreFresh = (ts) =>
  fs.existsSync(file) && fs.readFileSync(file, "utf8") === text(ts);

if (import.meta.url === pathToFileURL(process.argv[1]).href)
  fs.writeFileSync(file, text(await import(await bundle())));
