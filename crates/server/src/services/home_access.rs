//! `backend/src/services/homeAccess.ts`: a parent's sign-in, bound to a child by
//! an emailed, single-use proof (#872).

use std::sync::LazyLock;
use std::time::Duration;

use aws_lc_rs::digest;
use serde::Serialize;
use sqlx::PgConnection;

use super::passwords;
use crate::db::{Date, Db, cuid, now_ms, transaction, within};
use crate::http::reply::{OrFail, Stop, refuse};
use crate::js::{self, Js};
use crate::routes::schemas::parsed;
use crate::zod::{Schema, boolean, literal, object, string, union};

/// Three days: long enough for a parent to find the mail.
const INVITE_MS: i64 = 72 * 60 * 60 * 1000;
/// 256 bits, which nobody guesses.
const TOKEN_BYTES: usize = 32;
/// An acceptance may wait longer than other transactions, because the class it
/// waits for may be being deleted.
const ACCEPT_WITHIN: Duration = Duration::from_secs(10);
const FAILED: &str = "Internal server error";
const REVOKED: &str = "invite_revoked";
const CONFIGURED: &str = "home_access_already_configured";
const EMAIL_IN_USE: &str = "email_in_use";

pub static TOKEN: LazyLock<Schema> = LazyLock::new(|| string().min(1).max(200));
static INVITE: LazyLock<Schema> =
    LazyLock::new(|| object([("adultEmail", email()), ("currentPassword", current())]));
static ACCEPT: LazyLock<Schema> = LazyLock::new(|| {
    object([
        ("token", TOKEN.clone()),
        ("email", email()),
        ("password", password()),
    ])
});
static CHANGE: LazyLock<Schema> = LazyLock::new(|| {
    object([
        ("currentPassword", current()),
        ("email", email().optional()),
        ("password", password().optional()),
        ("parentEmail", union([email(), literal("")]).optional()),
        ("managedByParent", boolean().optional()),
    ])
});

fn email() -> Schema {
    string()
        .trim()
        .lowercase()
        .email(Some("Invalid email"))
        .max_msg(255, "Email too long")
}

fn current() -> Schema {
    string().min_msg(1, "Current password is required").max(100)
}

/// What a password somebody chooses must have.
pub fn password() -> Schema {
    string()
        .min_msg(8, "Password must be at least 8 characters")
        .max_msg(100, "Password too long")
        .regex(
            |s| s.bytes().any(|b| b.is_ascii_uppercase()),
            Some("Password must contain at least one uppercase letter"),
        )
        .regex(
            |s| s.bytes().any(|b| b.is_ascii_lowercase()),
            Some("Password must contain at least one lowercase letter"),
        )
        .regex(
            |s| s.bytes().any(|b| b.is_ascii_digit()),
            Some("Password must contain at least one number"),
        )
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Done {
    ok: bool,
}
pub const DONE: Done = Done { ok: true };

/// A proof to mail: 64 hexadecimal digits.
pub fn new_token() -> Result<String, Stop> {
    let mut bytes = [0; TOKEN_BYTES];
    getrandom::fill(&mut bytes).map_err(|e| Stop::Unexpected(format!("random: {e}")))?;
    Ok(hex(&bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn text<'a>(body: &'a Js, key: &str) -> Option<&'a str> {
    body.get(key).and_then(Js::as_str)
}

/// An address somebody else has is a refusal; any other failure is ours.
fn or_in_use<T>(done: Result<T, sqlx::Error>) -> Result<T, Stop> {
    match done {
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => refuse(409, EMAIL_IN_USE),
        done => done.or_fail(FAILED),
    }
}

/// Only the SHA-256 of the emailed token is stored.
pub fn hash_token(token: &str) -> String {
    let hash = digest::digest(&digest::SHA256, token.as_bytes());
    hex(hash.as_ref())
}

/// What the accept page shows the holder of a proof.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "HomeAccessInvite"))]
pub struct Invite {
    studentFirstName: String,
    adultEmail: String,
    expiresAt: Date,
}

/// An invitation as it was read, with what authorized it.
struct Found {
    id: String,
    studentId: String,
    invitedById: String,
    courseId: Option<String>,
    enrollmentId: Option<String>,
    adultEmail: String,
    expiresAt: Date,
    used: bool,
    revoked: bool,
    child: String,
    has_icon: bool,
    /// The enrollment, class and teacher are as they were.
    authorized: bool,
}

impl Found {
    fn claimable(self) -> Result<Self, Stop> {
        check(self.used, self.revoked, self.expiresAt)?;
        if self.authorized {
            Ok(self)
        } else {
            refuse(410, REVOKED)
        }
    }
}

/// Why an invitation can no longer be claimed, in the order Node looked.
fn check(used: bool, revoked: bool, expires: Date) -> Result<(), Stop> {
    if used {
        refuse(409, "invite_used")
    } else if revoked {
        refuse(410, REVOKED)
    } else if expires.ms() <= now_ms() {
        refuse(410, "invite_expired")
    } else {
        Ok(())
    }
}

async fn find(db: &Db, token: &str) -> Result<Found, Stop> {
    let found = sqlx::query_as!(
        Found,
        r#"SELECT i.id, i."studentId", i."invitedById", i."courseId", i."enrollmentId",
                  i."adultEmail", i."expiresAt" AS "expiresAt: Date",
                  i."usedAt" IS NOT NULL AS "used!", i."revokedAt" IS NOT NULL AS "revoked!",
                  s.name AS child, COALESCE(s."loginIcon", '') <> '' AS "has_icon!",
                  EXISTS(SELECT 1 FROM "Enrollment" e
                         JOIN "Course" c ON c.id = e."courseId"
                         JOIN "User" t ON t.id = c."teacherId"
                         WHERE e.id = i."enrollmentId" AND e."studentId" = i."studentId"
                           AND e."courseId" = i."courseId" AND c."teacherId" = i."invitedById"
                           AND t.role = 'teacher') AS "authorized!"
           FROM "HomeAccessInvite" i JOIN "User" s ON s.id = i."studentId"
           WHERE i."tokenHash" = $1"#,
        hash_token(token)
    )
    .fetch_optional(db)
    .await
    .or_fail(FAILED)?;
    match found {
        Some(found) => found.claimable(),
        None => refuse(404, "invite_not_found"),
    }
}

/// The invitation, if it can still be claimed: unused, unrevoked, unexpired, and
/// the enrollment, class and teacher that authorized it are as they were.
pub async fn read_invite(db: &Db, token: &str) -> Result<Invite, Stop> {
    let invite = find(db, token).await?;
    Ok(Invite {
        studentFirstName: js::first_name(&invite.child).to_owned(),
        adultEmail: invite.adultEmail,
        expiresAt: invite.expiresAt,
    })
}

/// A child who can now also sign in at home.
#[derive(Debug)]
pub struct Bound {
    pub student: String,
    pub email: String,
    pub adult: String,
}

/// Binds a sign-in to the invited child: once, only while the relationship that
/// authorized the invitation lasts, and only if the child has none. Any refusal
/// leaves the invitation open and the child as they were.
pub async fn accept(db: &Db, body: &Js) -> Result<Bound, Stop> {
    let body = parsed(&ACCEPT, body)?;
    let given = |key| text(&body, key).unwrap_or_default();
    let started = Date::now();
    let invite = find(db, given("token")).await?;
    // Before the transaction, so that no lock is held for the time it takes.
    let password = passwords::hash(given("password")).await?;
    let accepted = transaction(db, async |tx| {
        claim(tx, &invite, started).await?;
        let bound = sqlx::query!(
            r#"UPDATE "User" SET email = $2, password = $3, "homeAccessEnabled" = true,
                      "managedByParent" = true, "parentEmail" = $4,
                      "accountMode" = $5::text::"AccountMode", "updatedAt" = $6
               WHERE id = $1 AND role = 'student' AND email IS NULL AND password IS NULL
                 AND NOT "homeAccessEnabled""#,
            invite.studentId,
            given("email"),
            password,
            invite.adultEmail,
            if invite.has_icon {
                "CLASS_CODE_PLUS_HOME_ACCESS"
            } else {
                "EMAIL_ONLY"
            },
            Date::now().0
        );
        if or_in_use(bound.execute(&mut *tx).await)?.rows_affected() != 1 {
            return refuse(409, CONFIGURED);
        }
        Ok(())
    });
    match within(ACCEPT_WITHIN, accepted).await {
        // Beginning, committing or waiting failed.
        Err(Stop::Unexpected(cause)) => {
            eprintln!("{FAILED}: {cause}");
            return refuse(500, FAILED);
        }
        done => done?,
    }
    Ok(Bound {
        student: invite.studentId,
        email: given("email").to_owned(),
        adult: invite.adultEmail,
    })
}

/// Marks the invitation used. The enrollment, the class and the teacher are locked
/// in this order first: ending any of them waits for the acceptance, and one that
/// has ended is seen. Deleting a class takes the enrollment before the invitation,
/// so the two cannot wait for each other.
async fn claim(tx: &mut PgConnection, invite: &Found, started: Date) -> Result<(), Stop> {
    let holds = sqlx::query!(
        r#"SELECT e.id FROM "Enrollment" e
           JOIN "Course" c ON c.id = e."courseId"
           JOIN "User" t ON t.id = c."teacherId"
           WHERE e.id = $1 AND e."studentId" = $2 AND e."courseId" = $3
             AND c."teacherId" = $4 AND t.role = 'teacher'
           FOR SHARE OF e, c, t"#,
        invite.enrollmentId,
        invite.studentId,
        invite.courseId,
        invite.invitedById
    );
    if holds
        .fetch_optional(&mut *tx)
        .await
        .or_fail(FAILED)?
        .is_none()
    {
        return refuse(410, REVOKED);
    }
    let claimed = sqlx::query!(
        r#"UPDATE "HomeAccessInvite" SET "usedAt" = $4
           WHERE id = $1 AND "enrollmentId" = $2 AND "courseId" = $3 AND "usedAt" IS NULL
             AND "revokedAt" IS NULL AND "expiresAt" > $4"#,
        invite.id,
        invite.enrollmentId,
        invite.courseId,
        started.0
    );
    let claimed = claimed.execute(&mut *tx).await.or_fail(FAILED)?;
    if claimed.rows_affected() == 1 {
        return Ok(());
    }
    let now = sqlx::query!(
        r#"SELECT "usedAt" IS NOT NULL AS "used!", "revokedAt" IS NOT NULL AS "revoked!",
                  "expiresAt" AS "expiresAt: Date"
           FROM "HomeAccessInvite" WHERE id = $1"#,
        invite.id
    );
    match now.fetch_optional(tx).await.or_fail(FAILED)? {
        None => refuse(404, "invite_not_found"),
        Some(now) => {
            check(now.used, now.revoked, now.expiresAt)?;
            refuse(410, REVOKED)
        }
    }
}

/// What a teacher sent to invite an adult.
#[derive(Debug)]
pub struct Asked {
    pub adult: String,
    pub password: String,
}

pub fn asked(body: &Js) -> Result<Asked, Stop> {
    let body = parsed(&INVITE, body)?;
    let given = |key| text(&body, key).unwrap_or_default().to_owned();
    Ok(Asked {
        adult: given("adultEmail"),
        password: given("currentPassword"),
    })
}

/// The teacher, their class and the child in it, as far as each is there.
#[derive(Debug)]
pub struct Ground {
    role: String,
    password: Option<String>,
    course: Option<String>,
    enrollment: Option<String>,
    child: Option<String>,
    child_role: Option<String>,
    has_login: Option<bool>,
}

impl Ground {
    pub async fn find(
        db: &Db,
        teacher: &str,
        course: &str,
        student: &str,
    ) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as!(
            Self,
            r#"SELECT t.role, t.password, c.id AS "course?", e.id AS "enrollment?",
                      s.name AS "child?", s.role AS "child_role?",
                      (s.email IS NOT NULL OR s.password IS NOT NULL OR s."homeAccessEnabled")
                        AS has_login
               FROM "User" t
               LEFT JOIN "Course" c ON c.id = $2 AND c."teacherId" = t.id
               LEFT JOIN "Enrollment" e ON e."courseId" = c.id AND e."studentId" = $3
               LEFT JOIN "User" s ON s.id = e."studentId"
               WHERE t.id = $1"#,
            teacher,
            course,
            student
        )
        .fetch_optional(db)
        .await
    }

    /// Whether the teacher has just given their own password.
    pub async fn proven_by(&self, password: &str) -> Result<bool, Stop> {
        match self.password.as_deref().filter(|p| !p.is_empty()) {
            Some(stored) if self.role == "teacher" => passwords::matches(password, stored).await,
            _ => Ok(false),
        }
    }
}

/// An invitation that has been stored. Only its holder's mail has the token.
#[derive(Debug)]
pub struct Issued {
    id: String,
    pub token: String,
    pub expires: Date,
    pub child: String,
}

/// Invites an adult to set up a sign-in for a child who has none. It ends every
/// open invitation of the child: one sent to a wrong address must not stay good.
pub async fn invite(
    db: &Db,
    ground: Ground,
    teacher: &str,
    student: &str,
    adult: &str,
) -> Result<Issued, Stop> {
    let Some(course) = ground.course else {
        return refuse(404, "course_not_found");
    };
    let is_student = ground.child_role.as_deref() == Some("student");
    let Some(enrollment) = ground.enrollment.filter(|_| is_student) else {
        return refuse(404, "student_not_enrolled");
    };
    if ground.has_login == Some(true) {
        return refuse(409, CONFIGURED);
    }
    let (id, token, now) = (cuid(), new_token()?, now_ms());
    let expires = Date::from_ms(now + INVITE_MS);
    let stored = sqlx::query!(
        r#"WITH ended AS (
             UPDATE "HomeAccessInvite" SET "revokedAt" = $9
             WHERE "studentId" = $2 AND "usedAt" IS NULL AND "revokedAt" IS NULL RETURNING id)
           INSERT INTO "HomeAccessInvite"
             (id, "studentId", "invitedById", "courseId", "enrollmentId", "adultEmail", "tokenHash",
              "expiresAt", "createdAt")
           SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9 FROM (SELECT count(*) FROM ended) AS first"#,
        id,
        student,
        teacher,
        course,
        enrollment,
        adult,
        hash_token(&token),
        expires.0,
        Date::from_ms(now).0
    );
    match stored.execute(db).await {
        // The child left the class since it was read.
        Err(sqlx::Error::Database(e)) if e.is_foreign_key_violation() => {
            return refuse(404, "student_not_enrolled");
        }
        stored => stored.or_fail(FAILED)?,
    };
    Ok(Issued {
        id,
        token,
        expires,
        child: js::first_name(&ground.child.unwrap_or_default()).to_owned(),
    })
}

/// Takes back an invitation that reached nobody.
pub async fn discard(db: &Db, invite: &Issued) -> Result<(), Stop> {
    sqlx::query!(
        r#"DELETE FROM "HomeAccessInvite" WHERE id = $1 AND "usedAt" IS NULL"#,
        invite.id
    )
    .execute(db)
    .await
    .or_fail(FAILED)?;
    Ok(())
}

/// The home sign-in as its holder sees it.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "HomeAccess"))]
pub struct Home {
    id: String,
    email: Option<String>,
    homeAccessEnabled: bool,
    managedByParent: bool,
    parentEmail: Option<String>,
    #[cfg_attr(test, ts(type = "AccountMode"))]
    accountMode: String,
}

/// What a change needs to know first.
#[derive(Debug)]
pub struct Holder {
    role: String,
    password: Option<String>,
    homeAccessEnabled: bool,
}

impl Holder {
    pub async fn find(db: &Db, id: &str) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as!(
            Self,
            r#"SELECT role, password, "homeAccessEnabled" FROM "User" WHERE id = $1"#,
            id
        )
        .fetch_optional(db)
        .await
    }
}

/// A change to the home sign-in, before it is known whose.
#[derive(Debug)]
pub struct Change(Js);

impl Change {
    pub fn asked(body: &Js) -> Result<Self, Stop> {
        parsed(&CHANGE, body).map(Self)
    }

    fn fields(&self) -> impl Iterator<Item = &'static str> {
        let all = ["email", "password", "parentEmail", "managedByParent"];
        all.into_iter().filter(|key| self.0.get(key).is_some())
    }

    /// Changes it and says which fields, or nothing if the current password is
    /// wrong. The old hash is in the condition: of two changes at once the second
    /// no longer knows the password.
    pub async fn apply(
        &self,
        db: &Db,
        id: &str,
        holder: Option<Holder>,
    ) -> Result<Option<(Home, Vec<&'static str>)>, Stop> {
        let given = |key| text(&self.0, key);
        let holder = holder.filter(|h| h.role == "student" && h.homeAccessEnabled);
        let Some(old) = holder.and_then(|h| h.password).filter(|p| !p.is_empty()) else {
            return refuse(403, "home_access_not_enabled");
        };
        if !passwords::matches(given("currentPassword").unwrap_or_default(), &old).await? {
            return Ok(None);
        }
        let fields: Vec<_> = self.fields().collect();
        if fields.is_empty() {
            return refuse(400, "nothing_to_update");
        }
        let new = match given("password") {
            Some(new) => Some(passwords::hash(new).await?),
            None => None,
        };
        let parent = given("parentEmail");
        let changed = sqlx::query_as!(
            Home,
            r#"UPDATE "User" SET email = COALESCE($3, email), password = COALESCE($4, password),
                      "parentEmail" = CASE WHEN $5 THEN $6 ELSE "parentEmail" END,
                      "managedByParent" = COALESCE($7, "managedByParent"), "updatedAt" = $8
               WHERE id = $1 AND password = $2
               RETURNING id, email, "homeAccessEnabled", "managedByParent", "parentEmail",
                         "accountMode"::text AS "accountMode!""#,
            id,
            old,
            given("email"),
            new,
            parent.is_some(),
            parent.filter(|p| !p.is_empty()),
            self.0.get("managedByParent").and_then(Js::as_bool),
            Date::now().0
        );
        let home = or_in_use(changed.fetch_optional(db).await)?;
        Ok(home.map(|home| (home, fields)))
    }
}
