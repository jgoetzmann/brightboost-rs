> **Canonical for:** CI jobs and parity. Last verified against code: 2026-12-29.

# CI jobs and Cypress gates

What each GitHub Actions job in `.github/workflows/ci-cd.yml` proves, how the three Cypress-related signals relate, and the env rules for seeded E2E and staging smokes. See issues #677 and #671.

**Local–CI parity:** `npm run verify`. The executable source of truth is `scripts/verify-parity.mjs`; do not maintain another command table here.

## What each job proves

| Job           | What it proves                                                                         | Runs when    |
| ------------- | -------------------------------------------------------------------------------------- | ------------ |
| `changes`     | Which jobs this change can affect (`scripts/ci-changes.sh`)                            | always       |
| `install`     | Dependencies install from the lockfiles; fills the cache the others restore            | code changed |
| `web`         | Lint, format, both typechecks, Prisma drift, CI and type guards, docs                  | always       |
| `web-tests`   | Unit, engine and Storybook suites                                                      | code changed |
| `web-browser` | Production build and its size, cold routes, shell gate and smoke, Waterworks on mobile | code changed |
| `db-check`    | Migrations on an empty Postgres and the database-backed authorization tests            | code changed |
| `e2e-flows`   | Login, a completed activity and the teacher's view of it, on a seeded stack            | code changed |
| `ci-ok`       | Every job above passed, or was skipped because the change cannot affect it             | always       |

Documentation and Rust crates alone do not count as code here; `rust.yml` and `parity.yml` check the crates. A new
push to a pull request cancels its running checks. **`ci-ok` is the one check to wait for before merging.**

`web-browser` starts `npm run dev`, waits with `wait-on "$CYPRESS_SWA_URL"`, then runs the shell spec. Workflow env sets `CYPRESS_SWA_URL` (not `CYPRESS_BASE_URL`).

### Which signal to read when something is red

| Red check                                | Meaning                                                                                       |
| ---------------------------------------- | --------------------------------------------------------------------------------------------- |
| `npm run test:e2e:ci` / shell smoke step | Frontend shell failed to mount (no backend required)                                          |
| `verify:ci-gate`                         | Two-phase sabotage proof failed (healthy shell did not pass, or sabotaged shell did not fail) |
| `e2e-flows`                              | Seeded stack or real product flow failed (auth, persistence, or teacher-visible evidence)     |

## Deployment footprint check

`scripts/check-bundle-size.js` is the shared executable for local CI-17 and
the `web-browser` job (#816). `npm run check-bundle-size`
builds first; the workflow invokes the same script after its build step.

The budget remains the currently enforced CI limit of **400 MiB** for the entire
uncompressed `dist/` deployment. Both paths now sum regular-file bytes exactly,
including nested assets, rather than using filesystem-dependent `du` allocation
or rounding each file. The obsolete, non-executable local 5 MB limit is removed.
This is a deployment footprint limit; compressed entry/route budgets remain #908.

The command reports `BUNDLE_OK` on success, exits 1 with `BUNDLE_TOO_LARGE` or
`BUNDLE_EMPTY` for an over-budget or empty build, and exits 2 with
`BUNDLE_READ_ERROR` for unreadable/unsupported input. Its optional directory
argument permits isolated fixture checks; omitting it always checks this
checkout's `dist/`, regardless of the caller's working directory.

## Required checks on `main`

In this fork: `ci-ok`, `rust` and `parity`. `review` from the PR Review Bot adds commitlint and a basic secret
scan. Upstream requires `build-and-test`, `db-check` and `e2e-flows`, the names its own workflow uses.

### When a new job joins the required set (#775)

The standing contract, so a new job never becomes a gate by accident:

1. **Declare a tier before merging.** A new CI job names its tier — Essential (every PR) / Extended / Release-on-demand — in this document in the same PR that adds the job. A job that merges without a declared tier is an unowned cost.
2. **Required is never the default.** Landing on every PR does **not** make a check required. Joining the required set is an explicit follow-up issue with a named decider, in the shape of #774.
3. **Default sequencing: earn it on `main` first.** #648's stated preference is that a job runs green on `main` after its own merge and demonstrates stability there before anyone proposes it as required — that is why #648 deferred `e2e-flows` rather than bundling it. The decider may waive the wait, and did for `e2e-flows`: the tier was settled on #774 while #750 was still open, to keep the trigger a one-line change. A waiver is the decider's call to make explicitly, not a step to skip quietly.
4. **An admin flips the switch and records it.** The required-check list lives in branch protection, which nobody outside admin can read or write. The issue that decides a promotion is closed by an admin confirming the setting, and this table is updated in the same breath. Record the confirming readback — values, UTC timestamp, and the `main` SHA inspected — in [`docs/ops/branch-protection.md`](branch-protection.md#verified-state-admin-readback), so the claim stays auditable instead of asserted.
5. **Every-PR-but-not-required is the one outcome to avoid.** It buys the full cost of the job and an ignorable red. If a job is worth running on every PR, decide whether it gates; if it does not gate, move it to Extended or on-demand instead of leaving it as decoration.

`e2e-flows` is the worked example: introduced by #750, tiered by a named decider on #774 rather than by default, and documented here. It is also the example of the waiver in rule 3 — the decision landed before the stability window, deliberately and on the record.

## `e2e-flows` (ticket #671)

Bounded job (`timeout-minutes: 15`) that:

1. Provisions Postgres with database name **`brightboost_test`** (must match the #742 test-token name rule)
2. Sets **`TEST_DATABASE_URL`**, **`DATABASE_URL`**, and **`DIRECT_URL`** to the same designated URL
3. Runs **two** Prisma generates (no npm workspaces — root and `backend/` each have their own `@prisma/client`): `cd backend && npm run db:generate`, then root `npx prisma generate` before migrate
4. Runs `prisma migrate deploy` and `npm run e2e:seed` (`shell: bash` so `seed | tee` has `pipefail` and a failed seed fails the step)
5. Starts backend (`nohup … start:dev` → `backend.log`) and frontend (`nohup … dev` → `frontend.log`)
6. Waits on `$CYPRESS_SWA_URL` and `$BACKEND_ORIGIN/api/ready` (bounded database check)
7. Runs `npm run test:e2e:ci:flows` — `auth-login.cy.ts`, `activity-complete.cy.ts`, `dashboard-progress.cy.ts`

That subset covers login → student completion → teacher-visible progress. `dashboard-progress` is self-contained (reseeds + API setup); it does not depend on `activity-complete` having run earlier in the same session. The job promotes `CYPRESS_LESSON_ID` / `CYPRESS_STUDENT_ID` from seed stdout into the job env so `activity-complete` can read them at spec start. On failure, artifacts include Cypress screenshots/videos plus `backend.log` / `frontend.log`.

**Shell-gate note (XF-01):** `cypress.config.ts` requires `CYPRESS_SWA_URL` (A4-03). `scripts/verify-ci-shell-gate.sh` therefore defaults it to the Vite port the gate itself spawns, and `ciWiring` sets the same for the unit proof. This is intentional coupling, not a silent Cypress baseUrl fallback.

It **complements** `test:e2e:ci` and `verify:ci-gate`; it does not replace either.

### Test database requirement (#742)

Parity DB steps and local reproduction of migrate/seed against the CI contract require a **designated test database**:

- Set **`TEST_DATABASE_URL`** (parity) and keep **`DATABASE_URL` / `DIRECT_URL`** consistent with it for Prisma/seed.
- The database **name** must match `/(^|[_-])(test|tests|e2e)([_-]|$)/i` (e.g. `brightboost_test`). Names like `postgres` or `brightboost` are refused — that refusal is intentional, not a seed bug.

Local example:

```bash
# succeeds
TEST_DATABASE_URL=postgresql://…/brightboost_test DATABASE_URL=… DIRECT_URL=… npm run e2e:seed

# refused (non-zero, no writes) — wrong name
DATABASE_URL=postgresql://…/brightboost npm run e2e:seed
```

## Honesty rule (Cypress)

- **Missing required config** → throw (via `requireEnv`). The run goes **red**, never green.
- **Deliberately disabled optional feature** → `this.skip()` (reports as skipped / pending).
- **Never** a silent pass (`return cy.wrap({}).log(...)`).

## Environment variables (staging + per-PR)

| Name                                                | Scope                              | Example                                            | Required by                              |
| --------------------------------------------------- | ---------------------------------- | -------------------------------------------------- | ---------------------------------------- |
| `CYPRESS_SWA_URL`                                   | per-PR shell, `e2e-flows`, staging | `http://localhost:5173` (CI) / remapped FE locally | `cypress.config.ts` — no silent fallback |
| `VITE_API_BASE`                                     | `e2e-flows`, staging               | `http://localhost:3000/api` (CI) / remapped BE     | form login + API calls                   |
| `TEST_DATABASE_URL` / `DATABASE_URL` / `DIRECT_URL` | `e2e-flows`, local seed/parity     | `…/brightboost_test`                               | migrate, seed, #742 DB designation       |
| `E2E_TEACHER_EMAIL` / `E2E_TEACHER_PASSWORD`        | `e2e-flows`, local seeded specs    | `teacher@e2e.invalid` + gitignored password        | seed + auth specs                        |
| `CYPRESS_ALLOW_DEV_HEADERS`                         | staging, optional                  | `1`                                                | optional checkpoint test                 |
| `CYPRESS_STUDENT_ID` / `CYPRESS_LESSON_ID`          | staging, optional                  | seeded ids                                         | optional checkpoint test                 |

Run staging with `npm run test:e2e:staging` (`cypress/e2e/staging/*.cy.ts`). Also see `docs/staging-smoke.md`.

**Workflow note:** `.github/workflows/cypress-staging.yml` still targets fossil `cypress/e2e/legacy/pilot-smoke.cy.ts` (label/`workflow_dispatch`). That job was **not** re-pointed in #677 — the honest staging smoke is the npm script path. Pointing Actions at `test:e2e:staging` is a follow-up.

## Prove the shell gate has teeth — `verify:ci-gate`

```bash
npm run verify:ci-gate
```

This script (see `scripts/verify-ci-shell-gate.sh`) runs a **two-phase causal proof** — healthy-green → sabotaged-red:

1. **Phase 1 — healthy baseline:** boots the untouched app, runs `npm run test:e2e:ci`, and **requires exit 0**. If the healthy run is red (missing Cypress binary, broken config, already-broken shell), the script FAILs here — an unrelated failure can never masquerade as a successful sabotage.
2. **Phase 2 — sabotage:** injects a throw into the sandbox's `src/main.tsx`, boots again, runs the same gate, and **requires a non-zero exit**.
3. **PASS is printed only when phase 1 was green AND phase 2 was red** — i.e. the gate changed from green to red _because_ the shell broke.
4. Terminates **only the process tree the script spawned** via `trap … EXIT`, and deletes the sandbox.

**Repository safety (#801):** both phases serve a disposable `mktemp -d` sandbox (a copy of `src/`, `shared/` and the root configs, with `node_modules`/`public` linked), so **your checkout is never written to** — `src/main.tsx` is only ever read. This is deliberately structural rather than trap-based: no trap runs on `SIGKILL` or on the hard kill Vitest/CI issue at timeout. The earlier in-place edit could survive such a kill and strand the throw in your tree, after which every later run failed with a misleading `healthy baseline is RED`. If you still have such a leftover, the gate now says so and points at `git checkout -- src/main.tsx`.

It **is** wired into per-PR CI as the `Verify CI shell gate` step in `build-and-test` (after unit tests, while `:5173` is still free). Require a free `:5173` before running locally (the script refuses to steal a foreign Vite). Prefer Git Bash on Windows.

## Storybook empty-suite guard — `verify:storybook-empty-suite` (#749 / #707)

```bash
npm run verify:storybook-empty-suite
# also: npm run verify -- --only CI-27
```

**What it asserts:** Vitest’s collected Storybook test count (`numTotalTests` from the JSON reporter) — **not** “the suite exited 0”. An empty suite and a full suite can both exit 0; only the count distinguishes them.

**Two modes:**

| Mode               | When                                                                                                                                        | Pass means                                                                                                                                               |
| ------------------ | ------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **count**          | Storybook project is registered (typical CI / space-free path)                                                                              | Healthy collected count > 0, then a sabotage that empties the `stories` glob must be detected (exit 1). Unparseable output / no-op sabotage → exit **2** |
| **announced-skip** | Spaced checkout path (local) — W-05 / `#748` omits the Storybook project and prints `[vitest.workspace] Skipping Storybook project (#707)…` | Skip warning **and** project unregistered. That is deliberate, not silent collapse                                                                       |

**Deliberately skipped vs silently collected nothing:** announced-skip requires the `#707` warning prefix **and** an unregistered project. A registered project that collected zero tests is a **failure** (exit 1), not a skip. W-05’s path-conditional skip is the announced case; this guard fails closed on the silent case.

**W-13:** under `CI` or `GITHUB_ACTIONS`, any presence of `BB_VITEST_PATH_HAS_SPACE` (including `=0` or `=1`) is refused with exit 1. The local override remains valid when those CI markers are unset.

**Repository safety (#815):** `.storybook/main.ts` is a **tracked** file, and the guard used to patch it in place and restore it afterwards. It no longer does: a disposable sandbox (copy of `src/`, `shared/`, `.storybook/` and the root configs, with `public/` linked) is built before either phase, and **both phases run there** — so, as in the shell gate (#801), the only difference between them is still the patched `stories:` glob, and your checkout's files are only ever read. Restoring could not be the safety mechanism: no `finally` and no signal handler runs on `SIGKILL` (or on the hard kill Vitest/CI issue at timeout), so a hard-killed run left a modified tracked file behind.

**Why the sandbox is `.bb-guard-sandbox-*` inside the checkout, not `/tmp`:** Vite serves files only from its workspace root, which it derives from the nearest `package.json` (`searchForWorkspaceRoot`). From `/tmp` that root is the sandbox itself, so the checkout's `node_modules` is off-limits and Storybook's own setup file cannot be fetched — CI measured every story file failing to import with `Failed to fetch dynamically imported module: …/node_modules/@storybook/experimental-addon-test/dist/vitest-plugin/setup-file.mjs` and a `healthy=0` verdict. Nesting the sandbox fixes that, and it also makes path space-ness match the checkout by construction (#707). The sandbox therefore carries **no `package.json` of its own** (one would make it the workspace root again) and **no `node_modules` link** (Node already resolves up into the checkout's).

The directory is **asserted ignored by git** (`git check-ignore`) before anything is written into it — the guard refuses to run otherwise — so `git status`, the index and every tracked file are untouched, which is the invariant #815 is about. It is also ignored by ESLint and by the Vitest unit project, so a sandbox stranded by a hard kill cannot break a later command; delete it at leisure.

**Wiring:** parity step **CI-27** (`required: true`, `skipIf: () => null` — unlike CI-09, it still runs on a spaced path), `build-and-test` step after `Run tests`, and `scripts/ci-required-steps.json`.

**Declared gap (§15.3.3):** on a spaced path the guard runs in announced-skip mode, so the **count assertion never executes locally**. CI (space-free) is the only place the primary assertion runs — which is why W-13 exists.

See also the executable guard registry: [`docs/ops/guards.md`](guards.md).

## Legacy fossils (quarantined)

Previous-generation specs live under `cypress/e2e/legacy/` and are **excluded** from the default `specPattern` (`cypress/e2e/*.cy.{ts,js}`). Run them explicitly with:

```bash
npm run test:e2e:legacy
```

They are not part of `test:e2e:ci`, `test:e2e:ci:flows`, or any required CI job. Do not “fix” fossils in #671 — quarantine only. That rule forbids repairing a fossil to make it pass; it does not forbid removing a single fossil whose feature never shipped in the shape it tests.

**Inventory:** `cypress/e2e/legacy/k2InstantQuiz.cy.js` is a **#623 keeper** among the quarantined tree — do not bulk-delete it when touching the old suite.

**Removed fossils:**

- `cypress/e2e/legacy/classRoster.cy.ts` — its data assertions checked the `cy.intercept` bodies the same file defined, and every UI assertion was gated on a `data-cy` selector the product never renders. It stubbed `/api/teacher/classes` and `/api/classes`; the teacher classes page calls `/api/teacher/courses` (`src/pages/TeacherClasses.tsx`). Coverage for that page needs a new spec against the seeded stack, not a repair of this one.
- `cypress/support/index.js` — defined the accessibility and performance custom commands that only `classRoster.cy.ts` called. `supportFile` is `cypress/support/e2e.ts`, which never imported it, so neither command was ever registered at runtime.

### Accessibility and performance are not asserted by any Cypress suite

No runnable Cypress spec runs an automated accessibility audit (axe / WCAG rules) or enforces a page-load performance budget. Some specs check one specific behaviour — for example keyboard operation in `pathways-consent.cy.ts` — but nothing audits a page. `cypress-axe` is still declared in `devDependencies` and imported by nothing; the support entry `cypress/support/e2e.ts` loads only `./commands` and `cypress-real-events`.

The fossil `classRoster.cy.ts` used to call `checkAccessibility` and `checkPerformance` behind `typeof cy.… === "function"` guards. Those commands were defined only in a Cypress 9-era default support file that `supportFile` never pointed at, so every guard was false and each call site logged a "ready for activation" line instead of checking anything. That never-loaded file and the dead guards have been removed. The removed performance command subtracted event start from event end (handler duration, not time-to-load) and treated a missing paint entry as `0`, so it could not fail — do not restore it as a budget. Real coverage needs a spec in the default `specPattern`, baselined against a live stack first.

## Cold route transfer budgets (#906)

The production Vite build measures deduplicated JavaScript and CSS at gzip level 9. It follows static dependencies of the entry, the unconditional bootstrap imports, and each route. A selected game, images, alternate locales and later navigation are outside these figures. These are local artifact sizes, not live timing or server encoding. Before splitting routes on `b6353549`, startup and student login both required **849.8 KiB** (870,144 bytes across nine assets in the clean production manifest).

| Cold visit                               | Measured KiB | Budget KiB |
| ---------------------------------------- | -----------: | ---------: |
| Startup                                  |        348.5 |        390 |
| Landing                                  |        372.1 |        410 |
| Student login                            |        354.5 |        400 |
| Class login                              |        357.2 |        400 |
| Teacher login                            |        351.6 |        400 |
| Student activity before selecting a game |        400.7 |        455 |

`src/build/routeBudgets.mjs` fails the build for an oversized visit or a teacher/facilitator screen or unselected game in these graphs. After building, CI also opens each public entry and the playable demo in fresh Chromium sessions at 100 ms latency and 200 KB/s download, then blocks a route chunk and verifies that Reload restores the page. Run `node scripts/verify-built-routes.mjs` after `npm run build` with Playwright Chromium installed. The homepage loads the playable Qubit Cove island after first paint, including when the external font service is blocked. Its full-screen link, `/try?game=qubit_cove`, also loads only Qubit Cove. Choosing grades 3–5 shows Tank Trek’s briefing; Start Mission loads the maze. Both `/try` and `/try?band=g3_5` retain their Tank Trek demos. The separate deployment footprint check still covers the entire distribution, including static game assets.

## Scripts cheat sheet

| Script                                 | Purpose                                                                    |
| -------------------------------------- | -------------------------------------------------------------------------- |
| `npm run test:e2e:ci`                  | Per-PR shell smoke only (`smoke.cy.ts`)                                    |
| `npm run test:e2e:ci:flows`            | Bounded real-flow subset used by the `e2e-flows` job                       |
| `npm run test:e2e:legacy`              | Quarantined fossils under `cypress/e2e/legacy/`                            |
| `npm run test:e2e:staging`             | Staging smokes (need env)                                                  |
| `npm run test:e2e`                     | Default `specPattern` suite (rebuilt specs; not fossils)                   |
| `npm run verify:ci-gate`               | Shell sabotage proof (also run in `build-and-test`)                        |
| `npm run verify:storybook-empty-suite` | Storybook collected-count / announced-skip guard (#749)                    |
| `npm run e2e:seed`                     | Deterministic E2E fixtures (requires non-prod / test-named `DATABASE_URL`) |
