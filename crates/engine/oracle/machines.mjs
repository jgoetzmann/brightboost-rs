// Generated machines: mostly valid ones built to make reactions, bonds and shared grips happen, and broken ones
// made by damaging those.
const CHIPS = [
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
const RECIPES = [
  ["simplify", ["fire"]],
  ["duplicate", ["essence", "air"]],
  ["growth", ["water", "earth"]],
  ["affect", ["grass", "fire"]],
  ["affect", ["grass", "air"]],
  ["realize", ["death", "life"]],
  ["unification", ["fire", "water", "air", "earth"]],
  ["compression", ["copper", "copper"]],
  ["refinement", ["diamond", "catalyst"]],
  ["refinement", ["gold", "catalyst"]],
  ["destroy", ["omni"]],
  ["bond_single", ["fire", "water"]],
  ["bond_single", ["copper", "copper"]],
];

export const copy = (value) => JSON.parse(JSON.stringify(value));

export class Machines {
  constructor(ts, random) {
    this.ts = ts;
    this.random = random;
    this.elements = Object.keys(ts.ELEMENTS);
    this.kinds = Object.keys(ts.GLYPHS);
    this.seeds = [
      ts.bondedThree(),
      ts.bondedThree(true),
      ts.bondedThree(),
      ts.bondedThree(true),
      ts.grown(),
      ts.simplified(),
      ts.transfer(3),
    ];
  }

  cell(span = 4) {
    const { random } = this;
    return { q: random.between(-span, span), r: random.between(-span, span) };
  }

  /** A machine from nothing: arms, glyphs within their reach, sources that feed them. */
  build() {
    const { ts, random } = this;
    const parts = [];
    const tapes = [];
    const tips = [];
    let id = random.chance(0.1) ? 900000 : random.int(3);
    for (let i = random.between(1, 3); i > 0; i--) {
      const arm = {
        kind: "arm",
        id: id++,
        anchor: this.cell(),
        grabbers: random.pick([1, 1, 2, 3, 6]),
        reach: random.pick([1, 1, 2, 3]),
        facing: random.int(6),
      };
      parts.push(arm);
      for (let f = 0; f < 6; f++) tips.push(...ts.tips({ ...arm, facing: f }));
    }
    const near = () =>
      random.chance(0.85) ? { ...random.pick(tips) } : this.cell();
    const wanted = [];
    const feeds = [];
    for (let i = random.between(1, 3); i > 0; i--) {
      const [kind, inputs] = random.chance(0.8)
        ? random.pick(RECIPES)
        : [random.pick(this.kinds), [random.pick(this.elements)]];
      wanted.push(...inputs);
      const glyph = { id, kind, anchor: near(), facing: random.int(6) };
      parts.push({ kind: "glyph", id: id++, glyph });
      if (random.chance(0.55)) continue;
      // Feed its inputs directly, often enough that it fires.
      const cells = ts.glyphCells(glyph);
      const slots =
        kind === "bond_single" ? [0, 1] : ts.GLYPHS[kind].inputSlots;
      slots.forEach((slot, n) => {
        if (random.chance(0.75))
          feeds.push({
            at: cells[slot],
            element: inputs[n] ?? random.pick(this.elements),
          });
      });
    }
    for (let i = random.between(1, 4); i > 0; i--)
      feeds.push({
        at: near(),
        element: random.chance(0.8)
          ? random.pick(wanted)
          : random.pick(this.elements),
      });
    for (const { at, element } of feeds)
      parts.push({ kind: "dispenser", id: id++, at, element });
    for (let i = random.int(3); i > 0; i--)
      parts.push({ kind: "acceptor", id: id++, at: near() });
    for (const arm of parts.filter((p) => p.kind === "arm"))
      if (random.chance(0.95)) {
        const chips = Array.from({ length: random.between(0, 9) }, () =>
          random.pick(CHIPS),
        );
        if (random.chance(0.6)) chips.push("REPEAT");
        tapes.push({ armId: arm.id, chips });
      }
    if (random.chance(0.3)) random.shuffle(parts);
    if (random.chance(0.2)) tapes.reverse();
    const level = {
      key: "fuzz",
      mode: "open",
      fixedParts: random.chance(0.15) ? parts.splice(0, random.int(3)) : [],
      maxTicks: random.between(5, 60),
    };
    if (random.chance(0.2))
      level.bounds = {
        minQ: -random.between(5, 10),
        maxQ: random.between(5, 10),
        minR: -random.between(5, 10),
        maxR: random.between(5, 10),
      };
    if (random.chance(0.2)) level.walls = [this.cell(), this.cell(7)];
    if (random.chance(0.1)) level.allowedGlyphs = [...this.kinds];
    return { level, program: { parts, tapes } };
  }

  /** A working machine turned, moved, and changed a little. Two may share a board. */
  vary() {
    const { ts, random } = this;
    const one = this.turned(copy(random.pick(this.seeds)));
    if (random.chance(0.2)) {
      const other = this.turned(copy(random.pick(this.seeds)), 9, 40);
      one.program.parts.push(...other.program.parts);
      one.program.tapes.push(...other.program.tapes);
    }
    const { level, program } = one;
    level.maxTicks = random.between(20, 60);
    for (const { chips } of program.tapes)
      if (random.chance(0.4) && chips.at(-1) !== "REPEAT")
        chips.push(...(random.chance(0.5) ? ["REPEAT"] : ["RESET", "REPEAT"]));
    for (let i = random.int(3); i > 0; i--) {
      const part = random.pick(program.parts);
      const target = level.targetProduct;
      const change = random.int(6);
      if (change === 0) {
        const { chips } = random.pick(program.tapes);
        if (chips.length) chips[random.int(chips.length)] = random.pick(CHIPS);
      } else if (change === 1 && part.kind === "dispenser")
        part.element = random.pick(this.elements);
      else if (change === 2 && part.kind === "arm") part.facing = random.int(6);
      else if (change === 3 && target) {
        if (random.chance(0.5) && target.bonds.length)
          target.bonds.splice(random.int(target.bonds.length), 1);
        else random.pick(target.atoms).element = random.pick(this.elements);
      } else if (change === 4 && target)
        level.targetCount = random.between(1, 5);
      // A second arm on the same matter is how two arms come to pull one atom.
      else if (change === 5) {
        const arm = program.parts.find((p) => p.kind === "arm");
        const tape = program.tapes.find((t) => t.armId === arm?.id);
        if (!tape) continue;
        const id = 700 + i;
        program.tapes.push({ armId: id, chips: [...tape.chips] });
        program.parts.push({
          ...copy(arm),
          id,
          grabbers: random.pick([1, 2, 6]),
        });
      }
    }
    if (random.chance(0.3)) random.shuffle(program.parts);
    if (random.chance(0.2)) {
      level.mode = "open";
      delete level.targetProduct;
      delete level.targetCount;
    }
    return one;
  }

  turned(machine, away = 0, addId = 0) {
    const { ts, random } = this;
    const steps = random.int(6);
    const by = ts.add(this.cell(2), { q: away, r: 0 });
    const move = (a) => ts.add(ts.rotate(a, steps), by);
    for (const p of [...machine.program.parts, ...machine.level.fixedParts]) {
      p.id += addId;
      if (p.kind === "arm") {
        p.anchor = move(p.anchor);
        p.facing = (p.facing + steps) % 6;
      } else if (p.kind === "glyph") {
        p.glyph.id += addId;
        p.glyph.anchor = move(p.glyph.anchor);
        p.glyph.facing = (p.glyph.facing + steps) % 6;
      } else p.at = move(p.at);
    }
    for (const t of machine.program.tapes) t.armId += addId;
    return machine;
  }

  /** The same machine asked for something it really makes, or for its mirror image. */
  aimed(machine, produced) {
    const { ts, random } = this;
    const { molecule } = random.pick(produced);
    const wanted = random.chance(0.4)
      ? ts.reflectMolecule(molecule)
      : copy(molecule);
    return {
      level: {
        ...machine.level,
        mode: "target",
        targetProduct: wanted,
        targetCount: random.between(1, 4),
      },
      program: machine.program,
    };
  }

  /** The same machine with one of its glyphs part of the level, which then offers the learner no such glyph. */
  loaned({ level, program }) {
    const glyph = this.random.pick(
      program.parts.filter((p) => p.kind === "glyph"),
    );
    return {
      level: {
        ...level,
        fixedParts: [...level.fixedParts, glyph],
        allowedGlyphs: this.kinds.filter((kind) => kind !== glyph.glyph.kind),
      },
      program: {
        ...program,
        parts: program.parts.filter(
          (p) => p !== glyph && p.glyph?.kind !== glyph.glyph.kind,
        ),
      },
    };
  }

  /** A bonding line beside its own mirror image, asked for what one of the two makes. */
  twins() {
    const { ts, random } = this;
    const one = this.turned(copy(ts.bondedThree(random.chance(0.5))), 0, 0);
    const other = copy(ts.bondedThree());
    const flip = (a) => ({ q: a.q, r: -a.q - a.r });
    const swap = { ROTATE_CW: "ROTATE_CCW", ROTATE_CCW: "ROTATE_CW" };
    for (const part of other.program.parts) {
      const p = part.glyph ?? part;
      if (p.at) p.at = flip(p.at);
      if (p.anchor) p.anchor = flip(p.anchor);
      // Direction 0 is (1,0), whose mirror image (1,-1) is direction 5.
      if (p.facing !== undefined) p.facing = 5 - p.facing;
    }
    for (const tape of other.program.tapes)
      tape.chips = tape.chips.map((chip) => swap[chip] ?? chip);
    const { program } = this.turned(other, 30, 100);
    return {
      level: one.level,
      program: {
        parts: [...one.program.parts, ...program.parts],
        tapes: [...one.program.tapes, ...program.tapes],
      },
    };
  }

  /**
   * Two arms bring an atom each to a source on the tick it fires again: three atoms on one cell, where the
   * part to blame decides which of them the error names.
   */
  threeOnASource() {
    const { random } = this;
    const ids = random.shuffle([1, 2, 3, 4, 5, 6]);
    const arm = (id, q, r, facing, chips) => [
      {
        kind: "arm",
        id,
        anchor: { q, r },
        facing,
        reach: 1,
        grabbers: 1,
      },
      { armId: id, chips },
    ];
    const source = (id, q, r) => ({
      kind: "dispenser",
      id,
      at: { q, r },
      element: random.pick(this.elements),
    });
    const bring = ["GRAB", "WAIT", "ROTATE_CW"];
    const arms = [
      arm(ids[0], 1, 0, 2, bring),
      arm(ids[1], -1, 0, 5, bring),
      arm(ids[2], 1, -1, 2, ["GRAB", "ROTATE_CCW"]),
    ];
    const machine = this.turned(
      {
        level: { key: "three", mode: "open", fixedParts: [], maxTicks: 8 },
        program: {
          parts: random.shuffle([
            source(ids[3], 0, 0),
            source(ids[4], 0, 1),
            source(ids[5], 0, -1),
            ...arms.map(([part]) => part),
          ]),
          tapes: arms.map(([, tape]) => tape),
        },
      },
      random.between(0, 5),
    );
    for (const part of machine.program.parts)
      if (part.at) part.at = { r: part.at.r, q: part.at.q };
    return machine;
  }

  /** JSON text for a value, in shapes `JSON.stringify` would not choose: shuffled keys, `3.0`, `-0`, `3e0`. */
  text(value, strange) {
    const { random } = this;
    const write = (v) => {
      if (Array.isArray(v)) return `[${v.map(write).join(",")}]`;
      if (v && typeof v === "object") {
        const keys = Object.keys(v);
        if (strange && random.chance(0.3)) random.shuffle(keys);
        const fields = keys.map((k) => `${JSON.stringify(k)}:${write(v[k])}`);
        // A repeated key: the last one counts.
        if (strange && keys.length && random.chance(0.02))
          fields.unshift(`${JSON.stringify(random.pick(keys))}:null`);
        return `{${fields.join(strange && random.chance(0.1) ? " , " : ",")}}`;
      }
      if (typeof v === "number" && strange && random.chance(0.1)) {
        if (Object.is(v, 0)) return random.pick(["-0", "0.0", "0e5", "-0.0"]);
        if (/^-?\d+$/.test(String(v)))
          return random.pick([`${v}.0`, `${v}e0`, `${v}.00E+0`]);
      }
      return Object.is(v, -0) ? "-0" : JSON.stringify(v);
    };
    return write(value);
  }

  junk() {
    const { random } = this;
    return random.pick([
      null,
      true,
      false,
      0,
      -0,
      1,
      2,
      3,
      6,
      -1,
      1.5,
      64,
      65,
      -65,
      256,
      257,
      1e6,
      1000001,
      9007199254740993,
      1e300,
      "",
      "x",
      "T8",
      "arm",
      "open",
      "target",
      "constructor",
      "toString",
      "MOVE_PLUS",
      "PIVOT_CW",
      "GRAB",
      "essence",
      "track",
      [],
      [0],
      {},
      { q: 0, r: 0 },
      { q: 1 },
      { q: 0, r: 0, s: 0 },
      "\ud83d\ude00".repeat(48),
      "\ud83d\ude00".repeat(49),
      "\ud800",
    ]);
  }

  /** Breaks one thing somewhere in a JSON tree, in place. */
  damage(root) {
    const { random } = this;
    const places = [];
    const visit = (v) => {
      if (!v || typeof v !== "object") return;
      for (const k of Object.keys(v)) {
        places.push([v, k]);
        visit(v[k]);
      }
    };
    visit(root);
    const [parent, key] = random.pick(places);
    const value = parent[key];
    switch (random.int(9)) {
      case 0:
        if (Array.isArray(parent)) parent.splice(key, 1);
        else delete parent[key];
        break;
      case 1:
        if (Array.isArray(parent)) parent.push(copy(value ?? null));
        else
          parent[random.pick(["extra", "id", "__proto", "0"])] = copy(
            value ?? null,
          );
        break;
      case 2:
      case 3:
        if (typeof value === "number") {
          parent[key] = random.pick([
            value + 1,
            value - 1,
            -value,
            value + 0.5,
            value * 64,
            value + 300,
            1e6 + 1,
          ]);
          break;
        }
        if (typeof value === "string") {
          parent[key] = random.pick([
            random.pick(this.elements),
            random.pick(this.kinds),
            random.pick(CHIPS),
            "MOVE_MINUS",
            "PIVOT_CCW",
            "track",
            "acceptor",
            "arm",
            value + "x",
            value.toLowerCase(),
          ]);
          break;
        }
        parent[key] = this.junk();
        break;
      case 4: {
        // Something from elsewhere in the same machine.
        const [p, k] = random.pick(places);
        parent[key] = p[k] === undefined ? null : copy(p[k]);
        break;
      }
      case 5:
        if (value && typeof value === "object" && !Array.isArray(value))
          value[random.pick(["note", "kind", "order", "r"])] = this.junk();
        else parent[key] = this.junk();
        break;
      default:
        parent[key] = this.junk();
    }
  }

  /** Machines wrong in one deliberate way that random damage seldom hits. */
  misfit() {
    const { random } = this;
    const machine = random.chance(0.5) ? this.build() : this.vary();
    const { level, program } = machine;
    switch (random.int(8)) {
      case 0:
        level.key = "T8";
        break;
      case 1:
        level.mode = "open";
        if (random.chance(0.5)) level.targetCount = 1;
        else level.targetProduct = null;
        break;
      case 2:
        level.bounds = { minQ: -2, maxQ: 2, minR: -1, maxR: 1 };
        break;
      case 3:
        level.bounds = random.pick([
          { minQ: 3, maxQ: 2, minR: -9, maxR: 9 },
          { minQ: -9, maxQ: 9, minR: 1, maxR: 0 },
          { minQ: -257, maxQ: 9, minR: -9, maxR: 9 },
          { minQ: -9, maxQ: 9, minR: -9 },
          { minQ: -9, maxQ: 9, minR: -9, maxR: 9, minS: 0 },
        ]);
        break;
      case 4:
        level.walls = this.random
          .shuffle([...program.parts, ...level.fixedParts])
          .slice(0, 3)
          .map((p) => ({ ...(p.at ?? p.anchor ?? p.glyph.anchor) }));
        break;
      case 5:
        level.allowedGlyphs = [
          random.pick(this.kinds),
          random.pick(this.kinds),
        ];
        break;
      case 6:
        level.allowedGlyphs = random.pick([
          [...this.kinds, "destroy"],
          ["bond"],
          [],
          [null],
          ["toString"],
        ]);
        break;
      default:
        level.mode = "target";
        level.targetCount = random.pick([0, 1, 1024, 1025]);
        level.targetProduct = random.pick([
          // Two pieces, a bond two steps long, a bond to nowhere, a lone far atom.
          { atoms: [this.atom(0, 0), this.atom(1, 0)], bonds: [] },
          {
            atoms: [this.atom(0, 0), this.atom(2, 0)],
            bonds: [{ a: 0, b: 1, order: 1 }],
          },
          { atoms: [this.atom(0, 0)], bonds: [{ a: 0, b: 1, order: 1 }] },
          { atoms: [this.atom(65, 0)], bonds: [] },
          { atoms: [this.atom(64, -64)], bonds: [] },
          {
            atoms: [this.atom(0, 0), this.atom(1, 0)],
            bonds: [{ a: 1, b: 0, order: 3 }],
          },
        ]);
    }
    return machine;
  }

  atom(q, r) {
    return { element: this.random.pick(this.elements), at: { q, r } };
  }

  /** Machines that run into a ceiling, each of which random damage would never reach. */
  oversized() {
    const { random } = this;
    const machine = copy(this.ts.transfer(2));
    const { level, program } = machine;
    const many = (n, make) => Array.from({ length: n }, (_, i) => make(i));
    const spread = (i) => ({ q: (i % 60) - 30, r: Math.floor(i / 60) + 3 });
    switch (random.int(9)) {
      case 0:
        program.parts.push(
          ...many(random.between(124, 127), (i) => ({
            kind: "acceptor",
            id: 100 + i,
            at: spread(i),
          })),
        );
        break;
      case 1:
        program.tapes = many(random.pick([128, 129]), () =>
          copy(program.tapes[0]),
        );
        break;
      case 2:
        program.tapes[0].chips = many(random.pick([4096, 4097]), () => "WAIT");
        // A tape too long is not read, so this goes unreported in one.
        if (random.chance(0.5)) program.tapes[0].chips[7] = "JUMP";
        break;
      case 3:
        program.parts.push({ ...copy(program.parts[0]), id: 9 });
        program.tapes = [1, 9].map((armId) => ({
          armId,
          chips: many(random.pick([2048, 2049]), () => "WAIT"),
        }));
        level.maxTicks = 5;
        break;
      case 4:
        level.walls = many(random.pick([1024, 1025]), (i) => ({
          q: (i % 100) - 50,
          r: Math.floor(i / 100) + 3,
        }));
        break;
      case 5:
        level.walls = many(80, () => ({ q: 5, r: 5 }));
        break;
      case 6:
        level.maxTicks = random.pick([8192, 8193, 10000, 10001]);
        program.parts = many(random.pick([1, 2, 3]), (i) => ({
          kind: "dispenser",
          id: i,
          at: spread(i),
          element: "fire",
        }));
        program.tapes = [];
        if (level.maxTicks === 10000 && program.parts.length < 2)
          program.parts.push({ ...program.parts[0], id: 7, at: spread(9) });
        break;
      case 7: {
        const n = random.pick([128, 129]);
        level.targetProduct = {
          atoms: many(n, (i) => ({
            element: "air",
            at: { q: i % 100, r: Math.floor(i / 100) },
          })),
          bonds: many(n - 1, (i) => ({ a: i, b: i + 1, order: 1 })),
        };
        break;
      }
      default:
        level.key = random.pick([
          "\ud83d\ude00".repeat(48),
          "a".repeat(97),
          "\ud83d\ude00".repeat(48) + "a",
          "é".repeat(96),
        ]);
    }
    return machine;
  }
}
