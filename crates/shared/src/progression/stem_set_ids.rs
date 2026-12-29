//! The STEM sets' activity ids (`stemSetIds.ts`). These are `Activity.id` values, not module slugs and not game
//! keys, and `Progress` rows store them.
pub const RETIRED_DATA_DASH_SLUG: &str = "g35-data-dash-sort-discover";

/// Module slugs no student should see.
pub const HIDDEN_MODULE_SLUGS: [&str; 3] =
    [RETIRED_DATA_DASH_SLUG, "stem-1-intro", "k2-stem-sequencing"];

/// Set 1, Foundation.
pub const STEM_SET_1_IDS: [&str; 5] = [
    "bounce-buds",
    "gotcha-gears",
    "rhyme-ride",
    "tank-trek",
    "quantum-quest",
];

/// Set 2, Exploration.
pub const STEM_SET_2_IDS: [&str; 5] = [
    "maze-maps",
    "move-measure",
    "sky-shield",
    "fast-lane",
    "qualify-tune-race",
];

/// Set 3, Mastery. Finishing all five unlocks the choice of specialty.
pub const STEM_SET_3_IDS: [&str; 5] = [
    "track-maker",
    "great-work",
    "echo-avenue",
    "waterworks",
    "biome-buddy",
];
