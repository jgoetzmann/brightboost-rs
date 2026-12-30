//! `backend/src/routes/moduleCatalog.ts`.

use std::sync::LazyLock;

use serde::Serialize;
use sqlx::PgConnection;

use super::schemas::{BANDS, parsed};
use crate::auth::Role;
use crate::db::{Date, Json, cuid, in_time, transaction};
use crate::http::encode::Shared;
use crate::http::reply::{Answer, Reply, Stop, Typed, refuse};
use crate::http::route::{Req, Route, delete, get, post, put};
use crate::js::Js;
use crate::zod::{Schema, boolean, enumeration, number, object, string};

/// The catalog reads the same to everybody.
static ANSWERS: LazyLock<Shared> = LazyLock::new(Shared::default);

const NO_COURSE: &str = "Course not found";
const NO_ASSIGNMENT: &str = "Assignment not found";

static BAND: LazyLock<Schema> = LazyLock::new(|| object([("gradeBand", enumeration(BANDS))]));
static MOVE: LazyLock<Schema> =
    LazyLock::new(|| object([("direction", enumeration(&["up", "down"]))]));
static OPTIONS: LazyLock<Schema> = LazyLock::new(|| object(options()));
static ASSIGN: LazyLock<Schema> = LazyLock::new(|| {
    let mut shape = vec![("moduleVariantId", string().min(1))];
    shape.extend(options());
    object(shape)
});

fn options() -> [(&'static str, Schema); 3] {
    [
        ("orderIndex", number().int().min(0).optional()),
        ("isLocked", boolean().optional()),
        ("dueAt", string().datetime(None).optional().nullable()),
    ]
}

/// How a module is assigned; what is not given stays as it is.
struct Options {
    /// One that is too large is an error where it is stored, after what is missing. So the
    /// statements read it from a row that was found: Postgres converts a parameter while it
    /// plans the first uses of a statement, before it looks for anything.
    order: Option<i64>,
    locked: Option<bool>,
    /// `Some(None)` takes the date away.
    due: Option<Option<Date>>,
}

impl Options {
    fn new(body: &Js) -> Self {
        let order = body.get("orderIndex").and_then(Js::as_f64);
        #[expect(
            clippy::cast_possible_truncation,
            reason = "whole, or too large in both types"
        )]
        let order = order.map(|order| order as i64);
        Self {
            order,
            locked: body.get("isLocked").and_then(Js::as_bool),
            due: body.get("dueAt").map(|date| Date::parse(date.as_str()?)),
        }
    }
}

pub fn routes() -> Vec<Route> {
    vec![
        get("/api/module-catalog/families", families).auth().reads(),
        get("/api/module-catalog/variants", variants).auth().reads(),
        put("/api/teacher/courses/:courseId/band", set_band)
            .auth()
            .role(Role::Teacher)
            .reads(),
        get(
            "/api/teacher/courses/:courseId/module-assignments",
            of_course,
        )
        .auth()
        .role(Role::Teacher)
        .reads(),
        post("/api/teacher/courses/:courseId/module-assignments", assign)
            .auth()
            .role(Role::Teacher)
            .reads(),
        post(
            "/api/teacher/courses/:courseId/module-assignments/:assignmentId/move",
            reorder,
        )
        .auth()
        .role(Role::Teacher)
        .reads(),
        put(
            "/api/teacher/courses/:courseId/module-assignments/:assignmentId",
            change,
        )
        .auth()
        .role(Role::Teacher)
        .reads(),
        delete(
            "/api/teacher/courses/:courseId/module-assignments/:assignmentId",
            remove,
        )
        .auth()
        .role(Role::Teacher)
        .reads(),
        get("/api/student/assigned-modules", of_student)
            .auth()
            .role(Role::Student)
            .reads(),
    ]
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ModuleFamilyName"))]
struct FamilyName {
    key: String,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    iconEmoji: Option<String>,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ModuleVariant"))]
struct Variant {
    id: String,
    familyId: String,
    band: String,
    version: String,
    title: String,
    subtitle: Option<String>,
    status: String,
    moduleSlug: Option<String>,
    contentConfig: Option<Json>,
    family: FamilyName,
}

async fn families(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ListedModuleVariant"))]
    struct Listed {
        id: String,
        band: String,
        version: String,
        title: String,
        subtitle: Option<String>,
        status: String,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ModuleFamily"))]
    struct Family {
        id: String,
        key: String,
        title: String,
        iconEmoji: String,
        variants: Vec<Listed>,
    }
    let user = req.user()?;
    let rows = sqlx::query!(
        r#"SELECT f.id, f.key, f.title, f."iconEmoji",
                  v.id AS "variant?", v.band AS "band?", v.version AS "version?",
                  v.title AS "variantTitle?", v.subtitle AS "subtitle?", v.status AS "status?"
           FROM "ModuleFamily" f
           LEFT JOIN (SELECT *, row_number() OVER () AS n FROM "ModuleVariant"
                      WHERE status = 'active') v ON v."familyId" = f.id
           WHERE ($4 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))
           ORDER BY f.key ASC, v.n"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_all(&req.app.db);
    let mut families: Vec<Family> = Vec::new();
    for row in req.proven(rows).await? {
        if families.last().is_none_or(|family| family.id != row.id) {
            families.push(Family {
                id: row.id,
                key: row.key,
                title: row.title,
                iconEmoji: row.iconEmoji,
                variants: Vec::new(),
            });
        }
        if let (Some(family), Some(id), Some(band), Some(version), Some(title), Some(status)) = (
            families.last_mut(),
            row.variant,
            row.band,
            row.version,
            row.variantTitle,
            row.status,
        ) {
            family.variants.push(Listed {
                id,
                band,
                version,
                title,
                subtitle: row.subtitle,
                status,
            });
        }
    }
    Ok(Reply::stored(&ANSWERS.json(&families)))
}

async fn variants(req: Req) -> Answer<impl Typed> {
    let user = req.user()?;
    let band = req.query_str("band").filter(|band| !band.is_empty());
    if req.query_str("playable") == Some("true") {
        #[derive(Serialize)]
        #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "PlayableModuleVariant"))]
        struct Playable {
            id: String,
            title: String,
            moduleSlug: Option<String>,
        }
        let playable = sqlx::query_as!(
            Playable,
            r#"SELECT v.id, v.title, v."moduleSlug"
               FROM "ModuleVariant" v JOIN "ModuleFamily" f ON f.id = v."familyId"
               WHERE v.status = 'active' AND ($1::text IS NULL OR v.band = $1)
                 AND v."moduleSlug" <> ''
                 AND EXISTS (SELECT 1 FROM "Module" m
                             WHERE m.slug = v."moduleSlug" AND m.published)
                 AND ($5 OR EXISTS (
                   SELECT 1 FROM "User" WHERE id = $2 AND role = $3 AND "sessionVersion" = $4))
               ORDER BY f.key ASC, v.band ASC"#,
            band,
            user.id,
            user.role.as_str(),
            user.version,
            req.session.is_settled()
        )
        .fetch_all(&req.app.db);
        let playable = ANSWERS.json(&req.proven(playable).await?);
        return Ok(Reply::stored(&playable).first_of());
    }
    let rows = sqlx::query!(
        r#"SELECT v.id, v."familyId", v.band, v.version, v.title, v.subtitle, v.status,
                  v."moduleSlug", v."contentConfig"::text AS "contentConfig: Json",
                  f.key, f.title AS family, f."iconEmoji"
           FROM "ModuleVariant" v JOIN "ModuleFamily" f ON f.id = v."familyId"
           WHERE v.status = 'active' AND ($1::text IS NULL OR v.band = $1) AND ($5 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $2 AND role = $3 AND "sessionVersion" = $4))
           ORDER BY f.key ASC, v.band ASC"#,
        band,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_all(&req.app.db);
    let rows = req.proven(rows).await?.into_iter();
    let variants = rows.map(|row| Variant {
        id: row.id,
        familyId: row.familyId,
        band: row.band,
        version: row.version,
        title: row.title,
        subtitle: row.subtitle,
        status: row.status,
        moduleSlug: row.moduleSlug,
        contentConfig: row.contentConfig,
        family: FamilyName {
            key: row.key,
            title: row.family,
            iconEmoji: Some(row.iconEmoji),
        },
    });
    let variants = ANSWERS.json(&variants.collect::<Vec<_>>());
    Ok(Reply::stored(&variants).second_of())
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ModuleAssignment"))]
struct Assignment {
    id: String,
    courseId: String,
    moduleVariantId: String,
    orderIndex: i32,
    isLocked: bool,
    dueAt: Option<Date>,
    assignedAt: Date,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    moduleVariant: Option<Variant>,
}

async fn of_course(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "CourseModuleAssignments"))]
    struct Assignments {
        gradeBand: String,
        assignments: Vec<Assignment>,
    }
    let user = req.user()?;
    let row = sqlx::query!(
        r#"SELECT c."gradeBand", a.id AS "id?", a."orderIndex" AS "orderIndex?",
                  a."isLocked" AS "isLocked?", a."dueAt" AS "dueAt?: Date",
                  a."assignedAt" AS "assignedAt?: Date", v.id AS "variant?",
                  v."familyId" AS "familyId?", v.band AS "band?", v.version AS "version?",
                  v.title AS "title?", v.subtitle AS "subtitle?", v.status AS "status?",
                  v."moduleSlug" AS "moduleSlug?",
                  v."contentConfig"::text AS "contentConfig: Json",
                  f.key AS "key?", f.title AS "family?", f."iconEmoji" AS "iconEmoji?"
           FROM "Course" c
           LEFT JOIN ("ClassModuleAssignment" a
                      JOIN "ModuleVariant" v ON v.id = a."moduleVariantId" AND v.status <> 'archived'
                      JOIN "ModuleFamily" f ON f.id = v."familyId") ON a."courseId" = c.id
           WHERE c.id = $1 AND c."teacherId" = $2 AND ($5 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $2 AND role = $3 AND "sessionVersion" = $4))
           ORDER BY a."orderIndex" ASC, a.id ASC"#,
        req.params.get("courseId"),
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_all(&req.app.db);
    let rows = req.proven(row).await?;
    let Some(gradeBand) = rows.first().map(|row| row.gradeBand.clone()) else {
        return refuse(404, "Course not found");
    };
    let assignments = rows.into_iter().filter_map(|row| {
        let variant = row.variant?;
        Some(Assignment {
            id: row.id?,
            courseId: req.params.get("courseId").to_owned(),
            moduleVariantId: variant.clone(),
            orderIndex: row.orderIndex?,
            isLocked: row.isLocked?,
            dueAt: row.dueAt,
            assignedAt: row.assignedAt?,
            moduleVariant: Some(Variant {
                id: variant,
                familyId: row.familyId?,
                band: row.band?,
                version: row.version?,
                title: row.title?,
                subtitle: row.subtitle,
                status: row.status?,
                moduleSlug: row.moduleSlug,
                contentConfig: row.contentConfig,
                family: FamilyName {
                    key: row.key?,
                    title: row.family?,
                    iconEmoji: row.iconEmoji,
                },
            }),
        })
    });
    Ok(Reply::ok(&Assignments {
        gradeBand,
        assignments: assignments.collect(),
    }))
}

/// What each of a learner's classes was assigned, for the class's grade band.
async fn of_student(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "AssignedModule"))]
    struct Assigned {
        assignmentId: String,
        variantId: String,
        familyKey: String,
        familyTitle: String,
        familyIcon: String,
        band: String,
        title: String,
        subtitle: Option<String>,
        moduleSlug: Option<String>,
        contentConfig: Option<Json>,
        orderIndex: i32,
        dueAt: Option<Date>,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ClassModules"))]
    struct Class {
        classId: String,
        className: String,
        gradeBand: String,
        modules: Vec<Assigned>,
    }
    let user = req.user()?;
    let rows = sqlx::query!(
        r#"SELECT c.id AS class, c.name, c."gradeBand", a.id AS "id?", v.id AS "variant?",
                  f.key AS "key?", f.title AS "family?", f."iconEmoji" AS "iconEmoji?",
                  v.title AS "title?", v.subtitle AS "subtitle?", v."moduleSlug" AS "moduleSlug?",
                  v."contentConfig"::text AS "contentConfig: Json",
                  a."orderIndex" AS "orderIndex?", a."dueAt" AS "dueAt?: Date"
           FROM (SELECT "courseId", row_number() OVER () AS n FROM "Enrollment"
                 WHERE "studentId" = $1) e
           JOIN "Course" c ON c.id = e."courseId"
           LEFT JOIN ("ClassModuleAssignment" a
                      JOIN "ModuleVariant" v ON v.id = a."moduleVariantId" AND v.status = 'active'
                      JOIN "ModuleFamily" f ON f.id = v."familyId")
             ON a."courseId" = c.id AND NOT a."isLocked" AND v.band = c."gradeBand"
           WHERE ($4 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))
           ORDER BY e.n, a."orderIndex" ASC, a.id ASC"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_all(&req.app.db);
    let mut classes: Vec<Class> = Vec::new();
    for row in req.proven(rows).await? {
        if classes
            .last()
            .is_none_or(|class| class.classId != row.class)
        {
            classes.push(Class {
                classId: row.class,
                className: row.name,
                gradeBand: row.gradeBand,
                modules: Vec::new(),
            });
        }
        let Some(class) = classes.last_mut() else {
            continue;
        };
        let assigned = (|| {
            Some(Assigned {
                assignmentId: row.id?,
                variantId: row.variant?,
                familyKey: row.key?,
                familyTitle: row.family?,
                familyIcon: row.iconEmoji?,
                band: class.gradeBand.clone(),
                title: row.title?,
                subtitle: row.subtitle,
                moduleSlug: row.moduleSlug,
                contentConfig: row.contentConfig,
                orderIndex: row.orderIndex?,
                dueAt: row.dueAt,
            })
        })();
        class.modules.extend(assigned);
    }
    Ok(Reply::ok(&classes))
}

async fn set_band(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "CourseBand"))]
    struct Course {
        id: String,
        gradeBand: String,
    }
    let body = parsed(&BAND, &req.body)?;
    let user = req.user()?;
    let changed = sqlx::query_as!(
        Course,
        r#"UPDATE "Course" SET "gradeBand" = $6, "updatedAt" = $7
           WHERE id = $5 AND "teacherId" = $1 AND ($4 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))
           RETURNING id, "gradeBand""#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        req.params.get("courseId"),
        body.get("gradeBand").and_then(Js::as_str),
        Date::now().0
    );
    match req.proven(changed.fetch_optional(&req.app.db)).await? {
        Some(course) => Ok(Reply::ok(&course)),
        None => refuse(404, NO_COURSE),
    }
}

/// Locks the class in the path, if it is the caller's, and gives its band. The
/// lock puts everything that numbers its modules in a line, also while the
/// class has none.
async fn lock_class(req: &Req, tx: &mut PgConnection) -> Result<Option<String>, Stop> {
    let user = req.user()?;
    let band = sqlx::query_scalar!(
        r#"SELECT "gradeBand" FROM "Course"
           WHERE id = $5 AND "teacherId" = $1 AND ($4 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))
           FOR UPDATE"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        req.params.get("courseId")
    );
    Ok(req.proven(band.fetch_optional(tx)).await?)
}

/// Assigns a module, or changes how it is assigned already.
async fn assign(req: Req) -> Answer<Assignment> {
    let body = parsed(&ASSIGN, &req.body)?;
    let options = Options::new(&body);
    let course = req.params.get("courseId");
    in_time(transaction(&req.app.db, async |tx| {
        let Some(class_band) = lock_class(&req, tx).await? else {
            return refuse(404, NO_COURSE);
        };
        let row = sqlx::query!(
            r#"WITH variant AS (
                 SELECT v.*, f.key, f.title AS family, $5::int8 AS place,
                        v.status = 'active' AND EXISTS (
                          SELECT 1 FROM "Module" m WHERE m.slug = v."moduleSlug" AND m.slug <> ''
                            AND m.published) AS playable
                 FROM "ModuleVariant" v JOIN "ModuleFamily" f ON f.id = v."familyId"
                 WHERE v.id = $2
               ), made AS (
                 INSERT INTO "ClassModuleAssignment" AS a
                   (id, "courseId", "moduleVariantId", "orderIndex", "isLocked", "dueAt",
                    "assignedAt")
                 SELECT $4, $1, v.id,
                        COALESCE(v.place,
                                 (SELECT "orderIndex" FROM "ClassModuleAssignment"
                                  WHERE "courseId" = $1 AND "moduleVariantId" = v.id),
                                 (SELECT max("orderIndex") + 1 FROM "ClassModuleAssignment"
                                  WHERE "courseId" = $1), 0),
                        COALESCE($6, false), $7, $9
                 FROM variant v WHERE v.band = $3 AND v.playable
                 ON CONFLICT ("courseId", "moduleVariantId") DO UPDATE
                   SET "orderIndex" = COALESCE((SELECT place FROM variant), a."orderIndex"),
                       "isLocked" = COALESCE($6, a."isLocked"),
                       "dueAt" = CASE WHEN $8 THEN $7 ELSE a."dueAt" END
                 RETURNING *)
               SELECT v.id, v."familyId", v.band, v.version, v.title, v.subtitle, v.status,
                      v."moduleSlug", v."contentConfig"::text AS "contentConfig: Json", v.key,
                      v.family, made.id AS "made?", made."orderIndex" AS "orderIndex?",
                      made."isLocked" AS "isLocked?", made."dueAt" AS "dueAt?: Date",
                      made."assignedAt" AS "assignedAt?: Date"
               FROM variant v LEFT JOIN made ON true"#,
            course,
            body.get("moduleVariantId").and_then(Js::as_str),
            class_band,
            cuid(),
            options.order,
            options.locked,
            options.due.flatten().map(|date| date.0),
            options.due.is_some(),
            Date::now().0
        )
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            return refuse(404, "Module variant not found");
        };
        if row.band != class_band {
            return refuse(400, "module_band_mismatch");
        }
        let (Some(id), Some(orderIndex), Some(isLocked), Some(assignedAt)) =
            (row.made, row.orderIndex, row.isLocked, row.assignedAt)
        else {
            return refuse(409, "module_not_playable");
        };
        Ok(Reply::json(
            201,
            &Assignment {
                id,
                courseId: course.to_owned(),
                moduleVariantId: row.id.clone(),
                orderIndex,
                isLocked,
                dueAt: row.dueAt,
                assignedAt,
                moduleVariant: Some(Variant {
                    id: row.id,
                    familyId: row.familyId,
                    band: row.band,
                    version: row.version,
                    title: row.title,
                    subtitle: row.subtitle,
                    status: row.status,
                    moduleSlug: row.moduleSlug,
                    contentConfig: row.contentConfig,
                    family: FamilyName {
                        key: row.key,
                        title: row.family,
                        iconEmoji: None,
                    },
                }),
            },
        ))
    }))
    .await
}

/// Moves a module one place up or down. All get the number of their place, which
/// also parts those that had the same number.
async fn reorder(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS))]
    struct Moved {
        moved: bool,
    }
    let Ok(body) = MOVE.parse(&req.body) else {
        return refuse(400, "invalid_direction");
    };
    let up = body.get("direction").and_then(Js::as_str) == Some("up");
    in_time(transaction(&req.app.db, async |tx| {
        if lock_class(&req, tx).await?.is_none() {
            return refuse(404, NO_ASSIGNMENT);
        }
        let mut rows = sqlx::query!(
            r#"SELECT a.id, a."orderIndex"
               FROM "ClassModuleAssignment" a JOIN "ModuleVariant" v ON v.id = a."moduleVariantId"
               WHERE a."courseId" = $1 AND v.status <> 'archived'
               ORDER BY a."orderIndex" ASC, a.id ASC"#,
            req.params.get("courseId")
        )
        .fetch_all(&mut *tx)
        .await?;
        let id = req.params.get("assignmentId");
        let Some(from) = rows.iter().position(|row| row.id == id) else {
            return refuse(404, NO_ASSIGNMENT);
        };
        let to = if up {
            from.checked_sub(1)
        } else {
            Some(from + 1)
        };
        if let Some(to) = to.filter(|to| *to < rows.len()) {
            rows.swap(from, to);
            let places = (0i32..).zip(&rows);
            let (ids, places): (Vec<_>, Vec<_>) = places
                .filter(|(place, row)| row.orderIndex != *place)
                .map(|(place, row)| (row.id.clone(), place))
                .unzip();
            sqlx::query!(
                r#"UPDATE "ClassModuleAssignment" a SET "orderIndex" = moved.place
                   FROM unnest($1::text[], $2::int[]) AS moved (id, place) WHERE a.id = moved.id"#,
                &ids,
                &places
            )
            .execute(&mut *tx)
            .await?;
        }
        Ok(Reply::ok(&Moved { moved: true }))
    }))
    .await
}

/// An assignment that goes while it is being changed is an error, not a 404:
/// the first look found it.
fn gone<T>() -> Result<T, Stop> {
    Err(Stop::Unexpected("the assignment has just gone".to_owned()))
}

async fn change(req: Req) -> Answer<Assignment> {
    let body = parsed(&OPTIONS, &req.body)?;
    let options = Options::new(&body);
    let user = req.user()?;
    let row = sqlx::query!(
        r#"WITH found AS (
             SELECT a.id, $7::int8 AS place
             FROM "ClassModuleAssignment" a JOIN "Course" c ON c.id = a."courseId"
             WHERE a.id = $6 AND c.id = $5 AND c."teacherId" = $1 AND ($4 OR EXISTS (
               SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))
           ), changed AS (
             UPDATE "ClassModuleAssignment" a
             SET "orderIndex" = COALESCE(found.place, a."orderIndex"),
                 "isLocked" = COALESCE($8, a."isLocked"),
                 "dueAt" = CASE WHEN $10 THEN $9 ELSE a."dueAt" END
             FROM found WHERE a.id = found.id RETURNING a.*)
           SELECT changed.id AS "id?", changed."courseId" AS "courseId?",
                  changed."moduleVariantId" AS "variant?", changed."orderIndex" AS "orderIndex?",
                  changed."isLocked" AS "isLocked?", changed."dueAt" AS "dueAt?: Date",
                  changed."assignedAt" AS "assignedAt?: Date"
           FROM found LEFT JOIN changed ON true"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        req.params.get("courseId"),
        req.params.get("assignmentId"),
        options.order,
        options.locked,
        options.due.flatten().map(|date| date.0),
        options.due.is_some()
    );
    let Some(row) = req.proven(row.fetch_optional(&req.app.db)).await? else {
        return refuse(404, NO_ASSIGNMENT);
    };
    let assignment = (|| {
        Some(Assignment {
            id: row.id?,
            courseId: row.courseId?,
            moduleVariantId: row.variant?,
            orderIndex: row.orderIndex?,
            isLocked: row.isLocked?,
            dueAt: row.dueAt,
            assignedAt: row.assignedAt?,
            moduleVariant: None,
        })
    })();
    match assignment {
        Some(assignment) => Ok(Reply::ok(&assignment)),
        None => gone(),
    }
}

async fn remove(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS))]
    struct Deleted {
        deleted: bool,
    }
    let user = req.user()?;
    let deleted = sqlx::query_scalar!(
        r#"WITH found AS (
             SELECT a.id FROM "ClassModuleAssignment" a JOIN "Course" c ON c.id = a."courseId"
             WHERE a.id = $6 AND c.id = $5 AND c."teacherId" = $1 AND ($4 OR EXISTS (
               SELECT 1 FROM "User" WHERE id = $1 AND role = $2 AND "sessionVersion" = $3))
           ), deleted AS (
             DELETE FROM "ClassModuleAssignment" a USING found WHERE a.id = found.id
             RETURNING a.id)
           SELECT EXISTS (SELECT 1 FROM deleted) AS "deleted!" FROM found"#,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled(),
        req.params.get("courseId"),
        req.params.get("assignmentId")
    );
    match req.proven(deleted.fetch_optional(&req.app.db)).await? {
        Some(true) => Ok(Reply::ok(&Deleted { deleted: true })),
        Some(false) => gone(),
        None => refuse(404, NO_ASSIGNMENT),
    }
}
