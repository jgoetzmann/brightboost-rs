-- The school whose traffic is generated: loaded after the fixtures. `src/school.rs` fills in the
-- numbers in braces and knows who there is by the same rule. Passwords and PINs are those of the fixtures.
CREATE TEMP TABLE tr_class ON COMMIT DROP AS
SELECT c, 'tr-c' || c AS course, 'tr-t' || c AS teacher FROM generate_series(1, {classes}) c;
CREATE TEMP TABLE tr_cohort ON COMMIT DROP AS
SELECT c, 'tr-co' || c AS cohort, 'tr-f' || c AS facilitator FROM generate_series(1, {cohorts}) c;

INSERT INTO "User" (id, name, email, password, role, "loginIcon", "loginPin", "accountMode", "userType",
                    "ageBand", "createdAt", "updatedAt")
SELECT id, name, email, CASE WHEN email IS NOT NULL THEN t.password END, who.role, icon,
       CASE WHEN has_pin THEN '$2b$04$012345678901234567890uT.GzSZFEHO/sJWOo7H5P.ibZOMzTKO2' END,
       CASE WHEN email IS NULL THEN 'CLASS_CODE_ONLY' ELSE 'EMAIL_ONLY' END::"AccountMode",
       kind, band, pg_temp.ago(100 - n / 100.0), pg_temp.ago(100 - n / 100.0)
FROM (SELECT password FROM "User" WHERE id = 'px-owner') t, (
  SELECT teacher AS id, 'Teacher ' || c AS name, teacher || '@parity.example' AS email, 'teacher' AS role,
         NULL AS icon, false AS has_pin, 'k8' AS kind, NULL AS band, c AS n FROM tr_class
  UNION ALL
  SELECT facilitator, 'Facilitator ' || c, facilitator || '@parity.example', 'teacher', NULL, false, 'k8', NULL,
         100 + c FROM tr_cohort
  UNION ALL
  -- Every second pupil has a PIN.
  SELECT format('tr-p%s-%s', c, p), format('Pupil %s-%s', c, p), NULL, 'student', '🐶', p % 2 = 0, 'k8', NULL,
         1000 * c + p FROM tr_class, generate_series(1, {pupils}) p
  UNION ALL
  -- Children whose families are invited to a home login.
  SELECT format('tr-h%s-%s', c, p), format('Child %s-%s', c, p), NULL, 'student', '🐱', false, 'k8', NULL,
         1000 * c + 500 + p FROM tr_class, generate_series(1, {newcomers}) p
  UNION ALL
  SELECT format('tr-l%s-%s', c, p), format('Learner %s-%s', c, p), format('tr-l%s-%s@parity.example', c, p),
         'student', NULL, false, 'pathways', 'launch', 10000 * c + p FROM tr_cohort, generate_series(1, {learners}) p
  UNION ALL
  -- Learners in no cohort yet.
  SELECT format('tr-g%s-%s', c, p), format('Guest %s-%s', c, p), format('tr-g%s-%s@parity.example', c, p),
         'student', NULL, false, 'pathways', 'launch', 10000 * c + 500 + p FROM tr_cohort, generate_series(1, {newcomers}) p
) who (id, name, email, role, icon, has_pin, kind, band, n);

INSERT INTO "Course" (id, name, "joinCode", "teacherId", "gradeBand", "defaultLanguage", "createdAt", "updatedAt")
SELECT course, 'Class ' || c, 'TRCLS' || c, teacher, CASE WHEN c % 2 = 0 THEN 'k2' ELSE 'g3_5' END, 'en',
       pg_temp.ago(80 + c), pg_temp.ago(80 + c) FROM tr_class;
INSERT INTO "Enrollment" (id, "studentId", "courseId", "enrolledAt")
SELECT 'tr-e-' || u.id, u.id, course, u."createdAt" + interval '1 day'
FROM tr_class JOIN "User" u ON u.id LIKE format('tr-p%s-%%', c) OR u.id LIKE format('tr-h%s-%%', c);

-- What is there to look at on the first day.
INSERT INTO "Creation" (id, "authorId", "courseId", type, title, content, status, "createdAt", "updatedAt")
SELECT format('tr-cr%s-%s', c, p), format('tr-p%s-%s', c, p), course, 'sound_duet', 'Duo',
       '{"v":1,"name":"Duo","band":"k2","pulses":4,"layers":{"lead":[{"t":0,"soundId":"step"}],"partner":[]},"spots":["tunnel"],"coverPose":"highFive"}',
       'SHARED',
       pg_temp.ago(20 + c + p / 100.0), pg_temp.ago(20 + c + p / 100.0)
FROM tr_class, generate_series(1, {pupils}) p;
INSERT INTO "BenchmarkAssignment" (id, "courseId", "templateId", kind, status, "createdAt")
SELECT format('tr-ba%s-%s', c, lower(kind)), course, 'px-bt-1', kind::"BenchmarkKind", 'OPEN',
       pg_temp.ago(CASE kind WHEN 'PRE' THEN 9 ELSE 8 END + c / 100.0)
FROM tr_class, unnest(ARRAY['PRE', 'POST']) kind;
INSERT INTO "ClassModuleAssignment" (id, "courseId", "moduleVariantId", "orderIndex", "isLocked", "assignedAt")
SELECT format('tr-ma%s-%s', c, n), course, 'px-v-' || n, n, false, pg_temp.ago(10 + c + n / 100.0)
FROM tr_class, generate_series(1, 2) n;

INSERT INTO "PathwayCohort" (id, name, band, "facilitatorId", "trackIds", "joinCode", "maxEnrollment", status,
                             "createdAt", "updatedAt")
SELECT cohort, 'Cohort ' || c, 'launch', facilitator, '{cyber-launch}', 'TRCOH' || c, 500, 'active',
       pg_temp.ago(60 + c), pg_temp.ago(60 + c) FROM tr_cohort;
INSERT INTO "PathwayEnrollment" (id, "userId", "cohortId", "enrolledAt", status, source, "acceptedAt", "trackBoundaries")
SELECT 'tr-en-' || u.id, u.id, cohort, at, 'active', 'join_code', at,
       jsonb_build_object('cyber-launch', to_char(at, 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'))
FROM tr_cohort JOIN "User" u ON u.id LIKE format('tr-l%s-%%', c),
     LATERAL (SELECT (u."createdAt" + interval '2 days')::timestamp(3) AS at) t;

-- Half of the users in each group would be drawn at random by each server.
UPDATE "Experiment" SET "trafficSplit" = 100 WHERE id = 'px-x-1';
UPDATE "Module" SET published = true WHERE id = 'px-m-play';
