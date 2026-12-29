//! `docs/api.md` is `port/routes.toml` for people. After a change of the ledger,
//! `BB_WRITE_GOLDEN=1 cargo test -p brightboost-scans --test api_page` writes the page anew.
use std::collections::BTreeMap;

use brightboost_parity::{
    ledger::{Ledger, Limiter},
    scratch::golden,
    snapshot::differences,
};
use brightboost_scans::root;

const PAGE: &str = "docs/api.md";
/// The server's routes: one file for each of the Node server's, or a folder.
const ROUTES: &str = "crates/server/src/routes/";
/// Holds for every path under `/api`, so the page says it once and not on each line.
const EVERYWHERE: &str = "apiLimiter";
const SECONDS_IN_A_MINUTE: u32 = 60;

const HEAD: &str = "\
# API

Every endpoint of the server. A test writes this page from `port/routes.toml` and fails when it is out of date
(`crates/scans/tests/api_page.rs`), and another compares that file with the server's own table: do not edit it here.

**Who may call it** is what the server checks before the handler runs. A handler may refuse more: whether a
learner is in a class of this teacher, say. The cases of `crates/parity/corpus` hold what each answers.

| Word     | Who                                                  |
| -------- | ---------------------------------------------------- |
| anyone   | No token needed                                      |
| optional | No token needed; one that is sent must be good       |
| session  | Anyone signed in                                     |
| teacher  | A teacher or an admin                                |
| student  | A student or an admin                                |
| admin    | An admin                                             |
| staff    | An admin, looked up in the database for this request |

**Statements** is the most SQL statements one request may run, the session check included. `cargo bright parity`
fails above it. An empty cell: every case so far is refused before it needs any.
";

/// `backend/src/routes/homeAccess.ts` was ported to `home_access.rs`.
fn ported_to(source: &str) -> String {
    let file = source.rsplit('/').next().unwrap_or(source);
    let mut snake = String::new();
    for letter in file.trim_end_matches(".ts").chars() {
        if letter.is_ascii_uppercase() {
            snake.push('_');
        }
        snake.push(letter.to_ascii_lowercase());
    }
    match snake.as_str() {
        // Node kept a few routes in the file that starts it.
        "server" => format!("{ROUTES}public.rs"),
        "pathways" => format!("{ROUTES}pathways/"),
        _ => format!("{ROUTES}{snake}.rs"),
    }
}

/// A table as Prettier writes it: every column as wide as its widest cell.
fn table(rows: &[Vec<String>]) -> Vec<String> {
    let wide = |column: usize| rows.iter().map(|r| r[column].chars().count()).max();
    let widths: Vec<usize> = (0..rows[0].len()).filter_map(wide).collect();
    let line = |cells: &[String]| {
        let padded: Vec<String> = cells
            .iter()
            .zip(&widths)
            .map(|(cell, width)| format!("{cell:width$}"))
            .collect();
        format!("| {} |", padded.join(" | "))
    };
    let rule: Vec<String> = widths.iter().map(|w| "-".repeat(*w)).collect();
    let mut out = vec![line(&rows[0]), line(&rule)];
    out.extend(rows[1..].iter().map(|r| line(r)));
    out
}

fn row<const N: usize>(cells: [&str; N]) -> Vec<String> {
    cells.map(str::to_owned).to_vec()
}

fn page(ledger: &Ledger) -> Vec<String> {
    let mut files: BTreeMap<String, Vec<Vec<String>>> = BTreeMap::new();
    for route in &ledger.routes {
        let own: Vec<String> = route
            .limiters
            .iter()
            .filter(|name| *name != EVERYWHERE)
            .map(|name| format!("`{name}`"))
            .collect();
        let who = if route.auth == "none" {
            "anyone"
        } else {
            &route.auth
        };
        let statements = route.statements.map_or(String::new(), |n| n.to_string());
        let rows = files
            .entry(ported_to(&route.source))
            .or_insert_with(|| vec![row(["Endpoint", "Who may call it", "Limits", "Statements"])]);
        rows.push(row([
            &format!("`{}`", route.key()),
            who,
            &own.join(", "),
            &statements,
        ]));
    }
    let mut out: Vec<String> = HEAD.lines().map(str::to_owned).collect();
    out.extend(["".into(), "## Limits".into(), "".into()]);
    out.push(format!(
        "`{EVERYWHERE}` holds for every path under `/api`. Each other limit has its own count."
    ));
    out.push(String::new());
    let mut limits = vec![row(["Limit", "Requests", "In", "Counted for", "Counts"])];
    limits.extend(ledger.limiters.iter().map(limit));
    out.extend(table(&limits));
    for (file, rows) in &files {
        out.extend(["".into(), format!("## `{file}`"), "".into()]);
        out.extend(table(rows));
    }
    out
}

fn limit(limiter: &Limiter) -> Vec<String> {
    let minutes = limiter.window_s / SECONDS_IN_A_MINUTE;
    row([
        &format!("`{}`", limiter.name),
        &limiter.limit.to_string(),
        &format!("{minutes} min"),
        if limiter.keyed {
            "account, code or user"
        } else {
            "address"
        },
        if limiter.skips_success {
            "refusals"
        } else {
            "every request"
        },
    ])
}

#[test]
fn the_page_says_what_the_ledger_says() {
    let ledger = Ledger::load(&root()).unwrap();
    let page = page(&ledger);
    for heading in page.iter().filter_map(|l| l.strip_prefix("## `")) {
        let file = heading.trim_end_matches('`');
        assert!(root().join(file).exists(), "{file} is not there");
    }
    let written = golden(&root().join(PAGE), &page);
    let lines = |text: &str| written.iter().filter(|l| l.contains(text)).count();
    assert_eq!(
        lines("| `"),
        ledger.routes.len() + ledger.limiters.len(),
        "a line for each endpoint and each limit"
    );
}

/// A route that lets anyone in, and one more limit: the page is out of date, at those lines only.
#[test]
fn a_planted_change_of_the_ledger_is_reported() {
    let ledger = Ledger::load(&root()).unwrap();
    let mut changed = ledger.clone();
    let route = changed.routes.iter_mut().find(|r| r.auth == "staff");
    let route = route.unwrap();
    route.auth = "none".into();
    let key = route.key();
    let found = differences(&page(&ledger), &page(&changed));
    assert!(!found.is_empty());
    assert!(found.iter().all(|line| line.contains(&key)), "{found:?}");

    changed = ledger.clone();
    changed.limiters.remove(0);
    assert_eq!(page(&ledger).len(), page(&changed).len() + 1);
}
