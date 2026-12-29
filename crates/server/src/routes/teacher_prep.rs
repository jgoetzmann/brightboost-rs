//! `backend/src/routes/teacherPrep.ts`. The guides are `data/teacher-prep.json`.

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::Serialize;

use crate::auth::Role;
use crate::db::{Date, Json, cuid};
use crate::http::reply::{Answer, OrFail, Reply, refuse};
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
    english: Vec<u8>,
    spanish: Vec<u8>,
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
        text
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
struct Checklist {
    items: Json,
    completedAt: Option<Date>,
}

async fn guide(req: Req) -> Answer {
    let slug = req.params.get("moduleSlug");
    let Some(guide) = GUIDES.iter().find(|guide| guide.slug == slug) else {
        return refuse(404, "No prep data found for this module");
    };
    let checklist = sqlx::query_as!(
        Checklist,
        r#"SELECT items::text AS "items!: Json", "completedAt" AS "completedAt: Date"
           FROM "TeacherPrepChecklist" WHERE "teacherId" = $1 AND "moduleSlug" = $2"#,
        req.user()?.id,
        slug
    )
    .fetch_optional(&req.app.db);
    let checklist = req
        .beside_session(checklist)
        .await?
        .or_fail("Failed to fetch prep data")?;
    let mut body = match req.query_str("lang") {
        Some("es") => guide.spanish.clone(),
        _ => guide.english.clone(),
    };
    body.extend_from_slice(&js::stringify(&checklist));
    body.push(b'}');
    Ok(Reply::json_bytes(200, body))
}

/// Stores what is ticked. A list without items counts as done.
async fn save(req: Req) -> Answer {
    const FAILED: &str = "Failed to save checklist";
    #[derive(Serialize)]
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

async fn list(req: Req) -> Answer {
    #[derive(Serialize)]
    struct Module<'a> {
        moduleSlug: &'a str,
        hasPrep: bool,
        checklist: Option<Checklist>,
    }
    let checklists = sqlx::query!(
        r#"SELECT "moduleSlug", items::text AS "items!: Json", "completedAt" AS "completedAt: Date"
           FROM "TeacherPrepChecklist" WHERE "teacherId" = $1"#,
        req.user()?.id
    )
    .fetch_all(&req.app.db);
    let checklists = req
        .beside_session(checklists)
        .await?
        .or_fail("Failed to fetch prep list")?;
    let mut checklists: HashMap<String, Checklist> = checklists
        .into_iter()
        .map(|row| {
            let checklist = Checklist {
                items: row.items,
                completedAt: row.completedAt,
            };
            (row.moduleSlug, checklist)
        })
        .collect();
    let modules = GUIDES.iter().map(|guide| Module {
        moduleSlug: &guide.slug,
        hasPrep: true,
        checklist: checklists.remove(&guide.slug),
    });
    Ok(Reply::ok(&modules.collect::<Vec<_>>()))
}

#[cfg(test)]
mod tests {
    use super::GUIDES;

    #[test]
    fn every_module_has_both_guides() {
        const MODULES: usize = 15;
        assert_eq!(GUIDES.len(), MODULES);
        for guide in GUIDES.iter() {
            for (text, language) in [(&guide.english, "en"), (&guide.spanish, "es")] {
                let text = String::from_utf8_lossy(text);
                assert!(text.contains(&format!("\"guideLanguage\":\"{language}\"")));
                assert!(text.contains("\"pacingGuide\":[{"), "{}", guide.slug);
                assert!(text.ends_with(",\"checklist\":"));
            }
        }
    }
}
