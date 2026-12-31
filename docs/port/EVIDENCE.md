> **Canonical for:** what the Rust port was measured to do, and where 40× is and is not reachable.
> Last verified against code: 2026-12-31, upstream `f3d473c`.

# Evidence

> **Everything on this page but the next two sections is history.** The spike measured it, with 8 of the 164 endpoints,
> before the server was built. It is why the port was done, and says nothing about the server of today.

## The whole server

Measured on b88ddf8, whose server is the one of `main` when this was written. The reads and the reward ran on GitHub's
machine (4 cores of an AMD EPYC 9V45), in
[this run](https://github.com/jgoetzmann/brightboost-rs/actions/runs/52676200511); the rest on a 4-core machine that did
nothing else.

| Measure                                           | Node            | Rust         | Gain                                                                          |
| ------------------------------------------------- | --------------- | ------------ | ----------------------------------------------------------------------------- |
| CPU of a read, 73 reads, 64 clients               | 147 to 8,632 µs | 14 to 326 µs | median 30.5×, highest 77.3×                                                   |
| The same without the four below                   |                 |              | at least 17.9× (`/api/pathways/facilitator/reports/weekly`)                   |
| CPU of the four that do almost nothing            | 147 to 197 µs   | 14 to 19 µs  | `/api/ready` 9.6×, `/health` 10.5×, `/api/donations/progress` 11.5×, `/` 9.6× |
| Median time of a read, database beside the server |                 |              | median 15.2×, lowest 6.2×                                                     |
| The same, 1 ms away                               |                 |              | median 5.6×, lowest 1.9×                                                      |
| The same, 5 ms away                               |                 |              | median 5.5×, lowest 1.5×                                                      |
| p99 of a read, database beside the server         |                 |              | median 12.8×, lowest 6.0×                                                     |
| CPU of finishing an activity                      | 9,829 µs        | 289 µs       | 34.1×                                                                         |
| Finishing an activity, p50 at 64 clients          | 289.2 ms        | 30.5 ms      | 9.5×                                                                          |
| Login, p50 at 8 at once                           | 524 ms          | 125 ms       | 4.2×                                                                          |
| Memory at rest / after load                       | 94 / 215 MB     | 25 / 58 MB   | 3.7× less after load                                                          |
| Great Work engine, eight machines                 |                 |              | 91× to 384×                                                                   |
| Statements of `/api/pathways/student/home`        | 5               | 2            |                                                                               |

Four reads have gates of their own, 7× to 9×: `/`, `/health`, `/api/ready` and `/api/donations/progress` do almost
nothing, so what is left is mostly the kernel's work for one request and one answer, about 70% of the CPU of `/health`.
All others pass the gate of 15×. No median of any read was slower than Node's at 0, 1 or 5 ms to the database. The
numbers of each read are in the description of [#49](https://github.com/jgoetzmann/brightboost-rs/pull/49). Of the 77
reads, 73 were measured: the other four limit how often one account may ask.

How much is gained depends on the machine. These are the runs of the finished server with every read. The first is the
one above, the last two are of the audit below:

| Where                                                                                                   | Node, median read | Rust, median read | Median gain | Lowest, without the four | Reward       |
| ------------------------------------------------------------------------------------------------------- | ----------------- | ----------------- | ----------- | ------------------------ | ------------ |
| [GitHub](https://github.com/jgoetzmann/brightboost-rs/actions/runs/52676200511), AMD EPYC 9V45          | 2,691 µs          | 79 µs             | 30.5×       | 17.9×                    | 34.1×        |
| [GitHub](https://github.com/jgoetzmann/brightboost-rs/actions/runs/52672133095), processor not recorded | 3,233 µs          | 124 µs            | 26.2×       | 15.9×                    | 29.4×        |
| Intel Xeon 2.30 GHz, one round                                                                          | 2,609 µs          | 55 µs             | 45.4×       | 22.0×                    | not measured |
| The same, again                                                                                         | 2,524 µs          | 53 µs             | 46.6×       | 20.9×                    | not measured |
| [GitHub](https://github.com/jgoetzmann/brightboost-rs/actions/runs/52846366762), AMD EPYC 9V74          | 2,447 µs          | 92 µs             | 27.0×       | 15.7×                    | 31.7×        |
| [GitHub](https://github.com/jgoetzmann/brightboost-rs/actions/runs/52864514691), Intel Xeon 6975P-C     | 2,473 µs          | 59 µs             | 39.1×       | 17.4×                    | 42.7×        |

```bash
cargo bright bench --every --rounds 3 --gate 15                 # CPU, p50 and p99 of each read
cargo bright bench --every --delay-ms 5 --gate 0                # medians with the database 5 ms away; also with 1
cargo bright finishes --count 4000 --node-count 1000 --gate 25  # finishing an activity
node crates/engine/bench/bench.mjs                              # the engine
```

## The audit

The finished server was attacked once more, to find where "it works as before" is wrong. Node is the last commit that
has both servers, `78ffae6`.

| What was tried                                                                                                                                                        | What came of it                                                                                                                                              |
| --------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Every page of the client as every kind of user, on both servers, in Chromium: 2,383 pairs of pages in 46 rounds, and 473 pairs again after the fixes                  | 29 pairs marked, none for a fault: the order of equal milestones, the moment in a game, and three that were equal when opened again                          |
| About 7,100 clicks and inputs, made on both at once: double clicks, no connection, ended sessions, midnight, a class of 45                                            | The same                                                                                                                                                     |
| The Rust server on the database that Node had just used, 6,264 rows compared afterwards                                                                               | The same                                                                                                                                                     |
| Random requests, 20,000 directly and 5,000 through a pooler, in [the full run of db11e50](https://github.com/jgoetzmann/brightboost-rs/actions/runs/52864514691)      | No difference that is not listed                                                                                                                             |
| Every address the client calls, against `port/routes.toml`                                                                                                            | 9 do not exist. Node never had them either, and only unused code calls them                                                                                  |
| The whole comparison on five other days, with the clock of both servers and of the database set: 1 January 2027, a Sunday, 29 February 2028, 31 July, 20 January 2038 | No difference in the 11,315 requests of any day                                                                                                              |
| The whole comparison with the database's time zone behind and ahead of UTC, and with the servers'                                                                     | The database's changes nothing. The servers' changes what `port/differences.md` lists                                                                        |
| The seed and the backfill of 2,000 learners, 20 times killed and 20 times cut from the database, at moments spread over the run                                       | Nothing half done, and a second run ends as an undisturbed one does                                                                                          |
| A release with a migration for a table that somebody is writing to                                                                                                    | Gives up after 10 s, and changes nothing                                                                                                                     |
| 1,024 bugs planted in the server's own code, one at a time                                                                                                            | 852 caught. 115 were not, and each has a test now. 43 change nothing or are never reached. 14 no check holds                                                 |
| 260 more, in the jobs, the seed, the start of a release, `verify` and the reset of the browser tests                                                                  | 172 caught. 82 were not, and each has a test now. 4 change nothing, 1 was in code that did nothing and is gone, and 1 needs two options that nobody combines |

The faults it found were all ours, and are fixed:

- The one image served the client with a policy that blocked the Unity games, and gave 137 of 265 addresses another
  answer than nginx had ([#61](https://github.com/jgoetzmann/brightboost-rs/pull/61)).
- A JSON `null` was stored as SQL `NULL` ([#62](https://github.com/jgoetzmann/brightboost-rs/pull/62)).
- A reflection on an empty object answered 500 instead of 404
  ([#59](https://github.com/jgoetzmann/brightboost-rs/pull/59)).
- A `PORT` with a space around it, or one that is no port, made the server listen on 3000
  ([#71](https://github.com/jgoetzmann/brightboost-rs/pull/71)).
- The backfill gave a badge no metadata where Node writes a JSON `null`
  ([#75](https://github.com/jgoetzmann/brightboost-rs/pull/75)).
- `cargo bright seed --reset=false` emptied the tables ([#76](https://github.com/jgoetzmann/brightboost-rs/pull/76)).
- Two checks of a pull request had one name, so neither could be required alone
  ([#60](https://github.com/jgoetzmann/brightboost-rs/pull/60)).

The 14 are times and waits, default ports, the listener on IPv6, a probe that all share, a draw of chance and a race
with a mail server. The new tests came with [#68](https://github.com/jgoetzmann/brightboost-rs/pull/68),
[#70](https://github.com/jgoetzmann/brightboost-rs/pull/70) and
[#77](https://github.com/jgoetzmann/brightboost-rs/pull/77).

Not tried: the games played by hand to their end, other browsers than Chromium, real devices, and `verify` against a server elsewhere over HTTPS.

## The spike's question

The goal was a 40× speedup, or proof of a lower ceiling. Both happened: 40× is reached where a request does
not wait on Postgres, and is out of reach where it does.

## Verdict

| Metric                                                     | Node                                                 | Rust                                  | Gain         | 40×?                                              |
| ---------------------------------------------------------- | ---------------------------------------------------- | ------------------------------------- | ------------ | ------------------------------------------------- |
| Great Work engine, native                                  | 165 to 14,434 µs a run                               | 2.7 to 75.6 µs                        | 53× to 200×  | **Reached**, every case                           |
| Great Work engine, WASM                                    | same                                                 | 5.7 to 111 µs                         | 29× to 130×  | Reached in 2 of 5 cases                           |
| `/api/modules`, session check cached, 64 clients           | 1,663 to 2,060 req/s                                 | 74,976 to 82,956 req/s                | 40× to 45×   | **Reached**, but changes token revocation (below) |
| Reads, throughput, 64 clients                              | 827 to 2,060 req/s                                   | 8,561 to 33,421 req/s                 | 10× to 18×   | No                                                |
| Reads, CPU per request, 64 clients                         | 1.09 to 3.78 ms                                      | 0.057 to 0.19 ms                      | 19× to 32×   | No                                                |
| Reads, p50 latency, 1 client, database on the same machine | 1.8 to 3.8 ms                                        | 0.14 to 0.26 ms                       | 13× to 15×   | **Ceiling 21× to 37×**                            |
| Reads, p50 latency, 5 ms to the database                   | 8.1 to 21.7 ms                                       | 5.8 to 6.0 ms                         | 1.4× to 3.7× | **Ceiling 1.4× to 3.8×**                          |
| Same, with Prisma's `pgbouncer=true` mode                  | 32.8 to 75.3 ms                                      | 11.6 to 12.2 ms                       | 2.8× to 6.4× | **Ceiling 5.7× to 13×**                           |
| Reward write, CPU per request                              | 7.4 to 13.6 ms                                       | 0.23 to 0.46 ms                       | 29× to 32×   | No                                                |
| Reward write, p50, 1 client                                | 14.6 ms                                              | 1.6 ms                                | 9.2×         | No                                                |
| Login, p50                                                 | 95.7 ms                                              | 80.4 ms                               | 1.2×         | **Ceiling: the bcrypt hash itself**               |
| Login, 8 at once, p50                                      | 733 ms                                               | 167 ms                                | 4.4×         | No                                                |
| Process start to ready                                     | 297 ms, plus 1.1 to 1.6 s of `prisma migrate deploy` | 10 ms (migration check not built yet) | 29×          | No                                                |
| Memory at ready / after load                               | 91 / 254 MB                                          | 14 / 39 MB                            | 6.5×         | No                                                |

Rust figures for reads and the reward write are the `folded` variant: the same responses in fewer statements.
With Node's own statements unchanged (`straight`), read throughput is 7.8× to 16× and CPU 13× to 20×. The rest
is query shape, **a gain Node could have too**.

## Why the ceiling is real

A request that asks Postgres one question cannot finish sooner than one HTTP exchange plus one database
exchange. Both were measured alone: `/health` on the Rust server (0.039 ms) and the same SQL from `pgbench`, a
bare C client. Divide Node's median by that sum and no server in any language can beat the result.

| Read                           | Node p50 | Postgres alone | Floor with HTTP | Ceiling | Measured | Of the floor's best |
| ------------------------------ | -------- | -------------- | --------------- | ------- | -------- | ------------------- |
| `/api/modules`                 | 1.814 ms | 0.047 ms       | 0.086 ms        | 21×     | 13×      | 62%                 |
| `/api/avatar/specialty-status` | 2.876 ms | 0.072 ms       | 0.111 ms        | 26×     | 15×      | 57%                 |
| `/api/teacher/courses`         | 2.961 ms | 0.088 ms       | 0.127 ms        | 23×     | 15×      | 64%                 |
| `/api/pathways/student/home`   | 3.760 ms | 0.062 ms       | 0.101 ms        | 37×     | 15×      | 39%                 |

That is the best case, with the database on the same machine. Distance lowers it. `delay-proxy` adds a fixed
round trip in front of Postgres; `pgbench` through it gives the floor:

| Added round trip | `pgbench` one query | Ceiling, the four reads | Rust p50, the four reads  | Of the floor's best |
| ---------------- | ------------------- | ----------------------- | ------------------------- | ------------------- |
| 1 ms             | 1.55 ms             | 2.3×, 3.9×, 3.9×, 5.4×  | 1.70, 1.75, 1.74, 1.70 ms | 89% to 92%          |
| 5 ms             | 5.77 ms             | 1.4×, 2.6×, 2.7×, 3.8×  | 5.88, 6.00, 5.97, 5.79 ms | 96% to 99.7%        |

At a 5 ms distance the Rust server spends under 0.3 ms of its own, so nothing is left to optimize in it. The
reward write's ceiling there is 18×, and only if all of it moved into one database function; the port keeps it
in Rust, at 2.8×.

**Login** is one bcrypt hash at cost 10. A 40× faster login means a hash about 40× cheaper to crack (cost 5).

**What passes 40× and its price.** Caching the session check for 5 s removes the last database trip from
`/api/modules`. Today a password change or revocation bumps `User.sessionVersion` and takes effect on the next
request; with the cache it could take 5 s. That is the owner's call, not the port's: parity ships without it.

## Do these first, in Node

Found on the way, worth having whether or not the port happens:

1. **Check how production reaches its database.** `DEPLOYMENT.md:73` points `DATABASE_URL` at the transaction
   pooler, port 6543. If the deployed URL also carries `pgbouncer=true`, Prisma wraps every read in `BEGIN` and
   `COMMIT` and re-prepares it: 5 ms from the database, `/api/modules` takes 32.8 ms against 8.1 ms on a session
   connection. The documented URL does not carry it, so production may not pay this. If it does, moving to the
   session pooler is a 4× gain from one variable; check that pooler's connection limit first.
2. **Take bcrypt off the event loop.** `bcryptjs` is JavaScript: 8 logins at once made each wait 733 ms, and
   every other request in the process waits behind them. A class signing in together is that case.

## Correctness

Speed was measured only after the answers matched.

| Check                                                                                                                                                                                 | Result                                             |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------- |
| Reads against Node: status, body bytes, every header (the date, connection and rate-limit counters aside), for every user in the database and 7 authentication failures on each route | 48,748 of 48,748 identical                         |
| Reward write: 4 avatar states, repeat posts, errors, then the rows left behind                                                                                                        | 280 of 280 identical                               |
| Eight simultaneous posts of one activity                                                                                                                                              | pays exactly once, in both variants                |
| Rewards under load, about 18,000 Rust completions, up to 32 clients                                                                                                                   | 0 wrong ledgers                                    |
| Login: right password, wrong password, unknown user                                                                                                                                   | 6 of 6 identical                                   |
| Engine: 14 goldens and 12,001 generated machines, about 309,000 ticks, full trace of every tick                                                                                       | byte-identical                                     |
| Does the engine check catch bugs? 4 planted                                                                                                                                           | 3 caught; the fourth cannot change a valid machine |

The write and engine figures cover what was ported, not the whole route: the slice **refuses** specialty-gated
activities, `great-work` completions, and scored results.

Four mistakes the parity check caught in the slice, each now a rule in [PLAN.md](PLAN.md): a `text` column
decoded as `jsonb` (compiled, then 500 on real rows), missing CORS echo, missing gzip, and skipped
prerequisite gates that would have paid students for locked activities.

## Costs

- **In the browser, nothing to gain.** The spike's module was 106 KB gzipped against 9.9 KB for the TypeScript. Built
  again for Step 1 with its own small sort and no formatter, it was 45.8 KB, inside the budget, and saved a guest at most
  1.5 ms for each machine saved. That is no reason to load it, so the client keeps its TypeScript engine. Node's
  `script-src` does not allow WebAssembly either; the client's pages do now, because the Unity games are nothing else.
- **Builds are slower.** Clean release build 92 s on 4 cores; after one edit, 39 s for release and 0.3 s for
  `cargo check`.
- **Part of the engine's gain is algorithm.** The TypeScript copies its whole state each tick for replay. A
  mutable TypeScript loop would close some of the gap; that was not measured.

## CI before the port

`ci-cd.yml`, last 30 green runs: 9.4 min median wall time, 17.4 runner-minutes (`build-and-test` 9.1,
`e2e-flows` 3.9, `db-check` 2.3, `build-only` 2.1). 20 of the last 100 runs failed.

## Conditions and limits

- One 4-core 2.1 GHz Xeon container, 15 GB, Postgres 16 on the same machine, the seeded database. `wrk` and
  Postgres shared the cores with the server.
- Medians of 3 runs for reads (2 for the cached variant); one run each for writes, login and the delayed
  database. The Node figure moved up to 30% between runs, so read ratios as ±30%.
- Node ran as one process, as production does, and uses one core; Rust used all of them. Throughput therefore
  flatters Rust. CPU per request does not.
- Node 22.24, where the repository pins 20. Node 20 was not measured.
- 8 of 164 endpoints. The rest are predicted by their statement counts, not measured.
- Production's real distance to its database is unknown, and it decides which table applies.
- No image was built (no Docker daemon). The dependencies alone: 934 MB of `node_modules` against one 8.4 MB
  binary.

## Reproduce

Commit `5b809ce` has the spike: `spike/README.md` the commands, `spike/data/` every raw result behind this page.
