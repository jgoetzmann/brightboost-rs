//! A grow-only set of cells that remembers the order they came in, as a JavaScript `Set` does, and when an atom
//! last stood on each.
use crate::board::{Axial, at};
use alloc::vec::Vec;

/// Added to each coordinate so it packs into 16 bits. No cell a machine can reach comes near it.
const OFFSET: i32 = 1 << 14;
/// Slots on first use. A classroom machine claims well under half of them.
const FIRST_SLOTS: usize = 256;

fn pack(cell: Axial) -> u32 {
    debug_assert!(cell.q.abs() < OFFSET && cell.r.abs() < OFFSET);
    ((cell.q + OFFSET) as u32) << 16 | (cell.r + OFFSET) as u32
}

fn unpack(key: u32) -> Axial {
    at((key >> 16) as i32 - OFFSET, (key & 0xFFFF) as i32 - OFFSET)
}

#[derive(Clone, Debug, Default)]
pub struct Cells {
    /// Open addressing. A used slot is the packed cell above its index in `order` plus one; an empty one is 0.
    slots: Vec<u64>,
    order: Vec<u32>,
    /// The last tick on which [`Cells::stand`] was called for each cell.
    stood: Vec<u32>,
}

impl Cells {
    #[must_use]
    pub fn len(&self) -> usize {
        self.order.len()
    }

    /// In the order they were first added.
    pub fn iter(&self) -> impl Iterator<Item = Axial> {
        self.order.iter().map(|key| unpack(*key))
    }

    /// The slot holding `key`, or the empty one where it belongs. The table is never full.
    fn slot(&self, key: u32) -> usize {
        let mask = self.slots.len() - 1;
        let mut slot = (key.wrapping_mul(0x9E37_79B1) >> 15) as usize & mask;
        while self.slots[slot] != 0 && (self.slots[slot] >> 32) as u32 != key {
            slot = (slot + 1) & mask;
        }
        slot
    }

    fn grow(&mut self) {
        let size = (self.slots.len() * 2).max(FIRST_SLOTS);
        self.order.reserve_exact(size / 2 - self.order.len());
        self.stood.reserve_exact(size / 2 - self.stood.len());
        self.slots.clear();
        self.slots.resize(size, 0);
        for index in 0..self.order.len() {
            let slot = self.slot(self.order[index]);
            self.slots[slot] = u64::from(self.order[index]) << 32 | (index as u64 + 1);
        }
    }

    fn index_of(&mut self, cell: Axial) -> usize {
        if self.order.len() * 2 >= self.slots.len() {
            self.grow();
        }
        let key = pack(cell);
        let slot = self.slot(key);
        if self.slots[slot] == 0 {
            self.order.push(key);
            self.stood.push(0);
            self.slots[slot] = u64::from(key) << 32 | self.order.len() as u64;
        }
        (self.slots[slot] as u32 - 1) as usize
    }

    /// Adds a cell. True if it was new.
    pub fn insert(&mut self, cell: Axial) -> bool {
        let before = self.order.len();
        self.index_of(cell);
        self.order.len() > before
    }

    #[must_use]
    pub fn contains(&self, cell: Axial) -> bool {
        !self.slots.is_empty() && self.slots[self.slot(pack(cell))] != 0
    }

    /// Adds a cell and puts an atom on it for this tick. False if one already stood there. Ticks start at 1.
    pub fn stand(&mut self, cell: Axial, tick: u32) -> bool {
        let index = self.index_of(cell);
        core::mem::replace(&mut self.stood[index], tick) != tick
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_first_places_through_growth() {
        let cells: Vec<Axial> = (0..2_000).map(|i| at(i % 53 - 26, i / 53 - 700)).collect();
        let mut set = Cells::default();
        assert!(!set.contains(cells[0]));
        for cell in &cells {
            assert!(set.insert(*cell));
            assert!(!set.insert(*cell));
        }
        assert_eq!(set.iter().collect::<Vec<_>>(), cells);
        assert!(cells.iter().all(|c| set.contains(*c)) && !set.contains(at(700, 0)));
    }

    #[test]
    fn one_atom_a_cell_a_tick() {
        let mut set = Cells::default();
        assert!(set.stand(at(0, 0), 1) && !set.stand(at(0, 0), 1) && set.stand(at(0, 0), 2));
    }
}
