> **Canonical for:** what happens to each open upstream issue and pull request.
> Last verified against code: 2026-12-28, upstream `f3d473c`.

# Upstream issues

A fork starts with no issues, so this one starts clear. This page places all 74 items open upstream today: 66
issues and 8 pull requests. **None was closed or changed.** They belong to the organization, and an upstream
issue closes only when its fix reaches upstream.

| Settled by the port | Needs a person | Stays upstream | Total |
| ------------------- | -------------- | -------------- | ----- |
| 27                  | 5              | 42             | 74    |

## Step 1: foundation and engine

| Item                                                                     |                                                                                           | How the port settles it                                                             |
| ------------------------------------------------------------------------ | ----------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------- |
| [#709](https://github.com/Bright-Bots-Initiative/brightboost/issues/709) | testing: decide essential auto-run suites and how we split CI as infra grows              | The CI split in PLAN.md is the proposal                                             |
| [#720](https://github.com/Bright-Bots-Initiative/brightboost/issues/720) | feat(The Great Work): R1 — deterministic simulation engine                                | The TypeScript engine exists; `crates/engine` is its port, held to the same goldens |
| [#739](https://github.com/Bright-Bots-Initiative/brightboost/issues/739) | tracking(release integrity): make our checks actually check                               | Rule 11 of the contract: every check ships with the planted bug that proves it      |
| [#765](https://github.com/Bright-Bots-Initiative/brightboost/issues/765) | ci: put format:check in required path or document hook sufficiency (OQ-10)                | `fmt --check` is in the required `rust` job; the client's formatter joins `web`     |
| [#776](https://github.com/Bright-Bots-Initiative/brightboost/issues/776) | ci: split Storybook Vitest browser project off every-PR npm test                          | Storybook runs nightly, not on every pull request                                   |
| [#908](https://github.com/Bright-Bots-Initiative/brightboost/issues/908) | [Audit OPS-03] Define compressed entry/route budgets separately from deployment footprint | The bundle budget                                                                   |
| [#940](https://github.com/Bright-Bots-Initiative/brightboost/issues/940) | spike: evaluate Rust simulation and backend options with a bounded pilot                  | Answered by EVIDENCE.md. Its owner decides whether to close it                      |
| [#982](https://github.com/Bright-Bots-Initiative/brightboost/issues/982) | fix(build): add compressed entry, locale and chunk budgets to the bundle check            | Taken as is if upstream merges it; otherwise the same budgets in `web`              |

## Step 2: reads

| Item                                                                     |                                                                                      | How the port settles it                                                                 |
| ------------------------------------------------------------------------ | ------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------- |
| [#882](https://github.com/Bright-Bots-Initiative/brightboost/issues/882) | [Audit DEP-02] Prevent mapped IPv4 clients sharing a rate-limit bucket (conditional) | Fixed: the limiter keys a mapped address by its IPv4 address, see `port/differences.md` |
| [#893](https://github.com/Bright-Bots-Initiative/brightboost/issues/893) | [Audit OPS-01] The health endpoint does not establish database readiness             | `/api/ready` is ported and becomes the deploy check                                     |
| [#985](https://github.com/Bright-Bots-Initiative/brightboost/issues/985) | fix(security): give IPv4-mapped clients their own rate-limit buckets                 | Same fix, arrives by sync if merged first                                               |

## Step 3: writes, sign-in, jobs

| Item                                                                     |                                                                                                                | How the port settles it                                                                                           |
| ------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------- |
| [#650](https://github.com/Bright-Bots-Initiative/brightboost/issues/650) | [Migration] Complete #646 prod reconciliation + revisit predeploy hard-fail                                    | `release` adopts the live schema and refuses to start on a mismatch. A person must first check production's table |
| [#722](https://github.com/Bright-Bots-Initiative/brightboost/issues/722) | feat(The Great Work): R1 — Creation persistence + server-authoritative scoring                                 | Great Work saves are verified on the server by the Rust engine                                                    |
| [#831](https://github.com/Bright-Bots-Initiative/brightboost/issues/831) | safety(seed): wipe list is FK-incomplete — ~20 non-cascading FKs to User can block it on any lived-in database | The seed is rewritten; its wipe follows foreign keys instead of a list                                            |
| [#850](https://github.com/Bright-Bots-Initiative/brightboost/issues/850) | test(db): live-Postgres concurrency verification for the completion claim + personal-best transaction          | The gate is 100,000 concurrent completions; the spike ran about 18,000 with no wrong ledger                       |
| [#876](https://github.com/Bright-Bots-Initiative/brightboost/issues/876) | [Audit PROG-01] Checkpoints can manufacture completion and bypass specialty prerequisites                      | Fixed upstream before `f3d473c`, and ported with its cases. Left: #918, and checks of a result per game           |
| [#918](https://github.com/Bright-Bots-Initiative/brightboost/issues/918) | chore(db): add the Progress → Activity foreign key after data cleanup (follow-up to #876)                      | Separate migration, after a person decides what happens to orphaned rows                                          |

## Step 4: cutover

| Item                                                                     |                                                                                                                    | How the port settles it                                      |
| ------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------ |
| [#764](https://github.com/Bright-Bots-Initiative/brightboost/issues/764) | ci(guard): make shared, Railway, and backend container builds explicit                                             | One explicit image replaces the container builds this guards |
| [#766](https://github.com/Bright-Bots-Initiative/brightboost/issues/766) | chore(ci): wire or delete orphaned scripts/check-todos.sh                                                          | The script goes with the old CI                              |
| [#767](https://github.com/Bright-Bots-Initiative/brightboost/issues/767) | test(backend): add test script for installed vitest (OQ-06)                                                        | Backend tests are `cargo test`                               |
| [#783](https://github.com/Bright-Bots-Initiative/brightboost/issues/783) | ci(guard): make the guard registry self-checking (enforce W-16)                                                    | `crates/scans` replaces the registry                         |
| [#817](https://github.com/Bright-Bots-Initiative/brightboost/issues/817) | safety(test): residual real-tree write paths in the sandboxed CI shell gate (node_modules/.vite, public/, $TMPDIR) | The shell gate it hardens is replaced                        |
| [#910](https://github.com/Bright-Bots-Initiative/brightboost/issues/910) | [Audit DEP-04] Separate runtime dependency maintenance from build-tool debt                                        | The server's Node dependencies are gone; the client's remain |
| [#911](https://github.com/Bright-Bots-Initiative/brightboost/issues/911) | [Audit OPS-04] Extend the deployment verifier with readiness, asset and rendered-route checks                      | `cargo bright verify`                                        |
| [#972](https://github.com/Bright-Bots-Initiative/brightboost/issues/972) | chore(ci): wire or delete orphaned scripts/check-todos.sh                                                          | Same script                                                  |
| [#984](https://github.com/Bright-Bots-Initiative/brightboost/issues/984) | ci(guard): make the guard registry self-checking (enforce W-16)                                                    | Same                                                         |
| [#986](https://github.com/Bright-Bots-Initiative/brightboost/issues/986) | chore(backend): remove duplicate backend vitest install; root unit project owns backend tests                      | Same                                                         |

## Needs a person

| Item                                                                     |                                                                                                                              | What                                                                                                            |
| ------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------- |
| [#858](https://github.com/Bright-Bots-Initiative/brightboost/issues/858) | feat(release): BRAND_R0 foundation — env classifier, noindex, exact-SHA smoke, flag adapter, runbooks                        | Belongs to #860's owner                                                                                         |
| [#859](https://github.com/Bright-Bots-Initiative/brightboost/issues/859) | ops(railway): two Railway projects deploy every push to main — hospitable-art fails on 91e4071, glorious-friendship succeeds | Say which Railway project is production, before Step 2                                                          |
| [#860](https://github.com/Bright-Bots-Initiative/brightboost/issues/860) | tracking(BRAND_R0): external control-plane actions — staging, approval, isolation, backups, Bright Bots source               | Staging, approvals and backups are account settings                                                             |
| [#891](https://github.com/Bright-Bots-Initiative/brightboost/issues/891) | [Audit DATA-06] Database activity metrics omit unfinished sessions and many replays                                          | Ported as it is. Say what "active", "started" and "completed" should count; `port/differences.md` has the facts |
| [#998](https://github.com/Bright-Bots-Initiative/brightboost/issues/998) | chore: add MIT LICENSE file and align package.json                                                                           | Settle MIT or ISC before Step 1 lands                                                                           |

## Stays upstream

Client, content, translation and product work. The port neither fixes nor blocks it, and it arrives with the
weekly merge.

| Item                                                                     |                                                                                                                     | Note                                                      |
| ------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------- |
| [#614](https://github.com/Bright-Bots-Initiative/brightboost/issues/614) | [Architecture] Grade 3-5 experience: no dedicated track at the routing layer                                        |                                                           |
| [#625](https://github.com/Bright-Bots-Initiative/brightboost/issues/625) | Audio instruction support for K-2 (speaker on slides/quiz/briefing)                                                 |                                                           |
| [#630](https://github.com/Bright-Bots-Initiative/brightboost/issues/630) | i18n: wire the deferred Pathways component backlog (~14 components)                                                 |                                                           |
| [#632](https://github.com/Bright-Bots-Initiative/brightboost/issues/632) | i18n: localize the marketing surface (landing page + plan pages)                                                    |                                                           |
| [#635](https://github.com/Bright-Bots-Initiative/brightboost/issues/635) | 📌 START HERE — How to pick up work                                                                                 | Pinned guide                                              |
| [#636](https://github.com/Bright-Bots-Initiative/brightboost/issues/636) | Collapsible menus/panels on the demo game (declutter play area, esp. mobile)                                        |                                                           |
| [#637](https://github.com/Bright-Bots-Initiative/brightboost/issues/637) | Simplify redundant titles where the same text appears twice in a view                                               |                                                           |
| [#641](https://github.com/Bright-Bots-Initiative/brightboost/issues/641) | [Foundation] A/B testing — wire PostHog feature flags + launch variant-games experiment on /try                     |                                                           |
| [#643](https://github.com/Bright-Bots-Initiative/brightboost/issues/643) | cleanup: delete 3 orphan game components (RhymoRhymeRocket, BuddyGardenSort, LostSteps)                             | Client cleanup                                            |
| [#673](https://github.com/Bright-Bots-Initiative/brightboost/issues/673) | creative-loop: gallery remix — open a classmate's creation as a starting point                                      |                                                           |
| [#675](https://github.com/Bright-Bots-Initiative/brightboost/issues/675) | i18n: vi/zh-CN translation pass for the creative-loop surfaces                                                      |                                                           |
| [#676](https://github.com/Bright-Bots-Initiative/brightboost/issues/676) | Set 3 ("Mastery"): creation-first set — tracking issue                                                              |                                                           |
| [#678](https://github.com/Bright-Bots-Initiative/brightboost/issues/678) | i18n: vi/zh-CN human-translation pass — umbrella tracker                                                            |                                                           |
| [#682](https://github.com/Bright-Bots-Initiative/brightboost/issues/682) | gallery polish: discourage duplicate-premise challenges (differentiate, group, or prompt at create time)            |                                                           |
| [#690](https://github.com/Bright-Bots-Initiative/brightboost/issues/690) | feat: prediction-linked scoring for Move & Measure — tie the QTE target zone to the student's prediction            |                                                           |
| [#693](https://github.com/Bright-Bots-Initiative/brightboost/issues/693) | Set 3 completion experience — creation-shaped finish instead of score/stars card?                                   |                                                           |
| [#697](https://github.com/Bright-Bots-Initiative/brightboost/issues/697) | Set 3 needs its own Modules-page section + lock consumer                                                            |                                                           |
| [#704](https://github.com/Bright-Bots-Initiative/brightboost/issues/704) | feat(set3): The Great Work — creation-first machine game                                                            |                                                           |
| [#714](https://github.com/Bright-Bots-Initiative/brightboost/issues/714) | feat: 都江堰水利工坊 · Waterworks —— Differentiate the gameplay roles of 鱼嘴, 飞沙堰, and 宝瓶口                   |                                                           |
| [#717](https://github.com/Bright-Bots-Initiative/brightboost/issues/717) | feat(accessibility): implement phase-one K–2 read-aloud support                                                     |                                                           |
| [#718](https://github.com/Bright-Bots-Initiative/brightboost/issues/718) | feat(parent): add a privacy-safe learning progress experience                                                       |                                                           |
| [#721](https://github.com/Bright-Bots-Initiative/brightboost/issues/721) | feat(The Great Work): R1 — build canvas, parts tray & instruction timeline                                          |                                                           |
| [#723](https://github.com/Bright-Bots-Initiative/brightboost/issues/723) | feat(The Great Work): R1 — tutorial levels T1–T8, name pools & copy                                                 |                                                           |
| [#724](https://github.com/Bright-Bots-Initiative/brightboost/issues/724) | feat(The Great Work): R1 — Creator Studio, the core loop                                                            |                                                           |
| [#725](https://github.com/Bright-Bots-Initiative/brightboost/issues/725) | feat(The Great Work): R1 — share to group gallery + replay                                                          |                                                           |
| [#726](https://github.com/Bright-Bots-Initiative/brightboost/issues/726) | tracking(The Great Work): Release 2 — remix, advanced machinery, challenges                                         |                                                           |
| [#727](https://github.com/Bright-Bots-Initiative/brightboost/issues/727) | tracking(The Great Work): Release 3 — authored challenges, export, leaderboards                                     |                                                           |
| [#729](https://github.com/Bright-Bots-Initiative/brightboost/issues/729) | research(k2): validate instruction comprehension with early readers                                                 |                                                           |
| [#733](https://github.com/Bright-Bots-Initiative/brightboost/issues/733) | i18n: add missing Chinese translation keys                                                                          |                                                           |
| [#745](https://github.com/Bright-Bots-Initiative/brightboost/issues/745) | devx(resources): seed one deterministic printable worksheet for reproducible preview testing                        | Content seed                                              |
| [#758](https://github.com/Bright-Bots-Initiative/brightboost/issues/758) | chore(docs): review currency of facilitator-guide + homepage-v2-spec                                                | Docs currency                                             |
| [#772](https://github.com/Bright-Bots-Initiative/brightboost/issues/772) | product: define within-band 12-stage placement and progression                                                      |                                                           |
| [#794](https://github.com/Bright-Bots-Initiative/brightboost/issues/794) | analytics: no rageclick/dead-click/exception capture and 30-day replay retention — UI regressions leave no evidence | Client analytics                                          |
| [#839](https://github.com/Bright-Bots-Initiative/brightboost/issues/839) | content(quantum-quest): redesign the arcade loop as a safe uncertainty lab                                          |                                                           |
| [#840](https://github.com/Bright-Bots-Initiative/brightboost/issues/840) | feat(maze-maps): compare alternate routes with checkpoint branches                                                  |                                                           |
| [#841](https://github.com/Bright-Bots-Initiative/brightboost/issues/841) | feat(student-dashboard): add My Lab / My Creations portfolio                                                        |                                                           |
| [#843](https://github.com/Bright-Bots-Initiative/brightboost/issues/843) | a11y(games): verify accessible Safe Exploration flows                                                               |                                                           |
| [#870](https://github.com/Bright-Bots-Initiative/brightboost/issues/870) | tracking(audit): Bright Boost full-app findings — September 2026                                                    | Tracker; its backend children are above                   |
| [#909](https://github.com/Bright-Bots-Initiative/brightboost/issues/909) | [Audit DEP-03] Validate post-login destinations and upgrade the affected router                                     | Client router                                             |
| [#941](https://github.com/Bright-Bots-Initiative/brightboost/issues/941) | Biome Buddy: incorporate creator feedback on readability, animal visuals, stats, and testing                        |                                                           |
| [#979](https://github.com/Bright-Bots-Initiative/brightboost/issues/979) | bug(challenges): "Share challenge" saves Data Dash challenges as private drafts, so classmates never see them       | A live bug: fix it upstream now, do not wait for the port |
| [#983](https://github.com/Bright-Bots-Initiative/brightboost/issues/983) | feat(gallery): group same-rule challenges and nudge at create time                                                  |                                                           |
