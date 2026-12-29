// Every small function: the engine's geometry and chemistry, molecules, JSON and numbers, and all of
// src/shared/progression. `call` lines carry the function, its arguments as JSON, and the answer.

/** `-0` and `NaN` survive this. Everything else is `JSON.stringify`. */
export function exact(value) {
  if (typeof value === "number")
    return Object.is(value, -0) ? "-0" : String(value);
  if (Array.isArray(value)) return `[${value.map(exact).join(",")}]`;
  if (value && typeof value === "object")
    return `{${Object.entries(value)
      .map(([k, v]) => `${JSON.stringify(k)}:${exact(v)}`)
      .join(",")}}`;
  return JSON.stringify(value) ?? "undefined";
}

export function small({ ts, random, machines, emit, count, first }) {
  const { advanced, lagoon, reedlight, stemSetIds, workshop } = ts;
  const call = (name, args, answer) => {
    emit("call", name, exact(args), exact(answer));
    count("function calls");
  };
  const repeat = (n, make) => {
    for (let i = 0; i < n; i++) make(i);
  };
  const cell = () => machines.cell(random.pick([1, 3, 12]));
  const float = () =>
    random.pick([
      () => random.next(),
      () => (random.next() - 0.5) * 10 ** random.between(-12, 25),
      () => random.between(-300, 300) / 20,
      () => random.between(-9, 9) + 0.5,
      () => random.between(-5, 5),
      () =>
        new Float64Array(
          new Uint32Array([random.int(2 ** 32), random.int(2 ** 32)]).buffer,
        )[0],
      () =>
        random.pick([
          0,
          -0,
          0.49999999999999994,
          -0.5,
          2 ** 53,
          2 ** 53 + 2,
          1e21,
          1e-6,
          1e-7,
          5e-324,
          2 ** 32,
          -(2 ** 31),
        ]),
    ])();
  const finite = () => {
    const x = float();
    return Number.isFinite(x) ? x : 0.25;
  };

  // Fixed tables, whole. A table is compared once; every worker sending it would prove nothing more.
  if (first) {
    call("advanced", [], advanced);
    call("stemSetIds", [], {
      ...stemSetIds,
      HIDDEN_MODULE_SLUGS: [...stemSetIds.HIDDEN_MODULE_SLUGS],
    });
    call("lagoon", [], {
      version: lagoon.LAGOON_MODEL_VERSION,
      stones: lagoon.STONES,
      slots: lagoon.MAX_SLOTS,
      trail: lagoon.TRAIL,
      light: lagoon.FAR_LIGHT,
      reflections: lagoon.LAGOON_REFLECTIONS,
    });
    call("reedlight", [], {
      conditions: reedlight.CONDITIONS,
      findings: reedlight.FINDINGS,
      samples: reedlight.SAMPLES,
    });
    const { events, settings, goals, transfer, scales, angles } = workshop;
    const { thoughts, wheels, partnerGoals } = workshop;
    call("workshop", [], {
      events,
      settings,
      goals,
      transfer,
      scales,
      angles,
      thoughts,
      wheels,
      partnerGoals,
    });
    const {
      ENGINE_LIMITS,
      GREAT_WORK_ENGINE_VERSION,
      GREAT_WORK_ENGINE_STUB_ID,
    } = ts;
    const { TICK_PHASES, UPPER_STUDIO_SLOTS, NEIGHBOURS, LADDER } = ts;
    call("engine", [], {
      limits: ENGINE_LIMITS,
      version: GREAT_WORK_ENGINE_VERSION,
      stub: GREAT_WORK_ENGINE_STUB_ID,
      described: ts.describeGreatWorkEngine({ id: "a", version: "b" }),
      phases: TICK_PHASES,
      slots: UPPER_STUDIO_SLOTS,
      neighbours: NEIGHBOURS,
      ladder: LADDER,
      elements: Object.values(ts.ELEMENTS).map((e) => [
        e.id,
        e.cls,
        e.rung ?? null,
      ]),
      reactions: ts.REACTIONS,
      glyphs: Object.values(ts.GLYPHS),
    });

    // Every reaction on every multiset it could meet, up to three atoms, in every order.
    const ids = ts.REACTIONS.map((r) => r.id);
    for (const id of ids) {
      call("resolveReaction", [id, []], ts.resolveReaction(id, []));
      for (const a of machines.elements) {
        call("resolveReaction", [id, [a]], ts.resolveReaction(id, [a]));
        for (const b of machines.elements)
          call("resolveReaction", [id, [a, b]], ts.resolveReaction(id, [a, b]));
      }
    }
    const four = ["fire", "water", "air", "earth", "copper"];
    for (const a of four)
      for (const b of four)
        for (const c of four)
          for (const d of four)
            call(
              "resolveReaction",
              ["unification", [a, b, c, d]],
              ts.resolveReaction("unification", [a, b, c, d]),
            );
    for (const e of ts.LADDER) call("promote", [e], ts.promote(e));

    for (const start of [0, 1])
      for (const code of paths(4)) {
        const path = lagoon.decodePath(code);
        call("path", [start, code], {
          chance: lagoon.chanceOfOne(start, path),
          outcomes: lagoon.outcomesOf(start, path),
          again: lagoon.encodePath(path),
          stones: lagoon.stonesOf(code),
        });
        for (const band of ["k2", "g3_5"])
          lagoon
            .trailFor(band)
            .forEach((station, s) =>
              station.targets.forEach((target, t) =>
                call(
                  "grants",
                  [band, s, t, code],
                  lagoon.grants(station, target, code),
                ),
              ),
            );
      }
    for (const bead of ["zero", "one", "plus", "minus"])
      call("bead", [bead], {
        flip: lagoon.turn(bead, "flip"),
        swirl: lagoon.turn(bead, "swirl"),
        amplitudes: lagoon.amplitudes(bead),
        chance: lagoon.chanceOfOneNow(bead),
      });
    for (const band of ["k2", "g3_5"]) {
      call("band", [band], {
        wishes: lagoon.wishCount(band),
        pairs: reedlight.minimumPairs(band),
        rounds: workshop.gearRounds(band).map((m) => ({
          machine: m,
          repairs: workshop.repairs(m),
          trains: workshop.wheels.map((w) => workshop.train(m, w)),
        })),
      });
    }
    for (const event of workshop.events)
      for (const setting of workshop.settings)
        for (let power = 0; power <= 100; power++) {
          const value = workshop.reading(event, power, setting);
          call("reading", [event, power, setting], value);
          call(
            "scoreDistance",
            [event, value],
            workshop.scoreDistance(event, value),
          );
        }
    for (const a of workshop.wheels)
      for (const b of workshop.wheels)
        for (const c of workshop.wheels) {
          const turns = workshop.mesh([a, b, c]);
          call("mesh", [a, b, c], turns);
          call(
            "ratio",
            [turns[2]],
            [workshop.pace(turns[2]), workshop.ratioLabel(turns[2])],
          );
        }
    for (const language of [
      "en",
      "es",
      "ES-mx",
      "es_419",
      "eS",
      "est",
      "vi",
      "zh-CN",
      "",
      "-es",
      "e\u0455",
    ]) {
      call("lessonCopy", [language], ts.studioLessonCopy(language));
      const realRandom = Math.random;
      for (let i = 0; i < 27; i++) {
        const x = (i + 0.5) / 27;
        Math.random = () => x;
        const name = ts.newStudioName(language);
        const next = ts.newStudioName(random.pick(["en", "es"]), name);
        call("newStudioName", [language, null, x], name);
        call("newStudioName", [next.poolLocale, name, x], next);
        call(
          "renderStudioName",
          [name, language],
          ts.renderStudioName(name, language),
        );
        for (const lesson of [true, false])
          for (const band of ["k2", "g3_5"])
            call(
              "starterStudioDraft",
              [language, lesson, band, x],
              ts.starterStudioDraft(language, lesson, band),
            );
      }
      Math.random = realRandom;
    }
  }

  repeat(1500, () => {
    const a = cell();
    const b = cell();
    const steps = random.between(-13, 13);
    call("cells", [a, b, steps], {
      add: ts.add(a, b),
      subtract: ts.subtract(a, b),
      compare: Math.sign(ts.compareAxial(a, b)) + 0,
      equal: ts.equal(a, b),
      key: ts.key(a),
      distance: ts.distance(a),
      direction: ts.direction(steps),
      rotate: ts.rotate(a, steps),
      reflect: { q: ts.reflect(a).q + 0, r: ts.reflect(a).r + 0 },
      neighbour: ts.neighbour(a, ts.direction(steps)),
      within: ts.within(a, {
        minQ: Math.min(0, b.q),
        maxQ: Math.max(0, b.q),
        minR: Math.min(0, b.r),
        maxR: Math.max(0, b.r),
      }),
      sweeps: [-1, 0, 1].map((turn) => ts.sweep(a, b, turn)),
    });
    const arm = {
      kind: "arm",
      id: 1,
      anchor: a,
      grabbers: random.pick([1, 2, 3, 6]),
      reach: random.between(1, 3),
      facing: random.int(6),
    };
    const home = random.int(6);
    call("arm", [arm, home], {
      tips: ts.tips(arm),
      cells: ts.armCells(arm),
      reset: ts.resetTurn(arm.facing, home),
      cost: ts.partCost(arm),
    });
    const glyph = {
      id: 1,
      kind: random.pick(machines.kinds),
      anchor: a,
      facing: random.int(6),
    };
    call("glyph", [glyph], {
      cells: ts.glyphCells(glyph),
      cost: ts.partCost({ kind: "glyph", id: 1, glyph }),
    });
  });

  // Molecules, some of them broken.
  const molecule = () => {
    const atoms = [];
    const bonds = [];
    let at = cell();
    for (let i = random.between(1, 9); i > 0; i--) {
      const known = atoms.findIndex((a) => ts.equal(a.at, at));
      if (known < 0 || random.chance(0.01))
        atoms.push({ element: random.pick(machines.elements), at });
      const from = known < 0 ? atoms.length - 1 : known;
      at = ts.neighbour(at, random.int(6));
      const to = atoms.findIndex((a) => ts.equal(a.at, at));
      if (
        to >= 0 &&
        !bonds.some(
          (b) => (b.a === from && b.b === to) || (b.b === from && b.a === to),
        )
      )
        bonds.push({ a: from, b: to, order: random.pick([1, 1, 1, 3]) });
      else if (to < 0 && i > 1)
        bonds.push({ a: from, b: atoms.length, order: 1 });
    }
    if (bonds.some((b) => b.b >= atoms.length)) bonds.pop();
    return { atoms, bonds };
  };
  repeat(1500, () => {
    const one = molecule();
    if (random.chance(0.35)) {
      const box = { molecule: one };
      machines.damage(box);
      const text = machines.text(box.molecule ?? null, false);
      try {
        ts.canonicalRotations(JSON.parse(text));
      } catch (error) {
        emit("bad-molecule", text, error.message);
        count("bad molecules");
        count(error.message);
        return;
      }
      if (box.molecule !== one) return;
    }
    try {
      ts.canonicalRotations(one);
    } catch {
      return;
    }
    const other = random.pick([
      () => molecule(),
      () => ts.reflectMolecule(one),
      () => ({
        ...one,
        atoms: one.atoms.map((a) => ({
          ...a,
          at: ts.rotate(a.at, random.int(6)),
        })),
      }),
    ])();
    let answer;
    const spot = cell();
    try {
      answer = {
        rotations: ts.canonicalRotations(one),
        least: ts.canonicalize(one),
        molecule: ts.canonicalMolecule(one),
        matches: ts.matches(one, other),
        mirror: ts.isMirrorOf(one, other),
        reflected: ts.canonicalize(ts.reflectMolecule(one)),
        has: ts.hasCell(one, spot.q, spot.r),
      };
    } catch {
      return; // `other` was broken.
    }
    call("molecule", [one, other, spot], answer);
    count("molecules");
    if (answer.mirror) count("mirror pairs");
  });

  // JSON text and numbers.
  repeat(2500, () => {
    const x = float();
    const bits = new BigUint64Array(new Float64Array([x]).buffer)[0];
    emit(
      "number",
      bits.toString(16),
      String(x),
      exact(Math.round(x)),
      x >>> 0,
      Number.isInteger(x),
      Number.isSafeInteger(x),
    );
    const text = jsonText(random, 3);
    let answer = "error";
    let length = "";
    try {
      const value = JSON.parse(text);
      answer = JSON.stringify(value);
      if (typeof value === "string") length = value.length;
    } catch {
      count("refused JSON");
    }
    emit("json", text.replaceAll("\t", "\\t"), answer, length);
    count("numbers and JSON");
  });

  // src/shared/progression on generated arguments.
  repeat(1500, () => {
    const event = random.pick(workshop.events);
    const value = finite();
    const flag = finite();
    const setting = random.int(3);
    call(
      "reading",
      [event, value, setting],
      workshop.reading(event, value, setting),
    );
    call("errorFromFlag", [value, flag], workshop.errorFromFlag(value, flag));
    call("scoreDistance", [event, value], workshop.scoreDistance(event, value));
    call("ratio", [value], [workshop.pace(value), workshop.ratioLabel(value)]);

    const band = random.pick(["k2", "g3_5"]);
    const card = {
      v: 1,
      band,
      event,
      power: random.between(0, 100),
      setting,
      thought: random.pick(workshop.thoughts),
    };
    const drive = random.pick(workshop.wheels);
    const goal = random.pick(workshop.partnerGoals);
    const [right] = workshop.repairs(workshop.fromPair({ drive, goal }));
    const pair = {
      v: 1,
      band,
      drive,
      goal,
      fault: random.pick(workshop.wheels),
      fix: random.pick([null, right ?? 8, random.pick(workshop.wheels)]),
    };
    for (const [name, record] of [
      ["validCard", card],
      ["validMachine", pair],
    ]) {
      const box = { record };
      if (random.chance(0.5)) machines.damage(box);
      const text = machines.text(box.record ?? null, random.chance(0.2));
      const answer = workshop[name](JSON.parse(text));
      emit("call", name, text, answer);
      count("function calls");
      count(`${name} ${answer}`);
    }

    const [seed, bead] = [float(), random.pick([() => random.int(9), float])()];
    const start = random.int(2);
    const code = Array.from({ length: random.int(7) }, () =>
      random.pick([..."FSP_"]),
    ).join("");
    const path = [...code].map(
      (c) => ({ F: "flip", S: "swirl", P: "peek" })[c] ?? null,
    );
    for (let step = 0; step < 5; step++)
      call(
        "lagoonDraw",
        [seed, bead, step].map(exact),
        lagoon.lagoonDraw(seed, bead, step),
      );
    call(
      "sendBead",
      [exact(seed), exact(bead), start, code],
      lagoon.sendBead(start, path, seed, bead),
    );
    const odd = random.pick([
      code,
      "FSP_x",
      "fsp",
      "FSP\n",
      "FFFF",
      "",
      "_",
      "é",
    ]);
    call("decodePath", [odd], lagoon.decodePath(odd));

    const wishes = lagoon
      .trailFor(band)
      .flatMap((station) => station.targets.map((target) => [station, target]));
    const solved = wishes.map(([station, target]) => {
      const right = paths(station.slots).filter((c) =>
        lagoon.grants(station, target, c),
      );
      return random.chance(0.97) ? random.pick(right) : random.pick(paths(3));
    });
    if (random.chance(0.05)) solved.pop();
    if (random.chance(0.05)) solved.push("F");
    const evidence = { v: random.chance(0.05) ? 2 : 1, band, solved };
    const verdict = lagoon.checkLagoonEvidence(evidence);
    call("checkLagoonEvidence", [evidence], verdict);
    count(`lagoon ${verdict}`);

    const condition = random.pick(reedlight.CONDITIONS);
    const reference = reedlight.SAMPLES[condition][band];
    const trials = reference
      .slice(0, random.pick([1, 2, 3, 4, 5, 5]))
      .map((row) => [...row]);
    if (random.chance(0.1))
      random.pick(trials)[random.int(2)] += random.pick([1, 0.1]);
    if (random.chance(0.05)) trials.push([1, 1], [2, 2]);
    const report = {
      conditionId: condition,
      prediction: random.pick(reedlight.FINDINGS),
      inflowMatched: random.chance(0.95),
      intervalMatched: random.chance(0.95),
      trials,
      controlAnswer: random.pick([
        "fixed",
        "fixed",
        "fixed",
        "module",
        "value",
        null,
      ]),
      claimAnswer: random.chance(0.8)
        ? reedlight.finding(trials)
        : random.pick([...reedlight.FINDINGS, "drink"]),
    };
    const judged = reedlight.checkReport(report, band);
    call("checkReport", [report, band], judged);
    count(`reedlight ${judged}`);
    const rows = Array.from({ length: random.int(6) }, () => [
      random.pick([random.int(7), finite()]),
      random.int(7),
    ]);
    call("finding", [rows], [reedlight.finding(rows), reedlight.means(rows)]);
    const slug = random.pick([
      ...advanced.ADVANCED_ACTIVITIES.map((a) => a.slug),
      "k2-stem-track-maker",
      "",
    ]);
    call("specialty", [slug], advanced.ADVANCED_SPECIALTIES[slug] ?? null);
  });
}

const known = new Map();
/** Every code of up to `slots` letters. */
function paths(slots) {
  if (!known.has(slots)) {
    const all = [""];
    for (let from = 0, n = 0; n < slots; n++) {
      const end = all.length;
      for (; from < end; from++)
        for (const c of "FSP_") all.push(all[from] + c);
    }
    known.set(slots, all);
  }
  return known.get(slots);
}

/** JSON with the corners in it: escapes, lone surrogates, index-like and repeated keys, odd numbers, faults. */
function jsonText(random, depth) {
  const string = () =>
    `"${Array.from({ length: random.int(5) }, () =>
      random.pick([
        "a",
        "1",
        "é",
        "😀",
        "\u2028",
        "\u007f",
        "\\n",
        "\\u0041",
        "\\ud83d",
        "\\ude00",
        "\\uD83D\\uDE00",
        '\\"',
        "\\\\",
        "\\/",
        "\\u0000",
        "\\b",
      ]),
    ).join("")}"`;
  const number = () =>
    random.pick([
      "0",
      "-0",
      "1.0",
      "1e3",
      "1E-7",
      "1e21",
      "123456789012345678901234567890",
      "0.1",
      "-1.25e+2",
      "1e999",
      "4.35",
      "9007199254740993",
      "1234567890",
      String(random.next() * 10 ** random.between(-9, 24)),
    ]);
  const value = (left) => {
    if (random.chance(0.015))
      return random.pick([
        "01",
        "+1",
        ".5",
        "1.",
        "nul",
        "'a'",
        '"\n"'.replace("\n", "\u0001"),
        "[1,]",
        "{,}",
        '"\\x"',
        '"\\u12"',
        "",
        "NaN",
        '"a',
        "[",
        '{"a"1}',
        "-",
      ]);
    const kind = random.int(left > 0 ? 7 : 5);
    if (kind === 0) return random.pick(["null", "true", "false"]);
    if (kind < 3) return number();
    if (kind < 5) return string();
    const space = random.pick(["", "", " ", "\r"]);
    const items = Array.from({ length: random.pick([0, 1, 2, 3, 15]) }, () =>
      kind === 5
        ? value(left - 1)
        : `${random.pick([string(), '"a"', '"b"', '"10"', '"2"', '"01"', '"4294967294"', '"4294967295"', '"-1"', '"__proto__"'])}${space}:${value(left - 1)}`,
    );
    return `${kind === 5 ? "[" : "{"}${space}${items.join(`${space},`)}${space}${kind === 5 ? "]" : "}"}`;
  };
  return value(depth);
}
