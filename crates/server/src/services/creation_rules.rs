//! `backend/src/services/creationContent.ts`, `raceTrack.ts` and
//! `soundDuet.ts`: what a creation of each type may hold, and the title it
//! gets. Nothing else decides what a class will be shown.

use std::sync::LazyLock;

use brightboost_shared::js::Value;
use brightboost_shared::progression::workshop::{valid_card, valid_machine};

use crate::js::{self, Js};
use crate::zod::{Schema, array, enumeration, literal, number, object, string, union};

pub const TYPES: &[&str] = &["race_track", "sound_duet", "coach_card", "gear_pair"];
const LONGEST_NAME: usize = 24;

/// The track editor's board is square to rectangular, 4 to 12 cells a side.
const SMALLEST_BOARD: usize = 4;
const LARGEST_BOARD: usize = 12;
const MOST_PIECES: usize = 64;

const MOST_NOTES: usize = 64;
/// More text than the longest duet the schema allows needs.
const LONGEST_DUET: usize = 8192;
/// Pulses and slots of a cycle, two slots to a pulse, for each grade band.
const CYCLES: [(&str, f64, f64); 2] = [("k2", 4.0, 8.0), ("g35", 8.0, 16.0)];

static TRACK: LazyLock<Schema> = LazyLock::new(|| {
    let cell = || number().int().min(0).max(LARGEST_BOARD - 1);
    let side = || number().int().min(SMALLEST_BOARD).max(LARGEST_BOARD);
    let kinds = &[
        "start",
        "straight",
        "gentleCurve",
        "sharpCurve",
        "boost",
        "finish",
    ];
    let piece = object([
        ("x", cell()),
        ("y", cell()),
        ("type", enumeration(kinds)),
        ("rot", union([0.0, 90.0, 180.0, 270.0].map(literal))),
    ]);
    object([
        ("v", literal(1.0)),
        ("name", string().min(1).max(LONGEST_NAME)),
        ("grid", object([("w", side()), ("h", side())]).strict()),
        ("pieces", array(piece.strict()).min(2).max(MOST_PIECES)),
    ])
    .strict()
});

static DUET: LazyLock<Schema> = LazyLock::new(|| {
    let sounds = &[
        "step", "stomp", "clap", "tap", "chime", "twinkle", "whoosh", "breeze",
    ];
    let note = object([
        ("t", number().int().min(0).max(15)),
        ("soundId", enumeration(sounds)),
    ])
    .strict();
    let layer = || array(note.clone()).max(MOST_NOTES);
    object([
        ("v", literal(1.0)),
        ("name", string().min(1).max(LONGEST_NAME)),
        ("band", enumeration(&["k2", "g35"])),
        ("pulses", union([4.0, 8.0].map(literal))),
        (
            "layers",
            object([("lead", layer()), ("partner", layer())]).strict(),
        ),
        ("spots", array(enumeration(&["tunnel", "puddle"])).max(2)),
        (
            "coverPose",
            enumeration(&["sideBySide", "highFive", "backToBack"]),
        ),
    ])
    .strict()
});

/// `validateCreationContent`: why this content is refused.
pub fn check(kind: &str, content: Option<&Js>) -> Result<(), String> {
    let Some(content @ Js::Obj(_)) = content else {
        return Err("content must be a JSON object".to_owned());
    };
    match kind {
        "coach_card" if !valid_card(&Value::from(content)) => Err("invalid_coach_card".into()),
        "gear_pair" if !valid_machine(&Value::from(content)) => Err("invalid_gear_pair".into()),
        "coach_card" | "gear_pair" => Ok(()),
        "race_track" => check_track(content),
        "sound_duet" => check_duet(content),
        _ => Err(format!("unsupported creation type: {kind}")),
    }
}

/// `deriveCreationTitle`: the name a child put together from the approved words.
pub fn title<'a>(kind: &str, content: &'a Js) -> Option<&'a str> {
    let named = ["race_track", "sound_duet"].contains(&kind);
    let name = content.get("name").filter(|_| named)?.as_str()?;
    Some(js::trim(name)).filter(|name| !name.is_empty())
}

fn fits(schema: &Schema, content: &Js) -> Result<(), String> {
    let Err(issues) = schema.parse(content) else {
        return Ok(());
    };
    let first = issues.first();
    let field = first.and_then(|issue| issue.field());
    let message = first.map_or("", |issue| &issue.message);
    Err(format!(
        "{}: {message}",
        field.as_deref().unwrap_or("content")
    ))
}

/// A step to each side, clockwise from the north. Half a turn is two of them.
const STEPS: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];
const NORTH: usize = 0;
const EAST: usize = 1;
const SOUTH: usize = 2;
const WEST: usize = 3;

struct Piece<'a> {
    at: (i32, i32),
    kind: &'a str,
    quarter_turns: usize,
}

impl<'a> Piece<'a> {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the schema keeps all three small and not negative"
    )]
    fn read(piece: &'a Js) -> Option<Self> {
        let number = |key| piece.get(key).and_then(Js::as_f64);
        Some(Self {
            at: (number("x")? as i32, number("y")? as i32),
            kind: piece.get("type")?.as_str()?,
            quarter_turns: (number("rot")? / 90.0) as usize,
        })
    }

    /// The two sides the road runs between; `None` for the ends of a track.
    fn road(&self) -> Option<[usize; 2]> {
        let turned = |side| (side + self.quarter_turns) % STEPS.len();
        match self.kind {
            "straight" | "boost" if self.quarter_turns.is_multiple_of(2) => Some([WEST, EAST]),
            "straight" | "boost" => Some([NORTH, SOUTH]),
            "gentleCurve" | "sharpCurve" => Some([turned(NORTH), turned(EAST)]),
            _ => None,
        }
    }
}

fn check_track(content: &Js) -> Result<(), String> {
    fits(&TRACK, content)?;
    let grid = |side| content.get("grid")?.get(side)?.as_f64();
    let board = (grid("w").unwrap_or_default(), grid("h").unwrap_or_default());
    let pieces = content
        .get("pieces")
        .and_then(Js::as_arr)
        .unwrap_or_default();
    let pieces: Vec<Piece> = pieces.iter().filter_map(Piece::read).collect();
    ride(&pieces, board).map_err(str::to_owned)
}

/// Every track that is stored can be ridden from its start to a finish.
fn ride(pieces: &[Piece], (width, height): (f64, f64)) -> Result<(), &'static str> {
    let outside =
        |(x, y): (i32, i32)| x < 0 || y < 0 || f64::from(x) >= width || f64::from(y) >= height;
    for (i, piece) in pieces.iter().enumerate() {
        if outside(piece.at) {
            return Err("piece outside the grid");
        }
        if pieces[..i].iter().any(|before| before.at == piece.at) {
            return Err("two pieces on the same cell");
        }
    }
    let mut starts = pieces.iter().filter(|piece| piece.kind == "start");
    let start = starts.next().ok_or("track needs a start")?;
    if starts.next().is_some() {
        return Err("track can only have one start");
    }
    if !pieces.iter().any(|piece| piece.kind == "finish") {
        return Err("track needs a finish flag");
    }

    let (mut at, mut heading) = (start.at, (EAST + start.quarter_turns) % STEPS.len());
    let mut ridden = vec![at];
    loop {
        let (dx, dy) = STEPS[heading];
        at = (at.0 + dx, at.1 + dy);
        if outside(at) {
            return Err("track is not rideable: the road leaves the grid");
        }
        let next = pieces.iter().find(|piece| piece.at == at);
        let next = next.ok_or("track is not rideable: the road ends before a finish")?;
        if next.kind == "finish" {
            return Ok(());
        }
        let entry = (heading + STEPS.len() / 2) % STEPS.len();
        heading = match next.road() {
            Some([one, other]) if one == entry => other,
            Some([one, other]) if other == entry => one,
            _ => return Err("track is not rideable: pieces do not connect"),
        };
        if ridden.contains(&at) {
            return Err("track is not rideable: the road loops without a finish");
        }
        ridden.push(at);
    }
}

fn check_duet(content: &Js) -> Result<(), String> {
    if js::utf16_len(&js::stringify_string(content)) > LONGEST_DUET {
        return Err("duet payload too large".to_owned());
    }
    fits(&DUET, content)?;
    let band = content.get("band").and_then(Js::as_str);
    let cycle = CYCLES.iter().find(|(name, ..)| band == Some(name));
    let (_, pulses, slots) = cycle.copied().unwrap_or(CYCLES[0]);
    if content.get("pulses").and_then(Js::as_f64) != Some(pulses) {
        return Err("pulses do not match the band's cycle".to_owned());
    }
    let notes = ["lead", "partner"].into_iter().flat_map(|layer| {
        let notes = content.get("layers").and_then(|layers| layers.get(layer));
        notes.and_then(Js::as_arr).unwrap_or_default()
    });
    let mut times = notes.filter_map(|note| note.get("t")?.as_f64()).peekable();
    if times.peek().is_none() {
        return Err("duet needs at least one recorded event".to_owned());
    }
    if times.any(|at| at >= slots) {
        return Err("event outside the cycle grid".to_owned());
    }
    Ok(())
}
