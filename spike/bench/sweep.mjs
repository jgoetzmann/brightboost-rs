import { createRequire } from "node:module";
import http from "node:http";
import fs from "node:fs";
import { execFileSync } from "node:child_process";
const req = createRequire(process.env.BRIGHTBOOST + "/backend/package.json");
const jwt = req("jsonwebtoken");
const base = process.env.BASE || "http://127.0.0.1:3000",
  pid = process.env.PID,
  N = +(process.env.N || 150),
  out = process.env.OUT;
const DB = "postgresql://postgres@localhost:5435/brightboost_test";
const q = (s) =>
  execFileSync("psql", [DB, "-Atc", s], { encoding: "utf8" }).trim();
const one = (s) => q(s).split("\n")[0];
const S = "student-123",
  T = one(`select id from "User" where email='teacher@school.com'`),
  F = one(`select id from "User" where email='facilitator@test.com'`);
const PS = one(`select "userId" from "PathwayEnrollment" limit 1`);
const course = one(`select id from "Course" where "teacherId"='${T}' limit 1`),
  cohort = one(
    `select id from "PathwayCohort" where "facilitatorId"='${F}' limit 1`,
  );
const bt = one(`select id from "BenchmarkAssignment" limit 1`),
  exp = one(`select id from "Experiment" limit 1`),
  slug = one(`select slug from "Experiment" limit 1`),
  crea = one(`select id from "Creation" limit 1`),
  code = one(`select "joinCode" from "Course" limit 1`),
  mod = one(`select slug from "Module" where published limit 1`);
const tok = (id, role) =>
  jwt.sign({ id, role, auth: "password", sv: 0 }, "baseline-local-only", {
    expiresIn: "7d",
  });
const t = {
  s: tok(S, "student"),
  t: tok(T, "teacher"),
  f: tok(F, "teacher"),
  p: tok(PS, "student"),
  n: null,
};
const R = [
  ["n", "/health"],
  ["n", "/api/ready"],
  ["n", "/api/donations/progress"],
  ["n", `/api/classes/by-code/${code}`],
  ["s", "/api/modules"],
  ["s", `/api/module/${mod}`],
  ["s", `/api/module/${mod}?structure=true`],
  ["s", "/api/avatar/specialty-status"],
  ["s", "/api/user/xp"],
  ["s", "/api/avatar/me"],
  ["s", "/api/profile"],
  ["s", `/api/users/${S}`],
  ["s", "/api/progress"],
  ["s", "/api/get-progress"],
  ["s", `/api/progress/${S}`],
  ["s", "/api/progress/reedlight/journal"],
  ["s", "/api/game/personal-bests"],
  ["s", "/api/student/stats"],
  ["s", "/api/student/courses"],
  ["s", "/api/student/assignments"],
  ["s", "/api/student/assigned-modules"],
  ["s", `/api/student/courses/${course}/benchmarks`],
  ["s", `/api/student/benchmarks/${bt}`],
  ["s", `/api/creations?courseId=${course}`],
  ["s", `/api/creations/${crea}`],
  ["s", `/api/great-work/machines?courseId=${course}`],
  ["s", `/api/experiments/${slug}/variant`],
  ["s", "/api/module-catalog/families"],
  ["s", "/api/module-catalog/variants"],
  ["t", "/api/teacher/courses"],
  ["t", `/api/teacher/courses/${course}`],
  ["t", `/api/teacher/courses/${course}/attention`],
  ["t", `/api/teacher/courses/${course}/login-cards`],
  ["t", `/api/teacher/courses/${course}/assignments`],
  ["t", `/api/teacher/courses/${course}/module-assignments`],
  ["t", `/api/teacher/courses/${course}/pulse/summary`],
  ["t", `/api/teacher/courses/${course}/weekly-evidence`],
  ["t", `/api/teacher/courses/${course}/benchmarks`],
  ["t", `/api/teacher/courses/${course}/benchmarks/growth`],
  ["t", "/api/teacher/benchmark-templates"],
  ["t", "/api/teacher/prep"],
  ["t", `/api/teacher/prep/${mod}`],
  ["t", "/api/teacher/resources"],
  ["t", "/api/teacher/pd-sessions"],
  ["t", "/api/teacher/pd-sessions/hours"],
  ["t", "/api/teacher/pd-reflections"],
  ["t", "/api/teacher/faculty-board"],
  ["t", "/api/teacher/reports/impact"],
  ["t", "/api/experiments"],
  ["f", "/api/pathways/cohorts"],
  ["f", `/api/pathways/cohorts/${cohort}`],
  ["f", `/api/pathways/facilitator/cohort/${cohort}/progress`],
  ["f", `/api/pathways/facilitator/cohorts/${cohort}/export`],
  ["f", "/api/pathways/facilitator/learners"],
  ["f", `/api/pathways/facilitator/learners/${PS}`],
  ["f", `/api/pathways/facilitator/cohorts/${cohort}/gamification`],
  ["f", `/api/pathways/facilitator/cohorts/${cohort}/challenges`],
  ["f", `/api/pathways/facilitator/learners/${PS}/gamification`],
  ["f", "/api/pathways/facilitator/tracks"],
  ["f", "/api/pathways/facilitator/reports/weekly"],
  ["f", `/api/pathways/facilitator/reports/cohort/${cohort}`],
  ["f", "/api/pathways/facilitator/reports/outcomes"],
  ["f", "/api/pathways/facilitator/reports/engagement"],
  ["p", "/api/pathways/student/invitations"],
  ["p", "/api/pathways/student/home"],
  ["p", "/api/pathways/student/milestones"],
  ["p", "/api/pathways/student/labs"],
  ["p", "/api/pathways/gamification/me"],
  ["p", "/api/pathways/gamification/me/badges"],
  ["p", "/api/pathways/gamification/me/daily-goals"],
  ["p", "/api/pathways/gamification/me/level"],
  ["p", "/api/pathways/gamification/me/events"],
  ["p", "/api/pathways/challenges"],
  ["p", "/api/pathways/teams/me"],
  ["p", "/api/pathways/onboarding/me"],
  ["p", "/api/pathways/glossary/me/stats"],
];
let n = 0;
const agent = new http.Agent({ keepAlive: true, maxSockets: 1 });
const get = (p, k) =>
  new Promise((ok, no) => {
    n++;
    const h = {
      "x-forwarded-for": `10.${(n >> 16) & 255}.${(n >> 8) & 255}.${n & 255}`,
    };
    if (t[k]) h.authorization = "Bearer " + t[k];
    const a = process.hrtime.bigint();
    http
      .get(base + p, { agent, headers: h }, (r) => {
        const c = [];
        r.on("data", (d) => c.push(d));
        r.on("end", () =>
          ok({
            ms: Number(process.hrtime.bigint() - a) / 1e6,
            st: r.statusCode,
            body: Buffer.concat(c),
          }),
        );
      })
      .on("error", no);
  });
const cpu = () => {
  const f = fs
    .readFileSync(`/proc/${pid}/stat`, "utf8")
    .split(") ")[1]
    .split(" ");
  return (+f[11] + +f[12]) * 10;
};
const pct = (a, p) => a[Math.min(a.length - 1, Math.floor(a.length * p))];
const only = process.env.ONLY?.split(",");
const rows = [];
for (const [k, p] of R) {
  if (only && !only.some((o) => p.includes(o))) continue;
  let r;
  for (let i = 0; i < 25; i++) r = await get(p, k);
  q("select pg_stat_statements_reset()");
  const c0 = cpu();
  const l = [];
  for (let i = 0; i < N; i++) {
    l.push((await get(p, k)).ms);
  }
  const c1 = cpu();
  const [calls, db] = q(
    `select coalesce(sum(calls),0), coalesce(sum(total_exec_time),0) from pg_stat_statements where query not ilike '%pg_stat_statements%'`,
  )
    .split("|")
    .map(Number);
  l.sort((a, b) => a - b);
  rows.push({
    role: k,
    path: p
      .replaceAll(course, ":course")
      .replaceAll(cohort, ":cohort")
      .replaceAll(PS, ":learner")
      .replaceAll(bt || "~", "bench"),
    status: r.st,
    bytes: r.body.length,
    p50: +pct(l, 0.5).toFixed(3),
    p99: +pct(l, 0.99).toFixed(3),
    cpu_ms: +((c1 - c0) / N).toFixed(3),
    sql: +(calls / N).toFixed(2),
    db_ms: +(db / N).toFixed(3),
  });
}
fs.writeFileSync(out, JSON.stringify(rows, null, 1));
console.log("role status bytes p50 p99 cpu sql db path");
for (const r of rows)
  console.log(
    r.role,
    r.status,
    r.bytes,
    r.p50,
    r.p99,
    r.cpu_ms,
    r.sql,
    r.db_ms,
    r.path,
  );
