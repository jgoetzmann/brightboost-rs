//! Elements, glyphs and the ten reactions (`reactions.ts`).
use crate::board::{Axial, at};
use brightboost_shared::string_enum;

string_enum! {
    /// The seventeen elements.
    pub enum Element {
        Essence = "essence",
        Fire = "fire",
        Water = "water",
        Air = "air",
        Earth = "earth",
        Grass = "grass",
        Life = "life",
        Death = "death",
        Balance = "balance",
        Omni = "omni",
        Copper = "copper",
        Silver = "silver",
        Gold = "gold",
        Platinum = "platinum",
        Emerald = "emerald",
        Diamond = "diamond",
        Catalyst = "catalyst",
    }
}
string_enum! {
    pub enum ElementClass {
        Base = "base",
        Cardinal = "cardinal",
        Derived = "derived",
        Ladder = "ladder",
        Special = "special",
    }
}
string_enum! {
    pub enum GlyphKind {
        Simplify = "simplify",
        Duplicate = "duplicate",
        Growth = "growth",
        Compression = "compression",
        Refinement = "refinement",
        Affect = "affect",
        Realize = "realize",
        Unification = "unification",
        Destroy = "destroy",
        BondSingle = "bond_single",
    }
}
string_enum! {
    pub enum ReactionId {
        Simplify = "simplify",
        Duplicate = "duplicate",
        Growth = "growth",
        AffectDeath = "affect_death",
        AffectLife = "affect_life",
        Realize = "realize",
        Unification = "unification",
        Compression = "compression",
        Refinement = "refinement",
        Destroy = "destroy",
    }
}

use Element::{
    Air, Balance, Catalyst, Copper, Death, Diamond, Earth, Emerald, Essence, Fire, Gold, Grass,
    Life, Omni, Platinum, Silver, Water,
};

/// Rungs 1 to 6.
pub const LADDER: [Element; 6] = [Copper, Silver, Gold, Platinum, Emerald, Diamond];

impl Element {
    #[must_use]
    pub const fn class(self) -> ElementClass {
        match self {
            Essence => ElementClass::Base,
            Fire | Water | Air | Earth => ElementClass::Cardinal,
            Grass | Life | Death | Balance | Omni => ElementClass::Derived,
            Copper | Silver | Gold | Platinum | Emerald | Diamond => ElementClass::Ladder,
            Catalyst => ElementClass::Special,
        }
    }

    /// `promote`: the next rung, or Diamond again. `None` off the ladder, where TypeScript throws
    /// `GW_NOT_LADDER_ELEMENT`.
    #[must_use]
    pub const fn promoted(self) -> Option<Self> {
        Some(match self {
            Copper => Silver,
            Silver => Gold,
            Gold => Platinum,
            Platinum => Emerald,
            Emerald | Diamond => Diamond,
            _ => return None,
        })
    }
}

/// What one input of a reaction accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Element(Element),
    Class(ElementClass),
    /// Any rung, the same one for every such input.
    Ladder,
    Any,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    Element(Element),
    /// The rung after the one that went in.
    Promote,
    /// Whatever this input was.
    Copy(usize),
}

#[derive(Clone, Copy, Debug)]
pub struct Reaction {
    pub id: ReactionId,
    pub inputs: &'static [Input],
    pub outputs: &'static [Output],
    pub caps_at_diamond: bool,
}

/// The most atoms any reaction takes.
pub const MOST_INPUTS: usize = 4;
/// The most cells any glyph covers.
pub const MOST_CELLS: usize = 5;

/// What a reaction makes, in output order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Products {
    elements: [Element; 2],
    len: usize,
}

impl core::ops::Deref for Products {
    type Target = [Element];
    fn deref(&self) -> &[Element] {
        &self.elements[..self.len]
    }
}

impl ReactionId {
    #[must_use]
    pub const fn reaction(self) -> &'static Reaction {
        use Input::{Any, Class, Element as In, Ladder};
        use Output::{Copy, Element as Out, Promote};
        const CARDINAL: Input = Class(ElementClass::Cardinal);
        const fn row(
            id: ReactionId,
            inputs: &'static [Input],
            outputs: &'static [Output],
        ) -> Reaction {
            Reaction {
                id,
                inputs,
                outputs,
                caps_at_diamond: matches!(id, ReactionId::Compression | ReactionId::Refinement),
            }
        }
        const ROWS: [Reaction; 10] = [
            row(ReactionId::Simplify, &[CARDINAL], &[Out(Essence)]),
            row(
                ReactionId::Duplicate,
                &[In(Essence), CARDINAL],
                &[Copy(1), Copy(1)],
            ),
            row(ReactionId::Growth, &[In(Water), In(Earth)], &[Out(Grass)]),
            row(
                ReactionId::AffectDeath,
                &[In(Grass), In(Fire)],
                &[Out(Death)],
            ),
            row(ReactionId::AffectLife, &[In(Grass), In(Air)], &[Out(Life)]),
            row(
                ReactionId::Realize,
                &[In(Death), In(Life)],
                &[Out(Balance), Out(Balance)],
            ),
            row(
                ReactionId::Unification,
                &[In(Fire), In(Water), In(Air), In(Earth)],
                &[Out(Omni)],
            ),
            row(ReactionId::Compression, &[Ladder, Ladder], &[Promote]),
            row(ReactionId::Refinement, &[Ladder, In(Catalyst)], &[Promote]),
            row(ReactionId::Destroy, &[Any], &[]),
        ];
        const TABLE: &[Reaction; 10] = &ROWS;
        &TABLE[self as usize]
    }

    /// `resolveReaction`: matches the atoms to the inputs in any order, taking the first assignment that works.
    #[must_use]
    pub fn resolve(self, atoms: &[Element]) -> Option<Products> {
        let reaction = self.reaction();
        if reaction.inputs.len() != atoms.len() {
            return None;
        }
        let mut bound = [Essence; MOST_INPUTS];
        if !assign(reaction.inputs, atoms, 0, 0, None, &mut bound) {
            return None;
        }
        let mut products = Products {
            elements: [Essence; 2],
            len: reaction.outputs.len(),
        };
        for (slot, output) in products.elements.iter_mut().zip(reaction.outputs) {
            *slot = match output {
                Output::Element(element) => *element,
                Output::Copy(input) => bound[*input],
                // Both reactions that promote take the rung as their first input.
                Output::Promote => bound[0].promoted()?,
            };
        }
        Some(products)
    }
}

/// Fills `bound[input..]`. `used` is a bit for each atom already taken, `rung` the rung the inputs share.
fn assign(
    inputs: &[Input],
    atoms: &[Element],
    used: u8,
    input: usize,
    rung: Option<Element>,
    bound: &mut [Element; MOST_INPUTS],
) -> bool {
    let Some(wanted) = inputs.get(input) else {
        return true;
    };
    for (i, atom) in atoms.iter().enumerate() {
        let accepts = match wanted {
            Input::Any => true,
            Input::Element(element) => element == atom,
            Input::Class(class) => *class == atom.class(),
            Input::Ladder => {
                atom.class() == ElementClass::Ladder && rung.is_none_or(|rung| rung == *atom)
            }
        };
        if used & 1 << i != 0 || !accepts {
            continue;
        }
        bound[input] = *atom;
        let rung = if *wanted == Input::Ladder {
            Some(*atom)
        } else {
            rung
        };
        if assign(inputs, atoms, used | 1 << i, input + 1, rung, bound) {
            return true;
        }
    }
    false
}

/// A glyph's cells about its anchor, and what each one is for.
#[derive(Clone, Copy, Debug)]
pub struct GlyphDef {
    pub cells: &'static [Axial],
    /// Indexes into `cells`.
    pub inputs: &'static [usize],
    pub outputs: &'static [usize],
    pub consumes: &'static [usize],
    pub cost: i32,
    /// Tried in order. Empty for the bonding glyph, which changes no element.
    pub reactions: &'static [ReactionId],
}

/// The bonding glyph's two cells. Its table row lists no inputs.
pub const BOND_CELLS: [usize; 2] = [0, 1];

impl GlyphKind {
    #[must_use]
    pub const fn def(self) -> &'static GlyphDef {
        const O: Axial = at(0, 0);
        const E: Axial = at(1, 0);
        const fn row(
            cells: &'static [Axial],
            inputs: &'static [usize],
            outputs: &'static [usize],
            cost: i32,
            reactions: &'static [ReactionId],
        ) -> GlyphDef {
            GlyphDef {
                cells,
                inputs,
                outputs,
                consumes: &[],
                cost,
                reactions,
            }
        }
        const ROWS: [GlyphDef; 10] = [
            row(&[O], &[0], &[0], 20, &[ReactionId::Simplify]),
            row(&[O, E], &[0, 1], &[0, 1], 20, &[ReactionId::Duplicate]),
            row(&[O, E, at(0, 1)], &[1, 2], &[0], 20, &[ReactionId::Growth]),
            row(
                &[O, at(-1, 0), E],
                &[1, 2],
                &[0],
                20,
                &[ReactionId::Compression],
            ),
            GlyphDef {
                consumes: &[1],
                ..row(&[O, E], &[0, 1], &[0], 20, &[ReactionId::Refinement])
            },
            row(
                &[O, E],
                &[0, 1],
                &[0],
                20,
                &[ReactionId::AffectDeath, ReactionId::AffectLife],
            ),
            row(
                &[O, E, at(0, 1), at(1, 1)],
                &[0, 1],
                &[2, 3],
                30,
                &[ReactionId::Realize],
            ),
            row(
                &[O, E, at(0, 1), at(-1, 1), at(-1, 0)],
                &[1, 2, 3, 4],
                &[0],
                40,
                &[ReactionId::Unification],
            ),
            row(&[O], &[0], &[], 10, &[ReactionId::Destroy]),
            row(&[O, E], &[], &[], 10, &[]),
        ];
        const TABLE: &[GlyphDef; 10] = &ROWS;
        &TABLE[self as usize]
    }
}

/// A placed glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glyph {
    pub kind: GlyphKind,
    pub anchor: Axial,
    pub facing: i32,
}

impl Glyph {
    /// `glyphCells`.
    pub fn cells(self) -> impl Iterator<Item = Axial> {
        self.kind
            .def()
            .cells
            .iter()
            .map(move |cell| self.anchor + cell.rotate(self.facing))
    }
}
