//! JavaScript values as Node sees them: `JSON.parse` with V8's error messages,
//! `JSON.stringify` byte for byte, and the string rules the API depends on.

use std::{borrow::Cow, fmt::Write as _, io};

use indexmap::IndexMap;
use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::{Serialize, Serializer, ser::SerializeMap};

/// A parsed JSON value. `undefined` is `Option::None` around it.
#[derive(Clone, Debug, PartialEq)]
pub enum Js {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Js>),
    Obj(Obj),
}

/// An object. Iterates the way `Object.keys` does: array-index keys ascending,
/// then the rest in insertion order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Obj(IndexMap<String, Js>);

/// Array-index keys (`"0"` to `"4294967294"`, canonical form) sort first.
pub fn array_index(key: &str) -> Option<u32> {
    let bytes = key.as_bytes();
    if bytes.is_empty() || bytes.len() > 10 || (bytes[0] == b'0' && bytes.len() > 1) {
        return None;
    }
    key.bytes().all(|b| b.is_ascii_digit()).then_some(())?;
    key.parse::<u32>().ok().filter(|n| *n != u32::MAX)
}

impl Obj {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, key: &str) -> Option<&Js> {
        self.0.get(key)
    }

    /// Sets a key; an existing key keeps its position, as in JavaScript.
    pub fn set(&mut self, key: impl Into<String>, value: impl Into<Js>) {
        self.0.insert(key.into(), value.into());
    }

    pub fn remove(&mut self, key: &str) -> Option<Js> {
        self.0.shift_remove(key)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&String, &mut Js)> {
        self.0.iter_mut()
    }

    /// Entries in `Object.entries` order.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &Js)> {
        entries(&self.0)
    }
}

fn entries<V>(map: &IndexMap<String, V>) -> impl Iterator<Item = (&String, &V)> {
    let mut indexed: Vec<(u32, (&String, &V))> = Vec::new();
    if map.keys().any(|k| array_index(k).is_some()) {
        indexed = map
            .iter()
            .filter_map(|e| array_index(e.0).map(|i| (i, e)))
            .collect();
        indexed.sort_unstable_by_key(|(i, _)| *i);
    }
    let any = !indexed.is_empty();
    indexed.into_iter().map(|(_, e)| e).chain(
        map.iter()
            .filter(move |(k, _)| !any || array_index(k).is_none()),
    )
}

/// A plain object that Node uses as a map from ids to rows. Prints its keys in
/// the order [`Obj`] does.
#[derive(Clone, Debug)]
pub struct Table<V>(pub IndexMap<String, V>);

impl<V> Default for Table<V> {
    fn default() -> Self {
        Self(IndexMap::new())
    }
}

impl<V: Serialize> Serialize for Table<V> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_map(entries(&self.0))
    }
}

impl<K: Into<String>, V: Into<Js>> FromIterator<(K, V)> for Obj {
    fn from_iter<T: IntoIterator<Item = (K, V)>>(iter: T) -> Self {
        Self(
            iter.into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        )
    }
}

impl From<bool> for Js {
    fn from(v: bool) -> Self {
        Self::Bool(v)
    }
}
impl From<f64> for Js {
    fn from(v: f64) -> Self {
        Self::Num(v)
    }
}
impl From<i32> for Js {
    fn from(v: i32) -> Self {
        Self::Num(f64::from(v))
    }
}
impl From<u32> for Js {
    fn from(v: u32) -> Self {
        Self::Num(f64::from(v))
    }
}
impl From<usize> for Js {
    #[expect(clippy::cast_precision_loss, reason = "a count, far below 2^53")]
    fn from(v: usize) -> Self {
        Self::Num(v as f64)
    }
}
impl From<&str> for Js {
    fn from(v: &str) -> Self {
        Self::Str(v.to_owned())
    }
}
impl From<String> for Js {
    fn from(v: String) -> Self {
        Self::Str(v)
    }
}
impl From<Vec<Js>> for Js {
    fn from(v: Vec<Js>) -> Self {
        Self::Arr(v)
    }
}
impl From<Obj> for Js {
    fn from(v: Obj) -> Self {
        Self::Obj(v)
    }
}
/// The same value for the pure crates, which know no `Js`.
impl From<&Js> for brightboost_shared::js::Value {
    fn from(v: &Js) -> Self {
        match v {
            Js::Null => Self::Null,
            Js::Bool(b) => Self::Bool(*b),
            Js::Num(n) => Self::Number(*n),
            Js::Str(s) => Self::string(s),
            Js::Arr(items) => Self::Array(items.iter().map(Self::from).collect()),
            Js::Obj(object) => {
                let fields = object.iter().map(|(k, v)| (k.as_str().into(), v.into()));
                Self::Object(fields.collect())
            }
        }
    }
}
/// `None` becomes `null`. For `undefined`, leave the key out.
impl<T: Into<Js>> From<Option<T>> for Js {
    fn from(v: Option<T>) -> Self {
        v.map_or(Self::Null, Into::into)
    }
}

impl Js {
    /// A property of an object; `None` for a missing key or a non-object.
    pub fn get(&self, key: &str) -> Option<&Js> {
        match self {
            Self::Obj(o) => o.get(key),
            _ => None,
        }
    }

    /// Whether Postgres takes every text in it. Node finds out when it stores them, so what it looks
    /// for first may be missing, which is another answer.
    pub fn is_storable(&self) -> bool {
        match self {
            Self::Str(text) => is_storable(text),
            Self::Arr(items) => items.iter().all(Self::is_storable),
            Self::Obj(fields) => fields
                .iter()
                .all(|(k, v)| is_storable(k) && v.is_storable()),
            Self::Null | Self::Bool(_) | Self::Num(_) => true,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Num(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_arr(&self) -> Option<&[Js]> {
        match self {
            Self::Arr(a) => Some(a),
            _ => None,
        }
    }

    pub fn as_obj(&self) -> Option<&Obj> {
        match self {
            Self::Obj(o) => Some(o),
            _ => None,
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    /// `Boolean(value)`.
    pub fn truthy(&self) -> bool {
        match self {
            Self::Null => false,
            Self::Bool(b) => *b,
            Self::Num(n) => *n != 0.0 && !n.is_nan(),
            Self::Str(s) => !s.is_empty(),
            Self::Arr(_) | Self::Obj(_) => true,
        }
    }
}

impl Serialize for Js {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Null => s.serialize_unit(),
            Self::Bool(b) => s.serialize_bool(*b),
            Self::Num(n) => s.serialize_f64(*n),
            Self::Str(v) => s.serialize_str(v),
            Self::Arr(v) => s.collect_seq(v),
            Self::Obj(o) => o.serialize(s),
        }
    }
}

impl Serialize for Obj {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(Some(self.len()))?;
        for (k, v) in self.iter() {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }
}

/// `String(number)`.
pub fn number_to_string(n: f64) -> String {
    ryu_js::Buffer::new().format(n).to_owned()
}

/// Writes numbers as JavaScript does: `1.0` is `1`, `-0` is `0`.
struct JsFormatter;

impl serde_json::ser::Formatter for JsFormatter {
    fn write_f64<W: ?Sized + io::Write>(&mut self, w: &mut W, v: f64) -> io::Result<()> {
        w.write_all(ryu_js::Buffer::new().format_finite(v).as_bytes())
    }
}

/// `JSON.stringify(value)` as UTF-8. Non-finite numbers become `null`.
pub fn stringify<T: Serialize + ?Sized>(value: &T) -> Vec<u8> {
    let mut out = Vec::with_capacity(256);
    let mut ser = serde_json::Serializer::with_formatter(&mut out, JsFormatter);
    #[expect(
        clippy::expect_used,
        reason = "writing to a Vec cannot fail and every response type has string keys"
    )]
    value
        .serialize(&mut ser)
        .expect("response values serialize");
    out
}

/// `JSON.stringify(value)` as text.
pub fn stringify_string<T: Serialize + ?Sized>(value: &T) -> String {
    String::from_utf8_lossy(&spell_halves(stringify(value))).into_owned()
}

/// [`Js::is_storable`] for one text.
pub fn is_storable(text: &str) -> bool {
    !text.contains(AFTER_HALF)
}

/// The text, or nothing where Postgres would refuse it ([`Js::is_storable`]).
pub fn storable(text: &str) -> &str {
    if is_storable(text) { text } else { "" }
}

/// Whether `({})[key]` finds something: a plain object used as a lookup table
/// has these keys before anything is stored in it.
pub fn is_inherited(key: &str) -> bool {
    const OBJECT_PROTOTYPE: [&str; 12] = [
        "__defineGetter__",
        "__defineSetter__",
        "__lookupGetter__",
        "__lookupSetter__",
        "__proto__",
        "constructor",
        "hasOwnProperty",
        "isPrototypeOf",
        "propertyIsEnumerable",
        "toLocaleString",
        "toString",
        "valueOf",
    ];
    OBJECT_PROTOTYPE.contains(&key)
}

/// `string.length`: UTF-16 code units.
pub fn utf16_len(s: &str) -> usize {
    if s.is_ascii() {
        s.len()
    } else {
        // A half is written as a pair and one more.
        s.chars().map(char::len_utf16).sum::<usize>() - 2 * halves(s)
    }
}

/// `string.slice(0, max)`. A surrogate pair cut in half leaves U+FFFD, which is
/// what Node writes when it encodes the half as UTF-8.
pub fn slice_utf16(s: &str, max: usize) -> Cow<'_, str> {
    if utf16_len(s) <= max {
        return Cow::Borrowed(s);
    }
    let units: Vec<u16> = s.encode_utf16().take(max).collect();
    Cow::Owned(String::from_utf16_lossy(&units))
}

/// Whitespace for `trim()` and `\s`: Unicode spaces plus U+FEFF, without U+0085.
pub fn is_js_space(c: char) -> bool {
    c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')
}

/// `string.trim()`.
pub fn trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

/// A name up to its first space: all another person may see of it.
pub fn first_name(name: &str) -> &str {
    trim(name).split(is_js_space).next().unwrap_or_default()
}

/// `Math.round`: halves go up, towards positive infinity.
pub fn round(n: f64) -> f64 {
    let floor = n.floor();
    if n - floor >= 0.5 { floor + 1.0 } else { floor }
}

/// To one decimal, halves up: `Math.round(n * 10) / 10`.
pub fn one_decimal(n: f64) -> f64 {
    round(n * 10.0) / 10.0
}

/// A share as a percentage to one decimal: `Math.round(share * 1000) / 10`.
pub fn percent(share: f64) -> f64 {
    round(share * 1000.0) / 10.0
}

/// `String(value)`. `None` where JavaScript throws: an object whose own
/// `toString` is not a function, which a query string can hold.
pub fn to_string(value: &Js) -> Option<String> {
    Some(match value {
        Js::Null => "null".to_owned(),
        Js::Bool(b) => b.to_string(),
        Js::Num(n) => number_to_string(*n),
        Js::Str(s) => s.clone(),
        Js::Arr(items) => {
            let text = |item: &Js| match item {
                Js::Null => Some(String::new()),
                other => to_string(other),
            };
            let items: Option<Vec<_>> = items.iter().map(text).collect();
            items?.join(",")
        }
        Js::Obj(o) if o.contains_key("toString") => return None,
        Js::Obj(_) => "[object Object]".to_owned(),
    })
}

/// `Number(value)`; `None` where JavaScript throws.
pub fn to_number(value: Option<&Js>) -> Option<f64> {
    Some(match value {
        None => f64::NAN,
        Some(Js::Null) => 0.0,
        Some(Js::Bool(b)) => f64::from(u8::from(*b)),
        Some(Js::Num(n)) => *n,
        Some(other) => text_to_number(&to_string(other)?),
    })
}

/// `Number(text)`: white space around it is ignored and nothing is zero.
fn text_to_number(text: &str) -> f64 {
    let text = trim(text);
    let radix = |digits: &str, radix: u32| {
        let value = digits.chars().try_fold(0.0, |n, c| {
            Some(n * f64::from(radix) + f64::from(c.to_digit(radix)?))
        });
        value.filter(|_| !digits.is_empty()).unwrap_or(f64::NAN)
    };
    match text.get(..2) {
        Some("0x" | "0X") => return radix(&text[2..], 16),
        Some("0o" | "0O") => return radix(&text[2..], 8),
        Some("0b" | "0B") => return radix(&text[2..], 2),
        _ => {}
    }
    match text.strip_prefix(['+', '-']).unwrap_or(text) {
        "" if text.is_empty() => 0.0,
        "Infinity" if text.starts_with('-') => f64::NEG_INFINITY,
        "Infinity" => f64::INFINITY,
        // Rust also reads "inf", "nan" and "infinity".
        digits if digits.starts_with(|c: char| c.is_ascii_digit() || c == '.') => {
            text.parse().unwrap_or(f64::NAN)
        }
        _ => f64::NAN,
    }
}

/// `parseFloat(text)`: the number that the text starts with.
pub fn parse_float(text: &str) -> f64 {
    let text = text.trim_start_matches(is_js_space);
    let digits = |from: usize| {
        let rest = &text.as_bytes()[from..];
        from + rest.iter().take_while(|b| b.is_ascii_digit()).count()
    };
    let start = usize::from(text.starts_with(['+', '-']));
    if text[start..].starts_with("Infinity") {
        return if text.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    let mut end = digits(start);
    let mut any = end > start;
    if text[end..].starts_with('.') {
        let after = digits(end + 1);
        any |= after > end + 1;
        end = after;
    }
    if !any {
        return f64::NAN;
    }
    if text[end..].starts_with(['e', 'E']) {
        let sign = usize::from(text[end + 1..].starts_with(['+', '-']));
        let after = digits(end + 1 + sign);
        if after > end + 1 + sign {
            end = after;
        }
    }
    text[..end].parse().unwrap_or(f64::NAN)
}

/// `decodeURIComponent`: `None` where JavaScript throws `URIError`.
pub fn decode_uri_component(s: &str) -> Option<Cow<'_, str>> {
    if !s.contains('%') {
        return Some(Cow::Borrowed(s));
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = |b: Option<&u8>| b.and_then(|b| (*b as char).to_digit(16));
            let (hi, lo) = (hex(bytes.get(i + 1))?, hex(bytes.get(i + 2))?);
            out.push(u8::try_from(hi * 16 + lo).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok().map(Cow::Owned)
}

/// Nesting deeper than this is refused instead of risking the stack. A 50 KB
/// body can nest 51,200 deep; Node answers those too, but nothing sends them.
const MAX_DEPTH: usize = 2_000;

/// What a thread that handles requests needs for a value nested that deep, with
/// room to spare: a level takes up to 2 KB in a build without optimizations.
pub const STACK: usize = 16 * 1024 * 1024;

struct Parser<'a> {
    src: &'a [char],
    at: usize,
    depth: usize,
}

type Parse<T> = Result<T, String>;

/// Half of a character is `\ud800` to `\udfff`, which a Rust string cannot hold.
/// It becomes one of the last characters there are, which nobody may give a
/// meaning, and [`AFTER_HALF`].
const HALVES: u32 = 0x10_f800;
const FIRST_HALF: u16 = 0xd800;
/// Postgres refuses this character, so storing a half fails as in Node.
const AFTER_HALF: char = '\0';

fn is_half(c: char) -> bool {
    u32::from(c) >= HALVES
}

fn push_half(out: &mut String, unit: u16) {
    let place = u32::from(unit.saturating_sub(FIRST_HALF));
    out.extend(char::from_u32(HALVES + place));
    out.push(AFTER_HALF);
}

/// How many halves of characters a text holds.
fn halves(text: &str) -> usize {
    let ends = text.match_indices(AFTER_HALF);
    ends.filter(|(at, _)| text[..*at].ends_with(is_half))
        .count()
}

fn from_units(units: &[u16]) -> String {
    let mut out = String::with_capacity(units.len());
    for unit in char::decode_utf16(units.iter().copied()) {
        match unit {
            Ok(c) => out.push(c),
            Err(half) => push_half(&mut out, half.unpaired_surrogate()),
        }
    }
    out
}

/// The text with each half of a character replaced by U+FFFD.
pub fn lossy(text: &str) -> Cow<'_, str> {
    if halves(text) == 0 {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c == AFTER_HALF && out.ends_with(is_half) {
            out.pop();
            out.push(char::REPLACEMENT_CHARACTER);
        } else {
            out.push(c);
        }
    }
    Cow::Owned(out)
}

/// Writes the halves of characters in a JSON text as `JSON.stringify` does.
pub fn spell_halves(json: Vec<u8>) -> Vec<u8> {
    /// How [`AFTER_HALF`] is spelled in JSON.
    const AFTER: &[u8] = b"\\u0000";
    const LENGTH: usize = 4;
    let mut out = Vec::new();
    let mut done = 0;
    for at in memchr::memmem::find_iter(&json, AFTER) {
        let half = at.checked_sub(LENGTH).and_then(|from| json.get(from..at));
        let half = half.and_then(|bytes| std::str::from_utf8(bytes).ok());
        let Some(half) = half
            .and_then(|text| text.chars().next())
            .filter(|c| is_half(*c))
        else {
            continue;
        };
        out.extend_from_slice(&json[done..at - LENGTH]);
        let unit = u32::from(FIRST_HALF) + u32::from(half) - HALVES;
        out.extend_from_slice(format!("\\u{unit:04x}").as_bytes());
        done = at + AFTER.len();
    }
    if done == 0 {
        return json;
    }
    out.extend_from_slice(&json[done..]);
    out
}

/// `JSON.parse(text)`, or the message of the `SyntaxError` Node 20 throws.
/// Halves of characters become what [`HALVES`] says.
///
/// `serde_json` reads what nearly every text is, several times faster than the
/// parser below. What it refuses is read again by that one, which knows V8's
/// words and takes deeper nesting, `1e999` and halves of characters.
pub fn parse(text: &str) -> Parse<Js> {
    serde_json::from_str(text).or_else(|_| parse_as_v8(text))
}

impl<'de> Deserialize<'de> for Js {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        from.deserialize_any(AnyJs)
    }
}

struct AnyJs;

#[expect(
    clippy::cast_precision_loss,
    reason = "a number is a double in JavaScript"
)]
impl<'de> Visitor<'de> for AnyJs {
    type Value = Js;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("JSON")
    }
    fn visit_unit<E>(self) -> Result<Js, E> {
        Ok(Js::Null)
    }
    fn visit_bool<E>(self, v: bool) -> Result<Js, E> {
        Ok(Js::Bool(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Js, E> {
        Ok(Js::Num(v as f64))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Js, E> {
        Ok(Js::Num(v as f64))
    }
    fn visit_f64<E>(self, v: f64) -> Result<Js, E> {
        Ok(Js::Num(v))
    }
    fn visit_str<E>(self, v: &str) -> Result<Js, E> {
        Ok(Js::Str(v.to_owned()))
    }
    fn visit_string<E>(self, v: String) -> Result<Js, E> {
        Ok(Js::Str(v))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut from: A) -> Result<Js, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = from.next_element()? {
            items.push(item);
        }
        Ok(Js::Arr(items))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut from: A) -> Result<Js, A::Error> {
        let mut object = Obj::new();
        while let Some((key, value)) = from.next_entry::<String, Js>()? {
            object.set(key, value);
        }
        Ok(Js::Obj(object))
    }
}

fn parse_as_v8(text: &str) -> Parse<Js> {
    let src: Vec<char> = text.chars().collect();
    let mut p = Parser {
        src: &src,
        at: 0,
        depth: 0,
    };
    p.space();
    let value = p.value()?;
    p.space();
    if p.at < p.src.len() {
        let at = Parser::units(&p.src[..p.at]);
        return Err(format!(
            "Unexpected non-whitespace character after JSON at position {at}"
        ));
    }
    Ok(value)
}

/// What body-parser says when a body does not start with `{` or `[`: V8's
/// message for that character, wherever it stands after the white space.
pub fn strict_error(text: &str) -> Option<String> {
    if text
        .trim_start_matches([' ', '\t', '\n', '\r'])
        .starts_with(['{', '['])
    {
        return None;
    }
    let src: Vec<char> = text.chars().collect();
    let mut p = Parser {
        src: &src,
        at: 0,
        depth: 0,
    };
    p.space();
    match p.peek() {
        Some('{' | '[') => None,
        None => Some(p.unexpected()),
        Some(_) => Some(p.unexpected_in_context()),
    }
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.src.get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) {
            self.at += 1;
        }
    }

    /// Positions count UTF-16 units.
    fn units(chars: &[char]) -> usize {
        chars.iter().map(|c| c.len_utf16()).sum()
    }

    fn at_position(&self, message: &str) -> String {
        let end = self.at.min(self.src.len());
        format!(
            "{message} in JSON at position {}",
            Self::units(&self.src[..end])
        )
    }

    fn unexpected(&self) -> String {
        match self.peek() {
            None => "Unexpected end of JSON input".to_owned(),
            Some('0'..='9' | '-') => self.at_position("Unexpected number"),
            Some('"') => self.at_position("Unexpected string"),
            Some(_) => self.unexpected_character(),
        }
    }

    fn unexpected_character(&self) -> String {
        let whole: String = self.src.iter().collect();
        if ["undefined", "NaN", "Infinity", "[object Object]"].contains(&whole.as_str()) {
            return format!("\"{whole}\" is not valid JSON");
        }
        self.unexpected_in_context()
    }

    fn unexpected_in_context(&self) -> String {
        const CONTEXT: usize = 10;
        let whole: String = self.src.iter().collect();
        // V8 slices UTF-16 units, so work on those.
        let units: Vec<u16> = whole.encode_utf16().collect();
        let pos = Self::units(&self.src[..self.at]);
        let text = |from: usize, to: usize| from_units(&units[from..to]);
        let token = text(pos, pos + 1);
        if units.len() <= CONTEXT * 2 {
            return format!("Unexpected token '{token}', \"{whole}\" is not valid JSON");
        }
        if pos < CONTEXT {
            let part = text(0, pos + CONTEXT);
            format!("Unexpected token '{token}', \"{part}\"... is not valid JSON")
        } else if pos < units.len() - CONTEXT {
            let part = text(pos - CONTEXT, pos + CONTEXT);
            format!("Unexpected token '{token}', ...\"{part}\"... is not valid JSON")
        } else {
            let part = text(pos - CONTEXT, units.len());
            format!("Unexpected token '{token}', ...\"{part}\" is not valid JSON")
        }
    }

    fn value(&mut self) -> Parse<Js> {
        match self.peek() {
            Some('"') => self.string().map(Js::Str),
            Some('{') => self.nested(Self::object),
            Some('[') => self.nested(Self::array),
            Some('-' | '0'..='9') => self.number(),
            Some('t') => self.word("true", Js::Bool(true)),
            Some('f') => self.word("false", Js::Bool(false)),
            Some('n') => self.word("null", Js::Null),
            _ => Err(self.unexpected()),
        }
    }

    fn nested(&mut self, f: fn(&mut Self) -> Parse<Js>) -> Parse<Js> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.unexpected());
        }
        let out = f(self);
        self.depth -= 1;
        out
    }

    fn word(&mut self, word: &str, value: Js) -> Parse<Js> {
        for c in word.chars() {
            if self.peek() != Some(c) {
                return Err(self.unexpected());
            }
            self.at += 1;
        }
        Ok(value)
    }

    fn array(&mut self) -> Parse<Js> {
        self.at += 1;
        self.space();
        let mut items = Vec::new();
        if self.peek() == Some(']') {
            self.at += 1;
            return Ok(Js::Arr(items));
        }
        loop {
            self.space();
            items.push(self.value()?);
            self.space();
            match self.peek() {
                Some(',') => self.at += 1,
                Some(']') => {
                    self.at += 1;
                    return Ok(Js::Arr(items));
                }
                _ => return Err(self.at_position("Expected ',' or ']' after array element")),
            }
        }
    }

    fn object(&mut self) -> Parse<Js> {
        self.at += 1;
        self.space();
        let mut out = Obj::new();
        match self.peek() {
            Some('}') => {
                self.at += 1;
                return Ok(Js::Obj(out));
            }
            Some('"') => {}
            _ => return Err(self.at_position("Expected property name or '}'")),
        }
        loop {
            self.space();
            if self.peek() != Some('"') {
                return Err(self.at_position("Expected double-quoted property name"));
            }
            let key = self.string()?;
            self.space();
            if self.peek() != Some(':') {
                // V8 names the colon for the first property only.
                return Err(if out.is_empty() {
                    self.at_position("Expected ':' after property name")
                } else {
                    self.unexpected()
                });
            }
            self.at += 1;
            self.space();
            let value = self.value()?;
            out.set(key, value);
            self.space();
            match self.peek() {
                Some(',') => self.at += 1,
                Some('}') => {
                    self.at += 1;
                    return Ok(Js::Obj(out));
                }
                _ => return Err(self.at_position("Expected ',' or '}' after property value")),
            }
        }
    }

    fn number(&mut self) -> Parse<Js> {
        let start = self.at;
        if self.peek() == Some('-') {
            self.at += 1;
            if !matches!(self.peek(), Some('0'..='9')) {
                return Err(self.at_position("No number after minus sign"));
            }
        }
        if self.peek() == Some('0') {
            self.at += 1;
            if matches!(self.peek(), Some('0'..='9')) {
                return Err(self.at_position("Unexpected number"));
            }
        } else {
            self.digits();
        }
        if self.peek() == Some('.') {
            self.at += 1;
            if !matches!(self.peek(), Some('0'..='9')) {
                return Err(self.at_position("Unterminated fractional number"));
            }
            self.digits();
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            self.at += 1;
            if matches!(self.peek(), Some('+' | '-')) {
                self.at += 1;
            }
            if !matches!(self.peek(), Some('0'..='9')) {
                return Err(self.at_position("Exponent part is missing a number"));
            }
            self.digits();
        }
        let text: String = self.src[start..self.at].iter().collect();
        text.parse().map(Js::Num).map_err(|_| self.unexpected())
    }

    fn digits(&mut self) {
        while matches!(self.peek(), Some('0'..='9')) {
            self.at += 1;
        }
    }

    fn string(&mut self) -> Parse<String> {
        self.at += 1;
        let mut out = String::new();
        let mut high: Option<u16> = None;
        loop {
            let c = match self.peek() {
                None => return Err(self.at_position("Unterminated string")),
                Some('"') => {
                    if let Some(half) = high {
                        push_half(&mut out, half);
                    }
                    self.at += 1;
                    return Ok(out);
                }
                Some(c) if c < ' ' => {
                    return Err(self.at_position("Bad control character in string literal"));
                }
                Some(c) => c,
            };
            self.at += 1;
            if c != '\\' {
                if let Some(half) = high.take() {
                    push_half(&mut out, half);
                }
                out.push(c);
                continue;
            }
            let escaped = match self.peek() {
                None => return Err(self.unexpected()),
                Some('u') => {
                    self.at += 1;
                    let unit = self.unicode_escape()?;
                    push_unit(&mut out, &mut high, unit);
                    continue;
                }
                Some('"') => '"',
                Some('\\') => '\\',
                Some('/') => '/',
                Some('b') => '\u{8}',
                Some('f') => '\u{c}',
                Some('n') => '\n',
                Some('r') => '\r',
                Some('t') => '\t',
                Some(c) if c > '\u{ff}' => return Err(self.unexpected()),
                Some(_) => return Err(self.at_position("Bad escaped character")),
            };
            self.at += 1;
            if let Some(half) = high.take() {
                push_half(&mut out, half);
            }
            out.push(escaped);
        }
    }

    fn unicode_escape(&mut self) -> Parse<u16> {
        let mut unit: u32 = 0;
        for _ in 0..4 {
            let Some(c) = self.peek() else {
                return Err(self.at_position("Bad Unicode escape"));
            };
            let Some(digit) = c.to_digit(16) else {
                return Err(self.at_position("Bad Unicode escape"));
            };
            unit = unit * 16 + digit;
            self.at += 1;
        }
        Ok(u16::try_from(unit).unwrap_or(0xfffd))
    }
}

fn push_unit(out: &mut String, high: &mut Option<u16>, unit: u16) {
    if let Some(h) = high.take() {
        if let Some(Ok(c)) = char::decode_utf16([h, unit]).next() {
            out.push(c);
            return;
        }
        push_half(out, h);
    }
    match (unit, char::from_u32(u32::from(unit))) {
        (0xd800..=0xdbff, _) => *high = Some(unit),
        (_, Some(c)) => out.push(c),
        (_, None) => push_half(out, unit),
    }
}

/// The value of a `jsonb::text`.
pub fn from_pg_json(text: &str) -> Js {
    parse(text).unwrap_or(Js::Null)
}

/// Rewrites a `jsonb::text` as `JSON.stringify` prints its value: without
/// spaces, and numbers as JavaScript spells them. Strings are the same in both.
/// `None` when a key may be an array index, which JavaScript lists first, or a
/// number is too large for it.
pub fn respell_pg_json(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(byte) = bytes.get(at) {
        let from = at;
        at += 1;
        match byte {
            b' ' => {}
            b'"' => {
                while bytes.get(at).is_some_and(|b| *b != b'"') {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
                at += 1;
                if bytes[from + 1].is_ascii_digit() && bytes.get(at) == Some(&b':') {
                    return None;
                }
                out.push_str(text.get(from..at)?);
            }
            b'-' | b'0'..=b'9' => {
                let more = |b: &u8| matches!(b, b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-');
                while bytes.get(at).is_some_and(more) {
                    at += 1;
                }
                let digits = &text[from..at];
                // Whole and below 2^53: both spell it alike.
                if at - from <= 15 && digits.bytes().all(|b| b.is_ascii_digit()) {
                    out.push_str(digits);
                    continue;
                }
                let number: f64 = digits.parse().ok()?;
                if number.is_infinite() {
                    return None;
                }
                out.push_str(ryu_js::Buffer::new().format(number));
            }
            _ => out.push(char::from(*byte)),
        }
    }
    Some(out)
}

/// Joins values the way Zod prints options: `'a' | 'b'`.
pub fn join_quoted(values: &[impl AsRef<str>], separator: &str) -> String {
    let mut out = String::new();
    for (i, v) in values.iter().enumerate() {
        if i > 0 {
            out.push_str(separator);
        }
        let _ = write!(out, "'{}'", v.as_ref());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{
        Js, lossy, parse, slice_utf16, stringify_string, to_number, to_string, trim, utf16_len,
    };

    #[test]
    fn parse_float_reads_what_a_text_starts_with() {
        for (text, want) in [
            ("0.5x", 0.5),
            (" 1", 1.0),
            (".5e1", 5.0),
            ("1.", 1.0),
            ("1e", 1.0),
            ("1e+", 1.0),
            ("-2e-1;", -2e-1),
            ("+Infinity", f64::INFINITY),
            ("-Infinityx", f64::NEG_INFINITY),
        ] {
            assert!(super::parse_float(text).total_cmp(&want).is_eq(), "{text}");
        }
        for text in ["", ".", "-", "x1", "inf", "nan", "-.e1"] {
            assert!(super::parse_float(text).is_nan(), "{text}");
        }
    }

    #[test]
    fn halves_of_characters_are_told_apart() {
        for (json, length, shown) in [
            (r#""a\ud83e""#, 2, "a\u{fffd}"),
            (
                r#""\udd8a\ud83e\ud83e\udd8a\u0000""#,
                5,
                "\u{fffd}\u{fffd}\u{1f98a}\0",
            ),
            (r#""\udfff\ud800""#, 2, "\u{fffd}\u{fffd}"),
        ] {
            let value = parse(json).expect("JSON");
            let text = value.as_str().expect("a text");
            assert_eq!((utf16_len(text), &*lossy(text)), (length, shown), "{json}");
            let again = json.replace(r"\ud83e\udd8a", "\u{1f98a}");
            assert_eq!(stringify_string(&value), again);
        }
        // A backslash and five letters are no zero.
        let text = Js::from("\u{10ffff}\\u0000");
        assert_eq!(stringify_string(&text), "\"\u{10ffff}\\\\u0000\"");
    }

    #[test]
    fn values_become_numbers_and_texts_as_in_node() {
        // Rust reads these three as numbers.
        for text in ["inf", "nan", "infinity"] {
            let number = to_number(Some(&text.into())).expect("a number");
            assert!(number.is_nan(), "{text}");
        }
        let list = parse(r#"[null,"a",[null,1],{}]"#).expect("JSON");
        assert_eq!(to_string(&list).as_deref(), Some(",a,,1,[object Object]"));
        // Two characters that Node counts as four.
        assert_eq!(slice_utf16("\u{1f98a}\u{1f98a}", 3), "\u{1f98a}\u{fffd}");
        assert_eq!(trim("\u{feff}\u{85}a\u{85}\u{a0}"), "\u{85}a\u{85}");
    }
}
