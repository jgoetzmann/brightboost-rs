//! Results, states and replays as JSON text, byte for byte what `JSON.stringify` makes of TypeScript's.
use crate::{
    board::Axial,
    machine::Part,
    molecule::Molecule,
    sim::{Atom, Produced, RunError, RunResult, Simulation},
    write::{axial, bonds, field, list},
};
use alloc::{string::String, vec::Vec};
use brightboost_shared::js::number::write_int;

fn error(out: &mut String, error: Option<RunError>) {
    let tick = match error {
        None => return,
        Some(RunError::Collision { at, tick, r_first }) => {
            out.push_str(",\"error\":{\"kind\":\"collision\",\"at\":");
            axial(out, at, r_first);
            out.push(',');
            tick
        }
        Some(RunError::Stall { tick }) => {
            out.push_str(",\"error\":{\"kind\":\"stall\",");
            tick
        }
        Some(RunError::TickLimit { tick }) => {
            out.push_str(",\"error\":{\"kind\":\"tick_limit\",");
            tick
        }
    };
    field(out, "\"tick\":", tick);
    out.push('}');
}

/// Molecule text holds quotes, and nothing else that needs an escape.
fn quoted(out: &mut String, canonical: &str) {
    out.push('"');
    for (i, piece) in canonical.split('"').enumerate() {
        out.push_str(if i == 0 { "" } else { "\\\"" });
        out.push_str(piece);
    }
    out.push('"');
}

fn produced(out: &mut String, entries: &[Produced], with_molecules: bool) {
    list(out, entries, |out, entry| {
        out.push_str("{\"canonical\":");
        quoted(out, &entry.canonical);
        if with_molecules {
            // The molecule is what the canonical text parses to, so it prints as that text.
            out.push_str(",\"molecule\":");
            out.push_str(&entry.canonical);
        }
        field(out, ",\"count\":", entry.count);
        field(out, ",\"firstTick\":", entry.first_tick);
        out.push('}');
    });
}

const fn flag(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

impl RunResult {
    fn write_counts(&self, out: &mut String) {
        out.push_str("{\"solved\":");
        out.push_str(flag(self.solved));
        field(out, ",\"cycles\":", self.cycles);
        field(out, ",\"cost\":", self.cost);
        field(out, ",\"area\":", self.area);
        field(out, ",\"instructions\":", self.instructions);
        out.push_str(",\"produced\":");
    }

    /// `JSON.stringify(result)`.
    #[must_use]
    pub fn stringify(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    /// Appends `JSON.stringify(result)`.
    pub fn write(&self, out: &mut String) {
        self.write_counts(out);
        produced(out, &self.produced, true);
        if self.mirrored {
            out.push_str(",\"mirrored\":true");
        }
        error(out, self.error);
        out.push('}');
    }

    /// The `lastRun` a saved machine keeps (`verify` in `greatWorkMachines.ts`): no molecules, no error, and
    /// `mirrored` always present. `verified_at` is an ISO date and time, which needs no escape.
    #[must_use]
    pub fn verified_json(&self, verified_at: &str) -> String {
        let mut out = String::new();
        self.write_counts(&mut out);
        produced(&mut out, &self.produced, false);
        out.push_str(",\"mirrored\":");
        out.push_str(flag(self.mirrored));
        out.push_str(",\"engineVersion\":\"");
        out.push_str(crate::VERSION);
        out.push_str("\",\"verifiedAt\":\"");
        out.push_str(verified_at);
        out.push_str("\"}");
        out
    }
}

/// What put itself on a cell, by id.
enum By {
    Atom(i32),
    Glyph(i32),
    Fixed(i32),
}

/// What stands on one cell of the board.
#[derive(Default)]
struct Covered {
    r_first: bool,
    atom: Option<i32>,
    glyph: Option<i32>,
    fixed: Option<i32>,
}

impl Simulation<'_> {
    /// `[["q,r",{…}],…]`: every cell with a part's anchor, a glyph or an atom on it, sorted.
    fn write_board(&self, out: &mut String) {
        let mut placed: Vec<(Axial, Covered)> = Vec::new();
        let mut place = |at, r_first, by| {
            let mut covered = Covered {
                r_first,
                ..Covered::default()
            };
            match by {
                By::Atom(id) => covered.atom = Some(id),
                By::Glyph(id) => covered.glyph = Some(id),
                By::Fixed(id) => covered.fixed = Some(id),
            }
            placed.push((at, covered));
        };
        for part in &self.machine.parts {
            let id = part.id();
            match part {
                Part::Arm(arm) => place(arm.shape.anchor, arm.anchor_r_first, By::Fixed(id)),
                Part::Glyph(placed) => {
                    for cell in placed.glyph.cells() {
                        place(cell, false, By::Glyph(id));
                    }
                }
                Part::Dispenser(source) => place(source.at.at, source.at.r_first, By::Fixed(id)),
                Part::Acceptor { at, .. } => place(at.at, at.r_first, By::Fixed(id)),
            }
        }
        let mut atoms: Vec<&Atom> = self.atoms.iter().collect();
        atoms.sort_by_key(|atom| atom.id);
        for atom in atoms {
            place(atom.at, atom.r_first, By::Atom(atom.id));
        }
        placed.sort_by_key(|(cell, _)| *cell);
        let mut cells: Vec<(Axial, Covered)> = Vec::with_capacity(placed.len());
        for (cell, next) in placed {
            match cells.last_mut() {
                // The first object placed on a cell decides how its coordinates are written.
                Some((at, covered)) if *at == cell => {
                    covered.atom = next.atom.or(covered.atom);
                    covered.glyph = next.glyph.or(covered.glyph);
                    covered.fixed = next.fixed.or(covered.fixed);
                }
                _ => cells.push((cell, next)),
            }
        }
        let id = |out: &mut String, key: &str, id: Option<i32>| {
            out.push_str(key);
            match id {
                Some(id) => write_int(out, i64::from(id)),
                None => out.push_str("null"),
            }
        };
        out.push_str("{\"cells\":");
        list(out, &cells, |out, (at, covered)| {
            out.push_str("[\"");
            at.write_key(out);
            out.push_str("\",{\"at\":");
            axial(out, *at, covered.r_first);
            id(out, ",\"atomId\":", covered.atom);
            id(out, ",\"glyphId\":", covered.glyph);
            id(out, ",\"staticId\":", covered.fixed);
            out.push_str("}]");
        });
        let bounds = self.machine.bounds;
        for (i, key) in self.machine.bounds_order.iter().enumerate() {
            out.push_str(if i == 0 { ",\"bounds\":{" } else { "," });
            match key {
                0 => field(out, "\"minQ\":", bounds.min_q),
                1 => field(out, "\"maxQ\":", bounds.max_q),
                2 => field(out, "\"minR\":", bounds.min_r),
                _ => field(out, "\"maxR\":", bounds.max_r),
            }
        }
        out.push_str("}}");
    }

    fn write_atom(out: &mut String, atom: &Atom) {
        field(out, "{\"id\":", atom.id);
        out.push_str(",\"element\":\"");
        out.push_str(atom.element.name());
        out.push_str("\",\"at\":");
        axial(out, atom.at, atom.r_first);
        out.push('}');
    }

    fn write_arm(&self, out: &mut String, index: usize) {
        let state = &self.arms[index];
        let shape = state.arm.shape;
        field(out, "{\"id\":", state.arm.id);
        out.push_str(",\"anchor\":");
        axial(out, shape.anchor, state.arm.anchor_r_first);
        field(out, ",\"grabbers\":", shape.grabbers);
        field(out, ",\"reach\":", shape.reach);
        field(out, ",\"facing\":", state.facing);
        // Tracks are not implemented, so no arm leaves the first place on one.
        out.push_str(",\"trackIndex\":0,\"held\":");
        list(out, &state.held, |out, id| write_int(out, i64::from(*id)));
        out.push('}');
    }

    fn write_delivered(&self, out: &mut String) {
        list(out, &self.delivered, |out, slot| {
            out.push_str(&self.produced[*slot].canonical);
        });
    }

    /// Appends the whole `SimState` but `level` and `program`, which never change. A `Map` is written as its
    /// entries and a `Set` as its values, in JavaScript's order.
    pub fn write_state(&self, out: &mut String) {
        field(out, "{\"tick\":", self.tick);
        out.push_str(",\"board\":");
        self.write_board(out);
        out.push_str(",\"atoms\":");
        list(out, &self.atoms, |out, atom| {
            field(out, "[", atom.id);
            out.push(',');
            Self::write_atom(out, atom);
            out.push(']');
        });
        out.push_str(",\"bonds\":");
        bonds(out, &self.bonds);
        out.push_str(",\"arms\":");
        list(out, 0..self.arms.len(), |out, i| {
            field(out, "[", self.arms[i].arm.id);
            out.push(',');
            self.write_arm(out, i);
            out.push(']');
        });
        out.push_str(",\"tapePointers\":");
        list(out, &self.arms, |out, state| {
            field(out, "[", state.arm.id);
            field(out, ",", state.pointer as i64);
            out.push(']');
        });
        out.push_str(",\"dispenserReadyAt\":");
        list(out, &self.sources, |out, source| {
            field(out, "[", source.dispenser.id);
            field(out, ",", source.ready_at);
            out.push(']');
        });
        out.push_str(",\"produced\":");
        produced(out, &self.produced, true);
        out.push_str(",\"areaClaimed\":");
        list(out, self.area.iter(), |out, cell| {
            out.push('"');
            cell.write_key(out);
            out.push('"');
        });
        field(out, ",\"nextAtomId\":", self.next_atom_id);
        out.push_str(",\"deliveredThisTick\":");
        self.write_delivered(out);
        error(out, self.error);
        out.push('}');
    }

    /// Appends the `TickResult` that `runMachineTraced` yields, written as `serialize` in the engine's own tests
    /// writes it: `areaClaimed` sorted as text.
    pub fn write_tick_result(&self, out: &mut String) {
        field(out, "{\"tick\":", self.tick);
        out.push_str(",\"board\":");
        self.write_board(out);
        out.push_str(",\"arms\":");
        list(out, 0..self.arms.len(), |out, i| self.write_arm(out, i));
        out.push_str(",\"atoms\":");
        list(out, &self.atoms, Self::write_atom);
        out.push_str(",\"bonds\":");
        bonds(out, &self.bonds);
        out.push_str(",\"deliveredThisTick\":");
        self.write_delivered(out);
        let mut area: Vec<String> = self
            .area
            .iter()
            .map(|cell| {
                let mut key = String::new();
                cell.write_key(&mut key);
                key
            })
            .collect();
        area.sort_unstable();
        out.push_str(",\"areaClaimed\":");
        list(out, &area, |out, key| {
            out.push('"');
            out.push_str(key);
            out.push('"');
        });
        error(out, self.error);
        out.push('}');
    }

    /// The molecules delivered this tick, in acceptor order.
    pub fn delivered(&self) -> impl Iterator<Item = &Molecule> {
        self.delivered
            .iter()
            .map(|slot| &self.produced[*slot].molecule)
    }
}
