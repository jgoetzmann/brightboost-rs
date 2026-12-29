// node crates/engine/oracle/mutants.mjs [--jobs 2] [--only TEXT]
//
// Proves the differential test can fail. Plants each bug below in a copy of the engine and shared crates, alone,
// builds it and asks it the questions the TypeScript has already answered. Every one must be caught. The copies
// live under target/, so no planted bug is ever part of a shipped build. A few minutes.
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { root, target } from "./bundle.mjs";

const options = { jobs: 2, only: "" };
for (let i = 2; i < process.argv.length; i += 2) {
  const name = process.argv[i].replace(/^--/, "");
  if (!(name in options)) throw new Error(`unknown option ${process.argv[i]}`);
  options[name] =
    name === "only" ? process.argv[i + 1] : Number(process.argv[i + 1]);
}

const sim = "engine/src/sim.rs";
const cells = "engine/src/cells.rs";
const board = "engine/src/board.rs";
const molecule = "engine/src/molecule.rs";
const chemistry = "engine/src/chemistry.rs";
const validation = "engine/src/validation.rs";
const studio = "engine/src/studio.rs";
const number = "shared/src/js/number.rs";
const lagoon = "shared/src/progression/lagoon.rs";
const workshop = "shared/src/progression/workshop.rs";
const reedlight = "shared/src/progression/reedlight.rs";

/**
 * What is wrong, where, the text it replaces (which must occur exactly once) and the bug. A fifth field says why
 * the bug cannot change any valid input; such a bug must survive, or the reason is false.
 */
const BUGS = [
  [
    "a source rests one tick too few",
    sim,
    "DISPENSER_COOLDOWN: i32 = 2",
    "DISPENSER_COOLDOWN: i32 = 1",
  ],
  [
    "a source sees atoms made earlier in the same tick",
    sim,
    "find_at(&self.atoms[..before], dispenser.at.at)",
    "find_at(&self.atoms, dispenser.at.at)",
    "an atom made this tick stands on another source, and GW_PART_OVERLAP keeps two sources off one cell",
  ],
  [
    "RESET goes the long way from opposite",
    board,
    "1..=3 => Turn::Clockwise",
    "1..=2 => Turn::Clockwise",
  ],
  ["a finished tape starts over", sim, "None => state.pointer,", "None => 0,"],
  [
    "a bonded molecule is left behind",
    sim,
    "connected(*held, bonds, component);",
    "connected(*held, &[], component);",
  ],
  [
    "two arms pulling one atom apart is no collision",
    sim,
    "let mut clear = !split;",
    "let mut clear = true;",
  ],
  [
    "walls are ignored",
    sim,
    "(walls.is_empty() || walls.binary_search(&atom.at).is_err())",
    "true",
  ],
  [
    "the first collision ignores who moved",
    sim,
    "candidates.push((atom.at, owner(i).min(owner(other)), atom.id));",
    "candidates.push((atom.at, 0, atom.id));",
  ],
  [
    "an atom reacts twice in a tick",
    sim,
    "taken.iter().any(|atom| transformed.contains(&atom.id))",
    "false",
    "products stand on their own glyph, each glyph acts once a tick, and GW_PART_OVERLAP keeps glyphs apart",
  ],
  [
    "a reaction makes atoms where one already stands",
    sim,
    "|| def.outputs.iter().any(blocked)",
    "|| (false && def.outputs.iter().any(blocked))",
  ],
  [
    "a grip outlives the atom it held",
    sim,
    "state.held.retain(|id| !gone(*id));\n        }\n        true",
    "state.held.retain(|_| true);\n        }\n        true",
  ],
  [
    "a transformed atom gets a new id in place",
    sim,
    "Some(old) => old.id,",
    "Some(old) if old.id < 0 => old.id,\n                Some(_) => { self.next_atom_id += 1; self.next_atom_id - 1 }",
  ],
  [
    "the limit beats a win on the last tick",
    sim,
    "        if self.solved() {\n            return;\n        }\n        if tick",
    "        if self.solved() && tick < self.machine.max_ticks {\n            return;\n        }\n        if tick",
  ],
  [
    "a stall is called while a source could still fire",
    sim,
    ".all(|source| find_at(&self.atoms, source.dispenser.at.at).is_some())",
    ".all(|_| true)",
    "on a tick when nothing changed every source is covered: a clear, ready one fires, and one still resting is under the atom it made the tick before, since no arm can grab and move it in one tick and nothing else may share its cell",
  ],
  [
    "a turn already claimed is claimed only from one side",
    sim,
    "1 << (state.facing * 2 + i32::from(turn == Turn::Clockwise))",
    "1 << state.facing",
  ],
  [
    "a mirror image is reported for a solved run",
    sim,
    "let mirrored = !solved\n            &&",
    "let mirrored = true\n            &&",
  ],
  ["a cell keeps last tick's atom", cells, "tick) != tick", "tick) + 1 < tick"],
  [
    "a sweep loses its last cell",
    board,
    "visit(from);\n    if",
    "if radius > 2 { return; }\n    visit(from);\n    if",
  ],
  [
    "only five rotations are compared",
    molecule,
    "== 1 { 1 } else { 6 }",
    "== 1 { 1 } else { 5 }",
  ],
  [
    "a triple bond counts as a single one",
    molecule,
    "order != 2).then_some(Bond { a, b, order })",
    "order != 2).then_some(Bond { a, b, order: 1 })",
  ],
  [
    "a duplicated bond is reported after a bad one",
    molecule,
    "if edges.len() < bonds.len()",
    "if edges.len() < bonds.len() && edges.is_empty()",
  ],
  [
    "compression takes two different rungs",
    chemistry,
    "&& rung.is_none_or(|rung| rung == *atom)",
    "",
  ],
  [
    "Emerald is the top of the ladder",
    chemistry,
    "Emerald | Diamond => Diamond,",
    "Emerald => Emerald,\n            Diamond => Diamond,",
  ],
  [
    "affecting tries life before death",
    chemistry,
    "&[ReactionId::AffectDeath, ReactionId::AffectLife]",
    "&[ReactionId::AffectLife, ReactionId::AffectDeath]",
  ],
  [
    "fixed parts are held to the learner's glyph list",
    validation,
    ".map(|part| (part, None))",
    ".map(|part| (part, own_allowed))",
  ],
  [
    "arms are held to the overlap rule",
    validation,
    'findings.add("GW_PLACEMENT_BOUNDS", path);\n                }\n            }\n            Part::Glyph',
    'findings.add("GW_PLACEMENT_BOUNDS", path);\n                }\n                covered.push(arm.shape.anchor);\n            }\n            Part::Glyph',
  ],
  [
    "the spawn budget rounds down",
    validation,
    "number::ceil(ticks / 2.0)",
    "number::floor(ticks / 2.0)",
  ],
  [
    "a level key is measured in bytes",
    validation,
    "key.utf16_len()",
    "key.as_str().map_or(0, str::len)",
  ],
  [
    "a tape too long is read all the same",
    validation,
    'findings.add("GW_TAPE_BUDGET", path);\n            continue;',
    'findings.add("GW_TAPE_BUDGET", path);',
  ],
  [
    "an extra field is reported after a duplicate id",
    validation,
    "        ids.push(id);\n",
    "        ids.push(id);\n        if findings.0.len() > 1 { let n = findings.0.len(); findings.0.swap(n - 1, n - 2); }\n",
  ],
  ["a lesson takes two arms", studio, "|| own.len() > 1", "|| own.len() > 2"],
  [
    "a return loop counts as finished unsolved",
    studio,
    "&& (self.lesson != Some(Lesson::ReturnLoop) || solved)",
    "",
  ],
  [
    "halves round away from zero",
    number,
    "if x - floor >= 0.5 { floor + 1.0 } else { floor }",
    "if x < 0.0 { -trunc(0.5 - x) } else { trunc(x + 0.5) }",
  ],
  [
    "a tie between two shortest forms takes the upper",
    number,
    "if tie { lower }",
    "if false && tie { lower }",
  ],
  [
    "a wrong multiplier in the lagoon draw",
    lagoon,
    "0x735A_2D97",
    "0x735A_2D99",
  ],
  ["a Peek is not settled", lagoon, "state = settled(bit);", ""],
  [
    "a report exactly at the closeness limit is close",
    reedlight,
    ".abs() < CLOSE",
    ".abs() <= CLOSE",
  ],
  [
    "a repair with two answers is accepted",
    workshop,
    "(Some(wheel), None) = (possible.next(), possible.next())",
    "(Some(wheel), _) = (possible.next(), possible.next())",
    "drive / wheel is different for each wheel, so at most one wheel gives the goal",
  ],
];

const work = path.join(target, "mutants");
const answers = path.join(work, "answers");
fs.rmSync(work, { recursive: true, force: true });
// A quarter of the usual questions. A bug this many miss is a hole worth knowing about.
const asked = spawnSync(
  process.execPath,
  [
    path.join(path.dirname(fileURLToPath(import.meta.url)), "run.mjs"),
    ..."--machines 6000 --invalid 8000 --drafts 4000 --chunks 4 --keep".split(
      " ",
    ),
    answers,
  ],
  { cwd: root, stdio: "inherit" },
);
if (asked.status !== 0) process.exit(asked.status ?? 1);
const files = fs.readdirSync(answers).map((name) => path.join(answers, name));

/** A workspace with nothing in it but the two crates. */
function copyWorkspace(dir) {
  for (const crate of ["engine", "shared"])
    for (const part of ["Cargo.toml", "src", "examples"]) {
      const from = path.join(root, "crates", crate, part);
      if (fs.existsSync(from))
        fs.cpSync(from, path.join(dir, "crates", crate, part), {
          recursive: true,
        });
    }
  const manifest = fs.readFileSync(path.join(root, "Cargo.toml"), "utf8");
  // Planted code need not be tidy, so warnings about it are nobody's business.
  fs.writeFileSync(
    path.join(dir, "Cargo.toml"),
    manifest.replace(
      /^members = .*$/m,
      'members = ["crates/engine", "crates/shared"]',
    ),
  );
}

const command = (name, args, cwd, input) =>
  new Promise((resolve) => {
    const child = spawn(name, args, {
      cwd,
      stdio: [input ? fs.openSync(input) : "ignore", "ignore", "pipe"],
      env: { ...process.env, CARGO_TARGET_DIR: path.join(cwd, "target") },
    });
    let err = "";
    child.stderr.on("data", (data) => (err += data));
    child.on("close", (status) => resolve({ status, err }));
  });

const compare = (dir) => path.join(dir, "target/gate/examples/differential");
const build = (dir) =>
  command(
    "cargo",
    [
      "build",
      "--quiet",
      "--offline",
      "--profile",
      "gate",
      "-p",
      "brightboost-engine",
      "--example",
      "differential",
      "-j",
      "2",
    ],
    dir,
  );

/** Which answer file first disagrees, or null. */
async function caught(dir) {
  for (const file of files) {
    const { status, err } = await command(compare(dir), [], dir, file);
    // A panic is a catch too, but it must be this program that failed and not the shell around it.
    if (status !== 0) return err.trim().split("\n")[0].slice(0, 160);
  }
  return null;
}

const queue = BUGS.filter(([title]) => title.includes(options.only));
const survivors = [];
const proven = [];
const broken = [];
async function worker(index) {
  const dir = path.join(work, String(index));
  copyWorkspace(dir);
  const clean = await build(dir);
  if (clean.status !== 0) throw new Error(clean.err);
  if (index === 0 && (await caught(dir)))
    throw new Error("the unchanged copy already differs");
  for (let bug = queue.shift(); bug; bug = queue.shift()) {
    const [title, file, from, to, harmless] = bug;
    const full = path.join(dir, "crates", file);
    const good = fs.readFileSync(full, "utf8");
    if (good.split(from).length !== 2) {
      broken.push(title);
      console.log(`STALE     ${title}: its text is not in ${file} once`);
      continue;
    }
    fs.writeFileSync(
      full,
      good.replace(from, () => to),
    );
    const built = await build(dir);
    const how = built.status === 0 ? await caught(dir) : null;
    if (built.status !== 0) {
      broken.push(title);
      console.log(`UNBUILT   ${title}\n${built.err}`);
    } else if (harmless) {
      console.log(
        `${how ? "NOT HARMLESS" : "harmless "} ${title}: ${harmless}`,
      );
      (how ? survivors : proven).push(title);
    } else if (how) console.log(`caught    ${title}  [${how}]`);
    else {
      survivors.push(title);
      console.log(`SURVIVED  ${title}`);
    }
    fs.writeFileSync(full, good);
  }
}
const planted = queue.length;
await Promise.all(Array.from({ length: options.jobs }, (_, i) => worker(i)));
console.log(
  `${planted} planted, ${planted - survivors.length - broken.length - proven.length} caught, ${proven.length} harmless as proven, ${survivors.length} survived, ${broken.length} not tried`,
);
process.exit(survivors.length + broken.length ? 1 : 0);
