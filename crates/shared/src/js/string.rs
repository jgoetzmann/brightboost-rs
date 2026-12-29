//! A JavaScript string: UTF-8, except that a surrogate without its partner keeps its own three bytes (WTF-8).
//! `JSON.parse` accepts such a string, so refusing it would change an answer.

use alloc::{string::String, vec::Vec};
/// The bytes of a JavaScript string.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct JsString(Vec<u8>);

/// The first byte of a UTF-8 sequence that takes two UTF-16 units.
const FIRST_FOUR_BYTE_LEAD: u8 = 0xF0;

impl JsString {
    /// The text, unless it holds a lone surrogate.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        core::str::from_utf8(&self.0).ok()
    }

    /// `.length`: UTF-16 code units, not characters and not bytes.
    #[must_use]
    pub fn utf16_len(&self) -> usize {
        self.0
            .iter()
            .map(|b| match b {
                0x80..=0xBF => 0,
                FIRST_FOUR_BYTE_LEAD.. => 2,
                _ => 1,
            })
            .sum()
    }

    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub(super) fn push_bytes(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }

    pub(super) fn push_char(&mut self, c: char) {
        self.0
            .extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
    }

    /// `unit` is a surrogate whose partner did not come with it.
    pub(super) fn push_lone_surrogate(&mut self, unit: u16) {
        self.0.extend_from_slice(&[
            0xE0 | (unit >> 12) as u8,
            0x80 | (unit >> 6 & 0x3F) as u8,
            0x80 | (unit & 0x3F) as u8,
        ]);
    }
}

impl From<&str> for JsString {
    fn from(text: &str) -> Self {
        Self(text.as_bytes().to_vec())
    }
}

impl From<String> for JsString {
    fn from(text: String) -> Self {
        Self(text.into_bytes())
    }
}

impl PartialEq<str> for JsString {
    fn eq(&self, other: &str) -> bool {
        self.0 == other.as_bytes()
    }
}

impl PartialEq<&str> for JsString {
    fn eq(&self, other: &&str) -> bool {
        self == *other
    }
}

impl core::fmt::Debug for JsString {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        String::from_utf8_lossy(&self.0).fmt(f)
    }
}
