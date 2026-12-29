import { createRequire } from "node:module";
import { execFileSync } from "node:child_process";
const req = createRequire(process.env.BRIGHTBOOST + "/backend/package.json");
const jwt = req("jsonwebtoken");
const DB = "postgresql://postgres@localhost:5435/brightboost_test";
const q = (s) =>
  execFileSync("psql", [DB, "-Atc", s], { encoding: "utf8" }).trim();
const S = "baseline-local-only",
  id = (e) => q(`select id from "User" where email='${e}'`),
  T = id("teacher@school.com"),
  PS = q(`select "userId" from "PathwayEnrollment" limit 1`);
const tok = (id, role, o = {}, sec = S) =>
  jwt.sign({ id, role, auth: "password", sv: 0, ...o }, sec, {
    expiresIn: "7d",
  });
const N = "http://127.0.0.1:3000",
  R = { straight: "http://127.0.0.1:3101", folded: "http://127.0.0.1:3102" };
const IGN = new Set([
  "date",
  "connection",
  "keep-alive",
  "transfer-encoding",
  "content-length",
  "ratelimit-remaining",
  "ratelimit-reset",
]);
let ok = 0,
  bad = 0;
const note = (l, w, a, b) => {
  bad++;
  console.log(
    "DIFF",
    l,
    w,
    "\n  node",
    String(a).slice(0, 300),
    "\n  rust",
    String(b).slice(0, 300),
  );
};
const users = q(`select id||'|'||role from "User"`)
  .split("\n")
  .map((x) => x.split("|"));
const gets = [
  ["/health", null, "health"],
  ["/api/ready", null, "ready"],
];
for (const [u, r] of users)
  for (const p of [
    "/api/modules",
    "/api/avatar/specialty-status",
    "/api/teacher/courses",
    "/api/pathways/student/home",
  ])
    gets.push([p, tok(u, r), `${p} as ${r} ${u.slice(0, 14)}`]);
for (const p of [
  "/api/modules",
  "/api/avatar/specialty-status",
  "/api/teacher/courses",
  "/api/pathways/student/home",
])
  gets.push(
    [p, null, p + " no token"],
    [p, "garbage", p + " garbage"],
    [p, tok("student-123", "student", {}, "wrong"), p + " wrong key"],
    [p, tok("student-123", "student", { sv: 9 }), p + " stale session"],
    [p, tok("student-123", "teacher"), p + " wrong role"],
    [p, tok("nobody", "student"), p + " unknown user"],
    [
      p,
      jwt.sign({ id: "student-123", role: "student", sv: 0 }, S, {
        expiresIn: -5,
      }),
      p + " expired",
    ],
  );
let ip = 0;
const h = (t) => ({
  ...(t ? { authorization: "Bearer " + t } : {}),
  "x-forwarded-for": `10.77.${ip >> 8}.${ip++ & 255}`,
  origin: "http://localhost:5173",
});
for (const [p, t, l] of gets) {
  const n = await fetch(N + p, { headers: h(t) }),
    nb = await n.text();
  for (const [v, b] of Object.entries(R)) {
    const r = await fetch(b + p, { headers: h(t) }),
      rb = await r.text();
    let d = 0;
    if (n.status !== r.status) {
      note(l + " " + v, "status", n.status, r.status);
      d = 1;
    }
    if (nb !== rb) {
      note(l + " " + v, "body", nb, rb);
      d = 1;
    }
    if (v === "straight") {
      const nh = Object.fromEntries(n.headers),
        rh = Object.fromEntries(r.headers);
      for (const k of new Set([...Object.keys(nh), ...Object.keys(rh)]))
        if (!IGN.has(k) && nh[k] !== rh[k]) {
          note(l + " " + v, "header " + k, nh[k], rh[k]);
          d = 1;
        }
    }
    if (!d) ok++;
  }
}
console.log("GET comparisons matching", ok, "differences", bad);
