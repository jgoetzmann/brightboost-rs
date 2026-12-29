//! Molecules and the canonical text two of them share when they are the same shape (`matching.ts`).
use crate::{
    board::{Axial, at},
    chemistry::Element,
};
use alloc::{string::String, vec::Vec};
use brightboost_shared::js::{Value, number};

/// The largest molecule, and the largest coordinate, that will be canonicalized at all.
pub const MOST_ATOMS: usize = 8192;
pub const FURTHEST_COORDINATE: i32 = 4096;
/// A hex cell has six neighbours, so no lattice molecule has more bonds than this for each atom.
const BONDS_PER_ATOM: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MoleculeAtom {
    pub element: Element,
    pub at: Axial,
}

/// `a` and `b` index a molecule's atoms, or name a simulation's atoms by id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Bond {
    pub a: i32,
    pub b: i32,
    pub order: i32,
}

/// One connected piece of matter.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Molecule {
    pub atoms: Vec<MoleculeAtom>,
    pub bonds: Vec<Bond>,
}

/// Why something is not a molecule. The name of each is the message TypeScript throws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoleculeError {
    Shape,
    ExtraField,
    Atom,
    Overlap,
    Bond,
    DuplicateBond,
}

impl MoleculeError {
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Shape => "GW_MOLECULE_SHAPE",
            Self::ExtraField => "GW_MOLECULE_EXTRA_FIELD",
            Self::Atom => "GW_MOLECULE_ATOM",
            Self::Overlap => "GW_MOLECULE_OVERLAP",
            Self::Bond => "GW_MOLECULE_BOND",
            Self::DuplicateBond => "GW_MOLECULE_DUPLICATE_BOND",
        }
    }
}

impl core::fmt::Display for MoleculeError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

impl core::error::Error for MoleculeError {}

/// Every key of `value` is one of `known`. True for anything that is not an object: it has no keys to object to.
pub(crate) fn only_fields(value: &Value, known: &[&str]) -> bool {
    value
        .fields()
        .unwrap_or_default()
        .iter()
        .all(|(key, _)| known.iter().any(|k| key == k))
}

/// An object's fields picked out by name in one pass, and whether it had any other.
pub(crate) struct Fields<'a, const N: usize> {
    pub values: [Option<&'a Value>; N],
    pub others: bool,
}

impl<'a, const N: usize> Fields<'a, N> {
    /// Nothing at all from a value that is not an object.
    pub fn read(value: &'a Value, names: &[&str; N]) -> Self {
        let mut read = Self {
            values: [None; N],
            others: false,
        };
        // Fields nearly always come in the order the names do, so look just past the last match first.
        let mut next = 0;
        for (key, value) in value.fields().unwrap_or_default() {
            let found = (next..N).chain(0..next).find(|i| key == names[*i]);
            match found {
                Some(i) => {
                    read.values[i] = Some(value);
                    next = i + 1;
                }
                None => read.others = true,
            }
        }
        read
    }
}

/// A whole number from `low` to `high`.
pub(crate) fn integer(value: Option<&Value>, low: i32, high: i32) -> Option<i32> {
    let x = value?.number()?;
    (number::is_integer(x) && x >= f64::from(low) && x <= f64::from(high)).then_some(x as i32)
}

fn atom_from(value: &Value) -> Option<MoleculeAtom> {
    let atom = Fields::read(value, &["element", "at"]);
    let [element, cell] = atom.values;
    let cell = Fields::read(cell?, &["q", "r"]);
    let [q, r] = cell
        .values
        .map(|x| integer(x, -FURTHEST_COORDINATE, FURTHEST_COORDINATE));
    (!atom.others && !cell.others).then_some(MoleculeAtom {
        element: Element::from_value(element)?,
        at: at(q?, r?),
    })
}

fn bond_from(value: &Value, atoms: usize) -> Option<Bond> {
    let bond = Fields::read(value, &["a", "b", "order"]);
    let [a, b, order] = bond.values;
    let end = |x| integer(x, 0, atoms as i32 - 1);
    let (a, b, order) = (end(a)?, end(b)?, integer(order, 1, 3)?);
    (!bond.others && a != b && order != 2).then_some(Bond { a, b, order })
}

/// `seen` holds what came before. Sorting beats comparing every pair once a molecule is large.
fn any_repeat<T: Ord + Copy>(mut items: Vec<T>) -> bool {
    items.sort_unstable();
    items.windows(2).any(|pair| pair[0] == pair[1])
}

impl Molecule {
    /// `assertMolecule` on any JSON value.
    ///
    /// # Errors
    /// The first complaint TypeScript would throw.
    pub fn from_value(value: Option<&Value>) -> Result<Self, MoleculeError> {
        let shape = |key| value.and_then(|m| m.get(key)).and_then(Value::items);
        let (Some(value), Some(atoms), Some(bonds)) = (value, shape("atoms"), shape("bonds"))
        else {
            return Err(MoleculeError::Shape);
        };
        if atoms.is_empty()
            || atoms.len() > MOST_ATOMS
            || bonds.len() > atoms.len() * BONDS_PER_ATOM
        {
            return Err(MoleculeError::Shape);
        }
        if !only_fields(value, &["atoms", "bonds"]) {
            return Err(MoleculeError::ExtraField);
        }
        // TypeScript checks shape and overlap atom by atom, so whichever fault comes first wins.
        let good: Vec<MoleculeAtom> = atoms.iter().map_while(atom_from).collect();
        if any_repeat(good.iter().map(|a| a.at).collect()) {
            return Err(MoleculeError::Overlap);
        }
        if good.len() < atoms.len() {
            return Err(MoleculeError::Atom);
        }
        let edges: Vec<Bond> = bonds
            .iter()
            .map_while(|b| bond_from(b, good.len()))
            .collect();
        if any_repeat(edges.iter().map(|e| (e.a.min(e.b), e.a.max(e.b))).collect()) {
            return Err(MoleculeError::DuplicateBond);
        }
        if edges.len() < bonds.len() {
            return Err(MoleculeError::Bond);
        }
        Ok(Self {
            atoms: good,
            bonds: edges,
        })
    }

    /// Turned, sorted by cell, and moved so that its first atom is the origin.
    fn normalized(&self, steps: i32, work: &mut Work, into: &mut Self) {
        let Work { placed, rank } = work;
        placed.clear();
        placed.extend(self.atoms.iter().map(|a| a.at.rotate(steps)).zip(0..));
        // Atoms never share a cell, so the order is total without TypeScript's tie-break on the element.
        placed.sort_unstable();
        rank.clear();
        rank.resize(placed.len(), 0);
        for (new, (_, old)) in (0..).zip(placed.iter()) {
            rank[*old] = new;
        }
        let origin = placed[0].0;
        into.atoms.clear();
        into.atoms
            .extend(placed.iter().map(|(cell, old)| MoleculeAtom {
                element: self.atoms[*old].element,
                at: *cell - origin,
            }));
        into.bonds.clear();
        into.bonds.extend(self.bonds.iter().map(|bond| {
            let (a, b) = (rank[bond.a as usize], rank[bond.b as usize]);
            Bond {
                a: a.min(b),
                b: a.max(b),
                order: bond.order,
            }
        }));
        into.bonds.sort_unstable();
    }

    /// `canonicalRotations`: the text of all six turns. Reflections are left out, or chirality would vanish.
    #[must_use]
    pub fn canonical_rotations(&self) -> [String; 6] {
        let (mut work, mut turned) = (Work::default(), Self::default());
        [0, 1, 2, 3, 4, 5].map(|steps| {
            self.normalized(steps, &mut work, &mut turned);
            turned.stringify()
        })
    }

    /// The least text of the six, and the molecule it describes.
    #[must_use]
    pub fn canonical(&self) -> (String, Self) {
        let (mut work, mut turned) = (Work::default(), Self::default());
        self.normalized(0, &mut work, &mut turned);
        let (mut best_text, mut best) = (turned.stringify(), turned);
        // One atom looks the same from everywhere.
        let turns = if self.atoms.len() == 1 { 1 } else { 6 };
        let (mut text, mut turned) = (String::new(), Self::default());
        for steps in 1..turns {
            self.normalized(steps, &mut work, &mut turned);
            text.clear();
            turned.write(&mut text);
            if text < best_text {
                core::mem::swap(&mut text, &mut best_text);
                core::mem::swap(&mut turned, &mut best);
            }
        }
        (best_text, best)
    }

    /// `canonicalize`.
    #[must_use]
    pub fn canonicalize(&self) -> String {
        self.canonical().0
    }

    /// `matches`: the same shape, whichever way it is turned.
    #[must_use]
    pub fn matches(&self, target: &Self) -> bool {
        self.canonicalize() == target.canonicalize()
    }

    /// `reflectMolecule`.
    ///
    /// The mirror image of a molecule wider than [`FURTHEST_COORDINATE`] can pass that limit, where TypeScript
    /// refuses to canonicalize it. No machine makes one: its board is 513 cells wide.
    #[must_use]
    pub fn reflected(&self) -> Self {
        Self {
            atoms: self
                .atoms
                .iter()
                .map(|a| MoleculeAtom {
                    element: a.element,
                    at: a.at.reflect(),
                })
                .collect(),
            bonds: self.bonds.clone(),
        }
    }

    /// `isMirrorOf`: a different shape whose mirror image is the target.
    #[must_use]
    pub fn is_mirror_of(&self, target: &Self) -> bool {
        let target = target.canonicalize();
        self.canonicalize() != target && self.reflected().canonicalize() == target
    }

    /// `hasCell`.
    #[must_use]
    pub fn has_cell(&self, cell: Axial) -> bool {
        self.atoms.iter().any(|a| a.at == cell)
    }

    #[must_use]
    pub fn stringify(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    /// Appends `JSON.stringify(self)`.
    pub fn write(&self, out: &mut String) {
        /// Bytes for one atom, with room for most.
        const ATOM_TEXT: usize = 48;
        const ENDS: usize = 24;
        out.reserve(self.atoms.len() * ATOM_TEXT + ENDS);
        out.push_str("{\"atoms\":[");
        for (i, atom) in self.atoms.iter().enumerate() {
            out.push_str(if i == 0 {
                "{\"element\":\""
            } else {
                ",{\"element\":\""
            });
            out.push_str(atom.element.name());
            out.push_str("\",\"at\":");
            crate::write::axial(out, atom.at, false);
            out.push('}');
        }
        out.push_str("],\"bonds\":");
        crate::write::bonds(out, &self.bonds);
        out.push('}');
    }
}

#[derive(Default)]
struct Work {
    placed: Vec<(Axial, usize)>,
    /// Each atom's new index, by its old one.
    rank: Vec<i32>,
}
