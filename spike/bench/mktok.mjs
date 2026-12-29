import { createRequire } from "node:module";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
const req = createRequire(process.env.BRIGHTBOOST + "/backend/package.json");
const jwt = req("jsonwebtoken");
const q = (s) =>
  execFileSync(
    "psql",
    ["postgresql://postgres@localhost:5435/brightboost_test", "-qAtc", s],
    { encoding: "utf8" },
  ).trim();
const tok = (id, role) =>
  jwt.sign({ id, role, auth: "password", sv: 0 }, "baseline-local-only", {
    expiresIn: "7d",
  });
const T = q(`select id from "User" where email='teacher@school.com'`),
  PS = q(
    `select "userId" from "PathwayEnrollment" where status='active' limit 1`,
  );
fs.writeFileSync(
  "tokens.lua",
  `return {student="${tok("student-123", "student")}",teacher="${tok(T, "teacher")}",learner="${tok(PS, "student")}"}`,
);
