-- Classes of px-owner (full, small, empty) and of px-other, with everything a class can hold.
INSERT INTO "Course" (id, name, "joinCode", "teacherId", "gradeBand", kind, "defaultLanguage", "createdAt", "updatedAt") VALUES
  ('px-full',  'Ciencia & "Más" <3°>', 'PXFULL', 'px-owner', 'g3_5', 'class', 'es', pg_temp.ago(100.5), pg_temp.ago(1)),
  ('px-small', 'Small 小班',            'PXSMAL', 'px-owner', 'k2',   'home',  'en', pg_temp.ago(50.5),  pg_temp.ago(1)),
  ('px-empty', 'Empty',                 'PXEMPT', 'px-owner', 'k2',   'class', 'en', pg_temp.ago(10.5),  pg_temp.ago(1)),
  ('px-theirs', 'Theirs',               'PXTHEI', 'px-other', 'k2',   'class', 'en', pg_temp.ago(20.5),  pg_temp.ago(1));

INSERT INTO "Enrollment" (id, "studentId", "courseId", grade, "enrolledAt")
SELECT format('px-e-full-%s', id), id, 'px-full', CASE WHEN id < 'px-s10' THEN 'A' END,
       pg_temp.ago(60.5 - row_number() OVER (ORDER BY id))
FROM "User" WHERE id LIKE 'px-s%' OR id IN ('student-123', 'px-home');
INSERT INTO "Enrollment" (id, "studentId", "courseId", "enrolledAt") VALUES
  -- A teacher and an admin on a roster: neither is a student its owner may read.
  ('px-e-idle',  'px-idle',  'px-full',  pg_temp.ago(9.5)),
  ('px-e-admin', 'px-admin', 'px-full',  pg_temp.ago(9.25)),
  ('px-e-pin',   'px-pin',   'px-small', pg_temp.ago(3.5)),
  ('px-e-home',  'px-home',  'px-small', pg_temp.ago(2.5)),
  ('px-e-s01',   'px-s01',   'px-theirs', pg_temp.ago(19.5));

-- Modules a student may not open, with nothing in them, retired, and with odd activity content.
INSERT INTO "Module" (id, slug, title, description, level, published) VALUES
  ('px-m-draft', 'px-draft', 'Draft', 'Not published', 'G3-5', false),
  ('px-m-bare',  'px-bare',  'Bare',  'No units',      'G3-5', true),
  ('px-m-dash',  'g35-data-dash-sort-discover', 'Data Dash', 'Retired', 'G3-5', true),
  ('px-m-odd',   'px-odd',   'Odd « ünits »', E'Line one\nline "two"\u2028end', 'K-2', true);
INSERT INTO "Unit" (id, "moduleId", title, "order", "teacherId") VALUES
  ('px-u-draft', 'px-m-draft', 'Draft unit', 1, 'px-owner'),
  ('px-u-dash',  'px-m-dash',  'Dash unit',  1, 'px-owner'),
  ('px-u-odd-2', 'px-m-odd',   'Second',     2, 'px-owner'),
  ('px-u-odd-1', 'px-m-odd',   'First',      1, 'px-owner');
INSERT INTO "Lesson" (id, "unitId", title, "order") VALUES
  ('px-l-draft', 'px-u-draft', 'Draft lesson', 1),
  ('px-l-dash',  'px-u-dash',  'Dash lesson', 1),
  ('px-l-odd-b', 'px-u-odd-1', 'B', 2),
  ('px-l-odd-a', 'px-u-odd-1', 'A', 1);
INSERT INTO "Activity" (id, "lessonId", title, kind, "order", content, "unitId") VALUES
  ('px-a-draft', 'px-l-draft', 'Draft game', 'INTERACT', 1, '{"gameKey":"px"}', NULL),
  ('data-dash-sort-discover', 'px-l-dash', 'Data Dash', 'INTERACT', 1, '{"gameKey":"data_dash"}', NULL),
  ('px-a-none',  'px-l-odd-a', 'No content', 'INTERACT', 3, NULL, 'px-u-odd-1'),
  ('px-a-bad',   'px-l-odd-a', 'Not JSON',   'INTERACT', 1, '{gameKey', NULL),
  ('px-a-list',  'px-l-odd-a', 'A list',     'INTERACT', 2, '[1]', NULL),
  ('px-a-num',   'px-l-odd-b', 'A number',   'INTERACT', 1, '{"gameKey":7}', NULL),
  ('px-a-null',  'px-l-odd-b', 'A null',     'INTERACT', 2, 'null', NULL);
INSERT INTO "Badge" (id, "moduleId", slug, name, criteria, "iconKey", "xpBonus") VALUES
  ('px-b-1', 'px-m-odd', 'px-odd-badge', 'Odd', 'Finish it', 'star', 5),
  ('px-b-2', 'px-m-odd', 'px-odd-badge-2', 'Odder', 'Finish it twice', 'moon', 0);

INSERT INTO "Assignment" (id, title, description, "dueDate", status, "activityId", "courseId", "createdAt", "updatedAt") VALUES
  ('px-as-1', 'Tank it', 'With words', '2026-02-30', 'Open',   'tank-trek', 'px-full', pg_temp.ago(1.5), pg_temp.ago(1)),
  ('px-as-2', 'No activity', NULL,     'mañana',     'Open',   NULL,        'px-full', pg_temp.ago(2.5), pg_temp.ago(1)),
  ('px-as-3', 'Gone activity', NULL,   '2026-01-01', 'Open',   'px-gone',   'px-full', pg_temp.ago(3.5), pg_temp.ago(1)),
  ('px-as-4', 'Closed one', NULL,      '2026-01-01', 'Closed', 'sky-shield','px-full', pg_temp.ago(4.5), pg_temp.ago(1)),
  ('px-as-5', 'Retired by id', NULL,   '2026-01-01', 'Open', 'data-dash-sort-discover', 'px-full', pg_temp.ago(5.5), pg_temp.ago(1)),
  ('px-as-6', 'Nobody did it', NULL,   '2026-01-01', 'Open',   'px-nobody', 'px-full', pg_temp.ago(6.5), pg_temp.ago(1)),
  ('px-as-7', 'In the empty class', NULL, '2026-01-01', 'Open', 'tank-trek', 'px-empty', pg_temp.ago(6.5), pg_temp.ago(1)),
  ('px-as-8', 'In the small class', NULL, '2026-01-01', 'Open', 'tank-trek', 'px-small', pg_temp.ago(6.5), pg_temp.ago(1));

INSERT INTO "PulseResponse" (id, "respondentId", "courseId", kind, score, answers, "createdAt")
SELECT format('px-p-%s', n), format('px-s%s', lpad(n::text, 2, '0')), 'px-full',
       CASE WHEN n <= 7 THEN 'PRE' ELSE 'POST' END, 1 + n % 5, NULL, pg_temp.ago(n)
FROM generate_series(1, 12) n;
INSERT INTO "PulseResponse" (id, "respondentId", "courseId", kind, score, answers, "createdAt") VALUES
  ('px-p-small', 'px-pin', 'px-small', 'PRE', 3, '{"a":1}', pg_temp.ago(1)),
  ('px-p-odd', 'px-pin', 'px-small', 'MID', 5, NULL, pg_temp.ago(1));

-- Assigned modules: other band, locked, archived and draft variants, ties in the order.
UPDATE "ModuleVariant" SET status = 'archived' WHERE id = (
  SELECT v.id FROM "ModuleVariant" v JOIN "ModuleFamily" f ON f.id = v."familyId"
  WHERE f.key = 'sorting' AND v.band = 'g3_5' AND v.status = 'draft' ORDER BY v.id LIMIT 1);
INSERT INTO "ModuleFamily" (id, key, title, "iconEmoji") VALUES ('px-f', 'px_family', 'Parity', '🧪'), ('px-f-0', 'px_none', 'No variants', '🕳');
INSERT INTO "ModuleVariant" (id, "familyId", band, version, title, subtitle, status, "moduleSlug", "contentConfig") VALUES
  ('px-v-1', 'px-f', 'g3_5', '1.0', 'One', 'sub', 'active', 'k2-stem-tank-trek', '{"z":1,"a":{"10":1,"9":2.50}}'),
  ('px-v-2', 'px-f', 'g3_5', '2.0', 'Two', NULL, 'active', NULL, NULL),
  ('px-v-3', 'px-f', 'k2',   '1.0', 'Three', NULL, 'active', 'px-draft', '[]'),
  ('px-v-4', 'px-f', 'g3_5', '3.0', 'Archived', NULL, 'archived', 'px-odd', NULL),
  ('px-v-5', 'px-f', 'g3_5', '4.0', 'Draft', NULL, 'draft', 'px-odd', NULL);
INSERT INTO "ClassModuleAssignment" (id, "courseId", "moduleVariantId", "orderIndex", "isLocked", "dueAt", "assignedAt") VALUES
  ('px-ma-1', 'px-full', 'px-v-1', 1, false, pg_temp.ago(-7), pg_temp.ago(3)),
  ('px-ma-2', 'px-full', 'px-v-2', 1, false, NULL, pg_temp.ago(3)),
  ('px-ma-3', 'px-full', 'px-v-3', 0, false, NULL, pg_temp.ago(3)),
  ('px-ma-4', 'px-full', 'px-v-4', 3, false, NULL, pg_temp.ago(3)),
  ('px-ma-5', 'px-full', 'px-v-5', 0, true, NULL, pg_temp.ago(3)),
  ('px-ma-6', 'px-small', 'px-v-1', 0, true, NULL, pg_temp.ago(3));

-- Invitations by token, in each state. The token is the id.
INSERT INTO "HomeAccessInvite" (id, "studentId", "invitedById", "courseId", "enrollmentId", "adultEmail", "tokenHash", "expiresAt", "usedAt", "revokedAt", "createdAt")
SELECT id, 'px-pin', 'px-owner', course, enrollment, 'adult@parity.example', encode(sha256(id::bytea), 'hex'),
       pg_temp.ago(expires), CASE WHEN used THEN pg_temp.ago(1) END, CASE WHEN revoked THEN pg_temp.ago(1) END, pg_temp.ago(1)
FROM (VALUES
  ('px-i-open',    'px-small', 'px-e-pin', -2,  false, false),
  ('px-i-used',    'px-small', 'px-e-pin', -2,  true,  true),
  ('px-i-revoked', 'px-small', 'px-e-pin', 1,   false, true),
  ('px-i-expired', 'px-small', 'px-e-pin', 0.5, false, false),
  ('px-i-loose',   'px-small', NULL,       -2,  false, false),
  ('px-i-nowhere', NULL,       'px-e-pin', -2,  false, false),
  ('px-i-moved',   'px-theirs', 'px-e-pin', -2, false, false)
) AS i (id, course, enrollment, expires, used, revoked);

INSERT INTO "Creation" (id, "authorId", "courseId", type, title, content, status, encouragements, "createdAt", "updatedAt")
SELECT id, author, course, type, title, content::jsonb, status::"CreationStatus", likes, pg_temp.ago(age), pg_temp.ago(age)
FROM (VALUES
  ('px-c-track', 'px-s01', 'px-full', 'race_track', 'Loop 🏁', '{"v":1,"name":"Loop","grid":{"w":6,"h":4,"x":1},"pieces":[{"x":0,"y":0,"type":"start","rot":0,"note":"no"},{"x":1.5,"y":0,"type":"finish","rot":0},"junk",null],"secret":1}', 'SHARED', 3, 1.5),
  ('px-c-duet', 'px-s02', 'px-full', 'sound_duet', NULL, '{"v":1,"name":"Duo","band":"k2","pulses":4,"layers":{"lead":[{"t":0,"soundId":"clap"}],"partner":"none"},"spots":["tunnel",{"x":1},7,true,null],"coverPose":["x"]}', 'COMPLETE', 0, 2.5),
  ('px-c-coach', 'student-123', 'px-full', 'coach_card', 'Mine', '{"v":1,"band":"k2","event":"e","power":"p","setting":"s","thought":"t"}', 'IN_PROGRESS', 0, 3.5),
  ('px-c-gear', 'px-home', 'px-full', 'gear_pair', NULL, '{"v":1,"band":"g3_5","drive":[1],"goal":null}', 'SHARED', 1, 4.5),
  ('px-c-array', 'px-s03', 'px-full', 'race_track', 'Array', '[1,2]', 'SHARED', 0, 5.5),
  ('px-c-text', 'px-s04', 'px-full', 'sound_duet', 'Text', '"text"', 'SHARED', 0, 6.5),
  ('px-c-mystery', 'px-s05', 'px-full', 'mystery', 'Unknown type', '{"a":1}', 'SHARED', 0, 7.5),
  ('px-c-dash', 'px-s06', 'px-full', 'data_dash_challenge', 'Retired', '{"v":1}', 'SHARED', 0, 8.5),
  ('px-c-hidden', 'px-s07', 'px-full', 'coach_card', 'Not shared', '{"v":1}', 'IN_PROGRESS', 0, 9.5),
  ('11111111-1111-4111-8111-111111111111', 'px-home', 'px-full', 'great_work_machine', 'Gran máquina', '{"v":1,"mode":"open","levelKey":null,"program":{"parts":[{"kind":"arm","id":1,"anchor":{"q":0,"r":0},"facing":0,"reach":1,"grabbers":1},{"kind":"dispenser","id":2,"at":{"q":1,"r":0},"element":"water"},{"kind":"acceptor","id":3,"at":{"q":0,"r":1}}],"tapes":[{"armId":1,"chips":["GRAB","ROTATE_CW","DROP"]}]},"nameSeed":{"adj1":"a1.clever","adj2":"a2.copper","noun":"n.wheel","poolLocale":"en"},"iterations":0,"revision":2,"parentCreationId":null,"lastRun":{"solved":true,"cycles":3,"cost":10,"area":3,"instructions":3,"produced":[{"canonical":"water","count":1,"firstTick":2}],"mirrored":false,"engineVersion":"1","verifiedAt":"2026-05-01T00:00:00.000Z"}}', 'IN_PROGRESS', 0, 1.5),
  ('22222222-2222-4222-8222-222222222222', 'px-home', 'px-full', 'great_work_machine', NULL, '{"v":1,"mode":"target","band":"g3_5","levelKey":"return-loop","targetProduct":{"atoms":[{"element":"water","at":{"q":0,"r":0}}],"bonds":[]},"targetCount":3,"program":{"parts":[{"kind":"arm","id":1,"anchor":{"q":0,"r":0},"facing":0,"reach":1,"grabbers":1}],"tapes":[{"armId":1,"chips":["GRAB","ROTATE_CW","DROP","WAIT"]}]},"nameSeed":{"adj1":"a1.curious","adj2":"a2.moon","noun":"n.wheel","poolLocale":"es"},"iterations":4,"revision":7,"parentCreationId":"11111111-1111-4111-8111-111111111111","lastRun":{"solved":false,"cycles":9,"cost":0,"area":0,"instructions":4,"produced":[],"mirrored":true,"engineVersion":"1","verifiedAt":"2026-05-01T00:00:00Z"}}', 'IN_PROGRESS', 0, 1.5),
  -- Stored by an older engine: the shelf refuses to parse it.
  ('33333333-3333-4333-8333-333333333333', 'px-home', 'px-small', 'great_work_machine', NULL, '{"v":1}', 'IN_PROGRESS', 0, 1.5)
) AS c (id, author, course, type, title, content, status, likes, age);
