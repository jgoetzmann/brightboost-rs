//! `--name value`, `--flag` and words.
use std::collections::BTreeMap;

use brightboost_parity::Result;

#[derive(Debug, Default)]
pub struct Args {
    pub words: Vec<String>,
    options: BTreeMap<String, String>,
}

/// Options that stand alone; every other one takes a value.
const FLAGS: [&str; 16] = [
    "plant",
    "every",
    "write",
    "list",
    "write-statements",
    "shuffle",
    "pooler",
    "all",
    "show",
    "reset",
    "fixtures",
    "e2e",
    "repair",
    "commit",
    "forget",
    "types",
];

impl Args {
    pub fn parse(raw: impl IntoIterator<Item = String>, known: &[&str]) -> Result<Self> {
        let mut out = Self::default();
        let mut raw = raw.into_iter();
        while let Some(arg) = raw.next() {
            let Some(name) = arg.strip_prefix("--") else {
                out.words.push(arg);
                continue;
            };
            let (name, inline) = match name.split_once('=') {
                Some((n, v)) => (n, Some(v.to_owned())),
                None => (name, None),
            };
            if !known.contains(&name) {
                return Err(
                    format!("unknown option --{name}; known: --{}", known.join(", --")).into(),
                );
            }
            let stands_alone = FLAGS.contains(&name);
            let value = match inline {
                // `--reset=false` must not empty a database.
                Some(_) if stands_alone => {
                    return Err(format!("--{name} takes no value: leave it out to say no").into());
                }
                Some(v) => v,
                None if stands_alone => String::new(),
                None => raw
                    .next()
                    .ok_or_else(|| format!("--{name} needs a value"))?,
            };
            out.options.insert(name.to_owned(), value);
        }
        Ok(out)
    }

    pub fn has(&self, name: &str) -> bool {
        self.options.contains_key(name)
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.options.get(name).map(String::as_str)
    }

    /// The option, or the environment variable, or the default.
    pub fn or_env(&self, name: &str, variable: &str, default: &str) -> String {
        self.get(name)
            .map(str::to_owned)
            .or_else(|| std::env::var(variable).ok())
            .unwrap_or_else(|| default.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_and_incomplete_options_are_refused() {
        let parse = |a: &[&str]| Args::parse(a.iter().map(|s| (*s).to_owned()), &["left", "list"]);
        let args = parse(&["read", "--left", "node", "--list"]).unwrap();
        assert_eq!(
            (args.words[0].as_str(), args.get("left")),
            ("read", Some("node"))
        );
        assert!(args.has("list"));
        assert!(parse(&["--lfet", "node"]).is_err());
        assert!(parse(&["--left"]).is_err());
    }

    #[test]
    fn an_option_that_stands_alone_takes_no_value() {
        for flag in FLAGS {
            assert!(
                Args::parse([format!("--{flag}")], &[flag])
                    .unwrap()
                    .has(flag)
            );
            for value in ["false", "true", ""] {
                let said = Args::parse([format!("--{flag}={value}")], &[flag]).unwrap_err();
                assert!(said.to_string().contains("takes no value"), "{said}");
            }
        }
    }
}
