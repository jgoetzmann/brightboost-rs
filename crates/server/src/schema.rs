//! The parts of a database that the queries rely on, as text that can be compared.
//!
//! Not compared: the order of columns, row security, privileges and comments. No query depends on
//! them, and hosts set some of them by themselves.

use std::collections::{BTreeMap, BTreeSet};

use sqlx::PgConnection;

/// What the migrations make. `tests/release.rs` holds it to that.
const EXPECTED: &str = include_str!("../../../migrations/schema.txt");

/// A column, an index, an enum… and the table it belongs to, if any.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Part {
    owner: String,
    kind: String,
    name: String,
}

/// Every part with its definition.
#[derive(Debug, PartialEq, Eq)]
pub struct Schema(BTreeMap<Part, String>);

/// How a database differs from what this release needs.
#[derive(Debug, Default)]
pub struct Difference {
    /// Each with the statement that repairs it.
    pub problems: Vec<String>,
    /// What this release does not know and does not mind.
    pub notes: Vec<String>,
}

impl Schema {
    pub fn expected() -> Self {
        Self::parse(EXPECTED)
    }

    /// Reads schema `public`, which has to be the search path.
    pub async fn read(db: &mut PgConnection) -> Result<Self, sqlx::Error> {
        let rows = sqlx::query!(
            r#"WITH tables AS (
                 SELECT oid, relname FROM pg_class
                 WHERE relnamespace = 'public'::regnamespace AND relkind IN ('r', 'p')
                   AND relname NOT IN ('_sqlx_migrations', '_prisma_migrations')
               )
               SELECT t.relname::text AS "owner!", 'column' AS "kind!", a.attname::text AS "name!",
                      format_type(a.atttypid, a.atttypmod)
                        || CASE WHEN a.attnotnull THEN ' NOT NULL' ELSE '' END
                        || COALESCE(' DEFAULT ' || pg_get_expr(d.adbin, d.adrelid), '') AS "is!"
               FROM tables t
               JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum > 0 AND NOT a.attisdropped
               LEFT JOIN pg_attrdef d ON d.adrelid = t.oid AND d.adnum = a.attnum
               UNION ALL
               SELECT t.relname::text, 'constraint', c.conname::text, pg_get_constraintdef(c.oid)
               FROM tables t JOIN pg_constraint c ON c.conrelid = t.oid
               WHERE c.contype IN ('p', 'u', 'f', 'c', 'x')
               UNION ALL
               SELECT t.relname::text, 'index', c.relname::text,
                      pg_get_indexdef(i.indexrelid) || CASE WHEN i.indisvalid THEN '' ELSE ' (invalid)' END
               FROM tables t JOIN pg_index i ON i.indrelid = t.oid JOIN pg_class c ON c.oid = i.indexrelid
               WHERE NOT EXISTS (SELECT 1 FROM pg_constraint
                                 WHERE conindid = i.indexrelid AND contype IN ('p', 'u', 'x'))
               UNION ALL
               SELECT t.relname::text, 'trigger', g.tgname::text,
                      pg_get_triggerdef(g.oid) || CASE g.tgenabled WHEN 'O' THEN '' ELSE ' (not enabled)' END
               FROM tables t JOIN pg_trigger g ON g.tgrelid = t.oid AND NOT g.tgisinternal
               UNION ALL
               SELECT t.typname::text, 'enum', '', string_agg(e.enumlabel, ', ' ORDER BY e.enumsortorder)
               FROM pg_type t JOIN pg_enum e ON e.enumtypid = t.oid
               WHERE t.typnamespace = 'public'::regnamespace GROUP BY t.typname
               UNION ALL
               SELECT p.oid::regprocedure::text, 'function', '', pg_get_functiondef(p.oid)
               FROM pg_proc p
               WHERE p.pronamespace = 'public'::regnamespace AND p.prokind IN ('f', 'p')
                 AND NOT EXISTS (SELECT 1 FROM pg_depend
                                 WHERE classid = 'pg_proc'::regclass AND objid = p.oid AND deptype = 'e')"#
        )
        .fetch_all(db)
        .await?;
        let parts = rows.into_iter().map(|row| {
            let part = Part {
                owner: row.owner,
                kind: row.kind,
                name: row.name,
            };
            (part, row.is.trim_end().to_owned())
        });
        Ok(Self(parts.collect()))
    }

    /// One part a line; further lines of a definition start with a tab.
    pub fn render(&self) -> String {
        let line = |(part, is): (&Part, &String)| {
            let is = is.replace('\n', "\n\t");
            format!("{}: {is}\n", part.describe())
        };
        self.0.iter().map(line).collect()
    }

    fn parse(text: &str) -> Self {
        let mut parts = BTreeMap::new();
        for entry in text.replace("\n\t", "\u{0}").lines() {
            let Some((head, is)) = entry.split_once(": ") else {
                continue;
            };
            let (kind, path) = head.split_once(' ').unwrap_or((head, ""));
            let (owner, name) = path.split_once('.').unwrap_or((path, ""));
            let part = Part {
                owner: owner.to_owned(),
                kind: kind.to_owned(),
                name: name.to_owned(),
            };
            parts.insert(part, is.replace('\u{0}', "\n"));
        }
        Self(parts)
    }

    fn tables(&self) -> BTreeSet<&str> {
        let columns = self.0.keys().filter(|part| part.kind == "column");
        columns.map(|part| part.owner.as_str()).collect()
    }

    /// `ahead`: a newer release has been here, whose additions are welcome.
    pub fn compare(&self, live: &Self, ahead: bool) -> Difference {
        let (wanted, there) = (self.tables(), live.tables());
        let mut found = Difference::default();
        for table in wanted.difference(&there) {
            found.problems.push(format!(
                "table {table} is missing. Restore it, or create it as migrations/ does."
            ));
        }
        for (part, is) in &self.0 {
            let lost = wanted.contains(part.owner.as_str()) && !there.contains(part.owner.as_str());
            let problem = match live.0.get(part) {
                _ if lost => continue,
                Some(now) if now == is => continue,
                // Too long to read twice.
                Some(now) if is.contains('\n') => {
                    let fix = part.change(now, is);
                    format!("{} is another one. Fix: {fix}", part.describe())
                }
                Some(now) => format!(
                    "{} is `{now}`, not `{is}`. Fix: {}",
                    part.describe(),
                    part.change(now, is)
                ),
                None => format!("{} is missing. Fix: {}", part.describe(), part.add(is)),
            };
            found.problems.push(problem);
        }
        for table in there.difference(&wanted) {
            found
                .notes
                .push(format!("table {table} is not this release's"));
        }
        for part in live.0.keys().filter(|part| !self.0.contains_key(part)) {
            if there.contains(part.owner.as_str()) && !wanted.contains(part.owner.as_str()) {
                continue;
            }
            // An enum or a function of somebody else changes nothing for us. A column without a
            // default, a constraint or a trigger can refuse what we write.
            if ahead || part.name.is_empty() {
                let what = part.describe();
                found.notes.push(format!("{what} is not this release's"));
            } else {
                found.problems.push(format!(
                    "{} is unknown. Fix, if nothing else needs it: {}",
                    part.describe(),
                    part.remove()
                ));
            }
        }
        found
    }
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

impl Part {
    fn describe(&self) -> String {
        let dot = if self.name.is_empty() { "" } else { "." };
        format!("{} {}{dot}{}", self.kind, self.owner, self.name)
    }

    fn add(&self, is: &str) -> String {
        let (table, name) = (quoted(&self.owner), quoted(&self.name));
        match self.kind.as_str() {
            "column" => format!("ALTER TABLE {table} ADD COLUMN {name} {is};"),
            "constraint" => format!("ALTER TABLE {table} ADD CONSTRAINT {name} {is};"),
            "enum" => format!(
                "CREATE TYPE {table} AS ENUM ('{}');",
                is.replace(", ", "', '")
            ),
            // Postgres prints these as the statement that makes them.
            _ => format!("{is};"),
        }
    }

    fn remove(&self) -> String {
        let (table, name) = (quoted(&self.owner), quoted(&self.name));
        match self.kind.as_str() {
            "index" => format!("DROP INDEX {name};"),
            "trigger" => format!("DROP TRIGGER {name} ON {table};"),
            kind => format!("ALTER TABLE {table} DROP {} {name};", kind.to_uppercase()),
        }
    }

    fn change(&self, now: &str, is: &str) -> String {
        match self.kind.as_str() {
            "column" => self.change_column(now, is),
            "function" => self.add(is),
            "enum" => {
                let now: Vec<&str> = now.split(", ").collect();
                let missing = is.split(", ").filter(|value| !now.contains(value));
                let add =
                    |value| format!("ALTER TYPE {} ADD VALUE '{value}';", quoted(&self.owner));
                let add: Vec<String> = missing.map(add).collect();
                if add.is_empty() {
                    return "none by one statement; a value cannot be taken out of an enum."
                        .to_owned();
                }
                add.join(" ")
            }
            _ => format!("{} {}", self.remove(), self.add(is)),
        }
    }

    fn change_column(&self, now: &str, is: &str) -> String {
        let (now, is) = (Column::parse(now), Column::parse(is));
        let mut steps = Vec::new();
        if now.kind != is.kind {
            steps.push(format!("TYPE {}", is.kind));
        }
        if now.default != is.default {
            let set = is.default.map(|value| format!("SET DEFAULT {value}"));
            steps.push(set.unwrap_or_else(|| "DROP DEFAULT".to_owned()));
        }
        if now.required != is.required {
            let verb = if is.required { "SET" } else { "DROP" };
            steps.push(format!("{verb} NOT NULL"));
        }
        let column = quoted(&self.name);
        let steps = steps
            .iter()
            .map(|step| format!("ALTER COLUMN {column} {step}"));
        let steps: Vec<String> = steps.collect();
        format!("ALTER TABLE {} {};", quoted(&self.owner), steps.join(", "))
    }
}

struct Column<'a> {
    kind: &'a str,
    required: bool,
    default: Option<&'a str>,
}

impl<'a> Column<'a> {
    fn parse(text: &'a str) -> Self {
        let (text, default) = match text.split_once(" DEFAULT ") {
            Some((text, default)) => (text, Some(default)),
            None => (text, None),
        };
        let kind = text.strip_suffix(" NOT NULL");
        Self {
            kind: kind.unwrap_or(text),
            required: kind.is_some(),
            default,
        }
    }
}
