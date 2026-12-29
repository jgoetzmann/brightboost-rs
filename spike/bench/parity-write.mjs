// Write parity: every sequence runs as its own newly inserted student, so nothing is ever reset or removed.
import { createRequire } from "node:module";
import { execFileSync } from "node:child_process";
const req = createRequire(process.env.BRIGHTBOOST + "/backend/package.json");
const jwt = req("jsonwebtoken");
const DB = "postgresql://postgres@localhost:5435/brightboost_test";
const KEY = "baseline-local-only";
const q = (s) =>
  execFileSync("psql", [DB, "-qAtc", s], { encoding: "utf8" }).trim();
const tok = (id) =>
  jwt.sign({ id, role: "student", auth: "password", sv: 0 }, KEY, {
    expiresIn: "7d",
  });
const BASES = {
  node: "http://127.0.0.1:3000",
  straight: "http://127.0.0.1:3101",
  folded: "http://127.0.0.1:3102",
};
const run = Date.now().toString(36);
let serial = 0;
let ip = 0;

const acts = q(
  `select a.id||'|'||l.id||'|'||m.slug from "Activity" a join "Lesson" l on l.id=a."lessonId" join "Unit" u on u.id=l."unitId" join "Module" m on m.id=u."moduleId" where m.published and m.slug not like 'advanced-%' and a.id<>'great-work' order by m.slug,a.id limit 14`,
)
  .split("\n")
  .map((x) => x.split("|"));
const g35 = q(`select id from "Course" where "gradeBand"='g3_5' limit 1`);

function student(avatar, upper) {
  const id = `par-${run}-${serial++}`;
  q(
    `insert into "User"(id,name,role,"updatedAt") values('${id}','Parity','student',now())`,
  );
  q(
    `insert into "Avatar"(id,"studentId",stage,archetype,level,xp,hp,energy,speed,control,focus) values('av-${id}','${id}',${avatar})`,
  );
  if (upper)
    q(
      `insert into "Enrollment"(id,"studentId","courseId") values('en-${id}','${id}','${g35}')`,
    );
  return id;
}

async function post(base, u, body) {
  const r = await fetch(base + "/api/progress/complete-activity", {
    method: "POST",
    headers: {
      authorization: "Bearer " + tok(u),
      "content-type": "application/json",
      "x-forwarded-for": `10.90.${ip >> 8}.${ip++ & 255}`,
    },
    body: JSON.stringify(body),
  });
  return [r.status, await r.json()];
}

const STAMP = /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z$/;
const scrub = (o, u) =>
  JSON.stringify(o, (k, v) => {
    if (k === "updatedAt") return STAMP.test(v) ? "~" : "BAD " + v;
    if (k === "id" && /^c[a-z0-9]{20,}$/.test(v)) return "~";
    return typeof v === "string" ? v.replaceAll(u, "ME") : v;
  });
const state = (u) =>
  q(
    `select stage,archetype,level,xp,hp,energy,speed,control,focus from "Avatar" where "studentId"='${u}'`,
  );

async function sequence(base, avatar, upper) {
  const u = student(avatar, upper);
  const out = [];
  const say = async (x) => {
    const [s, j] = await post(base, u, x);
    out.push(s + " " + scrub(j, u));
  };
  for (const [i, a] of acts.entries()) {
    const x = {
      activityId: a[0],
      lessonId: a[1],
      moduleSlug: a[2],
      timeSpentS: [10, 45, 300][i % 3],
    };
    await say(x);
    await say(x);
  }
  await say({
    activityId: "nope",
    lessonId: acts[0][1],
    moduleSlug: acts[0][2],
    timeSpentS: 1,
  });
  await say({
    activityId: acts[0][0],
    lessonId: acts[0][1],
    moduleSlug: "wrong",
    timeSpentS: 1,
  });
  out.push(state(u));
  out.push(
    q(
      `select string_agg("activityId"||status||"timeSpentS"||"moduleSlug"||coalesce("lessonId",''),';' order by "activityId") from "Progress" where "studentId"='${u}'`,
    ),
  );
  out.push(
    q(
      `select count(*)||':'||coalesce(string_agg("abilityId"||equipped,',' order by "abilityId"),'') from "UnlockedAbility" where "avatarId"='av-${u}'`,
    ),
  );

  // Eight simultaneous posts of one activity must pay exactly once.
  const v = student(avatar, upper);
  const x = {
    activityId: acts[0][0],
    lessonId: acts[0][1],
    moduleSlug: acts[0][2],
    timeSpentS: 45,
  };
  const same = await Promise.all(
    Array.from({ length: 8 }, () => post(base, v, x)),
  );
  out.push(
    `winners ${same.filter((r) => r[1].reward?.xpDelta > 0).length} of ${same.map((r) => r[0]).join()}`,
  );
  // Six different activities at once must lose no reward and no level.
  const w = student(avatar, upper);
  const many = await Promise.all(
    acts.slice(1, 7).map((a) =>
      post(base, w, {
        activityId: a[0],
        lessonId: a[1],
        moduleSlug: a[2],
        timeSpentS: 45,
      }),
    ),
  );
  out.push(`parallel ${many.map((r) => r[0]).join()} ${state(w)}`);
  return out;
}

const CASES = [
  ["fresh, general", "'GENERAL',null,1,0,50,50,0,0,0", false],
  ["near the caps", "'GENERAL',null,1,10,97,93,98,99,99", false],
  ["grades 3-5", "'GENERAL',null,1,0,50,50,0,0,0", true],
  ["specialized", "'SPECIALIZED','AI',1,0,50,50,0,0,0", false],
];
let bad = 0;
for (const [name, avatar, upper] of CASES) {
  const got = {};
  for (const [k, b] of Object.entries(BASES))
    got[k] = await sequence(b, avatar, upper);
  const n = got.node;
  console.log(
    `${name}: ${n[0].slice(0, 4)}final ${n.at(-5)} | abilities ${n.at(-3).slice(0, 70)} | ${n.at(-2)} | ${n.at(-1)}`,
  );
  for (const k of ["straight", "folded"]) {
    let d = 0;
    n.forEach((x, i) => {
      if (x === got[k][i]) return;
      d++;
      bad++;
      if (bad < 9)
        console.log(
          `  DIFF ${k} step ${i}\n   node ${x.slice(0, 600)}\n   rust ${got[k][i].slice(0, 600)}`,
        );
    });
    console.log(`  ${k}: ${n.length - d} of ${n.length} match`);
  }
}
for (const [l, b] of [
  ["good", { email: "teacher@school.com", password: "password123" }],
  ["bad password", { email: "teacher@school.com", password: "nope" }],
  ["unknown", { email: "zz@z.com", password: "nope" }],
]) {
  const go = async (u) => {
    const r = await fetch(u + "/api/login", {
      method: "POST",
      headers: {
        "content-type": "application/json",
        "x-forwarded-for": `10.91.0.${ip++ & 255}`,
      },
      body: JSON.stringify(b),
    });
    const j = await r.json();
    if (j.token) {
      const d = jwt.verify(j.token, KEY);
      j.token = [Object.keys(d).join(), d.exp - d.iat, d.id, d.sv, d.auth].join(
        "/",
      );
    }
    return r.status + JSON.stringify(j);
  };
  const a = await go(BASES.node);
  for (const k of ["straight", "folded"]) {
    const c = await go(BASES[k]);
    console.log(
      `login ${l} ${k}: ${a === c ? "match" : "DIFF\n   " + a.slice(0, 700) + "\n   " + c.slice(0, 700)}`,
    );
  }
}
process.exitCode = bad ? 1 : 0;
