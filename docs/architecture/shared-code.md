> **Canonical for:** rules that both the client and the server have. Last verified against code: 2026-12-29.

# Shared code

Some rules must give the same result in the browser and on the server: the server runs a learner's machine again before
it pays for it. They are written twice, in TypeScript for the client and in Rust for the server, and tests hold the two
together.

| Rule                                        | Client                        | Server                                           | Held equal by                                                                                                                                          |
| ------------------------------------------- | ----------------------------- | ------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------ |
| The Great Work engine and its validator     | `src/shared/greatwork-engine` | [`crates/engine`](../../crates/engine/README.md) | The same goldens in Rust, in Node and in Chromium (`crates/engine/tests/goldens.tsv`); `node crates/engine/oracle/run.mjs` compares generated machines |
| Which activities count toward the STEM sets | `src/shared/progression`      | [`crates/shared`](../../crates/shared/README.md) | `src/constants/__tests__/stemSetIdsSeedParity.test.ts` with the content of the seed, and the oracle                                                    |

The client has no Rust engine: compiled for the browser it fits, but the site's security policy refuses it
([the measurements](../port/EVIDENCE.md)).

## To change a rule

1. Change both, and write the golden anew ([crates/engine](../../crates/engine/README.md)). The pull request says why.
2. `npm run test:engine`, `cargo test -p brightboost-engine -p brightboost-shared` and
   `node crates/engine/oracle/run.mjs` pass.

Import it as `@shared/…`. It is pure: no clock, no randomness, no page and no Node, and nothing newer than ES2019.
`src/shared/tsconfig.json` makes `npm run typecheck` refuse the rest.

## To add one

Only when client and server must agree to the last digit. A list or a schema that both only happen to have is data: write
it once in Rust or in `seed/`, and let a test of the client read that file.

What the server answers is such data: `src/types/api.ts` has the type of every endpoint, written from the server's code
([crates/server](../../crates/server/README.md)). `useApi()` finds it by the path; a `fetch()` names it,
`Answers["GET /api/modules"]`. Never describe an answer by hand.
