// node crates/engine/bench/bench.mjs [--gate 40] [--rounds 7]
//
// The engine against the TypeScript it replaces, on the cases docs/port/EVIDENCE.md was measured on. Both start
// from parsed JSON and do the same work: check the machine, run it, report. Exits 1 when any case is below the gate.
import { spawnSync } from "node:child_process";
import path from "node:path";
import { bundle, root, target } from "../oracle/bundle.mjs";
import { cases } from "./cases.mjs";

const options = { gate: 40, rounds: 7 };
for (let i = 2; i < process.argv.length; i += 2) {
  const name = process.argv[i].replace(/^--/, "");
  if (!(name in options)) throw new Error(`unknown option ${process.argv[i]}`);
  options[name] = Number(process.argv[i + 1]);
}
const ts = await import(await bundle());
const built = spawnSync(
  "cargo",
  [
    "build",
    "--quiet",
    "--release",
    "-p",
    "brightboost-engine",
    "--example",
    "bench",
  ],
  { cwd: root, stdio: "inherit" },
);
if (built.status !== 0) process.exit(built.status ?? 1);

const timed = Object.entries(cases(ts)).map(([name, machine]) => ({
  name,
  machine,
  node: [],
  rust: [],
  alone: [],
}));
const input = timed.map((c) => JSON.stringify(c.machine)).join("\n");

/** Mean microseconds a call, over `ms` milliseconds. */
function time(ms, work) {
  const start = performance.now();
  let calls = 0;
  do {
    work();
    calls++;
  } while (performance.now() - start < ms);
  return ((performance.now() - start) * 1000) / calls;
}
// Let V8 finish optimizing before anything counts.
for (const { machine } of timed)
  time(400, () => ts.runMachine(machine.level, machine.program));
// Alternate, so that a busy minute on the machine falls on both.
for (let round = 0; round < options.rounds; round++) {
  const native = spawnSync(path.join(target, "release/examples/bench"), {
    input,
    encoding: "utf8",
  });
  if (native.status !== 0) throw new Error(native.stderr);
  native.stdout
    .trim()
    .split("\n")
    .forEach((line, i) => {
      const [ticks, rust, alone] = line.split(" ").map(Number);
      const { name, machine } = timed[i];
      if (ts.runMachine(machine.level, machine.program).cycles !== ticks)
        throw new Error(`${name}: the engines disagree`);
      timed[i].ticks = ticks;
      timed[i].rust.push(rust);
      timed[i].alone.push(alone);
    });
  for (const { machine, node } of timed)
    node.push(time(120, () => ts.runMachine(machine.level, machine.program)));
}

const median = (list) => [...list].sort((a, b) => a - b)[list.length >> 1];
const round = (x, digits) => Number(x.toFixed(digits));
let failed = false;
console.log(
  `node ${process.version}, medians of ${options.rounds} rounds, microseconds a run`,
);
console.table(
  timed.map(({ name, ticks, node, rust, alone }) => {
    const gain = median(node) / median(rust);
    failed ||= gain < options.gate;
    return {
      case: name,
      ticks,
      node: round(median(node), 1),
      "rust, checked": round(median(rust), 2),
      "rust, run only": round(median(alone), 2),
      gain: round(gain, 0),
      "worst round": round(Math.min(...node.map((n, i) => n / rust[i])), 0),
      gate: gain >= options.gate ? "met" : "MISSED",
    };
  }),
);
for (const { name, node, rust } of timed)
  console.log(
    `${name}: node [${node.map((x) => x.toFixed(1)).join(", ")}] rust [${rust.map((x) => x.toFixed(2)).join(", ")}]`,
  );
process.exit(failed ? 1 : 0);
