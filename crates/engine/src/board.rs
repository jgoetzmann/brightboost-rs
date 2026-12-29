//! The hex board in axial coordinates (`board.ts`).
use alloc::string::String;
use brightboost_shared::js::number::write_int;

/// A cell. The derived order is `compareAxial`: by `q`, then by `r`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Axial {
    pub q: i32,
    pub r: i32,
}

#[must_use]
pub const fn at(q: i32, r: i32) -> Axial {
    Axial { q, r }
}

/// Direction 0 points along +q, and each next one is a 60° turn clockwise.
pub const NEIGHBOURS: [Axial; 6] = [
    at(1, 0),
    at(0, 1),
    at(-1, 1),
    at(-1, 0),
    at(0, -1),
    at(1, -1),
];
/// Directions in a full turn.
pub const DIRECTIONS: i32 = 6;

/// `direction(n)`: any whole number of turns as 0 to 5.
#[must_use]
pub const fn direction(n: i32) -> i32 {
    n.rem_euclid(DIRECTIONS)
}

const fn unit(direction_: i32) -> Axial {
    NEIGHBOURS[direction(direction_) as usize]
}

impl core::ops::Add for Axial {
    type Output = Self;
    fn add(self, other: Self) -> Self {
        at(self.q + other.q, self.r + other.r)
    }
}

impl core::ops::Sub for Axial {
    type Output = Self;
    fn sub(self, other: Self) -> Self {
        at(self.q - other.q, self.r - other.r)
    }
}

impl core::ops::Mul<i32> for Axial {
    type Output = Self;
    fn mul(self, n: i32) -> Self {
        at(self.q * n, self.r * n)
    }
}

impl Axial {
    /// Steps from the origin.
    #[must_use]
    pub const fn distance(self) -> i32 {
        const fn max(a: i32, b: i32) -> i32 {
            if a > b { a } else { b }
        }
        max(max(self.q.abs(), self.r.abs()), (self.q + self.r).abs())
    }

    #[must_use]
    pub fn neighbour(self, direction: i32) -> Self {
        self + unit(direction)
    }

    /// Clockwise about the origin, 60° a step.
    #[must_use]
    pub const fn rotate(self, steps: i32) -> Self {
        let (q, r) = (self.q, self.r);
        match direction(steps) {
            0 => self,
            1 => at(-r, q + r),
            2 => at(-q - r, q),
            3 => at(-q, -r),
            4 => at(r, -q - r),
            _ => at(q + r, -q),
        }
    }

    #[must_use]
    pub const fn reflect(self) -> Self {
        at(self.q, -self.q - self.r)
    }

    /// `key(a)`: `"q,r"`.
    pub fn write_key(self, out: &mut String) {
        write_int(out, i64::from(self.q));
        out.push(',');
        write_int(out, i64::from(self.r));
    }
}

/// An inclusive rectangle of cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub min_q: i32,
    pub max_q: i32,
    pub min_r: i32,
    pub max_r: i32,
}

/// The board of a level that names no bounds.
pub const OPEN_BOUNDS: Bounds = Bounds {
    min_q: -256,
    max_q: 256,
    min_r: -256,
    max_r: 256,
};

impl Bounds {
    /// `within(a, bounds)`.
    #[must_use]
    pub const fn contains(&self, a: Axial) -> bool {
        a.q >= self.min_q && a.q <= self.max_q && a.r >= self.min_r && a.r <= self.max_r
    }
}

/// The part of an arm that never moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArmShape {
    pub anchor: Axial,
    pub grabbers: i32,
    pub reach: i32,
}

impl ArmShape {
    /// The direction of each spoke, in grabber order.
    fn spokes(self, facing: i32) -> impl Iterator<Item = Axial> {
        (0..self.grabbers).map(move |i| unit(facing + i * (DIRECTIONS / self.grabbers)))
    }

    /// Where the grabbers are.
    pub fn tips(self, facing: i32) -> impl Iterator<Item = Axial> {
        self.spokes(facing)
            .map(move |spoke| self.anchor + spoke * self.reach)
    }

    /// `armCells`: the anchor, then each spoke outwards.
    pub fn cells(self, facing: i32) -> impl Iterator<Item = Axial> {
        let spokes = self
            .spokes(facing)
            .flat_map(move |spoke| (1..=self.reach).map(move |n| self.anchor + spoke * n));
        core::iter::once(self.anchor).chain(spokes)
    }
}

/// A turn of an arm in one tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Turn {
    CounterClockwise = -1,
    None = 0,
    Clockwise = 1,
}

/// `resetTurn`: the shorter way back to `initial`; exactly opposite goes clockwise.
#[must_use]
pub const fn reset_turn(current: i32, initial: i32) -> Turn {
    match direction(initial - current) {
        0 => Turn::None,
        1..=3 => Turn::Clockwise,
        _ => Turn::CounterClockwise,
    }
}

/// `sweep`: the cells a 60° turn about `anchor` carries `from` through, both ends included. They follow the hex
/// ring, so a turn crosses exactly `distance` edges. Example: (3,0), (2,1), (1,2), (0,3).
pub fn sweep(from: Axial, anchor: Axial, turn: Turn, mut visit: impl FnMut(Axial)) {
    let offset = from - anchor;
    let radius = offset.distance();
    visit(from);
    if turn == Turn::None || radius == 0 {
        return;
    }
    // The ring is six sides. Side `s` starts at corner `unit(s) * radius` and walks along `unit(s + 2)`.
    let (q, r) = (offset.q, offset.r);
    let (mut side, mut along) = if q > 0 && r >= 0 {
        (0, r)
    } else if r > 0 && q + r > 0 {
        (1, -q)
    } else if r > 0 {
        (2, radius - r)
    } else if q < 0 {
        (3, -r)
    } else if q + r < 0 {
        (4, q)
    } else {
        (5, radius + r)
    };
    let mut cell = from;
    for _ in 0..radius {
        if turn == Turn::Clockwise {
            cell = cell.neighbour(side + 2);
            along += 1;
            if along == radius {
                (side, along) = (side + 1, 0);
            }
        } else {
            if along == 0 {
                (side, along) = (side + DIRECTIONS - 1, radius);
            }
            cell = cell - unit(side + 2);
            along -= 1;
        }
        visit(cell);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    /// The ring as TypeScript builds it: walked from (radius, 0), then searched.
    fn ring(radius: i32) -> Vec<Axial> {
        let mut cell = at(radius, 0);
        let mut ring = Vec::new();
        for side in 0..DIRECTIONS {
            for _ in 0..radius {
                ring.push(cell);
                cell = cell.neighbour(side + 2);
            }
        }
        ring
    }

    #[test]
    fn a_sweep_follows_the_ring_from_every_cell() {
        let anchor = at(3, -2);
        for radius in 1..9 {
            let ring = ring(radius);
            for (start, cell) in ring.iter().enumerate() {
                for turn in [Turn::Clockwise, Turn::CounterClockwise] {
                    let mut seen = Vec::new();
                    sweep(anchor + *cell, anchor, turn, |c| seen.push(c));
                    let expected: Vec<Axial> = (0..=radius)
                        .map(|i| {
                            let at = start as i32 + turn as i32 * i;
                            anchor + ring[at.rem_euclid(ring.len() as i32) as usize]
                        })
                        .collect();
                    assert_eq!(seen, expected, "radius {radius}, cell {cell:?}, {turn:?}");
                }
            }
        }
    }

    #[test]
    fn six_steps_come_home_and_each_step_is_one_direction() {
        for (i, cell) in NEIGHBOURS.iter().enumerate() {
            assert_eq!(cell.rotate(1), NEIGHBOURS[(i + 1) % 6]);
        }
        let cell = at(5, -3);
        assert_eq!((0..6).fold(cell, |c, _| c.rotate(1)), cell);
        for steps in -7..13 {
            let slow = (0..direction(steps)).fold(cell, |c, _| c.rotate(1));
            assert_eq!(cell.rotate(steps), slow);
        }
    }
}
