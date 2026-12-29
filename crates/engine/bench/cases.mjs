// The six machines docs/port/EVIDENCE.md was measured on, and two it lacked: its "five stations" collide on tick
// 12 at either limit, so nothing there ran several stations for long. "Four stations" do.

export function cases(ts) {
  const golden = (name) => {
    const { level, program } = ts.GOLDENS.find((g) => g.name === name);
    return { level, program };
  };
  const open = (program, maxTicks) => ({
    level: { key: "long", mode: "open", fixedParts: [], maxTicks },
    program,
  });
  const transfer = golden("six-deliveries");
  const big = stations(transfer, golden("bonded-output"));
  const four = stations(transfer);
  return {
    "six-deliveries (as shipped)": golden("six-deliveries"),
    "bonded-output (as shipped)": golden("bonded-output"),
    "growth (as shipped)": golden("growth"),
    "one arm, 2,000 ticks": open(golden("six-deliveries").program, 2000),
    "five stations, 64 ticks (studio cap)": open(big, 64),
    "five stations, 2,000 ticks": open(big, 2000),
    "four stations, 64 ticks (studio cap)": open(four, 64),
    "four stations, 2,000 ticks": open(four, 2000),
  };
}

/** A grade 3 to 5 sized machine: four transfer cells on one board, and a bonding line when one is given. */
function stations(transfer, bonding) {
  const shifted = (part, q, r, addId) => {
    const copy = JSON.parse(JSON.stringify(part));
    const move = (a) => ({ q: a.q + q, r: a.r + r });
    copy.id += addId;
    if (copy.kind === "arm") copy.anchor = move(copy.anchor);
    else if (copy.kind === "glyph") {
      copy.glyph.id += addId;
      copy.glyph.anchor = move(copy.glyph.anchor);
    } else copy.at = move(copy.at);
    return copy;
  };
  const parts = [];
  const tapes = [];
  const place = ({ program }, q, r, addId, chips) => {
    parts.push(...program.parts.map((p) => shifted(p, q, r, addId)));
    tapes.push(
      ...program.tapes.map((t) => ({
        armId: t.armId + addId,
        chips: chips(t.chips),
      })),
    );
  };
  [-12, -6, 6, 12].forEach((q, i) =>
    place(transfer, q, 0, 100 * (i + 1), (chips) => chips),
  );
  if (bonding)
    place(bonding, 0, 12, 900, (chips) =>
      chips.at(-1) === "REPEAT" ? chips : [...chips, "RESET", "REPEAT"],
    );
  return { parts, tapes };
}
