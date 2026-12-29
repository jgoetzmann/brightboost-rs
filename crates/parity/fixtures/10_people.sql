-- People the seed does not have. Ids are readable so that a report is too.
INSERT INTO "User" (id, name, email, password, role, school, subject, bio, grade, "sessionVersion",
                    "loginIcon", "loginPin", "preferredLanguage", "accountMode", "homeAccessEnabled",
                    "managedByParent", "parentEmail", xp, level, streak, "avatarUrl", "userType",
                    "ageBand", "birthYear", "createdAt", "updatedAt")
SELECT id, name, email, password, role, school, subject, coalesce(bio, 'No bio added'), grade,
       coalesce(sv, 0), icon, pin, language, coalesce(mode, 'CLASS_CODE_ONLY')::"AccountMode",
       coalesce(home, false), coalesce(home, false), parent, coalesce(xp, 0),
       coalesce(level, 'Explorer'), coalesce(streak, 0), avatar, coalesce(kind, 'k8'), band, birth,
       pg_temp.ago(days), pg_temp.ago(days)
-- Every password is "Password1", every PIN "1234".
FROM (SELECT '$2b$04$012345678901234567890uUuCIvsnldID2zCy.CKP9EPxLahbTbSW'::text AS password) p,
(VALUES
  ('px-admin', 'Ada Admin', 'admin@parity.example', 'admin', NULL, NULL, NULL, NULL::int, 0, NULL, NULL, NULL, 'EMAIL_ONLY', NULL::bool, NULL, NULL::int, NULL, NULL::int, NULL, NULL, NULL, NULL::int, 400.5),
  ('px-owner', 'Señora Muñoz-Øster', 'owner@parity.example', 'teacher', 'École Ünïcode', 'STEM', 'Hola', NULL, 0, NULL, NULL, 'es', 'EMAIL_ONLY', NULL, NULL, NULL, NULL, NULL, '/robots/owner.png', NULL, NULL, NULL, 300.5),
  ('px-other', 'Mr. Other', 'other@parity.example', 'teacher', '', '', NULL, NULL, 0, NULL, NULL, NULL, 'EMAIL_ONLY', NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, 200.5),
  ('px-idle', 'Mx. Idle', 'idle@parity.example', 'teacher', NULL, NULL, NULL, NULL, 3, NULL, NULL, NULL, 'EMAIL_ONLY', NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, 100.5),
  ('px-pin', 'Pin Ñandú', NULL, 'student', NULL, NULL, NULL, 1, 0, '🦊', 'pin', 'vi', 'CLASS_CODE_ONLY', NULL, NULL, 40, NULL, 2, NULL, NULL, NULL, NULL, 90.5),
  ('px-home', 'Home Kid', 'home@parity.example', 'student', NULL, NULL, NULL, 4, 0, '🐢', 'pin', 'en', 'CLASS_CODE_PLUS_HOME_ACCESS', true, 'parent@parity.example', 140, 'Builder', 5, '/robots/x.png', NULL, NULL, NULL, 80.5),
  ('px-lonely', 'Lonely Student', 'lonely@parity.example', 'student', NULL, NULL, NULL, NULL, 0, NULL, NULL, NULL, 'EMAIL_ONLY', NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, 10.5),
  ('px-facilitator', 'Coach 陈', 'coach@parity.example', 'teacher', 'Site 1', NULL, NULL, NULL, 0, NULL, NULL, NULL, 'EMAIL_ONLY', NULL, NULL, NULL, NULL, NULL, NULL, 'pathways', NULL, NULL, 300.5),
  ('px-learner', 'Lê Thị Học', 'learner@parity.example', 'student', NULL, NULL, NULL, NULL, 0, NULL, NULL, 'vi', 'EMAIL_ONLY', NULL, NULL, 0, NULL, NULL, NULL, 'pathways', 'navigator', 2009, 60.5),
  ('px-learner-new', 'New Learner', 'new@parity.example', 'student', NULL, NULL, NULL, NULL, 0, NULL, NULL, NULL, 'EMAIL_ONLY', NULL, NULL, NULL, NULL, NULL, NULL, 'pathways', 'explorer', 2012, 5.5)
) AS u (id, name, email, role, school, subject, bio, grade, sv, icon, pin_kind, language, mode, home,
        parent, xp, level, streak, avatar, kind, band, birth, days),
LATERAL (SELECT CASE WHEN pin_kind = 'pin' THEN '$2b$04$012345678901234567890uT.GzSZFEHO/sJWOo7H5P.ibZOMzTKO2' END AS pin) q;

-- The names sort differently by code unit, by case-folding and by locale; `localeCompare` decides.
INSERT INTO "User" (id, name, email, role, grade, "loginIcon", "loginPin", xp, streak, "avatarUrl",
                    "accountMode", "createdAt", "updatedAt")
SELECT format('px-s%s', lpad(n::text, 2, '0')), names[1 + (n - 1) % 30] || CASE WHEN n > 30 THEN ' II' ELSE '' END,
       CASE WHEN n % 5 = 0 THEN format('s%s@parity.example', n) END, 'student', n % 6,
       CASE WHEN n % 4 <> 3 THEN icons[1 + n % 5] END,
       CASE WHEN n % 3 = 0 THEN '$2b$04$012345678901234567890uT.GzSZFEHO/sJWOo7H5P.ibZOMzTKO2' END,
       n * 7, n % 9, CASE WHEN n % 2 = 0 THEN '/robots/robot_default.png' END,
       CASE WHEN n % 5 = 0 THEN 'EMAIL_ONLY' ELSE 'CLASS_CODE_ONLY' END::"AccountMode",
       pg_temp.ago(n + 0.5), pg_temp.ago(n + 0.5)
FROM generate_series(1, 45) n,
     (SELECT ARRAY['zoe', 'Zoe', 'Zoë', 'Ángel', 'angel', 'Angel B', 'Ñandú', 'nandu', 'Nandu', 'Øyvind',
                   'Oscar', 'Émile', 'Emile', 'emile', '张伟', '李娜', 'Đặng Thị', 'Dang', '10 Ten', '9 Nine',
                   '_under', '-dash', 'O''Neil', 'ONeil', 'Mary Ann', 'Mary-Ann', 'maryann', 'ß', 'ss', '🦊 Fox'] AS names,
             ARRAY['🐶', '🐱', '⭐', '👩‍🚀', '🇻🇳'] AS icons) v;
