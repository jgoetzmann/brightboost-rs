-- Cohorts of px-facilitator. What a facilitator may see depends on when a learner consented to
-- which track, so each learner here is one case of that rule.
INSERT INTO "PathwayCohort" (id, name, band, "sitePartner", "facilitatorId", "startDate", "endDate", "trackIds", "joinCode", description, "maxEnrollment", status, notes, "createdAt", "updatedAt") VALUES
  ('px-co-main',  'Main «Spring» 2026!', 'launch', 'YMCA', 'px-facilitator', pg_temp.ago(60), pg_temp.ago(-60), '{cyber-launch,42,7}', 'PXMAIN', 'About', 25, 'active', '[{"text":"n","at":"x"}]', pg_temp.ago(60.5), pg_temp.ago(1)),
  ('px-co-ended', 'Ended', 'explorer', NULL, 'px-facilitator', NULL, NULL, '{cyber-launch}', 'PXENDE', NULL, NULL, 'ended', NULL, pg_temp.ago(200.5), pg_temp.ago(1)),
  ('px-co-empty', 'Nobody', 'mixed', NULL, 'px-facilitator', NULL, NULL, '{}', 'PXNONE', NULL, 1, 'draft', NULL, pg_temp.ago(5.5), pg_temp.ago(1)),
  ('px-co-other', 'Of another', 'launch', 'Site', 'px-other', NULL, NULL, '{cyber-launch,ai-launch}', 'PXOTHR', NULL, 25, 'active', NULL, pg_temp.ago(9.5), pg_temp.ago(1));

INSERT INTO "User" (id, name, email, role, "userType", "ageBand", "createdAt", "updatedAt")
SELECT id, name, email, 'student', 'pathways', band, pg_temp.ago(90.5), pg_temp.ago(90.5)
FROM (VALUES
  ('px-l01', '=SUM(A1), "Quote"', 'l01@parity.example', 'launch'),
  ('px-l02', '＋full width', 'L02@Parity.example', 'explorer'),
  ('px-l03', E'\u200b-hidden', NULL, NULL),
  ('px-l04', E'Two\nLines', 'l04@parity.example', 'launch'),
  ('px-l05', '', 'l05@parity.example', 'launch'),
  ('px-l06', 'Never consented', 'l06@parity.example', 'launch'),
  ('px-l07', 'Legacy', 'l07@parity.example', 'launch'),
  ('px-l08', 'Revoked', 'l08@parity.example', 'launch'),
  ('px-l09', 'Odd boundaries', 'l09@parity.example', 'launch'),
  ('px-l10', 'List boundaries', 'l10@parity.example', 'launch'),
  ('px-l11', 'Quiet', 'l11@parity.example', 'launch'),
  ('px-l12', 'Tie', 'l12@parity.example', 'launch')) AS l (id, name, email, band);

INSERT INTO "PathwayEnrollment" (id, "userId", "cohortId", "enrolledAt", status, source, "acceptedAt", "revokedAt", "invitedById", "trackBoundaries")
SELECT format('px-en-%s-%s', learner, cohort), learner, cohort, pg_temp.ago(enrolled), status, source,
       pg_temp.ago(accepted), CASE WHEN status = 'revoked' THEN pg_temp.ago(1) END, NULL, boundaries
FROM (VALUES
  ('px-l01', 'px-co-main', 40.5, 'active', 'join_code', 40.5, jsonb_build_object('cyber-launch', to_char(pg_temp.ago(40.5), 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'), '42', to_char(pg_temp.ago(40.5), 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'))),
  ('px-l01', 'px-co-ended', 150.5, 'completed', 'self_register', 20.5, jsonb_build_object('cyber-launch', '2020-01-01T00:00:00.000Z')),
  ('px-l02', 'px-co-main', 30.5, 'active', 'facilitator_invite', 30.5, jsonb_build_object('cyber-launch', to_char(pg_temp.ago(10.5), 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'), '7', to_char(pg_temp.ago(5.5), 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'))),
  ('px-l03', 'px-co-main', 3.5, 'completed', 'join_code', 3.5, jsonb_build_object('cyber-launch', to_char(pg_temp.ago(3.5), 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'))),
  ('px-l04', 'px-co-main', 25.5, 'active', 'join_code', 25.5, jsonb_build_object('cyber-launch', 'not a date')),
  ('px-l05', 'px-co-main', 25.5, 'active', 'join_code', 25.5, jsonb_build_object('cyber-launch', to_char(pg_temp.ago(25.5), 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'))),
  ('px-l06', 'px-co-main', 25.5, 'active', 'join_code', 25.5, NULL),
  ('px-l07', 'px-co-main', 25.5, 'active', 'legacy', NULL, NULL),
  ('px-l08', 'px-co-main', 25.5, 'revoked', 'join_code', 25.5, jsonb_build_object('cyber-launch', '2020-01-01T00:00:00.000Z')),
  ('px-l09', 'px-co-main', 25.5, 'active', 'join_code', 25.5, jsonb_build_object('cyber-launch', 5, 'ai-launch', '2020-01-01T00:00:00.000Z')),
  ('px-l10', 'px-co-main', 25.5, 'active', 'join_code', 25.5, '["cyber-launch"]'::jsonb),
  ('px-l11', 'px-co-main', 25.5, 'active', 'join_code', 25.5, jsonb_build_object('7', '2020-01-01T00:00:00.000Z')),
  ('px-l12', 'px-co-main', 2.5, 'active', 'join_code', 2.5, jsonb_build_object('cyber-launch', '2020-01-01T00:00:00.000Z')),
  ('px-l12', 'px-co-other', 2.5, 'active', 'join_code', 2.5, jsonb_build_object('cyber-launch', '2020-01-01T00:00:00.000Z')),
  -- The learner the corpus signs in as: trusted here, legacy, revoked, and new tracks to accept.
  ('px-learner', 'px-co-main', 45.5, 'active', 'join_code', 45.5, jsonb_build_object('cyber-launch', to_char(pg_temp.ago(45.5), 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'), '42', to_char(pg_temp.ago(45.5), 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'), '7', 'zz', 'gone', '2020-01-01T00:00:00.000Z')),
  ('px-learner', 'px-co-ended', 100.5, 'active', 'legacy', NULL, NULL),
  ('px-learner', 'px-co-other', 9.5, 'revoked', 'join_code', 9.5, NULL),
  -- Neither trusted nor revoked.
  ('px-pin', 'px-co-ended', 8.5, 'paused', 'join_code', 8.5, NULL),
  ('px-pin', 'px-co-other', 8.5, 'active', 'join_code', 8.5, jsonb_build_object('cyber-launch', '2020-01-01T00:00:00.000Z', 'ai-launch', 3))
) AS e (learner, cohort, enrolled, status, source, accepted, boundaries);

INSERT INTO "PathwayInvite" (id, "cohortId", email, "invitedById", status, "expiresAt", "acceptedById", "acceptedAt", "declinedAt", "revokedAt", "createdAt") VALUES
  ('px-in-1', 'px-co-main', 'waiting@parity.example', 'px-facilitator', 'pending', pg_temp.ago(-10), NULL, NULL, NULL, NULL, pg_temp.ago(4)),
  ('px-in-2', 'px-co-main', 'late@parity.example', 'px-facilitator', 'pending', pg_temp.ago(1), NULL, NULL, NULL, NULL, pg_temp.ago(15)),
  ('px-in-3', 'px-co-main', 'no@parity.example', 'px-facilitator', 'declined', pg_temp.ago(-1), NULL, NULL, pg_temp.ago(1), NULL, pg_temp.ago(3)),
  ('px-in-4', 'px-co-main', 'l02@parity.example', 'px-facilitator', 'accepted', pg_temp.ago(-1), 'px-l02', pg_temp.ago(2), NULL, NULL, pg_temp.ago(2)),
  ('px-in-5', 'px-co-other', 'learner@parity.example', 'px-other', 'pending', pg_temp.ago(-5), NULL, NULL, NULL, NULL, pg_temp.ago(2)),
  ('px-in-6', 'px-co-empty', 'learner@parity.example', 'px-facilitator', 'pending', pg_temp.ago(-6), NULL, NULL, NULL, NULL, pg_temp.ago(1)),
  ('px-in-7', 'px-co-ended', 'learner@parity.example', 'px-facilitator', 'pending', pg_temp.ago(1), NULL, NULL, NULL, NULL, pg_temp.ago(20)),
  ('px-in-10', 'px-co-empty', 'alone@parity.example', 'px-facilitator', 'pending', pg_temp.ago(-5), NULL, NULL, NULL, NULL, pg_temp.ago(2)),
  -- Addressed to a parent who manages a child's login: not the child's to see.
  ('px-in-8', 'px-co-empty', 'parent@parity.example', 'px-facilitator', 'pending', pg_temp.ago(-5), NULL, NULL, NULL, NULL, pg_temp.ago(2)),
  ('px-in-9', 'px-co-empty', 'home@parity.example', 'px-facilitator', 'pending', pg_temp.ago(-5), NULL, NULL, NULL, NULL, pg_temp.ago(2));
INSERT INTO "User" (id, name, email, password, role, "accountMode", "homeAccessEnabled", "managedByParent", "parentEmail", "createdAt", "updatedAt") VALUES
  ('px-managed', 'Managed Kid', 'parent@parity.example', NULL, 'student', 'CLASS_CODE_PLUS_HOME_ACCESS', true, true, 'Parent@parity.example', pg_temp.ago(9.5), pg_temp.ago(9.5)),
  ('px-managed-alone', 'Managed Alone', 'alone@parity.example', NULL, 'student', 'CLASS_CODE_PLUS_HOME_ACCESS', true, true, NULL, pg_temp.ago(9.5), pg_temp.ago(9.5));

INSERT INTO "PathwayMilestone" (id, "userId", "trackSlug", "moduleSlug", status, score, "completedAt", artifacts, "createdAt", "updatedAt",
  "hookCompleted", "readingCompleted", "lessonCompleted", "practiceCompleted", "homeworkSubmitted", "homeworkResponse", "quizCompleted", "quizScore", "timeSpentMinutes")
SELECT format('px-ms-%s-%s-%s', learner, track, module), learner, track, module, status, score, pg_temp.ago(done), artifacts::jsonb,
       pg_temp.ago(made), pg_temp.ago(touched), all_done, all_done, all_done, all_done, all_done,
       CASE WHEN all_done THEN 'My answer' END, all_done, CASE WHEN all_done THEN 4 END, 12
FROM (VALUES
  ('px-l01', 'cyber-launch', 'cyber-foundations', 'completed', 80, 20.5, '{"b":1,"a":[1.0]}', 39.5, 20.5, true),
  ('px-l01', 'cyber-launch', 'capstone-security-plan', 'in_progress', NULL, NULL, NULL, 6.5, 0.5, false),
  ('px-l01', '42', '101', 'completed', 71, 3.5, NULL, 5.5, 3.5, true),
  ('px-l01', '42', '9', 'completed', NULL, 2.5, NULL, 5.5, 2.5, false),
  ('px-l01', 'ai-launch', 'not-consented', 'completed', 100, 2.5, NULL, 5.5, 2.5, true),
  -- Older than the boundary, touched after it: history is withheld except what the log proves.
  ('px-l02', 'cyber-launch', 'cyber-foundations', 'completed', 90, 9.5, '{"x":1}', 29.5, 9.5, true),
  ('px-l02', 'cyber-launch', 'digital-safety-sim', 'completed', 91, 15.5, '{"x":1}', 29.5, 8.5, true),
  ('px-l02', 'cyber-launch', 'network-basics', 'not_started', NULL, NULL, NULL, 29.5, 8.5, false),
  ('px-l02', 'cyber-launch', 'too-old', 'completed', 91, 15.5, NULL, 29.5, 12.5, true),
  ('px-l02', '7', 'cisco-netacad-link', 'completed', 60, 4.5, NULL, 4.75, 4.5, true),
  ('px-l03', 'cyber-launch', 'capstone-security-plan', 'completed', 77, 1.5, NULL, 2.5, 1.5, true),
  ('px-l04', 'cyber-launch', 'cyber-foundations', 'completed', 66, 24.5, NULL, 24.5, 24.5, true),
  ('px-l05', 'cyber-launch', 'cyber-foundations', 'in_progress', NULL, NULL, NULL, 24.5, 24.5, false),
  ('px-l12', 'cyber-launch', 'cyber-foundations', 'completed', 100, 1.5, NULL, 2.25, 1.5, true),
  ('px-learner', 'cyber-launch', 'cyber-foundations', 'completed', 88, 40.5, '{"b":1,"a":[1.0,1e3,"é"]}', 44.5, 40.5, true),
  ('px-learner', 'cyber-launch', 'digital-safety-sim', 'in_progress', NULL, NULL, NULL, 43.5, 1.5, false),
  ('px-learner', '42', 'm3', 'in_progress', NULL, NULL, NULL, 42.5, 1.5, false),
  ('px-learner', '42', 'm4', 'not_started', NULL, NULL, NULL, 41.5, 35.5, false),
  ('px-learner', '42', 'm5', 'completed', 0, 34.5, NULL, 40.5, 34.5, true),
  ('px-learner', '42', 'm6', 'completed', NULL, 33.5, NULL, 39.5, 33.5, true)
) AS m (learner, track, module, status, score, done, artifacts, made, touched, all_done);

INSERT INTO "PathwayXpEvent" (id, "userId", amount, source, "sourceRefId", metadata, "createdAt") VALUES
  -- What proves px-l02's sections, and events that must not.
  ('px-ev-01', 'px-l02', 10, 'section', 'cyber-foundations', '{"section":"hook","trackSlug":"cyber-launch"}', pg_temp.ago(9.5)),
  ('px-ev-02', 'px-l02', 10, 'section', 'cyber-foundations', '{"section":"homework","trackSlug":"cyber-launch"}', pg_temp.ago(9.5)),
  ('px-ev-03', 'px-l02', 25, 'quiz', 'cyber-foundations', '{"trackSlug":"cyber-launch"}', pg_temp.ago(9.5)),
  ('px-ev-04', 'px-l02', 30, 'homework', 'digital-safety-sim', '{"trackSlug":"cyber-launch"}', pg_temp.ago(8.5)),
  ('px-ev-05', 'px-l02', 10, 'section', 'digital-safety-sim', '{"section":7,"trackSlug":"cyber-launch"}', pg_temp.ago(8.5)),
  ('px-ev-06', 'px-l02', 10, 'section', 'digital-safety-sim', '{"section":"reading","trackSlug":"other"}', pg_temp.ago(8.5)),
  ('px-ev-07', 'px-l02', 10, 'section', 'digital-safety-sim', NULL, pg_temp.ago(8.5)),
  ('px-ev-08', 'px-l02', 10, 'section', 'cyber-foundations', '{"section":"lesson","trackSlug":"cyber-launch"}', pg_temp.ago(20.5)),
  ('px-ev-09', 'px-l01', 500, 'section', 'cyber-foundations', '{"section":"hook","trackSlug":"cyber-launch"}', pg_temp.ago(20.5)),
  ('px-ev-10', 'px-l01', 40, 'lab', NULL, NULL, pg_temp.ago(2.5)),
  ('px-ev-11', 'px-l12', 40, 'lab', NULL, NULL, pg_temp.ago(1.5)),
  ('px-ev-12', 'px-l03', 0, 'lab', NULL, NULL, pg_temp.ago(1.5)),
  ('px-ev-13', 'px-l04', -5, 'fix', NULL, NULL, pg_temp.ago(1.5));
INSERT INTO "PathwayXpEvent" (id, "userId", amount, source, "sourceRefId", metadata, "createdAt")
SELECT format('px-evl-%s', n), 'px-learner', n, 'section', CASE WHEN n % 3 = 0 THEN 'cyber-foundations' END,
       CASE WHEN n % 2 = 0 THEN jsonb_build_object('trackSlug', 'cyber-launch', 'n', n) END, pg_temp.ago(n + 0.5)
FROM generate_series(1, 25) n;
INSERT INTO "PathwayGamification" ("userId", "totalXp", "currentLevel", "currentStreak", "longestStreak", "lastActiveDate", "updatedAt") VALUES
  ('px-l01', 540, 4, 2, 9, pg_temp.ago(1), pg_temp.ago(1)), ('px-l02', 115, 2, 5, 5, NULL, pg_temp.ago(1)),
  ('px-l03', 0, 1, 10, 10, NULL, pg_temp.ago(1)), ('px-l04', 0, 1, 20, 20, NULL, pg_temp.ago(1)),
  ('px-l05', 0, 1, 0, 0, NULL, pg_temp.ago(1)), ('px-learner', 325, 3, 1, 4, pg_temp.ago(1), pg_temp.ago(1));
INSERT INTO "PathwayBadge" (id, "userId", slug, "earnedAt", metadata) VALUES
  ('px-bd-1', 'px-l01', 'reader', pg_temp.ago(20.5), NULL), ('px-bd-2', 'px-l02', 'reader', pg_temp.ago(9.5), NULL),
  ('px-bd-3', 'px-l01', 'px-unknown', pg_temp.ago(19.5), NULL), ('px-bd-4', 'px-l02', 'px-unknown', pg_temp.ago(60.5), NULL),
  ('px-bd-5', 'px-learner', 'cyber_curious', pg_temp.ago(9.5), '{"a":1}'), ('px-bd-6', 'px-learner', 'px-unknown', pg_temp.ago(8.5), NULL),
  ('px-bd-7', 'px-learner', 'first_flag', pg_temp.ago(7.5), NULL);
INSERT INTO "PathwayDailyGoal" (id, "userId", date, goals, "allComplete", "bonusAwarded", "createdAt", "updatedAt") VALUES
  ('px-dg-1', 'px-l01', pg_temp.ago(0)::date, '[]', true, true, pg_temp.ago(0), pg_temp.ago(0)),
  ('px-dg-2', 'px-l02', pg_temp.ago(0)::date, '[]', false, false, pg_temp.ago(0), pg_temp.ago(0)),
  ('px-dg-3', 'px-l03', pg_temp.ago(1)::date, '[]', true, true, pg_temp.ago(1), pg_temp.ago(1));
INSERT INTO "PathwayOnboarding" ("userId", "startedAt", "completedAt", "avatarChosen", "skillsTourViewed") VALUES
  ('px-l01', pg_temp.ago(40), pg_temp.ago(39), true, true), ('px-l02', pg_temp.ago(30), NULL, true, false),
  ('px-l03', pg_temp.ago(3), NULL, false, true), ('px-l04', pg_temp.ago(20), NULL, false, false);
INSERT INTO "PathwayLabAttempt" (id, "userId", "labSlug", mode, score, "hintsUsed", output, "completedAt", "createdAt")
SELECT format('px-lab-%s', n), 'px-learner', 'phishing-showdown', CASE WHEN n % 2 = 0 THEN 'hard' END, n * 10, n % 3,
       CASE WHEN n % 5 = 0 THEN '{"z":[1,2.5,1e-7],"a":null}'::jsonb END, pg_temp.ago(n), pg_temp.ago(n)
FROM generate_series(1, 55) n;
INSERT INTO "PathwayCtfSolve" (id, "userId", "challengeSlug", category, difficulty, "solvedAt", "hintsUsed", "totalAttempts") VALUES
  ('px-cs-1', 'px-l01', 'caesars-secret', 'cryptography', 'easy', pg_temp.ago(5.5), 1, 2), ('px-cs-2', 'px-l01', 'robots-reveals', 'web', 'easy', pg_temp.ago(4.5), 0, 1),
  ('px-cs-3', 'px-l01', 'hex-hunt', 'misc', 'easy', pg_temp.ago(60.5), 3, 1), ('px-cs-4', 'px-l02', 'hex-hunt', 'misc', 'easy', pg_temp.ago(4.5), 1, 1),
  ('px-cs-5', 'px-learner', 'caesars-secret', 'cryptography', 'easy', pg_temp.ago(5.5), 2, 2), ('px-cs-6', 'px-learner', '404', 'web', 'easy', pg_temp.ago(4.5), 0, 1);
INSERT INTO "PathwayCtfAttempt" (id, "userId", "challengeSlug", "submittedFlag", "isCorrect", "hintsUsed", "timeSpentSec", "submittedAt") VALUES
  ('px-ca-1', 'px-l01', 'caesars-secret', 'x', false, 0, 1, pg_temp.ago(6.5)), ('px-ca-2', 'px-l01', 'caesars-secret', 'x', true, 1, 1, pg_temp.ago(5.5)),
  ('px-ca-3', 'px-l02', 'hex-hunt', 'x', true, 1, 1, pg_temp.ago(4.5)), ('px-ca-4', 'px-l02', 'hex-hunt', 'x', true, 1, 1, pg_temp.ago(3.5)),
  ('px-ca-5', 'px-l02', 'hex-hunt', 'x', true, 1, 1, pg_temp.ago(50.5)), ('px-ca-6', 'px-learner', 'caesars-secret', 'x', false, 2, 1, pg_temp.ago(6.5)),
  ('px-ca-7', 'px-learner', 'caesars-secret', 'x', true, 1, 1, pg_temp.ago(5.5)), ('px-ca-8', 'px-learner', 'untouched', 'x', false, 0, 1, pg_temp.ago(5.5)),
  ('px-ca-9', 'px-learner', '404', 'x', true, 3, 1, pg_temp.ago(4.5));
INSERT INTO "PathwayGlossaryView" (id, "userId", "termSlug", "viewedAt") VALUES
  ('px-gv-1', 'px-learner', 'phishing', pg_temp.ago(2)), ('px-gv-2', 'px-learner', 'cifrado-á', pg_temp.ago(1));

-- One learner at each step of the level curve (the last two at 99 and 100). They also joined
-- px-co-main, later, so the earlier of two boundaries counts; one event is older than both.
INSERT INTO "PathwayCohort" (id, name, band, "facilitatorId", "trackIds", "joinCode", status, "createdAt", "updatedAt") VALUES
  ('px-co-levels', 'Levels', 'launch', 'px-facilitator', '{cyber-launch}', 'PXLEVL', 'active', pg_temp.ago(50.5), pg_temp.ago(1));
INSERT INTO "User" (id, name, email, role, "userType", "createdAt", "updatedAt")
SELECT format('px-v%s', n), format('Level %s', n), format('v%s@parity.example', n), 'student', 'pathways', pg_temp.ago(90.5), pg_temp.ago(90.5)
FROM generate_series(1, 6) n;
INSERT INTO "PathwayEnrollment" (id, "userId", "cohortId", "enrolledAt", status, source, "acceptedAt", "trackBoundaries")
SELECT format('px-en-v%s-%s', n, cohort), format('px-v%s', n), cohort, pg_temp.ago(since), 'active', 'join_code', pg_temp.ago(since),
       jsonb_build_object('cyber-launch', to_char(pg_temp.ago(since), 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'))
FROM generate_series(1, 6) n, (VALUES ('px-co-main', 10.5), ('px-co-levels', 30.5)) AS c (cohort, since);
INSERT INTO "PathwayXpEvent" (id, "userId", amount, source, "createdAt")
SELECT format('px-ev-v%s', n), format('px-v%s', n), (ARRAY[499, 1500, 6000, 16000, 38199, 38200])[n], 'lab', pg_temp.ago(n * 2 + 0.5)
FROM generate_series(1, 6) n;
INSERT INTO "PathwayXpEvent" (id, "userId", amount, source, "createdAt") VALUES ('px-ev-v0', 'px-v1', 7, 'lab', pg_temp.ago(40.5));
INSERT INTO "PathwayBadge" (id, "userId", slug, "earnedAt")
SELECT format('px-bd-v%s', n), format('px-v%s', n), 'px-unknown', pg_temp.ago(n) FROM generate_series(1, 2) n;
INSERT INTO "PathwayMilestone" (id, "userId", "trackSlug", "moduleSlug", status, score, "completedAt", "createdAt", "updatedAt") VALUES
  ('px-ms-v1', 'px-v1', 'cyber-launch', 'cyber-foundations', 'completed', 80, pg_temp.ago(5.5), pg_temp.ago(20.5), pg_temp.ago(5.5));
