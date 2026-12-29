-- A classroom that was there before the first seed: some of what the seed looks for exists, under other
-- ids and with other owners, and some of it only in part.

INSERT INTO "User" (id, name, email, role, password, "updatedAt") VALUES
  ('known-teacher', 'Known', 'teacher@school.com', 'teacher', 'old', '2026-01-01'),
  ('known-student', 'Known', 'student@test.com', 'student', 'old', '2026-01-01'),
  ('known-explorer', 'Known', 'explorer@test.com', 'student', 'old', '2026-01-01'),
  ('known-graduate', 'Known', 'grad-reina@brightboost.local', 'student', 'old', '2026-01-01'),
  ('star-comet', 'Known', 'comet@test.com', 'student', 'old', '2026-01-01'),
  ('other-teacher', 'Other', 'other@test.com', 'teacher', NULL, '2026-01-01'),
  ('real-learner', 'Learner', NULL, 'student', NULL, '2026-01-01');
INSERT INTO "Course" (id, name, "teacherId", "joinCode", "updatedAt") VALUES
  ('known-stars', 'Known', 'other-teacher', 'STARS1', '2026-01-01'),
  ('known-g35', 'Known', 'other-teacher', 'GRADE35', '2026-01-01'),
  ('real-course', 'Real', 'known-teacher', 'REAL01', '2026-01-01');
INSERT INTO "Enrollment" (id, "studentId", "courseId", "enrolledAt") VALUES
  ('e1', 'known-explorer', 'known-g35', '2026-01-01'), ('e2', 'known-explorer', 'known-stars', '2026-01-01'),
  ('e3', 'real-learner', 'real-course', '2026-01-01'), ('e4', 'star-comet', 'real-course', '2026-01-01');
INSERT INTO "Ability" (id, name, archetype, "reqLevel", config) VALUES ('ab', 'Known', 'AI', 1, '{}');
INSERT INTO "Avatar" (id, "studentId", stage, archetype, level, xp) VALUES
  ('v1', 'real-learner', 'SPECIALIZED', 'AI', 2, 150), ('v2', 'known-explorer', 'GENERAL', NULL, 1, 0);
INSERT INTO "UnlockedAbility" (id, "avatarId", "abilityId") VALUES ('ua', 'v1', 'ab');
INSERT INTO "Progress" (id, "studentId", "activityId", "moduleSlug", status, "timeSpentS", "updatedAt") VALUES
  ('p1', 'real-learner', 'gotcha-gears', 'k2-stem-gotcha-gears', 'COMPLETED', 9, '2026-01-01'),
  ('p2', 'known-explorer', 'rhyme-ride', 'k2-stem-rhyme-ride', 'IN_PROGRESS', 9, '2026-01-01');

INSERT INTO "Module" (id, slug, title, description, level, published)
SELECT 'm-' || s, s, 'Known', 'Known', 'K-2', false
FROM unnest(ARRAY['stem-1-intro', 'k2-stem-gotcha-gears', 'k2-stem-maze-maps', 'k2-stem-move-measure',
                  'k2-stem-qualify-tune-race', 'k2-stem-waterworks', 'k2-stem-tank-trek']) s;
INSERT INTO "Unit" (id, "moduleId", title, "order", "teacherId") VALUES
  ('u-intro', 'm-stem-1-intro', 'Unit 1: Robots', 1, 'other-teacher'),
  ('u-gears', 'm-k2-stem-gotcha-gears', 'Unit 1: Strategy Steps', 1, 'other-teacher'),
  ('u-measure', 'm-k2-stem-move-measure', 'Known', 1, 'other-teacher'),
  ('u-race-2', 'm-k2-stem-qualify-tune-race', 'Second', 2, 'other-teacher'),
  ('u-race-1', 'm-k2-stem-qualify-tune-race', 'First', 1, 'other-teacher'),
  ('waterworks-workshop', 'm-k2-stem-waterworks', 'Known', 3, 'other-teacher'),
  ('u-tank', 'm-k2-stem-tank-trek', 'Unit 1: Robot Navigation', 3, 'other-teacher');
INSERT INTO "Lesson" (id, "unitId", title, "order") VALUES
  ('l-intro', 'u-intro', 'Lesson 1: What is a Robot?', 1), ('l-gears', 'u-gears', 'Gotcha Gears', 3),
  ('l-race-1', 'u-race-2', 'Of the second', 1), ('l-race-3', 'u-race-1', 'Third', 3),
  ('l-race-2', 'u-race-1', 'Second', 2);
INSERT INTO "Activity" (id, "lessonId", title, kind, "order", content) VALUES
  ('a-parts', 'l-intro', 'Robot Parts', 'INFO', 1, 'Known'),
  ('a-gears', 'l-gears', 'Known', 'INTERACT', 2, ''),
  ('a-gears-3', 'l-gears', 'Known', 'INFO', 3, NULL),
  ('a-race-story', 'l-race-2', 'Known', 'INFO', 1, 'Known'),
  ('a-race-quiz', 'l-race-2', 'Known', 'INTERACT', 3, 'Known'),
  ('a-race-old', 'l-race-3', 'Known', 'INTERACT', 2, 'Known');

INSERT INTO "ModuleFamily" (id, key, title) VALUES ('f1', 'sorting', 'Known'), ('f2', 'real', 'Real'),
  ('f3', 'core-game-waterworks', 'Known');
INSERT INTO "ModuleVariant" (id, "familyId", band, version, title, status, "moduleSlug") VALUES
  ('v-lab', 'f1', 'g3_5', '1.0', 'Known', 'active', NULL), ('v-k2', 'f1', 'k2', '1.0', 'Known', 'off', NULL),
  ('v-real', 'f2', 'g3_5', '1.0', 'Real', 'active', NULL),
  ('v-water', 'f3', 'g3_5', 'playable-1', 'Known', 'draft', NULL);
INSERT INTO "ClassModuleAssignment" (id, "courseId", "moduleVariantId", "orderIndex", "assignedAt") VALUES
  ('c1', 'known-g35', 'v-lab', 4, '2026-01-01');
INSERT INTO "PathwayCohort" (id, name, band, "facilitatorId", "joinCode", status, "createdAt", "updatedAt") VALUES
  ('h1', 'Known', 'explorer', 'other-teacher', 'ETO2026', 'draft', '2026-01-01', '2026-01-01'),
  ('h2', 'Known', 'explorer', 'other-teacher', 'ETO2025F', 'active', '2026-01-01', '2026-01-01');
INSERT INTO "PathwayEnrollment" (id, "userId", "cohortId", "enrolledAt") VALUES
  ('pe1', 'known-graduate', 'h2', '2026-01-01'), ('pe2', 'known-graduate', 'h1', '2026-01-01');
