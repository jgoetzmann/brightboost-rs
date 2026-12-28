SELECT "id" FROM "User" WHERE "id"='student-123' AND "role"='student' AND "sessionVersion"=0 LIMIT 1;
SELECT "activityId" FROM "Progress" WHERE "studentId"='student-123' AND status='COMPLETED';
SELECT stage::text, archetype::text FROM "Avatar" WHERE "studentId"='student-123';
