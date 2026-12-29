//! Measurement slice, not product code: six real Bright Boost endpoints behind the real middleware,
//! in two variants. `straight` issues the statements the Express server issues; `folded` answers the
//! same contract in fewer round trips.
use std::{collections::HashMap, net::SocketAddr, sync::{Arc, Mutex, LazyLock}, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};
use axum::{Router, body::{Body, Bytes}, extract::{ConnectInfo, State}, http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header}, response::Response, routing::{get, post}};
use base64::Engine as _;
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;
use sqlx::{FromRow, PgPool, Row, postgres::PgPoolOptions};
use time::PrimitiveDateTime;

#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

const SET3: [&str; 5] = ["track-maker", "great-work", "echo-avenue", "waterworks", "biome-buddy"];
const BIOTRAIL: &str = "biotrail";
const SPARBOTS: &str = "sparbots";
const QUBIT: &str = "qubit_cove";
const WINDOW: Duration = Duration::from_secs(900);
const LIMIT: u32 = 1000;

struct Shard { map: HashMap<String, (u32, Instant)> }
struct App { sessions: Option<Mutex<HashMap<(String, String, i64), Instant>>>, db: PgPool, folded: bool, dec: DecodingKey, enc: EncodingKey, val: Validation, shards: Vec<Mutex<Shard>>, modules: Mutex<Option<(Bytes, Instant)>> }
type S = State<Arc<App>>;

#[derive(Deserialize, Serialize, Clone)]
struct Claims { id: String, role: String, #[serde(default)] auth: Option<String>, #[serde(default)] sv: i64, iat: u64, exp: u64 }

/// JavaScript's `Date.prototype.toISOString`: always three fractional digits and a `Z`.
fn iso(t: &PrimitiveDateTime) -> String {
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z", t.year(), t.month() as u8, t.day(), t.hour(), t.minute(), t.second(), t.millisecond())
}
fn ser_iso<Z: Serializer>(t: &PrimitiveDateTime, s: Z) -> Result<Z::Ok, Z::Error> { s.serialize_str(&iso(t)) }
fn ser_iso_opt<Z: Serializer>(t: &Option<PrimitiveDateTime>, s: Z) -> Result<Z::Ok, Z::Error> { match t { Some(t) => s.serialize_str(&iso(t)), None => s.serialize_none() } }
fn now() -> PrimitiveDateTime { let n = time::OffsetDateTime::now_utc(); let n = n.replace_millisecond(n.millisecond()).unwrap(); PrimitiveDateTime::new(n.date(), n.time()) }
fn cuid() -> String {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let ms = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64;
    let mut r = [0u8; 8]; aws_lc_rs::rand::fill(&mut r).unwrap();
    let b36 = |mut n: u64, w: usize| { let mut v = vec![b'0'; w]; for i in (0..w).rev() { let d = (n % 36) as u8; v[i] = if d < 10 { b'0' + d } else { b'a' + d - 10 }; n /= 36; } String::from_utf8(v).unwrap() };
    format!("c{}{}{}", b36(ms, 8), b36(N.fetch_add(1, std::sync::atomic::Ordering::Relaxed), 4), b36(u64::from_le_bytes(r), 12))
}

static FIXED: LazyLock<Vec<(HeaderName, HeaderValue)>> = LazyLock::new(|| [
    ("content-security-policy", "default-src 'self';img-src 'self' data: cdn.gpteng.co api.dicebear.com stub-bucket.s3.amazonaws.com quantumai.google;script-src 'self' cdn.gpteng.co quantumai.google;style-src 'self' 'unsafe-inline';connect-src 'self' cl-quantum-game.appspot.com;object-src 'none';frame-ancestors 'none';base-uri 'self';form-action 'self';upgrade-insecure-requests;font-src 'self' https: data:;script-src-attr 'none'"),
    ("cross-origin-opener-policy", "same-origin"), ("cross-origin-resource-policy", "cross-origin"), ("origin-agent-cluster", "?1"),
    ("referrer-policy", "strict-origin-when-cross-origin"), ("strict-transport-security", "max-age=31536000; includeSubDomains; preload"),
    ("x-content-type-options", "nosniff"), ("x-dns-prefetch-control", "off"), ("x-download-options", "noopen"), ("x-frame-options", "DENY"),
    ("x-permitted-cross-domain-policies", "none"), ("x-xss-protection", "0"),
    ("permissions-policy", "geolocation=(), microphone=(), camera=(), payment=(), usb=(), magnetometer=(), accelerometer=(), gyroscope=()"),
    ("vary", "Origin, Accept-Encoding"), ("access-control-allow-credentials", "true"), ("content-type", "application/json; charset=utf-8"),
].into_iter().map(|(k, v)| (HeaderName::from_static(k), HeaderValue::from_static(v))).collect());

const ORIGINS: [&str; 2] = ["http://localhost:5173", "http://localhost:3000"];
struct Rate { limited: bool, left: u32, reset: u64 }
fn rate(app: &App, h: &HeaderMap, peer: SocketAddr) -> Rate {
    // `trust proxy 1`: the last hop's address.
    let ip = h.get("x-forwarded-for").and_then(|v| v.to_str().ok()).and_then(|v| v.rsplit(',').next()).map(|s| s.trim().to_owned()).unwrap_or_else(|| peer.ip().to_string());
    let shard = ip.bytes().fold(0usize, |a, b| a.wrapping_mul(31).wrapping_add(b as usize)) % app.shards.len();
    let mut s = app.shards[shard].lock().unwrap(); let t = Instant::now();
    let e = s.map.entry(ip).or_insert((0, t + WINDOW));
    if e.1 <= t { *e = (0, t + WINDOW); }
    e.0 += 1;
    Rate { limited: e.0 > LIMIT, left: LIMIT.saturating_sub(e.0), reset: (e.1 - t).as_secs_f64().ceil() as u64 }
}
fn reply(r: Option<&Rate>, req: &HeaderMap, code: StatusCode, body: Bytes, cached: bool) -> Response {
    let mut out = Response::new(Body::empty()); *out.status_mut() = code; let h = out.headers_mut();
    for (k, v) in FIXED.iter() { h.insert(k.clone(), v.clone()); }
    if let Some(r) = r {
        h.insert("ratelimit-limit", HeaderValue::from_static("1000")); h.insert("ratelimit-policy", HeaderValue::from_static("1000;w=900"));
        h.insert("ratelimit-remaining", r.left.into()); h.insert("ratelimit-reset", r.reset.into());
        if cached { h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=300")); }
        else { h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store, no-cache, must-revalidate, proxy-revalidate")); h.insert(header::PRAGMA, HeaderValue::from_static("no-cache")); h.insert(header::EXPIRES, HeaderValue::from_static("0")); }
    }
    let d = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA1_FOR_LEGACY_USE_ONLY, &body);
    let b = base64::engine::general_purpose::STANDARD.encode(d.as_ref());
    let tag = format!("W/\"{:x}-{}\"", body.len(), &b[..27]);
    let same = req.get(header::IF_NONE_MATCH).is_some_and(|v| v.as_bytes() == tag.as_bytes());
    h.insert(header::ETAG, HeaderValue::from_str(&tag).unwrap());
    if let Some(o) = req.get(header::ORIGIN) && ORIGINS.iter().any(|a| a.as_bytes() == o.as_bytes()) { h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, o.clone()); }
    let gz = body.len() >= 1024 && req.get(header::ACCEPT_ENCODING).and_then(|v| v.to_str().ok()).is_some_and(|v| v.contains("gzip"));
    let body = if gz && !same { h.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip")); let mut e = flate2::write::GzEncoder::new(Vec::with_capacity(body.len() / 3), flate2::Compression::default()); std::io::Write::write_all(&mut e, &body).unwrap(); e.finish().unwrap().into() } else { body };
    if same && code == StatusCode::OK { *out.status_mut() = StatusCode::NOT_MODIFIED; } else { *out.body_mut() = Body::from(body); }
    out
}
fn json<T: Serialize>(v: &T) -> Bytes { serde_json::to_vec(v).unwrap().into() }
type Fail = (StatusCode, &'static str);
fn dbfail<E: std::fmt::Display>(e: E) -> Fail { eprintln!("db: {e}"); (StatusCode::INTERNAL_SERVER_ERROR, r#"{"error":"Internal server error"}"#) }
const FORBIDDEN: Fail = (StatusCode::FORBIDDEN, r#"{"error":"forbidden_invalid_token"}"#);

fn claims(app: &App, h: &HeaderMap) -> Result<Claims, Fail> {
    let t = h.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.split(' ').nth(1)).ok_or((StatusCode::UNAUTHORIZED, r#"{"error":"unauthorized"}"#))?;
    let c = jsonwebtoken::decode::<Claims>(t, &app.dec, &app.val).map_err(|_| FORBIDDEN)?.claims;
    if !matches!(c.role.as_str(), "student" | "teacher" | "admin") || !(0..=2147483647).contains(&c.sv) { return Err(FORBIDDEN); }
    Ok(c)
}
async fn session(app: &App, c: &Claims) -> Result<(), Fail> {
    let Some(cache) = &app.sessions else { return session_db(app, c).await };
    let key = (c.id.clone(), c.role.clone(), c.sv);
    if cache.lock().unwrap().get(&key).is_some_and(|t| t.elapsed() < Duration::from_secs(5)) { return Ok(()); }
    session_db(app, c).await?; cache.lock().unwrap().insert(key, Instant::now()); Ok(())
}
async fn session_db(app: &App, c: &Claims) -> Result<(), Fail> {
    match sqlx::query(r#"SELECT "id" FROM "User" WHERE "id"=$1 AND "role"=$2 AND "sessionVersion"=$3 LIMIT 1"#).bind(&c.id).bind(&c.role).bind(c.sv as i32).fetch_optional(&app.db).await {
        Ok(Some(_)) => Ok(()), Ok(None) => Err(FORBIDDEN), Err(_) => Err((StatusCode::SERVICE_UNAVAILABLE, r#"{"error":"session_check_unavailable"}"#)),
    }
}
macro_rules! route { ($name:ident, $inner:ident, $cached:expr) => {
    async fn $name(State(app): S, ConnectInfo(peer): ConnectInfo<SocketAddr>, h: HeaderMap, body: Bytes) -> Response {
        let r = rate(&app, &h, peer);
        if r.limited { return reply(Some(&r), &h, StatusCode::TOO_MANY_REQUESTS, Bytes::from_static(b"\"limited\""), false); }
        match $inner(&app, &h, body).await { Ok(b) => reply(Some(&r), &h, StatusCode::OK, b, $cached), Err((c, m)) => reply(Some(&r), &h, c, Bytes::from_static(m.as_bytes()), false) }
    }
}}
route!(modules, modules_in, true); route!(status, status_in, false); route!(courses, courses_in, false); route!(home, home_in, false); route!(login, login_in, false); route!(complete, complete_in, false); route!(ready, ready_in, false);
async fn health(h: HeaderMap) -> Response { reply(None, &h, StatusCode::OK, Bytes::from_static(br#"{"status":"ok","sharedEngine":"greatwork-engine-stub-730@0.0.0"}"#), false) }
async fn ready_in(app: &App, _: &HeaderMap, _: Bytes) -> Result<Bytes, Fail> { sqlx::query("SELECT 1").execute(&app.db).await.map_err(dbfail)?; Ok(Bytes::from_static(br#"{"status":"ready"}"#)) }

#[derive(FromRow, Serialize)] struct Module { id: String, slug: String, title: String, description: Option<String>, level: Option<String>, published: bool }
async fn modules_in(app: &App, h: &HeaderMap, _: Bytes) -> Result<Bytes, Fail> {
    let c = claims(app, h)?; session(app, &c).await?;
    if let Some((b, t)) = app.modules.lock().unwrap().as_ref() && t.elapsed() < Duration::from_secs(300) { return Ok(b.clone()); }
    let m: Vec<Module> = sqlx::query_as(r#"SELECT id,slug,title,description,level,published FROM "Module" WHERE published ORDER BY level ASC"#).fetch_all(&app.db).await.map_err(dbfail)?;
    let b = json(&m); *app.modules.lock().unwrap() = Some((b.clone(), Instant::now())); Ok(b)
}

#[derive(Serialize)] #[serde(rename_all = "camelCase")]
struct Status { unlocked: bool, completed: usize, required: usize, biotrail_completed: bool, sparbots_completed: bool, qubit_cove_completed: bool, specialty: Option<String> }
async fn status_in(app: &App, h: &HeaderMap, _: Bytes) -> Result<Bytes, Fail> {
    let c = claims(app, h)?;
    let (ids, avatar): (Vec<String>, Option<(String, Option<String>)>) = if app.folded {
        let r = sqlx::query(r#"SELECT ARRAY(SELECT "activityId" FROM "Progress" p WHERE p."studentId"=u.id AND p.status='COMPLETED') ids, a.stage::text stage, a.archetype::text archetype FROM "User" u LEFT JOIN "Avatar" a ON a."studentId"=u.id WHERE u.id=$1 AND u.role=$2 AND u."sessionVersion"=$3"#)
            .bind(&c.id).bind(&c.role).bind(c.sv as i32).fetch_optional(&app.db).await.map_err(dbfail)?.ok_or(FORBIDDEN)?;
        (r.get("ids"), r.get::<Option<String>, _>("stage").map(|s| (s, r.get("archetype"))))
    } else {
        session(app, &c).await?;
        tokio::try_join!(
            sqlx::query_scalar(r#"SELECT "activityId" FROM "Progress" WHERE "studentId"=$1 AND status='COMPLETED'"#).bind(&c.id).fetch_all(&app.db),
            sqlx::query_as(r#"SELECT stage::text, archetype::text FROM "Avatar" WHERE "studentId"=$1"#).bind(&c.id).fetch_optional(&app.db)
        ).map_err(dbfail)?
    };
    let has = |x: &str| ids.iter().any(|i| i == x);
    let completed = SET3.iter().filter(|i| has(i)).count();
    Ok(json(&Status { unlocked: completed == SET3.len(), completed, required: SET3.len(), biotrail_completed: has(BIOTRAIL), sparbots_completed: has(SPARBOTS), qubit_cove_completed: has(QUBIT), specialty: avatar.and_then(|(s, a)| if s == "SPECIALIZED" { a } else { None }) }))
}

#[derive(FromRow, Serialize)] #[serde(rename_all = "camelCase")] #[sqlx(rename_all = "camelCase")]
struct Course { id: String, name: String, join_code: String, kind: String, enrollment_count: i64, #[serde(serialize_with = "ser_iso")] created_at: PrimitiveDateTime }
const NOT_TEACHER: Fail = (StatusCode::FORBIDDEN, r#"{"error":"forbidden"}"#);
async fn courses_in(app: &App, h: &HeaderMap, _: Bytes) -> Result<Bytes, Fail> {
    let c = claims(app, h)?;
    if app.folded {
        let rows = sqlx::query(r#"SELECT c.id, c.name, c."joinCode", c.kind, c."createdAt", (SELECT count(*) FROM "Enrollment" e WHERE e."courseId"=c.id) n FROM "User" u LEFT JOIN "Course" c ON c."teacherId"=u.id WHERE u.id=$1 AND u.role=$2 AND u."sessionVersion"=$3 ORDER BY c."createdAt" DESC"#)
            .bind(&c.id).bind(&c.role).bind(c.sv as i32).fetch_all(&app.db).await.map_err(dbfail)?;
        if rows.is_empty() { return Err(FORBIDDEN); }
        if c.role == "student" { return Err(NOT_TEACHER); }
        let v: Vec<Course> = rows.iter().filter_map(|r| r.get::<Option<String>, _>(0).map(|id| Course { id, name: r.get(1), join_code: r.get(2), kind: r.get(3), created_at: r.get(4), enrollment_count: r.get(5) })).collect();
        return Ok(json(&v));
    }
    session(app, &c).await?;
    if c.role == "student" { return Err(NOT_TEACHER); }
    let v: Vec<Course> = sqlx::query_as(r#"SELECT c.id,c.name,c."joinCode",c.kind,c."createdAt",coalesce(n.n,0) "enrollmentCount" FROM "Course" c LEFT JOIN (SELECT "courseId",count(*) n FROM "Enrollment" GROUP BY "courseId") n ON n."courseId"=c.id WHERE c."teacherId"=$1 ORDER BY c."createdAt" DESC"#).bind(&c.id).fetch_all(&app.db).await.map_err(dbfail)?;
    Ok(json(&v))
}

#[derive(FromRow, Serialize)] #[serde(rename_all = "camelCase")] #[sqlx(rename_all = "camelCase")]
struct Milestone { id: String, user_id: String, track_slug: String, module_slug: String, status: String, score: Option<i32>, #[serde(serialize_with = "ser_iso_opt")] completed_at: Option<PrimitiveDateTime>, artifacts: Option<Value>, #[serde(serialize_with = "ser_iso")] created_at: PrimitiveDateTime, #[serde(serialize_with = "ser_iso")] updated_at: PrimitiveDateTime, hook_completed: bool, reading_completed: bool, lesson_completed: bool, practice_completed: bool, homework_submitted: bool, homework_response: Option<String>, quiz_completed: bool, quiz_score: Option<i32>, time_spent_minutes: i32 }
#[derive(Serialize)] #[serde(rename_all = "camelCase")] struct HomeUser { name: String, age_band: Option<String>, user_type: String }
#[derive(Serialize)] #[serde(rename_all = "camelCase")] struct Consent { accepted: bool, new_tracks: Vec<String> }
#[derive(Serialize)] #[serde(rename_all = "camelCase")] struct HomeEnrollment { cohort_id: String, cohort_name: String, band: String, track_ids: Vec<String>, site_partner: Option<String>, consent: Consent }
#[derive(Serialize)] #[serde(rename_all = "camelCase")] struct Home<'a> { user: Option<HomeUser>, enrollments: Vec<HomeEnrollment>, milestones: &'a [Milestone], recent_activity: &'a [Milestone] }
const MS: &str = r#"SELECT id,"userId","trackSlug","moduleSlug",status,score,"completedAt",artifacts,"createdAt","updatedAt","hookCompleted","readingCompleted","lessonCompleted","practiceCompleted","homeworkSubmitted","homeworkResponse","quizCompleted","quizScore","timeSpentMinutes" FROM "PathwayMilestone" WHERE "userId"=$1 ORDER BY "createdAt" DESC"#;
const ENR: &str = r#"SELECT c.id,c.name,c.band,c."trackIds",c."sitePartner",e."acceptedAt",e."trackBoundaries" FROM "PathwayEnrollment" e JOIN "PathwayCohort" c ON c.id=e."cohortId" WHERE e."userId"=$1 AND e.status='active'"#;
fn enrollment(r: &sqlx::postgres::PgRow) -> HomeEnrollment {
    // Consent arithmetic for the seeded shape only (accepted, no boundary recorded): the full rule is Step 2's.
    let tracks: Vec<String> = r.get(3);
    HomeEnrollment { cohort_id: r.get(0), cohort_name: r.get(1), band: r.get(2), track_ids: tracks.clone(), site_partner: r.get(4), consent: Consent { accepted: r.get::<Option<PrimitiveDateTime>, _>(5).is_some(), new_tracks: tracks } }
}
async fn home_in(app: &App, h: &HeaderMap, _: Bytes) -> Result<Bytes, Fail> {
    let c = claims(app, h)?;
    let user = |r: &sqlx::postgres::PgRow| HomeUser { name: r.get("name"), age_band: r.get("ageBand"), user_type: r.get("userType") };
    let (u, e, m): (Option<HomeUser>, Vec<HomeEnrollment>, Vec<Milestone>) = if app.folded {
        // The session check rides on the user row; the two lists go out beside it.
        let (u, e, m) = tokio::try_join!(
            sqlx::query(r#"SELECT name,"ageBand","userType" FROM "User" WHERE id=$1 AND role=$2 AND "sessionVersion"=$3"#).bind(&c.id).bind(&c.role).bind(c.sv as i32).fetch_optional(&app.db),
            sqlx::query(ENR).bind(&c.id).fetch_all(&app.db), sqlx::query_as::<_, Milestone>(MS).bind(&c.id).fetch_all(&app.db)).map_err(dbfail)?;
        let u = u.ok_or(FORBIDDEN)?; (Some(user(&u)), e.iter().map(enrollment).collect(), m)
    } else {
        session(app, &c).await?;
        let (e, m, u) = tokio::try_join!(sqlx::query(ENR).bind(&c.id).fetch_all(&app.db), sqlx::query_as::<_, Milestone>(MS).bind(&c.id).fetch_all(&app.db),
            sqlx::query(r#"SELECT name,"ageBand","userType" FROM "User" WHERE id=$1"#).bind(&c.id).fetch_optional(&app.db)).map_err(dbfail)?;
        (u.as_ref().map(user), e.iter().map(enrollment).collect(), m)
    };
    Ok(json(&Home { user: u, enrollments: e, recent_activity: &m[..m.len().min(5)], milestones: &m }))
}

#[derive(Deserialize)] struct LoginBody { email: String, password: String }
#[derive(FromRow, Serialize)] #[serde(rename_all = "camelCase")] #[sqlx(rename_all = "camelCase")]
struct User { id: String, name: String, email: Option<String>, #[serde(skip)] password: Option<String>, role: String, school: Option<String>, subject: Option<String>, bio: String, grade: Option<i32>, login_icon: Option<String>, login_pin: Option<String>, preferred_language: Option<String>, account_mode: String, home_access_enabled: bool, managed_by_parent: bool, parent_email: Option<String>, xp: i32, level: String, streak: i32, avatar_url: Option<String>, user_type: String, age_band: Option<String>, birth_year: Option<i32>, #[serde(serialize_with = "ser_iso")] created_at: PrimitiveDateTime, #[serde(serialize_with = "ser_iso")] updated_at: PrimitiveDateTime, #[serde(skip)] session_version: i32 }
const BAD: Fail = (StatusCode::BAD_REQUEST, r#"{"error":"bad request"}"#);
const DENIED: Fail = (StatusCode::UNAUTHORIZED, r#"{"error":"Invalid credentials"}"#);
async fn login_in(app: &App, _: &HeaderMap, b: Bytes) -> Result<Bytes, Fail> {
    let b: LoginBody = serde_json::from_slice(&b).map_err(|_| BAD)?;
    let u: User = sqlx::query_as(r#"SELECT id,name,email,password,role,school,subject,bio,grade,"loginIcon","loginPin","preferredLanguage","accountMode"::text "accountMode","homeAccessEnabled","managedByParent","parentEmail",xp,level,streak,"avatarUrl","userType","ageBand","birthYear","createdAt","updatedAt","sessionVersion" FROM "User" WHERE email=$1"#).bind(&b.email).fetch_optional(&app.db).await.map_err(dbfail)?.ok_or(DENIED)?;
    let hash = u.password.clone().ok_or(DENIED)?;
    if !tokio::task::spawn_blocking(move || bcrypt::verify(b.password, &hash).unwrap_or(false)).await.map_err(dbfail)? { return Err(DENIED); }
    sqlx::query(r#"INSERT INTO "AuditLog"(id,"actorId",action,meta) VALUES($1,$2,'USER_LOGIN',$3)"#).bind(cuid()).bind(&u.id).bind(serde_json::json!({"email": u.email})).execute(&app.db).await.map_err(dbfail)?;
    let iat = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
    let token = jsonwebtoken::encode(&Header::new(Algorithm::HS256), &Claims { id: u.id.clone(), role: u.role.clone(), auth: Some("password".into()), sv: u.session_version as i64, iat, exp: iat + 604800 }, &app.enc).map_err(dbfail)?;
    #[derive(Serialize)] struct Out<'a> { message: &'a str, user: &'a User, token: String }
    Ok(json(&Out { message: "Login successful", user: &u, token }))
}

#[derive(Deserialize)] #[serde(rename_all = "camelCase")] struct Complete { activity_id: String, lesson_id: Option<String>, module_slug: String, #[serde(default)] time_spent_s: Option<i32>, result: Option<Value>, attempt_id: Option<String> }
#[derive(FromRow, Serialize, Clone)] #[serde(rename_all = "camelCase")] #[sqlx(rename_all = "camelCase")]
struct Avatar { id: String, student_id: String, stage: String, archetype: Option<String>, level: i32, xp: i32, hp: i32, energy: i32, speed: i32, control: i32, focus: i32 }
#[derive(FromRow, Serialize)] #[serde(rename_all = "camelCase")] #[sqlx(rename_all = "camelCase")]
struct Progress { id: String, student_id: String, module_slug: String, lesson_id: Option<String>, activity_id: String, status: String, time_spent_s: i32, #[serde(serialize_with = "ser_iso")] updated_at: PrimitiveDateTime }
#[derive(Serialize)] #[serde(rename_all = "camelCase")] struct Reward { xp_delta: i32, level_delta: i32, energy_delta: i32, hp_delta: i32, new_abilities_delta: i64 }
#[derive(Serialize)] #[serde(rename_all = "camelCase")] struct Done<'a> { #[serde(skip_serializing_if = "Option::is_none")] message: Option<&'a str>, progress: &'a Progress, reward: Reward, avatar: &'a Avatar, personal_best: Option<()>, is_new_high_score: bool, is_new_best_streak: bool }
const AV: &str = r#"id,"studentId",stage::text stage,archetype::text archetype,level,xp,hp,energy,speed,control,focus"#;
const PR: &str = r#"id,"studentId","moduleSlug","lessonId","activityId",status::text status,"timeSpentS","updatedAt""#;
fn stat_speed(t: Option<i32>) -> i32 { match t { Some(t) if t <= 30 => 3, Some(t) if t <= 60 => 2, _ => 1 } }
macro_rules! sql { ($($t:tt)*) => { sqlx::AssertSqlSafe(format!($($t)*)) } }
async fn complete_in(app: &App, h: &HeaderMap, b: Bytes) -> Result<Bytes, Fail> {
    let c = claims(app, h)?;
    let b: Complete = serde_json::from_slice(&b).map_err(|_| BAD)?;
    if b.result.is_some() || b.attempt_id.is_some() { return Err((StatusCode::NOT_IMPLEMENTED, r#"{"error":"slice covers plain completions"}"#)); }
    const MISSING: Fail = (StatusCode::NOT_FOUND, r#"{"error":"Activity not found"}"#); const WRONG: Fail = (StatusCode::BAD_REQUEST, r#"{"error":"Activity does not belong to this module or lesson"}"#);
    let (slug, lesson, existing, avatar, g35): (String, String, Option<Progress>, Avatar, bool);
    if app.folded {
        // One read answers the session, the curriculum chain, the earlier row, the avatar and the band.
        let r = sqlx::query(r#"SELECT m.slug, a."lessonId", p.id pid, p.status::text pstatus, p."timeSpentS", p."updatedAt", p."moduleSlug" pslug, p."lessonId" plesson,
              v.id vid, v.stage::text stage, v.archetype::text archetype, v.level, v.xp, v.hp, v.energy, v.speed, v.control, v.focus,
              EXISTS(SELECT 1 FROM "Enrollment" e JOIN "Course" k ON k.id=e."courseId" WHERE e."studentId"=u.id AND k."gradeBand"='g3_5') g35
            FROM "User" u LEFT JOIN "Activity" a ON a.id=$4 LEFT JOIN "Lesson" l ON l.id=a."lessonId" LEFT JOIN "Unit" n ON n.id=l."unitId" LEFT JOIN "Module" m ON m.id=n."moduleId"
              LEFT JOIN "Progress" p ON p."studentId"=u.id AND p."activityId"=$4 LEFT JOIN "Avatar" v ON v."studentId"=u.id
            WHERE u.id=$1 AND u.role=$2 AND u."sessionVersion"=$3"#).bind(&c.id).bind(&c.role).bind(c.sv as i32).bind(&b.activity_id).fetch_optional(&app.db).await.map_err(dbfail)?.ok_or(FORBIDDEN)?;
        slug = r.get::<Option<String>, _>("slug").ok_or(MISSING)?; lesson = r.get("lessonId"); g35 = r.get("g35");
        existing = r.get::<Option<String>, _>("pid").map(|id| Progress { id, student_id: c.id.clone(), module_slug: r.get("pslug"), lesson_id: r.get("plesson"), activity_id: b.activity_id.clone(), status: r.get("pstatus"), time_spent_s: r.get("timeSpentS"), updated_at: r.get("updatedAt") });
        avatar = Avatar { id: r.get::<Option<String>, _>("vid").ok_or_else(|| dbfail("slice needs an avatar"))?, student_id: c.id.clone(), stage: r.get("stage"), archetype: r.get("archetype"), level: r.get("level"), xp: r.get("xp"), hp: r.get("hp"), energy: r.get("energy"), speed: r.get("speed"), control: r.get("control"), focus: r.get("focus") };
    } else {
        session(app, &c).await?;
        let chain = async {
            let a = sqlx::query(r#"SELECT id,"lessonId",title,kind::text,"order",content,"unitId" FROM "Activity" WHERE id=$1"#).bind(&b.activity_id).fetch_optional(&app.db).await?;
            let Some(a) = a else { return Ok::<_, sqlx::Error>(None) }; let l: String = a.get("lessonId");
            let u = sqlx::query(r#"SELECT id,"unitId",title,"order" FROM "Lesson" WHERE id=$1"#).bind(&l).fetch_one(&app.db).await?;
            let m = sqlx::query(r#"SELECT id,"moduleId",title,"order","teacherId" FROM "Unit" WHERE id=$1"#).bind(u.get::<String, _>("unitId")).fetch_one(&app.db).await?;
            let s = sqlx::query(r#"SELECT id,slug FROM "Module" WHERE id=$1"#).bind(m.get::<String, _>("moduleId")).fetch_one(&app.db).await?;
            Ok(Some((s.get::<String, _>("slug"), l)))
        };
        let (e, ch) = tokio::try_join!(sqlx::query_as::<_, Progress>(sql!(r#"SELECT {PR} FROM "Progress" WHERE "studentId"=$1 AND "activityId"=$2"#)).bind(&c.id).bind(&b.activity_id).fetch_optional(&app.db), chain).map_err(dbfail)?;
        (slug, lesson) = ch.ok_or(MISSING)?; existing = e;
        avatar = sqlx::query_as(sql!(r#"SELECT {AV} FROM "Avatar" WHERE "studentId"=$1"#)).bind(&c.id).fetch_one(&app.db).await.map_err(dbfail)?;
        g35 = if existing.as_ref().is_some_and(|p| p.status == "COMPLETED") { false } else { sqlx::query(r#"SELECT e.id FROM "Enrollment" e LEFT JOIN "Course" k ON k.id=e."courseId" WHERE e."studentId"=$1 AND k."gradeBand"='g3_5' LIMIT 1"#).bind(&c.id).fetch_optional(&app.db).await.map_err(dbfail)?.is_some() };
    }
    if slug != b.module_slug || b.lesson_id.as_ref().is_some_and(|l| *l != lesson) { return Err(WRONG); }
    if slug.starts_with("advanced-") || b.activity_id == "great-work" { return Err((StatusCode::NOT_IMPLEMENTED, r#"{"error":"slice does not port the specialty gates"}"#)); }
    let free = |p: &Progress| json(&Done { message: Some("Already completed"), progress: p, reward: Reward { xp_delta: 0, level_delta: 0, energy_delta: 0, hp_delta: 0, new_abilities_delta: 0 }, avatar: &avatar, personal_best: None, is_new_high_score: false, is_new_best_streak: false });
    if let Some(p) = &existing && p.status == "COMPLETED" { return Ok(free(p)); }
    let xp = if g35 { 60 } else { 50 }; let spent = b.time_spent_s.unwrap_or(0); let speed = stat_speed(b.time_spent_s);
    let mut tx = app.db.begin().await.map_err(dbfail)?;
    // Lock order is the Express server's: the Progress claim, then the Avatar row, then abilities (#877, #878).
    let mut row: Option<Progress> = None; let locked: Avatar;
    if app.folded {
        // The claim and the lock may share a statement. The level count may not: it must read after the lock is
        // held, or a second completion counts from a snapshot older than the first one's commit.
        let r = sqlx::query_as::<_, Progress>(sql!(r#"INSERT INTO "Progress"(id,"studentId","moduleSlug","lessonId","activityId",status,"timeSpentS","updatedAt") VALUES($1,$2,$3,$4,$5,'COMPLETED',$6,$7)
            ON CONFLICT ("studentId","activityId") DO UPDATE SET status='COMPLETED',"timeSpentS"="Progress"."timeSpentS"+EXCLUDED."timeSpentS","updatedAt"=EXCLUDED."updatedAt" WHERE "Progress".status<>'COMPLETED' RETURNING {PR}"#))
            .bind(cuid()).bind(&c.id).bind(&slug).bind(&lesson).bind(&b.activity_id).bind(spent).bind(now()).fetch_optional(&mut *tx).await.map_err(dbfail)?;
        let Some(r) = r else { drop(tx); let p: Progress = sqlx::query_as(sql!(r#"SELECT {PR} FROM "Progress" WHERE "studentId"=$1 AND "activityId"=$2"#)).bind(&c.id).bind(&b.activity_id).fetch_one(&app.db).await.map_err(dbfail)?; return Ok(free(&p)); };
        row = Some(r);
    } else {
        sqlx::query(r#"INSERT INTO "Progress"(id,"studentId","moduleSlug","lessonId","activityId",status,"timeSpentS","updatedAt") VALUES($1,$2,$3,$4,$5,'IN_PROGRESS',0,$6) ON CONFLICT DO NOTHING"#).bind(cuid()).bind(&c.id).bind(&slug).bind(&lesson).bind(&b.activity_id).bind(now()).execute(&mut *tx).await.map_err(dbfail)?;
        let n = sqlx::query(r#"UPDATE "Progress" SET status='COMPLETED',"timeSpentS"="timeSpentS"+$3,"updatedAt"=$4 WHERE "studentId"=$1 AND "activityId"=$2 AND status<>'COMPLETED'"#).bind(&c.id).bind(&b.activity_id).bind(spent).bind(now()).execute(&mut *tx).await.map_err(dbfail)?.rows_affected();
        if n == 0 { drop(tx); let p: Progress = sqlx::query_as(sql!(r#"SELECT {PR} FROM "Progress" WHERE "studentId"=$1 AND "activityId"=$2"#)).bind(&c.id).bind(&b.activity_id).fetch_one(&app.db).await.map_err(dbfail)?; return Ok(free(&p)); }
    }
    locked = sqlx::query_as(sql!(r#"SELECT {AV} FROM "Avatar" WHERE "studentId"=$1 FOR UPDATE"#)).bind(&c.id).fetch_one(&mut *tx).await.map_err(dbfail)?;
    let after: Avatar; let row2: Progress; let mut abilities = 0i64;
    if app.folded {
        after = sqlx::query_as(sql!(r#"UPDATE "Avatar" v SET xp=v.xp+$2+CASE WHEN n.l>v.level THEN 100 ELSE 0 END, level=GREATEST(v.level,n.l), energy=LEAST(100,v.energy+5), hp=LEAST(100,v.hp+2), speed=LEAST(100,v.speed+$3), control=LEAST(100,v.control+1), focus=LEAST(100,v.focus+1)
            FROM (SELECT (1+count(*)/2)::int l FROM "Progress" WHERE "studentId"=$1 AND status='COMPLETED' AND "activityId"<>'great-work') n WHERE v."studentId"=$1 RETURNING {AV}"#, AV = "v.id,v.\"studentId\",v.stage::text stage,v.archetype::text archetype,v.level,v.xp,v.hp,v.energy,v.speed,v.control,v.focus")).bind(&c.id).bind(xp).bind(speed).fetch_one(&mut *tx).await.map_err(dbfail)?;
        row2 = row.take().expect("the claim returned a row");
    } else {
        let mut a: Avatar = sqlx::query_as(sql!(r#"UPDATE "Avatar" SET xp=xp+$2,energy=$3,hp=$4,speed=$5,control=$6,focus=$7 WHERE id=$1 RETURNING {AV}"#)).bind(&locked.id).bind(xp).bind((locked.energy + 5).min(100)).bind((locked.hp + 2).min(100)).bind((locked.speed + speed).min(100)).bind((locked.control + 1).min(100)).bind((locked.focus + 1).min(100)).fetch_one(&mut *tx).await.map_err(dbfail)?;
        let n: i64 = sqlx::query_scalar(r#"SELECT count(*) FROM "Progress" WHERE "studentId"=$1 AND status='COMPLETED' AND "activityId"<>'great-work'"#).bind(&c.id).fetch_one(&mut *tx).await.map_err(dbfail)?;
        let lvl = 1 + (n / 2) as i32;
        if lvl > a.level {
            sqlx::query(r#"UPDATE "Avatar" SET level=$2,xp=xp+100 WHERE id=$1 AND level<$2"#).bind(&a.id).bind(lvl).execute(&mut *tx).await.map_err(dbfail)?;
            a = sqlx::query_as(sql!(r#"SELECT {AV} FROM "Avatar" WHERE id=$1"#)).bind(&a.id).fetch_one(&mut *tx).await.map_err(dbfail)?;
        }
        after = a;
        row2 = sqlx::query_as(sql!(r#"SELECT {PR} FROM "Progress" WHERE "studentId"=$1 AND "activityId"=$2"#)).bind(&c.id).bind(&b.activity_id).fetch_one(&mut *tx).await.map_err(dbfail)?;
    }
    if after.level > locked.level && after.stage == "SPECIALIZED" && after.archetype.is_some() {
        abilities = sqlx::query(r#"INSERT INTO "UnlockedAbility"(id,"avatarId","abilityId",equipped) SELECT 'c'||md5(random()::text),$1,b.id,false FROM "Ability" b WHERE b.archetype::text=$2 AND b."reqLevel"<=$3 ON CONFLICT DO NOTHING"#).bind(&after.id).bind(&after.archetype).bind(after.level).execute(&mut *tx).await.map_err(dbfail)?.rows_affected() as i64;
    }
    tx.commit().await.map_err(dbfail)?;
    Ok(json(&Done { message: None, progress: &row2, reward: Reward { xp_delta: after.xp - locked.xp, level_delta: after.level - locked.level, energy_delta: after.energy - locked.energy, hp_delta: after.hp - locked.hp, new_abilities_delta: abilities }, avatar: &after, personal_best: None, is_new_high_score: false, is_new_best_streak: false }))
}

#[tokio::main]
async fn main() {
    let env = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.into());
    let secret = env("SESSION_SECRET", "");
    let db = PgPoolOptions::new().max_connections(env("POOL", "9").parse().unwrap()).min_connections(1).test_before_acquire(false).connect_lazy(&env("DATABASE_URL", "")).unwrap();
    let mut val = Validation::new(Algorithm::HS256); val.leeway = 0;
    let variant = env("VARIANT", "straight");
    let app = Arc::new(App { sessions: (variant == "cached").then(Default::default), db, folded: variant != "straight", dec: DecodingKey::from_secret(secret.as_bytes()), enc: EncodingKey::from_secret(secret.as_bytes()), val, shards: (0..64).map(|_| Mutex::new(Shard { map: HashMap::new() })).collect(), modules: Mutex::new(None) });
    let r = Router::new().route("/health", get(health)).route("/api/ready", get(ready)).route("/api/modules", get(modules)).route("/api/avatar/specialty-status", get(status)).route("/api/teacher/courses", get(courses)).route("/api/pathways/student/home", get(home)).route("/api/login", post(login)).route("/api/progress/complete-activity", post(complete)).with_state(app);
    let l = tokio::net::TcpListener::bind(("0.0.0.0", env("PORT", "3100").parse::<u16>().unwrap())).await.unwrap();
    axum::serve(axum::serve::ListenerExt::tap_io(l, |s| { let _ = s.set_nodelay(true); }), r.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap();
}
