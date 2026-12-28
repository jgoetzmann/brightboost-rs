//! Great Work's tick engine, ported from `shared/greatwork-engine` for measurement. Input is a machine the
//! TypeScript validator already accepted: validation itself is not ported here.
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
pub struct Axial { pub q: i32, pub r: i32 }
const fn ax(q: i32, r: i32) -> Axial { Axial { q, r } }
const DIRS: [Axial; 6] = [ax(1, 0), ax(0, 1), ax(-1, 1), ax(-1, 0), ax(0, -1), ax(1, -1)];
impl Axial {
    fn add(self, o: Self) -> Self { ax(self.q + o.q, self.r + o.r) }
    fn sub(self, o: Self) -> Self { ax(self.q - o.q, self.r - o.r) }
    fn mul(self, n: i32) -> Self { ax(self.q * n, self.r * n) }
    fn radius(self) -> i32 { self.q.abs().max(self.r.abs()).max((self.q + self.r).abs()) }
    fn rotate(self, steps: i32) -> Self { let mut a = self; for _ in 0..steps.rem_euclid(6) { a = ax(-a.r, a.q + a.r); } a }
}

macro_rules! elements { ($($v:ident $s:literal $c:ident),* $(,)?) => {
    #[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)] #[serde(rename_all = "lowercase")] pub enum Element { $($v),* }
    impl Element { pub fn name(self) -> &'static str { match self { $(Self::$v => $s),* } } fn class(self) -> Class { match self { $(Self::$v => Class::$c),* } } }
}}
#[derive(Clone, Copy, PartialEq, Eq)] enum Class { Base, Cardinal, Derived, Ladder, Special }
elements! { Essence "essence" Base, Fire "fire" Cardinal, Water "water" Cardinal, Air "air" Cardinal, Earth "earth" Cardinal, Grass "grass" Derived, Life "life" Derived, Death "death" Derived, Balance "balance" Derived, Omni "omni" Derived, Copper "copper" Ladder, Silver "silver" Ladder, Gold "gold" Ladder, Platinum "platinum" Ladder, Emerald "emerald" Ladder, Diamond "diamond" Ladder, Catalyst "catalyst" Special }
use Element::*;
const LADDER: [Element; 6] = [Copper, Silver, Gold, Platinum, Emerald, Diamond];
fn promote(e: Element) -> Element { let i = LADDER.iter().position(|x| *x == e).expect("a ladder element"); LADDER[(i + 1).min(5)] }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize)] #[serde(rename_all = "snake_case")]
pub enum GlyphKind { Simplify, Duplicate, Growth, Compression, Refinement, Affect, Realize, Unification, Destroy, BondSingle }
#[derive(Clone, Copy)] enum In { El(Element), Card, Rung, Any }
#[derive(Clone, Copy)] enum Out { El(Element), Copy(usize), Promote }
type Reaction = (&'static [In], &'static [Out]);
struct Def { cells: &'static [Axial], inputs: &'static [usize], outputs: &'static [usize], cost: i64, reactions: &'static [Reaction] }
impl GlyphKind {
    fn def(self) -> &'static Def {
        macro_rules! d { ($c:expr, $i:expr, $o:expr, $k:expr, $r:expr) => {{ static D: Def = Def { cells: &$c, inputs: &$i, outputs: &$o, cost: $k, reactions: &$r }; &D }} }
        match self {
            Self::Simplify => d!([ax(0, 0)], [0], [0], 20, [(&[In::Card], &[Out::El(Essence)])]),
            Self::Duplicate => d!([ax(0, 0), ax(1, 0)], [0, 1], [0, 1], 20, [(&[In::El(Essence), In::Card], &[Out::Copy(1), Out::Copy(1)])]),
            Self::Growth => d!([ax(0, 0), ax(1, 0), ax(0, 1)], [1, 2], [0], 20, [(&[In::El(Water), In::El(Earth)], &[Out::El(Grass)])]),
            Self::Compression => d!([ax(0, 0), ax(-1, 0), ax(1, 0)], [1, 2], [0], 20, [(&[In::Rung, In::Rung], &[Out::Promote])]),
            Self::Refinement => d!([ax(0, 0), ax(1, 0)], [0, 1], [0], 20, [(&[In::Rung, In::El(Catalyst)], &[Out::Promote])]),
            Self::Affect => d!([ax(0, 0), ax(1, 0)], [0, 1], [0], 20, [(&[In::El(Grass), In::El(Fire)], &[Out::El(Death)]), (&[In::El(Grass), In::El(Air)], &[Out::El(Life)])]),
            Self::Realize => d!([ax(0, 0), ax(1, 0), ax(0, 1), ax(1, 1)], [0, 1], [2, 3], 30, [(&[In::El(Death), In::El(Life)], &[Out::El(Balance), Out::El(Balance)])]),
            Self::Unification => d!([ax(0, 0), ax(1, 0), ax(0, 1), ax(-1, 1), ax(-1, 0)], [1, 2, 3, 4], [0], 40, [(&[In::El(Fire), In::El(Water), In::El(Air), In::El(Earth)], &[Out::El(Omni)])]),
            Self::Destroy => d!([ax(0, 0)], [0], [], 10, [(&[In::Any], &[])]),
            Self::BondSingle => d!([ax(0, 0), ax(1, 0)], [0, 1], [], 10, []),
        }
    }
}
/// Stable multiset assignment: the first permutation, in input order, that satisfies every predicate.
fn assign(preds: &[In], got: &[Element], used: u8, i: usize, n: Option<Element>, bound: &mut [Element; 4]) -> bool {
    let Some(p) = preds.get(i) else { return true };
    for (j, &v) in got.iter().enumerate() {
        if used & (1 << j) != 0 { continue; }
        let ok = match p { In::Any => true, In::El(e) => *e == v, In::Card => v.class() == Class::Cardinal, In::Rung => v.class() == Class::Ladder && n.is_none_or(|n| n == v) };
        if !ok { continue; }
        bound[i] = v;
        if assign(preds, got, used | (1 << j), i + 1, if matches!(p, In::Rung) { Some(v) } else { n }, bound) { return true; }
    }
    false
}
fn react(r: &Reaction, got: &[Element], out: &mut Vec<Element>) -> bool {
    let mut bound = [Essence; 4];
    if r.0.len() != got.len() || !assign(r.0, got, 0, 0, None, &mut bound) { return false; }
    out.clear();
    out.extend(r.1.iter().map(|o| match o { Out::El(e) => *e, Out::Copy(i) => bound[*i], Out::Promote => promote(bound[r.0.iter().position(|p| matches!(p, In::Rung)).unwrap()]) }));
    true
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize)] #[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Chip { Grab, Drop, RotateCw, RotateCcw, Wait, Reset, Repeat }
#[derive(Clone, Copy, Debug, Deserialize)] pub struct Glyph { pub kind: GlyphKind, pub anchor: Axial, pub facing: i32 }
#[derive(Clone, Debug, Deserialize)] #[serde(tag = "kind", rename_all = "lowercase")]
pub enum Part { Arm { id: i64, anchor: Axial, grabbers: i32, reach: i32, facing: i32 }, Glyph { id: i64, glyph: Glyph }, Dispenser { id: i64, at: Axial, element: Element }, Acceptor { id: i64, at: Axial } }
#[derive(Clone, Debug, Deserialize)] #[serde(rename_all = "camelCase")] pub struct Tape { pub arm_id: i64, pub chips: Vec<Chip> }
#[derive(Clone, Debug, Deserialize)] pub struct Program { pub parts: Vec<Part>, pub tapes: Vec<Tape> }
#[derive(Clone, Copy, Debug, Serialize, Deserialize)] #[serde(rename_all = "camelCase")] pub struct Bounds { min_q: i32, max_q: i32, min_r: i32, max_r: i32 }
#[derive(Clone, Copy, PartialEq, Debug, Deserialize)] #[serde(rename_all = "lowercase")] pub enum Mode { Target, Open }
#[derive(Clone, Debug, Deserialize)] #[serde(rename_all = "camelCase")]
pub struct Level { pub mode: Mode, pub target_product: Option<Molecule>, pub target_count: Option<i64>, pub fixed_parts: Vec<Part>, pub max_ticks: i64, pub bounds: Option<Bounds>, #[serde(default)] pub walls: Vec<Axial> }
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)] pub struct MolAtom { element: Element, at: Axial }
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)] pub struct Bond { a: i64, b: i64, order: i64 }
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)] pub struct Molecule { atoms: Vec<MolAtom>, bonds: Vec<Bond> }
impl Molecule {
    fn normalized(&self, steps: i32) -> Self {
        let mut p: Vec<(Axial, Element, usize)> = self.atoms.iter().enumerate().map(|(i, a)| (a.at.rotate(steps), a.element, i)).collect();
        p.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name().cmp(b.1.name())));
        let mut order = vec![0i64; p.len()]; for (i, a) in p.iter().enumerate() { order[a.2] = i as i64; }
        let mut bonds: Vec<Bond> = self.bonds.iter().map(|b| { let (a, c) = (order[b.a as usize], order[b.b as usize]); Bond { a: a.min(c), b: a.max(c), order: b.order } }).collect(); bonds.sort();
        let o = p[0].0; Self { atoms: p.into_iter().map(|(at, element, _)| MolAtom { element, at: at.sub(o) }).collect(), bonds }
    }
    fn json(&self) -> String {
        let mut s = String::with_capacity(16 + self.atoms.len() * 48); s.push_str("{\"atoms\":[");
        for (i, a) in self.atoms.iter().enumerate() { let _ = write!(s, "{}{{\"element\":\"{}\",\"at\":{{\"q\":{},\"r\":{}}}}}", if i > 0 { "," } else { "" }, a.element.name(), a.at.q, a.at.r); }
        s.push_str("],\"bonds\":[");
        for (i, b) in self.bonds.iter().enumerate() { let _ = write!(s, "{}{{\"a\":{},\"b\":{},\"order\":{}}}", if i > 0 { "," } else { "" }, b.a, b.b, b.order); }
        s.push_str("]}"); s
    }
    /// The least JSON text over the six rotations; reflections are excluded, or chirality would vanish.
    fn canonical(&self) -> (String, Self) { (0..6).map(|n| { let m = self.normalized(n); (m.json(), m) }).min_by(|a, b| a.0.cmp(&b.0)).unwrap() }
    fn reflected(&self) -> Self { Self { atoms: self.atoms.iter().map(|a| MolAtom { element: a.element, at: ax(a.at.q, -a.at.q - a.at.r) }).collect(), bonds: self.bonds.clone() } }
}

/// Grow-only cell set. Membership and size are all the engine asks of it, so its order never escapes.
struct Cells { slots: Vec<u32>, len: usize }
impl Cells {
    fn new() -> Self { Self { slots: vec![u32::MAX; 256], len: 0 } }
    fn pack(a: Axial) -> u32 { (((a.q + 16384) as u32) << 16) | ((a.r + 16384) as u32) }
    fn slot(&self, k: u32) -> usize { let m = self.slots.len() - 1; let mut i = (k.wrapping_mul(0x9E37_79B1) >> 12) as usize & m; while self.slots[i] != u32::MAX && self.slots[i] != k { i = (i + 1) & m; } i }
    fn add(&mut self, a: Axial) {
        let k = Self::pack(a); let i = self.slot(k); if self.slots[i] == k { return; } self.slots[i] = k; self.len += 1;
        if self.len * 2 > self.slots.len() { let old = std::mem::take(&mut self.slots); self.slots = vec![u32::MAX; old.len() * 2]; for k in old { if k != u32::MAX { let i = self.slot(k); self.slots[i] = k; } } }
    }
    fn sorted_keys(&self) -> Vec<String> { let mut v: Vec<String> = self.slots.iter().filter(|k| **k != u32::MAX).map(|k| format!("{},{}", (k >> 16) as i32 - 16384, (k & 0xFFFF) as i32 - 16384)).collect(); v.sort(); v }
}
/// The cells a 60° turn crosses, walking the hex ring; `turn` is 1 or -1.
fn sweep(from: Axial, anchor: Axial, turn: i32, mut visit: impl FnMut(Axial)) {
    let v = from.sub(anchor); let radius = v.radius(); if radius == 0 { return visit(from); }
    let (mut side, mut i) = (0..6usize).find_map(|s| { let d = v.sub(DIRS[s].mul(radius)); let e = DIRS[(s + 2) % 6]; (0..radius).find(|i| e.mul(*i) == d).map(|i| (s, i)) }).expect("a cell on its own ring");
    let mut p = from; visit(p);
    for _ in 0..radius {
        if turn > 0 { p = p.add(DIRS[(side + 2) % 6]); i += 1; if i == radius { side = (side + 1) % 6; i = 0; } }
        else { if i == 0 { side = (side + 5) % 6; i = radius; } p = p.sub(DIRS[(side + 2) % 6]); i -= 1; }
        visit(p);
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize)] pub struct Atom { id: i64, element: Element, at: Axial }
struct Arm { id: i64, anchor: Axial, grabbers: i32, reach: i32, home: i32, facing: i32, held: Vec<i64>, chips: Vec<Chip>, pointer: usize, swept: u32 }
impl Arm {
    fn spoke(&self, facing: i32, i: i32) -> Axial { DIRS[(facing + i * (6 / self.grabbers)).rem_euclid(6) as usize] }
    fn cells(&self, facing: i32, mut f: impl FnMut(Axial)) { f(self.anchor); for i in 0..self.grabbers { let d = self.spoke(facing, i); for r in 1..=self.reach { f(self.anchor.add(d.mul(r))); } } }
}
struct Station { kind: GlyphKind, cells: [Axial; 5] }
struct Source { at: Axial, element: Element, ready: i64 }
#[derive(Clone, Debug, Serialize)] #[serde(rename_all = "camelCase")] pub struct Produced { canonical: String, molecule: Molecule, count: i64, first_tick: i64 }
#[derive(Clone, Copy, Debug, Serialize)] #[serde(tag = "kind", rename_all = "snake_case")] pub enum RunError { Collision { at: Axial, tick: i64 }, Stall { tick: i64 }, TickLimit { tick: i64 } }
#[derive(Debug, Serialize)] pub struct RunResult { pub solved: bool, pub cycles: i64, pub cost: i64, pub area: usize, pub instructions: usize, pub produced: Vec<Produced>, #[serde(skip_serializing_if = "std::ops::Not::not")] pub mirrored: bool, #[serde(skip_serializing_if = "Option::is_none")] pub error: Option<RunError> }

pub struct Sim {
    parts: Vec<Part>, bounds: Bounds, walls: Vec<Axial>, max_ticks: i64, goal: Option<(String, i64)>, goal_molecule: Option<Molecule>, cost: i64, instructions: usize,
    atoms: Vec<Atom>, bonds: Vec<Bond>, arms: Vec<Arm>, stations: Vec<Station>, sources: Vec<Source>, sinks: Vec<Axial>, area: Cells,
    produced: Vec<Produced>, goal_count: i64, shapes: Vec<(Molecule, usize)>, delivered: Vec<usize>, next: i64, pub tick: i64, pub error: Option<RunError>,
    moves: Vec<(i64, Axial)>, carried: Vec<i64>, touched: Vec<i64>, outs: Vec<Element>, scratch: Vec<Axial>,
}
fn connected(root: i64, atoms: &[Atom], bonds: &[Bond], out: &mut Vec<i64>) {
    let start = out.len(); out.push(root); let mut i = start;
    while i < out.len() { let n = out[i]; for b in bonds { let o = if b.a == n { b.b } else if b.b == n { b.a } else { continue }; if !out[start..].contains(&o) && atoms.iter().any(|a| a.id == o) { out.push(o); } } i += 1; }
}
impl Sim {
    pub fn new(level: &Level, program: &Program) -> Self {
        let parts: Vec<Part> = level.fixed_parts.iter().chain(&program.parts).cloned().collect();
        let mut s = Self { bounds: level.bounds.unwrap_or(Bounds { min_q: -256, max_q: 256, min_r: -256, max_r: 256 }), walls: level.walls.clone(), max_ticks: level.max_ticks,
            goal: if level.mode == Mode::Target { level.target_product.as_ref().map(|m| (m.canonical().0, level.target_count.unwrap_or(1))) } else { None }, goal_molecule: level.target_product.clone(),
            cost: 0, instructions: program.tapes.iter().map(|t| t.chips.len()).sum(), atoms: vec![], bonds: vec![], arms: vec![], stations: vec![], sources: vec![], sinks: vec![], area: Cells::new(), produced: vec![], goal_count: 0, shapes: vec![], delivered: vec![], next: 1, tick: 0, error: None,
            moves: vec![], carried: vec![], touched: vec![], outs: vec![], scratch: vec![], parts: vec![] };
        for p in &parts { match p {
            Part::Arm { id, anchor, grabbers, reach, facing } => {
                let a = Arm { id: *id, anchor: *anchor, grabbers: *grabbers, reach: *reach, home: *facing, facing: *facing, held: vec![], chips: program.tapes.iter().find(|t| t.arm_id == *id).map(|t| t.chips.clone()).unwrap_or_default(), pointer: 0, swept: 0 };
                a.cells(*facing, |c| s.area.add(c)); s.cost += match grabbers { 1 => 20, 6 => 40, _ => 30 } + 10 * (*reach as i64 - 1); s.arms.push(a);
            }
            Part::Glyph { glyph, .. } => { let d = glyph.kind.def(); let mut cells = [ax(0, 0); 5]; for (i, c) in d.cells.iter().enumerate() { cells[i] = glyph.anchor.add(c.rotate(glyph.facing)); s.area.add(cells[i]); } s.cost += d.cost; s.stations.push(Station { kind: glyph.kind, cells }); }
            Part::Dispenser { at, element, .. } => { s.area.add(*at); s.sources.push(Source { at: *at, element: *element, ready: 1 }); }
            Part::Acceptor { at, .. } => { s.area.add(*at); s.sinks.push(*at); }
        } }
        s.parts = parts; s
    }
    fn at(&self, at: Axial) -> Option<Atom> { self.atoms.iter().find(|a| a.at == at).copied() }
    pub fn solved(&self) -> bool { self.goal.as_ref().is_some_and(|g| self.goal_count >= g.1) }
    fn release(&mut self) { let atoms = &self.atoms; for a in &mut self.arms { a.held.retain(|h| atoms.iter().any(|x| x.id == *h)); } }
    pub fn step(&mut self) {
        self.tick += 1; let tick = self.tick; let mut changed = false; self.delivered.clear(); self.touched.clear();
        // 1 input: occupancy is judged before any source fires, so two sources never see each other.
        let before = self.atoms.len();
        for s in &mut self.sources { if tick >= s.ready && !self.atoms[..before].iter().any(|a| a.at == s.at) { self.atoms.push(Atom { id: self.next, element: s.element, at: s.at }); self.next += 1; s.ready = tick + 2; changed = true; } }
        // 2 instruction: every arm reads the same snapshot; moves are proposed, then applied together.
        self.moves.clear(); let mut hit: Option<Axial> = None; let mut worst = |at: Axial| hit = Some(hit.map_or(at, |h: Axial| h.min(at)));
        for arm in &mut self.arms {
            let mut turn = 0;
            match arm.chips.get(arm.pointer) {
                Some(Chip::Grab) => for i in 0..arm.grabbers { let tip = arm.anchor.add(arm.spoke(arm.facing, i).mul(arm.reach)); if let Some(a) = self.atoms.iter().find(|a| a.at == tip) && !arm.held.contains(&a.id) { arm.held.push(a.id); changed = true; } },
                Some(Chip::Drop) => { changed |= !arm.held.is_empty(); arm.held.clear(); }
                Some(Chip::RotateCw) => turn = 1, Some(Chip::RotateCcw) => turn = -1,
                Some(Chip::Reset) => turn = match (arm.home - arm.facing).rem_euclid(6) { 0 => 0, 1..=3 => 1, _ => -1 },
                _ => {}
            }
            if turn != 0 {
                changed = true; let bit = 1u32 << (arm.facing * 2 + i32::from(turn > 0));
                if arm.swept & bit == 0 { arm.swept |= bit; self.scratch.clear(); let v = &mut self.scratch; arm.cells(arm.facing, |c| v.push(c)); for c in self.scratch.iter() { sweep(*c, arm.anchor, turn, |x| self.area.add(x)); } }
                arm.facing = (arm.facing + turn).rem_euclid(6);
            }
            if arm.held.is_empty() { continue; }
            self.carried.clear();
            for h in &arm.held { if !self.carried.contains(h) { let n = self.carried.len(); connected(*h, &self.atoms, &self.bonds, &mut self.carried); let (seen, new) = self.carried.split_at(n); if new.iter().any(|x| seen.contains(x)) { let new: Vec<i64> = new.iter().filter(|x| !seen.contains(x)).copied().collect(); self.carried.truncate(n); self.carried.extend(new); } } }
            for id in &self.carried {
                let old = self.atoms.iter().find(|a| a.id == *id).unwrap().at;
                let to = arm.anchor.add(old.sub(arm.anchor).rotate(turn)); self.moves.push((*id, to));
                if turn != 0 { sweep(old, arm.anchor, turn, |x| self.area.add(x)); }
            }
        }
        // An atom two arms pull apart follows the lowest-numbered arm, and every proposed cell is a collision.
        for i in 0..self.moves.len() {
            let (id, to) = self.moves[i]; if self.moves[..i].iter().any(|m| m.0 == id) { continue; }
            let mut first = to;
            if self.moves[i + 1..].iter().any(|m| m.0 == id) {
                let mut rank = i64::MAX; let mut split = false;
                for (owner, cell) in self.owners(id) { if owner < rank { rank = owner; first = cell; } }
                for m in self.moves.iter().filter(|m| m.0 == id) { split |= m.1 != first; }
                if split { for m in self.moves.iter().filter(|m| m.0 == id) { worst(m.1); } }
            }
            self.atoms.iter_mut().find(|a| a.id == id).unwrap().at = first;
        }
        for a in &self.atoms { self.area.add(a.at); }
        // 3 collision
        let b = self.bounds;
        for (i, a) in self.atoms.iter().enumerate() {
            if a.at.q < b.min_q || a.at.q > b.max_q || a.at.r < b.min_r || a.at.r > b.max_r || self.walls.contains(&a.at) || self.atoms[..i].iter().any(|o| o.at == a.at) { worst(a.at); }
        }
        if let Some(at) = hit { self.error = Some(RunError::Collision { at, tick }); return; }
        // 4 reaction
        for g in 0..self.stations.len() {
            let (kind, cells) = (self.stations[g].kind, self.stations[g].cells); let d = kind.def();
            let mut got = [Atom { id: 0, element: Essence, at: ax(0, 0) }; 4]; let n = d.inputs.len();
            if !d.inputs.iter().enumerate().all(|(i, c)| self.at(cells[*c]).map(|a| got[i] = a).is_some()) { continue; }
            let got = &got[..n];
            if kind == GlyphKind::BondSingle {
                let (a, b) = (got[0].id.min(got[1].id), got[0].id.max(got[1].id));
                if !self.bonds.iter().any(|x| x.a == a && x.b == b) { self.bonds.push(Bond { a, b, order: 1 }); changed = true; }
                continue;
            }
            if got.iter().any(|a| self.touched.contains(&a.id)) { continue; }
            if d.outputs.iter().any(|c| self.at(cells[*c]).is_some_and(|a| !got.iter().any(|x| x.id == a.id))) { continue; }
            let mut kinds = [Essence; 4]; for (i, a) in got.iter().enumerate() { kinds[i] = a.element; }
            let mut outs = std::mem::take(&mut self.outs);
            if d.reactions.iter().any(|r| react(r, &kinds[..n], &mut outs)) {
                self.atoms.retain(|a| !got.iter().any(|x| x.id == a.id)); self.touched.extend(got.iter().map(|a| a.id));
                let mut kept = [0i64; 4];
                for (i, e) in outs.iter().enumerate() {
                    let at = cells[d.outputs[i]]; let id = got.iter().find(|a| a.at == at).map_or_else(|| { self.next += 1; self.next - 1 }, |a| a.id);
                    kept[i] = id; self.atoms.push(Atom { id, element: *e, at }); self.touched.push(id); self.area.add(at);
                }
                self.bonds.retain(|b| [b.a, b.b].iter().all(|x| !got.iter().any(|a| a.id == *x) || kept.contains(x)));
                changed = true; self.release();
            }
            self.outs = outs;
        }
        self.bonds.sort();
        // 5 output
        for k in 0..self.sinks.len() {
            let Some(root) = self.at(self.sinks[k]) else { continue };
            let mut ids = vec![]; connected(root.id, &self.atoms, &self.bonds, &mut ids); ids.sort();
            let ix = |id: i64| ids.binary_search(&id).ok().map(|i| i as i64);
            let raw = Molecule { atoms: ids.iter().map(|i| { let a = self.atoms.iter().find(|a| a.id == *i).unwrap(); MolAtom { element: a.element, at: a.at.sub(root.at) } }).collect(), bonds: self.bonds.iter().filter_map(|b| Some(Bond { a: ix(b.a)?, b: ix(b.b)?, order: b.order })).collect() };
            // A shape already delivered this way round needs no second canonicalization.
            let slot = self.shapes.iter().find(|s| s.0 == raw).map(|s| s.1).unwrap_or_else(|| {
                let (canonical, molecule) = raw.canonical();
                let i = self.produced.iter().position(|p| p.canonical == canonical).unwrap_or_else(|| { self.produced.push(Produced { canonical, molecule, count: 0, first_tick: tick }); self.produced.len() - 1 });
                self.shapes.push((raw, i)); i
            });
            self.produced[slot].count += 1; self.delivered.push(slot);
            if self.goal.as_ref().is_some_and(|g| g.0 == self.produced[slot].canonical) { self.goal_count = self.produced[slot].count; }
            self.atoms.retain(|a| ids.binary_search(&a.id).is_err()); self.bonds.retain(|b| ids.binary_search(&b.a).is_err() && ids.binary_search(&b.b).is_err());
            self.release(); changed = true;
        }
        // 6 tape
        for a in &mut self.arms { let next = match a.chips.get(a.pointer) { Some(Chip::Repeat) => 0, Some(Chip::Reset) if a.facing != a.home => a.pointer, Some(_) => a.pointer + 1, None => a.pointer }; changed |= next != a.pointer; a.pointer = next; }
        // 7 win: solving on the last allowed tick beats the limit.
        if self.solved() { return; }
        if tick >= self.max_ticks { self.error = Some(RunError::TickLimit { tick }); return; }
        if !changed && self.arms.iter().all(|a| a.pointer >= a.chips.len()) && !self.sources.iter().any(|s| self.at(s.at).is_none()) { self.error = Some(RunError::Stall { tick }); }
    }
    /// Who proposed what for one atom, recovered from the part order the moves were pushed in.
    fn owners(&self, id: i64) -> Vec<(i64, Axial)> {
        let mut cells = self.moves.iter().filter(|m| m.0 == id).map(|m| m.1);
        self.arms.iter().filter(|a| a.held.iter().any(|h| { let mut v = vec![]; connected(*h, &self.atoms, &self.bonds, &mut v); v.contains(&id) })).filter_map(|a| cells.next().map(|c| (a.id, c))).collect()
    }
    pub fn result(&self) -> RunResult {
        let solved = self.solved();
        let mirrored = !solved && self.goal_molecule.as_ref().is_some_and(|t| { let c = t.canonical().0; self.produced.iter().any(|p| p.canonical != c && p.molecule.reflected().canonical().0 == c) });
        RunResult { solved, cycles: self.tick, cost: self.cost, area: self.area.len, instructions: self.instructions, produced: self.produced.clone(), mirrored, error: self.error }
    }
    /// One element of the TypeScript engine's `traceBytes`, byte for byte.
    pub fn trace_json(&self, out: &mut String) {
        let mut cells: std::collections::BTreeMap<Axial, (Option<i64>, Option<i64>, Option<i64>)> = Default::default();
        for p in &self.parts { match p {
            Part::Arm { id, anchor, .. } => cells.entry(*anchor).or_default().2 = Some(*id),
            Part::Glyph { id, glyph } => for c in glyph.kind.def().cells { cells.entry(glyph.anchor.add(c.rotate(glyph.facing))).or_default().1 = Some(*id); },
            Part::Dispenser { id, at, .. } | Part::Acceptor { id, at } => cells.entry(*at).or_default().2 = Some(*id),
        } }
        let mut sorted = self.atoms.clone(); sorted.sort_by_key(|a| a.id); for a in &sorted { cells.entry(a.at).or_default().0 = Some(a.id); }
        let n = |v: Option<i64>| v.map_or("null".to_owned(), |v| v.to_string());
        let cells: Vec<String> = cells.iter().map(|(a, c)| format!("[\"{0},{1}\",{{\"at\":{{\"q\":{0},\"r\":{1}}},\"atomId\":{2},\"glyphId\":{3},\"staticId\":{4}}}]", a.q, a.r, n(c.0), n(c.1), n(c.2))).collect();
        let arms: Vec<String> = self.arms.iter().map(|a| format!("{{\"id\":{},\"anchor\":{},\"grabbers\":{},\"reach\":{},\"facing\":{},\"trackIndex\":0,\"held\":{}}}", a.id, js(&a.anchor), a.grabbers, a.reach, a.facing, js(&a.held))).collect();
        let del: Vec<String> = self.delivered.iter().map(|i| self.produced[*i].molecule.json()).collect();
        let _ = write!(out, "{{\"tick\":{},\"board\":{{\"cells\":[{}],\"bounds\":{}}},\"arms\":[{}],\"atoms\":{},\"bonds\":{},\"deliveredThisTick\":[{}],\"areaClaimed\":{}{}}}", self.tick, cells.join(","), js(&self.bounds), arms.join(","), js(&self.atoms), js(&self.bonds), del.join(","), js(&self.area.sorted_keys()), self.error.map_or(String::new(), |e| format!(",\"error\":{}", js(&e))));
    }
}
fn js<T: Serialize>(v: &T) -> String { serde_json::to_string(v).unwrap() }
pub fn run(level: &Level, program: &Program) -> RunResult { let mut s = Sim::new(level, program); while s.error.is_none() && !s.solved() { s.step(); } s.result() }
pub fn trace(level: &Level, program: &Program) -> (String, RunResult) {
    let mut s = Sim::new(level, program); let mut out = String::from("[");
    while s.error.is_none() && !s.solved() { s.step(); if out.len() > 1 { out.push(','); } s.trace_json(&mut out); }
    out.push(']'); (out, s.result())
}
#[derive(Deserialize)] pub struct Case { pub level: Level, pub program: Program }

/// A bare C ABI is enough to time the module; the port itself would use wasm-bindgen.
#[cfg(target_arch = "wasm32")]
mod web {
    #[unsafe(no_mangle)] pub extern "C" fn alloc(n: usize) -> *mut u8 { Box::leak(vec![0u8; n].into_boxed_slice()).as_mut_ptr() }
    #[unsafe(no_mangle)] pub extern "C" fn load(p: *const u8, n: usize) -> *mut super::Case { let b = unsafe { std::slice::from_raw_parts(p, n) }; Box::into_raw(Box::new(serde_json::from_slice(b).unwrap())) }
    #[unsafe(no_mangle)] pub extern "C" fn run(c: *const super::Case) -> i32 { let c = unsafe { &*c }; super::run(&c.level, &c.program).cycles as i32 }
    #[unsafe(no_mangle)] pub extern "C" fn run_json(p: *const u8, n: usize) -> i32 { let b = unsafe { std::slice::from_raw_parts(p, n) }; let c: super::Case = serde_json::from_slice(b).unwrap(); serde_json::to_string(&super::run(&c.level, &c.program)).unwrap().len() as i32 }
}
