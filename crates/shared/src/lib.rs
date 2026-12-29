//! Progression rules and the JavaScript semantics they rest on, ported from `src/shared/progression`.
//!
//! See README.md for this crate's contract. Everything here is pure.
#![no_std]
extern crate alloc;
pub mod js;
pub mod progression;

/// An enum whose variants stand for the strings TypeScript uses in their place.
#[macro_export]
macro_rules! string_enum {
    ($(#[$meta:meta])* $visibility:vis enum $name:ident { $($(#[$variant_meta:meta])* $variant:ident = $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        $visibility enum $name { $($(#[$variant_meta])* $variant),+ }

        impl $name {
            /// Every variant, in the order TypeScript lists them.
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// The string TypeScript uses.
            #[must_use]
            pub const fn name(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }

            /// The variant for this exact string.
            #[must_use]
            pub fn from_name(name: &str) -> Option<Self> {
                match name { $($text => Some(Self::$variant),)+ _ => None }
            }

            /// The variant for a JSON value that is one of these strings.
            #[must_use]
            pub fn from_value(value: Option<&$crate::js::Value>) -> Option<Self> {
                value?.text()?.as_str().and_then(Self::from_name)
            }
        }
    };
}
