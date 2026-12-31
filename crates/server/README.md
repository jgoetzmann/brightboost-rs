> **Canonical for:** how the HTTP server is put together and how a route joins it.
> Last verified against code: 2026-12-29.

# brightboost-server

Answers as the Express app did, byte for byte where a client can tell. The parity corpus
(`crates/parity`) decides whether it does; this page only says where things are.

| Module          | Holds                                                                                                       |
| --------------- | ----------------------------------------------------------------------------------------------------------- |
| `app`           | One request through every stage, in Express's order: headers, limits, CORS, body, session, guards, route    |
| `http::route`   | The table. A route lists its guards in the order they run                                                   |
| `http::reply`   | `Reply`, what a handler answers, and `Stop`, why it ended early. `?` on a database error is a logged 500    |
| `http::encode`  | ETags and compression. `Shared` keeps answers that are the same for everybody, `Opening` the start of one   |
| `http::limit`   | Every rate limiter, each with its own count                                                                 |
| `http::files`   | The built client: which page an address gets, as nginx chose it, and how `pack` compresses it for the image |
| `http::policy`  | What a browser may load and run: one policy for the API, as on Node, and one for the pages                  |
| `auth`          | Tokens, the session check, and who may read whose data                                                      |
| `js`, `js_date` | JSON, numbers, text and dates as V8 reads and writes them, tested against its output                        |
| `zod`           | The validation errors of Zod 3, word for word                                                               |
| `db`            | The pool, `Date` (prints as `toISOString`), `cuid()`, `rows!` for lists and the time limit of a transaction |
| `routes/*`      | One file per file of `backend/src/routes`, with its queries; a folder for Pathways, the largest             |
| `services/*`    | What several routes use. Mail, Slack and analytics leave through here, never inside a transaction           |
| `types`         | Only in tests: the answers of all routes as TypeScript                                                      |
| `release`       | What a deploy does first: the migrations, then `schema` compares the database with `migrations/schema.txt`  |

## Rules

- **A route is refused by default.** `tests/http.rs` walks the table: a guest, a forged token and a posing header
  are refused by every guarded route. An unguarded one belongs in `routes::public` or carries its reason.
- **Identity is `req.user()?`.** Never a body, a path or a header.
- **Numbers are `f64` or integers, never text.** Use `js::round` for `Math.round` and `js::utf16_len` for `.length`.
- **A handler's type is its answer.** `Answer<Name>` or `Answer<impl Typed>` for the JSON of a 2xx, `Answer` for none;
  a refusal is `Reply::refusal`. From these a test writes the client's types, `src/types/api.ts`
  (`BB_WRITE_GOLDEN=1 cargo test -p brightboost-server --lib types`). A struct derives `ts_rs::TS` for tests only.
- **What another request stores meanwhile is not written over.** Decide after the lock, or check when writing.
  `tests/races.rs` holds it; Node takes no such care, so the corpus cannot.
- **Statements stay within `port/routes.toml`.** Independent reads run together with `tokio::try_join!`.
- **Student data never goes to a log.** Log what failed, not for whom.
- **Nothing one person's answer holds is kept.** `Shared` and `Opening` are for what everybody gets; the statement is
  sent every time.

## The session check costs no extra trip

A signed-in user's role and session version are looked up on every request, before anything leaves. A route marked
`.reads()` does that beside or inside its own first statement. An ended session is refused whatever that found, and
if the handler never asked, the pipeline asks before the answer goes out.

| The first statement                         | Use                                                                          |
| ------------------------------------------- | ---------------------------------------------------------------------------- |
| Reads                                       | `req.read(…)`; `req.beside_session(…)` when the handler answers its failure  |
| Reads the caller's own `User` row anyway    | `req.read_with_session(…, \|found\| …)`, one statement for both              |
| Tests in its `WHERE` that the session lives | `req.proven(…)`: a row that comes back is the proof                          |
| Brings one row in any case, with `live`     | `req.proven_by(…, \|found\| found.live)`, for a list as one array per column |
| Writes, and cannot test that                | `req.writer().await?` first                                                  |

`proven` saves a statement when a row comes back, and costs a second trip when none does. So it is for writes, and for
reads that find something for everybody who may ask; a list that is often empty uses `req.proven_by(…)`. Forget the
test in the `WHERE`, and an ended session is answered: the corpus asks every guarded read again once all sessions have
ended.

## Writes

- One statement where one is enough: a common table expression finds, checks, changes and says which of these failed.
- Several belong in `db::in_time`, which undoes them after 5 seconds, as Prisma does. Lock first, then read what decides
  in a new statement: the locking one still sees the rows as they were.
- Never rely on two statements outside a transaction reaching the same connection: behind a pooler they may not
  (`db::Db`).
- A connection is kept for the next request only after work that came to its end. After an error or a request that
  was given up, `sqlx` gets it back and clears it first.
- Inside a transaction, use only its connection. A second one from the pool can wait for ever.
- Lock `Progress`, then `Avatar`, then abilities.

## Jobs

`jobs/*` run instead of the server, or before it at a deploy: `seed` ([seed](../../seed/README.md)), `backfill` and
`ledger check`. A job is one transaction, or one for each group of learners, so that one that fails leaves nothing half
done. What a finish is worth comes from `services::rewards` and `services::gamification`, never from the job.

## Migrations

`brightboost-server release` brings the database up to date and then serves. All of it happens in one transaction, or
nothing does, and the server does not start. `release --check` says what it would do and changes nothing.

It takes a database over from Prisma by Prisma's own list, on every start, and adds to that list what it runs itself. So
Node can come back at any time (`docs/port/HANDBOOK.md`). Then it compares every table, column, index, constraint, trigger, enum and function with
`migrations/schema.txt`. A difference that a query could notice stops the deploy and is printed with the statement that
repairs it.

To add a migration:

1. Write `migrations/<yyyymmddhhmmss>_<name>.sql`. It only adds: the release before it still runs while it is applied.
2. Add its line to the list of released files: `cd migrations && sha256sum <name>.sql >> released.txt`.
3. `BB_WRITE_SCHEMA=1 cargo test -p brightboost-server --test release` writes `schema.txt` anew. Read its diff.

A released file never changes: a test compares each with its line in `released.txt`. Each database keeps its checksum
and refuses another text.

## Queries

`sqlx::query!` checks each statement against a database when it compiles. Set `DATABASE_URL` to a migrated one, or leave
it unset to use the checked-in `.sqlx`. Until a changed query is in there, nothing compiles without a database, not even
`cargo bright`. So start `cargo bright local` before the change, or at least before you stop it, and in a second terminal:

```bash
cargo install sqlx-cli --version '^0.9' --locked --no-default-features --features postgres,rustls   # once
DATABASE_URL=… cargo sqlx prepare --workspace -- --all-targets
```

The address is what `local` printed after `postgres`, and it answers only while `local` runs. Commit `.sqlx` with the
change.
