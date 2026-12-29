-- px-s01 finished everything on consecutive days; the next few stop at the other stages.
INSERT INTO "Progress" (id, "studentId", "moduleSlug", "lessonId", "activityId", status, "timeSpentS", "gameSpecific", "updatedAt")
SELECT format('px-pr-01-%s', a.id), 'px-s01', m.slug, a."lessonId", a.id, 'COMPLETED', 40, NULL,
       pg_temp.ago((row_number() OVER (ORDER BY m.slug, a."order", a.id) - 1) / 3)
FROM "Activity" a JOIN "Lesson" l ON l.id = a."lessonId" JOIN "Unit" u ON u.id = l."unitId" JOIN "Module" m ON m.id = u."moduleId";
-- A streak of 5 days, then a gap; one module done.
INSERT INTO "Progress" (id, "studentId", "moduleSlug", "lessonId", "activityId", status, "timeSpentS", "gameSpecific", "updatedAt")
SELECT format('px-pr-02-%s', a.id), 'px-s02', m.slug, a."lessonId", a.id, 'COMPLETED', 60 + (n % 2)::int, NULL,
       pg_temp.ago(CASE WHEN n <= 5 THEN n ELSE n + 3 END)
FROM (SELECT a.*, row_number() OVER (ORDER BY a.id COLLATE "C") AS n FROM "Activity" a WHERE a.id LIKE '%-%' AND a.id NOT LIKE 'px-%') a
JOIN "Lesson" l ON l.id = a."lessonId" JOIN "Unit" u ON u.id = l."unitId" JOIN "Module" m ON m.id = u."moduleId"
WHERE n <= 16;
-- The rest of the class: finished, started long ago, or nothing (n % 5 = 0).
INSERT INTO "Progress" (id, "studentId", "moduleSlug", "lessonId", "activityId", status, "timeSpentS", "gameSpecific", "updatedAt")
SELECT format('px-pr-%s-%s', lpad(n::text, 2, '0'), k), format('px-s%s', lpad(n::text, 2, '0')),
       (ARRAY['k2-stem-tank-trek', 'k2-stem-sky-shield', 'px-gone-module'])[k], NULL,
       (ARRAY['tank-trek', 'sky-shield', 'px-gone'])[k],
       CASE WHEN (n + k) % 3 = 0 THEN 'IN_PROGRESS' ELSE 'COMPLETED' END::"ProgressStatus", n * k * 11,
       CASE WHEN n % 4 = 0 THEN '{"hidden":true}'::jsonb END, pg_temp.ago((n * k) % 40 + 0.5 + n * 0.001 + k * 0.0001)
FROM generate_series(3, 45) n, generate_series(1, 3) k WHERE n % 5 <> 0;
INSERT INTO "Progress" (id, "studentId", "moduleSlug", "lessonId", "activityId", status, "timeSpentS", "gameSpecific", "updatedAt") VALUES
  -- One day ago only: a streak of one that ended yesterday.
  ('px-pr-st-1', 'student-123', 'k2-stem-tank-trek', NULL, 'tank-trek', 'COMPLETED', 0, '{"score":1.50}', pg_temp.ago(1)),
  ('px-pr-st-2', 'student-123', 'k2-stem-maze-maps', NULL, 'maze-maps', 'IN_PROGRESS', 12, NULL, pg_temp.ago(20.5)),
  ('px-pr-st-3', 'student-123', 'px-odd', 'px-l-odd-a', 'px-a-none', 'IN_PROGRESS', 1, NULL, pg_temp.ago(4.5)),
  ('px-pr-pin', 'px-pin', 'k2-stem-tank-trek', NULL, 'tank-trek', 'COMPLETED', 61, NULL, pg_temp.ago(6)),
  -- A teacher on the roster also has progress.
  ('px-pr-idle', 'px-idle', 'k2-stem-tank-trek', NULL, 'tank-trek', 'IN_PROGRESS', 1, NULL, pg_temp.ago(30.5));

-- Finishes inside and outside the week, before enrolling, and of things that are not games.
INSERT INTO "ActivityFinishReceipt" ("progressId", "attemptId", "isReplay", "createdAt") VALUES
  ('px-pr-st-1', '00000000-0000-4000-8000-000000000001', false, pg_temp.ago(1)),
  ('px-pr-st-1', '00000000-0000-4000-8000-000000000002', true,  pg_temp.ago(0.5)),
  ('px-pr-st-2', '00000000-0000-4000-8000-000000000003', false, pg_temp.ago(6.5)),
  ('px-pr-st-3', '00000000-0000-4000-8000-000000000004', false, pg_temp.ago(1.5)),
  ('px-pr-03-1', '00000000-0000-4000-8000-000000000005', false, pg_temp.ago(7.5)),
  ('px-pr-04-1', '00000000-0000-4000-8000-000000000006', false, pg_temp.ago(2.5)),
  ('px-pr-pin',  '00000000-0000-4000-8000-000000000007', false, pg_temp.ago(5.5));

INSERT INTO "GamePersonalBest" (id, "studentId", "gameKey", "bestScore", "lastScore", "bestStreak", "bestRoundsCompleted", "playCount", "firstPlayedAt", "lastPlayedAt", meta) VALUES
  ('px-g-1', 'student-123', 'tank_trek', 2147483647, 0, 0, 0, 1, pg_temp.ago(9.5), pg_temp.ago(1.5), NULL),
  ('px-g-2', 'student-123', 'great_work', 0, 0, 0, 0, 3, pg_temp.ago(9.5), pg_temp.ago(0.5), '{"overall":{"cycles":3,"cost":1e2,"area":1.0},"byTarget":{"b":1,"a":2,"10":3,"9":4}}');

-- Specialised avatars: one may read the Reedlight journal in each band, others stop at each gate.
INSERT INTO "User" (id, name, role, "createdAt", "updatedAt")
SELECT id, id, 'student', pg_temp.ago(30.5), pg_temp.ago(30.5)
FROM unnest(ARRAY['px-bio-upper', 'px-bio-k2', 'px-bio-nowhere', 'px-bio-short', 'px-bio-ai', 'px-bio-general']) id;
INSERT INTO "Enrollment" (id, "studentId", "courseId", "enrolledAt") VALUES
  ('px-e-bio-1', 'px-bio-upper', 'px-theirs', pg_temp.ago(9.5)), ('px-e-bio-2', 'px-bio-upper', 'px-full', pg_temp.ago(8.5)),
  ('px-e-bio-3', 'px-bio-k2', 'px-theirs', pg_temp.ago(7.5));
INSERT INTO "Avatar" (id, "studentId", stage, archetype, level, xp) VALUES
  ('px-av-1', 'px-bio-upper', 'SPECIALIZED', 'BIOTECH', 6, 900), ('px-av-2', 'px-bio-k2', 'SPECIALIZED', 'BIOTECH', 6, 900),
  ('px-av-3', 'px-bio-nowhere', 'SPECIALIZED', 'BIOTECH', 6, 900), ('px-av-4', 'px-bio-short', 'SPECIALIZED', 'BIOTECH', 6, 900),
  ('px-av-5', 'px-bio-ai', 'SPECIALIZED', 'AI', 6, 900), ('px-av-6', 'px-bio-general', 'GENERAL', 'QUANTUM', 1, 0);
INSERT INTO "Progress" (id, "studentId", "moduleSlug", "activityId", status, "timeSpentS", "updatedAt")
SELECT format('px-pr-%s-%s', who, what), who, 'px-any', what, 'COMPLETED', 1, pg_temp.ago(5.5)
FROM unnest(ARRAY['px-bio-upper', 'px-bio-k2', 'px-bio-nowhere', 'px-bio-short', 'px-bio-ai', 'px-bio-general']) who,
     unnest(ARRAY['track-maker', 'great-work', 'echo-avenue', 'waterworks', 'biome-buddy', 'biotrail', 'reedlight-expedition']) what
WHERE NOT (who = 'px-bio-short' AND what = 'waterworks');
INSERT INTO "ReedlightFinding" ("progressId", "gradeBand", "conditionId", report, "completedAt") VALUES
  ('px-pr-px-bio-upper-reedlight-expedition', 'g3_5', 'mixed', '{}', pg_temp.ago(1)),
  ('px-pr-px-bio-upper-reedlight-expedition', 'g3_5', 'normal', '{}', pg_temp.ago(0.5)),
  ('px-pr-px-bio-upper-reedlight-expedition', 'k2', 'storm', '{}', pg_temp.ago(1));
