> **Canonical for:** operating the site: checks, deploys, staging, the smoke test, and what to do when one is red.
> Last verified against code: 2026-12-29.

# Runbook

| Question                                    | Page                                               |
| ------------------------------------------- | -------------------------------------------------- |
| How a deploy is set up, and its variables   | [DEPLOYMENT.md](../../DEPLOYMENT.md)               |
| What each secret and variable is            | [repository-secrets.md](../repository-secrets.md)  |
| How to run and write tests                  | [TESTING.md](../TESTING.md)                        |
| How upstream moves from Node to this server | [HANDBOOK.md](../port/HANDBOOK.md#cutover-runbook) |

## Something is wrong

| You see                                          | It means                                            | Do                                                                                                            |
| ------------------------------------------------ | --------------------------------------------------- | ------------------------------------------------------------------------------------------------------------- |
| The new version does not start                   | `release` found a reason, and changed nothing       | Read the last lines of its log: each says what is wrong and what repairs it. The version before keeps running |
| `/health` answers, `/api/ready` says 503         | The server runs, the database does not answer       | Look at the database and `DATABASE_URL`. Restarting the server does not help                                  |
| `prepared statement … already exists` in the log | A pooler in transaction mode                        | [Database connection](../port/PLAN.md#database-connection)                                                    |
| A deploy waits, then says `lock timeout`         | A migration could not get a table within 10 seconds | Deploy again when fewer people are on the site                                                                |
| Everyone is signed out                           | `SESSION_SECRET` changed                            | Nothing: they sign in again                                                                                   |
| A page is blank, the log says nothing            | The client was built with a wrong `VITE_API_BASE`   | It must be `/api`. It is read when the image is built, not when it runs                                       |
| No mail arrives                                  | The log says why after `[MAIL] not sent:`           | Most often `SMTP_HOST` or another `SMTP_*` variable is missing                                                |
| A learner lacks XP for finished work             |                                                     | `brightboost-server ledger check`, then `--repair` ([what it can know](../../crates/tools/README.md))         |
| The new version is worse than the one before     |                                                     | Deploy the image before. It works on the newer database, because the schema only gains                        |

## After a deploy

1. The log ends with `Server running on port …`.
2. `GET /health` says `"status":"ok"` and `GET /api/ready` says `{"status":"ready"}`. Only the second asks the database.
3. `cargo bright verify https://<site>` signs in as each role, reads, finishes an activity, and sees that an ended
   session is refused. It needs four [test accounts](../../crates/tools/README.md) and changes their data only.
4. After a change to what people see, the smoke test below.

The workflow **Production Smoke Test** does the second step for production when somebody starts it.

`brightboost-server release --check` says what a deploy would do to a database, and does nothing. Run it before a
deploy with a migration, with `DATABASE_URL` and `DIRECT_URL` of that database.

## Smoke test, in a browser

What a machine does not judge well. [Accounts](../pilot/demo-accounts.md).

- [ ] Each of these gets to its own first page: `teacher@school.com`, `student@test.com` (new, K-2),
      `explorer@test.com` (Set 2 open), `jordan@test.com` (grades 3–5), `marcus@test.com` and `aisha@test.com`
      (Pathways), `facilitator@test.com`, and the class code `STARS1` with an icon.
- [ ] One module of Set 1 and one of Set 2 from story to game to quiz. Slides have words, not only pictures; a quiz
      offers four choices.
- [ ] The class `UPPER35` offers the five Foundation games. Data Dash is in no list, and an old link does not start it.
- [ ] A shared track and a duet open from the gallery.
- [ ] "Fix the Order", "Lost Steps" and "Build-a-Bot" appear nowhere.
- [ ] Spanish, Vietnamese and Chinese on the home page, Spanish in one game. The choice survives a reload.
- [ ] `/` shows the mascot: no broken image, no mirrored text, four badges, and two on a phone.
- [ ] On a phone, or 375 px wide: sign-in, the student's first page, one game by touch.
- [ ] `/admin/experiments` opens for staff and for nobody else.
- [ ] With `SLACK_WEBHOOK_URL` set, the deploy was announced in `#deployments`.

## Staging

`npm run test:e2e:staging` opens a deployed site and asks its API for one module. Without its two variables it fails,
and never passes by itself.

```bash
CYPRESS_SWA_URL=https://<site> VITE_API_BASE=https://<site> npm run test:e2e:staging
```

The workflow **Cypress Staging Smoke** does the same with the repository's secrets, by hand or when a pull request gets
the label `pilot-smoke`. Its third test needs the development sign-in, which release builds do not contain, so it is
skipped.

## Checks on a pull request

`cargo bright check` runs the ones your change can fail.

| Check                         | What red means                                                                | Run it here                                                                                                         |
| ----------------------------- | ----------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------- |
| `web`                         | Lint, format, types, a dead link, or a CI step that somebody took out         | `npm run lint`, `format:check`, `typecheck`, `docs:check`                                                           |
| `web-tests`                   | A test of the client                                                          | `npm test`                                                                                                          |
| `web-browser`                 | The build, its size, a page that does not open cold, or a guard without teeth | `npm run build`, `node scripts/verify-built-routes.mjs`, `npm run verify:ci-gate`                                   |
| `e2e`                         | A browser spec, on the release server with the built client                   | [TESTING.md](../TESTING.md#in-a-browser)                                                                            |
| `ci-ok`                       | One of these failed, or was skipped without a reason                          |                                                                                                                     |
| `rust`                        | Format, clippy, a test, or the two Great Work engines differ                  | `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `node crates/engine/oracle/run.mjs` |
| `parity`, `pooler`, `traffic` | Our server answers other than Node did, or a branch of Node is untested       | `cargo bright parity <route>`, `--pooler`; `cargo bright coverage`, `fuzz`, `traffic`, `finishes`, `undo`           |
| `corpus`                      | The harness itself: Node differs from Node, or a planted difference is missed | `cargo bright parity --right node`, `cargo bright planted`                                                          |
| `image`                       | The image does not build, start, or get ready within a second                 | `docker build --tag brightboost .`, `scripts/check-image.sh brightboost`                                            |
| `review`                      | A commit message, the format, or a pattern that is often unsafe               | It says which in a comment                                                                                          |

- A job is skipped when the change cannot affect it (`scripts/ci-changes.sh`). What the script does not know counts as
  code.
- A new push cancels the running checks of the pull request, never those of `main`.
- Every night the workflow Rust also looks for known vulnerabilities, plants bugs in the engine, and times it; and
  `timed` of the workflow Parity fails when the server takes more than its share of the CPU that Node took.
- A failed `e2e` keeps screenshots, videos and `server.log` for download.

### A new check

1. It ships with the planted bug that proves it can fail (`CLAUDE.md`, rule 11).
2. Its commands go into `scripts/ci-required-steps.json`, so that nobody removes one unseen.
3. Its row goes into the table above. It becomes required only when an owner decides so, after some days of green on
   `main`; an administrator then changes the rule below.

### What `main` requires

GitHub holds the rule, not a file, and only an administrator can read it:
`gh api repos/<owner>/<repo>/branches/main/protection`. Intended: a pull request with one approval, which a new
push takes back; the checks `ci-ok`, `rust`, `corpus`, `parity`, `pooler` and `traffic`; a linear history; no force push
and no deletion; administrators may pass in an emergency. Not `image`, which most pull requests do not run. `ci-ok` alone
is not enough: it speaks for the client and the browser tests, and a server that answers wrongly could be merged.

**Upstream:** its rule last read `build-and-test`, `db-check` and `e2e-flows` (2026-08-25). No workflow here has jobs of
those names, so every pull request would wait for ever. Change the rule in the hour the new workflows are merged. A
`PUT` replaces the whole rule: read it first, and send back everything it had.

## Staff accounts

The role `admin` opens experiments and metrics, which concern every class. No page and no endpoint grants it. It is for
Bright Bots staff only, never for a teacher of a partner or a pilot.

```sql
UPDATE "User" SET role = 'admin' WHERE email = '<address>' AND role = 'teacher';   -- grant
UPDATE "User" SET role = 'teacher' WHERE email = '<address>' AND role = 'admin';   -- revoke
```

Either ends the account's sessions, so the person signs in again. Write down who did it and why: the database does not.
Locally, make `teacher@school.com` one; `cargo bright local` prints the address of its database.

## Questions about the data

[benchmark-attempt-inspection.sql](benchmark-attempt-inspection.sql), for `psql --file`, lists the stored benchmark
attempts that today's scoring would refuse, and why. It only reads. It names learners by id, so its output stays private.
