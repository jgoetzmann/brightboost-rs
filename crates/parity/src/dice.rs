//! What decides by chance, from a seed.

const PERCENT: u64 = 100;

/// SplitMix64: small, and the same on every machine and in every version.
pub(crate) struct Dice(pub u64);

impl Dice {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// From `low` to `high`, both included.
    pub fn between(&mut self, low: u64, high: u64) -> u64 {
        low + self.next() % (high.saturating_sub(low) + 1)
    }

    /// A place in something that long.
    pub fn below(&mut self, length: usize) -> usize {
        let last = u64::try_from(length).unwrap_or(1).saturating_sub(1);
        usize::try_from(self.between(0, last)).unwrap_or(0)
    }

    pub fn one<'a, T>(&mut self, all: &'a [T]) -> Option<&'a T> {
        let last = u64::try_from(all.len()).ok()?.checked_sub(1)?;
        all.get(usize::try_from(self.between(0, last)).ok()?)
    }

    /// True `n` times of a hundred.
    pub fn percent(&mut self, n: Option<u64>, otherwise: bool) -> bool {
        n.map_or(otherwise, |n| self.between(1, PERCENT) <= n)
    }
}
