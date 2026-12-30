//! `backend/src/routes/teacherPrep.ts`. The guides are `data/teacher-prep.json`.

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::Serialize;

use crate::auth::Role;
use crate::db::{Date, Json, cuid};
use crate::http::encode::Opening;
use crate::http::reply::{Answer, OrFail, Reply, Typed, refuse};
use crate::http::route::{Req, Route, get, put};
use crate::js::{self, Js, Obj};

pub fn routes() -> Vec<Route> {
    vec![
        get("/api/teacher/prep/:moduleSlug", guide)
            .role(Role::Teacher)
            .reads(),
        put("/api/teacher/prep/:moduleSlug/checklist", save)
            .role(Role::Teacher)
            .reads(),
        get("/api/teacher/prep", list).role(Role::Teacher).reads(),
    ]
}

/// A module's answer up to where the teacher's checklist goes.
struct Guide {
    slug: String,
    english: Opening,
    spanish: Opening,
}

static GUIDES: LazyLock<Vec<Guide>> = LazyLock::new(|| {
    let data = js::parse(include_str!("../../data/teacher-prep.json")).unwrap_or(Js::Null);
    let guides = data.get("guides").and_then(Js::as_obj);
    let answer = |slug: &str, guide: &Js, language: &str| {
        let support = data.get("readerSupport").and_then(|all| all.get(language));
        let mut out = Obj::new();
        out.set("moduleSlug", slug);
        for (key, value) in guide
            .get(language)
            .and_then(Js::as_obj)
            .into_iter()
            .flat_map(Obj::iter)
        {
            out.set(key, value.clone());
        }
        out.set("guideLanguage", language);
        out.set("readerSupport", support.cloned());
        let mut text = js::stringify(&out);
        text.pop();
        text.extend_from_slice(b",\"checklist\":");
        Opening::new(text)
    };
    let guides = guides.into_iter().flat_map(Obj::iter);
    guides
        .map(|(slug, guide)| Guide {
            slug: slug.clone(),
            english: answer(slug, guide, "en"),
            spanish: answer(slug, guide, "es"),
        })
        .collect()
});

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "PrepChecklist"))]
struct Checklist {
    items: Json,
    completedAt: Option<Date>,
}

/// What [`GUIDES`] and the checklist make together. Only the client's types need it: the text is put
/// together above, and a test reads each guide as a [`GuideText`].
#[expect(dead_code, reason = "names what an opened answer says")]
#[cfg_attr(test, derive(ts_rs::TS))]
struct PrepGuide {
    #[cfg_attr(test, ts(flatten))]
    text: GuideText,
    checklist: Option<Checklist>,
}

#[expect(dead_code, reason = "as above")]
#[cfg_attr(
    test,
    derive(serde::Deserialize, ts_rs::TS),
    serde(deny_unknown_fields)
)]
struct GuideText {
    moduleSlug: String,
    title: String,
    instructions: String,
    setup: String,
    rephrase: String,
    whenStuck: String,
    prepMinutes: u32,
    estimatedMinutes: u32,
    objectives: Vec<String>,
    vocabulary: Vec<Term>,
    prerequisites: Vec<String>,
    misconceptions: Vec<String>,
    materials: Vec<String>,
    discussionBefore: Vec<String>,
    turnAndTalk: Vec<String>,
    discussionAfter: Vec<String>,
    pacingGuide: Vec<Pace>,
    guideLanguage: String,
    readerSupport: String,
}

#[expect(dead_code, reason = "as above")]
#[cfg_attr(
    test,
    derive(serde::Deserialize, ts_rs::TS),
    serde(deny_unknown_fields),
    ts(rename = "PrepTerm")
)]
struct Term {
    term: String,
    definition: String,
}

#[expect(dead_code, reason = "as above")]
#[cfg_attr(
    test,
    derive(serde::Deserialize, ts_rs::TS),
    serde(deny_unknown_fields),
    ts(rename = "PrepPace")
)]
struct Pace {
    label: String,
    minutes: u32,
}

async fn guide(req: Req) -> Answer<PrepGuide> {
    let slug = req.params.get("moduleSlug");
    let Some(guide) = GUIDES.iter().find(|guide| guide.slug == slug) else {
        return refuse(404, "No prep data found for this module");
    };
    let user = req.user()?;
    let found = sqlx::query!(
        r#"SELECT me.live AS "live!", c.items::text AS "items?: Json",
                  c."completedAt" AS "completedAt?: Date"
           FROM (SELECT $5 OR EXISTS (
                   SELECT 1 FROM "User" WHERE id = $1 AND role = $3 AND "sessionVersion" = $4)
                 AS live) me
           LEFT JOIN "TeacherPrepChecklist" c ON c."teacherId" = $1 AND c."moduleSlug" = $2"#,
        user.id,
        slug,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_one(&req.app.db);
    let found = req.proven_by(found, |found| found.live).await;
    let found = found.or_fail("Failed to fetch prep data")?;
    let checklist = found.items.map(|items| Checklist {
        items,
        completedAt: found.completedAt,
    });
    let start = match req.query_str("lang") {
        Some("es") => &guide.spanish,
        _ => &guide.english,
    };
    Ok(Reply::opened(start, &checklist))
}

/// Stores what is ticked. A list without items counts as done.
async fn save(req: Req) -> Answer<impl Typed> {
    const FAILED: &str = "Failed to save checklist";
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "SavedPrepChecklist"))]
    struct Saved {
        id: String,
        teacherId: String,
        moduleSlug: String,
        items: Json,
        completedAt: Option<Date>,
        createdAt: Date,
        updatedAt: Date,
    }
    let ticked = |item: &Js| matches!(item, Js::Bool(true));
    let (items, done) = match req.body.get("items") {
        Some(items @ Js::Obj(all)) => (items, all.iter().all(|(_, item)| ticked(item))),
        Some(items @ Js::Arr(all)) => (items, all.iter().all(ticked)),
        _ => return refuse(400, "Items must be an object"),
    };
    let (user, now) = (req.user()?, Date::now());
    let saved = sqlx::query_as!(
        Saved,
        r#"INSERT INTO "TeacherPrepChecklist"
             (id, "teacherId", "moduleSlug", items, "completedAt", "createdAt", "updatedAt")
           SELECT $5, $1, $6, $7::text::jsonb, $8, $9, $9
           WHERE $4 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3)
           ON CONFLICT ("teacherId", "moduleSlug") DO UPDATE
             SET items = excluded.items, "completedAt" = excluded."completedAt",
                 "updatedAt" = excluded."updatedAt"
           RETURNING id, "teacherId", "moduleSlug", items::text AS "items!: Json",
                     "completedAt" AS "completedAt: Date", "createdAt" AS "createdAt: Date",
                     "updatedAt" AS "updatedAt: Date""#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        cuid(),
        req.params.get("moduleSlug"),
        js::stringify_string(items),
        done.then_some(now.0),
        now.0
    );
    match req
        .proven(saved.fetch_optional(&req.app.db))
        .await
        .or_fail(FAILED)?
    {
        Some(saved) => Ok(Reply::ok(&saved)),
        // The session has ended, which the pipeline is about to find out.
        None => refuse(500, FAILED),
    }
}

async fn list(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "PrepModule"))]
    struct Module<'a> {
        moduleSlug: &'a str,
        hasPrep: bool,
        checklist: Option<Checklist>,
    }
    let user = req.user()?;
    let found = sqlx::query!(
        r#"SELECT $4 OR EXISTS (SELECT 1 FROM "User" WHERE id = $1 AND role = $2
                                AND "sessionVersion" = $3) AS "live!",
                  COALESCE(array_agg("moduleSlug"), '{}') AS "slugs!",
                  COALESCE(array_agg(items::text), '{}') AS "items!: Vec<Json>",
                  COALESCE(array_agg("completedAt"), '{}') AS "completions!: Vec<Option<Date>>"
           FROM "TeacherPrepChecklist" WHERE "teacherId" = $1"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_one(&req.app.db);
    let found = req.proven_by(found, |found| found.live).await;
    let found = found.or_fail("Failed to fetch prep list")?;
    let checklists = found.items.into_iter().zip(found.completions);
    let checklists = checklists.map(|(items, completedAt)| Checklist { items, completedAt });
    let mut checklists: HashMap<String, Checklist> =
        found.slugs.into_iter().zip(checklists).collect();
    let modules = GUIDES.iter().map(|guide| Module {
        moduleSlug: &guide.slug,
        hasPrep: true,
        checklist: checklists.remove(&guide.slug),
    });
    Ok(Reply::ok(&modules.collect::<Vec<_>>()))
}

#[cfg(test)]
mod tests {
    use super::{GUIDES, GuideText};

    #[test]
    fn every_module_has_both_guides() {
        const MODULES: usize = 15;
        assert_eq!(GUIDES.len(), MODULES);
        for guide in GUIDES.iter() {
            for (text, language) in [(&guide.english, "en"), (&guide.spanish, "es")] {
                let text = String::from_utf8_lossy(&text.text);
                assert!(text.contains(&format!("\"guideLanguage\":\"{language}\"")));
                assert!(text.contains("\"pacingGuide\":[{"), "{}", guide.slug);
                let guide = text
                    .strip_suffix(",\"checklist\":")
                    .expect("room for a checklist");
                let guide = serde_json::from_str::<GuideText>(&format!("{guide}}}"));
                assert_eq!(guide.err().map(|e| e.to_string()), None, "{text}");
            }
        }
    }
}
