-- What the browser tests and a neighbour leave behind before a reset.
-- The class of the test, used in every way a class can be.
INSERT INTO "Assignment" (id, "courseId", title, "dueDate", status, "updatedAt")
SELECT 'a1', id, 'Read', '2026-01-01', 'OPEN', '2026-01-01' FROM "Course" WHERE "joinCode" = 'E2E001';
INSERT INTO "PulseResponse" (id, "courseId", "respondentId", kind, score)
SELECT 'p1', c.id, u.id, 'STUDENT', 4 FROM "Course" c, "User" u
WHERE c."joinCode" = 'E2E001' AND u.email = 'student1@e2e.invalid';
INSERT INTO "BenchmarkTemplate" (id, title, subject, "gradeRange", questions)
VALUES ('bt', 'Check', 'x', 'k2', '[]');
INSERT INTO "BenchmarkAssignment" (id, "courseId", "templateId", kind)
SELECT 'ba', id, 'bt', 'PRE' FROM "Course" WHERE "joinCode" = 'E2E001';
INSERT INTO "BenchmarkAttempt" (id, "assignmentId", "studentId", answers, score, "totalQuestions", "timeSpentS")
SELECT 'bx', 'ba', id, '[]', 1, 2, 3 FROM "User" WHERE email = 'student2@e2e.invalid';
INSERT INTO "ModuleFamily" (id, key, title, "iconEmoji") VALUES ('mf', 'fam', 'Family', 'x');
INSERT INTO "ModuleVariant" (id, "familyId", band, version, title) VALUES ('mv', 'mf', 'k2', '1', 'V');
INSERT INTO "ClassModuleAssignment" (id, "courseId", "moduleVariantId")
SELECT 'cm', id, 'mv' FROM "Course" WHERE "joinCode" = 'E2E001';
INSERT INTO "Creation" (id, "authorId", "courseId", type, title, content, "updatedAt")
SELECT 'cr', u.id, c.id, 'machine', 'M', '{}', '2026-01-01' FROM "Course" c, "User" u
WHERE c."joinCode" = 'E2E001' AND u.email = 'student3@e2e.invalid';
-- A second class of the teacher, with a pupil who stays.
INSERT INTO "User" (id, name, role, "createdAt", "updatedAt")
VALUES ('stays', 'Other Pupil', 'student', '2026-01-01', '2026-01-01');
INSERT INTO "Course" (id, name, "joinCode", "teacherId", "createdAt", "updatedAt")
SELECT 'second', 'Second', 'SECOND', id, '2026-01-01', '2026-01-01' FROM "User"
WHERE email = 'teacher@e2e.invalid';
INSERT INTO "Enrollment" (id, "studentId", "courseId") VALUES ('en', 'stays', 'second');
INSERT INTO "Progress" (id, "studentId", "activityId", "moduleSlug", status, "updatedAt")
SELECT 'pr', u.id, a.id, 'e2e-quiz-module', 'COMPLETED', '2026-01-01' FROM "Activity" a, "User" u
WHERE a.title = 'E2E Quiz Activity' AND u.email = 'student1@e2e.invalid';
INSERT INTO "Avatar" (id, "studentId") SELECT 'av', id FROM "User" WHERE email = 'student1@e2e.invalid';
-- Two learners of Pathways went on, and one also joined a cohort that is not ours.
INSERT INTO "PathwayXpEvent" (id, "userId", amount, source)
SELECT 'xp', id, 10, 'section' FROM "User" WHERE email = 'pathways-trusted@e2e.invalid';
INSERT INTO "PathwayBadge" (id, "userId", slug)
SELECT 'bd', id, 'reader' FROM "User" WHERE email = 'pathways-trusted@e2e.invalid';
INSERT INTO "PathwayDailyGoal" (id, "userId", date, goals, "updatedAt")
SELECT 'dg', id, '2026-01-01', '[]', '2026-01-01' FROM "User" WHERE email = 'pathways-trusted@e2e.invalid';
INSERT INTO "PathwayGamification" ("userId", "totalXp", "updatedAt")
SELECT id, 10, '2026-01-01' FROM "User" WHERE email = 'pathways-trusted@e2e.invalid';
INSERT INTO "User" (id, name, email, role, "createdAt", "updatedAt") VALUES
  ('coach', 'A Coach', 'coach@example.org', 'teacher', '2026-01-01', '2026-01-01'),
  ('teen', 'A Teen', 'teen@example.org', 'student', '2026-01-01', '2026-01-01');
INSERT INTO "PathwayCohort" (id, name, band, "facilitatorId", "trackIds", "joinCode", "createdAt", "updatedAt")
VALUES ('theirs', 'Theirs', 'launch', 'coach', '{}', 'THEIRS', '2026-01-01', '2026-01-01');
INSERT INTO "PathwayEnrollment" (id, "userId", "cohortId", "enrolledAt")
SELECT 'pe1', id, 'theirs', '2026-01-01' FROM "User" WHERE email = 'pathways-legacy@e2e.invalid';
INSERT INTO "PathwayEnrollment" (id, "userId", "cohortId", "enrolledAt") VALUES ('pe2', 'teen', 'theirs', '2026-01-01');
INSERT INTO "PathwayEnrollment" (id, "userId", "cohortId", "enrolledAt")
SELECT 'pe3', 'teen', id, '2026-01-01' FROM "PathwayCohort" WHERE "joinCode" = 'E2EPW2';
INSERT INTO "PathwayInvite" (id, "cohortId", email, "invitedById", "expiresAt")
SELECT 'iv', c.id, 'someone@example.org', c."facilitatorId", '2026-01-01' FROM "PathwayCohort" c
WHERE c."joinCode" = 'E2EPW1';
-- A neighbour's class, and a pupil who is only called like one of ours: that name is the test's.
INSERT INTO "Course" (id, name, "joinCode", "teacherId", "createdAt", "updatedAt")
VALUES ('theirs', 'Theirs', 'THEIRS', 'coach', '2026-01-01', '2026-01-01');
INSERT INTO "Enrollment" (id, "studentId", "courseId", "enrolledAt") VALUES ('en2', 'stays', 'theirs', '2026-01-01');
INSERT INTO "Enrollment" (id, "studentId", "courseId", "enrolledAt")
SELECT 'en3', id, 'theirs', '2026-01-01' FROM "User" WHERE email = 'student1@e2e.invalid';
INSERT INTO "User" (id, name, role, "createdAt", "updatedAt") VALUES
  ('namesake', 'E2E Student One', 'student', '2026-01-01', '2026-01-01'),
  ('teacher-namesake', 'E2E Student Two', 'teacher', '2026-01-01', '2026-01-01');
