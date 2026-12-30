//! A whole database as text that two runs of the same job agree on: one line a row, with every value a
//! run makes itself replaced by what it stands for. An id becomes the row it names, a time how long
//! before the run it was, a hash the password it belongs to. A value that is not what it should be, such
//! as an id from before the run or the hash of another password, stays as it is, and so differs.
use std::collections::{BTreeMap, HashMap};

use serde_json::{Map, Value};
use sqlx::{AssertSqlSafe, Connection as _, PgConnection};

use crate::{
    Result,
    canon::{normalise_pg_times, parse_ms, sha256},
    rows::with_json_nulls,
};

/// Tables whose rows others name, each after those it names itself, and the columns that say which row it
/// is. The first column that is not null decides where one is optional.
const NAMED: [(&str, &[&str]); 14] = [
    ("User", &["email|name"]),
    ("Course", &["joinCode"]),
    ("Module", &["slug"]),
    ("Unit", &["moduleId", "title"]),
    ("Lesson", &["unitId", "title"]),
    ("Activity", &["lessonId", "order"]),
    ("ModuleFamily", &["key"]),
    ("ModuleVariant", &["familyId", "band", "version"]),
    ("Ability", &["name"]),
    ("PathwayCohort", &["joinCode"]),
    ("Avatar", &["studentId"]),
    ("Progress", &["studentId", "activityId"]),
    ("Creation", &["authorId", "title"]),
    ("Experiment", &["slug"]),
];
/// What the migrations keep for themselves.
const LEDGERS: [&str; 2] = ["_prisma_migrations", "_sqlx_migrations"];
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// Prisma and Postgres each round to a millisecond on their own.
const SLACK_MS: i64 = 1;
/// Longer texts are lessons. Their hash says as much, in a line that can be read.
const LONG: usize = 160;
const SHOWN: usize = 40;
const HASH_SHOWN: usize = 16;

/// What the caller knows about the run.
pub struct Run<'a> {
    pub from_ms: i64,
    pub to_ms: i64,
    /// The password each user has, by email.
    pub passwords: &'a HashMap<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    /// As a query without `ORDER BY` finds them.
    Stored,
    Sorted,
}

pub async fn snapshot(url: &str, run: &Run<'_>, order: Order) -> Result<Vec<String>> {
    let mut db = PgConnection::connect(url).await?;
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT relname::text FROM pg_class
         WHERE relnamespace = 'public'::regnamespace AND relkind = 'r' ORDER BY relname",
    )
    .fetch_all(&mut db)
    .await?;
    let mut rows: BTreeMap<String, Vec<Map<String, Value>>> = BTreeMap::new();
    for table in tables
        .into_iter()
        .filter(|t| !LEDGERS.contains(&t.as_str()))
    {
        let query =
            format!(r#"SELECT row_to_json(t)::text, t::text FROM "{table}" t ORDER BY t.ctid"#);
        let found: Vec<(String, String)> = sqlx::query_as(AssertSqlSafe(query))
            .fetch_all(&mut db)
            .await?;
        let parsed = found
            .iter()
            .map(|(row, exact)| with_json_nulls(row, exact))
            .map(|row| Ok(serde_json::from_str(&normalise_pg_times(&row?))?));
        rows.insert(table, parsed.collect::<Result<_>>()?);
    }
    db.close().await?;
    let mut names = Names {
        run,
        of: HashMap::new(),
        hashes: HashMap::new(),
    };
    for (table, columns) in NAMED {
        for row in rows.get(table).into_iter().flatten() {
            names.learn(table, columns, row);
        }
    }
    let mut lines = Vec::new();
    for (table, rows) in &rows {
        let mut of_table = Vec::new();
        for row in rows {
            of_table.push(format!("{table} {}", names.line(row)));
        }
        if order == Order::Sorted {
            of_table.sort();
        }
        lines.append(&mut of_table);
    }
    Ok(lines)
}

struct Names<'a> {
    run: &'a Run<'a>,
    of: HashMap<String, String>,
    /// Checking one takes tens of milliseconds, and users can share one.
    hashes: HashMap<(String, String), bool>,
}

impl Names<'_> {
    fn is_of_the_run(&self, ms: i64) -> bool {
        (self.run.from_ms - SLACK_MS..=self.run.to_ms + SLACK_MS).contains(&ms)
    }

    /// Whether a run could have made this id: Prisma's hold the time in base 36.
    fn is_new_id(&self, text: &str) -> bool {
        text.len() == 25
            && text.starts_with('c')
            && text
                .bytes()
                .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
            && i64::from_str_radix(&text[1..9], 36).is_ok_and(|ms| self.is_of_the_run(ms))
    }

    fn learn(&mut self, table: &str, columns: &[&str], row: &Map<String, Value>) {
        let Some(id) = row.get("id").and_then(Value::as_str) else {
            return;
        };
        if !self.is_new_id(id) {
            return;
        }
        let parts: Vec<String> = columns
            .iter()
            .map(|either| {
                let value = either
                    .split('|')
                    .filter_map(|column| row.get(column))
                    .find(|value| !value.is_null());
                self.value("", value.unwrap_or(&Value::Null), row)
            })
            .collect();
        let name = format!("<{table} {}>", parts.join(" "));
        let twins = self
            .of
            .values()
            .filter(|known| known.starts_with(&name))
            .count();
        let name = if twins == 0 {
            name
        } else {
            format!("{name}#{}", twins + 1)
        };
        self.of.insert(id.to_owned(), name);
    }

    /// Every column that is not null, in alphabetical order.
    fn line(&mut self, row: &Map<String, Value>) -> String {
        let columns: Vec<String> = row
            .iter()
            .filter(|(_, value)| !value.is_null())
            .map(|(column, value)| format!("{column}={}", self.value(column, value, row)))
            .collect();
        columns.join(" ")
    }

    fn value(&mut self, column: &str, value: &Value, row: &Map<String, Value>) -> String {
        let Value::String(text) = value else {
            // JSON columns can name rows as well.
            let mut text = value.to_string();
            for (id, name) in &self.of {
                text = text.replace(id, name);
            }
            return text;
        };
        if let Some(name) = self.of.get(text) {
            return name.clone();
        }
        if self.is_new_id(text) {
            return "<id>".to_owned();
        }
        if text.starts_with("$2") {
            return self.hash(text, row);
        }
        if let Some(ago) = parse_ms(text).and_then(|ms| self.ago(ms)) {
            return ago;
        }
        if column == "date"
            && parse_ms(&format!("{text}T00:00:00.000Z"))
                .is_some_and(|ms| ms.div_euclid(DAY_MS) == self.run.to_ms.div_euclid(DAY_MS))
        {
            return "<today>".to_owned();
        }
        if text.chars().count() > LONG {
            let start: String = text.chars().take(SHOWN).collect();
            return format!("{start:?}… sha256 {}", &sha256(text)[..HASH_SHOWN]);
        }
        format!("{text:?}")
    }

    fn ago(&self, ms: i64) -> Option<String> {
        let days = (self.run.to_ms + SLACK_MS - ms).div_euclid(DAY_MS);
        self.is_of_the_run(ms + days * DAY_MS).then(|| match days {
            0 => "<now>".to_owned(),
            days => format!("<{days} days ago>"),
        })
    }

    fn hash(&mut self, hash: &str, row: &Map<String, Value>) -> String {
        let email = row.get("email").and_then(Value::as_str).unwrap_or_default();
        let Some(password) = self.run.passwords.get(email) else {
            return hash.to_owned();
        };
        let key = (hash.to_owned(), password.clone());
        let is_right = *self.hashes.entry(key).or_insert_with(|| {
            hash.get(4..7) == Some("10$") && bcrypt::verify(password, hash).unwrap_or(false)
        });
        if is_right {
            format!("<bcrypt of {password}>")
        } else {
            hash.to_owned()
        }
    }
}

/// The lines only one of two snapshots has, `-` for the first and `+` for the second.
pub fn differences(left: &[String], right: &[String]) -> Vec<String> {
    let mut count: BTreeMap<&str, i64> = BTreeMap::new();
    for line in left {
        *count.entry(line).or_default() -= 1;
    }
    for line in right {
        *count.entry(line).or_default() += 1;
    }
    let sign = |n: i64| if n < 0 { '-' } else { '+' };
    count
        .into_iter()
        .filter(|(_, n)| *n != 0)
        .map(|(line, n)| format!("{} {line}", sign(n)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: i64 = 1_798_506_000_123;

    fn line(row: &str, from_ms: i64) -> String {
        let passwords = HashMap::from([("a@b.c".to_owned(), "right".to_owned())]);
        let run = Run {
            from_ms,
            to_ms: T + 5,
            passwords: &passwords,
        };
        let mut names = Names {
            run: &run,
            of: HashMap::new(),
            hashes: HashMap::new(),
        };
        let row: Map<String, Value> = serde_json::from_str(row).unwrap();
        names.learn("User", &["email|name"], &row);
        names.line(&row)
    }

    #[test]
    fn only_what_the_run_made_gets_a_name() {
        // The first eight digits are T in base 36.
        let row = r#"{"id":"cmy801b7f0000abcdefghijkl","at":"2026-12-29T01:00:00.123Z",
                      "was":"2026-12-22T01:00:00.123Z","off":"2026-12-29T00:59:59.923Z","name":"N"}"#;
        assert_eq!(
            line(row, T),
            r#"at=<now> id=<User "N"> name="N" off="2026-12-29T00:59:59.923Z" was=<7 days ago>"#
        );
        assert!(line(row, T + 4).contains(r#"id="cmy801b7f0000abcdefghijkl""#));
    }

    #[test]
    fn a_hash_is_checked_against_the_password() {
        let row = |password| {
            let hash = bcrypt::hash(password, 10).unwrap();
            line(&format!(r#"{{"email":"a@b.c","password":"{hash}"}}"#), T)
        };
        assert!(row("right").contains("password=<bcrypt of right>"));
        assert!(row("wrong").contains("password=$2b$10$"));
    }

    #[test]
    fn a_row_that_only_one_side_has_is_a_difference() {
        let lines = |list: &[&str]| list.iter().map(|l| (*l).to_owned()).collect::<Vec<_>>();
        let found = differences(&lines(&["a", "b", "b"]), &lines(&["b", "c", "a"]));
        assert_eq!(found, ["- b", "+ c"]);
        assert!(differences(&lines(&["a", "b"]), &lines(&["b", "a"])).is_empty());
    }
}
