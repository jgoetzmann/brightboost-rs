//! `--types`: the TypeScript compiler judges each answer of a run by the type that `src/types/api.ts` gives it.
//!
//! An answer is written as a literal, so a key that is missing, one too many, and a `null` where none may be are all
//! errors. What stands between them and a check that never fails are answers that are wrong on purpose: the compiler
//! reports a planted fault that is none.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    process::Command,
};

use brightboost_parity::{Result, ledger::node_binary};

const TYPES: &str = "src/types/api.ts";
const FOLDER: &str = "target/parity/types";
const FILE: &str = "answers.ts";
/// The compiler of the Node server, which is there whenever something is compared with it.
const COMPILER: &str = "backend/node_modules/typescript/lib/tsc.js";
/// Nothing of the packages around it, which have types for the page and for Node.
const CONFIG: &str = r#"{
  "compilerOptions": {
    "noEmit": true,
    "strict": true,
    "exactOptionalPropertyTypes": true,
    "target": "ES2022",
    "module": "ESNext",
    "types": []
  },
  "files": ["answers.ts"]
}
"#;
const SHOWN: usize = 40;
/// Enough of an answer to find it.
const SHOWN_ANSWER: usize = 300;

/// An answer with something wrong in it that the compiler must see. `T` is its type.
const PLANTS: [(&str, &str, &str); 3] = [
    ("a key is missing", "", "T & { planted: number }"),
    ("a key too many", "\"planted\":1,", "T"),
    ("another type", "", "{ [Key in keyof T]: Date }"),
];

/// JSON as an answer to a route, and a request that got it.
type Answers = BTreeMap<(String, String), String>;

/// The file for the compiler. Line `n` of it is about answer `n`; the planted ones come after them.
fn program(answers: &Answers) -> String {
    let mut out = String::new();
    for (route, json) in answers.keys() {
        out.push_str(&format!("void ({json} satisfies Answers[{route:?}]);\n"));
    }
    out.push_str("import type { Answers } from \"./api\";\n");
    // A list or an empty object would have no key to spoil.
    let object = answers.keys().find(|(_, json)| json.starts_with("{\""));
    for (_, key, kind) in PLANTS {
        if let Some((route, json)) = object {
            let kind = kind.replace('T', &format!("Answers[{route:?}]"));
            out.push_str("// @ts-expect-error planted\n");
            out.push_str(&format!("void ({{{key}{} satisfies {kind});\n", &json[1..]));
        }
    }
    out
}

/// `answers.ts(12,7): error TS2322: …` is about line 12; the lines after it that start with a blank go on.
fn complaints(said: &str) -> Vec<(usize, String)> {
    let mut found: Vec<(usize, String)> = Vec::new();
    for line in said.lines().filter(|l| !l.trim().is_empty()) {
        let at = line.split_once(FILE).and_then(|(_, rest)| {
            let (place, what) = rest.strip_prefix('(')?.split_once("): ")?;
            Some((place.split(',').next()?.parse().ok()?, what.to_owned()))
        });
        match (at, found.last_mut()) {
            (Some(at), _) => found.push(at),
            (None, Some((_, what))) => what.push_str(&format!("\n    {}", line.trim())),
            (None, None) => found.push((0, line.to_owned())),
        }
    }
    found
}

/// What is wrong, in words: a type that an answer does not have, or a fault nobody saw.
fn read(said: &str, answers: &Answers) -> Vec<String> {
    let all: Vec<_> = answers.iter().collect();
    let explain = |(line, what): (usize, String)| {
        let answer = line.checked_sub(1).and_then(|n| all.get(n));
        match answer {
            Some(((route, json), at)) => {
                let start: String = json.chars().take(SHOWN_ANSWER).collect();
                format!("{route}, {at}:\n    {what}\n    {start}")
            }
            None => format!("line {line} of {FOLDER}/{FILE}: {what}"),
        }
    };
    complaints(said).into_iter().map(explain).collect()
}

/// The routes that `src/types/api.ts` describes.
fn described(types: &str) -> BTreeSet<&str> {
    let map = types.split("export interface Answers {").nth(1);
    let map = map.and_then(|rest| rest.split("\n}").next());
    let keys = map.unwrap_or_default().lines();
    keys.filter_map(|l| {
        l.strip_prefix("  \"")?
            .split_once("\":")
            .map(|(key, _)| key)
    })
    .collect()
}

/// Whether every answer has its type and, after the whole corpus, every type an answer.
pub fn judge(root: &Path, node_root: &Path, answers: &Answers, whole: bool) -> Result<bool> {
    if answers.is_empty() {
        return Err("no answer to judge".into());
    }
    let folder = root.join(FOLDER);
    fs::create_dir_all(&folder)?;
    let types = fs::read_to_string(root.join(TYPES)).map_err(|e| format!("{TYPES}: {e}"))?;
    fs::write(folder.join("api.ts"), &types)?;
    fs::write(folder.join(FILE), program(answers))?;
    fs::write(folder.join("tsconfig.json"), CONFIG)?;
    let compiler = node_root.join(COMPILER);
    if !compiler.exists() {
        return Err(format!("no TypeScript compiler at {}", compiler.display()).into());
    }
    let done = Command::new(node_binary()?)
        .arg(compiler)
        .args(["--pretty", "false", "--project"])
        .arg(&folder)
        .current_dir(&folder)
        .output()?;
    let said = String::from_utf8_lossy(&done.stdout);
    let mut wrong = read(&said, answers);
    if wrong.is_empty() && !done.status.success() {
        return Err(format!("the compiler: {}", String::from_utf8_lossy(&done.stderr)).into());
    }
    let judged: BTreeSet<&str> = answers.keys().map(|(route, _)| route.as_str()).collect();
    if whole {
        let missing = described(&types)
            .into_iter()
            .filter(|r| !judged.contains(r));
        wrong.extend(missing.map(|route| format!("{route}: no answer in the corpus has its type")));
    }
    for one in wrong.iter().take(SHOWN) {
        println!("{one}\n");
    }
    println!(
        "{} answers of {} routes against {TYPES}, {} wrong",
        answers.len(),
        judged.len(),
        wrong.len()
    );
    Ok(wrong.is_empty())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    const ROUTE: &str = "GET /api/thing";

    fn answers(all: &[&str]) -> Answers {
        let named = all.iter().map(|json| {
            let key = (ROUTE.to_owned(), (*json).to_owned());
            (key, format!("things/{json}"))
        });
        named.collect()
    }

    /// A small file of types, and what a compiler says of answers to its one route.
    fn judged(thing: &str, all: &[&str], whole: bool) -> Result<bool> {
        let node_root = std::env::var_os("BB_NODE_ROOT").map_or_else(
            || crate::root().unwrap().join("target/node-final"),
            PathBuf::from,
        );
        let name = format!("types-{}-{}", std::process::id(), all.len());
        let root = std::env::temp_dir().join(name);
        fs::create_dir_all(root.join("src/types"))?;
        fs::write(
            root.join(TYPES),
            format!(
                "export interface Answers {{\n  \"{ROUTE}\": {thing};\n  \"GET /api/other\": number;\n}}\n"
            ),
        )?;
        let good = judge(&root, &node_root, &answers(all), whole);
        fs::remove_dir_all(&root)?;
        good
    }

    /// The planted wrong types: each must be reported, and the right one must not.
    #[test]
    #[ignore = "needs Node 20 and the Node server's packages (`cargo bright node`); parity.yml runs it"]
    fn a_type_that_an_answer_does_not_have_is_reported() {
        const ANSWER: &str = r#"{"id":"a","score":null}"#;
        const RIGHT: &str = "{ id: string; score: number | null; note?: string }";
        assert!(judged(RIGHT, &[ANSWER], false).unwrap());
        assert!(
            !judged(RIGHT, &[ANSWER], true).unwrap(),
            "one has no answer"
        );
        for wrong in [
            "{ id: string; score: number }",
            "{ id: number; score: number | null }",
            "{ id: string }",
            "{ id: string; score: number | null; more: string }",
            "{ id: \"b\"; score: number | null }",
            "Array<{ id: string; score: number | null }>",
        ] {
            assert!(!judged(wrong, &[ANSWER], false).unwrap(), "{wrong}");
        }
        // `unknown` takes everything, so the faults planted in every run are not seen, and that is one.
        assert!(!judged("unknown", &[ANSWER], false).unwrap());
    }

    #[test]
    fn a_complaint_names_the_route_and_the_request() {
        let answers = answers(&["1", "2"]);
        let said = "answers.ts(2,7): error TS2322: Type 'number' is not\n  a string.\n\
                    answers.ts(5,1): error TS2578: Unused '@ts-expect-error' directive.\n";
        let wrong = read(said, &answers);
        assert_eq!(wrong.len(), 2);
        assert!(
            wrong[0].starts_with("GET /api/thing, things/2:\n"),
            "{wrong:?}"
        );
        assert!(wrong[0].contains("a string."), "{wrong:?}");
        assert!(wrong[1].contains("line 5"), "{wrong:?}");
        assert!(read("", &answers).is_empty());
    }

    #[test]
    fn every_route_of_the_file_is_known() {
        let file = "export interface Answers {\n  \"GET /a\": A;\n  \"GET /b\":\n    | A\n    | B;\n}\n\nexport type A = {\n  \"x\": 1;\n};\n";
        let known: Vec<_> = described(file).into_iter().collect();
        assert_eq!(known, ["GET /a", "GET /b"]);
    }
}
