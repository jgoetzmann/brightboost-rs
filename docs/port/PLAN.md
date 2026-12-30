> **Canonical for:** the Rust port: scope, the four steps, their gates.
> Last verified against code: 2026-12-30, upstream `f3d473c`.

# Port plan

Replace Bright Boost's TypeScript backend and shared game logic with Rust, prove at each step that nothing a
user can see changed, and hand upstream four pieces it can take one at a time.

[EVIDENCE.md](EVIDENCE.md) has the measurements, [HANDBOOK.md](HANDBOOK.md) how each step is ported over and the
record signed when the port is done, [UPSTREAM.md](UPSTREAM.md) where each upstream issue goes.

## Scope

| Moves to Rust                                           | Stays TypeScript                           |
| ------------------------------------------------------- | ------------------------------------------ |
| 164 endpoints (18,816 lines in `backend/`)              | The React client (118,524 lines in `src/`) |
| `shared/` (2,808 lines: Great Work engine, progression) | Game rendering, locales, the Unity build   |
| Seed, backfills, migrations, deploy checks              | Cypress specs, which become a parity check |

The client is not rewritten. It renders React in four languages; Rust would slow its authors
down and buy no speed. So most of the repository stays TypeScript: 5.9 MB of it, beside 2.0 MB of Rust. Before
the port the Node backend was 1.5 of 7.3 MB, half of that its tests.

**Decided against: types for the client generated from the server** (`ts-rs`), which this page once promised. About
150 answers are declared inside their handler and would have to move, and no user would see a difference. The types
were to make a check fail when an answer changes. The `corpus` job does that: on each pull request it compares the
server's answers with those of the last Node server.

**Not ported: `src/lambda`,** 13 older AWS handlers. Upstream's deployment page calls them no longer the production
path, and nothing in this repository builds or deploys them. Whether they can go is upstream's to say.

**Same database, same API, same tokens.** No step needs a schema change or a new client, and a student logged
in on Node stays logged in on Rust. That is what makes each step reversible.

## Proved locally

The fork has no secrets, no staging and no production access, and needs none. Every gate below runs on one
laptop or in CI that makes its own database. `cargo bright local` starts Postgres and the server with generated
keys and seeded data; mail, Slack and analytics go to a local recorder instead of a real service.

**What local tests cannot show**, each checked when upstream takes the step, by someone with access: production's
data, its distance to the database, and its real traffic. HANDBOOK.md lists them. Until then the port is proved
against the code, not against production, and nobody should say otherwise.

## Targets

40× is a gate only where the evidence says it can be met.

| Gate                          | Holds                                                                             |
| ----------------------------- | --------------------------------------------------------------------------------- |
| Engine, native                | at least 40× the TypeScript on every bench case                                   |
| Read, CPU per request         | at least 15× lower than Node on the same runner; four trivial ones less, below    |
| Reward write, CPU per request | at least 25× lower                                                                |
| Statements per request        | at most the number `routes.toml` records, never raised without a reason in the PR |
| p50 latency                   | never worse than Node, at 0, 1 and 5 ms to the database                           |
| Ready after start             | under 1 s, migration check included                                               |

`/`, `/health`, `/api/ready` and `/api/donations/progress` do next to nothing on either server. What they cost is mostly
the kernel's work for a request and an answer, which no language saves. Each has a gate of its own in `parity.yml`, 7×
to 9×.

Pull requests check statement counts, which are exact. The timed gates run nightly with both servers on one
runner, since times on shared runners are too noisy to block a merge.

## Layout

```
crates/engine    Great Work. Pure: no clock, I/O, threads, randomness or hash order
crates/shared    progression and reward arithmetic, pure
crates/server    axum: middleware, routes, sqlx, `release` (migrate, then serve)
crates/parity    replays one corpus against two servers, diffs responses, then rows
crates/scans     repository rules as tests (secrets page, route ledger, docs)
crates/tools     `cargo bright`: seed, backfill, sync, verify
migrations       the schema: released files, and schema.txt, what they add up to
seed             the curriculum and the demo accounts, as JSON
src/shared       the client's own copy of the engine and the progression rules
port/routes.toml every endpoint: step, statement count, upstream file and its blob hash
```

`src/` stays where it is. Moving it to `apps/web` would match JackiOh, but upstream lands about 17 commits a
month, mostly there, and each would conflict.

Stack and conventions are JackiOh's: edition 2024, one pinned toolchain, axum 0.8, sqlx 0.9, `jsonwebtoken` on
`aws_lc_rs`, `#[expect]` with a reason and never `#[allow]`, named constants, each crate's `README.md` as its
contract. Two differences, both from evidence:

- **`sqlx::query!`, checked against the schema at compile time.** Untyped SQL compiled in the spike and then
  returned 500 on real rows.
- **No fake database.** 47 of upstream's 57 HTTP test files mock Prisma, so they cannot judge a port. Tests
  here run on a real Postgres, cloned from a template for each test.

## Step 1: foundation and engine

**Lands:** the workspace, CI, `CLAUDE.md` contract, `crates/{engine,shared,parity,scans,tools}`, `routes.toml`.
**Users see:** nothing.

- Port the engine and its validator, from `spike/engine`, and `shared/progression`.
- Turn the spike's parity scripts into `crates/parity`. Record a corpus for all 164 endpoints: every role,
  every authentication failure, every error branch, invalid bodies.
- **The client keeps its TypeScript engine.** Compiled for the browser, the Rust engine met its 60 KB budget, but the
  site's security policy refuses it and a player would not feel the gain ([EVIDENCE.md](EVIDENCE.md)). The differential
  test keeps the two engines identical.

**Gate:** goldens and 10,000 generated machines byte-identical, every planted bug caught, 40× native, the
corpus green Node against Node (which proves the corpus is deterministic).
**Undo:** delete the directories. Nothing calls them.

## Step 2: reads

**Lands:** `crates/server` with the whole middleware stack and the 77 GET endpoints that only read.
**Users see:** the same pages, somewhat faster.

- Rust takes the public port and passes every request it does not own to Node untouched. A route goes
  back to Node by naming it in the setting `NODE_ROUTES`.
- 8 GET routes write on first use, so they wait for Step 3: `/user/xp`, `/avatar/me`,
  `/experiments/:slug/variant`, `/pathways/gamification/me` with its `/daily-goals` and `/level`,
  `/pathways/onboarding/me`, `/pathways/facilitator/learners/:userId/gamification`.
- A rate-limit bucket moves with all its routes at once. Split across two processes, it would allow double.
- Fold the session check into each route's first statement. 5 ms from the database, that alone halves the
  latency of three of the four measured reads.

**Gate:** corpus identical in status, headers and bytes. Then an hour of generated classroom traffic
sent to both servers and compared, with no unexplained difference.
**Undo:** name the routes in `NODE_ROUTES`. No data changed.

## Step 3: writes, sign-in, jobs

**Lands:** the other 87 endpoints, mail, Slack, PostHog, donations sync, seed, backfills, migrations.
**Users see:** nothing, except the bug fixes listed below.

- Port in this order, each group past its gate before the next: progress and avatars, courses and
  assignments, creations and Great Work machines, Pathways, sign-in and accounts last.
- Keep the lock order: the `Progress` claim, then the `Avatar` row, then abilities (#877, #878). **Read the level
  count only after the lock is held**, or a second completion counts from a stale snapshot.
- Adopt the migrations: `release` checks that the live schema matches the baseline, records the 20 existing
  migrations as applied, and refuses to start on any mismatch. The two identical trees become one.
- Change no schema in this step and leave `_prisma_migrations` alone, so Node can still start if a group moves back.
- Each write is compared on two databases cloned from one template:
  responses first, then every changed row.

**Gate:** corpus and row comparison identical, 100,000 concurrent completions with no wrong ledger, and
the migration check accepting a database Prisma built, adopting one with no ledger, and refusing one drifted on
purpose.
**Undo:** name the group in `NODE_ROUTES`. Both servers write the same rows, so there is nothing to convert.

## Step 4: cutover

**Lands:** removal of `backend/`, Prisma and the proxy; `shared/` becomes the client's `src/shared`; one image; the final CI and docs.
**Users see:** nothing.

- Pass every gate once more with every route on Rust and Node stopped. Then remove Node.
- Tag the last commit that has Node `node-final`, so parity can always be run again.
- Move the last tests, trim the docs, sign the completion record in [HANDBOOK.md](HANDBOOK.md).

**Gate:** the definition of done in HANDBOOK.md, every line with a link.
**Undo:** until Node is removed, one setting. Afterward, commit `78ffae6`, the last with Node. The schema only
gains columns, so that commit keeps working.

## Behavior that is easy to get wrong

Each gets a corpus case before its route is ported.

| Area             | Must match                                                                                                                                  |
| ---------------- | ------------------------------------------------------------------------------------------------------------------------------------------- |
| Ids and times    | Prisma makes `cuid()` ids and `updatedAt` in the client, not the database. Times are UTC with exactly 3 decimals and `Z`                    |
| Numbers and text | `1.0` prints as `1`; `Math.round` rounds halves up, Rust away from zero; lengths count UTF-16 units; `localeCompare` ordering in benchmarks |
| Local time       | Weekly progress and student stats use the server's local day                                                                                |
| JSON             | Omitted is not `null`; key order; Zod's error bodies are part of the API                                                                    |
| Routing          | Express ignores case and a trailing slash; repeated query parameters keep the last                                                          |
| Headers          | Helmet's set, `RateLimit-*`, weak ETags, CORS echo, gzip from 1 KB                                                                          |
| Limits           | 17 separate limiters, one trusted proxy hop, 50 KB bodies                                                                                   |
| Sign-in          | `$2a$10$` hashes, HS256 claims `{id, role, auth, sv}`, 7 days, session version checked on every request                                     |
| Development shim | `mock-token-for-mvp` and `ALLOW_DEV_ROLE_HEADER` are compiled out of release builds                                                         |

**Bugs are ported first, then fixed.** A port that also fixes things cannot be compared. Deliberate changes are
listed in `port/differences.md` with a test each. [UPSTREAM.md](UPSTREAM.md) says what became of each upstream issue.

## Database connection

Use a session connection (port 5432), not the transaction pooler (port 6543). If only that pooler has enough
connections, end `DATABASE_URL` with `pgbouncer=true`. Rust then sends each statement in a transaction of its own, which
is safe on any pooler and takes four trips to the database instead of one; Prisma takes about six. Without the
parameter both servers need a pooler that keeps track of named statements: on one that does not, both answer some
requests with 500 ("prepared statement … already exists").

## CI

| Job on every pull request                           | Budget |
| --------------------------------------------------- | ------ |
| `rust`: format, clippy, tests, scans                | 8 min  |
| `web`: typecheck, lint, tests, bundle budget        | 5 min  |
| `parity`: the corpus on real Postgres, both servers | 5 min  |
| `e2e`: the Cypress specs against the release binary | 5 min  |

- Today: 17.4 runner-minutes, 9.4 wall. Target: under 8 wall, with jobs skipped when a change cannot affect
  them, superseded runs canceled, and dependencies installed once.
- Nightly: the timed gates, more generated machines, dependency and secret audits, a planted-bug run.
- Actions pinned by commit, read-only token by default, `deny.toml` for licenses and advisories.
- A check counts once it has been seen to fail: each guard ships with the planted bug that proves it.

## Docs

Before: 16,796 lines in 222 files, with 22.9 KB of agent rules across 13 of them. The rule is one page per topic, and a
fact a test can hold is a test.

| Before                                                           | Now                                                           |
| ---------------------------------------------------------------- | ------------------------------------------------------------- |
| `docs/agents/**`, `CLAUDE.md`, `AGENTS.md`, adapters and stubs   | One `CLAUDE.md`; `AGENTS.md` points to it                     |
| `prompts/` (79 files), `docs/{audits,spikes,repro,azure}`        | Deleted; git keeps them                                       |
| `docs/api-endpoints.md`, architecture notes                      | [docs/api.md](../api.md), generated; each crate's `README.md` |
| `docs/{staging,staging-smoke,pre-launch-smoke-test,ci,ops}`      | One runbook, [docs/ops/runbook.md](../ops/runbook.md)         |
| Pilot, facilitator, i18n, accessibility, internship, game design | Kept: people outside engineering use them                     |

## Upstream while this runs

Merge upstream every week. `cargo bright sync <commit>` compares each ported route's source with the hash in
`routes.toml` and fails when upstream changed it, naming the route to port again.

## Needs a person

| What                                                                                                   | Before                |
| ------------------------------------------------------------------------------------------------------ | --------------------- |
| Create the fork, turn on Issues and Actions, install the Claude GitHub App                             | anything              |
| Settle the license: `package.json` says ISC, #998 proposes MIT                                         | Step 1                |
| At port-back: say which Railway project is production (#859), and measure its distance to the database | upstream takes Step 2 |
| At port-back: confirm production has a `_prisma_migrations` table (#650)                               | upstream takes Step 3 |
| Approve each port-back: #940 allows exploration and one prototype, not a migration                     | each upstream PR      |
