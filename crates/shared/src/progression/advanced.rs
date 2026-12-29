//! Curriculum identities for the advanced technology release (`advanced.ts`).
pub const BIOTRAIL_SLUG: &str = "advanced-biotech-biotrail";
pub const BIOTRAIL_ACTIVITY_ID: &str = "biotrail";
pub const BIOTRAIL_LESSON_ID: &str = "biotrail-field-lab";
pub const SPARBOTS_SLUG: &str = "advanced-ai-sparbots";
pub const SPARBOTS_ACTIVITY_ID: &str = "sparbots";
pub const SPARBOTS_LESSON_ID: &str = "sparbots-training-tower";
pub const QUBIT_COVE_SLUG: &str = "advanced-quantum-qubit-cove";
pub const QUBIT_COVE_LESSON_ID: &str = "qubit-cove-expedition";
pub const QUBIT_COVE_ACTIVITY_ID: &str = "qubit_cove";
pub const REEDLIGHT_SLUG: &str = "advanced-biotech-reedlight";
pub const REEDLIGHT_LESSON_ID: &str = "reedlight-siltglass-dock";
pub const REEDLIGHT_ACTIVITY_ID: &str = "reedlight-expedition";
pub const REEDLIGHT_GAME_KEY: &str = "reedlight_expedition";
pub const LANTERN_SLUG: &str = "advanced-ai-lantern-grove";
pub const LANTERN_LESSON_ID: &str = "lantern-grove-trail";
pub const LANTERN_ACTIVITY_ID: &str = "lantern-grove";
pub const LANTERN_GAME_KEY: &str = "lantern_grove";
pub const LAGOON_SLUG: &str = "advanced-quantum-lupas-lagoon";
pub const LAGOON_LESSON_ID: &str = "lupas-lagoon-stone-path";
pub const LAGOON_ACTIVITY_ID: &str = "lupas-lagoon";
pub const LAGOON_GAME_KEY: &str = "lupas_lagoon";

/// One specialty-gated activity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdvancedActivity {
    pub slug: &'static str,
    pub lesson_id: &'static str,
    pub activity_id: &'static str,
    pub specialty: &'static str,
    /// The activity that must be finished first. Absent, not null, on a first activity.
    pub prerequisite: Option<&'static str>,
    pub game_key: Option<&'static str>,
}

pub const ADVANCED_ACTIVITIES: [AdvancedActivity; 6] = [
    AdvancedActivity {
        slug: BIOTRAIL_SLUG,
        lesson_id: BIOTRAIL_LESSON_ID,
        activity_id: BIOTRAIL_ACTIVITY_ID,
        specialty: "BIOTECH",
        prerequisite: None,
        game_key: None,
    },
    AdvancedActivity {
        slug: SPARBOTS_SLUG,
        lesson_id: SPARBOTS_LESSON_ID,
        activity_id: SPARBOTS_ACTIVITY_ID,
        specialty: "AI",
        prerequisite: None,
        game_key: None,
    },
    AdvancedActivity {
        slug: QUBIT_COVE_SLUG,
        lesson_id: QUBIT_COVE_LESSON_ID,
        activity_id: QUBIT_COVE_ACTIVITY_ID,
        specialty: "QUANTUM",
        prerequisite: None,
        game_key: None,
    },
    AdvancedActivity {
        slug: REEDLIGHT_SLUG,
        lesson_id: REEDLIGHT_LESSON_ID,
        activity_id: REEDLIGHT_ACTIVITY_ID,
        specialty: "BIOTECH",
        prerequisite: Some(BIOTRAIL_ACTIVITY_ID),
        game_key: Some(REEDLIGHT_GAME_KEY),
    },
    AdvancedActivity {
        slug: LANTERN_SLUG,
        lesson_id: LANTERN_LESSON_ID,
        activity_id: LANTERN_ACTIVITY_ID,
        specialty: "AI",
        prerequisite: Some(SPARBOTS_ACTIVITY_ID),
        game_key: Some(LANTERN_GAME_KEY),
    },
    AdvancedActivity {
        slug: LAGOON_SLUG,
        lesson_id: LAGOON_LESSON_ID,
        activity_id: LAGOON_ACTIVITY_ID,
        specialty: "QUANTUM",
        prerequisite: Some(QUBIT_COVE_ACTIVITY_ID),
        game_key: Some(LAGOON_GAME_KEY),
    },
];

/// `ADVANCED_SPECIALTIES[slug]`: the specialty a module needs, if it needs one.
///
/// TypeScript's table is a plain object, so `constructor` and its like answer with a function there. No module
/// has such a slug, and this answers `None`.
#[must_use]
pub fn advanced_specialty(slug: &str) -> Option<&'static str> {
    ADVANCED_ACTIVITIES
        .iter()
        .find(|a| a.slug == slug)
        .map(|a| a.specialty)
}
