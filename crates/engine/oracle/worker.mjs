// worker.mjs <bundle> <out> <options as JSON>: runs the real TypeScript on one chunk of generated inputs and
// writes a line for each: what was asked, the input, and what TypeScript answered. `differential` reads them.
import fs from "node:fs";
import { Machines, copy } from "./machines.mjs";
import { Random } from "./random.mjs";
import { small } from "./small.mjs";

const [bundle, out, options] = process.argv.slice(2);
const { seed, chunk, valid, invalid, drafts } = JSON.parse(options);
const ts = await import(bundle);
const random = new Random(seed * 1000 + chunk);
const machines = new Machines(ts, random);

const file = out === "-" ? 1 : fs.openSync(out, "w");
let buffer = [];
let buffered = 0;
const flush = () => {
  const bytes = Buffer.from(buffer.join(""));
  for (let at = 0; at < bytes.length; )
    at += fs.writeSync(file, bytes, at, bytes.length - at);
  buffer = [];
  buffered = 0;
};
const emit = (...fields) => {
  const line = fields.join("\t") + "\n";
  buffer.push(line);
  buffered += line.length;
  if (buffered > 1 << 20) flush();
};

/** What the machines did, so that a generator gone dull is noticed. */
const seen = {};
const count = (what, n = 1) => (seen[what] = (seen[what] ?? 0) + n);

const plain = (_, v) => (v instanceof Map || v instanceof Set ? [...v] : v);
const stateText = ({ level, program, ...state }) =>
  JSON.stringify(state, plain);

/** Every tick's whole state, tick 0 included, from the iterator both public paths use. */
function run(text) {
  const { level, program } = JSON.parse(text);
  const result = ts.runMachine(level, program);
  const states = [stateText(ts.createSimState(level, program))];
  let ticks = 0;
  for (const state of ts.simulate(level, program)) {
    states.push(stateText(state));
    ticks++;
    const held = [...state.arms.values()].flatMap((a) => a.held);
    if (new Set(held).size < held.length) count("ticks with a shared grip");
    if (state.bonds.length) count("ticks with bonds");
    if (state.deliveredThisTick.length > 1) count("double deliveries");
  }
  emit("run", text, JSON.stringify(result), ...states);
  count("valid machines");
  count("ticks", ticks);
  count(result.solved ? "solved" : result.error.kind);
  if (result.mirrored) count("mirrored");
  if (result.solved && result.cycles === level.maxTicks)
    count("solved on the last tick");
  if (
    result.solved &&
    result.produced.some((p) => ts.isMirrorOf(p.molecule, level.targetProduct))
  )
    count("solved beside a mirror image");
  const barred = (p) =>
    p.kind === "glyph" && !level.allowedGlyphs.includes(p.glyph.kind);
  if (level.allowedGlyphs && level.fixedParts.some(barred))
    count("fixed glyph not on offer");
  if (result.produced.length > 1) count("several products");
  if (result.produced.some((p) => p.molecule.bonds.length))
    count("bonded products");
  if (result.produced.some((p) => p.molecule.bonds.length && p.count > 1))
    count("bonded products again");
  if (result.error?.kind === "collision") {
    const last = JSON.parse(states.at(-1));
    const cells = last.atoms.map(([, a]) => ts.key(a.at));
    if (new Set(cells).size === cells.length) count("walls, edges and splits");
    if (new Set(cells).size === cells.length - 2) count("three on a cell");
  }
  if (/"error":.*"at":\{"r"/.test(JSON.stringify(result)))
    count("errors written r first");
  return result;
}

/** What `validateMachine` says, whatever the input. */
function check(level, program) {
  const findings = ts.validateMachine(JSON.parse(level), JSON.parse(program));
  emit("check", level, program, JSON.stringify(findings));
  for (const { code } of findings) count(code);
  count(findings.length ? "invalid machines" : "checked and valid");
  if (findings.length === 64) count("findings cut at 64");
  return findings;
}

if (chunk === 0) {
  for (const { name, level, program } of ts.GOLDENS) {
    const text = JSON.stringify({ level, program });
    const trace = ts.traceBytes(ts.runMachineTraced(level, program));
    emit(
      "golden",
      name,
      text,
      JSON.stringify(ts.runMachine(level, program)),
      trace,
    );
    run(text);
    count("goldens");
  }
}

while ((seen["valid machines"] ?? 0) < valid) {
  let machine;
  if (random.chance(0.01)) machine = machines.threeOnASource();
  else if (random.chance(0.01)) machine = machines.twins();
  else machine = random.chance(0.6) ? machines.build() : machines.vary();
  const hasGlyph = machine.program.parts.some((p) => p.kind === "glyph");
  if (hasGlyph && random.chance(0.05)) machine = machines.loaned(machine);
  const strange = random.chance(0.3);
  if (ts.validateMachine(machine.level, machine.program).length) {
    count("generated and refused");
    continue;
  }
  const result = run(machines.text(machine, strange));
  if (result.solved && random.chance(0.3)) {
    // Just enough time, and one tick too little.
    for (const maxTicks of [result.cycles, result.cycles - 1])
      if (maxTicks > 0)
        run(
          machines.text(
            { ...machine, level: { ...machine.level, maxTicks } },
            strange,
          ),
        );
  }
  if (result.produced.length && random.chance(0.6)) {
    const aimed = machines.aimed(machine, result.produced);
    // A mirrored or far-flung product can fall outside the target's own limits.
    if (!ts.validateMachine(aimed.level, aimed.program).length)
      run(machines.text(aimed, strange));
  }
}

while ((seen["invalid machines"] ?? 0) < invalid) {
  let machine;
  if (random.chance(0.03)) machine = machines.oversized();
  else if (random.chance(0.15)) machine = machines.misfit();
  else {
    machine = random.chance(0.5) ? machines.build() : machines.vary();
    for (let i = random.pick([1, 1, 1, 2, 4]); i > 0; i--)
      machines.damage(machine);
    if (random.chance(0.01))
      machine[random.pick(["level", "program"])] = machines.junk();
  }
  const text = (v) =>
    machines.text(v === undefined ? null : v, random.chance(0.2));
  check(text(machine.level), text(machine.program));
}

/** The server's own save, on a database that remembers nothing. */
async function save(content, stored) {
  let row = null;
  let best = null;
  const tx = {
    $queryRaw: async () => [{ id: "x" }],
    creation: {
      findFirst: async () => null,
      create: async ({ data }) =>
        (row = { id: data.id, courseId: "c", updatedAt: new Date(0), ...data }),
    },
    gamePersonalBest: {
      findUnique: async () => null,
      upsert: async ({ create }) => (best = create.meta),
    },
  };
  await ts.saveMachine(tx, {
    id: "00000000-0000-4000-8000-000000000000",
    courseId: "c",
    studentId: "s",
    expectedRevision: null,
    content,
  });
  let finished = false;
  const progress = {
    createMany: async () => {},
    updateMany: async () => ((finished = true), { count: 1 }),
    findUniqueOrThrow: async () => ({}),
  };
  const finishTx = { creation: { findFirst: async () => row }, progress };
  await ts.finishGreatWork(finishTx, {
    proof: { id: row.id, revision: 1 },
    timeSpentS: 0,
  });
  return { row, best, finished };
}

function draft() {
  const band = random.chance(0.5) ? "g3_5" : "k2";
  const upper = band === "g3_5";
  const made = copy(
    ts.starterStudioDraft(
      random.pick(["en", "es-MX", "vi"]),
      random.chance(0.5),
      band,
    ),
  );
  // The TypeScript draws the name from Math.random, which a seed cannot name.
  const [adj1, adj2, noun] =
    made.nameSeed.poolLocale === "es"
      ? [
          ["curious", "little", "brave"],
          ["star", "moon", "sun"],
          ["spark", "wheel", "machine"],
        ]
      : [
          ["brave", "little", "clever"],
          ["copper", "sun", "moon"],
          ["forge", "machine", "wheel"],
        ];
  Object.assign(made.nameSeed, {
    adj1: `a1.${random.pick(adj1)}`,
    adj2: `a2.${random.pick(adj2)}`,
    noun: `n.${random.pick(noun)}`,
  });
  made.iterations = random.int(200);
  const chips = upper
    ? ["GRAB", "ROTATE_CW", "ROTATE_CCW", "DROP", "WAIT", "RESET", "REPEAT"]
    : ["GRAB", "ROTATE_CW", "DROP"];
  if (random.chance(0.6))
    made.program.tapes[0].chips = Array.from(
      { length: random.between(0, upper ? 12 : 3) },
      () => random.pick(chips),
    );
  if (random.chance(0.3))
    made.program.tapes[0].chips = upper
      ? ["GRAB", "ROTATE_CW", "DROP", "ROTATE_CCW", "REPEAT"]
      : ["GRAB", "ROTATE_CW", "DROP"];
  if (made.levelKey === null) {
    if (random.chance(0.6)) {
      const kind = random.pick(machines.kinds);
      const id = 10;
      const anchor = { q: random.between(-2, 2), r: random.between(-2, 2) };
      made.program.parts.push({
        kind: "glyph",
        id,
        glyph: { id, kind, anchor, facing: random.int(6) },
      });
    }
    if (random.chance(0.4)) {
      made.mode = "target";
      made.targetCount = random.between(1, 3);
      made.targetProduct = {
        atoms: [
          {
            element: random.pick(["water", "water", "fire"]),
            at: { q: 0, r: 0 },
          },
        ],
        bonds: [],
      };
    }
  }
  return made;
}

for (let i = 0; i < drafts; i++) {
  const made = draft();
  if (random.chance(0.5)) {
    machines.damage(made);
    if (random.chance(0.3)) machines.damage(made);
  } else if (made.levelKey && random.chance(0.4)) {
    // A lesson with its own settings changed: each is valid on its own and wrong for a lesson.
    const change = random.int(4);
    if (change === 0) made.targetCount = random.between(1, 3);
    else if (change === 1) made.targetProduct.atoms[0].element = "fire";
    else if (change === 2)
      made.program.parts.push({ kind: "acceptor", id: 20, at: { q: 2, r: 2 } });
    else made.program.parts.push({ ...copy(made.program.parts[0]), id: 20 });
  } else if (random.chance(0.05)) {
    const { program } = made;
    const list = random.pick([program.parts, program.tapes]);
    while (list.length < random.pick([64, 65])) list.push(copy(list[0]));
  }
  const text = machines.text(made, random.chance(0.2));
  let parsed;
  try {
    parsed = ts.parseStudioDraft(JSON.parse(text));
  } catch (error) {
    emit(
      "bad-draft",
      text,
      error.message,
      JSON.stringify(error.findings ?? null),
    );
    count(`draft ${error.message}`);
    count("invalid drafts");
    continue;
  }
  const { row, best, finished } = await save(parsed);
  const { lastRun } = row.content;
  emit(
    "draft",
    text,
    JSON.stringify(ts.verifyStudioDraft(parsed)),
    lastRun.verifiedAt,
    JSON.stringify(lastRun),
    row.title,
    JSON.stringify(ts.studioLevel(parsed)),
    JSON.stringify(parsed),
    best ? Object.keys(best.byTarget)[0] : "",
    finished,
  );
  count("valid drafts");
  if (best) count("personal bests");
  if (finished) count("finished drafts");
}

small({ ts, random, machines, emit, count, first: chunk === 0 });
flush();
process.stderr.write(JSON.stringify(seen) + "\n");
