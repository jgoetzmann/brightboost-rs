//! What a request changed in the database, over every table.
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, Visitor},
};
use serde_json::value::RawValue;
use sqlx::{AssertSqlSafe, Connection as _, PgConnection, Row as _};

use crate::{
    Result,
    canon::{Canon, normalise_pg_times, tokens_in},
};

/// By key: the place among the others, the row as the API would write it, and as Postgres does, which
/// also tells no JSON from a JSON `null`.
type Rows = BTreeMap<String, (usize, String, String)>;

/// The template's tables, keys and full contents.
#[derive(Debug, Clone)]
pub struct Template {
    tables: Arc<Vec<Table>>,
    contents: BTreeMap<String, Arc<Rows>>,
    hashes: BTreeMap<String, String>,
}

#[derive(Debug)]
struct Table {
    name: String,
    /// SQL that builds the primary key as text.
    key: String,
}

/// Rows that others name go and come back, and no trigger may see it.
const UNSEEN: &str = "SET LOCAL session_replication_role = replica";
const LOOK_BACK: &str = "BEGIN ISOLATION LEVEL REPEATABLE READ; SELECT 1";

/// Postgres looks at a database on its own now and then, and each connection does when it begins. Both
/// are over in milliseconds.
const READERS_LIMIT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(5);

/// The rows of every table at one moment.
pub struct Mark(BTreeMap<String, Arc<Rows>>);

pub struct Tracker {
    connection: PgConnection,
    /// Looks at the database as it was at first, or when it was last put back, so that no version of a
    /// row is thrown away in between. Whether the room of one is used again hangs on who else is
    /// reading at that moment, and with it the order of rows that no query asks for.
    past: PgConnection,
    state: Template,
    /// Scenarios that break the database on purpose rename tables away.
    missing: HashSet<String>,
}

#[derive(Debug, Clone)]
enum Change {
    Insert(String),
    Delete(String),
    Update(String, String),
}

fn sql(text: String) -> AssertSqlSafe<String> {
    AssertSqlSafe(text)
}

impl Template {
    pub async fn read(url: &str) -> Result<Self> {
        let mut db = PgConnection::connect(url).await?;
        let tables: Vec<Table> = sqlx::query(
            r#"SELECT c.relname::text AS name,
                      string_agg(format('t.%I::text', a.attname), ' || ''/'' || ' ORDER BY a.attnum) AS key
               FROM pg_class c
               JOIN pg_index i ON i.indrelid = c.oid AND i.indisprimary
               JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = ANY (i.indkey)
               WHERE c.relnamespace = 'public'::regnamespace AND c.relkind = 'r'
               GROUP BY c.relname ORDER BY c.relname"#,
        )
        .fetch_all(&mut db)
        .await?
        .iter()
        .map(|r| Table {
            name: r.get("name"),
            key: r.get("key"),
        })
        .collect();
        let all: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_class WHERE relnamespace = 'public'::regnamespace AND relkind = 'r'",
        )
        .fetch_one(&mut db)
        .await?;
        if usize::try_from(all)? != tables.len() {
            return Err("a table without a primary key cannot be compared".into());
        }
        let mut template = Self {
            tables: Arc::new(tables),
            contents: BTreeMap::new(),
            hashes: BTreeMap::new(),
        };
        template.hashes = hashes(&mut db, &template.tables, &HashSet::new()).await?;
        for t in template.tables.clone().iter() {
            let rows = contents(&mut db, t).await?;
            template.contents.insert(t.name.clone(), Arc::new(rows));
        }
        db.close().await?;
        Ok(template)
    }

    /// Every id, time and hash in the template: values a server did not make.
    pub fn known_values(&self) -> HashSet<String> {
        self.contents
            .values()
            .flat_map(|rows| rows.values())
            .flat_map(|(_, row, _)| tokens_in(row))
            .collect()
    }
}

/// A number per table that changes whenever a row is written: each version of a row has its own
/// place and transaction. It costs a sixth of hashing the contents, and it runs after every request.
async fn hashes(
    db: &mut PgConnection,
    tables: &[Table],
    missing: &HashSet<String>,
) -> Result<BTreeMap<String, String>> {
    let each: Vec<String> = tables
        .iter()
        .filter(|t| !missing.contains(&t.name))
        .map(|t| {
            let n = &t.name;
            format!(
                r#"SELECT '{n}' AS name, count(*) || '/' || sum(hashtextextended(xmin::text || ctid::text, 0)) AS hash FROM "{n}""#
            )
        })
        .collect();
    Ok(sqlx::query(sql(each.join(" UNION ALL ")))
        .fetch_all(db)
        .await?
        .iter()
        .map(|r| {
            let hash: Option<String> = r.get("hash");
            (r.get("name"), hash.unwrap_or_default())
        })
        .collect())
}

async fn contents(db: &mut PgConnection, table: &Table) -> Result<Rows> {
    let text = format!(
        r#"SELECT {} AS key, row_to_json(t)::text AS row, t::text AS exact FROM "{}" t ORDER BY t.ctid"#,
        table.key, table.name
    );
    sqlx::query(sql(text))
        .fetch_all(db)
        .await?
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let (row, exact): (String, String) = (r.get("row"), r.get("exact"));
            let row = normalise_pg_times(&with_json_nulls(&row, &exact)?);
            Ok((r.get("key"), (i, row, exact)))
        })
        .collect()
}

/// How a report shows a JSON `null` that is stored in a column.
const JSON_NULL: &str = r#""a JSON null""#;

/// The columns of a row in their own order.
struct Columns<'a>(Vec<(String, &'a RawValue)>);

impl<'de: 'a, 'a> Deserialize<'de> for Columns<'a> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> std::result::Result<Self, D::Error> {
        struct InOrder;
        impl<'de> Visitor<'de> for InOrder {
            type Value = Vec<(String, &'de RawValue)>;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a row")
            }

            fn visit_map<M: MapAccess<'de>>(
                self,
                mut row: M,
            ) -> std::result::Result<Self::Value, M::Error> {
                let mut columns = Vec::new();
                while let Some(column) = row.next_entry()? {
                    columns.push(column);
                }
                Ok(columns)
            }
        }
        from.deserialize_map(InOrder).map(Self)
    }
}

/// A JSON `null` and no value look the same in a row written as JSON. This writes the first as
/// [`JSON_NULL`]. Postgres's own form of a row has the columns in the same order, and nothing at all
/// between the commas for one without a value.
pub fn with_json_nulls(row: &str, exact: &str) -> Result<String> {
    if !["(null", ",null"].iter().any(|start| exact.contains(start)) {
        return Ok(row.to_owned());
    }
    let mut quoted = false;
    let inner = exact.get(1..exact.len() - 1).ok_or("not a row")?;
    let mut values = inner.split(|c| {
        quoted ^= c == '"';
        c == ',' && !quoted
    });
    let mut out = String::with_capacity(row.len());
    let columns: Columns = serde_json::from_str(row)?;
    for (column, value) in columns.0 {
        let stored = values.next().ok_or("a column without a value")?;
        let value = match value.get() {
            "null" if !stored.is_empty() => JSON_NULL,
            value => value,
        };
        out += &format!(
            "{}{column:?}:{value}",
            if out.is_empty() { '{' } else { ',' }
        );
    }
    Ok(out + "}")
}

impl Tracker {
    pub async fn open(url: &str, template: &Template) -> Result<Self> {
        let mut past = PgConnection::connect(url).await?;
        sqlx::raw_sql(LOOK_BACK).execute(&mut past).await?;
        Ok(Self {
            connection: PgConnection::connect(url).await?,
            past,
            state: template.clone(),
            missing: HashSet::new(),
        })
    }

    pub async fn execute(&mut self, text: &str) -> Result<()> {
        sqlx::raw_sql(sql(text.to_owned()))
            .execute(&mut self.connection)
            .await?;
        if text.contains("ALTER ") {
            // A column can have another name now, although no row was written.
            self.state.hashes.clear();
        }
        let there: Vec<String> = sqlx::query_scalar(
            "SELECT relname::text FROM pg_class WHERE relnamespace = 'public'::regnamespace AND relkind = 'r'",
        )
        .fetch_all(&mut self.connection)
        .await?;
        self.missing = self
            .state
            .tables
            .iter()
            .filter(|t| !there.contains(&t.name))
            .map(|t| t.name.clone())
            .collect();
        Ok(())
    }

    /// How many connections to this database wait for a lock.
    pub async fn waiting(&mut self, database: &str) -> Result<usize> {
        // The view of activity is kept for a transaction unless it is thrown away.
        sqlx::raw_sql("SELECT pg_stat_clear_snapshot()")
            .execute(&mut self.connection)
            .await?;
        let n: i64 = sqlx::query_scalar(
            "SELECT count(DISTINCT l.pid) FROM pg_locks l JOIN pg_stat_activity a ON a.pid = l.pid
             WHERE NOT l.granted AND a.datname = $1",
        )
        .bind(database)
        .fetch_one(&mut self.connection)
        .await?;
        Ok(usize::try_from(n)?)
    }

    /// Whether nobody else connected to this database has done anything for so long. A snapshot of ours
    /// may stay open meanwhile.
    pub async fn quiet(&mut self, database: &str, for_ms: i32) -> Result<bool> {
        let quiet = sqlx::query_scalar(
            "SELECT count(*) = 0 FROM pg_stat_activity
             WHERE datname = $1 AND pid <> pg_backend_pid() AND backend_type = 'client backend'
               AND (state = 'active' OR state_change > clock_timestamp() - make_interval(secs => $2 / 1000.0))",
        );
        let quiet = quiet.bind(database).bind(for_ms);
        Ok(quiet.fetch_one(&mut self.connection).await?)
    }

    /// The one boolean a query returns.
    pub async fn truth(&mut self, query: &str) -> Result<bool> {
        let answer: Option<bool> = sqlx::query_scalar(sql(query.to_owned()))
            .fetch_one(&mut self.connection)
            .await
            .map_err(|e| format!("{query}: {e}"))?;
        Ok(answer.unwrap_or_default())
    }

    /// Takes what is there now as the new baseline.
    pub async fn rebase(&mut self) -> Result<()> {
        self.changes().await.map(|_| ())
    }

    /// The rows as they are now, to go [`back`](Self::back) to.
    pub fn mark(&self) -> Mark {
        Mark(self.state.contents.clone())
    }

    /// The tables that anybody wrote to since, even if every row is as it was.
    pub async fn touched(&mut self, mark: &Mark) -> Result<BTreeSet<String>> {
        self.rebase().await?;
        let same = |(table, was): &(&String, &Arc<Rows>)| {
            let now = self.state.contents.get(*table);
            now.is_some_and(|now| Arc::ptr_eq(was, now))
        };
        let touched = mark.0.iter().filter(|table| !same(table));
        Ok(touched.map(|(table, _)| table.clone()).collect())
    }

    /// Stores these tables as they were. Each starts as an empty file, because what was there before
    /// decides where Postgres finds room for a row, and how large it takes the table to be: without
    /// `ORDER BY`, the order of the rows. Two databases that hold the same rows agree on it only if
    /// the same tables are put back in both, whichever of them was [`touched`](Self::touched).
    pub async fn back(&mut self, mark: &Mark, tables: &BTreeSet<String>) -> Result<()> {
        let there: Vec<_> = mark
            .0
            .iter()
            .filter(|(table, _)| tables.contains(*table) && !self.missing.contains(*table))
            .collect();
        if there.is_empty() {
            return Ok(());
        }
        let mut all = self.connection.begin().await?;
        sqlx::raw_sql(UNSEEN).execute(&mut *all).await?;
        for (table, _) in &there {
            let empty = format!(r#"DELETE FROM "{table}""#);
            sqlx::raw_sql(sql(empty)).execute(&mut *all).await?;
        }
        all.commit().await?;
        // What somebody can still see stays in the file.
        sqlx::raw_sql("COMMIT").execute(&mut self.past).await?;
        for (table, _) in &there {
            // Not `FULL`: that keeps what a transaction of another database could see.
            let clear = format!(r#"VACUUM (INDEX_CLEANUP ON, TRUNCATE ON) "{table}""#);
            let is_clear = format!(r#"SELECT pg_relation_size('"{table}"') = 0"#);
            let begun = Instant::now();
            loop {
                sqlx::raw_sql(sql(clear.clone()))
                    .execute(&mut self.connection)
                    .await?;
                if self.truth(&is_clear).await? {
                    break;
                }
                if begun.elapsed() > READERS_LIMIT {
                    return Err(format!("somebody still reads old rows of {table}").into());
                }
                tokio::time::sleep(POLL).await;
            }
            let new_indexes = format!(r#"REINDEX TABLE "{table}""#);
            sqlx::raw_sql(sql(new_indexes))
                .execute(&mut self.connection)
                .await?;
        }
        let mut all = self.connection.begin().await?;
        sqlx::raw_sql(UNSEEN).execute(&mut *all).await?;
        for (table, was) in &there {
            let mut rows: Vec<_> = was.values().collect();
            rows.sort_by_key(|(place, ..)| *place);
            let rows: Vec<_> = rows.into_iter().map(|(.., exact)| exact.clone()).collect();
            let refill = format!(
                r#"INSERT INTO "{table}" SELECT (exact::"{table}").* FROM unnest($1) WITH ORDINALITY AS r (exact, place) ORDER BY place"#
            );
            sqlx::query(sql(refill))
                .bind(rows)
                .execute(&mut *all)
                .await?;
        }
        all.commit().await?;
        for (table, was) in there {
            // How many rows there are, for the planner. The statistics stay those of the start.
            let count = format!(r#"VACUUM "{table}""#);
            sqlx::raw_sql(sql(count))
                .execute(&mut self.connection)
                .await?;
            self.state.contents.insert(table.clone(), was.clone());
        }
        sqlx::raw_sql(LOOK_BACK).execute(&mut self.past).await?;
        let now = hashes(&mut self.connection, &self.state.tables, &self.missing).await?;
        self.state.hashes.extend(now);
        Ok(())
    }

    async fn changes(&mut self) -> Result<Vec<(String, Change)>> {
        let now = hashes(&mut self.connection, &self.state.tables, &self.missing).await?;
        let mut out = Vec::new();
        for table in self.state.tables.clone().iter() {
            let name = &table.name;
            if self.missing.contains(name) || now.get(name) == self.state.hashes.get(name) {
                continue;
            }
            let after = contents(&mut self.connection, table).await?;
            let before = self.state.contents.get(name).cloned().unwrap_or_default();
            let mut inserts = Vec::new();
            for (key, (place, row, _)) in &after {
                match before.get(key) {
                    None => inserts.push((*place, Change::Insert(row.clone()))),
                    Some((_, old, _)) if old != row => {
                        out.push((name.clone(), Change::Update(old.clone(), row.clone())));
                    }
                    Some(_) => {}
                }
            }
            inserts.sort_by_key(|(place, _)| *place);
            out.extend(inserts.into_iter().map(|(_, c)| (name.clone(), c)));
            for (key, (_, row, _)) in before.iter() {
                if !after.contains_key(key) {
                    out.push((name.clone(), Change::Delete(row.clone())));
                }
            }
            self.state.contents.insert(name.clone(), Arc::new(after));
        }
        self.state.hashes.extend(now);
        Ok(out)
    }

    /// The rows changed since the last call, as comparable lines.
    pub async fn changed(&mut self, canon: &mut Canon) -> Result<Vec<String>> {
        let mut lines = Vec::new();
        for (table, change) in self.changes().await? {
            let line = match change {
                Change::Insert(row) => format!("+ {table} {row}"),
                Change::Delete(row) => format!("- {table} {row}"),
                Change::Update(old, new) => format!("~ {table} {}", update(&old, &new)?),
            };
            lines.push((canon.sort_key(&line), table, line));
        }
        // New ids are numbered in an order that does not depend on them; equal rows keep the
        // order they were inserted in.
        lines.sort_by(|a, b| (&a.1, &a.0).cmp(&(&b.1, &b.0)));
        Ok(lines
            .into_iter()
            .map(|(_, table, line)| canon.row(&line, &table))
            .collect())
    }

    pub async fn close(self) -> Result<()> {
        self.past.close().await?;
        Ok(self.connection.close().await?)
    }
}

/// The unchanged columns, then each changed one with both values.
fn update(old: &str, new: &str) -> Result<String> {
    let old: BTreeMap<String, &RawValue> = serde_json::from_str(old)?;
    let new: BTreeMap<String, &RawValue> = serde_json::from_str(new)?;
    let mut same = Vec::new();
    let mut changed = Vec::new();
    for (column, value) in &new {
        let value = value.get();
        match old.get(column).map(|v| v.get()) {
            Some(was) if was == value => same.push(format!("{column:?}:{value}")),
            was => changed.push(format!("{column}: {} => {value}", was.unwrap_or("absent"))),
        }
    }
    Ok(format!("[{}] {{{}}}", changed.join(", "), same.join(",")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_update_shows_both_values() {
        let line = update(r#"{"id":"a","xp":1}"#, r#"{"id":"a","xp":2}"#).unwrap();
        assert_eq!(line, r#"[xp: 1 => 2] {"id":"a"}"#);
    }

    #[test]
    fn a_json_null_is_not_the_same_as_no_value() {
        let shown = |exact| with_json_nulls(r#"{"z":"a, (null","b":null,"c":null}"#, exact);
        let row = shown(r#"("a, (null",null,)"#).unwrap();
        assert_eq!(row, r#"{"z":"a, (null","b":"a JSON null","c":null}"#);
        let row = shown(r#"("a, (null",,null)"#).unwrap();
        assert_eq!(row, r#"{"z":"a, (null","b":null,"c":"a JSON null"}"#);
        let row = shown(r#"("a, (null",,)"#).unwrap();
        assert_eq!(row, r#"{"z":"a, (null","b":null,"c":null}"#);
        let quotes = with_json_nulls(r#"{"a":"x\",","b":null}"#, r#"("x"",",null)"#).unwrap();
        assert_eq!(quotes, r#"{"a":"x\",","b":"a JSON null"}"#);
    }
}
