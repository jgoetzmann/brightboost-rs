-- Work in Pathways from before XP, in every shape the backfill tells apart. The ids sort as the rows
-- are stored.
INSERT INTO "User" (id, name, email, role, "userType", "createdAt", "updatedAt")
SELECT id, name, id || '@example.org', 'student', 'pathways', '2026-01-01', '2026-01-01'
FROM (VALUES ('a-modules', 'Modules'), ('b-labs', 'Labs'), ('c-flags', 'Flags'), ('d-paid', 'Paid before'),
             ('e-nothing', 'Nothing yet'), ('f-few', 'Few'), ('g-all', 'All')) AS u(id, name);

INSERT INTO "PathwayMilestone"
  (id, "userId", "trackSlug", "moduleSlug", status, score, "hookCompleted", "readingCompleted",
   "lessonCompleted", "practiceCompleted", "homeworkSubmitted", "quizCompleted", "quizScore",
   "createdAt", "updatedAt")
SELECT id, person, track, module, status, NULL, hook, reading, lesson, practice, homework, quiz, score,
       '2026-01-02', '2026-01-02'
FROM (VALUES
  -- A whole module, one that stopped half way, and the capstone with its homework only.
  ('m01', 'a-modules', 'cyber-launch', 'cyber-foundations', 'completed', true, true, true, true, true, true, 88),
  ('m02', 'a-modules', 'cyber-launch', 'phishing', 'in_progress', true, false, true, false, false, true, 12),
  ('m03', 'a-modules', 'cyber-launch', 'capstone-security-plan', 'in_progress', false, false, false, false, true, false, NULL),
  -- The same module in another track is not paid again; a quiz without a score is a section only.
  ('m04', 'a-modules', 'cyber-explorer', 'cyber-foundations', 'completed', true, true, false, false, false, true, NULL),
  -- A score without a finished quiz is worth nothing.
  ('m05', 'a-modules', 'cyber-launch', 'passwords', 'not_started', false, false, false, false, false, false, 70),
  ('m06', 'd-paid', 'cyber-launch', 'cyber-foundations', 'completed', true, true, true, false, true, true, 100),
  ('m07', 'g-all', 'cyber-launch', 'cyber-foundations', 'completed', true, true, true, true, true, true, 13)
) AS m(id, person, track, module, status, hook, reading, lesson, practice, homework, quiz, score);

INSERT INTO "PathwayLabAttempt" (id, "userId", "labSlug", score, "hintsUsed", "completedAt", "createdAt")
VALUES
  ('l1', 'b-labs', 'phishing-showdown', 40, 2, '2026-01-05', '2026-01-05'),
  ('l2', 'b-labs', 'phishing-showdown', 90, 1, '2026-01-06', '2026-01-06'),
  -- Stored late, done first: its score is the one the XP remember.
  ('l3', 'b-labs', 'password-strength', 10, 0, '2026-01-08', '2026-01-08'),
  ('l4', 'b-labs', 'password-strength', 0, 0, '2026-01-07', '2026-01-07'),
  ('l5', 'f-few', 'phishing-showdown', 89, 1, '2026-01-07', '2026-01-07'),
  ('l6', 'f-few', 'firewall', 0, 0, '2026-01-07', '2026-01-07'),
  ('l7', 'g-all', 'password-strength', 95, 0, '2026-01-07', '2026-01-07');

INSERT INTO "PathwayCtfSolve" (id, "userId", "challengeSlug", category, difficulty, "solvedAt")
SELECT 's-' || person || n, person, category || '-' || n, category,
       (ARRAY['easy', 'medium', 'hard', 'expert', 'unheard-of'])[1 + n % 5],
       '2026-02-01'::timestamp + make_interval(mins => n)
FROM (SELECT 'c-flags' AS person, n, (ARRAY['web', 'web', 'forensics', 'cryptography'])[1 + n % 4] AS category
      FROM generate_series(1, 15) n
      UNION ALL SELECT 'g-all', n, (ARRAY['web', 'networks', 'forensics', 'cryptography'])[1 + n % 4]
      FROM generate_series(1, 5) n
      UNION ALL SELECT 'f-few', 1, 'web'
      UNION ALL SELECT 'd-paid', n, 'odd' FROM generate_series(1, 6) n) AS s;

-- Paid for some of it: by the server, with other amounts and texts, which stay.
INSERT INTO "PathwayXpEvent" (id, "userId", amount, source, "sourceRefId", metadata, "createdAt") VALUES
  ('x1', 'd-paid', 11, 'section', 'cyber-foundations:hookCompleted', '{"by": "server"}', '2026-01-03'),
  ('x2', 'd-paid', 99, 'quiz', 'cyber-foundations', NULL, '2026-01-03'),
  ('x3', 'd-paid', 7, 'daily_goal', NULL, NULL, '2026-01-03'),
  ('x4', 'd-paid', 50, 'badge_earned', 'first_flag', NULL, '2026-01-03'),
  ('x5', 'e-nothing', 25, 'daily_goal', '2026-01-03', NULL, '2026-01-03');
-- One badge has its XP and no row, the other its row and no XP.
INSERT INTO "PathwayBadge" (id, "userId", slug, "earnedAt") VALUES ('b1', 'd-paid', 'reader', '2026-01-03');
INSERT INTO "PathwayGamification"
  ("userId", "totalXp", "currentLevel", "currentStreak", "longestStreak", "streakFreezesAvailable", "updatedAt")
VALUES ('d-paid', 5000, 40, 3, 9, 0, '2026-01-03'), ('e-nothing', 1, 7, 0, 0, 1, '2026-01-03');
