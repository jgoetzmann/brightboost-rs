> **Canonical for:** porting each step over to upstream, the cutover, rollback, and the completion record.
> Last verified against code: 2026-12-30, upstream `f3d473c`.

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

Each step is a series of pull requests that upstream can merge, run and revert without the next one. All four were
rehearsed on 2026-12-30 with the commands below, on a clone of upstream at `f3d473c`. Not tried there: the images, the
browser tests, and the jobs on GitHub's machines.

1. **Freeze.** Merge upstream into the fork. `cargo bright sync <the commit you merged>` must name no route.
2. **Prove.** Run the step's gate on that commit and copy the results into the record below. Results from an
   older commit do not count.
3. **Ask.** Open an upstream issue with the record, the cost to maintain, and the undo steps. Wait for the
   owner's decision there.
4. **Port.** Branch from upstream `main` and run the step's [commands](#the-commands). No plan documents:
   upstream's rules keep those out, so the pull request body carries the summary.
5. **Prove again** on the upstream branch, in upstream's CI. A green fork proves the fork.
6. **Watch** for the days listed, then sign the record.
7. **Tell the fork** before the next step, or its next freeze ends in some hundred conflicts. In the fork, run
   `git merge step^1`, then `git merge -s ours step`, where `step` is the commit on upstream's `main` that merged the
   step.

| Step | From      | What upstream takes                                                                    | Their deploy changes                                                                           | Watch                    | Undo                                                              |
| ---- | --------- | -------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------- | ------------------------ | ----------------------------------------------------------------- |
| 1    | `29bb072` | The engine in Rust, the harness, the rules as tests, the `rust` and `parity` jobs      | None                                                                                           | None: nothing calls it   | Revert the merge                                                  |
| 2    | `78ffae6` | The whole server, `migrations/`, `seed/`, the newer harness, the image and its job     | The Rust service takes the public port; Node becomes private; `NODE_ROUTES` keeps step 3 there | 7 days                   | `NODE_ROUTES`, or point the domain at Node                        |
| 3    | `78ffae6` | CI runs the browser tests against the Rust server                                      | `NODE_ROUTES` empty; mail, Slack and PostHog variables on the Rust service too                 | 14 days                  | `NODE_ROUTES`                                                     |
| 4    | `main`    | The fork's whole tree without `docs/port`: Node, Prisma, the proxy and the old docs go | One service, which sends the pages too                                                         | 14 days before, 14 after | Deploy the images of step 3 again, with `NODE_UPSTREAM` as it was |

**Why these commits.** `29bb072` is the last one without the server. `main` has no proxy, so steps 2 and 3 come from the
last commit that has it, on which every check was green. The server came to the fork in one piece, and its migrations and
its seed are compiled into it. So step 2 brings the code of step 3 too, and what step 3 turns on is a setting.

**Reverting the merge** of any of the four gave the tree before it back, to the byte.

**What to know before**

- _While both servers are there,_ a change to a Node source is red in `cargo bright sync` until it is ported, and a
  migration goes to `migrations/` and to both of Prisma's folders. If upstream changed a route after `f3d473c`, the server
  of `78ffae6` does not have that: port it on the branch of step 2, or leave the route in `NODE_ROUTES`.
- _Step 3 renames the checks._ Upstream requires `build-and-test`, `db-check` and `e2e-flows`. Two of them are
  gone then, and the third in step 4. An admin has to require `ci-ok`, `rust`, `corpus`, `coverage` and `parity` instead,
  or nothing can be merged, this pull request included. `ci-ok` alone would let a server be merged that answers wrongly.
  Step 4 replaces `coverage` by `pooler` and `traffic`.
- _Step 4 changes the server too._ Pull requests #33 to #44 came after `78ffae6`: fixes, faster reads, and the deliberate
  changes in `port/differences.md`. Name them in the pull request.
- _If nginx sends the pages,_ leave that service public until step 4, and in step 2 point its `BACKEND_URL` at the Rust
  service instead of giving that one the public port. The server of `78ffae6` sends pages as Node does, and Node's
  `Content-Security-Policy` stops the Unity games, the choice of a photo and `/qubitgame`. From step 4 on the one service
  sends them as nginx did ([why](../../port/differences.md#changed)). To see which one a site has:
  `curl -sI https://the-site/ | grep -i content-security-policy` prints nothing for nginx.
- _If Node sends the pages, they come from Node_ while `NODE_UPSTREAM` is set, also when the Rust image has the client. Give the Rust service
  the `SERVE_FRONTEND` that Node has. If only Node has it, `/` answers `{"status":"ok","service":"backend"}` instead of
  the first page.
- _Donations are read in step 2:_ `DONATION_CAMPAIGN_ID`, `DONATION_SYNC_START` and `DONATION_CHECKOUT_URL` go on both
  services then.
- _Node keeps all its variables_ until step 4. Without them the undo has no mail.

### Who answers a route

Two variables of the Rust service decide it, at its start. Only the server of steps 2 and 3 reads them. The `state` in
`port/routes.toml` is a note: no server reads it.

| Variable        | Example                                          | What it does                                                                    |
| --------------- | ------------------------------------------------ | ------------------------------------------------------------------------------- |
| `NODE_UPSTREAM` | `http://node.railway.internal:3000`              | Where Node is. `http://` only. What the Rust server does not own goes there     |
| `NODE_ROUTES`   | `POST /api/login,GET /api/classes/by-code/:code` | Routes handed back to Node, or `*`. Empty: the Rust server answers all it knows |

An entry is the method, a space, and the path as `port/routes.toml` writes it, `:names` included. Commas separate
entries. One that matches nothing is ignored without a word.

In step 2 Node keeps the 87 routes of step 3, and two reads that share a rate limit with them. Without those two, each
server counts for itself and allows the limit twice:

```bash
{
  sed -nE 's/.*method = "([A-Z]+)", path = "([^"]+)", step = 3,.*/\1 \2/p' port/routes.toml
  echo "GET /api/auth/home-access/invite/:token"
  echo "GET /api/pathways/enroll/preview"
} | paste -sd, -
```

With this list the corpus found no difference in 11,081 requests. With `*` only `/context` differed: it answers 404,
because the proxy never passes it on. To hand back everything and keep `/context`, name every route but that one:

```bash
sed -nE 's/.*method = "([A-Z]+)", path = "([^"]+)", step.*/\1 \2/p' port/routes.toml | grep -v ' /context$' | paste -sd, -
```

### The commands

In a clone of upstream, on a clean `main`, after `npm ci`. Each step is a branch from the `main` that has the step before.

```bash
one=29bb072 two=78ffae6 base=f3d473c
pages=https://github.com/jgoetzmann/brightboost-rs/blob/main/docs/port
git fetch --no-tags https://github.com/jgoetzmann/brightboost-rs main
fork=$(git rev-parse FETCH_HEAD)

# Files upstream does not have; and what the fork changed in files that upstream has.
take() { git checkout "$1" -- "${@:2}"; }
change() { git diff --binary "$1" "$2" -- "${@:3}" | git apply --index --3way; }
# The plan pages stay in the fork, and `npm run docs:check` refuses a dead link.
links() {
  git grep -lE '\]\([^):]*port/(PLAN|EVIDENCE|HANDBOOK|UPSTREAM)\.md' -- '*.md' | while read -r file; do
    sed -i -E "s#\]\([^):]*port/(PLAN|EVIDENCE|HANDBOOK|UPSTREAM)\.md#]($pages/\1.md#g" "$file"
    npx prettier --write "$file"
  done
}
```

Step 1. Upstream's `docs/agents` has a page that `doc_headers.rs` refuses, so that rule waits for step 4.

```bash
take $one .cargo .github/actions/node-deps .github/workflows/{parity,rust}.yml Cargo.{toml,lock} clippy.toml \
  deny.toml rust-toolchain.toml crates docs/repository-secrets.md port
change $base $one .gitignore
git rm -f crates/scans/tests/doc_headers.rs
links
```

Step 2. `BB_NODE_REF` makes CI compare with the Node server of the same commit, not with the fork's. And two checks were
called `rust` then: one of them becomes `parity`, so that each can be required.

```bash
take $two .github/workflows/{image,parity,rust}.yml .prettierignore .sqlx Cargo.{toml,lock} Dockerfile \
  Dockerfile.dockerignore crates/{parity,server,tools} crates/scans/tests/ledger.rs deny.toml \
  docs/repository-secrets.md migrations port scripts/check-image.sh seed
change $base $two scripts/docs-check.mjs vitest.config.ts
sed -i -E -e '/^  # (The last commit before the port|the merge of this)/d' \
  -e 's/^  BB_NODE_REF: .*/  BB_NODE_REF: HEAD/' -e "s/\"rust\"/\"parity\"/g; s/run == 'rust'/run == 'parity'/" \
  .github/workflows/parity.yml
links
```

Step 3. `package.json` takes one commit's change only: the rest of it belongs to step 4.

```bash
take $two scripts/ci-changes.sh scripts/__tests__/ci-changes.test.ts crates/scans/tests/secrets_page.rs
change $base $two .github/workflows/ci-cd.yml cypress/e2e/activity-complete.cy.ts scripts/ci-required-steps.json \
  scripts/__tests__/verify-ci-step-presence.test.ts
change $two^ $two package.json
```

Step 4. If the first line says STOP, the fork lacks something that upstream has, and its tree would take that away: tell
the fork of steps 1 to 3, or freeze again. The edits after it name upstream's own last commit with Node, and remove what
the tests and `CLAUDE.md` say of `docs/port`.

```bash
git merge-base --is-ancestor main "$fork" || echo "STOP: the fork lacks commits of main"
git rm -rq . && take "$fork" . && git rm -rqf docs/port
sed -i "s/^const NODE_FINAL: &str = .*/const NODE_FINAL: \&str = \"$(git rev-parse main)\";/" crates/tools/src/node.rs
sed -i -e '/"docs\/port\//d' -e 's/(&str, &str); 16\]/(\&str, \&str); 15]/' crates/scans/tests/node_is_gone.rs
perl -0pi -e 's/ `docs\/port\/PLAN\.md`: the\s+current step\.//' CLAUDE.md
links
```

Then `git diff "$fork"` shows these edits, the links, and the four pages of `docs/port`. Anything else is a mistake.

## Cutover runbook

For upstream, by someone with access. Rehearse it locally first, start to finish, undo included. Pick a time outside school hours.

It is run on commit `78ffae6`, the last that has both servers; its tag is to be `node-final`. In upstream that is the
commit that merged step 3. Two images are built from it, and both are kept:

| Image | From                 | What it is                                        |
| ----- | -------------------- | ------------------------------------------------- |
| Rust  | `Dockerfile`         | The Rust server with the client. It has the proxy |
| Node  | `Dockerfile.backend` | The Node server: what `NODE_UPSTREAM` points at   |

A later release has no proxy and reads neither `NODE_UPSTREAM` nor `NODE_ROUTES`: deploy one only when the 14 days after
are over, and to undo from there, deploy both images of `78ffae6` again first. They find every migration they need
already run.

**Before**

- [ ] The Rust service has run for 14 days with `NODE_ROUTES` empty, with no unexplained parity difference. Read it in the
      service's settings: `port/routes.toml` does not say what runs, and on `main` it has no `state`.
- [ ] A backup from today is restored to a scratch database, and the read corpus passes against it. Its id is in the record.
- [ ] Both images of `78ffae6` are built and kept, start, and answer `/api/ready`. The Node image is tagged `node-final`.
- [ ] The undo was rehearsed in a checkout of `78ffae6`: `cargo build --release --package brightboost-server`, then
      `BB_NODE_REF=HEAD cargo bright undo`. On `main` the command swaps whole servers and does not try the two variables.
- [ ] No migration is pending, and none that removes or renames anything is planned for 90 days.
- [ ] Two people are present: one runs it, one watches and may call it off.

**During**

1. Note the time, both image digests, and the error rate and p99 of the last hour.
2. See that the service has no `NODE_ROUTES`, then set `NODE_UPSTREAM` empty. The server does not warn about a route that
   is still handed back: it answers it as an unknown path, with 404 and nothing in the log, and `/health` and `/context`
   with 200 and the client's page where it serves the client. A 502 means only that `NODE_UPSTREAM` is set and does
   not answer.
3. Run `cargo bright verify <url>`: sign in as each role, read, complete an activity on a test account, check
   the reward, end the session with a new PIN, and confirm the old token is refused
   ([the accounts it needs](../../crates/tools/README.md)).
4. Where this server sends the pages, run `node scripts/verify-served-pages.mjs <url>` from `main`: it opens them in
   Chromium and starts each Unity game. Of `78ffae6`, it reports what the policy stops.
5. Watch for 60 minutes.

**Call it off** at any of these, without discussion:

- a wrong or doubled reward, or anyone seeing another person's data;
- 5xx above 0.5% for 5 minutes, or twice the hour before;
- sign-ins failing above the hour before;
- p99 above Node's for 10 minutes.

**To undo:** in one deploy, restore `NODE_UPSTREAM` and set `NODE_ROUTES=*`; the second without the first answers
everything with 404. `/context` answers 404 with both: if something reads it, use
[the list instead of `*`](#who-answers-a-route). Confirm that `/api/ready` says `ready`, then run
`cargo bright verify` again. Tokens stay valid and rows need no conversion. Reward errors are repaired from
`Progress`, which holds the truth, with `cargo bright ledger check`, never by hand.

## After it is done

| To do this                           | Look here                                                                              |
| ------------------------------------ | -------------------------------------------------------------------------------------- |
| Add or change an endpoint            | `crates/server/README.md`; its `query!` fails to compile if the SQL is wrong           |
| Change the schema                    | A new file in `migrations/`; released files are checksummed and never edited           |
| Change an engine rule                | `crates/engine/README.md`; update the golden in the same pull request, with the reason |
| Update a dependency                  | Dependabot, `cargo deny`, then the nightly timed gates                                 |
| Find out why a deploy will not start | What `release` prints, below, and the [runbook](../ops/runbook.md)                     |
| Rotate `SESSION_SECRET`              | Signs everyone out. There is no grace period, on Node or on Rust                       |

**What `brightboost-server release` prints,** each line after `[release]`:

| Line                                            | When                                                                            |
| ----------------------------------------------- | ------------------------------------------------------------------------------- |
| `ran migration 20261213210000_machine_workshop` | One for each migration that was missing                                         |
| `migration 0_init was already here`             | One for each that Prisma had run, the first time this server sees the database  |
| `Prisma ran another version of …`               | Prisma's list has another checksum for it. The schema decides, not the checksum |
| `there was no list of migrations: …`            | The tables were there without Prisma's list                                     |
| `2 migrations are of a newer release`           | An older release was put back                                                   |
| `table X is not this release's`                 | Something is there that this release does not know, and that cannot stop it     |
| `the schema is the one this release needs`      | Always, unless it stops                                                         |
| `no seed: RUN_SEED is not true`                 | Always, unless the seed was asked for; then what the seed wrote                 |

Then `Server running on port …`. A start with nothing to do prints the last two and that. When it stops, `[server]` says
why, and nothing was changed: `DATABASE_URL is missing`, `SESSION_SECRET is missing or default in production`, `the
database failed: …`, `a migration failed, and nothing was changed: …`, or `the schema is not the one this release needs`
with a line for each difference and the statement that repairs it. `release --check` prints the same and never serves.

Someone other than the author must have built it, run it locally and fixed one planted bug from these
pages alone. If they could not, the documentation is not done.

## Completion record

**A line without a link is not done.** The port is not done: an open line says what it waits for.

|                             | Step 1                                                                                                                                                         | Step 2                                                                                                                                                                                                                                           | Step 3                                                                                                                                                                                                                                                                                                        | Step 4                                                                                                                                                                                                                                             |
| --------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| In the fork                 | [#7](https://github.com/jgoetzmann/brightboost-rs/pull/7), [#8](https://github.com/jgoetzmann/brightboost-rs/pull/8)                                           | [#9](https://github.com/jgoetzmann/brightboost-rs/pull/9), [#10](https://github.com/jgoetzmann/brightboost-rs/pull/10), [#11](https://github.com/jgoetzmann/brightboost-rs/pull/11), [#15](https://github.com/jgoetzmann/brightboost-rs/pull/15) | [#9](https://github.com/jgoetzmann/brightboost-rs/pull/9), [#13](https://github.com/jgoetzmann/brightboost-rs/pull/13), [#14](https://github.com/jgoetzmann/brightboost-rs/pull/14), [#16](https://github.com/jgoetzmann/brightboost-rs/pull/16), [#18](https://github.com/jgoetzmann/brightboost-rs/pull/18) | [#27](https://github.com/jgoetzmann/brightboost-rs/pull/27), [#28](https://github.com/jgoetzmann/brightboost-rs/pull/28), [#29](https://github.com/jgoetzmann/brightboost-rs/pull/29), [#30](https://github.com/jgoetzmann/brightboost-rs/pull/30) |
| Checks on `main`            | [Rust](https://github.com/jgoetzmann/brightboost-rs/actions/runs/52436458045), [Parity](https://github.com/jgoetzmann/brightboost-rs/actions/runs/52436458034) | [Rust](https://github.com/jgoetzmann/brightboost-rs/actions/runs/52579417645), [Parity](https://github.com/jgoetzmann/brightboost-rs/actions/runs/52579417643)                                                                                   | The same runs, [Image](https://github.com/jgoetzmann/brightboost-rs/actions/runs/52579417727)                                                                                                                                                                                                                 | [Rust](https://github.com/jgoetzmann/brightboost-rs/actions/runs/52679015152), [Parity](https://github.com/jgoetzmann/brightboost-rs/actions/runs/52679015290), [Image](https://github.com/jgoetzmann/brightboost-rs/actions/runs/52679015218)     |
| Gate                        | [#2](https://github.com/jgoetzmann/brightboost-rs/issues/2), closed                                                                                            | [#3](https://github.com/jgoetzmann/brightboost-rs/issues/3), closed                                                                                                                                                                              | [#4](https://github.com/jgoetzmann/brightboost-rs/issues/4), closed                                                                                                                                                                                                                                           | Open: [#5](https://github.com/jgoetzmann/brightboost-rs/issues/5)                                                                                                                                                                                  |
| Undo rehearsed locally      | Not needed: nothing calls it                                                                                                                                   | [#16](https://github.com/jgoetzmann/brightboost-rs/pull/16)                                                                                                                                                                                      | [#16](https://github.com/jgoetzmann/brightboost-rs/pull/16)                                                                                                                                                                                                                                                   | Open: `node-final` is not tagged yet                                                                                                                                                                                                               |
| Upstream decision           | Open: upstream                                                                                                                                                 | Open: upstream                                                                                                                                                                                                                                   | Open: upstream                                                                                                                                                                                                                                                                                                | Open: upstream                                                                                                                                                                                                                                     |
| Upstream pull requests      | Open: after the decision                                                                                                                                       | Open: after the decision                                                                                                                                                                                                                         | Open: after the decision                                                                                                                                                                                                                                                                                      | Open: after the decision                                                                                                                                                                                                                           |
| Upstream watch period ended | Not needed                                                                                                                                                     | Open                                                                                                                                                                                                                                             | Open                                                                                                                                                                                                                                                                                                          | Open                                                                                                                                                                                                                                               |
| Signed by, date             | Open: a person                                                                                                                                                 | Open: a person                                                                                                                                                                                                                                   | Open: a person                                                                                                                                                                                                                                                                                                | Open: a person                                                                                                                                                                                                                                     |

| Measure                                          | Spike, historical | At completion, whole server | In production  |
| ------------------------------------------------ | ----------------- | --------------------------- | -------------- |
| Engine, native, slowest case                     | 53×               | 91×                         | not applicable |
| Read CPU per request                             | 19× to 32×        | 9.6× to 77.3×, median 30.5× | Open: upstream |
| Reward write CPU per request                     | 29× to 32×        | 34.1×                       | Open: upstream |
| Login p50, 8 at once                             | 733 to 167 ms     | 524 to 125 ms               | Open: upstream |
| Statements per request, `/pathways/student/home` | 5 to 3            | 5 to 2                      | Open: upstream |
| Read p99 at 64 clients                           | 39× to 92× lower  | 6.0× to 97.8× lower         | Open: upstream |
| Memory after load                                | 254 to 39 MB      | 215 to 58 MB                | Open: upstream |
| Round trip to the database                       | unknown           | not applicable              | Open: upstream |
| CI wall time, median                             | 9.4 min on Node   | 7.1 min                     | not applicable |

Where the middle column comes from: [EVIDENCE.md](EVIDENCE.md#the-whole-server).

### Definition of done, in the fork

- [x] All 164 endpoints run on Rust ([#9](https://github.com/jgoetzmann/brightboost-rs/pull/9)); a test compares `port/routes.toml` with the server's own table.
- [x] No Express, Prisma or `backend/` is left, and no job, script, doc or variable names them, outside the exceptions
      `crates/scans/tests/node_is_gone.rs` lists with a reason ([#28](https://github.com/jgoetzmann/brightboost-rs/pull/28)).
- [ ] Each entry in `port/differences.md` has a test and an upstream decision. _Waits for upstream._
- [x] Every variable the code reads is on [repository-secrets.md](../repository-secrets.md), and
      `crates/scans/tests/secrets_page.rs` holds the page ([#8](https://github.com/jgoetzmann/brightboost-rs/pull/8)).
- [x] The "At completion" column is filled from the final commit. "In production" waits for upstream.
- [ ] The undo was rehearsed ([#16](https://github.com/jgoetzmann/brightboost-rs/pull/16)), and `78ffae6` is tagged
      `node-final`. _Waits for the tag, which a person has to set: the session that did the work may push only its own branch._
- [ ] A second maintainer passed the test above. Name and link. _Waits for a person: an agent that followed the pages
      does not count._
- [ ] `EVIDENCE.md` is updated or marked historical, `spike/` is gone, and this page says **done**. _Waits for the
      lines above._
