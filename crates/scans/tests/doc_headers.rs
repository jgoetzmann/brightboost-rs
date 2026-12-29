//! Every canonical page says so in its first lines, with a real date. `scripts/docs-check.mjs`
//! covers links, duplicate topics and that the words are there at all.
use std::{collections::BTreeSet, fs};

use brightboost_scans::{files, root};
use regex::Regex;
use time::{Date, OffsetDateTime, macros::format_description};

/// The header belongs above the text, but a title or a badge may come first.
const HEADER_LINES: usize = 8;

/// A crate with less than this is a placeholder whose contract is still to be written.
const PLACEHOLDER_LINES: usize = 5;

fn has_date(text: &str, today: Date) -> Result<(), String> {
    let line =
        Regex::new(r"Last verified[^:\n]*:(?:\*\*)?\s*(\S{10})").expect("a constant pattern");
    let day = line
        .captures(text)
        .ok_or("has no `Last verified …: YYYY-MM-DD` in its first lines")?[1]
        .to_owned();
    let date = Date::parse(&day, format_description!("[year]-[month]-[day]"))
        .map_err(|_| format!("was last verified on `{day}`, which is not a date"))?;
    if date > today {
        return Err(format!(
            "was last verified on {day}, which has not come yet"
        ));
    }
    Ok(())
}

fn problems(pages: &[(String, String)], crates: &BTreeSet<String>, today: Date) -> Vec<String> {
    let strict = Regex::new(
        r"\A> \*\*Canonical for:\*\* [^\n]+\n> Last verified against code: \d{4}-\d{2}-\d{2}[.,]",
    )
    .expect("a constant pattern");
    let mut out = Vec::new();
    for name in crates {
        let path = format!("crates/{name}/README.md");
        if !pages.iter().any(|(p, _)| *p == path) {
            out.push(format!("{path} is missing: it is the crate's contract"));
        }
    }
    for (path, text) in pages {
        let head: Vec<&str> = text.lines().take(HEADER_LINES).collect();
        let head = head.join("\n");
        let ours = path.starts_with("crates/") || path.starts_with("port/");
        if ours && !strict.is_match(text) {
            out.push(format!(
                "{path} must start with `> **Canonical for:** …` and `> Last verified against code: YYYY-MM-DD.`"
            ));
        } else if head.contains("Canonical for:")
            && let Err(why) = has_date(&head, today)
        {
            out.push(format!("{path} {why}"));
        }
    }
    out
}

#[test]
fn every_canonical_page_has_its_header() {
    let files = files();
    let pages: Vec<_> = files
        .iter()
        .filter(|f| f.ends_with(".md"))
        .map(|f| (f.clone(), fs::read_to_string(root().join(f)).unwrap()))
        .collect();
    let written = files
        .iter()
        .filter(|f| f.ends_with(".rs"))
        .filter(|f| fs::read_to_string(root().join(f)).unwrap().lines().count() > PLACEHOLDER_LINES)
        .filter_map(|f| Some(f.strip_prefix("crates/")?.split('/').next()?.to_owned()))
        .collect();
    let problems = problems(&pages, &written, OffsetDateTime::now_utc().date());
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

#[test]
fn planted_header_slips_are_reported() {
    let page = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    let today = time::macros::date!(2026 - 12 - 29);
    let good = "> **Canonical for:** a.\n> Last verified against code: 2026-12-29.\n";
    let pages = [
        page("crates/good/README.md", good),
        page("crates/late/README.md", &format!("# Title\n\n{good}")),
        page("docs/plain.md", "# Not canonical"),
        page(
            "docs/one-line.md",
            "> **Canonical for:** b. Last verified against code: 2026-08-10.",
        ),
        page(
            "docs/undated.md",
            "> **Canonical for:** c. Last verified lately.",
        ),
        page(
            "docs/no-day.md",
            "> **Canonical for:** d. Last verified against code: 2026-02-30.",
        ),
        page(
            "docs/future.md",
            "> **Canonical for:** e. Last verified against code: 2027-01-01.",
        ),
        page(
            "docs/far-down.md",
            &format!(
                "Canonical for: f\n{}Last verified: 2026-01-01",
                "\n".repeat(20)
            ),
        ),
    ];
    let crates = ["good", "late", "silent"].map(str::to_owned).into();
    let problems = problems(&pages, &crates, today);
    let named: Vec<&str> = problems
        .iter()
        .filter_map(|p| p.split(' ').next())
        .collect();
    assert_eq!(
        named,
        [
            "crates/silent/README.md",
            "crates/late/README.md",
            "docs/undated.md",
            "docs/no-day.md",
            "docs/future.md",
            "docs/far-down.md",
        ]
    );
}
