//! `backend/src/services/module.ts`: the module catalog, kept for five minutes.
//!
//! The structure of a module has more fields when it is derived from the whole
//! module than when it is read on its own. Clients can see which came first, so
//! both caches are kept as Node keeps them.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use serde::ser::SerializeMap;
use serde::{Serialize, Serializer};

use crate::db::{Db, now_ms};
use crate::http::encode::{Stored, StoredAs};

const TTL_MS: i64 = 5 * 60 * 1000;
/// Modules are few. A full cache is emptied, as Node empties it.
const MAX_MODULES: usize = 50;

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ListedModule"))]
pub struct Listed {
    id: String,
    slug: String,
    title: String,
    description: String,
    pub level: String,
    published: bool,
}

#[derive(Clone, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Activity {
    pub id: String,
    pub lessonId: String,
    pub title: String,
    #[cfg_attr(test, ts(type = "ActivityKind"))]
    pub kind: String,
    pub order: i32,
    /// A structure has no content, not even the key.
    #[cfg_attr(test, ts(type = "string | null", optional))]
    pub content: Option<Option<String>>,
    pub unitId: Option<String>,
    /// Read for a structure, not derived from the whole module. Its keys come
    /// in the order Node's query names them.
    #[cfg_attr(test, ts(skip))]
    pub picked: bool,
}

impl Serialize for Activity {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(None)?;
        map.serialize_entry("id", &self.id)?;
        if !self.picked {
            map.serialize_entry("lessonId", &self.lessonId)?;
        }
        map.serialize_entry("title", &self.title)?;
        map.serialize_entry("kind", &self.kind)?;
        map.serialize_entry("order", &self.order)?;
        if let Some(content) = &self.content {
            map.serialize_entry("content", content)?;
        }
        if self.picked {
            map.serialize_entry("lessonId", &self.lessonId)?;
        }
        map.serialize_entry("unitId", &self.unitId)?;
        map.end()
    }
}

#[derive(Clone, Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Lesson {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub unitId: Option<String>,
    pub title: String,
    pub order: i32,
    pub activities: Vec<Activity>,
}

#[derive(Clone, Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Unit {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub moduleId: Option<String>,
    pub title: String,
    pub order: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub teacherId: Option<String>,
    pub lessons: Vec<Lesson>,
}

#[derive(Clone, Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Badge {
    id: String,
    moduleId: String,
    slug: String,
    name: String,
    criteria: String,
    iconKey: String,
    xpBonus: i32,
}

#[derive(Clone, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Module {
    pub id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub level: String,
    pub published: bool,
    pub units: Vec<Unit>,
    pub badges: Vec<Badge>,
    /// See [`Activity::picked`].
    #[cfg_attr(test, ts(skip))]
    pub picked: bool,
}

impl Serialize for Module {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(None)?;
        map.serialize_entry("id", &self.id)?;
        map.serialize_entry("slug", &self.slug)?;
        map.serialize_entry("title", &self.title)?;
        map.serialize_entry("description", &self.description)?;
        map.serialize_entry("level", &self.level)?;
        map.serialize_entry("published", &self.published)?;
        if self.picked {
            map.serialize_entry("badges", &self.badges)?;
        }
        map.serialize_entry("units", &self.units)?;
        if !self.picked {
            map.serialize_entry("badges", &self.badges)?;
        }
        map.end()
    }
}

/// A module and its JSON.
#[derive(Debug)]
pub struct Kept {
    pub module: Module,
    pub json: StoredAs<Module>,
}

impl Kept {
    fn new(module: Module) -> Arc<Self> {
        let json = Stored::json(&module);
        Arc::new(Self { module, json })
    }
}

type BySlug = HashMap<String, (Arc<Kept>, i64)>;

/// The list, whole or in part.
pub type Published = Vec<&'static Listed>;

#[derive(Debug)]
struct List {
    all: Vec<Listed>,
    json: StoredAs<Published>,
    by_level: HashMap<String, StoredAs<Published>>,
    until_ms: i64,
}

#[derive(Debug, Default)]
struct Caches {
    list: Option<List>,
    whole: BySlug,
    structure: BySlug,
}

#[derive(Debug, Default)]
pub struct Modules(Mutex<Caches>);

impl Modules {
    fn caches(&self) -> std::sync::MutexGuard<'_, Caches> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Published modules, or those of one level.
    pub async fn list(
        &self,
        db: &Db,
        level: Option<&str>,
    ) -> Result<StoredAs<Published>, sqlx::Error> {
        let now = now_ms();
        if let Some(list) = self.caches().list.as_mut().filter(|l| l.until_ms > now) {
            return Ok(list.of(level));
        }
        let all = sqlx::query_as!(
            Listed,
            r#"SELECT id, slug, title, description, level, published
               FROM "Module" WHERE published ORDER BY level ASC"#
        )
        .fetch_all(db)
        .await?;
        let mut list = List {
            json: Stored::json(&all.iter().collect()),
            all,
            by_level: HashMap::new(),
            until_ms: now + TTL_MS,
        };
        let answer = list.of(level);
        self.caches().list = Some(list);
        Ok(answer)
    }

    pub async fn whole(&self, db: &Db, slug: &str) -> Result<Option<Arc<Kept>>, sqlx::Error> {
        let now = now_ms();
        if let Some(kept) = live(&mut self.caches().whole, slug, now) {
            return Ok(Some(kept));
        }
        let Some(module) = load(db, slug, true).await? else {
            return Ok(None);
        };
        let kept = Kept::new(module);
        let mut caches = self.caches();
        if caches.whole.len() >= MAX_MODULES {
            caches.whole.clear();
        }
        caches
            .whole
            .insert(slug.to_owned(), (kept.clone(), now + TTL_MS));
        Ok(Some(kept))
    }

    /// The module without its activities' content.
    pub async fn structure(&self, db: &Db, slug: &str) -> Result<Option<Arc<Kept>>, sqlx::Error> {
        let now = now_ms();
        {
            let mut caches = self.caches();
            if let Some(kept) = live(&mut caches.structure, slug, now) {
                return Ok(Some(kept));
            }
            let whole = caches.whole.get(slug).filter(|(_, until)| *until > now);
            if let Some((whole, _)) = whole {
                let kept = Kept::new(without_content(&whole.module));
                caches
                    .structure
                    .insert(slug.to_owned(), (kept.clone(), now + TTL_MS));
                return Ok(Some(kept));
            }
        }
        let Some(module) = load(db, slug, false).await? else {
            return Ok(None);
        };
        let kept = Kept::new(module);
        let mut caches = self.caches();
        if caches.structure.len() >= MAX_MODULES {
            caches.structure.clear();
        }
        caches
            .structure
            .insert(slug.to_owned(), (kept.clone(), now + TTL_MS));
        Ok(Some(kept))
    }
}

impl List {
    fn of(&mut self, level: Option<&str>) -> StoredAs<Published> {
        let Some(level) = level else {
            return self.json.clone();
        };
        if let Some(json) = self.by_level.get(level) {
            return json.clone();
        }
        let some: Vec<&Listed> = self.all.iter().filter(|m| m.level == level).collect();
        let json: StoredAs<Published> = Stored::json(&some);
        // Only levels that exist are kept, so callers cannot fill the map.
        if !some.is_empty() {
            self.by_level.insert(level.to_owned(), json.clone());
        }
        json
    }
}

fn live(cache: &mut BySlug, slug: &str, now: i64) -> Option<Arc<Kept>> {
    let (kept, until) = cache.get(slug)?;
    if *until > now {
        return Some(kept.clone());
    }
    cache.remove(slug);
    None
}

fn without_content(module: &Module) -> Module {
    let mut module = module.clone();
    let lessons = module.units.iter_mut().flat_map(|u| &mut u.lessons);
    for activity in lessons.flat_map(|l| &mut l.activities) {
        activity.content = None;
    }
    module
}

async fn load(db: &Db, slug: &str, whole: bool) -> Result<Option<Module>, sqlx::Error> {
    let found = sqlx::query!(
        r#"SELECT id, slug, title, description, level, published FROM "Module" WHERE slug = $1"#,
        slug
    )
    .fetch_optional(db)
    .await?;
    let Some(m) = found else { return Ok(None) };
    // The same predicates as Prisma's, one level after another, so that rows with
    // equal `order` come back as they do in Node.
    let tree = async {
        let units = sqlx::query!(
            r#"SELECT id, "moduleId", title, "order", "teacherId"
               FROM "Unit" WHERE "moduleId" = $1 ORDER BY "order" ASC"#,
            m.id
        )
        .fetch_all(db)
        .await?;
        let ids: Vec<String> = units.iter().map(|u| u.id.clone()).collect();
        if ids.is_empty() {
            return Ok((units, Vec::new(), Vec::new()));
        }
        let lessons = sqlx::query!(
            r#"SELECT id, "unitId", title, "order"
               FROM "Lesson" WHERE "unitId" = ANY($1) ORDER BY "order" ASC"#,
            &ids
        )
        .fetch_all(db)
        .await?;
        let ids: Vec<String> = lessons.iter().map(|l| l.id.clone()).collect();
        if ids.is_empty() {
            return Ok((units, lessons, Vec::new()));
        }
        let activities = sqlx::query!(
            r#"SELECT id, "lessonId", title, kind::text AS "kind!", "order", "unitId",
                      CASE WHEN $2 THEN content END AS content
               FROM "Activity" WHERE "lessonId" = ANY($1) ORDER BY "order" ASC"#,
            &ids,
            whole
        )
        .fetch_all(db)
        .await?;
        Ok((units, lessons, activities))
    };
    let badges = sqlx::query_as!(
        Badge,
        r#"SELECT id, "moduleId", slug, name, criteria, "iconKey", "xpBonus"
           FROM "Badge" WHERE "moduleId" = $1"#,
        m.id
    )
    .fetch_all(db);
    let ((units, lessons, activities), badges) = tokio::try_join!(tree, badges)?;

    let mut by_lesson: HashMap<String, Vec<Activity>> = HashMap::new();
    for a in activities {
        by_lesson
            .entry(a.lessonId.clone())
            .or_default()
            .push(Activity {
                id: a.id,
                lessonId: a.lessonId,
                title: a.title,
                kind: a.kind,
                order: a.order,
                content: whole.then_some(a.content),
                unitId: a.unitId,
                picked: !whole,
            });
    }
    let mut by_unit: HashMap<String, Vec<Lesson>> = HashMap::new();
    for l in lessons {
        by_unit.entry(l.unitId.clone()).or_default().push(Lesson {
            activities: by_lesson.remove(&l.id).unwrap_or_default(),
            id: l.id,
            unitId: whole.then_some(l.unitId),
            title: l.title,
            order: l.order,
        });
    }
    Ok(Some(Module {
        id: m.id,
        slug: m.slug,
        title: m.title,
        description: m.description,
        level: m.level,
        published: m.published,
        units: units
            .into_iter()
            .map(|u| Unit {
                lessons: by_unit.remove(&u.id).unwrap_or_default(),
                id: u.id,
                moduleId: whole.then_some(u.moduleId),
                title: u.title,
                order: u.order,
                teacherId: whole.then_some(u.teacherId),
            })
            .collect(),
        badges,
        picked: !whole,
    }))
}

#[cfg(test)]
mod tests {
    use brightboost_parity::scratch::on_a_database;

    use super::{Modules, TTL_MS};
    use crate::db::{Db, WAIT};
    use crate::release::{Mode, release};

    const A_MINUTE_MS: i64 = 60 * 1000;

    impl Modules {
        /// As if everything in the caches had been read so much earlier.
        fn age(&self, ms: i64) {
            let mut caches = self.caches();
            let caches = &mut *caches;
            if let Some(list) = &mut caches.list {
                list.until_ms -= ms;
            }
            for (_, until) in caches
                .whole
                .values_mut()
                .chain(caches.structure.values_mut())
            {
                *until -= ms;
            }
        }
    }

    /// The module's title as each of the three caches has it.
    async fn titles(modules: &Modules, db: &Db) -> [String; 3] {
        modules.list(db, None).await.expect("listed");
        let listed = modules
            .caches()
            .list
            .as_ref()
            .map(|l| l.all[0].title.clone());
        let structure = modules.structure(db, "kept").await.expect("read");
        let whole = modules.whole(db, "kept").await.expect("read");
        [
            listed.expect("a list"),
            structure.expect("a module").module.title.clone(),
            whole.expect("a module").module.title.clone(),
        ]
    }

    /// The corpus is over long before this: `crates/parity/branches/unreached.json` leaves it to here.
    #[tokio::test]
    async fn a_module_is_read_again_after_five_minutes_and_not_before() {
        on_a_database(async |database| {
            release(&database.url(), Mode::Apply)
                .await
                .expect("migrated");
            database
                .run(
                    r#"INSERT INTO "Module" (id, slug, title, description, level, published)
                       VALUES ('kept', 'kept', 'old', '', 'K-2', true)"#,
                )
                .await;
            let db = Db::new(&database.url(), WAIT).expect("an address");
            let modules = Modules::default();
            assert_eq!(titles(&modules, &db).await, ["old"; 3]);

            database.run(r#"UPDATE "Module" SET title = 'new'"#).await;
            assert_eq!(titles(&modules, &db).await, ["old"; 3], "just read");
            modules.age(TTL_MS - A_MINUTE_MS);
            assert_eq!(
                titles(&modules, &db).await,
                ["old"; 3],
                "after four minutes"
            );
            modules.age(A_MINUTE_MS);
            assert_eq!(titles(&modules, &db).await, ["new"; 3], "after five");
            db.close().await;
        })
        .await;
    }
}
