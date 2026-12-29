> **Canonical for:** porting each step over to upstream, the cutover, rollback, and the completion record.
> Last verified against code: 2026-12-28, upstream `f3d473c`.

# Port-over handbook

For the person bringing a finished step to `Bright-Bots-Initiative/brightboost`, and for whoever has to undo it.
Nothing here is ported automatically: every step needs upstream's go-ahead first (#940).

## Two finish lines

**Done in the fork** is proved locally, needs no secret, and is what the port's author can sign. **Done upstream**
needs someone with Railway, Supabase and the secrets. The fork is complete at the first line; nothing on this page
lets it claim the second.

Checked only at port-back, by that person:

- [ ] The corpus passes against a restored production backup, on a scratch database.
- [ ] `release` accepts production's schema and migration table.
- [ ] The database URL, its pooler mode and its distance are known, and p50 was measured at that distance.
- [ ] Mail, Slack, analytics and donations each delivered one real message.

## Porting one step over

Each step is a series of pull requests that upstream can merge, run and revert without the next one.

1. **Freeze.** Merge upstream into the fork. `cargo bright sync` must report no ported route changed since.
2. **Prove.** Run the step's gate on that commit and copy the results into the record below. Results from an
   older commit do not count.
3. **Ask.** Open an upstream issue with the record, the cost to maintain, and the undo steps. Wait for the
   owner's decision there.
4. **Port.** Branch from upstream `main` and bring over only the paths in the table. No plan documents:
   upstream's rules keep those out, so the pull request body carries the summary.
5. **Prove again** on the upstream branch, in upstream's CI. A green fork proves the fork.
6. **Watch** for the days listed, then sign the record.

| Step | Paths upstream takes                                                                                                                         | Their deploy changes                                                                                    | Watch                    | Undo                                                  |
| ---- | -------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------- | ------------------------ | ----------------------------------------------------- |
| 1    | `Cargo.*`, `rust-toolchain.toml`, `deny.toml`, `crates/{engine,shared,parity,scans,tools}`, `port/routes.toml`, the `rust` and `parity` jobs | None                                                                                                    | None: nothing calls it   | Revert the merge                                      |
| 2    | `crates/server`, `Dockerfile`                                                                                                                | The Rust service takes the public port; Node becomes private at `NODE_UPSTREAM`                         | 7 days                   | Set the routes to `node`, or point the domain at Node |
| 3    | The rest of `crates/server`, `crates/tools`, `migrations/`                                                                                   | `release` replaces `predeploy.sh`; mail, Slack, PostHog and donation variables move to the Rust service | 14 days                  | Set the group to `node`                               |
| 4    | Removal of `backend/`, `shared/`, Prisma, `NODE_UPSTREAM`; `CLAUDE.md`; the docs trim                                                        | One service                                                                                             | 14 days before, 14 after | Redeploy the kept Node image                          |

## Cutover runbook

For upstream, by someone with access. Rehearse it locally first, start to finish, undo included. Pick a time outside school hours.

It is run on the release built from the tag `node-final`, the last commit that has both servers. A later release has no
proxy and reads neither `NODE_UPSTREAM` nor `NODE_ROUTES`: deploy one only when the 14 days after are over, and to undo
from there, deploy `node-final` again first. It finds every migration it needs already run.

**Before**

- [ ] Every line of `port/routes.toml` has said `rust` for 14 days, with no unexplained parity difference.
- [ ] A backup from today is restored to a scratch database, and the read corpus passes against it. Its id is in the record.
- [ ] The last Node image is tagged `node-final`, starts, and answers `/api/ready`.
- [ ] No migration is pending, and none that removes or renames anything is planned for 90 days.
- [ ] Two people are present: one runs it, one watches and may call it off.

**During**

1. Note the time, both image digests, and the error rate and p99 of the last hour.
2. See that no route depends on Node: at the deployed commit `grep -c 'state = "node"' port/routes.toml` prints 0, and
   the service has no `NODE_ROUTES`. Then set `NODE_UPSTREAM` empty. The server does not warn about a route that is
   still handed back: it answers it as an unknown path, with 404 and nothing in the log, and `/health` and `/context`
   with 200 and the client's page where it serves the client. A 502 means only that `NODE_UPSTREAM` is set and does
   not answer.
3. Run `cargo bright verify <url>`: sign in as each role, read, complete an activity on a test account, check
   the reward, end the session with a new PIN, and confirm the old token is refused
   ([the accounts it needs](../../crates/tools/README.md)).
4. Watch for 60 minutes.

**Call it off** at any of these, without discussion:

- a wrong or doubled reward, or anyone seeing another person's data;
- 5xx above 0.5% for 5 minutes, or twice the hour before;
- sign-ins failing above the hour before;
- p99 above Node's for 10 minutes.

**To undo:** in one deploy, restore `NODE_UPSTREAM` and set `NODE_ROUTES=*`; the second without the first answers
everything with 404. Confirm that `/api/ready` says `ready`, then run
`cargo bright verify` again. `cargo bright undo` rehearses it on this machine while learners finish activities. Tokens stay valid and rows need no conversion. Reward errors are repaired from
`Progress`, which holds the truth, with `cargo bright ledger check`, never by hand.

## After it is done

| To do this                           | Look here                                                                                              |
| ------------------------------------ | ------------------------------------------------------------------------------------------------------ |
| Add or change an endpoint            | `crates/server/README.md`; its `query!` fails to compile if the SQL is wrong                           |
| Change the schema                    | A new file in `migrations/`; released files are checksummed and never edited                           |
| Change an engine rule                | `crates/engine/README.md`; update the golden in the same pull request, with the reason                 |
| Update a dependency                  | Dependabot, `cargo deny`, then the nightly timed gates                                                 |
| Find out why a deploy will not start | `release` prints the failed check and its fix: schema mismatch, missing variable, unreachable database |
| Rotate `SESSION_SECRET`              | Signs everyone out. There is no grace period, on Node or on Rust                                       |

Someone other than the author must have built it, run it locally and fixed one planted bug from these
pages alone. If they could not, the documentation is not done.

## Completion record

Filled in as each step ships. **A line without a link is not done.**

|                                        | Step 1 | Step 2 | Step 3 | Step 4 |
| -------------------------------------- | ------ | ------ | ------ | ------ |
| Fork commit                            |        |        |        |        |
| Upstream decision                      |        |        |        |        |
| Upstream pull requests                 |        |        |        |        |
| Gate run                               |        |        |        |        |
| Parity: cases, unexplained differences |        |        |        |        |
| Undo rehearsed locally                 |        |        |        |        |
| Upstream watch period ended            |        |        |        |        |
| Signed by, date                        |        |        |        |        |

| Measure                                          | Spike            | At completion, whole server | In production  |
| ------------------------------------------------ | ---------------- | --------------------------- | -------------- |
| Engine, native, slowest case                     | 53×              |                             | not applicable |
| Read CPU per request                             | 19× to 32×       |                             |                |
| Reward write CPU per request                     | 29× to 32×       |                             |                |
| Login p50, 8 at once                             | 733 to 167 ms    |                             |                |
| Statements per request, `/pathways/student/home` | 5 to 3           |                             |                |
| Read p99 at 64 clients                           | 39× to 92× lower |                             |                |
| Memory after load                                | 254 to 39 MB     |                             |                |
| Round trip to the database                       | unknown          |                             |                |
| CI wall time, median                             | 9.4 min on Node  |                             | not applicable |

### Definition of done, in the fork

- [ ] All 164 endpoints run on Rust; `port/routes.toml` has no `node`.
- [ ] No Express, Prisma or `backend/` is left, and no job, script, doc or variable names them.
- [ ] Each entry in `port/differences.md` has a test and an upstream decision.
- [ ] Every variable the code reads is on [repository-secrets.md](../repository-secrets.md), and a test holds the page.
- [ ] The "At completion" column is filled from the final commit. "In production" waits for upstream.
- [ ] The undo was rehearsed, and `node-final` is tagged.
- [ ] A second maintainer passed the test above. Name and link.
- [ ] `EVIDENCE.md` is updated or marked historical, `spike/` is gone, and this page says **done**.
