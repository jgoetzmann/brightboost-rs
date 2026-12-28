<!-- title: Patch (part 3 of 4): serve writes, sign-in and jobs from Rust -->
<!-- labels: architecture -->

Part of the tracking issue. Starts when part 2's gate has passed. Each group passes its gate before the next.

- [ ] Migrations: adopt the live schema, one tree, refuse to start on a mismatch
- [ ] Progress and avatars, with the 8 GET endpoints that write
- [ ] Courses, assignments, benchmarks, professional development
- [ ] Creations and Great Work machines, verified by the Rust engine
- [ ] Pathways
- [ ] Mail, Slack, analytics, donations sync, tested against a local recorder
- [ ] Sign-in, class login, home access, accounts
- [ ] `cargo bright seed`, `backfill`, `ledger check`

**Gate**

- [ ] Responses and every changed row identical to Node, on two databases cloned from one template
- [ ] 100,000 concurrent completions, no wrong ledger, no deadlock
- [ ] A stranger is refused on every endpoint, tested per route
- [ ] The migration check passes on a database Prisma built, adopts one with no ledger, and refuses one drifted on purpose
- [ ] Reward write CPU at least 25× lower than Node
- [ ] Tokens from either server accepted by the other

**Undo:** set the group to `node`. Both servers write the same rows.

**At port-back:** whether production has a `_prisma_migrations` table, and what happens to orphaned progress rows.
