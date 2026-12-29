//! `differential < answers`: asks this crate and `brightboost-shared` everything the TypeScript was asked in
//! `oracle/worker.mjs`, and compares each answer as text. Run it through `oracle/run.mjs`.
//!
//! Prints one JSON object, how many of each question were compared, and exits 1 on any difference.
use brightboost_engine::{
    InvalidMachine, Machine, Simulation,
    board::{self, ArmShape, Axial, Bounds, NEIGHBOURS, at, direction, reset_turn, sweep},
    chemistry::{Element, Glyph, GlyphKind, Input, LADDER, Output, ReactionId},
    describe,
    js::{Value, json::write_string, number},
    molecule::Molecule,
    run,
    studio::{StudioDraft, UPPER_STUDIO_SLOTS, lesson_copy, starter_draft},
    studio_names::NameSeed,
    validation::{self, findings_json},
};
use brightboost_shared::progression::{Band, advanced, lagoon, reedlight, stem_set_ids, workshop};
use std::{collections::BTreeMap, io::BufRead, process::ExitCode};

/// Differences printed in full before the rest are only counted.
const SHOWN: usize = 5;
/// Characters shown on each side of the first difference.
const CONTEXT: usize = 120;

type Outcome = Result<(), String>;

fn same(what: &str, ours: &str, theirs: &str) -> Outcome {
    if ours == theirs {
        return Ok(());
    }
    let agree = ours
        .bytes()
        .zip(theirs.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    let around = |text: &str| {
        let from = agree.saturating_sub(CONTEXT);
        String::from_utf8_lossy(&text.as_bytes()[from..text.len().min(agree + CONTEXT)])
            .into_owned()
    };
    Err(format!(
        "{what} differs at byte {agree}\n  rust: …{}\n  node: …{}",
        around(ours),
        around(theirs)
    ))
}

fn json(text: &str) -> Result<Value, String> {
    Value::parse(text).map_err(|e| e.to_string())
}

fn machine(case: &str) -> Result<Machine, String> {
    let case = json(case)?;
    let part = |key| case.get(key).ok_or(format!("no {key}"));
    Machine::parse(part("level")?, part("program")?)
        .map_err(|e| format!("refused a valid machine: {}", findings_json(&e.findings)))
}

/// Every tick's whole state, then the result, reached by both public paths.
fn check_run<'a>(case: &str, result: &str, mut states: impl Iterator<Item = &'a str>) -> Outcome {
    let machine = machine(case)?;
    let mut sim = Simulation::new(&machine);
    let mut text = String::new();
    loop {
        text.clear();
        sim.write_state(&mut text);
        let theirs = states.next().ok_or("ran for more ticks than node")?;
        same(&format!("tick {}", sim.tick()), &text, theirs)?;
        if sim.finished() {
            break;
        }
        sim.step();
    }
    if states.next().is_some() {
        return Err(format!("stopped at tick {}, before node", sim.tick()));
    }
    // A finished run stays as it is.
    sim.step();
    same("result", &sim.result().stringify(), result)?;
    same("result of run", &run(&machine).stringify(), result)
}

fn check_golden(case: &str, result: &str, trace: &str) -> Outcome {
    let machine = machine(case)?;
    let mut sim = Simulation::new(&machine);
    let mut text = String::from("[");
    while !sim.finished() {
        sim.step();
        if text.len() > 1 {
            text.push(',');
        }
        sim.write_tick_result(&mut text);
    }
    text.push(']');
    same("trace", &text, trace)?;
    same("result", &sim.into_result().stringify(), result)
}

fn check_findings(level: &str, program: &str, findings: &str) -> Outcome {
    let ours = match Machine::parse(&json(level)?, &json(program)?) {
        Ok(_) => Vec::new(),
        Err(InvalidMachine { findings }) => findings,
    };
    same("findings", &findings_json(&ours), findings)
}

fn check_draft(fields: &[&str]) -> Outcome {
    let [
        text,
        result,
        verified_at,
        last_run,
        title,
        level,
        content,
        best,
        finished,
    ] = fields
    else {
        return Err("a draft line is short".into());
    };
    let draft = StudioDraft::parse(json(text)?).map_err(|e| e.to_string())?;
    let run = draft.verify(|| false).map_err(|e| e.to_string())?;
    same("result", &run.stringify(), result)?;
    same("lastRun", &run.verified_json(verified_at), last_run)?;
    same("title", &draft.title(), title)?;
    same("level", &draft.level().stringify(), level)?;
    same("content", &draft.value().stringify(), content)?;
    same(
        "personal best",
        // A best is kept only for a solved run.
        &draft
            .personal_best_key()
            .filter(|_| run.solved)
            .unwrap_or_default(),
        best,
    )?;
    let counts = run.produced.iter().map(|p| f64::from(p.count));
    same(
        "finished",
        &draft.finishes(run.solved, counts).to_string(),
        finished,
    )?;
    if draft.verify(|| true).is_ok() {
        return Err("should_stop was not asked".into());
    }
    Ok(())
}

fn check_bad_draft(text: &str, message: &str, findings: &str) -> Outcome {
    match StudioDraft::parse(json(text)?) {
        Ok(_) => Err(format!("accepted a draft node refuses with {message}")),
        Err(error) => {
            same("message", error.code(), message)?;
            let ours = match &error {
                brightboost_engine::studio::DraftError::Machine(e) => findings_json(&e.findings),
                _ => "null".into(),
            };
            same("findings", &ours, findings)
        }
    }
}

fn check_number(fields: &[&str]) -> Outcome {
    let [bits, text, rounded, unsigned, integer, safe] = fields else {
        return Err("a number line is short".into());
    };
    let x = f64::from_bits(u64::from_str_radix(bits, 16).map_err(|e| e.to_string())?);
    same("String", &number::to_js_string(x), text)?;
    let ours = exact(&Value::Number(number::round(x)));
    same("Math.round", &ours, rounded)?;
    same(">>> 0", &number::to_uint32(x).to_string(), unsigned)?;
    same("isInteger", &number::is_integer(x).to_string(), integer)?;
    same(
        "isSafeInteger",
        &number::is_safe_integer(x).to_string(),
        safe,
    )
}

fn check_json(text: &str, theirs: &str, length: &str) -> Outcome {
    let ours = Value::parse(text);
    let printed = match &ours {
        Ok(value) => value.stringify(),
        Err(_) => "error".into(),
    };
    same("JSON", &printed, theirs)?;
    match ours.as_ref().ok().and_then(Value::text) {
        Some(string) => same("length", &string.utf16_len().to_string(), length),
        None => Ok(()),
    }
}

/// `JSON.stringify`, but `-0` and `NaN` stay visible.
fn exact(value: &Value) -> String {
    let mut out = String::new();
    write_exact(&mut out, value);
    out
}

fn write_exact(out: &mut String, value: &Value) {
    match value {
        Value::Number(x) if number::object_is(*x, -0.0) => out.push_str("-0"),
        Value::Number(x) => number::write_number(out, *x),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                out.push_str(if i == 0 { "" } else { "," });
                write_exact(out, item);
            }
            out.push(']');
        }
        Value::Object(fields) => {
            out.push('{');
            for (i, (key, item)) in fields.iter().enumerate() {
                out.push_str(if i == 0 { "" } else { "," });
                write_string(out, key);
                out.push(':');
                write_exact(out, item);
            }
            out.push('}');
        }
        plain => plain.write(out),
    }
}

/// Shorthand for building answers.
fn n(x: impl Into<f64>) -> Value {
    Value::Number(x.into())
}
fn count(x: usize) -> Value {
    n(x as f64)
}
fn s(text: &str) -> Value {
    Value::string(text)
}
fn list<T>(items: impl IntoIterator<Item = T>, each: impl FnMut(T) -> Value) -> Value {
    Value::Array(items.into_iter().map(each).collect())
}
fn hex(cell: Axial) -> Value {
    Value::object([("q", n(cell.q)), ("r", n(cell.r))])
}
fn option(value: Option<Value>) -> Value {
    value.unwrap_or(Value::Null)
}

/// A call's arguments, read by position.
struct Args(Value);

impl Args {
    fn value(&self, i: usize) -> Result<&Value, String> {
        self.0
            .items()
            .and_then(|items| items.get(i))
            .ok_or(format!("no argument {i}"))
    }
    fn text(&self, i: usize) -> Result<&str, String> {
        let text = self.value(i)?.text().and_then(|t| t.as_str());
        text.ok_or(format!("argument {i} is not text"))
    }
    fn number(&self, i: usize) -> Result<f64, String> {
        number_of(self.value(i)?)
    }
    fn int(&self, i: usize) -> Result<i32, String> {
        Ok(self.number(i)? as i32)
    }
    fn cell(&self, i: usize) -> Result<Axial, String> {
        cell(self.value(i)?)
    }
    fn band(&self, i: usize) -> Result<Band, String> {
        Band::from_name(self.text(i)?).ok_or("not a band".into())
    }
}

fn number_of(value: &Value) -> Result<f64, String> {
    value.number().ok_or("not a number".into())
}
fn field<'a>(value: &'a Value, key: &str) -> Result<&'a Value, String> {
    value.get(key).ok_or(format!("no {key}"))
}
fn int(value: &Value, key: &str) -> Result<i32, String> {
    Ok(number_of(field(value, key)?)? as i32)
}
fn cell(value: &Value) -> Result<Axial, String> {
    Ok(at(int(value, "q")?, int(value, "r")?))
}
fn molecule(value: &Value) -> Result<Molecule, String> {
    Molecule::from_value(Some(value)).map_err(|e| e.to_string())
}
fn sport(name: &str) -> Result<workshop::Sport, String> {
    workshop::Sport::from_name(name).ok_or("not a sport".into())
}
/// A float the oracle wrote as text, `-0` and `NaN` included.
fn float(text: &str) -> Result<f64, String> {
    text.parse().map_err(|_| format!("{text} is not a number"))
}
fn slots(code: &str) -> Vec<lagoon::Slot> {
    // `decode_path` stops at four slots; the model itself does not.
    code.chars()
        .flat_map(|c| lagoon::decode_path(&c.to_string()).unwrap_or_default())
        .collect()
}

/// Whole tables, compared whatever the order of their fields.
fn table(name: &str) -> Option<Value> {
    Some(match name {
        "advanced" => advanced_table(),
        "stemSetIds" => Value::object([
            (
                "RETIRED_DATA_DASH_SLUG",
                s(stem_set_ids::RETIRED_DATA_DASH_SLUG),
            ),
            (
                "HIDDEN_MODULE_SLUGS",
                list(stem_set_ids::HIDDEN_MODULE_SLUGS, s),
            ),
            ("STEM_SET_1_IDS", list(stem_set_ids::STEM_SET_1_IDS, s)),
            ("STEM_SET_2_IDS", list(stem_set_ids::STEM_SET_2_IDS, s)),
            ("STEM_SET_3_IDS", list(stem_set_ids::STEM_SET_3_IDS, s)),
        ]),
        "lagoon" => Value::object([
            ("version", n(lagoon::LAGOON_MODEL_VERSION)),
            ("stones", list(lagoon::Stone::ALL, |x| s(x.name()))),
            ("slots", count(lagoon::MAX_SLOTS)),
            ("trail", list(&lagoon::TRAIL, station)),
            (
                "light",
                Value::object([
                    ("k2", station(lagoon::far_light(Band::K2))),
                    ("g3_5", station(lagoon::far_light(Band::G35))),
                ]),
            ),
            (
                "reflections",
                list(lagoon::Reflection::ALL, |x| s(x.name())),
            ),
        ]),
        "reedlight" => reedlight_table(),
        "workshop" => workshop_table(),
        "engine" => engine_table(),
        _ => return None,
    })
}

fn advanced_table() -> Value {
    use advanced::*;
    let activity = |a: &AdvancedActivity| {
        let mut fields = vec![
            ("slug", s(a.slug)),
            ("lessonId", s(a.lesson_id)),
            ("activityId", s(a.activity_id)),
            ("specialty", s(a.specialty)),
        ];
        fields.extend(a.prerequisite.map(|p| ("prerequisite", s(p))));
        fields.extend(a.game_key.map(|k| ("gameKey", s(k))));
        Value::Object(fields.into_iter().map(|(k, v)| (k.into(), v)).collect())
    };
    let specialties = ADVANCED_ACTIVITIES.iter().map(|a| {
        let specialty = advanced_specialty(a.slug).unwrap_or("none");
        (a.slug.into(), s(specialty))
    });
    Value::object([
        ("BIOTRAIL_SLUG", s(BIOTRAIL_SLUG)),
        ("BIOTRAIL_ACTIVITY_ID", s(BIOTRAIL_ACTIVITY_ID)),
        ("BIOTRAIL_LESSON_ID", s(BIOTRAIL_LESSON_ID)),
        ("SPARBOTS_SLUG", s(SPARBOTS_SLUG)),
        ("SPARBOTS_ACTIVITY_ID", s(SPARBOTS_ACTIVITY_ID)),
        ("SPARBOTS_LESSON_ID", s(SPARBOTS_LESSON_ID)),
        ("QUBIT_COVE_SLUG", s(QUBIT_COVE_SLUG)),
        ("QUBIT_COVE_LESSON_ID", s(QUBIT_COVE_LESSON_ID)),
        ("QUBIT_COVE_ACTIVITY_ID", s(QUBIT_COVE_ACTIVITY_ID)),
        ("REEDLIGHT_SLUG", s(REEDLIGHT_SLUG)),
        ("REEDLIGHT_LESSON_ID", s(REEDLIGHT_LESSON_ID)),
        ("REEDLIGHT_ACTIVITY_ID", s(REEDLIGHT_ACTIVITY_ID)),
        ("REEDLIGHT_GAME_KEY", s(REEDLIGHT_GAME_KEY)),
        ("LANTERN_SLUG", s(LANTERN_SLUG)),
        ("LANTERN_LESSON_ID", s(LANTERN_LESSON_ID)),
        ("LANTERN_ACTIVITY_ID", s(LANTERN_ACTIVITY_ID)),
        ("LANTERN_GAME_KEY", s(LANTERN_GAME_KEY)),
        ("LAGOON_SLUG", s(LAGOON_SLUG)),
        ("LAGOON_LESSON_ID", s(LAGOON_LESSON_ID)),
        ("LAGOON_ACTIVITY_ID", s(LAGOON_ACTIVITY_ID)),
        ("LAGOON_GAME_KEY", s(LAGOON_GAME_KEY)),
        ("ADVANCED_ACTIVITIES", list(&ADVANCED_ACTIVITIES, activity)),
        ("ADVANCED_SPECIALTIES", Value::Object(specialties.collect())),
    ])
}

fn station(station: &lagoon::Station) -> Value {
    let stones = |stones: &[lagoon::Stone]| list(stones, |x| s(x.name()));
    let target = |target: &lagoon::Target| {
        let mut fields = vec![("want".into(), s(target.want.name()))];
        if !target.need.is_empty() {
            fields.push(("need".into(), stones(target.need)));
        }
        Value::Object(fields)
    };
    let mut fields = vec![
        ("id".into(), s(station.id)),
        ("start".into(), n(u8::from(station.start))),
        ("slots".into(), count(station.slots)),
        ("tray".into(), stones(station.tray)),
        ("example".into(), s(station.example)),
        ("targets".into(), list(station.targets, target)),
    ];
    fields.extend(station.exact.map(|exact| ("exact".into(), stones(exact))));
    Value::Object(fields)
}

fn reedlight_table() -> Value {
    let rows = |rows: &[reedlight::Pair]| list(rows, |row| list(*row, n));
    let samples = reedlight::Condition::ALL.iter().map(|condition| {
        let sample = reedlight::sample(*condition);
        let value = Value::object([
            ("inlet", n(sample.inlet)),
            ("flow", n(sample.flow)),
            ("k2", rows(&sample.k2)),
            ("g3_5", rows(&sample.g3_5)),
        ]);
        (condition.name().into(), value)
    });
    Value::object([
        (
            "conditions",
            list(reedlight::Condition::ALL, |x| s(x.name())),
        ),
        ("findings", list(reedlight::Finding::ALL, |x| s(x.name()))),
        ("samples", Value::Object(samples.collect())),
    ])
}

fn workshop_table() -> Value {
    use workshop::*;
    let by_sport = |each: fn(Sport) -> Value| {
        let fields = Sport::ALL.iter().map(|x| (x.name().into(), each(*x)));
        Value::Object(fields.collect())
    };
    Value::object([
        ("events", list(Sport::ALL, |x| s(x.name()))),
        ("settings", list(SETTINGS, n)),
        ("goals", by_sport(|x| n(x.goal()))),
        (
            "transfer",
            Value::object([("target", n(TRANSFER_TARGET)), ("power", n(TRANSFER_POWER))]),
        ),
        ("scales", by_sport(|x| list(x.scale(), n))),
        ("angles", list(ANGLES, n)),
        ("thoughts", list(Thought::ALL, |x| s(x.name()))),
        ("wheels", list(WHEELS, n)),
        ("partnerGoals", list(PARTNER_GOALS, n)),
    ])
}

fn engine_table() -> Value {
    let kind = |kind: &str, key: &'static str, value: Value| {
        Value::object([("kind", s(kind)), (key, value)])
    };
    let input = |input: &Input| match input {
        Input::Element(e) => kind("element", "element", s(e.name())),
        Input::Class(c) => kind("class", "cls", s(c.name())),
        Input::Ladder => kind("ladder", "bind", s("n")),
        Input::Any => Value::object([("kind", s("any"))]),
    };
    let output = |output: &Output| match output {
        Output::Element(e) => kind("element", "element", s(e.name())),
        Output::Promote => kind("promote", "from", s("n")),
        Output::Copy(i) => kind("copy", "fromInput", count(*i)),
    };
    let reaction = |id: &ReactionId| {
        let row = id.reaction();
        Value::object([
            ("id", s(row.id.name())),
            ("inputs", list(row.inputs, input)),
            ("outputs", list(row.outputs, output)),
            ("capsAtDiamond", Value::Bool(row.caps_at_diamond)),
        ])
    };
    let glyph = |glyph: &GlyphKind| {
        let def = glyph.def();
        let slots = |slots: &[usize]| list(slots, |i| count(*i));
        Value::object([
            ("kind", s(glyph.name())),
            ("cellOffsets", list(def.cells, |c| hex(*c))),
            ("inputSlots", slots(def.inputs)),
            ("outputSlots", slots(def.outputs)),
            ("consumeSlots", slots(def.consumes)),
            ("cost", n(def.cost)),
            ("reactionIds", list(def.reactions, |r| s(r.name()))),
        ])
    };
    let element = |e: &Element| {
        let rung = LADDER.iter().position(|l| l == e);
        Value::Array(vec![
            s(e.name()),
            s(e.class().name()),
            option(rung.map(|i| count(i + 1))),
        ])
    };
    Value::object([
        (
            "limits",
            Value::object([
                ("maxTicks", n(validation::MAX_TICKS)),
                ("maxParts", count(validation::MAX_PARTS)),
                ("maxChips", count(validation::MAX_CHIPS)),
                ("maxCoordinate", n(validation::MAX_COORDINATE)),
                ("maxTargetAtoms", count(validation::MAX_TARGET_ATOMS)),
                ("maxSpawnBudget", n(validation::MAX_SPAWN_BUDGET)),
            ]),
        ),
        ("version", s(brightboost_engine::VERSION)),
        ("stub", s(brightboost_engine::STUB_ID)),
        ("described", s(&describe("a", "b"))),
        ("phases", list(brightboost_engine::sim::TICK_PHASES, s)),
        ("slots", count(UPPER_STUDIO_SLOTS)),
        ("neighbours", list(NEIGHBOURS, hex)),
        ("ladder", list(LADDER, |e| s(e.name()))),
        ("elements", list(Element::ALL, element)),
        ("reactions", list(ReactionId::ALL, reaction)),
        ("glyphs", list(GlyphKind::ALL, glyph)),
    ])
}

fn check_call(name: &str, arguments: &str, theirs: &str) -> Outcome {
    if let Some(ours) = table(name) {
        let same_table = ours.deep_strict_equal(&json(theirs)?);
        return if same_table {
            Ok(())
        } else {
            same("table", &ours.stringify(), theirs)
        };
    }
    let args = Args(json(arguments)?);
    let ours = match name {
        // These take one value, not a list of arguments.
        "validCard" => Value::Bool(workshop::valid_card(&args.0)),
        "validMachine" => Value::Bool(workshop::valid_machine(&args.0)),
        _ => answer(name, &args)?,
    };
    same(name, &exact(&ours), theirs)
}

fn answer(name: &str, args: &Args) -> Result<Value, String> {
    Ok(match name {
        "resolveReaction" => {
            let id = ReactionId::from_name(args.text(0)?).ok_or("no such reaction")?;
            let atoms = args.value(1)?.items().unwrap_or_default();
            let atoms: Vec<Element> = atoms
                .iter()
                .filter_map(|e| Element::from_value(Some(e)))
                .collect();
            option(
                id.resolve(&atoms)
                    .map(|made| list(made.iter(), |e| s(e.name()))),
            )
        }
        "promote" => {
            let element = Element::from_name(args.text(0)?).ok_or("no such element")?;
            option(element.promoted().map(|e| s(e.name())))
        }
        "cells" => cells_answer(args.cell(0)?, args.cell(1)?, args.int(2)?),
        "arm" => {
            let arm = args.value(0)?;
            let shape = ArmShape {
                anchor: cell(field(arm, "anchor")?)?,
                grabbers: int(arm, "grabbers")?,
                reach: int(arm, "reach")?,
            };
            let facing = int(arm, "facing")?;
            Value::object([
                ("tips", list(shape.tips(facing), hex)),
                ("cells", list(shape.cells(facing), hex)),
                ("reset", n(reset_turn(facing, args.int(1)?) as i32)),
                ("cost", n(cost_of(&args.0)?)),
            ])
        }
        "glyph" => {
            let glyph = args.value(0)?;
            let kind = GlyphKind::from_value(glyph.get("kind")).ok_or("no such glyph")?;
            let placed = Glyph {
                kind,
                anchor: cell(field(glyph, "anchor")?)?,
                facing: int(glyph, "facing")?,
            };
            Value::object([
                ("cells", list(placed.cells(), hex)),
                ("cost", n(kind.def().cost)),
            ])
        }
        "molecule" => {
            let (one, other) = (molecule(args.value(0)?)?, molecule(args.value(1)?)?);
            let (least, canonical) = one.canonical();
            Value::object([
                ("rotations", list(one.canonical_rotations(), |t| s(&t))),
                ("least", s(&least)),
                ("molecule", json(&canonical.stringify())?),
                ("matches", Value::Bool(one.matches(&other))),
                ("mirror", Value::Bool(one.is_mirror_of(&other))),
                ("reflected", s(&one.reflected().canonicalize())),
                ("has", Value::Bool(one.has_cell(args.cell(2)?))),
            ])
        }
        "lessonCopy" => {
            let copy = lesson_copy(args.text(0)?);
            Value::object([
                ("title", s(copy.title)),
                ("goal", s(copy.goal)),
                ("hint", s(copy.hint)),
                ("reflection", s(copy.reflection)),
            ])
        }
        "newStudioName" => {
            let previous = NameSeed::from_value(Some(args.value(1)?));
            NameSeed::draw(args.text(0)?, previous, args.number(2)?).to_value()
        }
        "renderStudioName" => {
            let seed = NameSeed::from_value(Some(args.value(0)?)).ok_or("not a name")?;
            s(&seed.render(args.text(1)?))
        }
        "starterStudioDraft" => {
            let lesson = matches!(args.value(1)?, Value::Bool(true));
            starter_draft(args.text(0)?, lesson, args.band(2)?, args.number(3)?)
        }
        _ => progression_answer(name, args)?,
    })
}

fn cells_answer(a: Axial, b: Axial, steps: i32) -> Value {
    let mut key = String::new();
    a.write_key(&mut key);
    let bounds = Bounds {
        min_q: b.q.min(0),
        max_q: b.q.max(0),
        min_r: b.r.min(0),
        max_r: b.r.max(0),
    };
    let turns = [
        board::Turn::CounterClockwise,
        board::Turn::None,
        board::Turn::Clockwise,
    ];
    Value::object([
        ("add", hex(a + b)),
        ("subtract", hex(a - b)),
        ("compare", n(a.cmp(&b) as i8)),
        ("equal", Value::Bool(a == b)),
        ("key", s(&key)),
        ("distance", n(a.distance())),
        ("direction", n(direction(steps))),
        ("rotate", hex(a.rotate(steps))),
        ("reflect", hex(a.reflect())),
        ("neighbour", hex(a.neighbour(steps))),
        ("within", Value::Bool(bounds.contains(a))),
        (
            "sweeps",
            list(turns, |turn| {
                let mut crossed = Vec::new();
                sweep(a, b, turn, |cell| crossed.push(cell));
                list(crossed, hex)
            }),
        ),
    ])
}

/// The cost of the one arm in this call, through a machine, which is the only way to have a part.
fn cost_of(call: &Value) -> Result<i32, String> {
    let level = json(r#"{"key":"k","mode":"open","fixedParts":[],"maxTicks":1}"#)?;
    let arm = call.items().and_then(|items| items.first());
    let program = Value::object([
        ("parts", Value::Array(arm.cloned().into_iter().collect())),
        ("tapes", Value::Array(Vec::new())),
    ]);
    let machine = Machine::parse(&level, &program).map_err(|e| findings_json(&e.findings))?;
    Ok(machine.cost())
}

fn progression_answer(name: &str, args: &Args) -> Result<Value, String> {
    let bit = |bit: bool| n(u8::from(bit));
    let beads = |bead: &lagoon::Bead| s(bead.name());
    Ok(match name {
        "path" => {
            let (start, code) = (args.number(0)? != 0.0, args.text(1)?);
            let path = lagoon::decode_path(code).ok_or("not a path")?;
            Value::object([
                ("chance", n(lagoon::chance_of_one(start, &path))),
                ("outcomes", s(lagoon::outcomes_of(start, &path).name())),
                ("again", s(&lagoon::encode_path(&path))),
                ("stones", s(&lagoon::stones_of(code))),
            ])
        }
        "grants" => {
            let place = args.number(1)? as usize;
            let mut trail = lagoon::trail_for(args.band(0)?);
            let station = trail.nth(place).ok_or("no such station")?;
            let target = &station.targets[args.number(2)? as usize];
            Value::Bool(lagoon::grants(station, target, args.text(3)?))
        }
        "bead" => {
            let bead = lagoon::Bead::from_name(args.text(0)?).ok_or("no such bead")?;
            Value::object([
                ("flip", beads(&lagoon::flip(bead))),
                ("swirl", beads(&lagoon::swirl(bead))),
                ("amplitudes", list(lagoon::amplitudes(bead), n)),
                ("chance", n(lagoon::chance_of_one_now(bead))),
            ])
        }
        "band" => {
            let band = args.band(0)?;
            let round = |m: &workshop::Machine| {
                let machine = Value::object([
                    ("drive", n(m.drive)),
                    ("middle", n(m.middle)),
                    ("gap", n(m.gap)),
                    ("goal", n(m.goal)),
                ]);
                Value::object([
                    ("machine", machine),
                    ("repairs", list(workshop::repairs(*m), n)),
                    (
                        "trains",
                        list(workshop::WHEELS, |w| list(workshop::train(*m, w), n)),
                    ),
                ])
            };
            Value::object([
                ("wishes", count(lagoon::wish_count(band))),
                ("pairs", count(reedlight::minimum_pairs(band))),
                ("rounds", list(workshop::gear_rounds(band), round)),
            ])
        }
        "reading" => {
            let setting = args.int(2)? as u8;
            n(workshop::reading(
                sport(args.text(0)?)?,
                args.number(1)?,
                setting,
            ))
        }
        "scoreDistance" => n(workshop::score_distance(
            sport(args.text(0)?)?,
            args.number(1)?,
        )),
        "errorFromFlag" => n(workshop::error_from_flag(args.number(0)?, args.number(1)?)),
        "mesh" => {
            let wheel = |i| args.int(i).map(|w| w as u8);
            list(workshop::mesh([wheel(0)?, wheel(1)?, wheel(2)?]), n)
        }
        "ratio" => Value::Array(vec![
            s(workshop::pace(args.number(0)?).name()),
            s(workshop::ratio_label(args.number(0)?)),
        ]),
        "lagoonDraw" => n(lagoon::lagoon_draw(
            float(args.text(0)?)?,
            float(args.text(1)?)?,
            float(args.text(2)?)?,
        )),
        "sendBead" => {
            let (seed, bead) = (float(args.text(0)?)?, float(args.text(1)?)?);
            let run = lagoon::send_bead(args.number(2)? != 0.0, &slots(args.text(3)?), seed, bead);
            Value::object([
                ("trace", list(&run.trace, beads)),
                ("peeks", list(run.peeks, |peek| option(peek.map(bit)))),
                ("result", bit(run.result)),
            ])
        }
        "decodePath" => {
            let path = lagoon::decode_path(args.text(0)?);
            let slot = |slot: lagoon::Slot| option(slot.map(|stone| s(stone.name())));
            option(path.map(|path| list(path, slot)))
        }
        "checkLagoonEvidence" => {
            let evidence = args.value(0)?;
            let solved = field(evidence, "solved")?.items().unwrap_or_default();
            let solved: Vec<&str> = solved
                .iter()
                .filter_map(|code| code.text()?.as_str())
                .collect();
            let verdict = lagoon::check_lagoon_evidence(&lagoon::LagoonEvidence {
                v: number_of(field(evidence, "v")?)?,
                band: Band::from_value(evidence.get("band")).ok_or("no band")?,
                solved: &solved,
            });
            s(verdict.name())
        }
        "checkReport" => {
            let report = args.value(0)?;
            let flag = |key| matches!(report.get(key), Some(Value::Bool(true)));
            let report = reedlight::FieldReport {
                condition_id: reedlight::Condition::from_value(report.get("conditionId"))
                    .ok_or("no condition")?,
                prediction: reedlight::Finding::from_value(report.get("prediction"))
                    .ok_or("no prediction")?,
                inflow_matched: flag("inflowMatched"),
                interval_matched: flag("intervalMatched"),
                trials: rows(field(report, "trials")?)?,
                control_answer: reedlight::ControlAnswer::from_value(report.get("controlAnswer")),
                claim_answer: reedlight::Claim::from_value(report.get("claimAnswer"))
                    .ok_or("no claim")?,
            };
            s(reedlight::check_report(&report, args.band(1)?).name())
        }
        "finding" => {
            let rows = rows(args.value(0)?)?;
            Value::Array(vec![
                s(reedlight::finding(&rows).name()),
                list(reedlight::means(&rows), n),
            ])
        }
        "specialty" => option(advanced::advanced_specialty(args.text(0)?).map(s)),
        _ => return Err(format!("nothing here answers {name}")),
    })
}

fn rows(value: &Value) -> Result<Vec<reedlight::Pair>, String> {
    let rows = value.items().unwrap_or_default().iter();
    rows.map(|row| match row.items() {
        Some([a, b]) => Ok([number_of(a)?, number_of(b)?]),
        _ => Err("not a pair".into()),
    })
    .collect()
}

fn compare(line: &str) -> Outcome {
    let mut fields = line.split('\t');
    let question = fields.next().unwrap_or_default();
    if question == "run" {
        let case = fields.next().unwrap_or_default();
        let result = fields.next().unwrap_or_default();
        return check_run(case, result, fields);
    }
    let fields: Vec<&str> = fields.collect();
    match (question, fields.as_slice()) {
        ("golden", [_, case, result, trace]) => check_golden(case, result, trace),
        ("check", [level, program, findings]) => check_findings(level, program, findings),
        ("draft", fields) => check_draft(fields),
        ("bad-draft", [text, message, findings]) => check_bad_draft(text, message, findings),
        ("bad-molecule", [text, message]) => match Molecule::from_value(Some(&json(text)?)) {
            Ok(_) => Err(format!("accepted a molecule node refuses with {message}")),
            Err(error) => same("message", error.code(), message),
        },
        ("number", fields) => check_number(fields),
        ("json", [text, theirs, length]) => check_json(text, theirs, length),
        ("call", [name, arguments, theirs]) => check_call(name, arguments, theirs),
        _ => Err("not a question".into()),
    }
}

fn main() -> ExitCode {
    let mut compared: BTreeMap<String, usize> = BTreeMap::new();
    let mut different = 0;
    for line in std::io::stdin().lock().lines() {
        let line = match line {
            Ok(line) => line,
            Err(error) => {
                eprintln!("could not read the answers: {error}");
                return ExitCode::FAILURE;
            }
        };
        if let Err(difference) = compare(&line) {
            different += 1;
            if different <= SHOWN {
                let question: String = line.chars().take(1_500).collect();
                eprintln!("DIFFERENT: {difference}\n  asked: {question}\n");
            }
        }
        let question = line.split('\t').next().unwrap_or_default();
        *compared.entry(question.to_owned()).or_default() += 1;
    }
    compared.insert("different".into(), different);
    let summary = compared.into_iter().map(|(k, v)| (k.into(), count(v)));
    println!("{}", Value::Object(summary.collect()).stringify());
    ExitCode::from(u8::from(different > 0))
}
