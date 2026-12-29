//! The tick loop (`tick.ts`).
//!
//! TypeScript copies its whole state every tick so that a replay can keep each one. This changes one state in
//! place. The seven phases, their order and what each may see are the same.
use crate::{
    board::{Axial, Turn, direction, reset_turn, sweep},
    cells::Cells,
    chemistry::{BOND_CELLS, Element, GlyphDef, GlyphKind, MOST_CELLS, MOST_INPUTS},
    machine::{Arm, Chip, Dispenser, Machine, Part},
    molecule::{Bond, Molecule, MoleculeAtom},
};
use alloc::{string::String, vec::Vec};

/// `TICK_PHASES`.
pub const TICK_PHASES: [&str; 7] = [
    "input",
    "instruction",
    "collision",
    "reaction",
    "output",
    "tapeAdvance",
    "winCheck",
];

/// Ticks a dispenser waits after it fires.
const DISPENSER_COOLDOWN: i32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Atom {
    pub id: i32,
    pub element: Element,
    pub at: Axial,
    /// Still on the cell object its dispenser was given, written `r` before `q`.
    pub(crate) r_first: bool,
}

/// Why a run stopped short.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunError {
    Collision { at: Axial, tick: i32, r_first: bool },
    Stall { tick: i32 },
    TickLimit { tick: i32 },
}

/// One shape that reached an acceptor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Produced {
    pub canonical: String,
    pub molecule: Molecule,
    pub count: i32,
    pub first_tick: i32,
}

/// `RunResult`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunResult {
    pub solved: bool,
    pub cycles: i32,
    pub cost: i32,
    pub area: i32,
    pub instructions: i32,
    /// In the order each shape first arrived.
    pub produced: Vec<Produced>,
    /// Unsolved, and something delivered is the target's mirror image. Left out of the JSON when false.
    pub mirrored: bool,
    pub error: Option<RunError>,
}

pub(crate) struct ArmState<'m> {
    pub arm: &'m Arm,
    pub facing: i32,
    pub held: Vec<i32>,
    pub pointer: usize,
    /// A bit for each turn, from each facing, whose cells are already claimed.
    swept: u16,
}

pub(crate) struct Source<'m> {
    pub dispenser: &'m Dispenser,
    pub ready_at: i32,
}

struct Station {
    kind: GlyphKind,
    def: &'static GlyphDef,
    cells: [Axial; MOST_CELLS],
}

/// Where one arm wants one atom.
#[derive(Clone, Copy)]
struct Move {
    /// Index into `atoms`.
    atom: usize,
    to: Axial,
    owner: i32,
}

/// A machine in motion.
pub struct Simulation<'m> {
    pub(crate) machine: &'m Machine,
    pub(crate) tick: i32,
    /// In the order JavaScript's `Map` would list them.
    pub(crate) atoms: Vec<Atom>,
    /// Sorted between ticks.
    pub(crate) bonds: Vec<Bond>,
    pub(crate) arms: Vec<ArmState<'m>>,
    pub(crate) sources: Vec<Source<'m>>,
    stations: Vec<Station>,
    acceptors: Vec<Axial>,
    pub(crate) area: Cells,
    pub(crate) produced: Vec<Produced>,
    pub(crate) next_atom_id: i32,
    /// Indexes into `produced`, in acceptor order.
    pub(crate) delivered: Vec<usize>,
    pub(crate) error: Option<RunError>,
    /// How many of the target have been delivered.
    goal_count: i32,
    /// Every delivered shape as it arrived, about its root, and its place in `produced`. A shape that comes the
    /// same way round again needs no second canonicalization.
    arrivals: Vec<(Molecule, usize)>,
    scratch: Scratch,
}

/// Buffers kept from tick to tick so that a tick allocates nothing.
#[derive(Default)]
struct Scratch {
    moves: Vec<Move>,
    carried: Vec<i32>,
    component: Vec<i32>,
    /// Atoms made or used by a reaction this tick. Each may take part in one.
    transformed: Vec<i32>,
    arrival: Molecule,
}

fn find_at(atoms: &[Atom], cell: Axial) -> Option<&Atom> {
    atoms.iter().find(|atom| atom.at == cell)
}

/// `connectedIds`: the ids joined to `root` by bonds, itself included, ascending.
fn connected(root: i32, bonds: &[Bond], ids: &mut Vec<i32>) {
    ids.clear();
    ids.push(root);
    if bonds.is_empty() {
        return;
    }
    let mut next = 0;
    while let Some(&id) = ids.get(next) {
        for bond in bonds {
            let other = match id {
                _ if bond.a == id => bond.b,
                _ if bond.b == id => bond.a,
                _ => continue,
            };
            if !ids.contains(&other) {
                ids.push(other);
            }
        }
        next += 1;
    }
    ids.sort_unstable();
}

impl<'m> Simulation<'m> {
    /// `createSimState`: tick 0, before anything has moved.
    #[must_use]
    pub fn new(machine: &'m Machine) -> Self {
        let count = |kind: fn(&Part) -> bool| machine.parts.iter().filter(|p| kind(p)).count();
        let sources = count(|part| matches!(part, Part::Dispenser(_)));
        let mut sim = Self {
            machine,
            tick: 0,
            atoms: Vec::with_capacity(sources * 2),
            bonds: Vec::new(),
            arms: Vec::with_capacity(count(|part| matches!(part, Part::Arm(_)))),
            sources: Vec::with_capacity(sources),
            stations: Vec::with_capacity(count(|part| matches!(part, Part::Glyph(_)))),
            acceptors: Vec::with_capacity(count(|part| matches!(part, Part::Acceptor { .. }))),
            area: Cells::default(),
            produced: Vec::new(),
            next_atom_id: 1,
            delivered: Vec::new(),
            error: None,
            goal_count: 0,
            arrivals: Vec::new(),
            scratch: Scratch::default(),
        };
        for part in &machine.parts {
            match part {
                Part::Arm(arm) => {
                    for cell in arm.shape.cells(arm.facing) {
                        sim.area.insert(cell);
                    }
                    sim.arms.push(ArmState {
                        arm,
                        facing: arm.facing,
                        held: Vec::new(),
                        pointer: 0,
                        swept: 0,
                    });
                }
                Part::Glyph(placed) => {
                    let mut cells = [placed.glyph.anchor; MOST_CELLS];
                    for (slot, cell) in cells.iter_mut().zip(placed.glyph.cells()) {
                        *slot = cell;
                        sim.area.insert(cell);
                    }
                    sim.stations.push(Station {
                        kind: placed.glyph.kind,
                        def: placed.glyph.kind.def(),
                        cells,
                    });
                }
                Part::Dispenser(dispenser) => {
                    sim.area.insert(dispenser.at.at);
                    sim.sources.push(Source {
                        dispenser,
                        ready_at: 1,
                    });
                }
                Part::Acceptor { at, .. } => {
                    sim.area.insert(at.at);
                    sim.acceptors.push(at.at);
                }
            }
        }
        sim
    }

    /// `solved(state)`.
    #[must_use]
    pub fn solved(&self) -> bool {
        self.machine
            .goal
            .as_ref()
            .is_some_and(|goal| self.goal_count >= goal.count)
    }

    /// The run is over, one way or another.
    #[must_use]
    pub fn finished(&self) -> bool {
        self.error.is_some() || self.solved()
    }

    #[must_use]
    pub const fn tick(&self) -> i32 {
        self.tick
    }

    #[must_use]
    pub const fn error(&self) -> Option<RunError> {
        self.error
    }

    /// One tick. Does nothing once the run is over.
    pub fn step(&mut self) {
        if self.finished() {
            return;
        }
        self.tick += 1;
        self.delivered.clear();
        let first_new = self.next_atom_id;
        let mut changed = self.input();
        let (turned, split) = self.instruct();
        changed |= turned;
        if !self.settle(split) {
            self.error = Some(self.first_collision(first_new));
            return;
        }
        changed |= self.react();
        changed |= self.output();
        changed |= self.advance_tapes();
        self.check_end(changed);
    }

    /// Phase 1. Occupancy is judged before any source fires. A blocked one fires as soon as it is clear.
    fn input(&mut self) -> bool {
        let before = self.atoms.len();
        for source in &mut self.sources {
            let dispenser = source.dispenser;
            if self.tick < source.ready_at
                || find_at(&self.atoms[..before], dispenser.at.at).is_some()
            {
                continue;
            }
            // Its cell has been claimed since the start.
            self.atoms.push(Atom {
                id: self.next_atom_id,
                element: dispenser.element,
                at: dispenser.at.at,
                r_first: dispenser.at.r_first,
            });
            self.next_atom_id += 1;
            source.ready_at = self.tick + DISPENSER_COOLDOWN;
        }
        self.atoms.len() > before
    }

    /// Phase 2. Every arm reads the same snapshot; what it carries is proposed, then moved all at once.
    /// Returns whether anything changed, and whether two arms pulled one atom apart.
    fn instruct(&mut self) -> (bool, bool) {
        let Self {
            atoms,
            bonds,
            arms,
            area,
            scratch,
            ..
        } = self;
        let Scratch {
            moves,
            carried,
            component,
            ..
        } = scratch;
        moves.clear();
        let mut changed = false;
        let mut split = false;
        for state in arms.iter_mut() {
            let shape = state.arm.shape;
            let mut turn = Turn::None;
            match state.arm.chips.get(state.pointer) {
                Some(Chip::Grab) => {
                    for tip in shape.tips(state.facing) {
                        if let Some(atom) = find_at(atoms, tip)
                            && !state.held.contains(&atom.id)
                        {
                            state.held.push(atom.id);
                            changed = true;
                        }
                    }
                }
                Some(Chip::Drop) => {
                    changed |= !state.held.is_empty();
                    state.held.clear();
                }
                Some(Chip::RotateCw) => turn = Turn::Clockwise,
                Some(Chip::RotateCcw) => turn = Turn::CounterClockwise,
                Some(Chip::Reset) => turn = reset_turn(state.facing, state.arm.facing),
                Some(Chip::Wait | Chip::Repeat) | None => {}
            }
            if turn != Turn::None {
                changed = true;
                let bit = 1 << (state.facing * 2 + i32::from(turn == Turn::Clockwise));
                if state.swept & bit == 0 {
                    state.swept |= bit;
                    for cell in shape.cells(state.facing) {
                        sweep(cell, shape.anchor, turn, |crossed| {
                            area.insert(crossed);
                        });
                    }
                }
                state.facing = direction(state.facing + turn as i32);
            }
            carried.clear();
            for held in &state.held {
                if carried.contains(held) {
                    continue;
                }
                connected(*held, bonds, component);
                // Two held atoms are in one component or in two that share nothing.
                carried.extend_from_slice(component);
            }
            let from_others = moves.len();
            for id in carried.iter() {
                let Some(atom) = atoms.iter().position(|atom| atom.id == *id) else {
                    continue;
                };
                let from = atoms[atom].at;
                let to = shape.anchor + (from - shape.anchor).rotate(turn as i32);
                split |= moves[..from_others]
                    .iter()
                    .any(|m| m.atom == atom && m.to != to);
                moves.push(Move {
                    atom,
                    to,
                    owner: state.arm.id,
                });
                if turn != Turn::None {
                    sweep(from, shape.anchor, turn, |crossed| {
                        area.insert(crossed);
                    });
                }
            }
        }
        if split {
            // An atom follows the lowest-numbered arm that has it.
            moves.sort_by_key(|m| core::cmp::Reverse(m.owner));
        }
        for m in moves.iter() {
            atoms[m.atom].at = m.to;
            atoms[m.atom].r_first = false;
        }
        (changed, split)
    }

    /// Claims every atom's cell. Phase 3 too: false if two atoms share one, or one is off the board or in a wall.
    fn settle(&mut self, split: bool) -> bool {
        let Machine { bounds, walls, .. } = self.machine;
        let mut clear = !split;
        for atom in &self.atoms {
            clear &= self.area.stand(atom.at, self.tick as u32)
                && bounds.contains(atom.at)
                && (walls.is_empty() || walls.binary_search(&atom.at).is_err());
        }
        clear
    }

    /// The collision to report: least by cell, then by the part to blame, then by atom. The run ends here, so
    /// this builds TypeScript's whole list and no other tick pays for it.
    #[cold]
    fn first_collision(&self, first_new: i32) -> RunError {
        /// An atom nothing moved sorts after every part (`Number.MAX_SAFE_INTEGER`).
        const NO_OWNER: i32 = i32::MAX;
        let moves = &self.scratch.moves;
        let owner = |atom: usize| {
            let movers = moves.iter().filter(|m| m.atom == atom).map(|m| m.owner);
            movers.min().unwrap_or_else(|| {
                // Not moved, so an atom made this tick is still on its dispenser.
                let made = |s: &&Source<'_>| s.dispenser.at.at == self.atoms[atom].at;
                if self.atoms[atom].id < first_new {
                    return NO_OWNER;
                }
                self.sources
                    .iter()
                    .find(made)
                    .map_or(NO_OWNER, |s| s.dispenser.id)
            })
        };
        let mut candidates: Vec<(Axial, i32, i32)> = Vec::new();
        for m in moves {
            let others = moves.iter().filter(|other| other.atom == m.atom);
            if others.clone().any(|other| other.to != m.to) {
                candidates.push((m.to, m.owner, self.atoms[m.atom].id));
            }
        }
        let mut by_id: Vec<usize> = (0..self.atoms.len()).collect();
        by_id.sort_by_key(|i| self.atoms[*i].id);
        let Machine { bounds, walls, .. } = self.machine;
        for (rank, &i) in by_id.iter().enumerate() {
            let atom = &self.atoms[i];
            // The last one to arrive on this cell, as each arrival replaces the one before.
            let under = by_id[..rank].iter().rev();
            if let Some(&other) = under.clone().find(|j| self.atoms[**j].at == atom.at) {
                candidates.push((atom.at, owner(i).min(owner(other)), atom.id));
            }
            if !bounds.contains(atom.at) || walls.binary_search(&atom.at).is_ok() {
                candidates.push((atom.at, owner(i), atom.id));
            }
        }
        let first = candidates.into_iter().min();
        let (at, _, id) = first.unwrap_or((Axial { q: 0, r: 0 }, NO_OWNER, 0));
        let r_first = self
            .atoms
            .iter()
            .any(|atom| atom.id == id && atom.at == at && atom.r_first);
        RunError::Collision {
            at,
            tick: self.tick,
            r_first,
        }
    }

    /// Phase 4. Each glyph in part order, seeing what the ones before it did.
    fn react(&mut self) -> bool {
        self.scratch.transformed.clear();
        let mut changed = false;
        for station in 0..self.stations.len() {
            changed |= self.react_at(station);
        }
        if changed {
            self.bonds.sort_unstable();
        }
        changed
    }

    fn react_at(&mut self, station: usize) -> bool {
        let Station { kind, def, cells } = &self.stations[station];
        let bonding = *kind == GlyphKind::BondSingle;
        let slots = if bonding { &BOND_CELLS } else { def.inputs };
        let mut taken = [Atom {
            id: 0,
            element: Element::Essence,
            at: cells[0],
            r_first: false,
        }; MOST_INPUTS];
        for (atom, slot) in taken.iter_mut().zip(slots) {
            match find_at(&self.atoms, cells[*slot]) {
                Some(found) => *atom = *found,
                None => return false,
            }
        }
        let taken = &taken[..slots.len()];
        let consumed = |id: i32| taken.iter().any(|atom| atom.id == id);
        if bonding {
            // Bonding changes no element, so a transformed atom may still be bonded.
            let (a, b) = (taken[0].id.min(taken[1].id), taken[0].id.max(taken[1].id));
            let bonded = self.bonds.iter().any(|bond| bond.a == a && bond.b == b);
            if !bonded {
                self.bonds.push(Bond { a, b, order: 1 });
            }
            return !bonded;
        }
        let transformed = &mut self.scratch.transformed;
        let blocked = |slot: &usize| {
            find_at(&self.atoms, cells[*slot]).is_some_and(|atom| !consumed(atom.id))
        };
        if taken.iter().any(|atom| transformed.contains(&atom.id))
            || def.outputs.iter().any(blocked)
        {
            return false;
        }
        let mut elements = [Element::Essence; MOST_INPUTS];
        for (element, atom) in elements.iter_mut().zip(taken) {
            *element = atom.element;
        }
        let elements = &elements[..taken.len()];
        let mut reactions = def.reactions.iter();
        let Some(products) = reactions.find_map(|reaction| reaction.resolve(elements)) else {
            return false;
        };
        self.atoms.retain(|atom| !consumed(atom.id));
        transformed.extend(taken.iter().map(|atom| atom.id));
        let first_product = self.atoms.len();
        for (element, slot) in products.iter().zip(def.outputs) {
            let at = cells[*slot];
            // Changed in place, an atom keeps its id, its bonds and the grip on it. Elsewhere it is a new atom.
            let id = match taken.iter().find(|atom| atom.at == at) {
                Some(old) => old.id,
                None => {
                    self.next_atom_id += 1;
                    self.next_atom_id - 1
                }
            };
            transformed.push(id);
            self.atoms.push(Atom {
                id,
                element: *element,
                at,
                r_first: false,
            });
        }
        let made = &self.atoms[first_product..];
        let gone = |id: i32| consumed(id) && !made.iter().any(|atom| atom.id == id);
        self.bonds.retain(|bond| !gone(bond.a) && !gone(bond.b));
        for state in &mut self.arms {
            state.held.retain(|id| !gone(*id));
        }
        true
    }

    /// Phase 5. Each acceptor takes the whole molecule standing on it.
    fn output(&mut self) -> bool {
        for acceptor in 0..self.acceptors.len() {
            let cell = self.acceptors[acceptor];
            let Some(root) = find_at(&self.atoms, cell) else {
                continue;
            };
            let Scratch {
                component, arrival, ..
            } = &mut self.scratch;
            connected(root.id, &self.bonds, component);
            let index = |id: i32| component.binary_search(&id).ok().map(|i| i as i32);
            arrival.atoms.clear();
            for id in component.iter() {
                if let Some(atom) = self.atoms.iter().find(|atom| atom.id == *id) {
                    arrival.atoms.push(MoleculeAtom {
                        element: atom.element,
                        at: atom.at - cell,
                    });
                }
            }
            arrival.bonds.clear();
            arrival.bonds.extend(self.bonds.iter().filter_map(|bond| {
                Some(Bond {
                    a: index(bond.a)?,
                    b: index(bond.b)?,
                    order: bond.order,
                })
            }));
            let known = self
                .arrivals
                .iter()
                .find(|(shape, _)| shape == arrival)
                .map(|(_, slot)| *slot);
            let slot = known.unwrap_or_else(|| {
                let (canonical, molecule) = arrival.canonical();
                let mut listed = self.produced.iter();
                let slot = listed
                    .position(|p| p.canonical == canonical)
                    .unwrap_or_else(|| {
                        self.produced.push(Produced {
                            canonical,
                            molecule,
                            count: 0,
                            first_tick: self.tick,
                        });
                        self.produced.len() - 1
                    });
                self.arrivals.push((arrival.clone(), slot));
                slot
            });
            let entry = &mut self.produced[slot];
            entry.count += 1;
            if let Some(goal) = &self.machine.goal
                && goal.canonical == entry.canonical
            {
                self.goal_count = entry.count;
            }
            self.delivered.push(slot);
            let gone = |id: i32| component.binary_search(&id).is_ok();
            self.atoms.retain(|atom| !gone(atom.id));
            self.bonds.retain(|bond| !gone(bond.a));
            for state in &mut self.arms {
                state.held.retain(|id| !gone(*id));
            }
        }
        !self.delivered.is_empty()
    }

    /// Phase 6. RESET repeats until the arm is home, REPEAT starts over, and a finished tape stays finished.
    fn advance_tapes(&mut self) -> bool {
        let mut changed = false;
        for state in &mut self.arms {
            let next = match state.arm.chips.get(state.pointer) {
                None => state.pointer,
                Some(Chip::Repeat) => 0,
                Some(Chip::Reset) if state.facing != state.arm.facing => state.pointer,
                Some(_) => state.pointer + 1,
            };
            changed |= next != state.pointer;
            state.pointer = next;
        }
        changed
    }

    /// Phase 7. Solving on the last allowed tick beats the limit. A stall needs every tape done, no source that
    /// could still fire, and a tick on which nothing changed.
    fn check_end(&mut self, changed: bool) {
        let tick = self.tick;
        if self.solved() {
            return;
        }
        if tick >= self.machine.max_ticks {
            self.error = Some(RunError::TickLimit { tick });
        } else if !changed
            && self
                .arms
                .iter()
                .all(|state| state.pointer >= state.arm.chips.len())
            && self
                .sources
                .iter()
                .all(|source| find_at(&self.atoms, source.dispenser.at.at).is_some())
        {
            self.error = Some(RunError::Stall { tick });
        }
    }

    /// `resultOf`, given up with the simulation so that nothing is copied.
    #[must_use]
    pub fn into_result(mut self) -> RunResult {
        let produced = core::mem::take(&mut self.produced);
        self.result_with(produced)
    }

    /// `resultOf`, at any tick.
    #[must_use]
    pub fn result(&self) -> RunResult {
        self.result_with(self.produced.clone())
    }

    fn result_with(&self, produced: Vec<Produced>) -> RunResult {
        let solved = self.solved();
        let mirrored = !solved
            && self.machine.goal.as_ref().is_some_and(|goal| {
                produced.iter().any(|p| {
                    p.molecule.atoms.len() == goal.molecule.atoms.len()
                        && p.canonical != goal.canonical
                        && p.molecule.reflected().canonicalize() == goal.canonical
                })
            });
        RunResult {
            solved,
            cycles: self.tick,
            cost: self.machine.cost(),
            area: self.area.len() as i32,
            instructions: self.machine.instructions,
            produced,
            mirrored,
            error: self.error,
        }
    }
}
