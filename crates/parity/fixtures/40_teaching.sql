-- What a teacher has besides classes.
INSERT INTO "TeacherPrepChecklist" (id, "teacherId", "moduleSlug", items, "completedAt", "createdAt", "updatedAt") VALUES
  ('px-tp-1', 'px-owner', 'k2-stem-tank-trek', '[{"id":"b","done":true},{"id":"a","done":false}]', pg_temp.ago(1), pg_temp.ago(2), pg_temp.ago(1)),
  ('px-tp-2', 'px-owner', 'k2-stem-rhyme-ride', '{"10":true,"2":false}', NULL, pg_temp.ago(2), pg_temp.ago(1)),
  ('px-tp-3', 'px-owner', 'px-unknown', '[]', NULL, pg_temp.ago(2), pg_temp.ago(1));

INSERT INTO "Resource" (id, title, description, type, "moduleSlug", category, "contentHtml", "contentUrl", printable, "titleEs", "descriptionEs", "contentHtmlEs", "createdAt", "updatedAt") VALUES
  ('px-r-1', 'Worksheet & <b>bold</b>', 'Describe', 'WORKSHEET', 'k2-stem-tank-trek', 'planning', '<h2>Hi</h2>', NULL, true, 'Hoja', 'Describir', '<h2>Hola</h2>', pg_temp.ago(9.5), pg_temp.ago(1)),
  ('px-r-2', 'Guide', '', 'GUIDE', 'k2-stem-tank-trek', 'assessment', '<p>Only English</p>', NULL, true, '', NULL, NULL, pg_temp.ago(8.5), pg_temp.ago(1)),
  ('px-r-3', 'Link', 'Elsewhere', 'LINK', NULL, 'planning', NULL, 'https://example.com', false, NULL, NULL, NULL, pg_temp.ago(7.5), pg_temp.ago(1)),
  ('px-r-4', 'alpha', 'Order', 'GUIDE', NULL, 'planning', '', NULL, false, 'Alfa', NULL, '<p>Solo español</p>', pg_temp.ago(6.5), pg_temp.ago(1)),
  ('px-r-5', 'Árbol', 'Order', 'GUIDE', 'k2-stem-sky-shield', 'planning', '<p>x</p>', NULL, false, NULL, NULL, NULL, pg_temp.ago(6.5), pg_temp.ago(1)),
  ('px-r-6', 'Zebra', 'Order', 'GUIDE', 'k2-stem-sky-shield', 'planning', '<p>x</p>', NULL, false, NULL, NULL, NULL, pg_temp.ago(6.5), pg_temp.ago(1));

INSERT INTO "PDSession" (id, "teacherId", date, "durationMinutes", topic, facilitator, notes, "actionItems", "relatedModuleSlugs", "isTemplate", "createdAt", "updatedAt") VALUES
  ('px-pd-1', 'px-owner', pg_temp.ago(3), 50, 'Robots', 'Ann', 'notes', '["b","a"]', '["k2-stem-tank-trek"]', false, pg_temp.ago(3), pg_temp.ago(1)),
  ('px-pd-2', 'px-owner', pg_temp.ago(30), 25, 'Ciência', NULL, NULL, NULL, NULL, false, pg_temp.ago(2), pg_temp.ago(1)),
  ('px-pd-3', 'px-owner', pg_temp.ago(-3), 100, 'My template', NULL, NULL, '[]', '[]', true, pg_temp.ago(1), pg_temp.ago(1)),
  ('px-pd-4', 'px-other', pg_temp.ago(10), 15, 'Their template', NULL, NULL, NULL, NULL, true, pg_temp.ago(1), pg_temp.ago(1)),
  ('px-pd-5', 'px-other', pg_temp.ago(11), 45, 'Theirs', NULL, NULL, NULL, NULL, false, pg_temp.ago(1), pg_temp.ago(1));
INSERT INTO "PDReflection" (id, "teacherId", "pdSessionId", "moduleSlug", "whatWorked", "whatToChange", "studentObservations", "createdAt", "updatedAt") VALUES
  ('px-rf-1', 'px-owner', 'px-pd-1', NULL, 'All', NULL, 'Quiet', pg_temp.ago(2), pg_temp.ago(1)),
  ('px-rf-2', 'px-owner', 'px-pd-1', 'k2-stem-tank-trek', NULL, 'Less', NULL, pg_temp.ago(1), pg_temp.ago(1)),
  ('px-rf-3', 'px-other', 'px-pd-1', NULL, NULL, NULL, NULL, pg_temp.ago(1), pg_temp.ago(1));
INSERT INTO "FacultyPost" (id, "authorId", "moduleSlug", title, content, "isPinned", "parentId", "createdAt", "updatedAt") VALUES
  ('px-fp-1', 'px-owner', 'k2-stem-tank-trek', 'Tip', 'Try "this" <now>', false, NULL, pg_temp.ago(1), pg_temp.ago(1)),
  ('px-fp-2', 'px-other', NULL, NULL, 'Pinned 📌', true, NULL, pg_temp.ago(9), pg_temp.ago(1)),
  ('px-fp-3', 'px-other', NULL, 'New', 'Plain', false, NULL, pg_temp.ago(0.5), pg_temp.ago(0.5)),
  ('px-fp-4', 'px-owner', 'k2-stem-tank-trek', NULL, 'Second reply', false, 'px-fp-1', pg_temp.ago(0.25), pg_temp.ago(0.25)),
  ('px-fp-5', 'px-other', NULL, NULL, 'First reply', false, 'px-fp-1', pg_temp.ago(0.75), pg_temp.ago(0.75));

INSERT INTO "BenchmarkTemplate" (id, title, "gradeRange", subject, questions, "createdAt") VALUES
  ('px-bt-1', 'Loops', 'K-2', 'STEM', '[{"id":"q1","prompt":"¿Qué?","choices":["a","b"],"correctIndex":1,"skillTag":"loops"},{"id":"q2","prompt":"Why?","choices":["x"],"correctIndex":0}]', pg_temp.ago(20)),
  ('px-bt-2', 'Zero', '3-5', 'Math', '[]', pg_temp.ago(30)),
  ('px-bt-3', 'Unused', '3-5', 'Math', '[]', pg_temp.ago(10));
INSERT INTO "BenchmarkAssignment" (id, "courseId", "templateId", kind, status, "createdAt") VALUES
  ('px-ba-pre',   'px-full',  'px-bt-1', 'PRE',  'OPEN',   pg_temp.ago(9)),
  ('px-ba-post',  'px-full',  'px-bt-1', 'POST', 'OPEN',   pg_temp.ago(8)),
  ('px-ba-zero',  'px-full',  'px-bt-2', 'PRE',  'CLOSED', pg_temp.ago(7)),
  ('px-ba-zpost', 'px-full',  'px-bt-2', 'POST', 'OPEN',   pg_temp.ago(11)),
  ('px-ba-small', 'px-small', 'px-bt-1', 'POST', 'OPEN',   pg_temp.ago(6));
INSERT INTO "BenchmarkAttempt" (id, "assignmentId", "studentId", answers, score, "totalQuestions", "timeSpentS", "createdAt")
SELECT format('px-bx-%s-%s', k, n), CASE k WHEN 1 THEN 'px-ba-pre' ELSE 'px-ba-post' END, format('px-s%s', lpad(n::text, 2, '0')),
       jsonb_build_array(
         jsonb_build_object('questionId', 'q1', 'selectedIndex', 1, 'isCorrect', (n + k) % 3 <> 0, 'skillTag', 'loops'),
         jsonb_build_object('questionId', 'q2', 'selectedIndex', 0, 'isCorrect', n % 2 = 0),
         jsonb_build_object('questionId', 'q3', 'selectedIndex', 0, 'isCorrect', false, 'skillTag', CASE k WHEN 1 THEN 'only pre' ELSE 'only post' END)),
       (n + k) % 4, 3, n * 10, pg_temp.ago(n)
FROM generate_series(1, 12) n, generate_series(1, 2) k WHERE n + k NOT IN (5, 13);
INSERT INTO "BenchmarkAttempt" (id, "assignmentId", "studentId", answers, score, "totalQuestions", "timeSpentS", "createdAt") VALUES
  ('px-bx-home', 'px-ba-pre', 'px-home', '[]', 2, 3, 9, pg_temp.ago(1)),
  -- No questions: percentages divide by zero.
  ('px-bx-z1', 'px-ba-zero', 'px-s01', '[]', 0, 0, 1, pg_temp.ago(1)),
  ('px-bx-z2', 'px-ba-zero', 'px-s02', '[]', 1, 0, 1, pg_temp.ago(1));

INSERT INTO "DonationReceipt" ("campaignId", "paymentId", "paidCents", "refundedCents", "paidAt") VALUES
  ('spring', 'p1', 2500, 0, '2026-02-01T00:00:00Z'), ('spring', 'p2', 1000, 250, '2026-01-01T00:00:00Z'),
  ('spring', 'early', 9900, 0, '2025-12-31T23:59:59.999Z'), ('autumn', 'p1', 700, 0, '2026-02-01T00:00:00Z'),
  ('huge', 'p1', 2147483647, 0, '2026-02-01T00:00:00Z'), ('huge', 'p2', 2147483647, 1, '2026-02-01T00:00:00Z');

INSERT INTO "Experiment" (id, slug, name, hypothesis, metric, status, "trafficSplit", "createdBy", "createdAt", "completedAt", conclusion) VALUES
  ('px-x-1', 'px-running', 'Running', 'It helps', 'finish', 'running', 50, 'px-admin', pg_temp.ago(5), NULL, NULL),
  ('px-x-2', 'px-done', 'Done', 'It did', 'finish', 'completed', 10, 'px-admin', pg_temp.ago(50), pg_temp.ago(1), 'Sí');
INSERT INTO "ExperimentAssignment" (id, "experimentId", "userId", variant, "assignedAt") VALUES
  ('px-xa-1', 'px-x-1', 'student-123', 'variant', pg_temp.ago(4)), ('px-xa-2', 'px-x-1', 'px-s01', 'control', pg_temp.ago(4)),
  ('px-xa-3', 'px-x-1', 'px-s02', 'control', pg_temp.ago(4)), ('px-xa-4', 'px-x-1', 'px-s03', 'control', pg_temp.ago(4));
INSERT INTO "ExperimentEvent" (id, "experimentId", "userId", variant, "eventName", "eventValue", metadata, "timestamp") VALUES
  ('px-xe-1', 'px-x-1', 'px-s01', 'control', 'finish', 1, NULL, pg_temp.ago(3)), ('px-xe-2', 'px-x-1', 'px-s02', 'control', 'finish', 0.1, NULL, pg_temp.ago(3)),
  ('px-xe-3', 'px-x-1', 'px-s02', 'control', 'finish', 0.2, NULL, pg_temp.ago(3)), ('px-xe-4', 'px-x-1', 'px-s02', 'control', 'finish', NULL, NULL, pg_temp.ago(3)),
  ('px-xe-5', 'px-x-1', 'px-s02', 'control', '20', 5, NULL, pg_temp.ago(3)), ('px-xe-6', 'px-x-1', 'px-s02', 'control', '3', 5, NULL, pg_temp.ago(3)),
  ('px-xe-7', 'px-x-1', 'student-123', 'variant', 'open', 1e21, NULL, pg_temp.ago(3)), ('px-xe-8', 'px-x-1', 'student-123', 'third', 'open', 1, NULL, pg_temp.ago(3));
