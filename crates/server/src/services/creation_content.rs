//! `backend/src/services/creationContentSerializer.ts`: only the fields a
//! creation's type owns leave the server, whatever its row holds.

use crate::js::{Js, Obj};

enum Shape {
    /// Text, a finite number, a boolean or null.
    Leaf,
    Fields(&'static [(&'static str, Shape)]),
    Each(&'static Shape),
}
use Shape::{Each, Fields, Leaf};

const NOTE: Shape = Fields(&[("t", Leaf), ("soundId", Leaf)]);

fn shape(kind: &str) -> Option<&'static Shape> {
    Some(match kind {
        "coach_card" => &Fields(&[
            ("v", Leaf),
            ("band", Leaf),
            ("event", Leaf),
            ("power", Leaf),
            ("setting", Leaf),
            ("thought", Leaf),
        ]),
        "gear_pair" => &Fields(&[
            ("v", Leaf),
            ("band", Leaf),
            ("drive", Leaf),
            ("goal", Leaf),
            ("fault", Leaf),
            ("fix", Leaf),
        ]),
        "data_dash_challenge" => &Fields(&[
            ("v", Leaf),
            ("cardIds", Each(&Leaf)),
            ("sortRule", Leaf),
            ("inferRule", Leaf),
        ]),
        "race_track" => &Fields(&[
            ("v", Leaf),
            ("name", Leaf),
            ("grid", Fields(&[("w", Leaf), ("h", Leaf)])),
            (
                "pieces",
                Each(&Fields(&[
                    ("x", Leaf),
                    ("y", Leaf),
                    ("type", Leaf),
                    ("rot", Leaf),
                ])),
            ),
        ]),
        "sound_duet" => &Fields(&[
            ("v", Leaf),
            ("name", Leaf),
            ("band", Leaf),
            ("pulses", Leaf),
            (
                "layers",
                Fields(&[("lead", Each(&NOTE)), ("partner", Each(&NOTE))]),
            ),
            ("spots", Each(&Leaf)),
            ("coverPose", Leaf),
        ]),
        _ => return None,
    })
}

fn keep(value: &Js, shape: &Shape) -> Option<Js> {
    match (shape, value) {
        (Leaf, Js::Num(n)) => n.is_finite().then_some(Js::Num(*n)),
        (Leaf, Js::Null | Js::Bool(_) | Js::Str(_)) => Some(value.clone()),
        (Each(item), Js::Arr(items)) => {
            let items = items.iter().filter_map(|value| keep(value, item));
            Some(Js::Arr(items.collect()))
        }
        (Fields(fields), Js::Obj(object)) => {
            let fields = fields
                .iter()
                .filter_map(|(key, shape)| Some((*key, keep(object.get(key)?, shape)?)));
            Some(Js::Obj(fields.collect::<Obj>()))
        }
        _ => None,
    }
}

/// `None` for an unknown type and for content that is not an object.
pub fn project(kind: &str, content: &Js) -> Option<Js> {
    keep(content, shape(kind)?)
}

#[cfg(test)]
mod tests {
    use super::project;
    use crate::js::{parse, stringify_string};

    #[test]
    fn fields_a_type_does_not_own_are_dropped() {
        let kept = |kind: &str, text: &str| {
            let content = parse(text).expect("valid JSON");
            project(kind, &content).map(|kept| stringify_string(&kept))
        };
        assert_eq!(
            kept(
                "race_track",
                r#"{"email":"x@y.z","name":{"a":1},"pieces":[{"y":2,"x":1,"who":"me"},7],"v":1}"#
            )
            .as_deref(),
            Some(r#"{"v":1,"pieces":[{"x":1,"y":2}]}"#)
        );
        assert_eq!(kept("race_track", "[1]"), None);
        assert_eq!(kept("great_work_machine", "{}"), None);
    }
}
