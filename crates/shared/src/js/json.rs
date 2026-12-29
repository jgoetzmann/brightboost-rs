//! `JSON.parse` and `JSON.stringify`.
//!
//! What `serde_json` does differently, and why this exists: numbers are doubles and print the way JavaScript
//! prints them (`1.0` is `1`, `-0` is `0`), a repeated key keeps its first place and its last value,
//! integer-like keys come first, a lone surrogate is a legal string, and no depth of nesting is refused or
//! overflows the stack.
use super::{JsString, number};
use alloc::{string::String, vec, vec::Vec};

/// Any JSON value.
#[derive(Debug, Default)]
pub enum Value {
    #[default]
    Null,
    Bool(bool),
    Number(f64),
    String(JsString),
    Array(Vec<Value>),
    /// In JavaScript's property order. No key appears twice.
    Object(Vec<(JsString, Value)>),
}

/// The text is not JSON. `at` is the byte where that became certain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub at: usize,
}

impl core::fmt::Display for ParseError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "invalid JSON at byte {}", self.at)
    }
}

impl core::error::Error for ParseError {}

impl Value {
    #[must_use]
    pub fn string(text: &str) -> Self {
        Self::String(text.into())
    }

    /// An object with these fields in this order. The caller vouches that no key repeats or looks like an index.
    #[must_use]
    pub fn object<const N: usize>(fields: [(&str, Self); N]) -> Self {
        Self::Object(fields.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }

    /// The fields, if this is an object (and not an array).
    #[must_use]
    pub fn fields(&self) -> Option<&[(JsString, Self)]> {
        match self {
            Self::Object(fields) => Some(fields),
            _ => None,
        }
    }

    #[must_use]
    pub fn items(&self) -> Option<&[Self]> {
        match self {
            Self::Array(items) => Some(items),
            _ => None,
        }
    }

    #[must_use]
    pub fn number(&self) -> Option<f64> {
        match self {
            Self::Number(x) => Some(*x),
            _ => None,
        }
    }

    #[must_use]
    pub fn text(&self) -> Option<&JsString> {
        match self {
            Self::String(text) => Some(text),
            _ => None,
        }
    }

    /// `value[key]` on an object. `None` is `undefined`, which is not the same as `null`.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Self> {
        self.fields()?
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }

    /// `value === "text"`.
    #[must_use]
    pub fn is_text(&self, text: &str) -> bool {
        matches!(self, Self::String(s) if s == text)
    }

    /// Splits a field off: `const { [key]: taken, ...self } = self`.
    pub fn take_field(&mut self, key: &str) -> Option<Self> {
        let Self::Object(fields) = self else {
            return None;
        };
        let at = fields.iter().position(|(k, _)| k == key)?;
        Some(fields.remove(at).1)
    }

    /// Node's `isDeepStrictEqual`: field order is ignored, and `0` is not `-0`.
    #[must_use]
    pub fn deep_strict_equal(&self, other: &Self) -> bool {
        let mut todo = vec![(self, other)];
        while let Some(pair) = todo.pop() {
            let same = match pair {
                (Self::Null, Self::Null) => true,
                (Self::Bool(a), Self::Bool(b)) => a == b,
                (Self::Number(a), Self::Number(b)) => number::object_is(*a, *b),
                (Self::String(a), Self::String(b)) => a == b,
                (Self::Array(a), Self::Array(b)) => {
                    todo.extend(a.iter().zip(b));
                    a.len() == b.len()
                }
                (Self::Object(a), Self::Object(b)) => {
                    a.len() == b.len()
                        && a.iter().all(|(key, x)| {
                            let y = b.iter().find(|(k, _)| k == key).map(|(_, y)| y);
                            y.map(|y| todo.push((x, y))).is_some()
                        })
                }
                _ => false,
            };
            if !same {
                return false;
            }
        }
        true
    }

    /// `JSON.parse`.
    ///
    /// # Errors
    /// When `text` is not JSON.
    pub fn parse(text: &str) -> Result<Self, ParseError> {
        Parser { text, at: 0 }.document()
    }

    /// `JSON.stringify`.
    #[must_use]
    pub fn stringify(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    /// Appends `JSON.stringify(self)`.
    pub fn write(&self, out: &mut String) {
        enum Rest<'a> {
            Items(core::slice::Iter<'a, Value>),
            Fields(core::slice::Iter<'a, (JsString, Value)>),
        }
        let mut open: Vec<Rest<'_>> = Vec::new();
        let mut value = self;
        loop {
            let mut first = false;
            match value {
                Self::Null => out.push_str("null"),
                Self::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
                Self::Number(x) if !x.is_finite() => out.push_str("null"),
                Self::Number(x) => number::write_number(out, *x),
                Self::String(text) => write_string(out, text),
                Self::Array(items) => {
                    out.push('[');
                    open.push(Rest::Items(items.iter()));
                    first = true;
                }
                Self::Object(fields) => {
                    out.push('{');
                    open.push(Rest::Fields(fields.iter()));
                    first = true;
                }
            }
            // Close whatever just ended, then step to the next value.
            loop {
                let Some(rest) = open.last_mut() else {
                    return;
                };
                let (next, end) = match rest {
                    Rest::Items(items) => (items.next().map(|v| (None, v)), ']'),
                    Rest::Fields(fields) => (fields.next().map(|(k, v)| (Some(k), v)), '}'),
                };
                if let Some((key, v)) = next {
                    if !first {
                        out.push(',');
                    }
                    if let Some(key) = key {
                        write_string(out, key);
                        out.push(':');
                    }
                    value = v;
                    break;
                }
                out.push(end);
                open.pop();
                first = false;
            }
        }
    }
}

/// Written out because the derived one recurses, and an unchecked request body may nest deeper than the stack.
impl Clone for Value {
    fn clone(&self) -> Self {
        enum Copying<'a> {
            Items(&'a [Value], Vec<Value>),
            Fields(&'a [(JsString, Value)], Vec<(JsString, Value)>),
        }
        let mut open: Vec<Copying<'_>> = Vec::new();
        let mut from = self;
        loop {
            let mut copy = match from {
                Self::Null => Self::Null,
                Self::Bool(b) => Self::Bool(*b),
                Self::Number(x) => Self::Number(*x),
                Self::String(text) => Self::String(text.clone()),
                Self::Array(items) => match items.first() {
                    Some(first) => {
                        open.push(Copying::Items(items, Vec::with_capacity(items.len())));
                        from = first;
                        continue;
                    }
                    None => Self::Array(Vec::new()),
                },
                Self::Object(fields) => match fields.first() {
                    Some((_, first)) => {
                        open.push(Copying::Fields(fields, Vec::with_capacity(fields.len())));
                        from = first;
                        continue;
                    }
                    None => Self::Object(Vec::new()),
                },
            };
            loop {
                match open.pop() {
                    None => return copy,
                    Some(Copying::Items(source, mut done)) => {
                        done.push(copy);
                        if let Some(next) = source.get(done.len()) {
                            from = next;
                            open.push(Copying::Items(source, done));
                            break;
                        }
                        copy = Self::Array(done);
                    }
                    Some(Copying::Fields(source, mut done)) => {
                        done.push((source[done.len()].0.clone(), copy));
                        if let Some((_, next)) = source.get(done.len()) {
                            from = next;
                            open.push(Copying::Fields(source, done));
                            break;
                        }
                        copy = Self::Object(done);
                    }
                }
            }
        }
    }
}

/// Dropping nested vectors recurses, and a request body may nest 50,000 deep. Unnest first.
impl Drop for Value {
    fn drop(&mut self) {
        fn unnest(value: &mut Value, todo: &mut Vec<Value>) {
            let nested = |v: &Value| matches!(v, Value::Array(_) | Value::Object(_));
            match value {
                Value::Array(items) => todo.extend(items.drain(..).filter(nested)),
                Value::Object(fields) => {
                    todo.extend(fields.drain(..).map(|(_, v)| v).filter(nested));
                }
                _ => {}
            }
        }
        let mut todo = Vec::new();
        unnest(self, &mut todo);
        while let Some(mut value) = todo.pop() {
            unnest(&mut value, &mut todo);
        }
    }
}

/// Appends a quoted string with `JSON.stringify`'s escapes, lone surrogates included.
pub fn write_string(out: &mut String, text: &JsString) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let unicode = |out: &mut String, unit: u32| {
        out.push_str("\\u");
        for shift in [12, 8, 4, 0] {
            out.push(char::from(HEX[(unit >> shift & 0xF) as usize]));
        }
    };
    out.push('"');
    let mut rest = text.as_bytes();
    while !rest.is_empty() {
        let valid_up_to = core::str::from_utf8(rest).map_or_else(|e| e.valid_up_to(), str::len);
        let (valid, broken) = rest.split_at(valid_up_to);
        for c in core::str::from_utf8(valid).unwrap_or_default().chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\u{8}' => out.push_str("\\b"),
                '\u{c}' => out.push_str("\\f"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                '\0'..='\u{1f}' => unicode(out, u32::from(c)),
                _ => out.push(c),
            }
        }
        // Only a lone surrogate is not UTF-8 here, and it is always three bytes.
        rest = match broken {
            [a, b, c, tail @ ..] => {
                let bits = |byte: &u8, mask: u8| u32::from(byte & mask);
                unicode(
                    out,
                    bits(a, 0x0F) << 12 | bits(b, 0x3F) << 6 | bits(c, 0x3F),
                );
                tail
            }
            _ => &[],
        };
    }
    out.push('"');
}

/// A container still being read.
enum Open {
    Array(Vec<Value>),
    Object(Vec<(JsString, Value)>, JsString),
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
}

impl Parser<'_> {
    fn fail<T>(&self) -> Result<T, ParseError> {
        Err(ParseError { at: self.at })
    }

    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn skip_space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn eat(&mut self, byte: u8) -> bool {
        self.skip_space();
        let found = self.peek() == Some(byte);
        self.at += usize::from(found);
        found
    }

    fn word(&mut self, word: &str, value: Value) -> Result<Value, ParseError> {
        if !self.text.as_bytes()[self.at..].starts_with(word.as_bytes()) {
            return self.fail();
        }
        self.at += word.len();
        Ok(value)
    }

    fn document(mut self) -> Result<Value, ParseError> {
        let value = self.value()?;
        self.skip_space();
        if self.at == self.text.len() {
            Ok(value)
        } else {
            self.fail()
        }
    }

    /// Keeps its own stack, so nesting costs memory in proportion to the text and nothing else.
    fn value(&mut self) -> Result<Value, ParseError> {
        let mut open: Vec<Open> = Vec::new();
        loop {
            self.skip_space();
            let mut value = match self.peek() {
                Some(b'[') => {
                    self.at += 1;
                    if !self.eat(b']') {
                        open.push(Open::Array(Vec::new()));
                        continue;
                    }
                    Value::Array(Vec::new())
                }
                Some(b'{') => {
                    self.at += 1;
                    if !self.eat(b'}') {
                        let key = self.key()?;
                        open.push(Open::Object(Vec::new(), key));
                        continue;
                    }
                    Value::Object(Vec::new())
                }
                Some(b'"') => Value::String(self.string()?),
                Some(b't') => self.word("true", Value::Bool(true))?,
                Some(b'f') => self.word("false", Value::Bool(false))?,
                Some(b'n') => self.word("null", Value::Null)?,
                Some(b'-' | b'0'..=b'9') => Value::Number(self.number()?),
                _ => return self.fail(),
            };
            loop {
                match open.pop() {
                    None => return Ok(value),
                    Some(Open::Array(mut items)) => {
                        items.push(value);
                        if self.eat(b',') {
                            open.push(Open::Array(items));
                            break;
                        }
                        if !self.eat(b']') {
                            return self.fail();
                        }
                        value = Value::Array(items);
                    }
                    Some(Open::Object(mut fields, key)) => {
                        fields.push((key, value));
                        if self.eat(b',') {
                            let key = self.key()?;
                            open.push(Open::Object(fields, key));
                            break;
                        }
                        if !self.eat(b'}') {
                            return self.fail();
                        }
                        value = Value::Object(property_order(fields));
                    }
                }
            }
        }
    }

    fn key(&mut self) -> Result<JsString, ParseError> {
        self.skip_space();
        if self.peek() != Some(b'"') {
            return self.fail();
        }
        let key = self.string()?;
        if self.eat(b':') { Ok(key) } else { self.fail() }
    }

    fn digits(&mut self) -> Result<(), ParseError> {
        let start = self.at;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.at += 1;
        }
        if self.at == start {
            self.fail()
        } else {
            Ok(())
        }
    }

    fn number(&mut self) -> Result<f64, ParseError> {
        /// Nearly every number in a machine is a one- or two-digit integer; these fit a `u32` with no care.
        const EASY_DIGITS: usize = 9;
        let start = self.at;
        let negative = self.peek() == Some(b'-');
        self.at += usize::from(negative);
        let first_digit = self.at;
        if self.peek() == Some(b'0') {
            self.at += 1;
        } else {
            self.digits()?;
        }
        let whole_end = self.at;
        if self.peek() == Some(b'.') {
            self.at += 1;
            self.digits()?;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.at += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.at += 1;
            }
            self.digits()?;
        }
        if self.at == whole_end && whole_end - first_digit <= EASY_DIGITS {
            let digits = self.text[first_digit..whole_end].bytes();
            let n = f64::from(digits.fold(0u32, |n, d| n * 10 + u32::from(d - b'0')));
            return Ok(if negative { -n } else { n });
        }
        self.text[start..self.at].parse().or_else(|_| self.fail())
    }

    fn hex4(&mut self) -> Result<u16, ParseError> {
        let mut unit = 0;
        for _ in 0..4 {
            let Some(digit) = self.peek().and_then(|b| char::from(b).to_digit(16)) else {
                return self.fail();
            };
            unit = unit << 4 | digit as u16;
            self.at += 1;
        }
        Ok(unit)
    }

    /// Starts on the opening quote.
    fn string(&mut self) -> Result<JsString, ParseError> {
        self.at += 1;
        let bytes = self.text.as_bytes();
        let mut out = JsString::default();
        loop {
            let start = self.at;
            while !matches!(self.peek(), None | Some(b'"' | b'\\' | 0..=0x1F)) {
                self.at += 1;
            }
            out.push_bytes(&bytes[start..self.at]);
            match self.peek() {
                Some(b'"') => {
                    self.at += 1;
                    return Ok(out);
                }
                Some(b'\\') => self.escape(&mut out)?,
                _ => return self.fail(),
            }
        }
    }

    /// Starts on the backslash.
    fn escape(&mut self, out: &mut JsString) -> Result<(), ParseError> {
        self.at += 1;
        let c = match self.peek() {
            Some(b'u') => {
                self.at += 1;
                return self.unicode_escape(out);
            }
            Some(c @ (b'"' | b'\\' | b'/')) => char::from(c),
            Some(b'b') => '\u{8}',
            Some(b'f') => '\u{c}',
            Some(b'n') => '\n',
            Some(b'r') => '\r',
            Some(b't') => '\t',
            _ => return self.fail(),
        };
        self.at += 1;
        out.push_char(c);
        Ok(())
    }

    /// Starts on the first hex digit.
    fn unicode_escape(&mut self, out: &mut JsString) -> Result<(), ParseError> {
        let unit = self.hex4()?;
        if let 0xD800..=0xDBFF = unit
            && self.text.as_bytes()[self.at..].starts_with(b"\\u")
        {
            let second = self.at;
            self.at += 2;
            let low = self.hex4()?;
            if let 0xDC00..=0xDFFF = low {
                let c = 0x10000 + (u32::from(unit & 0x3FF) << 10) + u32::from(low & 0x3FF);
                out.push_char(char::from_u32(c).unwrap_or(char::REPLACEMENT_CHARACTER));
                return Ok(());
            }
            // Not a pair. The second escape is read again on its own.
            self.at = second;
        }
        match char::from_u32(u32::from(unit)) {
            Some(c) => out.push_char(c),
            None => out.push_lone_surrogate(unit),
        }
        Ok(())
    }
}

/// An array index as JavaScript means it: canonical decimal, below 2^32 - 1.
fn array_index(key: &JsString) -> Option<u32> {
    /// Ten digits reach past the largest index; anything longer cannot be one.
    const LONGEST: usize = 10;
    let bytes = key.as_bytes();
    let canonical = match bytes {
        [b'0'] => true,
        [b'1'..=b'9', rest @ ..] => rest.len() < LONGEST && rest.iter().all(u8::is_ascii_digit),
        _ => false,
    };
    if !canonical {
        return None;
    }
    let index = bytes.iter().fold(0u64, |n, d| n * 10 + u64::from(d - b'0'));
    u32::try_from(index).ok().filter(|i| *i != u32::MAX)
}

/// The order `Object.keys` gives: indexes ascending, then the rest as first written, each with its last value.
fn property_order(mut fields: Vec<(JsString, Value)>) -> Vec<(JsString, Value)> {
    /// Below this, comparing every pair is cheaper than sorting.
    const FEW: usize = 12;
    let distinct = fields.len() <= FEW
        && (1..fields.len()).all(|i| fields[..i].iter().all(|(k, _)| *k != fields[i].0));
    if !distinct {
        // Equal keys side by side, each group in the order it was written.
        let mut order: Vec<usize> = (0..fields.len()).collect();
        order.sort_by_key(|i| &fields[*i].0);
        let mut repeats = Vec::new();
        let mut first = 0;
        for i in 1..order.len() {
            if fields[order[i]].0 != fields[order[first]].0 {
                first = i;
                continue;
            }
            let later = core::mem::replace(&mut fields[order[i]].1, Value::Null);
            fields[order[first]].1 = later;
            repeats.push(order[i]);
        }
        if !repeats.is_empty() {
            repeats.sort_unstable();
            let mut place = 0..;
            fields.retain(|_| {
                let here = place.next();
                here.is_none_or(|here| repeats.binary_search(&here).is_err())
            });
        }
    }
    if fields.iter().any(|(k, _)| array_index(k).is_some()) {
        fields.sort_by_key(|(k, _)| array_index(k).unwrap_or(u32::MAX));
    }
    fields
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;

    #[test]
    fn prints_what_javascript_prints() {
        for (input, output) in [
            (r#" { "b" : 1.0 , "a" : -0 } "#, r#"{"b":1,"a":0}"#),
            (r#"{"a":1,"b":2,"a":3}"#, r#"{"a":3,"b":2}"#),
            (
                r#"{"b":0,"10":0,"2":0,"01":0}"#,
                r#"{"2":0,"10":0,"b":0,"01":0}"#,
            ),
            (
                r#"["\ud83d\ude00","\ud83d","\u00e9\/"]"#,
                r#"["😀","\ud83d","é/"]"#,
            ),
            (r#"["\ud83d\ud83d\ude00"]"#, r#"["\ud83d😀"]"#),
            ("[1e400,1e21,[],{}]", "[null,1e+21,[],{}]"),
            (r#""\u0001\n\"""#, r#""\u0001\n\"""#),
        ] {
            let value = Value::parse(input).unwrap();
            assert_eq!(value.stringify(), output);
            assert_eq!(value.clone().stringify(), output);
        }
    }

    #[test]
    fn refuses_what_javascript_refuses() {
        let cases = [
            "",
            "01",
            "1.",
            ".5",
            "+1",
            "1e",
            "[1,]",
            r#"{"a":1,}"#,
            "{a:1}",
            "'a'",
            "nul",
            "[1 2]",
            "\"\n\"",
            r#""\x""#,
            r#""\u12g4""#,
            "1 1",
            "\u{feff}1",
            "-",
            "\"",
            r#"{"a"}"#,
            "[",
            r#""\u12"#,
        ];
        for text in cases {
            assert!(Value::parse(text).is_err(), "{text:?}");
        }
    }

    #[test]
    fn nesting_does_not_touch_the_stack() {
        const DEEP: usize = 300_000;
        let text = "[".repeat(DEEP) + &"]".repeat(DEEP);
        let value = Value::parse(&text).unwrap();
        assert_eq!(value.stringify(), text);
        assert!(value.deep_strict_equal(&value.clone()));
    }

    #[test]
    fn a_large_object_keeps_first_places_and_last_values() {
        let body: Vec<String> = (0..20_000)
            .map(|i| format!("\"k{}\":{i}", i % 9_000))
            .collect();
        let value = Value::parse(&format!("{{{}}}", body.join(","))).unwrap();
        let fields = value.fields().unwrap();
        assert_eq!(fields.len(), 9_000);
        assert_eq!(fields[0].1.number(), Some(18_000.0));
        assert_eq!(fields[8_999].1.number(), Some(17_999.0));
    }

    #[test]
    fn deep_equality_ignores_order_and_sees_negative_zero() {
        let same = |a: &str, b: &str| {
            Value::parse(a)
                .unwrap()
                .deep_strict_equal(&Value::parse(b).unwrap())
        };
        assert!(same(
            r#"{"a":[1,{"b":2,"c":3}]}"#,
            r#"{"a":[1,{"c":3,"b":2}]}"#
        ));
        assert!(!same("[0]", "[-0]"));
        assert!(!same("[1,2]", "[1]"));
        assert!(!same(r#"{"a":1}"#, r#"{"b":1}"#));
    }
}
