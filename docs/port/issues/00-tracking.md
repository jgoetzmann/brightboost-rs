<!-- title: Tracking: port Bright Boost's backend and game logic to Rust -->
<!-- labels: tracking, architecture -->

Replace the TypeScript backend and shared game logic with Rust, prove at every step that nothing a user can see
changed, and hand upstream four pieces it can take one at a time. The React client stays TypeScript.

**Read first:** [the plan](docs/port/PLAN.md), [the measurements](docs/port/EVIDENCE.md), [how each step is ported
over](docs/port/HANDBOOK.md), [where every upstream issue goes](docs/port/UPSTREAM.md).

## Steps

- [ ] **1. Foundation and engine.** Workspace, CI, parity harness, the Great Work engine. Users see nothing.
- [ ] **2. Reads.** 77 endpoints behind a Rust front that passes the rest to Node.
- [ ] **3. Writes, sign-in, jobs.** The other 87 endpoints, seed, migrations.
- [ ] **4. Cutover.** Node, Prisma and the proxy go; CI and docs reach their final shape.

Each step has its own issue. A step starts when the one before it has passed its gate, and each can be undone
without a data conversion.

## The 40× goal

Measured on 8 endpoints and the engine, after their answers matched Node's byte for byte.

|                                    | Result                                                             |
| ---------------------------------- | ------------------------------------------------------------------ |
| Engine                             | **53× to 200×**                                                    |
| A read that needs no database trip | **40× to 45×** throughput, at the price of slower token revocation |
| Other reads                        | 10× to 18× throughput, 19× to 32× less CPU                         |
| Reward write                       | 9× faster, 29× to 32× less CPU                                     |
| Login                              | 1.2×: the time is the password hash                                |

A read that asks Postgres one question cannot pass 21× to 37×, even with the database on the same machine and in any
language. At 5 ms from the database the limit is 1.4× to 3.8×, and Rust already reaches 96% or more of it.

## Everything here is proved locally

No secrets, no staging, no production access. Each gate runs on one machine or in CI that makes its own database.
Production's data, traffic and distance to its database are checked when upstream takes a step.

## Needs a person

- [ ] License settled: `package.json` says ISC, an open upstream pull request says MIT
- [ ] A second person to build it and fix a planted bug from the docs alone
- [ ] Upstream's decision before each port-back. Its spike issue allows a prototype, not a migration

## Done when

Every line of the definition of done in `docs/port/HANDBOOK.md` has a link.
