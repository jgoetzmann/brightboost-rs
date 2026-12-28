// gen.mjs <seed> <count>: goldens (seed 0) or random valid machines, one JSON case per line, with the
// TypeScript engine's result and trace beside them.
import * as F from "./fixtures.mjs";
import fs from "node:fs";
const seed = +process.argv[2],
  want = +process.argv[3];
let s = (seed * 2654435761) >>> 0 || 1;
const rnd = () => {
    s ^= s << 13;
    s >>>= 0;
    s ^= s >>> 17;
    s ^= s << 5;
    s >>>= 0;
    return s / 4294967296;
  },
  pick = (a) => a[Math.floor(rnd() * a.length)],
  int = (n) => Math.floor(rnd() * n);
const EL = Object.keys(F.ELEMENTS),
  KINDS = Object.keys(F.GLYPHS),
  CH = [
    "GRAB",
    "GRAB",
    "DROP",
    "ROTATE_CW",
    "ROTATE_CW",
    "ROTATE_CCW",
    "WAIT",
    "RESET",
    "REPEAT",
  ];
const recipes = [
  ["simplify", ["fire"]],
  ["duplicate", ["essence", "air"]],
  ["growth", ["water", "earth"]],
  ["affect", ["grass", "fire"]],
  ["affect", ["grass", "air"]],
  ["realize", ["death", "life"]],
  ["compression", ["copper", "copper"]],
  ["refinement", ["diamond", "catalyst"]],
  ["refinement", ["gold", "catalyst"]],
  ["destroy", ["omni"]],
  ["bond_single", ["fire", "water"]],
  ["bond_single", ["copper", "copper"]],
];
function make() {
  const parts = [],
    tapes = [];
  let id = 1;
  const els = [];
  const n = 1 + int(3);
  const tips = [];
  const at = () => F.at(int(9) - 4, int(9) - 4);
  for (let i = 0; i < n; i++) {
    const a = {
      kind: "arm",
      id: id++,
      anchor: at(),
      grabbers: pick([1, 1, 2, 3, 6]),
      reach: pick([1, 1, 2, 3]),
      facing: int(6),
    };
    parts.push(a);
    for (let f = 0; f < 6; f++) tips.push(...F.tips({ ...a, facing: f }));
  }
  const near = () => (rnd() < 0.85 ? { ...pick(tips) } : at());
  for (let i = 0, m = 1 + int(3); i < m; i++) {
    const [k, e] = rnd() < 0.8 ? pick(recipes) : [pick(KINDS), [pick(EL)]];
    els.push(...e);
    parts.push({
      kind: "glyph",
      id,
      glyph: { id: id++, kind: k, anchor: near(), facing: int(6) },
    });
  }
  // feed glyph inputs directly often enough that reactions fire
  for (const g of parts.filter((p) => p.kind === "glyph"))
    if (rnd() < 0.45) {
      const c = F.glyphCells(g.glyph),
        slots =
          g.glyph.kind === "bond_single"
            ? [0, 1]
            : F.GLYPHS[g.glyph.kind].inputSlots;
      const r = recipes.find((r) => r[0] === g.glyph.kind);
      slots.forEach((x, i) => {
        if (rnd() < 0.6)
          parts.push({
            kind: "dispenser",
            id: id++,
            at: c[x],
            element: r ? r[1][i] : pick(EL),
          });
      });
    }
  for (let i = 0, m = 1 + int(4); i < m; i++)
    parts.push({
      kind: "dispenser",
      id: id++,
      at: near(),
      element: els.length && rnd() < 0.8 ? pick(els) : pick(EL),
    });
  for (let i = 0, m = int(3); i < m; i++)
    parts.push({ kind: "acceptor", id: id++, at: near() });
  for (const a of parts.filter((p) => p.kind === "arm"))
    if (rnd() < 0.95) {
      const c = [];
      const len = 1 + int(9);
      for (let i = 0; i < len; i++) c.push(pick(CH));
      if (rnd() < 0.6) c.push("REPEAT");
      tapes.push({ armId: a.id, chips: c });
    }
  if (rnd() < 0.3) parts.reverse();
  if (rnd() < 0.2) tapes.reverse();
  const level = {
    key: "fuzz",
    mode: "open",
    fixedParts: [],
    maxTicks: 20 + int(60),
  };
  if (rnd() < 0.15) level.fixedParts = parts.splice(0, 1);
  if (rnd() < 0.2)
    level.bounds = {
      minQ: -5 - int(6),
      maxQ: 5 + int(6),
      minR: -5 - int(6),
      maxR: 5 + int(6),
    };
  if (rnd() < 0.2) level.walls = [at(), at()];
  return { level, program: { parts, tapes } };
}
// Mutated goldens: rotate the whole machine, then nudge a part, a chip, an element or a target.
const seeds = [
  F.bondedThree(),
  F.bondedThree(true),
  F.bondedThree(),
  F.bondedThree(true),
  F.grown(),
  F.simplified(),
  F.transfer(3),
];
const turnAt = (a, n) => F.rotate(a, n);
function mutate() {
  const c = JSON.parse(JSON.stringify(pick(seeds)));
  const n = int(6),
    d = F.at(int(5) - 2, int(5) - 2),
    mv = (a) => F.add(turnAt(a, n), d);
  for (const p of [...c.program.parts, ...c.level.fixedParts]) {
    if (p.kind === "arm") {
      p.anchor = mv(p.anchor);
      p.facing = (p.facing + n) % 6;
    } else if (p.kind === "glyph") {
      p.glyph.anchor = mv(p.glyph.anchor);
      p.glyph.facing = (p.glyph.facing + n) % 6;
    } else p.at = mv(p.at);
  }
  if (c.level.walls) c.level.walls = c.level.walls.map(mv);
  c.level.maxTicks = 30 + int(50);
  for (const t of c.program.tapes)
    if (rnd() < 0.4 && t.chips.at(-1) !== "REPEAT")
      t.chips.push(...(rnd() < 0.5 ? ["REPEAT"] : ["RESET", "REPEAT"]));
  for (let i = 0, m = int(3); i < m; i++) {
    const k = int(5),
      p = pick(c.program.parts);
    if (k === 0) {
      const t = pick(c.program.tapes);
      if (t.chips.length) t.chips[int(t.chips.length)] = pick(CH);
    } else if (k === 1 && p.kind === "dispenser") p.element = pick(EL);
    else if (k === 2 && p.kind === "arm") p.facing = int(6);
    else if (k === 3 && c.level.targetProduct) {
      const t = c.level.targetProduct;
      if (rnd() < 0.5 && t.bonds.length) t.bonds.splice(int(t.bonds.length), 1);
      else pick(t.atoms).element = pick(EL);
    } else if (k === 4 && c.level.targetProduct)
      c.level.targetCount = 1 + int(5);
  }
  if (rnd() < 0.3) c.program.parts.reverse();
  if (rnd() < 0.2) c.level.mode = "open";
  return c;
}
const cov = {};
const hit = (k) => (cov[k] = (cov[k] ?? 0) + 1);
const out = fs.openSync(`c${seed}.jsonl`, "w"),
  exp = fs.openSync(`e${seed}.txt`, "w");
let ok = 0,
  tries = 0;
const emit = (c) => {
  const tr = [...F.runMachineTraced(c.level, c.program)];
  const r = F.runMachine(c.level, c.program);
  fs.writeSync(out, JSON.stringify(c) + "\n");
  fs.writeSync(exp, JSON.stringify(r) + "\t" + F.serialize(tr) + "\n");
  hit(r.solved ? "solved" : r.error.kind);
  if (r.mirrored) hit("mirrored");
  if (r.produced.length) hit("delivered");
  if (r.produced.some((p) => p.molecule.atoms.length > 1))
    hit("delivered bonded");
  if (tr.some((t) => t.bonds.length)) hit("bonded");
  if (
    tr.some(
      (t) =>
        t.arms.filter((a) => a.held.length).length > 1 &&
        t.arms.some((a, i) =>
          t.arms.some(
            (b, j) => j > i && a.held.some((h) => b.held.includes(h)),
          ),
        ),
    )
  )
    hit("two arms, one atom");
  cov.ticks = (cov.ticks ?? 0) + r.cycles;
  for (const p of r.produced)
    if (p.count > 1 && p.molecule.atoms.length > 1) hit("bonded repeat");
  return r;
};
if (seed === 0) {
  for (const g of F.GOLDENS) {
    emit({ level: g.level, program: g.program });
    ok++;
  }
} else
  while (ok < want) {
    tries++;
    const c = seed >= 10 ? mutate() : make();
    let r;
    try {
      F.createSimState(c.level, c.program);
      r = emit(c);
    } catch (e) {
      const k = String(e.message).split(":")[0].slice(0, 32);
      cov["rejected " + k] = (cov["rejected " + k] ?? 0) + 1;
      continue;
    }
    ok++;
    // aim a target at something this machine really makes, or at its mirror image
    if (r.produced.length && rnd() < 0.6) {
      const p = pick(r.produced);
      const mirror = rnd() < 0.4;
      const t = mirror ? F.reflectMolecule(p.molecule) : p.molecule;
      try {
        emit({
          level: {
            ...c.level,
            mode: "target",
            targetProduct: t,
            targetCount: 1 + int(4),
          },
          program: c.program,
        });
        ok++;
      } catch {}
    }
  }
console.log(
  seed,
  "cases",
  ok,
  JSON.stringify(
    Object.fromEntries(
      Object.entries(cov).filter(([k]) => !k.startsWith("rejected")),
    ),
  ),
  "rejected",
  Object.entries(cov)
    .filter(([k]) => k.startsWith("rejected"))
    .reduce((a, [, v]) => a + v, 0),
);
