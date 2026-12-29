//! `backend/src/data/ctfChallenges.ts`. The challenges are
//! `data/ctf-challenges.json`. A flag or a hint never leaves the server except
//! as the hint a learner asked for.

use std::sync::LazyLock;

use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct Challenge {
    pub slug: String,
    pub category: String,
    pub difficulty: String,
    pub flag: String,
    pub hints: [String; 3],
    pub xpReward: i32,
}

#[expect(
    clippy::expect_used,
    reason = "the file is compiled in and a test reads it"
)]
pub static CHALLENGES: LazyLock<Vec<Challenge>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../data/ctf-challenges.json")).expect("a list")
});

pub fn challenge(slug: &str) -> Option<&'static Challenge> {
    CHALLENGES.iter().find(|challenge| challenge.slug == slug)
}

#[cfg(test)]
mod tests {
    use super::CHALLENGES;

    #[test]
    fn every_challenge_was_exported() {
        const NODE_HAS: usize = 25;
        assert_eq!(CHALLENGES.len(), NODE_HAS);
        assert!(CHALLENGES.iter().all(|c| !c.flag.is_empty()));
    }
}
