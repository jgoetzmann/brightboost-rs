//! Modules with their lessons and activities, the abilities of the specialties, and the families
//! that offer a game to each grade band.

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sqlx::PgConnection;

use super::{Broken, ids};
use crate::js;

const CURRICULUM: &str = include_str!("../../../../../seed/curriculum.json");
const FAMILIES: &str = include_str!("../../../../../seed/families.json");

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Curriculum {
    abilities: Box<RawValue>,
    modules: Vec<Module>,
}

/// How the unit, the lesson and the activities of a module are recognized on a later run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Find {
    /// By their ids, which are written in the file. Everything about them is refreshed.
    Id,
    /// By their titles. An activity is found by its kind and place in the lesson.
    Title,
    /// The first unit and its first lesson, whatever they are called; their titles have changed
    /// before. Other lessons of that unit and activities beyond the last one here are leftovers of
    /// earlier seeds, and are deleted.
    First,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Refresh {
    #[default]
    Always,
    /// Only while the activity has no content: teachers write their own rounds into this one.
    Empty,
    /// Found by its title, and never changed.
    Never,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Module {
    id: Option<String>,
    slug: String,
    title: String,
    description: String,
    level: String,
    find: Find,
    unit: Part,
    lesson: Part,
    activities: Vec<Activity>,
    /// Titles of activities that were taken out of the lesson.
    #[serde(default)]
    removed: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Part {
    id: Option<String>,
    title: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Activity {
    id: Option<String>,
    title: String,
    kind: String,
    order: i32,
    #[serde(default)]
    refresh: Refresh,
    content: Box<RawValue>,
}

impl Activity {
    /// The column holds text: what `JSON.stringify` makes of an object, or the text itself.
    fn text(&self) -> Option<String> {
        let content = js::parse(self.content.get()).ok()?;
        let text = content.as_str().map(str::to_owned);
        Some(text.unwrap_or_else(|| js::stringify_string(&content)))
    }
}

#[expect(
    clippy::expect_used,
    reason = "the file is compiled in and a test reads it"
)]
static ALL: LazyLock<Curriculum> =
    LazyLock::new(|| serde_json::from_str(CURRICULUM).expect("seed/curriculum.json"));

fn json(rows: &impl Serialize) -> String {
    js::stringify_string(rows)
}

/// Only into an empty table: an ability a learner has unlocked keeps its id.
pub async fn abilities(tx: &mut PgConnection) -> Result<String, Broken> {
    let made = sqlx::query!(
        r#"INSERT INTO "Ability" (id, name, archetype, "reqLevel", config)
           SELECT $2 || lpad(to_hex(e.n), 4, '0'), s.name, s.archetype::"Archetype", s."reqLevel",
                  s.config
           FROM json_array_elements($1::text::json) WITH ORDINALITY AS e(row, n),
                json_to_record(e.row) AS s(name text, archetype text, "reqLevel" int, config jsonb)
           WHERE NOT EXISTS (SELECT 1 FROM "Ability")
           ORDER BY e.n"#,
        ALL.abilities.get(),
        ids()
    )
    .execute(tx)
    .await?;
    Ok(match made.rows_affected() {
        0 => "abilities are there already".to_owned(),
        n => format!("made {n} abilities"),
    })
}

/// Every module, with one unit, one lesson and its activities. The teacher owns what is new.
pub async fn modules(tx: &mut PgConnection, teacher: &str) -> Result<String, Broken> {
    let all = &ALL.modules;
    sqlx::query!(
        r#"INSERT INTO "Module" (id, slug, title, description, level, published)
           SELECT COALESCE(s.id, $1 || lpad(to_hex(s.n), 4, '0')), s.slug, s.title, s.description,
                  s.level, true
           FROM unnest($2::text[], $3::text[], $4::text[], $5::text[], $6::text[])
                WITH ORDINALITY AS s(id, slug, title, description, level, n)
           ORDER BY s.n
           ON CONFLICT (slug) DO UPDATE
           SET title = EXCLUDED.title, description = EXCLUDED.description, level = EXCLUDED.level,
               published = true"#,
        ids(),
        &all.iter().map(|m| m.id.clone()).collect::<Vec<_>>() as &[Option<String>],
        &texts(|m| m.slug.as_str()),
        &texts(|m| m.title.as_str()),
        &texts(|m| m.description.as_str()),
        &texts(|m| m.level.as_str())
    )
    .execute(&mut *tx)
    .await?;
    let units = units(tx, teacher).await?;
    let lessons = lessons(tx, &units).await?;
    tidy(tx, &units, &lessons).await?;
    let activities = activities(tx, &lessons).await?;
    Ok(format!(
        "seeded {} modules with {activities} activities",
        all.len()
    ))
}

fn texts(of: impl Fn(&'static Module) -> &'static str) -> Vec<String> {
    ALL.modules.iter().map(|m| of(m).to_owned()).collect()
}

fn finds() -> Vec<String> {
    let name = |find| match find {
        Find::Id => "id",
        Find::Title => "title",
        Find::First => "first",
    };
    texts(|m| name(m.find))
}

fn given(of: impl Fn(&'static Module) -> &'static Part) -> Vec<Option<String>> {
    ALL.modules.iter().map(|m| of(m).id.clone()).collect()
}

/// The unit of each module, in the order of the file.
async fn units(tx: &mut PgConnection, teacher: &str) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar!(
        r#"WITH found AS (
             SELECT s.n, s.find, s.title, m.id AS parent, old.id IS NULL AS "isNew",
                    COALESCE(old.id, s.id, $1 || lpad(to_hex(s.n), 4, '0')) AS id
             FROM unnest($2::text[], $3::text[], $4::text[], $5::text[])
                  WITH ORDINALITY AS s(slug, find, id, title, n)
             JOIN "Module" m ON m.slug = s.slug
             LEFT JOIN LATERAL (
               SELECT u.id FROM "Unit" u
               WHERE CASE s.find WHEN 'id' THEN u.id = s.id
                                 WHEN 'title' THEN u."moduleId" = m.id AND u.title = s.title
                                 ELSE u."moduleId" = m.id END
               ORDER BY CASE s.find WHEN 'first' THEN u."order" END, u.ctid LIMIT 1) old ON true),
           moved AS (
             UPDATE "Unit" u SET "moduleId" = f.parent, title = f.title, "order" = 1
             FROM found f WHERE u.id = f.id AND f.find = 'id' AND NOT f."isNew"),
           made AS (
             INSERT INTO "Unit" (id, "moduleId", title, "order", "teacherId")
             SELECT id, parent, title, 1, $6 FROM found WHERE "isNew" ORDER BY n)
           SELECT id AS "id!" FROM found ORDER BY n"#,
        ids(),
        &texts(|m| m.slug.as_str()),
        &finds(),
        &given(|m| &m.unit) as &[Option<String>],
        &texts(|m| m.unit.title.as_str()),
        teacher
    )
    .fetch_all(tx)
    .await
}

/// The lesson of each unit, found as the unit is.
async fn lessons(tx: &mut PgConnection, units: &[String]) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar!(
        r#"WITH found AS (
             SELECT s.n, s.find, s.title, s.parent, old.id IS NULL AS "isNew",
                    COALESCE(old.id, s.id, $1 || lpad(to_hex(s.n), 4, '0')) AS id
             FROM unnest($2::text[], $3::text[], $4::text[], $5::text[])
                  WITH ORDINALITY AS s(parent, find, id, title, n)
             LEFT JOIN LATERAL (
               SELECT l.id FROM "Lesson" l
               WHERE CASE s.find WHEN 'id' THEN l.id = s.id
                                 WHEN 'title' THEN l."unitId" = s.parent AND l.title = s.title
                                 ELSE l."unitId" = s.parent END
               ORDER BY CASE s.find WHEN 'first' THEN l."order" END, l.ctid LIMIT 1) old ON true),
           moved AS (
             UPDATE "Lesson" l SET "unitId" = f.parent, title = f.title, "order" = 1
             FROM found f WHERE l.id = f.id AND f.find = 'id' AND NOT f."isNew"),
           made AS (
             INSERT INTO "Lesson" (id, "unitId", title, "order")
             SELECT id, parent, title, 1 FROM found WHERE "isNew" ORDER BY n)
           SELECT id AS "id!" FROM found ORDER BY n"#,
        ids(),
        units,
        &finds(),
        &given(|m| &m.lesson) as &[Option<String>],
        &texts(|m| m.lesson.title.as_str())
    )
    .fetch_all(tx)
    .await
}

/// Deletes what `Find::First` calls leftovers, and the activities that were taken out.
async fn tidy(
    tx: &mut PgConnection,
    units: &[String],
    lessons: &[String],
) -> Result<(), sqlx::Error> {
    let last = |m: &Module| m.activities.iter().map(|a| a.order).max().unwrap_or(0);
    let firsts: Vec<_> = (0..)
        .zip(&ALL.modules)
        .filter(|(_, m)| m.find == Find::First)
        .collect();
    let of =
        |ids: &[String]| -> Vec<String> { firsts.iter().map(|(i, _)| ids[*i].clone()).collect() };
    // Their activities go with them.
    sqlx::query!(
        r#"DELETE FROM "Lesson" l USING unnest($1::text[], $2::text[]) AS kept(unit, lesson)
           WHERE l."unitId" = kept.unit AND l.id <> kept.lesson"#,
        &of(units),
        &of(lessons)
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        r#"DELETE FROM "Activity" a USING unnest($1::text[], $2::int[]) AS kept(lesson, last)
           WHERE a."lessonId" = kept.lesson AND a."order" > kept.last"#,
        &of(lessons),
        &firsts.iter().map(|(_, m)| last(m)).collect::<Vec<_>>()
    )
    .execute(&mut *tx)
    .await?;
    let removed: Vec<(String, String)> = lessons
        .iter()
        .zip(&ALL.modules)
        .flat_map(|(id, m)| m.removed.iter().map(|title| (id.clone(), title.clone())))
        .collect();
    let (from, titles): (Vec<String>, Vec<String>) = removed.into_iter().unzip();
    sqlx::query!(
        r#"DELETE FROM "Activity" a USING unnest($1::text[], $2::text[]) AS gone(lesson, title)
           WHERE a."lessonId" = gone.lesson AND a.title = gone.title"#,
        &from,
        &titles
    )
    .execute(tx)
    .await?;
    Ok(())
}

/// One activity with where it belongs.
#[derive(Serialize)]
struct Row<'a> {
    lesson: &'a str,
    /// `id`, `title`, `place` (its kind and order) or `order`.
    by: &'static str,
    refresh: Refresh,
    id: Option<&'a str>,
    title: &'a str,
    kind: &'a str,
    order: i32,
    content: String,
}

/// The quiz of a module found by `Find::First`. Early seeds gave it another kind.
const QUIZ: i32 = 3;

async fn activities(tx: &mut PgConnection, lessons: &[String]) -> Result<usize, Broken> {
    let mut rows = Vec::new();
    for (lesson, module) in lessons.iter().zip(&ALL.modules) {
        for a in &module.activities {
            let content = a.text().ok_or_else(|| {
                Broken::Said(format!("seed/curriculum.json: {} has no content", a.title))
            })?;
            rows.push(Row {
                lesson,
                by: match (module.find, a.refresh) {
                    (Find::Id, _) => "id",
                    (_, Refresh::Never) => "title",
                    (Find::First, _) if a.order == QUIZ => "order",
                    _ => "place",
                },
                refresh: a.refresh,
                id: a.id.as_deref(),
                title: &a.title,
                kind: &a.kind,
                order: a.order,
                content,
            });
        }
    }
    sqlx::query!(
        r#"WITH found AS (
             SELECT e.n, s.*, old.id AS old, old.content AS had
             FROM json_array_elements($1::text::json) WITH ORDINALITY AS e(row, n),
                  json_to_record(e.row) AS s(lesson text, by text, refresh text, id text, title text,
                                             kind text, "order" int, content text)
             LEFT JOIN LATERAL (
               SELECT a.id, a.content FROM "Activity" a
               WHERE CASE s.by WHEN 'id' THEN a.id = s.id
                               ELSE a."lessonId" = s.lesson AND CASE s.by
                                 WHEN 'title' THEN a.title = s.title
                                 WHEN 'order' THEN a."order" = s."order"
                                 ELSE a."order" = s."order" AND a.kind::text = s.kind END END
               ORDER BY a.ctid LIMIT 1) old ON true),
           changed AS (
             UPDATE "Activity" a
             SET id = COALESCE(f.id, a.id), "lessonId" = f.lesson, title = f.title,
                 kind = f.kind::"ActivityKind", "order" = f."order", content = f.content
             FROM found f
             WHERE a.id = f.old AND (f.refresh = 'always'
                                     OR f.refresh = 'empty' AND COALESCE(f.had, '') = ''))
           INSERT INTO "Activity" (id, "lessonId", title, kind, "order", content)
           SELECT COALESCE(id, $2 || lpad(to_hex(n), 4, '0')), lesson, title, kind::"ActivityKind",
                  "order", content
           FROM found WHERE old IS NULL ORDER BY n"#,
        json(&rows),
        ids()
    )
    .execute(tx)
    .await?;
    Ok(rows.len())
}

/// Data Dash is gone from the catalog. A classroom that has it keeps its rows, so that work
/// which was done stays done; nobody is offered it again.
pub async fn retire(tx: &mut PgConnection) -> Result<(), sqlx::Error> {
    const RETIRED: &str = "g35-data-dash-sort-discover";
    sqlx::query!(
        r#"UPDATE "Module" SET published = false WHERE slug = $1 AND published"#,
        RETIRED
    )
    .execute(&mut *tx)
    .await?;
    // Its first version named no module.
    sqlx::query!(
        r#"UPDATE "ModuleVariant" v SET status = 'archived'
           FROM "ModuleFamily" f
           WHERE f.id = v."familyId" AND v.status <> 'archived'
             AND (v."moduleSlug" = $1
                  OR v."moduleSlug" IS NULL AND v.band = 'g3_5' AND v.version = '1.0'
                     AND f.key = 'sorting')"#,
        RETIRED
    )
    .execute(tx)
    .await?;
    Ok(())
}

/// The families, and what each offers a grade band. An administrator may switch a variant of the
/// lower grades off; the others have the status the file gives them.
pub async fn families(tx: &mut PgConnection) -> Result<String, Broken> {
    let families = sqlx::query!(
        r#"INSERT INTO "ModuleFamily" (id, key, title, "iconEmoji")
           SELECT $2 || lpad(to_hex(e.n), 4, '0'), s.key, s.title, s."iconEmoji"
           FROM json_array_elements($1::text::json) WITH ORDINALITY AS e(row, n),
                json_to_record(e.row) AS s(key text, title text, "iconEmoji" text)
           ORDER BY e.n
           ON CONFLICT (key) DO UPDATE SET title = EXCLUDED.title, "iconEmoji" = EXCLUDED."iconEmoji""#,
        FAMILIES,
        ids()
    )
    .execute(&mut *tx)
    .await?;
    let variants = sqlx::query!(
        r#"INSERT INTO "ModuleVariant" AS old
             (id, "familyId", band, version, title, subtitle, status, "moduleSlug", "contentConfig")
           SELECT $2 || lpad(to_hex(row_number() OVER (ORDER BY e.n, v.n)), 4, '0'), f.id, s.band,
                  s.version, s.title, s.subtitle, s.status, s."moduleSlug", s."contentConfig"
           FROM json_array_elements($1::text::json) WITH ORDINALITY AS e(row, n)
           JOIN "ModuleFamily" f ON f.key = e.row->>'key',
                json_array_elements(e.row->'variants') WITH ORDINALITY AS v(row, n),
                json_to_record(v.row) AS s(band text, version text, title text, subtitle text,
                                           status text, "moduleSlug" text, "contentConfig" jsonb)
           ORDER BY e.n, v.n
           ON CONFLICT ("familyId", band, version) DO UPDATE
           SET title = EXCLUDED.title, subtitle = EXCLUDED.subtitle,
               status = CASE old.band WHEN 'k2' THEN old.status ELSE EXCLUDED.status END,
               "moduleSlug" = COALESCE(EXCLUDED."moduleSlug", old."moduleSlug"),
               "contentConfig" = COALESCE(EXCLUDED."contentConfig", old."contentConfig")"#,
        FAMILIES,
        ids()
    )
    .execute(tx)
    .await?;
    Ok(format!(
        "seeded {} families with {} variants",
        families.rows_affected(),
        variants.rows_affected()
    ))
}

/// The families of the file, which are not all there are: the catalog adds one for each later game.
pub fn family_keys() -> Vec<String> {
    #[derive(Deserialize)]
    struct Family {
        key: String,
    }
    let families: Vec<Family> = serde_json::from_str(FAMILIES).unwrap_or_default();
    families.into_iter().map(|family| family.key).collect()
}

/// The migration that offers the later games to grades 3 to 5. It finds nothing in an empty
/// database, so it runs again once the modules are there.
pub async fn catalog(tx: &mut PgConnection) -> Result<(), sqlx::Error> {
    sqlx::query_file!("../../migrations/20261208190000_grade35_core_game_catalog.sql")
        .execute(tx)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use brightboost_shared::progression::advanced::ADVANCED_ACTIVITIES;
    use brightboost_shared::progression::stem_set_ids::{
        STEM_SET_1_IDS, STEM_SET_2_IDS, STEM_SET_3_IDS,
    };

    use super::*;

    /// #855: a set once asked for a game that no module had, so its gate could never open.
    #[test]
    fn every_game_a_gate_asks_for_is_seeded_where_the_gate_looks() {
        let seeded: HashSet<(&str, &str)> = ALL
            .modules
            .iter()
            .flat_map(|m| m.activities.iter().map(|a| (m.slug.as_str(), a)))
            .filter(|(_, a)| a.kind == "INTERACT")
            .filter_map(|(slug, a)| Some((a.id.as_deref()?, slug)))
            .collect();
        for id in STEM_SET_1_IDS
            .iter()
            .chain(&STEM_SET_2_IDS)
            .chain(&STEM_SET_3_IDS)
        {
            assert!(
                seeded.contains(&(*id, format!("k2-stem-{id}").as_str())),
                "{id}"
            );
        }
        for a in &ADVANCED_ACTIVITIES {
            assert!(seeded.contains(&(a.activity_id, a.slug)), "{}", a.slug);
        }
    }

    #[test]
    fn modules_and_activities_can_be_told_apart() {
        let mut slugs = HashSet::new();
        let mut ids = HashSet::new();
        for m in &ALL.modules {
            assert!(slugs.insert(&m.slug), "{} is there twice", m.slug);
            let by_id = m.find == Find::Id;
            assert_eq!(m.unit.id.is_some(), by_id, "{}: the unit's id", m.slug);
            assert_eq!(m.lesson.id.is_some(), by_id, "{}: the lesson's id", m.slug);
            let mut places = HashSet::new();
            for a in &m.activities {
                assert!(places.insert(a.order), "{}: two at {}", m.slug, a.order);
                assert!(a.text().is_some_and(|text| !text.is_empty()), "{}", a.title);
                assert!(a.id.is_some() || !by_id, "{}: an activity's id", m.slug);
                assert!(a.id.iter().all(|id| ids.insert(id)), "{:?} twice", a.id);
            }
        }
    }
}
