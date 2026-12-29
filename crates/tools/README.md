> **Canonical for:** the `cargo bright` commands.
> Last verified against code: 2026-12-29.

# tools

`cargo bright` without a command prints the options.

| Command               | What it does                                                                                                                      | Fails when                                                          |
| --------------------- | --------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------- |
| `check [--since REF]` | Runs the checks that the files changed since `origin/main` can break; `--list` names them                                         | One of them fails                                                   |
| `local`               | Starts the servers on a seeded database, with a new key; mail and analytics are printed                                           | A server ends by itself                                             |
| `parity [text]`       | Replays the scenarios and requests whose name has the text ([parity](../parity/README.md))                                        | Anything differs, or Rust asks Postgres more                        |
| `planted`             | Plants differences and expects a report for each                                                                                  | One goes unnoticed                                                  |
| `bench [name]`        | Times the same requests on both servers: CPU of the server alone, requests a second, latency                                      | With `--gate N`: under N times, or a slower median                  |
| `finishes`            | Lets many learners finish activities at once, some twice, then adds up every ledger                                               | A ledger is wrong, or `--gate N` is not met                         |
| `undo`                | Hands every route back to Node and takes them again while learners finish activities, and signs in on either server for the other | One is refused, a ledger is wrong, or the wrong server did the work |
| `traffic`             | Sends the sessions of a made-up school to both servers ([parity](../parity/README.md))                                            | An answer, a row, a mail or an event differs                        |
| `coverage`            | Names the branches of the endpoints that no case takes                                                                            | One has no reason in `unreached.json`                               |
| `ledger [--write]`    | Compares `port/routes.toml` with the live router, or writes it                                                                    | They differ                                                         |
| `sync`                | Compares the hash of every Node source with the one its routes were recorded from                                                 | A source changed; it names the routes                               |

After an upstream change, port it first. `ledger --write` then accepts the new hashes and keeps `state` and the
statement counts; `parity --write-statements` measures those again from a whole run.

## What a command needs

- **The Node build**: `npm ci` here and in `backend/`, then `npm run build:railway` in `backend/`. `--node-root`
  (`BB_NODE_ROOT`) uses a build in another checkout.
- **Node 20**: `node` on the path, or `BB_NODE`.
- **Postgres**: none. Without `--pg URL` (`BB_PG_URL`) the command starts one of its own from the installed programs, in
  the temporary folder, and stops it when it ends. Commands that run at the same time share it, and the one that
  started it stops it for all.
- **The template database**: none. It is built from the migrations and the seed and named after their hash.
  `--template` (`BB_TEMPLATE`) uses an existing one, which is only ever cloned.
- **The Rust server**, for `--right rust`, `bench` and `finishes`: `target/release/brightboost-server`, or `--rust-bin` (`BB_RUST_BIN`). It
  gets the settings of `docs/repository-secrets.md` and, in `NODE_UPSTREAM`, a Node on the same database for the
  routes it does not own yet. `local` puts it in front of Node as soon as the binary exists.

`--prefix` (`BB_DB_PREFIX`) and `--ports FROM-TO` (`BB_PORTS`) keep two checkouts on one machine apart.

`local` keeps its database until `--reset`. With `--fixtures` it loads the corpus's data and key instead, so that
`parity --left URL --right URL` can compare servers that are already running.

## Add a command

A module with `OPTIONS` and one function that returns whether all is well, a line in `USAGE` and one above, and a
planted fault that makes it fail.
