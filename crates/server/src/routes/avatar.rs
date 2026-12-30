//! `backend/src/routes/avatar.ts`.

use std::sync::LazyLock;

use brightboost_shared::progression::advanced::{
    BIOTRAIL_ACTIVITY_ID, QUBIT_COVE_ACTIVITY_ID, SPARBOTS_ACTIVITY_ID,
};
use brightboost_shared::progression::stem_set_ids::STEM_SET_3_IDS;
use serde::Serialize;

use crate::db::{self, Db, Json, cuid};
use crate::http::reply::{Answer, OrFail, Reply, Stop, Typed};
use crate::http::route::{By, Req, Route, get, post};
use crate::js::Js;
use crate::services::progress;
use crate::services::rewards::{self, Avatar};
use crate::zod::{Schema, enumeration, object};

pub fn routes() -> Vec<Route> {
    vec![
        get("/api/avatar/specialty-status", specialty_status)
            .auth()
            .reads(),
        get("/api/user/xp", xp).auth().reads(),
        get("/api/avatar/me", own).auth().reads(),
        post("/api/avatar/select-archetype", specialize)
            .auth()
            .limit(|l| &l.sensitive_ops, By::Ip)
            .reads(),
    ]
}

async fn specialty_status(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "SpecialtyStatus"))]
    struct Status {
        unlocked: bool,
        completed: usize,
        required: usize,
        biotrailCompleted: bool,
        sparbotsCompleted: bool,
        qubitCoveCompleted: bool,
        #[cfg_attr(test, ts(type = "Archetype | null"))]
        specialty: Option<String>,
    }
    let standing = progress::standing(&req.app.db, &req.user()?.id);
    let standing = req
        .beside_session(standing)
        .await?
        .or_fail("Could not load specialty status")?;
    let done = |id: &str| standing.completed.contains(id);
    let completed = STEM_SET_3_IDS.iter().filter(|id| done(id)).count();
    Ok(Reply::ok(&Status {
        unlocked: completed == STEM_SET_3_IDS.len(),
        completed,
        required: STEM_SET_3_IDS.len(),
        biotrailCompleted: done(BIOTRAIL_ACTIVITY_ID),
        sparbotsCompleted: done(SPARBOTS_ACTIVITY_ID),
        qubitCoveCompleted: done(QUBIT_COVE_ACTIVITY_ID),
        specialty: standing.specialty,
    }))
}

/// A learner without an avatar gets one here too, worth what they have finished.
async fn xp(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "OwnXp"))]
    struct Body {
        currentXp: i32,
    }
    let (db, id) = (&req.app.db, &req.user()?.id);
    let avatar = req.beside_session(rewards::avatar_of(db, id)).await?;
    let avatar = match avatar.or_fail("Internal server error")? {
        Some(avatar) => avatar,
        None => {
            let made = rewards::make_avatar(db, id).await;
            made.or_fail("Internal server error")?.0
        }
    };
    Ok(Reply::ok(&Body {
        currentXp: avatar.xp,
    }))
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
struct Ability {
    id: String,
    name: String,
    #[cfg_attr(test, ts(type = "Archetype"))]
    archetype: String,
    reqLevel: i32,
    config: Json,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "UnlockedAbility"))]
struct Unlocked {
    id: String,
    avatarId: String,
    abilityId: String,
    equipped: bool,
    Ability: Ability,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "AvatarWithAbilities"))]
struct WithAbilities {
    #[serde(flatten)]
    avatar: Avatar,
    unlockedAbilities: Vec<Unlocked>,
}

async fn with_abilities<'e>(
    db: impl sqlx::PgExecutor<'e>,
    student: &str,
) -> Result<Option<WithAbilities>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"SELECT v.id, v.stage::text AS "stage!", v.archetype::text, v.level, v.xp, v.hp,
                  v.energy, v.speed, v.control, v.focus, u.id AS "unlocked?",
                  u."abilityId" AS "ability?", u.equipped AS "equipped?", b.name AS "name?",
                  b.archetype::text AS ability_archetype, b."reqLevel" AS "level_needed?",
                  b.config::text AS "config: Json"
           FROM "Avatar" v
           LEFT JOIN LATERAL (SELECT * FROM "UnlockedAbility" WHERE "avatarId" = v.id OFFSET 0) u
                  ON true
           LEFT JOIN "Ability" b ON b.id = u."abilityId"
           WHERE v."studentId" = $1"#,
        student
    )
    .fetch_all(db)
    .await?;
    let mut found: Option<WithAbilities> = None;
    for row in rows {
        let one = found.get_or_insert_with(|| WithAbilities {
            avatar: Avatar {
                id: row.id,
                studentId: student.to_owned(),
                stage: row.stage,
                archetype: row.archetype,
                level: row.level,
                xp: row.xp,
                hp: row.hp,
                energy: row.energy,
                speed: row.speed,
                control: row.control,
                focus: row.focus,
            },
            unlockedAbilities: Vec::new(),
        });
        let unlocked = (|| {
            let abilityId = row.ability?;
            Some(Unlocked {
                id: row.unlocked?,
                avatarId: one.avatar.id.clone(),
                abilityId: abilityId.clone(),
                equipped: row.equipped?,
                Ability: Ability {
                    id: abilityId,
                    name: row.name?,
                    archetype: row.ability_archetype?,
                    reqLevel: row.level_needed?,
                    config: row.config?,
                },
            })
        })();
        one.unlockedAbilities.extend(unlocked);
    }
    Ok(found)
}

/// The learner's avatar. It is made on first sight, and one that lost its XP
/// gets back what the finished activities are worth.
async fn own(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "OwnAvatar"))]
    struct Body {
        avatar: Option<WithAbilities>,
    }
    let (db, id) = (&req.app.db, &req.user()?.id);
    let avatar = req.beside_session(with_abilities(db, id)).await?;
    let mut avatar = avatar.or_fail("Internal server error")?;
    let changed = match &avatar {
        None => rewards::make_avatar(db, id).await.map(|_| true),
        Some(found) if found.avatar.xp == 0 => rewards::repair(db, &found.avatar).await,
        Some(_) => Ok(false),
    };
    if changed.or_fail("Internal server error")? {
        avatar = with_abilities(db, id)
            .await
            .or_fail("Internal server error")?;
    }
    Ok(Reply::ok(&Body { avatar }))
}

static CHOICE: LazyLock<Schema> =
    LazyLock::new(|| object([("archetype", enumeration(&["AI", "QUANTUM", "BIOTECH"]))]));

/// Chooses the specialty, once, after Set 3.
async fn specialize(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    struct Locked {
        error: &'static str,
        message: &'static str,
    }
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ChosenSpecialty"))]
    struct Body {
        avatar: Option<WithAbilities>,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        upgraded: Option<bool>,
    }
    let choice = match CHOICE.parse(&req.body) {
        Ok(choice) => choice,
        Err(issues) => {
            #[derive(Serialize)]
            struct Invalid {
                error: Vec<crate::zod::Issue>,
            }
            return Ok(Reply::refusal(400, &Invalid { error: issues }));
        }
    };
    let archetype = choice.get("archetype").and_then(Js::as_str);
    let (db, id) = (&req.app.db, &req.user()?.id);
    let standing = req.beside_session(progress::standing(db, id)).await?;
    let standing = standing.or_fail("Internal server error")?;
    if !STEM_SET_3_IDS
        .iter()
        .all(|id| standing.completed.contains(*id))
    {
        return Ok(Reply::refusal(
            403,
            &Locked {
                error: "Specialization locked",
                message: "Complete STEM Set 3 before choosing a specialization.",
            },
        ));
    }
    let chosen = choose(db, id, archetype.unwrap_or_default()).await;
    let Some((avatar, is_new)) = chosen.map_err(|stop| match stop {
        Stop::Unexpected(cause) => {
            eprintln!("Select archetype error: {cause}");
            Reply::error(500, "Internal server error").into()
        }
        reply => reply,
    })?
    else {
        return crate::http::reply::refuse(400, "Avatar already specialized");
    };
    Ok(Reply::ok(&Body {
        avatar,
        upgraded: (!is_new).then_some(true),
    }))
}

/// Of several choices at once one is made: only a GENERAL avatar can take it.
/// The flag says whether the avatar is new.
async fn choose(
    db: &Db,
    student: &str,
    archetype: &str,
) -> Result<Option<(Option<WithAbilities>, bool)>, Stop> {
    db::in_time(db::transaction(db, async |tx| {
        let id = cuid();
        let chosen = sqlx::query!(
            r#"INSERT INTO "Avatar" AS a (id, "studentId", stage, archetype)
               VALUES ($1, $2, 'SPECIALIZED', $3::text::"Archetype")
               ON CONFLICT ("studentId") DO UPDATE
                 SET stage = 'SPECIALIZED', archetype = EXCLUDED.archetype
                 WHERE a.stage = 'GENERAL'
               RETURNING id, level"#,
            id,
            student,
            archetype
        )
        .fetch_optional(&mut *tx)
        .await?;
        let Some(chosen) = chosen else {
            return Ok(None);
        };
        rewards::unlock(tx, &chosen.id, archetype, chosen.level).await?;
        let avatar = with_abilities(&mut *tx, student).await?;
        Ok(Some((avatar, chosen.id == id)))
    }))
    .await
}
