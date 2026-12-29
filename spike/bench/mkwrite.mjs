// Inserts fresh students for write load. Every request in the generated list is a genuine first completion.
import { createRequire } from "node:module";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
const req = createRequire(process.env.BRIGHTBOOST + "/backend/package.json");
const jwt = req("jsonwebtoken");
const q = (s) =>
  execFileSync(
    "psql",
    ["postgresql://postgres@localhost:5435/brightboost_test", "-qAtc", s],
    { encoding: "utf8", maxBuffer: 1e9 },
  ).trim();
const run = process.argv[2],
  n = +process.argv[3];
q(
  `insert into "User"(id,name,role,"updatedAt") select 'load-${run}-'||i,'Load','student',now() from generate_series(1,${n}) i`,
);
q(
  `insert into "Avatar"(id,"studentId",stage,level,xp,hp,energy,speed,control,focus) select 'av-load-${run}-'||i,'load-${run}-'||i,'GENERAL',1,0,50,50,0,0,0 from generate_series(1,${n}) i`,
);
const acts = q(
  `select a.id||'|'||l.id||'|'||m.slug from "Activity" a join "Lesson" l on l.id=a."lessonId" join "Unit" u on u.id=l."unitId" join "Module" m on m.id=u."moduleId" where m.published and m.slug not like 'advanced-%' and a.id<>'great-work' order by m.slug,a.id limit 13`,
)
  .split("\n")
  .map((x) => x.split("|"));
const t = [];
for (let i = 1; i <= n; i++)
  t.push(
    jwt.sign(
      { id: `load-${run}-${i}`, role: "student", auth: "password", sv: 0 },
      "baseline-local-only",
      { expiresIn: "7d" },
    ),
  );
fs.writeFileSync(
  `w-${run}.lua`,
  `return {t={${t.map((x) => `"${x}"`).join()}},a={${acts.map((a) => `'${JSON.stringify({ activityId: a[0], lessonId: a[1], moduleSlug: a[2], timeSpentS: 45 })}'`).join()}}}`,
);
