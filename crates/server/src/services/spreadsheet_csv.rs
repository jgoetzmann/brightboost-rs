//! `backend/src/utils/spreadsheetCsv.ts`: cells a spreadsheet shows as text.

use crate::js::is_js_space;

/// `\p{Cf}`, as Node 20 knows it.
const FORMAT_CHARACTERS: [(char, char); 21] = [
    ('\u{ad}', '\u{ad}'),
    ('\u{600}', '\u{605}'),
    ('\u{61c}', '\u{61c}'),
    ('\u{6dd}', '\u{6dd}'),
    ('\u{70f}', '\u{70f}'),
    ('\u{890}', '\u{891}'),
    ('\u{8e2}', '\u{8e2}'),
    ('\u{180e}', '\u{180e}'),
    ('\u{200b}', '\u{200f}'),
    ('\u{202a}', '\u{202e}'),
    ('\u{2060}', '\u{2064}'),
    ('\u{2066}', '\u{206f}'),
    ('\u{feff}', '\u{feff}'),
    ('\u{fff9}', '\u{fffb}'),
    ('\u{110bd}', '\u{110bd}'),
    ('\u{110cd}', '\u{110cd}'),
    ('\u{13430}', '\u{1343f}'),
    ('\u{1bca0}', '\u{1bca3}'),
    ('\u{1d173}', '\u{1d17a}'),
    ('\u{e0001}', '\u{e0001}'),
    ('\u{e0020}', '\u{e007f}'),
];

/// White space, control and format characters, and an apostrophe that already
/// marks text: a formula may hide behind any of them.
fn is_skipped(c: char) -> bool {
    let format = || {
        FORMAT_CHARACTERS
            .iter()
            .any(|(from, to)| (*from..=*to).contains(&c))
    };
    c == '\'' || c.is_control() || is_js_space(c) || format()
}

/// Appends the value quoted. An apostrophe and a tab before what looks like a
/// formula keep it from running when the file is opened (#886).
pub fn push_cell(out: &mut String, value: &str) {
    let first = value.trim_start_matches(is_skipped).chars().next();
    out.push('"');
    if first.is_some_and(|c| "=+-@＝＋－＠".contains(c)) {
        out.push_str("'\t");
    }
    out.push_str(&value.replace('"', "\"\""));
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::push_cell;

    /// Printed by Node's `spreadsheetCsvCell`.
    #[test]
    fn formulas_are_marked_as_text() {
        for (value, want) in [
            ("plain", "\"plain\""),
            ("say \"hi\"", "\"say \"\"hi\"\"\""),
            ("=1+1", "\"'\t=1+1\""),
            ("  \t-2", "\"'\t  \t-2\""),
            ("'+3", "\"'\t'+3\""),
            ("\u{200b}@x", "\"'\t\u{200b}@x\""),
            ("＝a", "\"'\t＝a\""),
            ("a=b", "\"a=b\""),
            ("", "\"\""),
            ("\u{85}=1", "\"'\t\u{85}=1\""),
            ("\u{feff}=1", "\"'\t\u{feff}=1\""),
            ("\u{e0001}=1", "\"'\t\u{e0001}=1\""),
            ("\u{a0}－", "\"'\t\u{a0}－\""),
        ] {
            let mut out = String::new();
            push_cell(&mut out, value);
            assert_eq!(out, want, "{value:?}");
        }
    }
}
