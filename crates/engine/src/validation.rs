//! Turns untrusted JSON into a [`Machine`], or into the findings TypeScript's `validateMachine` reports: the
//! same codes and paths, in the same order (`validation.ts`).
use crate::{
    board::{ArmShape, Axial, Bounds, OPEN_BOUNDS, at},
    cells::Cells,
    chemistry::{Element, Glyph, GlyphKind},
    machine::{Arm, Chip, Dispenser, Goal, Machine, Mode, Part, Place, PlacedGlyph},
    molecule::{Fields, Molecule, integer, only_fields},
};
use alloc::borrow::Cow;
use alloc::{string::String, vec, vec::Vec};
use brightboost_shared::{
    js::{
        Value,
        number::{self, write_int},
    },
    string_enum,
};

/// Safety ceilings, not grade or assessment settings (`ENGINE_LIMITS`).
pub const MAX_TICKS: i32 = 10_000;
pub const MAX_PARTS: usize = 128;
pub const MAX_CHIPS: usize = 4096;
pub const MAX_COORDINATE: i32 = 64;
pub const MAX_TARGET_ATOMS: usize = 128;
pub const MAX_SPAWN_BUDGET: f64 = 8192.0;

const MAX_PART_ID: i32 = 1_000_000;
const MAX_TARGET_COUNT: i32 = 1024;
const MAX_LEVEL_KEY: usize = 96;
const MAX_WALLS: usize = 1024;
/// More findings than this are counted by no one.
const MAX_FINDINGS: usize = 64;

/// One reason a machine was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub code: &'static str,
    pub path: Cow<'static, str>,
}

/// `MachineValidationError`. Never empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidMachine {
    pub findings: Vec<Finding>,
}

impl InvalidMachine {
    /// The error's message, whatever the findings.
    pub const MESSAGE: &'static str = "GW_INVALID_MACHINE";
}

impl core::fmt::Display for InvalidMachine {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(Self::MESSAGE)
    }
}

impl core::error::Error for InvalidMachine {}

/// `JSON.stringify(findings)`.
#[must_use]
pub fn findings_json(findings: &[Finding]) -> String {
    let mut out = String::new();
    crate::write::list(&mut out, findings, |out, finding| {
        out.push_str("{\"code\":\"");
        out.push_str(finding.code);
        out.push_str("\",\"path\":\"");
        out.push_str(&finding.path);
        out.push_str("\"}");
    });
    out
}

/// A level's fields. The studio builds its level from a few constants and one borrowed value, and copying an
/// unchecked value to make them all JSON would be wasted work.
#[derive(Clone, Copy)]
pub(crate) enum LevelFields<'a> {
    Json(&'a Value),
    Listed(&'a [(&'static str, &'a Value)]),
}

impl<'a> LevelFields<'a> {
    fn get(self, key: &str) -> Option<&'a Value> {
        match self {
            Self::Json(level) => level.get(key),
            Self::Listed(fields) => fields.iter().find(|(k, _)| *k == key).map(|(_, v)| *v),
        }
    }

    fn is_record(self) -> bool {
        match self {
            Self::Json(level) => level.fields().is_some(),
            Self::Listed(_) => true,
        }
    }

    fn only(self, known: &[&str]) -> bool {
        match self {
            Self::Json(level) => only_fields(level, known),
            Self::Listed(fields) => fields.iter().all(|(k, _)| known.contains(k)),
        }
    }
}

/// `part[3]`, made only when something is wrong with it.
#[derive(Clone, Copy)]
enum Path {
    Fixed(&'static str),
    Indexed(&'static str, usize),
}

impl Path {
    fn text(self) -> Cow<'static, str> {
        match self {
            Self::Fixed(path) => Cow::Borrowed(path),
            Self::Indexed(list, index) => {
                let mut text = String::from(list);
                text.push('[');
                write_int(&mut text, index as i64);
                text.push(']');
                Cow::Owned(text)
            }
        }
    }
}

#[derive(Default)]
struct Findings(Vec<Finding>);

impl Findings {
    fn add(&mut self, code: &'static str, path: Path) {
        if self.0.len() < MAX_FINDINGS {
            self.0.push(Finding {
                code,
                path: path.text(),
            });
        }
    }

    fn fixed(&mut self, code: &'static str, path: &'static str) {
        self.add(code, Path::Fixed(path));
    }
}

/// A cell a level or a part names. True beside it when the caller wrote `r` before `q`.
fn place(value: Option<&Value>) -> Option<Place> {
    let value = value?;
    let cell = Fields::read(value, &["q", "r"]);
    let [q, r] = cell
        .values
        .map(|x| integer(x, -MAX_COORDINATE, MAX_COORDINATE));
    let place = Place {
        at: at(q?, r?),
        r_first: value.fields()?.first()?.0 == "r",
    };
    (!cell.others).then_some(place)
}

fn axial(value: &Value) -> Option<Axial> {
    place(Some(value)).map(|place| place.at)
}

/// The target molecule: valid, small, near the origin, every bond one step long, and in one piece.
fn target_molecule(value: Option<&Value>) -> Option<Molecule> {
    let atoms = value?.get("atoms")?.items()?;
    if atoms.len() > MAX_TARGET_ATOMS {
        return None;
    }
    let molecule = Molecule::from_value(value).ok()?;
    let near = |a: Axial| a.q.abs() <= MAX_COORDINATE && a.r.abs() <= MAX_COORDINATE;
    if !molecule.atoms.iter().all(|atom| near(atom.at)) {
        return None;
    }
    let mut reached = vec![false; molecule.atoms.len()];
    reached[0] = true;
    let mut again = true;
    while again {
        again = false;
        for bond in &molecule.bonds {
            let (a, b) = (bond.a as usize, bond.b as usize);
            if (molecule.atoms[a].at - molecule.atoms[b].at).distance() != 1 {
                return None;
            }
            if reached[a] != reached[b] {
                (reached[a], reached[b]) = (true, true);
                again = true;
            }
        }
    }
    reached.iter().all(|r| *r).then_some(molecule)
}

const BOUND_KEYS: [&str; 4] = ["minQ", "maxQ", "minR", "maxR"];

/// The bounds, and the order the caller wrote them in, which a trace repeats.
fn bounds(value: &Value) -> Option<(Bounds, [u8; 4])> {
    let limit = |key| integer(value.get(key), -OPEN_BOUNDS.max_q, OPEN_BOUNDS.max_q);
    let bounds = Bounds {
        min_q: limit("minQ")?,
        max_q: limit("maxQ")?,
        min_r: limit("minR")?,
        max_r: limit("maxR")?,
    };
    let known = only_fields(value, &BOUND_KEYS);
    if !known || bounds.min_q > bounds.max_q || bounds.min_r > bounds.max_r {
        return None;
    }
    let mut order = [0; 4];
    for (slot, (key, _)) in order.iter_mut().zip(value.fields()?) {
        *slot = BOUND_KEYS.iter().position(|k| key == k)? as u8;
    }
    Some((bounds, order))
}

/// What a machine may be built on, once the level has been read.
struct Ground {
    bounds: Bounds,
    walls: Cells,
}

impl Ground {
    fn allows(&self, cell: Axial) -> bool {
        self.bounds.contains(cell) && !self.walls.contains(cell)
    }
}

fn arm(id: i32, [anchor, grabbers, reach, facing]: [Option<&Value>; 4]) -> Option<Arm> {
    let anchor = place(anchor)?;
    Some(Arm {
        id,
        shape: ArmShape {
            anchor: anchor.at,
            grabbers: integer(grabbers, 1, 6).filter(|n| [1, 2, 3, 6].contains(n))?,
            reach: integer(reach, 1, 3)?,
        },
        anchor_r_first: anchor.r_first,
        facing: integer(facing, 0, 5)?,
        chips: Vec::new(),
    })
}

fn glyph(value: Option<&Value>, part_id: i32) -> Option<Glyph> {
    let glyph = Fields::read(value?, &["id", "kind", "anchor", "facing"]);
    let [id, kind, anchor, facing] = glyph.values;
    let same_id = id.and_then(Value::number) == Some(f64::from(part_id));
    (!glyph.others && same_id).then_some(Glyph {
        kind: GlyphKind::from_value(kind)?,
        anchor: axial(anchor?)?,
        facing: integer(facing, 0, 5)?,
    })
}

string_enum! {
    /// The kinds of part a file may name. No level supports a track yet.
    enum PartKind {
        Arm = "arm",
        Dispenser = "dispenser",
        Acceptor = "acceptor",
        Glyph = "glyph",
        Track = "track",
    }
}

/// Every field any part has, `kind` and `id` first.
const PART_FIELDS: [&str; 10] = [
    "kind", "id", "anchor", "grabbers", "reach", "facing", "at", "element", "glyph", "cells",
];

impl PartKind {
    /// Which of [`PART_FIELDS`] this kind has, besides `kind` and `id`.
    const fn own_fields(self) -> core::ops::Range<usize> {
        match self {
            Self::Arm => 2..6,
            Self::Dispenser => 6..8,
            Self::Acceptor => 6..7,
            Self::Glyph => 8..9,
            Self::Track => 9..10,
        }
    }
}

const LEVEL_FIELDS: [&str; 9] = [
    "key",
    "mode",
    "targetProduct",
    "targetCount",
    "fixedParts",
    "allowedGlyphs",
    "maxTicks",
    "bounds",
    "walls",
];

/// `validateMachine`, keeping what it read.
pub(crate) fn check(level: LevelFields<'_>, program: &Value) -> Result<Machine, InvalidMachine> {
    let mut findings = Findings::default();
    match read(level, program, &mut findings) {
        Some(machine) if findings.0.is_empty() => Ok(machine),
        _ => Err(InvalidMachine {
            findings: findings.0,
        }),
    }
}

/// `None` where TypeScript returns early, and only after a finding.
fn read<'a>(
    level: LevelFields<'a>,
    program: &'a Value,
    findings: &mut Findings,
) -> Option<Machine> {
    if !level.is_record() || program.fields().is_none() {
        findings.fixed("GW_INPUT_SHAPE", "$");
        return None;
    }
    let list = |value: Option<&'a Value>| value.and_then(Value::items);
    let (Some(parts), Some(tapes), Some(fixed)) = (
        list(program.get("parts")),
        list(program.get("tapes")),
        list(level.get("fixedParts")),
    ) else {
        findings.fixed("GW_INPUT_SHAPE", "$.parts/tapes/fixedParts");
        return None;
    };

    let mut machine = read_level(level, program, findings);
    let ground = read_ground(level, &mut machine, findings);
    let allowed = level.get("allowedGlyphs");
    if let Some(allowed) = allowed
        && !allowed.items().is_some_and(|kinds| {
            kinds.len() <= GlyphKind::ALL.len()
                && kinds
                    .iter()
                    .all(|kind| GlyphKind::from_value(Some(kind)).is_some())
        })
    {
        findings.fixed("GW_ALLOWED_GLYPHS", "level.allowedGlyphs");
    }
    if fixed.len() + parts.len() > MAX_PARTS || tapes.len() > MAX_PARTS {
        findings.fixed("GW_PART_BUDGET", "program");
        return None;
    }
    // Only the learner's own glyphs are held to the level's list, and a bad list still counts as one.
    let own_allowed = allowed.and_then(Value::items);
    let offered = fixed
        .iter()
        .map(|part| (part, None))
        .chain(parts.iter().map(|part| (part, own_allowed)));
    machine.parts.reserve_exact(fixed.len() + parts.len());
    read_parts(&mut machine, offered, &ground, findings);
    read_tapes(&mut machine, tapes, findings);
    let dispensers = machine
        .parts
        .iter()
        .filter(|part| matches!(part, Part::Dispenser(_)))
        .count();
    if let Some(ticks) = level.get("maxTicks").and_then(Value::number)
        && dispensers as f64 * number::ceil(ticks / 2.0) > MAX_SPAWN_BUDGET
    {
        findings.fixed("GW_SPAWN_BUDGET", "level.maxTicks");
    }
    Some(machine)
}

/// Everything about the level but its ground.
fn read_level(level: LevelFields<'_>, program: &Value, findings: &mut Findings) -> Machine {
    if !level.only(&LEVEL_FIELDS) {
        findings.fixed("GW_LEVEL_EXTRA_FIELD", "level");
    }
    if !only_fields(program, &["parts", "tapes"]) {
        findings.fixed("GW_MACHINE_EXTRA_FIELD", "program");
    }
    let max_ticks = integer(level.get("maxTicks"), 1, MAX_TICKS);
    if max_ticks.is_none() {
        findings.fixed("GW_TICK_BUDGET", "level.maxTicks");
    }
    let key = level.get("key");
    let named = key
        .and_then(Value::text)
        .is_some_and(|key| (1..=MAX_LEVEL_KEY).contains(&key.utf16_len()));
    if !named {
        findings.fixed("GW_LEVEL_KEY", "level.key");
    }
    if key.is_some_and(|key| key.is_text("T8")) {
        findings.fixed("GW_T8_IS_STUDIO", "level.key");
    }
    let mode = Mode::from_value(level.get("mode"));
    let (product, count) = (level.get("targetProduct"), level.get("targetCount"));
    let mut goal = None;
    match mode {
        None => findings.fixed("GW_LEVEL_MODE", "level.mode"),
        Some(Mode::Open) => {
            if product.is_some() || count.is_some() {
                findings.fixed("GW_OPEN_TARGET_FIELDS", "level");
            }
        }
        Some(Mode::Target) => {
            let count = integer(count, 1, MAX_TARGET_COUNT);
            if count.is_none() {
                findings.fixed("GW_TARGET_COUNT", "level.targetCount");
            }
            let molecule = target_molecule(product);
            if molecule.is_none() {
                findings.fixed("GW_TARGET_MOLECULE", "level.targetProduct");
            }
            goal = molecule.zip(count).map(|(m, count)| Goal::new(m, count));
        }
    }
    Machine {
        goal,
        max_ticks: max_ticks.unwrap_or_default(),
        bounds: OPEN_BOUNDS,
        bounds_order: [0, 1, 2, 3],
        walls: Vec::new(),
        parts: Vec::new(),
        instructions: 0,
    }
}

fn read_ground(level: LevelFields<'_>, machine: &mut Machine, findings: &mut Findings) -> Ground {
    if let Some(value) = level.get("bounds") {
        match bounds(value) {
            Some(read) => (machine.bounds, machine.bounds_order) = read,
            None => findings.fixed("GW_BOUNDS", "level.bounds"),
        }
    }
    let mut ground = Ground {
        bounds: machine.bounds,
        walls: Cells::default(),
    };
    if let Some(value) = level.get("walls") {
        match value.items().filter(|walls| walls.len() <= MAX_WALLS) {
            None => findings.fixed("GW_WALLS", "level.walls"),
            Some(walls) => {
                for wall in walls {
                    let fits = axial(wall)
                        .is_some_and(|w| ground.bounds.contains(w) && ground.walls.insert(w));
                    if !fits {
                        findings.fixed("GW_WALLS", "level.walls");
                    }
                }
            }
        }
    }
    machine.walls = ground.walls.iter().collect();
    machine.walls.sort_unstable();
    ground
}

/// Each part comes with the glyphs it may be, if the level limits them.
fn read_parts<'a>(
    machine: &mut Machine,
    offered: impl Iterator<Item = (&'a Value, Option<&'a [Value]>)>,
    ground: &Ground,
    findings: &mut Findings,
) {
    let mut ids: Vec<i32> = Vec::with_capacity(machine.parts.capacity());
    let mut covered: Vec<Axial> = Vec::with_capacity(machine.parts.capacity() * 2);
    for (i, (value, allowed)) in offered.enumerate() {
        let path = Path::Indexed("parts", i);
        let part = Fields::read(value, &PART_FIELDS);
        let [
            kind,
            id,
            anchor,
            grabbers,
            reach,
            facing,
            at,
            element,
            placed,
            _,
        ] = part.values;
        let Some(id) = integer(id, 0, MAX_PART_ID) else {
            findings.add("GW_PART_SHAPE", path);
            continue;
        };
        let kind = PartKind::from_value(kind);
        if let Some(kind) = kind {
            let own = kind.own_fields();
            let mut given = part.values.iter().enumerate().skip(2);
            if part.others || given.any(|(field, v)| v.is_some() && !own.contains(&field)) {
                findings.add("GW_PART_EXTRA_FIELD", path);
            }
        }
        if ids.contains(&id) {
            findings.add("GW_DUPLICATE_PART_ID", path);
        }
        ids.push(id);
        let start = covered.len();
        let part = match kind {
            Some(PartKind::Arm) => arm(id, [anchor, grabbers, reach, facing])
                .map(Part::Arm)
                .ok_or("GW_ARM_SHAPE"),
            Some(PartKind::Dispenser) => place(at)
                .zip(Element::from_value(element))
                .map(|(at, element)| Part::Dispenser(Dispenser { id, at, element }))
                .ok_or("GW_PART_SHAPE"),
            Some(PartKind::Acceptor) => place(at)
                .map(|at| Part::Acceptor { id, at })
                .ok_or("GW_PART_SHAPE"),
            Some(PartKind::Glyph) => glyph(placed, id)
                .map(|glyph| Part::Glyph(PlacedGlyph { id, glyph }))
                .ok_or("GW_GLYPH_SHAPE"),
            Some(PartKind::Track) => Err("GW_P2_UNSUPPORTED"),
            None => Err("GW_PART_KIND"),
        };
        let part = match part {
            Ok(part) => part,
            Err(code) => {
                findings.add(code, path);
                continue;
            }
        };
        match &part {
            // Arms may share a cell with anything: only the anchor is held to the board.
            Part::Arm(arm) => {
                if !ground.allows(arm.shape.anchor) {
                    findings.add("GW_PLACEMENT_BOUNDS", path);
                }
            }
            Part::Glyph(placed) => {
                let kind = placed.glyph.kind.name();
                if allowed.is_some_and(|kinds| !kinds.iter().any(|k| k.is_text(kind))) {
                    findings.add("GW_GLYPH_NOT_ALLOWED", path);
                }
                covered.extend(placed.glyph.cells());
            }
            Part::Dispenser(Dispenser { at, .. }) | Part::Acceptor { at, .. } => {
                covered.push(at.at);
            }
        }
        for cell in start..covered.len() {
            if !ground.allows(covered[cell]) {
                findings.add("GW_PLACEMENT_BOUNDS", path);
            }
            if covered[..cell].contains(&covered[cell]) {
                findings.add("GW_PART_OVERLAP", path);
            }
        }
        machine.parts.push(part);
    }
}

fn read_tapes(machine: &mut Machine, tapes: &[Value], findings: &mut Findings) {
    let mut chip_count = 0;
    let mut taped: Vec<i32> = Vec::new();
    for (i, tape) in tapes.iter().enumerate() {
        let path = Path::Indexed("tapes", i);
        let fields = Fields::read(tape, &["armId", "chips"]);
        let [arm_id, chips] = fields.values;
        let arm_id = integer(arm_id, 0, MAX_PART_ID);
        let arm = arm_id.and_then(|id| {
            machine.parts.iter_mut().find_map(|part| match part {
                Part::Arm(arm) if arm.id == id => Some(arm),
                _ => None,
            })
        });
        let (Some(arm), Some(chips)) = (arm, chips.and_then(Value::items)) else {
            findings.add("GW_TAPE_SHAPE", path);
            continue;
        };
        if fields.others {
            findings.add("GW_TAPE_EXTRA_FIELD", path);
        }
        if taped.contains(&arm.id) {
            findings.add("GW_DUPLICATE_TAPE", path);
        }
        taped.push(arm.id);
        chip_count += chips.len();
        if chips.len() > MAX_CHIPS {
            findings.add("GW_TAPE_BUDGET", path);
            continue;
        }
        arm.chips = Vec::with_capacity(chips.len());
        for value in chips {
            let text = value.text().and_then(|text| text.as_str());
            match text.and_then(Chip::from_name) {
                Some(chip) => arm.chips.push(chip),
                None => {
                    let planned = text.is_some_and(|text| UNSUPPORTED_CHIPS.contains(&text));
                    let code = if planned {
                        "GW_P2_UNSUPPORTED"
                    } else {
                        "GW_INSTRUCTION"
                    };
                    findings.add(code, path);
                }
            }
        }
    }
    if chip_count > MAX_CHIPS {
        findings.fixed("GW_TAPE_BUDGET", "program.tapes");
    }
    machine.instructions = chip_count as i32;
}

/// Declared from the first release and implemented by none.
const UNSUPPORTED_CHIPS: [&str; 4] = ["MOVE_PLUS", "MOVE_MINUS", "PIVOT_CW", "PIVOT_CCW"];
