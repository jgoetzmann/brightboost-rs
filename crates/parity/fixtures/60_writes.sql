-- What the writing endpoints need and the reading ones do not.

-- A module to play in. It is not published, which no writer looks at and which keeps it off the lists.
INSERT INTO "Module" (id, slug, title, description, level, published) VALUES
  ('px-m-play', 'px-play', 'Play', 'For completions', 'G3-5', false);
INSERT INTO "Unit" (id, "moduleId", title, "order", "teacherId") VALUES ('px-u-play', 'px-m-play', 'Play unit', 1, 'px-owner');
INSERT INTO "Lesson" (id, "unitId", title, "order") VALUES ('px-l-play', 'px-u-play', 'Play lesson', 1);
INSERT INTO "Activity" (id, "lessonId", title, kind, "order", content) VALUES
  ('px-play-a', 'px-l-play', 'A', 'INTERACT', 1, '{"gameKey":"px_a"}'),
  ('px-play-b', 'px-l-play', 'B', 'INTERACT', 2, '{"gameKey":"px_b"}'),
  ('px-play-c', 'px-l-play', 'C', 'INTERACT', 3, '{"gameKey":"px_c"}'),
  ('px-play-d', 'px-l-play', 'D', 'INTERACT', 4, '{"gameKey":"px_d"}'),
  ('px-play-info', 'px-l-play', 'Reading', 'INFO', 5, '{"type":"story_quiz","questions":[]}'),
  ('px-play-rounds', 'px-l-play', 'Seven rounds', 'INTERACT', 6, '{"gameKey":"px_rounds","rounds":[1,2,3,4,5,6,7]}'),
  ('px-play-no-rounds', 'px-l-play', 'Zero rounds', 'INTERACT', 7, '{"gameKey":"px_rounds","rounds":[]}'),
  ('px-play-odd-rounds', 'px-l-play', 'Rounds that are a number', 'INTERACT', 8, '{"gameKey":"px_rounds","rounds":3}'),
  ('px-play-alias', 'px-l-play', 'Another name', 'INTERACT', 9, '{"gameKey":"sequence_drag_drop"}'),
  -- These claim the key of a lesson that checks its evidence.
  ('px-play-lantern', 'px-l-play', 'False lantern', 'INTERACT', 10, '{"gameKey":"lantern_grove"}'),
  ('px-play-lagoon', 'px-l-play', 'False lagoon', 'INTERACT', 11, '{"gameKey":"lupas_lagoon"}'),
  ('px-play-reedlight', 'px-l-play', 'False expedition', 'INTERACT', 12, '{"gameKey":"reedlight_expedition"}'),
  ('px-play-machine', 'px-l-play', 'False studio', 'INTERACT', 13, '{"gameKey":"great_work"}');

-- Ready for the last lesson of the two other specialties. Their stored level is behind their
-- completions, so the next one raises it by several and grants every ability on the way.
INSERT INTO "User" (id, name, role, "createdAt", "updatedAt")
SELECT id, id, 'student', pg_temp.ago(30.5), pg_temp.ago(30.5)
FROM unnest(ARRAY['px-ai-ready', 'px-quantum-ready', 'px-fresh', 'px-almost', 'px-behind']) id;
INSERT INTO "Enrollment" (id, "studentId", "courseId", "enrolledAt") VALUES
  ('px-e-ai', 'px-ai-ready', 'px-full', pg_temp.ago(9.75)), ('px-e-quantum', 'px-quantum-ready', 'px-small', pg_temp.ago(9.75)),
  ('px-e-fresh', 'px-fresh', 'px-small', pg_temp.ago(9.25)), ('px-e-almost', 'px-almost', 'px-small', pg_temp.ago(9.25));
INSERT INTO "Avatar" (id, "studentId", stage, archetype, level, xp, hp, energy, speed, control, focus) VALUES
  ('px-av-ai', 'px-ai-ready', 'SPECIALIZED', 'AI', 1, 10, 50, 97, 0, 0, 0),
  ('px-av-quantum', 'px-quantum-ready', 'SPECIALIZED', 'QUANTUM', 2, 20, 99, 20, 98, 99, 100),
  -- One completion below a level.
  ('px-av-almost', 'px-almost', 'GENERAL', NULL, 1, 50, 100, 100, 3, 1, 1),
  -- XP was lost: two completions, none of it.
  ('px-av-behind', 'px-behind', 'GENERAL', NULL, 1, 0, 100, 100, 0, 0, 0);
INSERT INTO "Progress" (id, "studentId", "moduleSlug", "activityId", status, "timeSpentS", "updatedAt")
SELECT format('px-pr-%s-%s', who, what), who, 'px-any', what, 'COMPLETED'::"ProgressStatus", 1, pg_temp.ago(5.5)
FROM (VALUES ('px-ai-ready', 'sparbots'), ('px-quantum-ready', 'qubit_cove'), ('px-almost', 'px-play-d'),
             ('px-behind', 'px-play-c'), ('px-behind', 'px-play-d')) AS own (who, what)
UNION ALL
SELECT format('px-pr-%s-%s', who, what), who, 'px-any', what, 'COMPLETED', 1, pg_temp.ago(5.5)
FROM unnest(ARRAY['px-ai-ready', 'px-quantum-ready']) who,
     unnest(ARRAY['track-maker', 'great-work', 'echo-avenue', 'waterworks', 'biome-buddy']) what;

-- An active variant of a module that is not published.
INSERT INTO "ModuleFamily" (id, key, title, "iconEmoji") VALUES ('px-f-d', 'px_play', 'Play', 'p');
INSERT INTO "ModuleVariant" (id, "familyId", band, title, status, "moduleSlug") VALUES ('px-v-d', 'px-f-d', 'g3_5', 'D', 'active', 'px-draft');

-- Questions that nobody would write but a template may hold.
INSERT INTO "BenchmarkTemplate" (id, title, "gradeRange", subject, questions, "createdAt") VALUES
  ('px-bt-4', 'Odd', '3-5', 'Math', '[{"id":"a","choices":["x","y"],"skillTag":"tag"},{"id":"b","choices":"text","correctIndex":0},{"id":"c","choices":["x"],"correctIndex":0,"skillTag":""}]', pg_temp.ago(5)),
  ('px-bt-5', 'Many', '3-5', 'Math', (SELECT jsonb_agg(jsonb_build_object('id', 'm' || n, 'choices', '["x","y","z"]'::jsonb, 'correctIndex', n % 3)) FROM generate_series(1, 12) n), pg_temp.ago(4));
INSERT INTO "BenchmarkAssignment" (id, "courseId", "templateId", kind, status, "createdAt") VALUES
  ('px-ba-odd', 'px-small', 'px-bt-4', 'PRE', 'OPEN', pg_temp.ago(5.5)), ('px-ba-many', 'px-small', 'px-bt-5', 'PRE', 'OPEN', pg_temp.ago(4.5));
