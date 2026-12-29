//! The part of Zod 3.25 the API's error bodies are made of: same issues, same
//! order, same key order, same default messages.
//!
//! Build schemas once in a `LazyLock`; [`Schema::parse`] returns the parsed
//! value or the issues exactly as `error.issues` holds them.

use serde::{Serialize, Serializer, ser::SerializeMap};

use crate::js::{Js, Obj, join_quoted, number_to_string, trim, utf16_len};

pub type Test = fn(&str) -> bool;
pub type Refine = fn(&Js) -> bool;
pub type SuperRefine = fn(&Js, &mut Vec<Issue>);

#[derive(Clone, Debug, PartialEq)]
pub enum Seg {
    Key(String),
    Index(usize),
}

impl From<&str> for Seg {
    fn from(v: &str) -> Self {
        Self::Key(v.to_owned())
    }
}

impl Serialize for Seg {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Key(k) => s.serialize_str(k),
            #[expect(clippy::cast_precision_loss, reason = "an index into a 50 KB body")]
            Self::Index(i) => s.serialize_f64(*i as f64),
        }
    }
}

/// Where `message` and `path` land among an issue's keys. Zod spreads the issue
/// data first, so a key it already holds keeps its place.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Tail {
    /// `…data, path, message`: this kind of issue never takes a message.
    PathMessage,
    /// `…data, message, path`: this kind passes `check.message` on, and the key
    /// is there even when the text is not.
    MessagePath,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    data: Vec<(&'static str, Value)>,
    pub path: Vec<Seg>,
    pub message: String,
    tail: Tail,
}

#[derive(Clone, Debug, PartialEq)]
enum Value {
    Js(Js),
    Unions(Vec<Vec<Issue>>),
}

impl Serialize for Issue {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct UnionError<'a> {
            issues: &'a [Issue],
            name: &'static str,
        }
        let mut map = s.serialize_map(None)?;
        for (k, v) in &self.data {
            match v {
                Value::Js(v) => map.serialize_entry(k, v)?,
                Value::Unions(all) => {
                    let errors: Vec<_> = all
                        .iter()
                        .map(|issues| UnionError {
                            issues,
                            name: "ZodError",
                        })
                        .collect();
                    map.serialize_entry(k, &errors)?;
                }
            }
        }
        if self.tail == Tail::MessagePath {
            map.serialize_entry("message", &self.message)?;
            map.serialize_entry("path", &self.path)?;
        } else {
            map.serialize_entry("path", &self.path)?;
            map.serialize_entry("message", &self.message)?;
        }
        map.end()
    }
}

impl Issue {
    /// `path.join(".")`, unless the whole value is meant.
    pub fn field(&self) -> Option<String> {
        let parts = self.path.iter().map(|part| match part {
            Seg::Key(key) => key.clone(),
            Seg::Index(index) => index.to_string(),
        });
        let field = parts.collect::<Vec<_>>().join(".");
        (!field.is_empty()).then_some(field)
    }

    /// `ctx.addIssue({ code: "custom", path, message })`.
    pub fn custom(path: Vec<Seg>, message: impl Into<String>) -> Self {
        Self {
            data: vec![("code", Value::Js("custom".into()))],
            path,
            message: message.into(),
            tail: Tail::PathMessage,
        }
    }
}

/// `error.errors[0].message`.
pub fn first_message(issues: &[Issue]) -> &str {
    issues.first().map_or("", |issue| issue.message.as_str())
}

/// `error.flatten()`.
pub fn flatten(issues: &[Issue]) -> Js {
    let mut form: Vec<Js> = Vec::new();
    let mut fields = Obj::new();
    for issue in issues {
        let message = Js::from(issue.message.as_str());
        let Some(first) = issue.path.first() else {
            form.push(message);
            continue;
        };
        let key = match first {
            Seg::Key(k) => k.clone(),
            Seg::Index(i) => i.to_string(),
        };
        let mut list = match fields.get(&key) {
            Some(Js::Arr(list)) => list.clone(),
            _ => Vec::new(),
        };
        list.push(message);
        fields.set(key, list);
    }
    Js::Obj(Obj::from_iter([
        ("formErrors", Js::Arr(form)),
        ("fieldErrors", Js::Obj(fields)),
    ]))
}

type Message = Option<&'static str>;

#[derive(Clone, Debug)]
enum StringCheck {
    Min(usize, Message),
    Max(usize, Message),
    Length(usize, Message),
    Format(&'static str, Test, Message),
    Trim,
    Lower,
    Upper,
}

#[derive(Clone, Debug)]
enum NumberCheck {
    Int(Message),
    Min(f64, bool, Message),
    Max(f64, bool, Message),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Unknown {
    Strip,
    Strict,
    Passthrough,
}

#[derive(Clone, Debug)]
enum Kind {
    String(Vec<StringCheck>),
    Number(Vec<NumberCheck>),
    Boolean,
    Any,
    Literal(Js),
    Enum(&'static [&'static str]),
    Object(Vec<(&'static str, Schema)>, Unknown),
    Array {
        item: Box<Schema>,
        exact: Option<(usize, Message)>,
        min: Option<(usize, Message)>,
        max: Option<(usize, Message)>,
    },
    Tuple(Vec<Schema>),
    Record(Box<Schema>),
    Union(Vec<Schema>),
    Optional(Box<Schema>),
    Nullable(Box<Schema>),
    Default(Box<Schema>, Js),
    Catch(Box<Schema>, Js),
    Refine(Box<Schema>, Refine, Message, Vec<Seg>),
    SuperRefine(Box<Schema>, SuperRefine),
}

#[derive(Clone, Debug)]
pub struct Schema(Kind);

/// A parse in Zod's terms. `Dirty` keeps the value so refinements still run.
enum Out {
    Valid(Option<Js>),
    Dirty(Option<Js>),
    Aborted,
}

pub fn string() -> Schema {
    Schema(Kind::String(Vec::new()))
}
pub fn number() -> Schema {
    Schema(Kind::Number(Vec::new()))
}
pub fn boolean() -> Schema {
    Schema(Kind::Boolean)
}
/// `z.any()` and `z.unknown()`.
pub fn any() -> Schema {
    Schema(Kind::Any)
}
pub fn literal(value: impl Into<Js>) -> Schema {
    Schema(Kind::Literal(value.into()))
}
pub fn enumeration(values: &'static [&'static str]) -> Schema {
    Schema(Kind::Enum(values))
}
pub fn object(shape: impl IntoIterator<Item = (&'static str, Schema)>) -> Schema {
    Schema(Kind::Object(shape.into_iter().collect(), Unknown::Strip))
}
pub fn array(item: Schema) -> Schema {
    Schema(Kind::Array {
        item: Box::new(item),
        exact: None,
        min: None,
        max: None,
    })
}
pub fn tuple(items: impl IntoIterator<Item = Schema>) -> Schema {
    Schema(Kind::Tuple(items.into_iter().collect()))
}
/// `z.record(z.string(), value)`.
pub fn record(value: Schema) -> Schema {
    Schema(Kind::Record(Box::new(value)))
}
pub fn union(options: impl IntoIterator<Item = Schema>) -> Schema {
    Schema(Kind::Union(options.into_iter().collect()))
}

/// Limits for strings, numbers and arrays share names in Zod, so they do here.
impl Schema {
    #[expect(
        clippy::cast_precision_loss,
        reason = "limits are small literals, exact in f64"
    )]
    fn limit(mut self, value: usize, message: Message, upper: bool) -> Self {
        match &mut self.0 {
            Kind::String(c) if upper => c.push(StringCheck::Max(value, message)),
            Kind::String(c) => c.push(StringCheck::Min(value, message)),
            Kind::Number(c) if upper => c.push(NumberCheck::Max(value as f64, true, message)),
            Kind::Number(c) => c.push(NumberCheck::Min(value as f64, true, message)),
            Kind::Array { max, .. } if upper => *max = Some((value, message)),
            Kind::Array { min, .. } => *min = Some((value, message)),
            _ => unreachable!("only strings, numbers and arrays have limits"),
        }
        self
    }

    pub fn min(self, value: usize) -> Self {
        self.limit(value, None, false)
    }
    pub fn min_msg(self, value: usize, message: &'static str) -> Self {
        self.limit(value, Some(message), false)
    }
    pub fn max(self, value: usize) -> Self {
        self.limit(value, None, true)
    }
    pub fn max_msg(self, value: usize, message: &'static str) -> Self {
        self.limit(value, Some(message), true)
    }

    fn string_check(mut self, check: StringCheck) -> Self {
        match &mut self.0 {
            Kind::String(c) => c.push(check),
            _ => unreachable!("string check on another type"),
        }
        self
    }

    fn number_check(mut self, check: NumberCheck) -> Self {
        match &mut self.0 {
            Kind::Number(c) => c.push(check),
            _ => unreachable!("number check on another type"),
        }
        self
    }

    pub fn length(mut self, value: usize, message: Message) -> Self {
        if let Kind::Array { exact, .. } = &mut self.0 {
            *exact = Some((value, message));
            return self;
        }
        self.string_check(StringCheck::Length(value, message))
    }
    pub fn regex(self, test: Test, message: Message) -> Self {
        self.string_check(StringCheck::Format("regex", test, message))
    }
    pub fn email(self, message: Message) -> Self {
        self.string_check(StringCheck::Format("email", is_email, message))
    }
    pub fn uuid(self, message: Message) -> Self {
        self.string_check(StringCheck::Format("uuid", is_uuid, message))
    }
    pub fn datetime(self, message: Message) -> Self {
        self.string_check(StringCheck::Format("datetime", is_datetime, message))
    }
    /// `.datetime({ offset: true })`: `Z`, or an offset such as `-05:00`.
    pub fn datetime_with_offset(self) -> Self {
        self.string_check(StringCheck::Format("datetime", is_offset_datetime, None))
    }
    pub fn trim(self) -> Self {
        self.string_check(StringCheck::Trim)
    }
    pub fn lowercase(self) -> Self {
        self.string_check(StringCheck::Lower)
    }
    pub fn uppercase(self) -> Self {
        self.string_check(StringCheck::Upper)
    }

    pub fn int(self) -> Self {
        self.number_check(NumberCheck::Int(None))
    }
    pub fn int_msg(self, message: &'static str) -> Self {
        self.number_check(NumberCheck::Int(Some(message)))
    }
    pub fn at_least(self, value: f64, message: Message) -> Self {
        self.number_check(NumberCheck::Min(value, true, message))
    }
    pub fn at_most(self, value: f64, message: Message) -> Self {
        self.number_check(NumberCheck::Max(value, true, message))
    }
    pub fn positive(self) -> Self {
        self.number_check(NumberCheck::Min(0.0, false, None))
    }
    pub fn nonnegative(self) -> Self {
        self.at_least(0.0, None)
    }

    fn unknown_keys(mut self, mode: Unknown) -> Self {
        match &mut self.0 {
            Kind::Object(_, unknown) => *unknown = mode,
            _ => unreachable!("unknown keys belong to objects"),
        }
        self
    }
    pub fn strict(self) -> Self {
        self.unknown_keys(Unknown::Strict)
    }
    pub fn passthrough(self) -> Self {
        self.unknown_keys(Unknown::Passthrough)
    }
    /// `.partial()`: every key becomes optional.
    pub fn partial(mut self) -> Self {
        if let Kind::Object(shape, _) = &mut self.0 {
            for (_, schema) in shape {
                *schema = schema.clone().optional();
            }
        }
        self
    }

    pub fn optional(self) -> Self {
        Self(Kind::Optional(Box::new(self)))
    }
    pub fn nullable(self) -> Self {
        Self(Kind::Nullable(Box::new(self)))
    }
    pub fn default(self, value: impl Into<Js>) -> Self {
        Self(Kind::Default(Box::new(self), value.into()))
    }
    pub fn catch(self, value: impl Into<Js>) -> Self {
        Self(Kind::Catch(Box::new(self), value.into()))
    }
    pub fn refine(self, test: Refine, message: Message) -> Self {
        Self(Kind::Refine(Box::new(self), test, message, Vec::new()))
    }
    /// `.refine(test, { message, path })`.
    pub fn refine_at(self, test: Refine, message: &'static str, path: &[&str]) -> Self {
        let path = path.iter().map(|p| Seg::from(*p)).collect();
        Self(Kind::Refine(Box::new(self), test, Some(message), path))
    }
    pub fn super_refine(self, check: SuperRefine) -> Self {
        Self(Kind::SuperRefine(Box::new(self), check))
    }

    /// `safeParse(value)` for a value that may be `undefined`. A schema that
    /// accepts `undefined` parses it to `Js::Null`.
    pub fn parse_opt(&self, value: Option<&Js>) -> Result<Js, Vec<Issue>> {
        let mut ctx = Ctx {
            path: Vec::new(),
            issues: Vec::new(),
        };
        match self.run(value, &mut ctx) {
            Out::Valid(v) => Ok(v.unwrap_or(Js::Null)),
            Out::Dirty(_) | Out::Aborted => Err(ctx.issues),
        }
    }

    pub fn parse(&self, value: &Js) -> Result<Js, Vec<Issue>> {
        self.parse_opt(Some(value))
    }

    /// `safeParse(text).success`.
    pub fn accepts(&self, text: &str) -> bool {
        self.parse(&Js::from(text)).is_ok()
    }
}

struct Ctx {
    path: Vec<Seg>,
    issues: Vec<Issue>,
}

fn type_name(value: Option<&Js>) -> &'static str {
    match value {
        None => "undefined",
        Some(Js::Null) => "null",
        Some(Js::Bool(_)) => "boolean",
        Some(Js::Num(n)) if n.is_nan() => "nan",
        Some(Js::Num(_)) => "number",
        Some(Js::Str(_)) => "string",
        Some(Js::Arr(_)) => "array",
        Some(Js::Obj(_)) => "object",
    }
}

impl Ctx {
    fn add(&mut self, data: Vec<(&'static str, Js)>, message: String) {
        self.issues.push(Issue {
            data: data.into_iter().map(|(k, v)| (k, Value::Js(v))).collect(),
            path: self.path.clone(),
            message,
            tail: Tail::PathMessage,
        });
    }

    /// An issue from a check, whose message the schema may have supplied.
    fn add_check(&mut self, data: Vec<(&'static str, Js)>, given: Message, default: String) {
        self.add(data, given.map_or(default, str::to_owned));
        if let Some(issue) = self.issues.last_mut() {
            issue.tail = Tail::MessagePath;
        }
    }

    fn wrong_type(&mut self, expected: &str, value: Option<&Js>) -> Out {
        let received = type_name(value);
        self.add(
            vec![
                ("code", "invalid_type".into()),
                ("expected", expected.into()),
                ("received", received.into()),
            ],
            type_message(expected, received),
        );
        Out::Aborted
    }

    /// `too_small` and `too_big` with their key order and default messages.
    fn size(&mut self, kind: &str, limit: f64, upper: bool, bound: Bound, given: Message) {
        let (code, key) = if upper {
            ("too_big", "maximum")
        } else {
            ("too_small", "minimum")
        };
        let shown = number_to_string(limit);
        let (inclusive, exact) = (bound != Bound::Exclusive, bound == Bound::Exact);
        let message = match (kind, upper) {
            ("number", false) => {
                let how = match bound {
                    Bound::Exact => "exactly equal to ",
                    Bound::Inclusive => "greater than or equal to ",
                    Bound::Exclusive => "greater than ",
                };
                format!("Number must be {how}{shown}")
            }
            ("number", true) => {
                let how = match bound {
                    Bound::Exact => "exactly",
                    Bound::Inclusive => "less than or equal to",
                    Bound::Exclusive => "less than",
                };
                format!("Number must be {how} {shown}")
            }
            _ => {
                let how = match (bound, upper) {
                    (Bound::Exact, _) => "exactly",
                    (_, false) => "at least",
                    (_, true) => "at most",
                };
                let (noun, unit) = if kind == "array" {
                    ("Array", "element(s)")
                } else {
                    ("String", "character(s)")
                };
                format!("{noun} must contain {how} {shown} {unit}")
            }
        };
        self.add_check(
            vec![
                ("code", code.into()),
                (key, limit.into()),
                ("type", kind.into()),
                ("inclusive", inclusive.into()),
                ("exact", exact.into()),
            ],
            given,
            message,
        );
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Bound {
    Inclusive,
    Exclusive,
    Exact,
}

fn type_message(expected: &str, received: &str) -> String {
    if received == "undefined" {
        "Required".to_owned()
    } else {
        format!("Expected {expected}, received {received}")
    }
}

fn settle(dirty: bool, value: Js) -> Out {
    if dirty {
        Out::Dirty(Some(value))
    } else {
        Out::Valid(Some(value))
    }
}

#[expect(clippy::cast_precision_loss, reason = "lengths come from a 50 KB body")]
fn float(n: usize) -> f64 {
    n as f64
}

impl Schema {
    fn run(&self, value: Option<&Js>, ctx: &mut Ctx) -> Out {
        match &self.0 {
            Kind::Any => Out::Valid(value.cloned()),
            Kind::String(checks) => match value {
                Some(Js::Str(s)) => run_string(s, checks, ctx),
                _ => ctx.wrong_type("string", value),
            },
            Kind::Number(checks) => match value {
                Some(Js::Num(n)) if !n.is_nan() => run_number(*n, checks, ctx),
                _ => ctx.wrong_type("number", value),
            },
            Kind::Boolean => match value {
                Some(Js::Bool(b)) => Out::Valid(Some((*b).into())),
                _ => ctx.wrong_type("boolean", value),
            },
            Kind::Literal(expected) => {
                if value == Some(expected) {
                    return Out::Valid(value.cloned());
                }
                let mut data = Vec::new();
                if let Some(v) = value {
                    data.push(("received", v.clone()));
                }
                data.push(("code", "invalid_literal".into()));
                data.push(("expected", expected.clone()));
                let shown = crate::js::stringify_string(expected);
                ctx.add(data, format!("Invalid literal value, expected {shown}"));
                Out::Aborted
            }
            Kind::Enum(options) => run_enum(value, options, ctx),
            Kind::Object(shape, unknown) => match value {
                Some(Js::Obj(o)) => run_object(o, shape, *unknown, ctx),
                _ => ctx.wrong_type("object", value),
            },
            Kind::Array {
                item,
                exact,
                min,
                max,
            } => match value {
                Some(Js::Arr(items)) => {
                    let mut dirty = false;
                    let len = items.len();
                    if let Some((limit, message)) = exact
                        && len != *limit
                    {
                        ctx.size("array", float(*limit), len > *limit, Bound::Exact, *message);
                        dirty = true;
                    }
                    if let Some((limit, message)) = min
                        && len < *limit
                    {
                        ctx.size("array", float(*limit), false, Bound::Inclusive, *message);
                        dirty = true;
                    }
                    if let Some((limit, message)) = max
                        && len > *limit
                    {
                        ctx.size("array", float(*limit), true, Bound::Inclusive, *message);
                        dirty = true;
                    }
                    run_items(items.iter().map(|i| (&**item, i)), dirty, ctx)
                }
                _ => ctx.wrong_type("array", value),
            },
            Kind::Tuple(schemas) => match value {
                Some(Js::Arr(items)) => run_tuple(items, schemas, ctx),
                _ => ctx.wrong_type("array", value),
            },
            Kind::Record(schema) => match value {
                Some(Js::Obj(o)) => {
                    let (mut out, mut dirty, mut aborted) = (Obj::new(), false, false);
                    for (k, v) in o.iter() {
                        ctx.path.push(Seg::Key(k.clone()));
                        let result = schema.run(Some(v), ctx);
                        ctx.path.pop();
                        merge(k, result, &mut out, &mut dirty, &mut aborted);
                    }
                    if aborted {
                        Out::Aborted
                    } else {
                        settle(dirty, Js::Obj(out))
                    }
                }
                _ => ctx.wrong_type("object", value),
            },
            Kind::Union(options) => run_union(value, options, ctx),
            Kind::Optional(inner) => match value {
                None => Out::Valid(None),
                Some(_) => inner.run(value, ctx),
            },
            Kind::Nullable(inner) => match value {
                Some(Js::Null) => Out::Valid(Some(Js::Null)),
                _ => inner.run(value, ctx),
            },
            Kind::Default(inner, default) => inner.run(Some(value.unwrap_or(default)), ctx),
            Kind::Catch(inner, fallback) => {
                let mut own = Ctx {
                    path: ctx.path.clone(),
                    issues: Vec::new(),
                };
                match inner.run(value, &mut own) {
                    Out::Valid(v) => Out::Valid(v),
                    Out::Dirty(_) | Out::Aborted => Out::Valid(Some(fallback.clone())),
                }
            }
            Kind::Refine(inner, test, message, path) => {
                let (value, mut dirty) = match inner.run(value, ctx) {
                    Out::Aborted => return Out::Aborted,
                    Out::Valid(v) => (v, false),
                    Out::Dirty(v) => (v, true),
                };
                if !test(value.as_ref().unwrap_or(&Js::Null)) {
                    ctx.path.extend(path.iter().cloned());
                    ctx.add_check(
                        vec![("code", "custom".into())],
                        *message,
                        "Invalid input".to_owned(),
                    );
                    ctx.path.truncate(ctx.path.len() - path.len());
                    dirty = true;
                }
                if dirty {
                    Out::Dirty(value)
                } else {
                    Out::Valid(value)
                }
            }
            Kind::SuperRefine(inner, check) => {
                let (value, dirty) = match inner.run(value, ctx) {
                    Out::Aborted => return Out::Aborted,
                    Out::Valid(v) => (v, false),
                    Out::Dirty(v) => (v, true),
                };
                let mut found = Vec::new();
                check(value.as_ref().unwrap_or(&Js::Null), &mut found);
                let dirty = dirty || !found.is_empty();
                for mut issue in found {
                    let mut path = ctx.path.clone();
                    path.append(&mut issue.path);
                    issue.path = path;
                    ctx.issues.push(issue);
                }
                if dirty {
                    Out::Dirty(value)
                } else {
                    Out::Valid(value)
                }
            }
        }
    }
}

fn run_string(input: &str, checks: &[StringCheck], ctx: &mut Ctx) -> Out {
    let mut s = input.to_owned();
    let mut dirty = false;
    for check in checks {
        match check {
            StringCheck::Trim => s = trim(&s).to_owned(),
            StringCheck::Lower => s = s.to_lowercase(),
            StringCheck::Upper => s = s.to_uppercase(),
            StringCheck::Min(limit, message) => {
                if utf16_len(&s) < *limit {
                    ctx.size("string", float(*limit), false, Bound::Inclusive, *message);
                    dirty = true;
                }
            }
            StringCheck::Max(limit, message) => {
                if utf16_len(&s) > *limit {
                    ctx.size("string", float(*limit), true, Bound::Inclusive, *message);
                    dirty = true;
                }
            }
            StringCheck::Length(limit, message) => {
                let len = utf16_len(&s);
                if len != *limit {
                    ctx.size(
                        "string",
                        float(*limit),
                        len > *limit,
                        Bound::Exact,
                        *message,
                    );
                    dirty = true;
                }
            }
            StringCheck::Format(name, test, message) => {
                if !test(&s) {
                    let default = if *name == "regex" {
                        "Invalid".to_owned()
                    } else {
                        format!("Invalid {name}")
                    };
                    ctx.add_check(
                        // Zod lists `validation` before `code` for every format,
                        // except `datetime`, which it writes the other way round.
                        if *name == "datetime" {
                            vec![
                                ("code", "invalid_string".into()),
                                ("validation", (*name).into()),
                            ]
                        } else {
                            vec![
                                ("validation", (*name).into()),
                                ("code", "invalid_string".into()),
                            ]
                        },
                        *message,
                        default,
                    );
                    dirty = true;
                }
            }
        }
    }
    settle(dirty, Js::Str(s))
}

fn run_number(n: f64, checks: &[NumberCheck], ctx: &mut Ctx) -> Out {
    let mut dirty = false;
    for check in checks {
        match check {
            NumberCheck::Int(message) => {
                if !n.is_finite() || n.fract() != 0.0 {
                    ctx.add_check(
                        vec![
                            ("code", "invalid_type".into()),
                            ("expected", "integer".into()),
                            ("received", "float".into()),
                        ],
                        *message,
                        type_message("integer", "float"),
                    );
                    dirty = true;
                }
            }
            NumberCheck::Min(limit, inclusive, message) => {
                if n < *limit || (!inclusive && n == *limit) {
                    let bound = if *inclusive {
                        Bound::Inclusive
                    } else {
                        Bound::Exclusive
                    };
                    ctx.size("number", *limit, false, bound, *message);
                    dirty = true;
                }
            }
            NumberCheck::Max(limit, inclusive, message) => {
                if n > *limit || (!inclusive && n == *limit) {
                    let bound = if *inclusive {
                        Bound::Inclusive
                    } else {
                        Bound::Exclusive
                    };
                    ctx.size("number", *limit, true, bound, *message);
                    dirty = true;
                }
            }
        }
    }
    settle(dirty, Js::Num(n))
}

fn run_enum(value: Option<&Js>, options: &[&'static str], ctx: &mut Ctx) -> Out {
    let joined = join_quoted(options, " | ");
    let Some(Js::Str(s)) = value else {
        let received = type_name(value);
        ctx.add(
            vec![
                ("expected", joined.as_str().into()),
                ("received", received.into()),
                ("code", "invalid_type".into()),
            ],
            type_message(&joined, received),
        );
        return Out::Aborted;
    };
    if options.contains(&s.as_str()) {
        return Out::Valid(value.cloned());
    }
    ctx.add(
        vec![
            ("received", s.as_str().into()),
            ("code", "invalid_enum_value".into()),
            (
                "options",
                Js::Arr(options.iter().map(|o| (*o).into()).collect()),
            ),
        ],
        format!("Invalid enum value. Expected {joined}, received '{s}'"),
    );
    Out::Aborted
}

fn merge(key: &str, result: Out, out: &mut Obj, dirty: &mut bool, aborted: &mut bool) {
    match result {
        Out::Aborted => *aborted = true,
        Out::Valid(v) | Out::Dirty(v) if *aborted => drop(v),
        Out::Valid(v) => {
            if let Some(v) = v {
                out.set(key, v);
            }
        }
        Out::Dirty(v) => {
            *dirty = true;
            if let Some(v) = v {
                out.set(key, v);
            }
        }
    }
}

fn run_object(
    input: &Obj,
    shape: &[(&'static str, Schema)],
    unknown: Unknown,
    ctx: &mut Ctx,
) -> Out {
    let (mut out, mut dirty, mut aborted) = (Obj::new(), false, false);
    for (key, schema) in shape {
        ctx.path.push(Seg::from(*key));
        let result = schema.run(input.get(key), ctx);
        ctx.path.pop();
        merge(key, result, &mut out, &mut dirty, &mut aborted);
    }
    if unknown != Unknown::Strip {
        let extra: Vec<(&String, &Js)> = input
            .iter()
            .filter(|(k, _)| !shape.iter().any(|(name, _)| name == k))
            .collect();
        if unknown == Unknown::Passthrough {
            for (k, v) in extra {
                out.set(k.as_str(), v.clone());
            }
        } else if !extra.is_empty() {
            let keys: Vec<&str> = extra.iter().map(|(k, _)| k.as_str()).collect();
            ctx.add(
                vec![
                    ("code", "unrecognized_keys".into()),
                    ("keys", Js::Arr(keys.iter().map(|k| (*k).into()).collect())),
                ],
                format!(
                    "Unrecognized key(s) in object: {}",
                    join_quoted(&keys, ", ")
                ),
            );
            dirty = true;
        }
    }
    if aborted {
        Out::Aborted
    } else {
        settle(dirty, Js::Obj(out))
    }
}

fn run_items<'a>(
    items: impl Iterator<Item = (&'a Schema, &'a Js)>,
    mut dirty: bool,
    ctx: &mut Ctx,
) -> Out {
    let (mut out, mut aborted) = (Vec::new(), false);
    for (i, (schema, item)) in items.enumerate() {
        ctx.path.push(Seg::Index(i));
        let result = schema.run(Some(item), ctx);
        ctx.path.pop();
        match result {
            Out::Aborted => aborted = true,
            Out::Valid(v) => out.push(v.unwrap_or(Js::Null)),
            Out::Dirty(v) => {
                dirty = true;
                out.push(v.unwrap_or(Js::Null));
            }
        }
    }
    if aborted {
        Out::Aborted
    } else {
        settle(dirty, Js::Arr(out))
    }
}

fn run_tuple(items: &[Js], schemas: &[Schema], ctx: &mut Ctx) -> Out {
    let wrong = |ctx: &mut Ctx, upper: bool| {
        let limit = float(schemas.len());
        let (code, key, how) = if upper {
            ("too_big", "maximum", "at most")
        } else {
            ("too_small", "minimum", "at least")
        };
        ctx.add(
            vec![
                ("code", code.into()),
                (key, limit.into()),
                ("inclusive", true.into()),
                ("exact", false.into()),
                ("type", "array".into()),
            ],
            format!(
                "Array must contain {how} {} element(s)",
                number_to_string(limit)
            ),
        );
    };
    if items.len() < schemas.len() {
        wrong(ctx, false);
        return Out::Aborted;
    }
    let too_long = items.len() > schemas.len();
    if too_long {
        wrong(ctx, true);
    }
    run_items(schemas.iter().zip(items), too_long, ctx)
}

fn run_union(value: Option<&Js>, options: &[Schema], ctx: &mut Ctx) -> Out {
    let mut dirty: Option<(Option<Js>, Vec<Issue>)> = None;
    let mut all = Vec::new();
    for option in options {
        let mut own = Ctx {
            path: ctx.path.clone(),
            issues: Vec::new(),
        };
        match option.run(value, &mut own) {
            Out::Valid(v) => return Out::Valid(v),
            Out::Dirty(v) if dirty.is_none() => dirty = Some((v, own.issues.clone())),
            Out::Dirty(_) | Out::Aborted => {}
        }
        if !own.issues.is_empty() {
            all.push(own.issues);
        }
    }
    if let Some((value, issues)) = dirty {
        ctx.issues.extend(issues);
        return Out::Dirty(value);
    }
    ctx.issues.push(Issue {
        data: vec![
            ("code", Value::Js("invalid_union".into())),
            ("unionErrors", Value::Unions(all)),
        ],
        path: ctx.path.clone(),
        message: "Invalid input".to_owned(),
        tail: Tail::PathMessage,
    });
    Out::Aborted
}

/// Zod's `emailRegex`, which needs look-ahead.
fn is_email(s: &str) -> bool {
    let Some((local, domain)) = s.rsplit_once('@') else {
        return false;
    };
    let word = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'-');
    if s.starts_with('.') || s.contains("..") {
        return false;
    }
    let bytes = local.as_bytes();
    let Some((last, rest)) = bytes.split_last() else {
        return false;
    };
    if !word(*last) || !rest.iter().all(|b| word(*b) || matches!(b, b'\'' | b'.')) {
        return false;
    }
    let mut labels: Vec<&str> = domain.split('.').collect();
    let Some(top) = labels.pop() else {
        return false;
    };
    top.len() >= 2
        && top.bytes().all(|b| b.is_ascii_alphabetic())
        && !labels.is_empty()
        && labels.iter().all(|l| {
            l.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

pub fn is_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

fn is_offset_datetime(s: &str) -> bool {
    split_offset(s).is_some_and(|(local, _)| is_datetime(&format!("{local}Z")))
}

/// `2026-01-02T03:04-05:30` is its local part and -330 minutes.
pub fn split_offset(s: &str) -> Option<(&str, i64)> {
    if let Some(local) = s.strip_suffix('Z') {
        return Some((local, 0));
    }
    let at = s.rfind(['+', '-'])?;
    let (local, offset) = (&s[..at], &s[at + 1..]);
    let (hours, minutes) = match offset.len() {
        5 if offset.as_bytes()[2] == b':' => (&offset[..2], &offset[3..]),
        4 => (offset.get(..2)?, &offset[2..]),
        _ => return None,
    };
    let number = |t: &str| {
        t.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| t.parse::<i64>().ok())?
    };
    let minutes = number(hours)? * 60 + number(minutes)?;
    Some((
        local,
        if s.as_bytes()[at] == b'-' {
            -minutes
        } else {
            minutes
        },
    ))
}

/// `z.string().datetime()`: UTC with `Z`, any fraction, seconds optional.
fn is_datetime(s: &str) -> bool {
    let Some((date, time)) = s.strip_suffix('Z').and_then(|r| r.split_once('T')) else {
        return false;
    };
    let digits = |t: &str, n: usize| {
        (t.len() == n && t.bytes().all(|b| b.is_ascii_digit())).then(|| t.parse::<u32>().ok())?
    };
    let d: Vec<&str> = date.split('-').collect();
    let [y, m, day] = d[..] else { return false };
    let (Some(y), Some(m), Some(day)) = (digits(y, 4), digits(m, 2), digits(day, 2)) else {
        return false;
    };
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    if day == 0 || day > days {
        return false;
    }
    let t: Vec<&str> = time.splitn(3, ':').collect();
    let (Some(h), Some(min)) = (
        t.first().and_then(|v| digits(v, 2)),
        t.get(1).and_then(|v| digits(v, 2)),
    ) else {
        return false;
    };
    let seconds = match t.get(2) {
        None => true,
        Some(sec) => {
            let (whole, fraction) = sec
                .split_once('.')
                .map_or((*sec, None), |(w, f)| (w, Some(f)));
            digits(whole, 2).is_some_and(|v| v < 60)
                && fraction.is_none_or(|f| !f.is_empty() && f.bytes().all(|b| b.is_ascii_digit()))
        }
    };
    h < 24 && min < 60 && seconds
}
