// node crates/engine/oracle/run.mjs [--seed N] [--machines N] [--invalid N] [--drafts N] [--chunks N] [--keep DIR]
//
// The differential test: the real TypeScript and the Rust port, asked the same questions, must answer with the
// same bytes. Needs the root `npm ci` (for esbuild and zod) and cargo. About a minute on four cores.
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { bundle, root, target } from "./bundle.mjs";
import { goldensAreFresh } from "./goldens.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const options = {
  seed: 20261229,
  machines: 24000,
  invalid: 24000,
  drafts: 8000,
  chunks: Math.max(2, os.availableParallelism()),
  keep: "",
};
for (let i = 2; i < process.argv.length; i += 2) {
  const name = process.argv[i].replace(/^--/, "");
  const value = process.argv[i + 1];
  if (!(name in options) || value === undefined)
    throw new Error(`unknown option ${process.argv[i]}`);
  options[name] = name === "keep" ? path.resolve(value) : Number(value);
}

/**
 * What a run must have exercised, whatever its seed. A generator that stops producing one of these would leave
 * the comparison green and empty.
 */
const LEAST = {
  goldens: 14,
  "valid machines": options.machines,
  "invalid machines": options.invalid,
  "checked and valid": 1,
  "valid drafts": options.drafts / 5,
  "invalid drafts": options.drafts / 5,
  "personal bests": 20,
  "finished drafts": 100,
  solved: 200,
  collision: 500,
  stall: 100,
  tick_limit: 500,
  mirrored: 50,
  "walls, edges and splits": 50,
  "errors written r first": 3,
  "three on a cell": 50,
  "solved on the last tick": 50,
  "solved beside a mirror image": 20,
  "fixed glyph not on offer": 100,
  "ticks with bonds": 2000,
  "ticks with a shared grip": 500,
  "double deliveries": 50,
  "several products": 200,
  "bonded products": 200,
  "bonded products again": 50,
  "findings cut at 64": 2,
  "mirror pairs": 100,
  molecules: 1000,
  "refused JSON": 100,
};
const FINDINGS =
  "GW_INPUT_SHAPE GW_LEVEL_EXTRA_FIELD GW_MACHINE_EXTRA_FIELD GW_TICK_BUDGET GW_LEVEL_KEY GW_T8_IS_STUDIO " +
  "GW_LEVEL_MODE GW_TARGET_COUNT GW_TARGET_MOLECULE GW_OPEN_TARGET_FIELDS GW_BOUNDS GW_WALLS GW_ALLOWED_GLYPHS " +
  "GW_PART_BUDGET GW_PART_SHAPE GW_PART_EXTRA_FIELD GW_DUPLICATE_PART_ID GW_ARM_SHAPE GW_PLACEMENT_BOUNDS " +
  "GW_GLYPH_SHAPE GW_GLYPH_NOT_ALLOWED GW_P2_UNSUPPORTED GW_PART_KIND GW_PART_OVERLAP GW_TAPE_SHAPE " +
  "GW_TAPE_EXTRA_FIELD GW_DUPLICATE_TAPE GW_TAPE_BUDGET GW_INSTRUCTION GW_SPAWN_BUDGET GW_MOLECULE_SHAPE " +
  "GW_MOLECULE_EXTRA_FIELD GW_MOLECULE_ATOM GW_MOLECULE_OVERLAP GW_MOLECULE_BOND GW_MOLECULE_DUPLICATE_BOND";
for (const code of FINDINGS.split(" ")) LEAST[code] = 5;
for (const code of "DRAFT PROGRAM PART TAPE TARGET LESSON".split(" "))
  LEAST[`draft GW_STUDIO_${code}`] = 10;
for (const verdict of ["ok", "wrongVersion", "wrongCount", "wrongPath"])
  LEAST[`lagoon ${verdict}`] = 20;
for (const verdict of [
  "ok",
  "wrongDrink",
  "wrongCtrl",
  "needSamples",
  "wrongData",
  "wrongControl",
])
  LEAST[`reedlight ${verdict}`] = 20;
for (const answer of ["validCard", "validMachine"])
  for (const said of [true, false]) LEAST[`${answer} ${said}`] = 50;

// A smaller run than usual is held to proportionally less.
const scale = Math.min(
  1,
  options.machines / 24000,
  options.invalid / 24000,
  options.drafts / 8000,
);

const started = performance.now();
const oracle = await bundle();
const built = spawnSync(
  "cargo",
  [
    "build",
    "--quiet",
    "--profile",
    "gate",
    "-p",
    "brightboost-engine",
    "--example",
    "differential",
  ],
  { cwd: root, stdio: "inherit" },
);
if (built.status !== 0) process.exit(built.status ?? 1);
const compare = path.join(target, "gate/examples/differential");
if (options.keep) fs.mkdirSync(options.keep, { recursive: true });
console.log(`seed ${options.seed}, ${options.chunks} chunks`);

/** One TypeScript worker and one Rust comparison, joined by a pipe or, with --keep, by a file. */
function runChunk(chunk) {
  const share = (n) => Math.ceil(n / options.chunks);
  const file = options.keep && path.join(options.keep, `${chunk}.tsv`);
  const ask = JSON.stringify({
    seed: options.seed,
    chunk,
    valid: share(options.machines),
    invalid: share(options.invalid),
    drafts: share(options.drafts),
  });
  const worker = path.join(here, "worker.mjs");
  // Workers write with blocking calls, so the pipe is the shell's and not Node's.
  const line = file
    ? '"$1" "$2" "$3" "$5" "$4" && "$6" < "$5"'
    : '"$1" "$2" "$3" - "$4" | "$6"';
  const args = [
    "-c",
    `set -o pipefail; ${line}`,
    "chunk",
    process.execPath,
    worker,
    oracle,
    ask,
    file,
    compare,
  ];
  const child = spawn("bash", args, { stdio: ["ignore", "pipe", "pipe"] });
  let out = "";
  let err = "";
  child.stdout.on("data", (data) => (out += data));
  child.stderr.on("data", (data) => (err += data));
  return new Promise((resolve) =>
    child.on("close", (status) => resolve({ chunk, status, out, err })),
  );
}

const results = await Promise.all(
  Array.from({ length: options.chunks }, (_, chunk) => runChunk(chunk)),
);
const total = (into, counts) => {
  for (const [k, v] of Object.entries(counts)) into[k] = (into[k] ?? 0) + v;
};
const compared = {};
const seen = {};
let failed = false;
if (!goldensAreFresh(await import(oracle))) {
  failed = true;
  console.error(
    "tests/goldens.tsv is stale: node crates/engine/oracle/goldens.mjs",
  );
}
for (const { chunk, status, out, err } of results) {
  const lines = err.trim().split("\n");
  const counts = lines.findLast((line) => line.startsWith("{"));
  if (status !== 0 || !counts || !out.trim()) {
    failed = true;
    console.error(`chunk ${chunk} failed (exit ${status})\n${err}`);
    if (!counts || !out.trim()) continue;
  }
  total(seen, JSON.parse(counts));
  total(compared, JSON.parse(out));
}
console.log("compared:", JSON.stringify(compared));
console.log("exercised:", JSON.stringify(seen));
for (const [what, full] of Object.entries(LEAST)) {
  const least = what.endsWith("valid machines")
    ? full
    : Math.floor(full * scale);
  if ((seen[what] ?? 0) >= least) continue;
  failed = true;
  console.error(`NOT EXERCISED: ${what}: ${seen[what] ?? 0}, needs ${least}`);
}
// What was written must be what was read.
if (
  (compared.run ?? 0) !== seen["valid machines"] ||
  (compared.call ?? 0) !== seen["function calls"]
) {
  failed = true;
  console.error("some answers were never compared");
}
console.log(
  `${failed ? "FAILED" : "IDENTICAL"} in ${((performance.now() - started) / 1000).toFixed(1)} s`,
);
process.exit(failed ? 1 : 0);
