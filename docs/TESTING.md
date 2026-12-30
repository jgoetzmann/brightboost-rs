> **Canonical for:** which test goes where, how to run it, and the guards. Last verified against code: 2026-12-29.

# Testing

`cargo bright check` runs what your change can break. A task is done when a test that failed before it passes after it.

| What you changed                 | Its test                                                               | Run it                                                            |
| -------------------------------- | ---------------------------------------------------------------------- | ----------------------------------------------------------------- |
| A component, a hook, a function  | `*.test.ts(x)` in `__tests__` beside it, with Testing Library          | `npm run test:unit -- <file>`                                     |
| The look of a component          | A story, which is opened in Chromium                                   | `npm test -- --project storybook`                                 |
| The Great Work engine            | `src/shared/greatwork-engine`, and the Rust one                        | `npm run test:engine`, `node crates/engine/oracle/run.mjs`        |
| An endpoint                      | A scenario of the corpus, and `crates/server/tests` for what it writes | `cargo test -p brightboost-server`, `cargo bright parity <route>` |
| Curriculum or demo accounts      | [seed/README.md](../seed/README.md)                                    | `cargo test -p brightboost-server seed`                           |
| Something people do across pages | `cypress/e2e`                                                          | below                                                             |
| A rule of the repository         | `crates/scans`                                                         | `cargo test -p brightboost-scans`                                 |

`cargo test` does not replay the corpus. That the server answers something else than Node did shows only in
`cargo bright parity`, or in `cargo bright check`, which runs the part that your change can break.

The client's types of the answers, `src/types/api.ts`, are written by a test from the server's code. After a change of an
answer write them anew ([crates/server](../crates/server/README.md)); `npm run typecheck` then shows what reads the old
one. `cargo bright parity --types` holds them against what the server really sent.

`npm test` runs every suite of the client, also those in Chromium: install it once with `npx playwright install chromium`.
A test of the client reads no database and no network. A test of the server gets a real Postgres and a database of its
own: from `BB_PG_URL`, or it starts one, as `cargo bright local` does.

Write what a person sees and does, not how it is built: roles and text, not class names. If chance or time decides, pass
them in.

## In a browser

The Cypress specs run against the release server with the built client, on a seeded database of their own. Its name must
have `test`, `tests` or `e2e` as a word, or the seed refuses. With a Postgres on port 5435:

```bash
export DATABASE_URL=postgresql://postgres:local@localhost:5435/brightboost_e2e
export E2E_TEACHER_EMAIL=teacher@e2e.invalid E2E_TEACHER_PASSWORD=any-made-up-password
createdb --maintenance-db postgresql://postgres:local@localhost:5435/postgres brightboost_e2e

VITE_API_BASE=/api npm run build
cargo build --release --package brightboost-server
NODE_ENV=production SERVE_FRONTEND=true SESSION_SECRET=$(openssl rand -hex 32) \
  target/release/brightboost-server release   # leave it running
```

In a second terminal, with the same three variables:

```bash
npm run e2e:seed   # prints CYPRESS_LESSON_ID and CYPRESS_STUDENT_ID: export both
export CYPRESS_SWA_URL=http://localhost:3000 VITE_API_BASE=/api CYPRESS_LIVE_STACK=1
npm run test:e2e:ci && npm run test:e2e:ci:waterworks && npm run test:e2e:ci:flows
```

`npm run e2e:reset` makes the accounts anew, `npm run e2e:forget` only takes back what they finished. `npm run cy:open`
opens Cypress with its window. Specs in `cypress/e2e/legacy` test pages that are gone; nothing runs them.

Cypress takes the `Content-Security-Policy` off every page. Whether the browser allows what the pages use, and whether
the Unity games start, is the job of a script. When the client loads something from a new place, add it to
`crates/server/src/http/policy.rs` and to the script:

```bash
node scripts/verify-served-pages.mjs http://localhost:3000
```

**A spec never passes by saying nothing.** A missing setting throws (`cypress/support/requireEnv.ts`); a part that is
turned off on purpose is `this.skip()`.

No suite audits a page for accessibility or for speed by itself. The tests of single components do for some, and the
build fails when the first visit to a page loads more than `src/build/routeBudgets.mjs` allows.

## Guards

A guard is a check of the checks: it breaks something and wants to see red.

| Guard                                        | Proves that                                                                       |
| -------------------------------------------- | --------------------------------------------------------------------------------- |
| `npm run verify:ci-gate`                     | The first browser spec fails when the client does not start. Needs port 5173 free |
| `npm run verify:storybook-empty-suite`       | A Storybook suite that collects nothing is red                                    |
| `scripts/verify-type-program-membership.mjs` | The type tests are part of what `tsc` checks                                      |
| `scripts/verify-ci-step-presence.sh`         | Every command in `scripts/ci-required-steps.json` is still in its CI job          |
| `scripts/verify-pr-review-check.sh`          | The review bot reports a failed command as failed                                 |
| `npm run verify:parity-selfcheck`            | `npm run verify`, the checks of CI on your machine, can fail                      |
| `cargo bright planted`                       | The comparison of the servers reports each planted difference                     |
| `node crates/engine/oracle/mutants.mjs`      | The comparison of the engines finds each planted bug                              |

**A guard never writes to your checkout.** It breaks a copy: a `finally` or a `trap` does not run when a process is
killed, and would leave the damage behind. `scripts/lib/guard-sandbox.mjs` makes the copy from the files a guard names,
refuses `.git`, `.env*`, `.npmrc` and keys, and follows no link out of it. The copy for Storybook must be inside the
checkout, where Vite finds `node_modules`; it is called `.bb-guard-sandbox-*`, git ignores it, and you may delete one
that was left. `scripts/__tests__/guard-sandbox-isolation.test.ts` holds all of this, also while a guard is killed.

In a path with a space Storybook's tests cannot be loaded (#707). They are left out there, with a warning; in CI that
would be an error.
