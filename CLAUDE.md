> **Canonical for:** the rules every agent and contributor follows here.
> Last verified against code: 2026-12-30.

# Bright Boost: instructions for every agent

Bright Boost is a STEM learning platform for K-8 classrooms and teen Pathways, in English, Spanish, Vietnamese
and Chinese. The users are children: privacy and correct progress come before speed.

## Where things are

- `port/routes.toml`: every endpoint, who may call it, its limits and its statement budget. `docs/port/PLAN.md`: the
  current step.
- Each crate's `README.md` is its contract. Read it before changing the crate.
- `docs/repository-secrets.md`: read it before asking for a secret.
- `src/locales/{en,es,vi,zh-CN}/{common,pathways}.json`: all user-facing text. `docs/i18n.md` explains it.
- `docs/internship-program/OPERATING_STANDARD.md`: read it before planning or changing a contributor program.

## Rules

1. A task is done when a test that failed before it passes after it.
2. **Parity first.** Port what Node does, bugs included. A deliberate change goes in `port/differences.md` with
   its test, in its own pull request.
3. `crates/engine` and `crates/shared` are pure: no clock, I/O, environment, threads, randomness or hash-ordered
   collection.
4. SQL goes through `sqlx::query!`. Tests run on real Postgres; there is no fake.
5. Lock order is `Progress`, then `Avatar`, then abilities. Counts that decide a reward are read after the lock.
6. Identity comes from the verified token, never from a body, path or header. Routes deny by default, and a new
   route starts with the test that a stranger is refused.
7. Never commit a secret, a real person's data or an `.env` file. Student data never goes to a log.
8. Migrations only add, and a released file never changes.
9. Every number is a named constant beside its reason. Suppress a lint with `#[expect(…, reason = "…")]` only.
10. User-facing text is a key in all four locales, never a literal.
11. A new check ships with the planted bug that proves it can fail.
12. Raise a statement or size budget only with the reason in the pull request.
13. Performance claims come with the command, the commit and the raw numbers.
14. One page per topic. If a test can hold a fact, write the test instead of the page.

## Commands

| Do                              | Run                                                                            |
| ------------------------------- | ------------------------------------------------------------------------------ |
| Check what you changed          | `cargo bright check`                                                           |
| Rust, everything                | `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` |
| Compare with Node               | `cargo bright parity [route]`                                                  |
| Client                          | `npm run typecheck`, `npm run lint`, `npm test`                                |
| Upstream changes since the port | `cargo bright sync <commit>`; without one it says how to get upstream's newest |

## Pull requests

One change each, titled for what it does. The body says what changed, the commands you ran with their output,
and what could break. Agents open drafts; a person merges.
