//! `req.query`: what qs 6.14 with `allowPrototypes` parses and the HTTP
//! parameter pollution guard then flattens to one value per name.

use std::borrow::Cow;

use indexmap::IndexMap;

use crate::js::{Js, Obj, decode_uri_component};

/// qs reads this many `&` parts and drops the rest.
const MAX_PARTS: usize = 1000;
/// Longer lists, and `a[21]`, become objects.
const MAX_LIST: usize = 20;
/// Brackets deeper than this stay text in the last key.
const MAX_DEPTH: usize = 5;

#[derive(Clone, Debug)]
enum Val {
    Str(String),
    True,
    /// `None` is a hole: `a[1]=x` leaves index 0 empty.
    List(Vec<Option<Self>>),
    Map(IndexMap<String, Self>),
    /// A list that outgrew [`MAX_LIST`]: an object that still counts up.
    Long(Vec<Self>),
}

pub fn parse(query: &str) -> Obj {
    let mut out = Obj::new();
    if query.is_empty() {
        return out;
    }
    let mut root: Map = IndexMap::new();
    for (key, value) in values(query) {
        if let Some(object) = nest(&key, value) {
            merge_into(&mut root, object);
        }
    }
    for (key, value) in root {
        let value = match value {
            Val::List(items) => items.into_iter().flatten().next_back().map(js),
            other => Some(js(other)),
        };
        if let Some(value) = value {
            out.set(key, value);
        }
    }
    out
}

type Map = IndexMap<String, Val>;

fn js(value: Val) -> Js {
    match value {
        Val::Str(s) => Js::Str(s),
        Val::True => Js::Bool(true),
        Val::List(items) => Js::Arr(items.into_iter().flatten().map(js).collect()),
        Val::Long(items) => entries(
            items
                .into_iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v)),
        ),
        Val::Map(map) => entries(map.into_iter()),
    }
}

fn entries(items: impl Iterator<Item = (String, Val)>) -> Js {
    let mut out = Obj::new();
    for (k, v) in items {
        out.set(k, js(v));
    }
    Js::Obj(out)
}

fn decode(text: &str) -> String {
    let spaced = text.replace('+', " ");
    match decode_uri_component(&spaced) {
        Some(Cow::Owned(s)) => s,
        _ => spaced,
    }
}

fn values(query: &str) -> Map {
    let clean = replace_brackets(query);
    let mut out = Map::new();
    for part in clean.split('&').take(MAX_PARTS) {
        let equals = part.find("]=").map(|i| i + 1).or_else(|| part.find('='));
        let (key, value) = match equals {
            None => (decode(part), String::new()),
            Some(i) => (decode(&part[..i]), decode(&part[i + 1..])),
        };
        let value = Val::Str(value);
        let value = match out.shift_remove_full(&key) {
            None => {
                out.insert(key, value);
                continue;
            }
            Some((at, _, old)) => (at, combine(old, value)),
        };
        out.shift_insert(value.0, key, value.1);
    }
    out
}

fn replace_brackets(query: &str) -> String {
    let mut out = String::with_capacity(query.len());
    let mut rest = query;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let (bracket, len) = match rest.as_bytes().get(i + 1..i + 3) {
            Some(b"5B" | b"5b") => ("[", 3),
            Some(b"5D" | b"5d") => ("]", 3),
            _ => ("%", 1),
        };
        out.push_str(bracket);
        rest = &rest[i + len..];
    }
    out.push_str(rest);
    out
}

fn combine(a: Val, b: Val) -> Val {
    let mut items = match a {
        Val::Long(mut items) => {
            items.push(b);
            return Val::Long(items);
        }
        Val::List(items) => items,
        other => vec![Some(other)],
    };
    match b {
        Val::List(more) => items.extend(more),
        other => items.push(Some(other)),
    }
    if items.len() > MAX_LIST {
        return Val::Long(items.into_iter().flatten().collect());
    }
    Val::List(items)
}

/// The next `[…]` without a bracket inside, from `at`.
fn bracket(key: &str, at: usize) -> Option<(usize, usize)> {
    let mut open = None;
    for (i, c) in key[at..].char_indices() {
        match c {
            '[' => open = Some(at + i),
            ']' => {
                if let Some(start) = open {
                    return Some((start, at + i + 1));
                }
            }
            _ => {}
        }
    }
    None
}

/// `a[b][]=v` becomes `{ a: { b: [v] } }`.
fn nest(key: &str, value: Val) -> Option<Val> {
    if key.is_empty() {
        return None;
    }
    let mut chain: Vec<Cow<'_, str>> = Vec::new();
    let mut depth = 0;
    let mut found = bracket(key, 0);
    let parent = found.map_or(key, |(start, _)| &key[..start]);
    if !parent.is_empty() {
        chain.push(parent.into());
    }
    while let Some((start, end)) = found {
        if depth == MAX_DEPTH {
            chain.push(format!("[{}]", &key[start..]).into());
            break;
        }
        depth += 1;
        chain.push(key[start..end].into());
        found = bracket(key, end);
    }
    let mut leaf = value;
    for root in chain.iter().rev() {
        leaf = wrap(root, leaf);
    }
    Some(leaf)
}

fn wrap(root: &str, leaf: Val) -> Val {
    if root == "[]" {
        return match leaf {
            Val::Long(_) => leaf,
            leaf => combine(Val::List(Vec::new()), leaf),
        };
    }
    let name = root
        .strip_prefix('[')
        .and_then(|r| r.strip_suffix(']'))
        .unwrap_or(root);
    if name != root
        && let Ok(index) = name.parse::<usize>()
        && index.to_string() == name
        && index <= MAX_LIST
    {
        let mut items = vec![None; index];
        items.push(Some(leaf));
        return Val::List(items);
    }
    let mut map = Map::new();
    if name != "__proto__" {
        map.insert(name.to_owned(), leaf);
    }
    Val::Map(map)
}

fn into_map(value: Val) -> Map {
    match value {
        Val::Map(map) => map,
        Val::List(items) => items
            .into_iter()
            .enumerate()
            .filter_map(|(i, v)| Some((i.to_string(), v?)))
            .collect(),
        Val::Long(items) => items
            .into_iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        Val::Str(_) | Val::True => Map::new(),
    }
}

fn merge_into(target: &mut Map, source: Val) {
    for (key, value) in into_map(source) {
        match target.get_mut(&key) {
            Some(slot) => {
                let old = std::mem::replace(slot, Val::True);
                *slot = merge(old, value);
            }
            None => {
                target.insert(key, value);
            }
        }
    }
}

fn merge(target: Val, source: Val) -> Val {
    let falsy = |v: &Val| matches!(v, Val::Str(s) if s.is_empty());
    if falsy(&source) {
        return target;
    }
    match (target, source) {
        (Val::List(mut items), source @ (Val::Str(_) | Val::True)) => {
            items.push(Some(source));
            Val::List(items)
        }
        (Val::Long(mut items), source @ (Val::Str(_) | Val::True)) => {
            items.push(source);
            Val::Long(items)
        }
        (Val::Map(mut map), Val::Str(name)) => {
            map.insert(name, Val::True);
            Val::Map(map)
        }
        (target @ (Val::Str(_) | Val::True), source) => {
            let mut items = vec![Some(target)];
            match source {
                Val::Long(more) => {
                    let mut all: Vec<Val> = items.into_iter().flatten().collect();
                    all.extend(more);
                    return Val::Long(all);
                }
                Val::List(more) => items.extend(more),
                other => items.push(Some(other)),
            }
            Val::List(items)
        }
        (Val::List(mut items), Val::List(more)) => {
            for (i, item) in more.into_iter().enumerate() {
                let Some(item) = item else { continue };
                if items.len() <= i {
                    items.resize(i + 1, None);
                }
                let object = |v: &Val| !matches!(v, Val::Str(_) | Val::True);
                match items[i].take() {
                    None => items[i] = Some(item),
                    Some(old) if object(&old) && object(&item) => {
                        items[i] = Some(merge(old, item));
                    }
                    Some(old) => {
                        items[i] = Some(old);
                        items.push(Some(item));
                    }
                }
            }
            Val::List(items)
        }
        (target, source) => {
            let mut map = into_map(target);
            merge_into(&mut map, source);
            Val::Map(map)
        }
    }
}
