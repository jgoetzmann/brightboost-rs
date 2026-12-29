//! The studio's saved draft (`studio.ts`, and what the server does with one in `greatWorkMachines.ts` and
//! `greatWorkCompletion.ts`).
use crate::{
    machine::{Chip, Machine, Mode, Part},
    molecule::Molecule,
    sim::{RunResult, Simulation},
    studio_names::{NameSeed, is_spanish},
    validation::{InvalidMachine, LevelFields, check},
};
use alloc::{string::String, vec, vec::Vec};
use brightboost_shared::{
    js::{
        Value,
        json::write_string,
        number::{is_safe_integer, write_int},
    },
    progression::Band,
    string_enum,
};

/// Tape slots for grades 3 to 5 (`UPPER_STUDIO_SLOTS`), and for K to 2.
pub const UPPER_STUDIO_SLOTS: usize = 12;
const LOWER_STUDIO_SLOTS: usize = 3;
const STUDIO_TICKS: f64 = 64.0;
const MAX_STUDIO_PARTS: usize = 64;
const MAX_STUDIO_TARGET_ATOMS: usize = 4;
const MAX_STUDIO_TARGET_BONDS: usize = 12;
const MAX_STUDIO_TARGET_COUNT: f64 = 3.0;
const MAX_ITERATIONS: f64 = 100_000.0;

string_enum! {
    /// The two lessons. Free building has none.
    pub enum Lesson { FirstDrop = "first-drop", ReturnLoop = "return-loop" }
}

impl Lesson {
    /// How many drops the lesson asks for.
    const fn drops(self) -> f64 {
        match self {
            Self::FirstDrop => 1.0,
            Self::ReturnLoop => 3.0,
        }
    }
}

/// Why a draft was refused. The code is the message TypeScript throws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DraftError {
    Draft,
    Program,
    Part,
    Tape,
    Target,
    Lesson,
    Machine(InvalidMachine),
}

impl DraftError {
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Draft => "GW_STUDIO_DRAFT",
            Self::Program => "GW_STUDIO_PROGRAM",
            Self::Part => "GW_STUDIO_PART",
            Self::Tape => "GW_STUDIO_TAPE",
            Self::Target => "GW_STUDIO_TARGET",
            Self::Lesson => "GW_STUDIO_LESSON",
            Self::Machine(_) => InvalidMachine::MESSAGE,
        }
    }
}

impl core::fmt::Display for DraftError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

impl core::error::Error for DraftError {}

/// `shouldStop` said so before the run ended (`GW_STUDIO_RUN_TIMEOUT`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunTimeout;

impl core::fmt::Display for RunTimeout {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("GW_STUDIO_RUN_TIMEOUT")
    }
}

impl core::error::Error for RunTimeout {}

/// A draft that passed every check. There is no other way to make one.
#[derive(Clone, Debug)]
pub struct StudioDraft {
    value: Value,
    machine: Machine,
    name_seed: NameSeed,
    lesson: Option<Lesson>,
}

fn water_drop() -> Value {
    let origin = Value::object([("q", Value::Number(0.0)), ("r", Value::Number(0.0))]);
    let atom = Value::object([("element", Value::string("water")), ("at", origin)]);
    Value::object([
        ("atoms", Value::Array(vec![atom])),
        ("bonds", Value::Array(Vec::new())),
    ])
}

fn cell(q: f64, r: f64) -> Value {
    Value::object([("q", Value::Number(q)), ("r", Value::Number(r))])
}

/// The water source and the output every lesson fixes in place.
fn lesson_parts() -> [Value; 2] {
    [
        Value::object([
            ("kind", Value::string("dispenser")),
            ("id", Value::Number(2.0)),
            ("at", cell(1.0, 0.0)),
            ("element", Value::string("water")),
        ]),
        Value::object([
            ("kind", Value::string("acceptor")),
            ("id", Value::Number(3.0)),
            ("at", cell(0.0, 1.0)),
        ]),
    ]
}

/// `studioLevel`: the level a draft plays on, handed to `with` field by field. The target is borrowed.
fn with_studio_level<T>(
    draft: &Value,
    mode: Mode,
    lesson: Option<Lesson>,
    with: impl FnOnce(&[(&'static str, &Value)]) -> T,
) -> T {
    let key = Value::string(lesson.map_or("studio", Lesson::name));
    let mode_name = Value::string(mode.name());
    let fixed = Value::Array(lesson.map_or_else(Vec::new, |_| lesson_parts().into()));
    let no_glyphs = Value::Array(Vec::new());
    let ticks = Value::Number(STUDIO_TICKS);
    let bounds = Value::object([
        ("minQ", Value::Number(-4.0)),
        ("maxQ", Value::Number(4.0)),
        ("minR", Value::Number(-3.0)),
        ("maxR", Value::Number(3.0)),
    ]);
    let mut fields = Vec::with_capacity(8);
    fields.push(("key", &key));
    fields.push(("mode", &mode_name));
    if mode == Mode::Target {
        for name in ["targetProduct", "targetCount"] {
            fields.extend(draft.get(name).map(|value| (name, value)));
        }
    }
    fields.push(("fixedParts", &fixed));
    if lesson.is_some() {
        fields.push(("allowedGlyphs", &no_glyphs));
    }
    fields.push(("maxTicks", &ticks));
    fields.push(("bounds", &bounds));
    with(&fields)
}

fn whole(value: Option<&Value>, low: f64, high: f64) -> Option<f64> {
    let x = value?.number()?;
    (is_safe_integer(x) && x >= low && x <= high).then_some(x)
}

impl StudioDraft {
    /// `parseStudioDraft`.
    ///
    /// # Errors
    /// The first reason TypeScript gives.
    pub fn parse(value: Value) -> Result<Self, DraftError> {
        const FIELDS: [&str; 9] = [
            "v",
            "mode",
            "levelKey",
            "band",
            "targetProduct",
            "targetCount",
            "program",
            "nameSeed",
            "iterations",
        ];
        let known = crate::molecule::only_fields(&value, &FIELDS);
        let version = value.get("v").and_then(Value::number);
        let mode = Mode::from_value(value.get("mode"));
        let upper = match value.get("band") {
            None => Some(false),
            band => (Band::from_value(band) == Some(Band::G35)).then_some(true),
        };
        let (true, Some(1.0), Some(mode), Some(upper)) = (known, version, mode, upper) else {
            return Err(DraftError::Draft);
        };
        let band_lesson = if upper {
            Lesson::ReturnLoop
        } else {
            Lesson::FirstDrop
        };
        let lesson = match value.get("levelKey") {
            Some(Value::Null) => None,
            key if Lesson::from_value(key) == Some(band_lesson) => Some(band_lesson),
            _ => return Err(DraftError::Draft),
        };
        whole(value.get("iterations"), 0.0, MAX_ITERATIONS).ok_or(DraftError::Draft)?;
        let name_seed = NameSeed::from_value(value.get("nameSeed")).ok_or(DraftError::Draft)?;

        let program = value.get("program").ok_or(DraftError::Program)?;
        check_program(program, upper)?;
        match mode {
            Mode::Open => {
                let targeted =
                    value.get("targetProduct").is_some() || value.get("targetCount").is_some();
                if lesson.is_some() || targeted {
                    return Err(DraftError::Target);
                }
            }
            Mode::Target => check_target(&value).ok_or(DraftError::Target)?,
        }
        let machine = with_studio_level(&value, mode, lesson, |level| {
            check(LevelFields::Listed(level), program)
        })
        .map_err(DraftError::Machine)?;
        if let Some(lesson) = lesson {
            let water = Molecule::from_value(Some(&water_drop())).ok();
            let right_goal = machine
                .goal()
                .zip(water)
                .is_some_and(|(goal, water)| goal.molecule.matches(&water));
            let right_count = value.get("targetCount").and_then(Value::number);
            // The first parts are the lesson's own two. The learner adds one arm at most.
            let own = &machine.parts()[lesson_parts().len()..];
            if right_count != Some(lesson.drops())
                || !right_goal
                || own.len() > 1
                || !own.iter().all(|part| matches!(part, Part::Arm(_)))
            {
                return Err(DraftError::Lesson);
            }
        }
        Ok(Self {
            value,
            machine,
            name_seed,
            lesson,
        })
    }

    /// The JSON it was read from, unchanged.
    #[must_use]
    pub const fn value(&self) -> &Value {
        &self.value
    }

    #[must_use]
    pub fn into_value(self) -> Value {
        self.value
    }

    #[must_use]
    pub const fn machine(&self) -> &Machine {
        &self.machine
    }

    #[must_use]
    pub const fn name_seed(&self) -> NameSeed {
        self.name_seed
    }

    /// `levelKey`.
    #[must_use]
    pub const fn lesson(&self) -> Option<Lesson> {
        self.lesson
    }

    /// `studioLevel(draft)` as JSON.
    #[must_use]
    pub fn level(&self) -> Value {
        let mode = if self.machine.goal().is_some() {
            Mode::Target
        } else {
            Mode::Open
        };
        with_studio_level(&self.value, mode, self.lesson, |fields| {
            let copy = fields.iter().map(|(k, v)| ((*k).into(), (*v).clone()));
            Value::Object(copy.collect())
        })
    }

    /// `verifyStudioDraft`. `should_stop` is asked before every tick, and a caller with a clock can end a long run.
    ///
    /// # Errors
    /// When `should_stop` answers true.
    pub fn verify(&self, mut should_stop: impl FnMut() -> bool) -> Result<RunResult, RunTimeout> {
        let mut sim = Simulation::new(&self.machine);
        while !sim.finished() {
            if should_stop() {
                return Err(RunTimeout);
            }
            sim.step();
        }
        Ok(sim.into_result())
    }

    /// The title a saved machine gets: its name in the language it was drawn in.
    #[must_use]
    pub fn title(&self) -> String {
        self.name_seed.render(self.name_seed.pool_locale.name())
    }

    /// The key `recordPersonalBest` files this target under: `JSON.stringify([levelKey, targetCount, canonical])`.
    /// `None` for free building, which keeps no best.
    #[must_use]
    pub fn personal_best_key(&self) -> Option<String> {
        let goal = self.machine.goal()?;
        let mut key = String::from("[");
        match self.lesson {
            Some(lesson) => {
                key.push('"');
                key.push_str(lesson.name());
                key.push('"');
            }
            None => key.push_str("null"),
        }
        key.push(',');
        write_int(&mut key, i64::from(goal.count));
        key.push(',');
        write_string(&mut key, &goal.canonical.as_str().into());
        key.push(']');
        Some(key)
    }

    /// Whether a saved run finishes the activity (`finishGreatWork`): it made something, and the return-loop
    /// lesson was also solved. `counts` are the saved run's `produced[].count`.
    pub fn finishes(&self, solved: bool, counts: impl IntoIterator<Item = f64>) -> bool {
        counts.into_iter().any(|count| count > 0.0)
            && (self.lesson != Some(Lesson::ReturnLoop) || solved)
    }
}

/// Bounds the program's size before the engine looks at what it says.
fn check_program(program: &Value, upper: bool) -> Result<(), DraftError> {
    let list = |key| {
        let items = program.get(key).and_then(Value::items);
        items.filter(|items| items.len() <= MAX_STUDIO_PARTS)
    };
    let (Some(parts), Some(tapes)) = (list("parts"), list("tapes")) else {
        return Err(DraftError::Program);
    };
    for part in parts {
        let one = |key| part.get(key).and_then(Value::number) == Some(1.0);
        let arm = part.get("kind").is_some_and(|kind| kind.is_text("arm"));
        if part.fields().is_none() || (arm && !(one("reach") && one("grabbers"))) {
            return Err(DraftError::Part);
        }
    }
    let slots = if upper {
        UPPER_STUDIO_SLOTS
    } else {
        LOWER_STUDIO_SLOTS
    };
    let offered = |chip: &Value| match Chip::from_value(Some(chip)) {
        Some(Chip::Grab | Chip::RotateCw | Chip::Drop) => true,
        Some(_) => upper,
        None => false,
    };
    for tape in tapes {
        let chips = tape.get("chips").and_then(Value::items);
        if !chips.is_some_and(|chips| chips.len() <= slots && chips.iter().all(offered)) {
            return Err(DraftError::Tape);
        }
    }
    Ok(())
}

fn check_target(draft: &Value) -> Option<()> {
    let target = draft.get("targetProduct")?;
    let atoms = target.get("atoms")?.items()?;
    let bonds = target.get("bonds")?.items()?;
    whole(draft.get("targetCount"), 1.0, MAX_STUDIO_TARGET_COUNT)?;
    (atoms.len() <= MAX_STUDIO_TARGET_ATOMS && bonds.len() <= MAX_STUDIO_TARGET_BONDS).then_some(())
}

/// `starterStudioDraft`. `random` is `Math.random()`, for the name.
#[must_use]
pub fn starter_draft(language: &str, lesson: bool, band: Band, random: f64) -> Value {
    let upper = band == Band::G35;
    let arm = Value::object([
        ("kind", Value::string("arm")),
        ("id", Value::Number(1.0)),
        ("anchor", cell(0.0, 0.0)),
        ("facing", Value::Number(0.0)),
        ("reach", Value::Number(1.0)),
        ("grabbers", Value::Number(1.0)),
    ]);
    let chips: &[Chip] = match (upper, lesson) {
        (true, _) => &[Chip::Grab, Chip::RotateCw, Chip::Drop, Chip::Wait],
        (false, true) => &[Chip::Grab, Chip::Drop, Chip::Drop],
        (false, false) => &[Chip::Grab, Chip::RotateCw, Chip::Drop],
    };
    let chips = chips.iter().map(|chip| Value::string(chip.name()));
    let tape = Value::object([
        ("armId", Value::Number(1.0)),
        ("chips", Value::Array(chips.collect())),
    ]);
    let mut parts = vec![arm];
    if !lesson {
        parts.extend(lesson_parts());
    }
    let level_key = if upper {
        Lesson::ReturnLoop
    } else {
        Lesson::FirstDrop
    };
    let mut fields: Vec<(&str, Value)> = vec![
        ("v", Value::Number(1.0)),
        (
            "mode",
            Value::string(if lesson { "target" } else { "open" }),
        ),
    ];
    if upper {
        fields.push(("band", Value::string(band.name())));
    }
    if lesson {
        fields.extend([
            ("levelKey", Value::string(level_key.name())),
            ("targetProduct", water_drop()),
            ("targetCount", Value::Number(level_key.drops())),
        ]);
    } else {
        fields.push(("levelKey", Value::Null));
    }
    fields.extend([
        (
            "program",
            Value::object([
                ("parts", Value::Array(parts)),
                ("tapes", Value::Array(vec![tape])),
            ]),
        ),
        (
            "nameSeed",
            NameSeed::draw(language, None, random).to_value(),
        ),
        ("iterations", Value::Number(0.0)),
    ]);
    Value::Object(fields.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

/// The first lesson's text (`STUDIO_LESSON_COPY`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LessonCopy {
    pub title: &'static str,
    pub goal: &'static str,
    pub hint: &'static str,
    pub reflection: &'static str,
}

/// `studioLessonCopy`.
#[must_use]
pub fn lesson_copy(language: &str) -> &'static LessonCopy {
    const EN: LessonCopy = LessonCopy {
        title: "First Drop",
        goal: "Move one water drop to the output.",
        hint: "Tap step 2. Choose Turn right, then press Run to send water to the output.",
        reflection: "Which step moved the water to the output?",
    };
    const ES: LessonCopy = LessonCopy {
        title: "La primera gota",
        goal: "Lleva una gota de agua a la salida.",
        hint: "Toca el paso 2. Elige Girar a la derecha y pulsa Ejecutar para llevar el agua a la salida.",
        reflection: "¿En qué paso llegó el agua a la salida?",
    };
    if is_spanish(language) { &ES } else { &EN }
}
