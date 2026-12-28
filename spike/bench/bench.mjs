import * as F from "./fixtures.mjs";
import fs from "node:fs";
import { execFileSync } from "node:child_process";
const g = Object.fromEntries(
  F.GOLDENS.map((x) => [x.name, { level: x.level, program: x.program }]),
);
const open = (c, n) => ({
  level: { key: "long", mode: "open", fixedParts: [], maxTicks: n },
  program: c.program,
});
const loop = (c) => ({
  level: c.level,
  program: {
    ...c.program,
    tapes: c.program.tapes.map((t) => ({
      ...t,
      chips:
        t.chips.at(-1) === "REPEAT"
          ? t.chips
          : [...t.chips.slice(0, 60), "RESET", "REPEAT"],
    })),
  },
});
// a grade 3-5 sized machine: four independent transfer cells and one bonding line on one board
const shift = (p, q, r, k) => {
  const o = JSON.parse(JSON.stringify(p));
  o.id += k;
  const m = (a) => ({ q: a.q + q, r: a.r + r });
  if (o.kind === "arm") o.anchor = m(o.anchor);
  else if (o.kind === "glyph") {
    o.glyph.id += k;
    o.glyph.anchor = m(o.glyph.anchor);
  } else o.at = m(o.at);
  return o;
};
const big = { parts: [], tapes: [] };
[
  [-12, 0],
  [-6, 0],
  [6, 0],
  [12, 0],
].forEach(([q, r], i) => {
  const t = g["six-deliveries"].program;
  big.parts.push(...t.parts.map((p) => shift(p, q, r, 100 * (i + 1))));
  big.tapes.push(
    ...t.tapes.map((x) => ({ armId: x.armId + 100 * (i + 1), chips: x.chips })),
  );
});
{
  const t = loop(g["bonded-output"]).program;
  big.parts.push(...t.parts.map((p) => shift(p, 0, 12, 900)));
  big.tapes.push(
    ...t.tapes.map((x) => ({ armId: x.armId + 900, chips: x.chips })),
  );
}
const cases = {
  "six-deliveries (as shipped)": g["six-deliveries"],
  "bonded-output (as shipped)": g["bonded-output"],
  "growth (as shipped)": g["growth"],
  "one arm, 2,000 ticks": open(g["six-deliveries"], 2000),
  "five stations, 64 ticks (studio cap)": open({ program: big }, 64),
  "five stations, 2,000 ticks": open({ program: big }, 2000),
};
fs.writeFileSync(
  "b.jsonl",
  Object.values(cases)
    .map((c) => JSON.stringify(c))
    .join("\n") + "\n",
);
const time = (f) => {
  const w = performance.now();
  while (performance.now() - w < 300) f();
  let n = 0;
  const t = performance.now();
  while (performance.now() - t < 600) {
    f();
    n++;
  }
  return ((performance.now() - t) * 1e3) / n;
};
const native = execFileSync("../target/release/engine", ["bench"], {
  input: fs.readFileSync("b.jsonl"),
  encoding: "utf8",
})
  .trim()
  .split("\n")
  .map((l) => l.split(" ").map(Number));
const {
  instance: { exports: w },
} = await WebAssembly.instantiate(
  fs.readFileSync(
    "../target-wasm/wasm32-unknown-unknown/release/greatwork.wasm",
  ),
);
const put = (s) => {
  const b = Buffer.from(s);
  const p = w.alloc(b.length);
  new Uint8Array(w.memory.buffer, p, b.length).set(b);
  return [p, b.length];
};
const out = [];
let i = 0;
for (const [k, c] of Object.entries(cases)) {
  const ts = time(() => F.runMachine(c.level, c.program)),
    init = time(() => F.createSimState(c.level, c.program));
  const [p, n] = put(JSON.stringify(c)),
    h = w.load(p, n);
  const wa = time(() => w.run(h)),
    wj = time(() => w.run_json(p, n));
  const [ticks, rs] = native[i++];
  if (w.run(h) !== ticks || F.runMachine(c.level, c.program).cycles !== ticks)
    throw k;
  out.push({
    k,
    ticks,
    ts: +ts.toFixed(1),
    ts_setup: +init.toFixed(1),
    native: rs,
    wasm: +wa.toFixed(2),
    wasm_json: +wj.toFixed(2),
    "ts/native": +(ts / rs).toFixed(0),
    "loop only": +((ts - init) / rs).toFixed(0),
    "ts/wasm": +(ts / wa).toFixed(0),
    "ts/wasm_json": +(ts / wj).toFixed(0),
  });
}
console.table(out);
fs.writeFileSync("bench.json", JSON.stringify(out, null, 1));
