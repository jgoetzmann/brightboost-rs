> **Canonical for:** the `cargo bright` commands.
> Last verified against code: 2026-12-29.

# tools

`cargo bright` without a command prints the options.

| Command               | What it does                                                                                                                                        | Fails when                                                          |
| --------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------- |
| `check [--since REF]` | Runs the checks that the files changed since `origin/main` can break; `--list` names them                                                           | One of them fails                                                   |
| `local`               | Builds the server and starts it on a seeded database, with a new key; mail and analytics are printed                                                | It does not compile, or ends by itself                              |
| `parity [text]`       | Replays the scenarios and requests whose name has the text on Node and on our server ([parity](../parity/README.md))                                | Anything differs, or Rust asks Postgres more                        |
| `parity --types`      | Judges our answers by their types in `src/types/api.ts` too, with Node's TypeScript compiler; `coverage` takes it as well                           | An answer has another type, or a type has no answer                 |
| `planted`             | Plants differences and expects a report for each                                                                                                    | One goes unnoticed                                                  |
| `bench [name]`        | Times the same requests on both servers: CPU of the server alone, requests a second, latency                                                        | With `--gate N`: under N times, or a slower median                  |
| `finishes`            | Lets many learners finish activities at once, some twice, then adds up every ledger                                                                 | A ledger is wrong, or `--gate N` is not met                         |
| `undo`                | Puts the last Node server in the place of ours and takes it out again while learners finish activities, and signs in on either server for the other | One is refused, a ledger is wrong, or the wrong server did the work |
| `traffic`             | Sends the sessions of a made-up school to both servers ([parity](../parity/README.md))                                                              | An answer, a row, a mail or an event differs                        |
| `fuzz [text]`         | Changes something in requests of the corpus and sends them to both servers ([parity](../parity/README.md))                                          | They differ, or a request is not reached                            |
| `coverage`            | Runs the corpus as `parity` does, and names the branches of the endpoints that no case takes                                                        | As `parity`, or a branch has no reason in `unreached.json`          |
| `ledger [--write]`    | Compares `port/routes.toml` with the live router, or writes it                                                                                      | They differ                                                         |
| `seed`                | Writes the curriculum and the demo accounts ([seed](../../seed/README.md)); `--reset` empties the tables first                                      | The database may not be written to                                  |
| `seed --e2e`          | Writes the accounts of the browser tests and prints their ids; `--reset` removes them first                                                         | It is not a local test database, or they are there                  |
| `backfill`            | Pays for work in Pathways from before there was XP; again, it pays nothing                                                                          | A learner could not be paid                                         |
| `ledger check`        | Compares what each learner has with what their work earned; `--repair` puts it right                                                                | Somebody differs, or a game is missing                              |
| `seed --e2e --forget` | Takes back what those accounts finished. A running server keeps a module in memory, so a reset would confuse it                                     | It is not a local test database                                     |
| `node [--commit]`     | Builds the Node server that ours is compared with, once, and prints where it is                                                                     | The commit is nowhere, or does not build                            |
| `verify URL`          | Signs in to a running server as each role, reads, finishes an activity, ends the session                                                            | A step fails; it says which                                         |
| `sync COMMIT`         | Compares the Node sources of a commit, such as upstream's newest, with the recorded ones                                                            | A source changed; it names the routes                               |

After an upstream change, port it first. `ledger --write` then accepts the new hashes and keeps the statement
counts; `parity --write-statements` measures those again from a whole run.

`--gate 15,/health=11` asks 15 times less CPU of every endpoint and 11 times of one. A name that is no endpoint is an
error. With `--plant`, Node's own handlers stand where ours are measured, and the gate has to refuse them. The nightly
run of `parity.yml` does both.

## What a command needs

- **The Node server**, for all that compare with it: none. `src/node.rs` names the last commit that has it;
  the command builds that commit in `target/node-final` when it is not there, and fetches it if the clone lacks it.
  `--node-ref` (`BB_NODE_REF`) names another tag or commit, `--node-root` (`BB_NODE_ROOT`) a build in another checkout.
- **Node 20**: `node` on the path, or `BB_NODE`.
- **Postgres**: none. Without `--pg URL` (`BB_PG_URL`) the command starts one of its own from the installed programs, in
  the temporary folder, and stops it when it ends. Commands that run at the same time share it, and the one that
  started it stops it for all.
- **The template database**: none. It is what `brightboost-server release` and `seed` make of an empty one, and named
  after the hash of the migrations and the seed.
  `--template` (`BB_TEMPLATE`) uses an existing one, which is only ever cloned.
- **The Rust server**: none for `local`, `parity`, `coverage`, `fuzz` and `traffic`, which compile a development build of
  the sources as they are. `bench`, `finishes` and `undo` take `target/release/brightboost-server`, which you build.
  `--rust-bin` (`BB_RUST_BIN`) names another for any of them.

`--prefix` (`BB_DB_PREFIX`) and `--ports FROM-TO` (`BB_PORTS`) keep two checkouts on one machine apart.

`local` keeps its database until `--reset`. With `--fixtures` it loads the corpus's data and key instead, so that
`parity --left URL --right URL` can compare servers that are already running.

## The commands that touch real data

`seed`, `backfill` and `ledger check` work on `DATABASE_URL`, and `brightboost-server` has them too, for a deploy. They
read no `.env` file. Exit code 1 is a refusal or a finding, 2 is "could not run". They name learners by id only.

- **`ledger check`** takes finished activities and Pathways' XP events for the truth. An avatar or a total that has less
  is wrong, and `--repair` raises it, one learner to a transaction. One that has more is "cannot tell" and stays: a
  game's rounds, a gift and the rules of an earlier year are written down nowhere. It also fails when a game of the
  lesson sets is not in the database.
- **`verify`** needs one test account of each role: `--admin`, `--teacher`, `--student` and `--learner`, or
  `BB_VERIFY_ADMIN` and so on, as `EMAIL:PASSWORD`. The learner is one of Pathways. The student must be in a class of the
  teacher and have an activity left. Each run finishes one, and gives the student a new PIN: signing out only makes the
  browser forget its token, and a new PIN ends a session. A server takes twenty sign-ins from one address in fifteen
  minutes, and a run needs six.

## Add a command

A module with `OPTIONS` and one function that returns whether all is well, a line in `USAGE` and one above, and a
planted fault that makes it fail.
