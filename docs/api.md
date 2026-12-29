# API

Every endpoint of the server. A test writes this page from `port/routes.toml` and fails when it is out of date
(`crates/scans/tests/api_page.rs`), and another compares that file with the server's own table: do not edit it here.

**Who may call it** is what the server checks before the handler runs. A handler may refuse more: whether a
learner is in a class of this teacher, say. The cases of `crates/parity/corpus` hold what each answers.

| Word     | Who                                                  |
| -------- | ---------------------------------------------------- |
| anyone   | No token needed                                      |
| optional | No token needed; one that is sent must be good       |
| session  | Anyone signed in                                     |
| teacher  | A teacher or an admin                                |
| student  | A student or an admin                                |
| admin    | An admin                                             |
| staff    | An admin, looked up in the database for this request |

**Statements** is the most SQL statements one request may run, the session check included. `cargo bright parity`
fails above it. An empty cell: every case so far is refused before it needs any.

## Limits

`apiLimiter` holds for every path under `/api`. Each other limit has its own count.

| Limit                          | Requests | In     | Counted for           | Counts        |
| ------------------------------ | -------- | ------ | --------------------- | ------------- |
| `authLimiter`                  | 20       | 15 min | address               | every request |
| `pathwaysRegisterIpLimiter`    | 60       | 15 min | address               | every request |
| `pathwaysRegisterCodeLimiter`  | 90       | 15 min | account, code or user | every request |
| `pathwaysLoginIpLimiter`       | 60       | 15 min | address               | refusals      |
| `pathwaysLoginAccountLimiter`  | 8        | 15 min | account, code or user | refusals      |
| `homeAccessProofLimiter`       | 20       | 15 min | address               | refusals      |
| `classDiscoveryLimiter`        | 60       | 15 min | address               | refusals      |
| `classLoginIpLimiter`          | 60       | 15 min | address               | refusals      |
| `classLoginAccountLimiter`     | 8        | 15 min | account, code or user | refusals      |
| `sensitiveOpsLimiter`          | 50       | 15 min | address               | every request |
| `consentPreviewLimiter`        | 30       | 15 min | account, code or user | every request |
| `creationCreateLimiter`        | 10       | 15 min | account, code or user | every request |
| `creationUpdateLimiter`        | 120      | 15 min | account, code or user | every request |
| `creationEncouragementLimiter` | 60       | 15 min | account, code or user | every request |
| `gameActionLimiter`            | 200      | 15 min | address               | every request |
| `contextLimiter`               | 60       | 1 min  | address               | every request |
| `apiLimiter`                   | 1000     | 15 min | address               | every request |

## `crates/server/src/routes/admin_metrics.rs`

| Endpoint                 | Who may call it | Limits | Statements |
| ------------------------ | --------------- | ------ | ---------- |
| `GET /api/admin/metrics` | admin           |        | 11         |

## `crates/server/src/routes/assignments.rs`

| Endpoint                                          | Who may call it | Limits | Statements |
| ------------------------------------------------- | --------------- | ------ | ---------- |
| `POST /api/teacher/courses/:courseId/assignments` | teacher         |        | 4          |
| `GET /api/teacher/courses/:courseId/assignments`  | teacher         |        | 9          |
| `GET /api/student/assignments`                    | student         |        | 9          |

## `crates/server/src/routes/auth.rs`

| Endpoint                                  | Who may call it | Limits                                                     | Statements |
| ----------------------------------------- | --------------- | ---------------------------------------------------------- | ---------- |
| `POST /api/signup/student`                | anyone          | `authLimiter`                                              |            |
| `POST /api/signup/teacher`                | anyone          | `authLimiter`                                              | 3          |
| `POST /api/login`                         | anyone          | `authLimiter`                                              | 2          |
| `POST /api/auth/lookup-code`              | anyone          |                                                            | 2          |
| `POST /api/auth/register-pathways`        | anyone          | `pathwaysRegisterIpLimiter`, `pathwaysRegisterCodeLimiter` | 5          |
| `POST /api/auth/pathways-code-login`      | anyone          | `pathwaysLoginIpLimiter`, `pathwaysLoginAccountLimiter`    | 3          |
| `GET /api/auth/cohort-roster/:code`       | anyone          |                                                            | 3          |
| `POST /api/auth/home-access/invite`       | anyone          | `homeAccessProofLimiter`                                   | 3          |
| `GET /api/auth/home-access/invite/:token` | anyone          | `homeAccessProofLimiter`                                   | 3          |
| `POST /api/auth/home-access/accept`       | anyone          | `homeAccessProofLimiter`                                   | 11         |
| `POST /api/forgot-password`               | anyone          | `authLimiter`                                              | 3          |
| `POST /api/reset-password`                | anyone          | `authLimiter`                                              | 7          |

## `crates/server/src/routes/avatar.rs`

| Endpoint                            | Who may call it | Limits                | Statements |
| ----------------------------------- | --------------- | --------------------- | ---------- |
| `GET /api/avatar/specialty-status`  | session         |                       | 3          |
| `GET /api/user/xp`                  | session         |                       | 5          |
| `GET /api/avatar/me`                | session         |                       | 11         |
| `POST /api/avatar/select-archetype` | session         | `sensitiveOpsLimiter` | 12         |

## `crates/server/src/routes/benchmarks.rs`

| Endpoint                                               | Who may call it | Limits | Statements |
| ------------------------------------------------------ | --------------- | ------ | ---------- |
| `GET /api/teacher/benchmark-templates`                 | teacher         |        | 2          |
| `POST /api/teacher/courses/:courseId/benchmarks`       | teacher         |        | 4          |
| `GET /api/teacher/courses/:courseId/benchmarks`        | teacher         |        | 6          |
| `PATCH /api/teacher/courses/:courseId/benchmarks/:id`  | teacher         |        | 5          |
| `GET /api/teacher/courses/:courseId/benchmarks/growth` | teacher         |        | 9          |
| `GET /api/student/courses/:courseId/benchmarks`        | student         |        | 7          |
| `GET /api/student/benchmarks/:assignmentId`            | student         |        | 8          |
| `POST /api/student/benchmarks/:assignmentId/submit`    | student         |        | 8          |

## `crates/server/src/routes/class_login.rs`

| Endpoint                         | Who may call it | Limits                                            | Statements |
| -------------------------------- | --------------- | ------------------------------------------------- | ---------- |
| `GET /api/classes/by-code/:code` | anyone          | `classDiscoveryLimiter`                           | 4          |
| `POST /api/auth/class-login`     | anyone          | `classLoginIpLimiter`, `classLoginAccountLimiter` | 3          |

## `crates/server/src/routes/context.rs`

| Endpoint       | Who may call it | Limits           | Statements |
| -------------- | --------------- | ---------------- | ---------- |
| `GET /context` | anyone          | `contextLimiter` | 6          |

## `crates/server/src/routes/courses.rs`

| Endpoint                                           | Who may call it | Limits | Statements |
| -------------------------------------------------- | --------------- | ------ | ---------- |
| `GET /api/teacher/courses`                         | teacher         |        | 2          |
| `POST /api/teacher/courses`                        | teacher         |        | 2          |
| `GET /api/teacher/courses/:courseId`               | teacher         |        | 4          |
| `GET /api/teacher/courses/:courseId/attention`     | teacher         |        | 5          |
| `PUT /api/teacher/courses/:courseId`               | teacher         |        | 6          |
| `DELETE /api/teacher/courses/:courseId`            | teacher         |        | 10         |
| `POST /api/student/join-course`                    | student         |        | 4          |
| `GET /api/student/courses`                         | student         |        | 3          |
| `POST /api/teacher/courses/:courseId/add-students` | teacher         |        | 8          |
| `POST /api/teacher/courses/:courseId/setup-icons`  | teacher         |        | 12         |
| `GET /api/teacher/courses/:courseId/login-cards`   | teacher         |        | 4          |

## `crates/server/src/routes/creations.rs`

| Endpoint                            | Who may call it | Limits                         | Statements |
| ----------------------------------- | --------------- | ------------------------------ | ---------- |
| `POST /api/creations`               | student         | `creationCreateLimiter`        | 7          |
| `PATCH /api/creations/:id`          | student         | `creationUpdateLimiter`        | 7          |
| `GET /api/creations`                | session         |                                | 4          |
| `GET /api/creations/:id`            | session         |                                | 4          |
| `POST /api/creations/:id/encourage` | session         | `creationEncouragementLimiter` | 4          |

## `crates/server/src/routes/donations.rs`

| Endpoint                       | Who may call it | Limits | Statements |
| ------------------------------ | --------------- | ------ | ---------- |
| `GET /api/donations/progress`  | anyone          |        | 1          |
| `POST /api/donations/receipts` | anyone          |        | 1          |

## `crates/server/src/routes/experiments.rs`

| Endpoint                             | Who may call it | Limits | Statements |
| ------------------------------------ | --------------- | ------ | ---------- |
| `GET /api/experiments`               | staff           |        | 3          |
| `POST /api/experiments`              | staff           |        | 4          |
| `PUT /api/experiments/:id`           | staff           |        | 4          |
| `GET /api/experiments/:slug/variant` | session         |        | 4          |
| `POST /api/experiments/:slug/event`  | session         |        | 5          |
| `GET /api/experiments/:id/results`   | staff           |        | 5          |

## `crates/server/src/routes/feedback.rs`

| Endpoint             | Who may call it | Limits | Statements |
| -------------------- | --------------- | ------ | ---------- |
| `POST /api/feedback` | session         |        | 2          |

## `crates/server/src/routes/great_work_machines.rs`

| Endpoint                           | Who may call it | Limits                                           | Statements |
| ---------------------------------- | --------------- | ------------------------------------------------ | ---------- |
| `GET /api/great-work/machines`     | student         |                                                  | 3          |
| `GET /api/great-work/machines/:id` | student         |                                                  | 2          |
| `PUT /api/great-work/machines/:id` | student         | `creationCreateLimiter`, `creationUpdateLimiter` | 9          |

## `crates/server/src/routes/home_access.rs`

| Endpoint                                                                     | Who may call it | Limits                | Statements |
| ---------------------------------------------------------------------------- | --------------- | --------------------- | ---------- |
| `POST /api/auth/home-access/enable`                                          | optional        |                       |            |
| `POST /api/teacher/courses/:courseId/students/:studentId/home-access/invite` | session         | `sensitiveOpsLimiter` | 10         |
| `POST /api/auth/home-access/credentials`                                     | session         | `sensitiveOpsLimiter` | 4          |

## `crates/server/src/routes/module_catalog.rs`

| Endpoint                                                                    | Who may call it | Limits | Statements |
| --------------------------------------------------------------------------- | --------------- | ------ | ---------- |
| `GET /api/module-catalog/families`                                          | session         |        | 3          |
| `GET /api/module-catalog/variants`                                          | session         |        | 4          |
| `PUT /api/teacher/courses/:courseId/band`                                   | teacher         |        | 3          |
| `GET /api/teacher/courses/:courseId/module-assignments`                     | teacher         |        | 5          |
| `POST /api/teacher/courses/:courseId/module-assignments`                    | teacher         |        | 12         |
| `POST /api/teacher/courses/:courseId/module-assignments/:assignmentId/move` | teacher         |        | 8          |
| `PUT /api/teacher/courses/:courseId/module-assignments/:assignmentId`       | teacher         |        | 3          |
| `DELETE /api/teacher/courses/:courseId/module-assignments/:assignmentId`    | teacher         |        | 3          |
| `GET /api/student/assigned-modules`                                         | student         |        | 6          |

## `crates/server/src/routes/modules.rs`

| Endpoint                | Who may call it | Limits | Statements |
| ----------------------- | --------------- | ------ | ---------- |
| `GET /api/modules`      | session         |        | 2          |
| `GET /api/module/:slug` | session         |        | 6          |

## `crates/server/src/routes/pathways/`

| Endpoint                                                         | Who may call it | Limits                  | Statements |
| ---------------------------------------------------------------- | --------------- | ----------------------- | ---------- |
| `POST /api/pathways/cohorts`                                     | teacher         |                         | 2          |
| `GET /api/pathways/cohorts`                                      | teacher         |                         | 2          |
| `GET /api/pathways/cohorts/:id`                                  | teacher         |                         | 6          |
| `GET /api/pathways/facilitator/cohort/:id/progress`              | teacher         |                         | 7          |
| `GET /api/pathways/enroll/preview`                               | session         | `consentPreviewLimiter` | 5          |
| `POST /api/pathways/enroll`                                      | session         | `consentPreviewLimiter` | 17         |
| `GET /api/pathways/student/invitations`                          | session         |                         | 5          |
| `POST /api/pathways/student/invitations/:id/accept`              | session         |                         | 10         |
| `POST /api/pathways/student/invitations/:id/decline`             | session         |                         | 5          |
| `GET /api/pathways/student/home`                                 | session         |                         | 5          |
| `POST /api/pathways/student/milestones`                          | session         |                         | 2          |
| `GET /api/pathways/student/milestones`                           | session         |                         | 2          |
| `PATCH /api/pathways/student/milestones/section`                 | session         |                         | 50         |
| `POST /api/pathways/student/milestones/homework`                 | session         |                         | 55         |
| `POST /api/pathways/student/labs/attempt`                        | session         |                         | 54         |
| `GET /api/pathways/student/labs`                                 | session         |                         | 2          |
| `GET /api/pathways/gamification/me`                              | session         |                         | 8          |
| `GET /api/pathways/gamification/me/badges`                       | session         |                         | 2          |
| `GET /api/pathways/gamification/me/daily-goals`                  | session         |                         | 4          |
| `GET /api/pathways/gamification/me/level`                        | session         |                         | 6          |
| `GET /api/pathways/gamification/me/events`                       | session         |                         | 2          |
| `POST /api/pathways/gamification/me/activity`                    | session         |                         | 28         |
| `GET /api/pathways/challenges`                                   | session         |                         | 3          |
| `POST /api/pathways/challenges/:slug/submit`                     | session         |                         | 44         |
| `POST /api/pathways/challenges/:slug/hint`                       | session         |                         | 3          |
| `POST /api/pathways/teams`                                       | session         |                         |            |
| `POST /api/pathways/teams/join`                                  | session         |                         |            |
| `GET /api/pathways/teams/me`                                     | session         |                         | 1          |
| `GET /api/pathways/onboarding/me`                                | session         |                         | 6          |
| `PATCH /api/pathways/onboarding/me`                              | session         |                         | 16         |
| `POST /api/pathways/glossary/view`                               | session         |                         | 17         |
| `GET /api/pathways/glossary/me/stats`                            | session         |                         | 2          |
| `PUT /api/pathways/facilitator/cohorts/:id`                      | teacher         |                         | 3          |
| `POST /api/pathways/facilitator/cohorts/:id/start`               | teacher         |                         | 3          |
| `POST /api/pathways/facilitator/cohorts/:id/pause`               | teacher         |                         | 3          |
| `POST /api/pathways/facilitator/cohorts/:id/end`                 | teacher         |                         | 3          |
| `POST /api/pathways/facilitator/cohorts/:id/archive`             | teacher         |                         | 3          |
| `POST /api/pathways/facilitator/cohorts/:id/regenerate-code`     | teacher         |                         | 4          |
| `POST /api/pathways/facilitator/cohorts/:id/notes`               | teacher         |                         | 4          |
| `POST /api/pathways/facilitator/cohorts/:id/learners`            | teacher         |                         | 5          |
| `DELETE /api/pathways/facilitator/cohorts/:id/invites/:inviteId` | teacher         |                         | 5          |
| `DELETE /api/pathways/facilitator/cohorts/:id/learners/:userId`  | teacher         |                         | 8          |
| `GET /api/pathways/facilitator/cohorts/:id/export`               | teacher         |                         | 6          |
| `GET /api/pathways/facilitator/learners`                         | teacher         |                         | 6          |
| `GET /api/pathways/facilitator/learners/:userId`                 | teacher         |                         | 7          |
| `GET /api/pathways/facilitator/cohorts/:id/gamification`         | teacher         |                         | 9          |
| `GET /api/pathways/facilitator/cohorts/:id/challenges`           | teacher         |                         | 6          |
| `GET /api/pathways/facilitator/learners/:userId/gamification`    | teacher         |                         | 12         |
| `GET /api/pathways/facilitator/tracks`                           | teacher         |                         | 6          |
| `GET /api/pathways/facilitator/reports/weekly`                   | teacher         |                         | 6          |
| `GET /api/pathways/facilitator/reports/cohort/:id`               | teacher         |                         | 7          |
| `GET /api/pathways/facilitator/reports/outcomes`                 | teacher         |                         | 6          |
| `GET /api/pathways/facilitator/reports/engagement`               | teacher         |                         | 6          |

## `crates/server/src/routes/pd.rs`

| Endpoint                                    | Who may call it | Limits | Statements |
| ------------------------------------------- | --------------- | ------ | ---------- |
| `GET /api/teacher/pd-sessions`              | teacher         |        | 3          |
| `POST /api/teacher/pd-sessions`             | teacher         |        | 2          |
| `PUT /api/teacher/pd-sessions/:id`          | teacher         |        | 3          |
| `DELETE /api/teacher/pd-sessions/:id`       | teacher         |        | 3          |
| `GET /api/teacher/pd-sessions/hours`        | teacher         |        | 2          |
| `GET /api/teacher/pd-reflections`           | teacher         |        | 3          |
| `POST /api/teacher/pd-reflections`          | teacher         |        | 3          |
| `GET /api/teacher/faculty-board`            | teacher         |        | 5          |
| `POST /api/teacher/faculty-board`           | teacher         |        | 7          |
| `POST /api/teacher/faculty-board/:id/reply` | teacher         |        | 7          |

## `crates/server/src/routes/profile.rs`

| Endpoint                 | Who may call it | Limits                | Statements |
| ------------------------ | --------------- | --------------------- | ---------- |
| `GET /api/profile`       | session         |                       | 2          |
| `GET /api/users/:id`     | session         |                       | 3          |
| `POST /api/edit-profile` | session         | `sensitiveOpsLimiter` | 3          |

## `crates/server/src/routes/progress.rs`

| Endpoint                               | Who may call it | Limits              | Statements |
| -------------------------------------- | --------------- | ------------------- | ---------- |
| `GET /api/progress/reedlight/journal`  | session         |                     | 6          |
| `GET /api/progress`                    | session         |                     | 2          |
| `GET /api/get-progress`                | session         |                     | 3          |
| `POST /api/progress/complete-activity` | session         | `gameActionLimiter` | 28         |
| `GET /api/progress/:studentId`         | session         |                     | 8          |
| `POST /api/progress/checkpoint`        | session         | `gameActionLimiter` | 10         |
| `GET /api/game/personal-bests`         | session         |                     | 2          |

## `crates/server/src/routes/public.rs`

| Endpoint         | Who may call it | Limits | Statements |
| ---------------- | --------------- | ------ | ---------- |
| `OPTIONS *`      | anyone          |        | 0          |
| `GET /health`    | anyone          |        | 0          |
| `GET /api/ready` | anyone          |        | 1          |
| `GET /`          | optional        |        | 1          |

## `crates/server/src/routes/pulse.rs`

| Endpoint                                           | Who may call it | Limits | Statements |
| -------------------------------------------------- | --------------- | ------ | ---------- |
| `POST /api/pulse`                                  | session         |        | 3          |
| `GET /api/teacher/courses/:courseId/pulse/summary` | teacher         |        | 4          |

## `crates/server/src/routes/reports.rs`

| Endpoint                                             | Who may call it | Limits | Statements |
| ---------------------------------------------------- | --------------- | ------ | ---------- |
| `GET /api/teacher/courses/:courseId/weekly-evidence` | teacher         |        | 7          |
| `GET /api/teacher/reports/impact`                    | teacher         |        | 7          |

## `crates/server/src/routes/resources.rs`

| Endpoint                               | Who may call it | Limits | Statements |
| -------------------------------------- | --------------- | ------ | ---------- |
| `GET /api/teacher/resources`           | teacher         |        | 2          |
| `GET /api/teacher/resources/:id`       | teacher         |        | 2          |
| `GET /api/teacher/resources/:id/print` | teacher         |        | 2          |

## `crates/server/src/routes/student_stats.rs`

| Endpoint                 | Who may call it | Limits | Statements |
| ------------------------ | --------------- | ------ | ---------- |
| `GET /api/student/stats` | student         |        | 30         |

## `crates/server/src/routes/teacher_prep.rs`

| Endpoint                                      | Who may call it | Limits | Statements |
| --------------------------------------------- | --------------- | ------ | ---------- |
| `GET /api/teacher/prep/:moduleSlug`           | teacher         |        | 2          |
| `PUT /api/teacher/prep/:moduleSlug/checklist` | teacher         |        | 2          |
| `GET /api/teacher/prep`                       | teacher         |        | 2          |

## `crates/server/src/routes/user_avatar.rs`

| Endpoint                       | Who may call it | Limits                | Statements |
| ------------------------------ | --------------- | --------------------- | ---------- |
| `POST /api/user/avatar/upload` | session         | `sensitiveOpsLimiter` | 3          |
| `PATCH /api/user/avatar`       | session         | `sensitiveOpsLimiter` | 3          |
| `DELETE /api/user/avatar`      | session         | `sensitiveOpsLimiter` | 3          |
