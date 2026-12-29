> **Canonical for:** every secret and variable, who reads it, and which port step needs it.
> Last verified against code: 2026-12-29, upstream `f3d473c`.

# Secrets and variables

**The fork needs none of these.** `cargo bright local` generates what a local run requires, and CI makes its own
database and accounts. This page exists for upstream: names are unchanged, so porting back renames nothing.
**No value is written here**, and none can be read back from GitHub or Railway.
From Step 1 a test holds this page to the workflows and the code: a name read but not listed fails, and so
does a row nothing reads.

## GitHub Actions

| Secret               | What it is                | Read by               | Upstream needs it at |
| -------------------- | ------------------------- | --------------------- | -------------------- |
| `CYPRESS_SWA_URL`    | Staging frontend URL      | `cypress-staging.yml` | Step 2               |
| `VITE_API_BASE`      | Staging API URL           | `cypress-staging.yml` | Step 2               |
| `CYPRESS_LESSON_ID`  | Seeded lesson on staging  | `cypress-staging.yml` | Step 2               |
| `CYPRESS_STUDENT_ID` | Seeded student on staging | `cypress-staging.yml` | Step 2               |

`GITHUB_TOKEN` is GitHub's own. Pull request CI needs no secret: it makes its own database and test accounts, so
forks and outside contributors get full checks.

## Server (Railway)

| Variable                                                                       | Secret      | What it is                                                                                       | Step |
| ------------------------------------------------------------------------------ | ----------- | ------------------------------------------------------------------------------------------------ | ---- |
| `DATABASE_URL`                                                                 | yes         | Runtime database. Prefer the session pooler, port 5432 ([why](port/PLAN.md#database-connection)) | 2    |
| `DIRECT_URL`                                                                   | yes         | Migrations, port 5432                                                                            | 3    |
| `SESSION_SECRET`                                                               | yes         | Signs tokens. **Must equal Node's** while both run, or everyone is signed out                    | 2    |
| `NODE_ENV`                                                                     | no          | `production`                                                                                     | 2    |
| `PORT`                                                                         | no          | Set by Railway                                                                                   | 2    |
| `FRONTEND_ORIGIN`, `FRONTEND_ORIGINS`, `ALLOWED_ORIGINS`                       | no          | CORS allowlist                                                                                   | 2    |
| `FRONTEND_URL`                                                                 | no          | Links in email                                                                                   | 3    |
| `SERVE_FRONTEND`                                                               | no          | `true` serves the client from this server                                                        | 4    |
| `SMTP_HOST`, `SMTP_PORT`, `SMTP_USER`, `SMTP_PASS`, `MAIL_FROM`                | `SMTP_PASS` | Outgoing mail; without a host, mail is logged, not sent                                          | 3    |
| `SLACK_WEBHOOK_URL`                                                            | yes         | Notifications; unset means none                                                                  | 3    |
| `POSTHOG_KEY`, `POSTHOG_HOST`                                                  | no          | Server analytics                                                                                 | 3    |
| `DONATION_CAMPAIGN_ID`, `DONATION_CHECKOUT_URL`, `DONATION_SYNC_START`         | no          | Donation progress                                                                                | 3    |
| `DONATION_SYNC_TOKEN`                                                          | yes         | Shared with the sending workflow, 32 characters or more                                          | 3    |
| `SHUTDOWN_GRACE_MS`                                                            | no          | Time to finish requests on shutdown, 8000 by default                                             | 2    |
| `RAILWAY_GIT_COMMIT_SHA`                                                       | no          | Set by Railway, reported by the health check                                                     | 2    |
| `RUN_SEED`, `SEED_ALLOW_PRODUCTION`, `SEED_RESET`, `RUN_GAMIFICATION_BACKFILL` | no          | Deploy switches, for the jobs `brightboost-server release` runs first                            | 3    |
| `ALLOW_DEV_ROLE_HEADER`                                                        | no          | Development only. Release builds do not contain it                                               | none |
| `NODE_UPSTREAM`                                                                | no          | **New.** Node's private address during the port; removed in Step 4                               | 2    |

## Client build

Public by design: anything named `VITE_*` ships to the browser. `VITE_API_BASE`, `VITE_API_URL`,
`VITE_AWS_API_URL`, `VITE_APP_VERSION`, `VITE_ASSET_VERSION`, `VITE_DONATION_URL`, `VITE_K2_READ_ALOUD`,
`VITE_POSTHOG_HOST`, `VITE_POSTHOG_KEY`.

## Tests only

`TEST_DATABASE_URL`, `REQUIRE_TEST_DATABASE`, `E2E_TEACHER_EMAIL`, `E2E_TEACHER_PASSWORD`,
`CYPRESS_LIVE_STACK`. The `E2E_*` values are fixed in `ci-cd.yml` and work only on the database CI creates.
`CYPRESS_ALLOW_DEV_HEADERS` lets two older specs use the development sign-in.

## Tools on your machine

None is needed, and only the test accounts are secret. `BB_NODE`, `BB_NODE_ROOT`, `BB_NODE_REF`, `BB_PG_URL`, `BB_TEMPLATE`, `BB_DB_PREFIX`, `BB_PORTS`
and `BB_RUST_BIN` are defaults for `cargo bright` options ([crates/tools](../crates/tools/README.md)).
`BB_WRITE_GOLDEN` and `BB_WRITE_SCHEMA` let a test write the file it otherwise compares with; `BB_RECORD_NODE`
names a checkout of the Node server whose seed or backfill writes it.
`BB_VERIFY_ADMIN`, `BB_VERIFY_TEACHER`, `BB_VERIFY_STUDENT` and `BB_VERIFY_LEARNER` are the test accounts of
`cargo bright verify`, `EMAIL:PASSWORD`. They are secret when the server is a real one: never write them down here.
`BB_BASH` and `GIT_BASH` say where bash is on Windows. `BB_TEST_SERIAL`,
`CI_STEP_PRESENCE_MANIFEST` and `CI_STEP_PRESENCE_WORKFLOW` steer the repository's own tests. `POSTGRES_URL` is an
older name for the database, still read by `scripts/dbHealth.js` and `prisma/migrate-prod.sh`.

## Read by code nothing deploys

The AWS handlers in `src/lambda` read `DATABASE_SECRET_ARN`, `DB_PASSWORD` and `JWT_SECRET`.
