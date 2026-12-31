-- What a teacher, an administrator and the learners can have changed between two seeds: every column of
-- every seeded row that they, or an older release, could have written.

INSERT INTO "User" (id, name, email, role, "updatedAt") VALUES
  ('other-teacher', 'Other', 'other@test.com', 'teacher', '2026-01-01'),
  ('real-learner', 'Learner', NULL, 'student', '2026-01-01');
UPDATE "User" SET name = 'Changed ' || name, password = 'changed', xp = 77, level = 'Changed', streak = 9,
  grade = 2, "loginIcon" = 'x', "userType" = 'changed', "ageBand" = 'changed', "birthYear" = 1999,
  bio = 'Mine', school = 'A school', subject = 'Science', "preferredLanguage" = 'es', "loginPin" = 'pin',
  "avatarUrl" = '/mine.png', "sessionVersion" = 3, "homeAccessEnabled" = true,
  "createdAt" = '2026-01-01', "updatedAt" = '2026-01-01';
-- Found by its id.
UPDATE "User" SET email = 'moved@test.com' WHERE id = 'student-123';

UPDATE "Course" SET name = 'Changed ' || name, "gradeBand" = 'changed', "teacherId" = 'other-teacher',
  "defaultLanguage" = 'es', kind = 'changed', "createdAt" = '2026-01-01', "updatedAt" = '2026-01-01';
INSERT INTO "Course" (id, name, "teacherId", "joinCode", "gradeBand", "updatedAt") VALUES
  ('real-course', 'Real', 'other-teacher', 'REAL01', 'g3_5', '2026-01-01');
UPDATE "Enrollment" SET grade = '2', "enrolledAt" = '2026-01-01';
DELETE FROM "Enrollment" WHERE "studentId" IN ('star-luna', 'jordan-g35');
INSERT INTO "Enrollment" (id, "studentId", "courseId", "enrolledAt")
SELECT 'e-' || u.id || c."joinCode", u.id, c.id, '2026-01-01'
FROM "User" u, "Course" c
WHERE (u.id, c."joinCode") IN (('explorer-set2', 'GRADE35'), ('star-nova', 'REAL01'),
  ('jordan-g35', 'STARS1'), ('jordan-g35', 'REAL01'), ('real-learner', 'STARS1'), ('real-learner', 'REAL01'));

UPDATE "Progress" SET status = 'IN_PROGRESS', "timeSpentS" = 5, "moduleSlug" = 'changed',
  "lessonId" = 'changed', "gameSpecific" = '{"score": 1}', "updatedAt" = '2026-01-01';
DELETE FROM "Progress" WHERE "activityId" = 'tank-trek';
INSERT INTO "Progress" (id, "studentId", "activityId", "moduleSlug", status, "timeSpentS", "updatedAt") VALUES
  ('p-real', 'real-learner', 'lost-steps', 'k2-stem-sequencing', 'COMPLETED', 60, '2026-01-01'),
  ('p-more', 'explorer-set2', 'lost-steps', 'k2-stem-sequencing', 'COMPLETED', 60, '2026-01-01');
UPDATE "Avatar" SET level = 9, xp = 999, hp = 50, energy = 40, speed = 30, control = 20, focus = 10,
  stage = 'SPECIALIZED', archetype = 'AI';
INSERT INTO "UnlockedAbility" (id, "avatarId", "abilityId")
SELECT 'u-' || a."studentId", a.id, b.id FROM "Avatar" a, "Ability" b WHERE b.name = 'Overclock';
UPDATE "Ability" SET config = '{"value": 1}' WHERE name = 'Overclock';
DELETE FROM "Ability" WHERE name = 'Nano Heal';
UPDATE "GamePersonalBest" SET "bestScore" = 1, "lastScore" = 1, "bestStreak" = 1, "bestRoundsCompleted" = 1,
  "playCount" = 9, meta = '{"a": 1}', "firstPlayedAt" = '2026-01-01', "lastPlayedAt" = '2026-01-01';
UPDATE "Creation" SET "authorId" = 'star-comet', type = 'changed', title = 'Changed', content = '{}',
  status = 'IN_PROGRESS', encouragements = 9, "createdAt" = '2026-01-01', "updatedAt" = '2026-01-01',
  "courseId" = 'real-course';

UPDATE "Module" SET title = 'Changed', description = 'Changed', level = 'changed', published = false;
INSERT INTO "Module" (id, slug, title, description, level, published) VALUES
  ('data-dash', 'g35-data-dash-sort-discover', 'Data Dash', 'Legacy', 'G3-5', true),
  ('real-module', 'real-module', 'Real', 'A module of their own', 'K-2', true);
UPDATE "Unit" SET "teacherId" = 'other-teacher', "order" = 4;
UPDATE "Lesson" SET "order" = 4;
-- Titles that the seed does not look for, or puts back.
UPDATE "Unit" SET title = 'Changed' WHERE id IN ('biotrail-expedition', 'waterworks-workshop')
  OR "moduleId" IN (SELECT id FROM "Module" WHERE slug IN ('k2-stem-maze-maps', 'k2-stem-echo-avenue'));
UPDATE "Lesson" SET title = 'Changed' WHERE id IN ('biotrail-field-lab', 'waterworks-lab')
  OR "unitId" IN (SELECT id FROM "Unit" WHERE title = 'Changed');
UPDATE "Unit" SET "moduleId" = 'real-module' WHERE id = 'sparbots-coaching';
UPDATE "Lesson" SET "unitId" = 'sparbots-coaching' WHERE id = 'lantern-grove-trail';
-- A second unit with lessons is kept; other lessons of the first unit, and what follows the quiz, are not.
INSERT INTO "Unit" (id, "moduleId", title, "order", "teacherId")
SELECT 'later-unit', id, 'Later', 9, 'other-teacher' FROM "Module" WHERE slug = 'k2-stem-maze-maps';
INSERT INTO "Lesson" (id, "unitId", title, "order") VALUES ('later-lesson', 'later-unit', 'Later', 1);
INSERT INTO "Activity" (id, "lessonId", title, kind, "order", content) VALUES
  ('later-activity', 'later-lesson', 'Later', 'INFO', 7, 'x');
INSERT INTO "Lesson" (id, "unitId", title, "order")
SELECT 'old-lesson-' || u.id, u.id, 'Old', 8 FROM "Unit" u JOIN "Module" m ON m.id = u."moduleId"
WHERE m.slug IN ('k2-stem-sky-shield', 'k2-stem-track-maker', 'k2-stem-sequencing') ;
UPDATE "Lesson" l SET id = 'old-lesson-' || m.slug
FROM "Unit" u JOIN "Module" m ON m.id = u."moduleId" WHERE l."unitId" = u.id AND l.title = 'Old';
INSERT INTO "Activity" (id, "lessonId", title, kind, "order", content)
SELECT 'of-' || id, id, 'Old', 'INFO', 1, 'x' FROM "Lesson" WHERE title = 'Old';
INSERT INTO "Activity" (id, "lessonId", title, kind, "order", content)
SELECT 'beyond-' || m.slug || n, l.id, 'Beyond', 'INFO', n, 'x'
FROM generate_series(4, 5) n, "Lesson" l JOIN "Unit" u ON u.id = l."unitId" JOIN "Module" m ON m.id = u."moduleId"
WHERE m.slug IN ('k2-stem-fast-lane', 'k2-stem-rhyme-ride') AND l.title <> 'Old';

UPDATE "Activity" SET title = 'Changed', content = 'changed'
WHERE title NOT IN ('Robot Parts', 'Old', 'Beyond', 'Later');
UPDATE "Activity" SET content = 'changed' WHERE title = 'Robot Parts';
UPDATE "Activity" SET id = 'was-' || id WHERE id IN ('lost-steps', 'maze-maps');
UPDATE "Activity" SET kind = 'INTERACT' WHERE "order" = 3;
UPDATE "Activity" SET "lessonId" = 'waterworks-lab', kind = 'INFO', "order" = 6 WHERE id = 'biotrail';
DELETE FROM "Activity" WHERE id IN ('sky-shield', 'qubit_cove');
INSERT INTO "Activity" (id, "lessonId", title, kind, "order", content)
SELECT 'build-a-bot', id, 'Build a Bot', 'INTERACT', 2, 'x' FROM "Lesson" WHERE title LIKE 'Lesson 1:%';

UPDATE "ModuleFamily" SET title = 'Changed', "iconEmoji" = 'x';
INSERT INTO "ModuleVariant" (id, "familyId", band, version, title, status, "moduleSlug")
SELECT v.id, f.id, 'g3_5', v.version, 'Data Dash', 'active', v.slug
FROM "ModuleFamily" f, (VALUES ('dash-1', '1.0', NULL), ('dash-2', '2.0', 'g35-data-dash-sort-discover'),
  ('mine', 'mine', NULL)) v(id, version, slug) WHERE f.key = 'sorting';
UPDATE "ModuleVariant" SET title = 'Changed', subtitle = 'Changed', status = 'changed',
  "contentConfig" = '{"changed": true}' WHERE id NOT IN ('dash-1', 'dash-2', 'mine');
UPDATE "ModuleVariant" SET "moduleSlug" = 'real-module' WHERE version = '1.0' AND id <> 'dash-1';
UPDATE "ClassModuleAssignment" SET "orderIndex" = 7, "isLocked" = true, "dueAt" = '2026-02-02',
  "assignedAt" = '2026-01-01';
DELETE FROM "ClassModuleAssignment"
WHERE "moduleVariantId" IN (SELECT id FROM "ModuleVariant" WHERE "moduleSlug" = 'k2-stem-tank-trek');
INSERT INTO "ClassModuleAssignment" (id, "courseId", "moduleVariantId", "orderIndex", "assignedAt")
SELECT 'chosen', id, 'mine', 3, '2026-01-01' FROM "Course" WHERE "joinCode" = 'UPPER35';

UPDATE "PathwayCohort" SET name = 'Changed', band = 'changed', "sitePartner" = 'Changed',
  "facilitatorId" = 'other-teacher', "trackIds" = '{changed}', status = 'changed', description = 'Changed',
  "maxEnrollment" = 1, "startDate" = '2026-01-01', "endDate" = '2026-01-01', notes = '[]',
  "createdAt" = '2026-01-01', "updatedAt" = '2026-01-01';
UPDATE "PathwayEnrollment" SET status = 'changed', source = 'changed', "acceptedAt" = NULL,
  "revokedAt" = '2026-01-01', "trackBoundaries" = '{"a": 1}', "enrolledAt" = '2026-01-01';
UPDATE "PathwayMilestone" SET status = 'changed', score = 1, "completedAt" = NULL, "hookCompleted" = false,
  "readingCompleted" = false, "lessonCompleted" = false, "practiceCompleted" = false,
  "homeworkSubmitted" = false, "homeworkResponse" = 'Changed', "quizCompleted" = false, "quizScore" = 1,
  "timeSpentMinutes" = 1, artifacts = '[1]', "createdAt" = '2026-01-01', "updatedAt" = '2026-01-01';
INSERT INTO "PathwayMilestone" (id, "userId", "trackSlug", "moduleSlug", status)
SELECT 'm-' || t || m, u.id, t, m, 'in_progress'
FROM "User" u, (VALUES ('cyber-launch', 'career-map'), ('other-track', 'cyber-foundations')) v(t, m)
WHERE u.email = 'marcus@test.com';
UPDATE "PathwayOnboarding" SET "avatarChosen" = false, "avatarSlug" = 'changed', "skillsTourViewed" = false,
  "skillsTourSkipped" = true, "missionStatement" = 'Changed', "dailyGoalLevel" = 'light',
  "toolboxIntroSeen" = true, "startedAt" = '2026-01-01', "completedAt" = NULL;
-- One finished it long ago, the other has not.
UPDATE "PathwayOnboarding" SET "completedAt" = '2026-01-01'
WHERE "userId" IN (SELECT id FROM "User" WHERE email = 'marcus@test.com');
UPDATE "PathwayBadge" SET metadata = '{"changed": true}', "earnedAt" = '2026-01-01';
UPDATE "PathwayDailyGoal" SET goals = '[]', "allComplete" = true, "bonusAwarded" = true,
  "createdAt" = '2026-01-01', "updatedAt" = '2026-01-01';
UPDATE "Experiment" SET name = 'Changed', hypothesis = 'Changed', metric = 'changed', status = 'running',
  "trafficSplit" = 1, "createdBy" = 'other-teacher', conclusion = 'Changed', "createdAt" = '2026-01-01';
