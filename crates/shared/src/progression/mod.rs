//! One module for each file of `src/shared/progression`.
pub mod advanced;
pub mod lagoon;
pub mod reedlight;
pub mod stem_set_ids;
pub mod workshop;

crate::string_enum! {
    /// A classroom grade band.
    pub enum Band { K2 = "k2", G35 = "g3_5" }
}
