> **Canonical for:** how the HTTP server is put together and how a route joins it.
> Last verified against code: 2026-12-29.

# brightboost-server

Answers as the Express app did, byte for byte where a client can tell. The parity corpus
(`crates/parity`) decides whether it does; this page only says where things are.

| Module          | Holds                                                                                                      |
| --------------- | ---------------------------------------------------------------------------------------------------------- |
| `app`           | One request through every stage, in Express's order: headers, limits, CORS, body, session, guards, route   |
| `http::route`   | The table. A route lists its guards in the order they run                                                  |
| `http::reply`   | `Reply`, what a handler answers, and `Stop`, why it ended early. `?` on a database error is a logged 500   |
| `http::limit`   | Every rate limiter, each with its own count                                                                |
| `http::proxy`   | What this server does not own goes to `NODE_UPSTREAM`. `NODE_ROUTES` hands routes back without a new build |
| `auth`          | Tokens, the session check, and who may read whose data                                                     |
| `js`, `js_date` | JSON, numbers, text and dates as V8 reads and writes them, tested against its output                       |
| `zod`           | The validation errors of Zod 3, word for word                                                              |
| `db`            | The pool, `Date` (prints as `toISOString`), `cuid()` and the time limit of a transaction                   |
| `routes/*`      | One file per file of `backend/src/routes`, with its queries; a folder for Pathways, the largest            |
| `services/*`    | What several routes use. Mail, Slack and analytics leave through here, never inside a transaction          |

## Rules

- **A route is refused by default.** `tests/http.rs` walks the table: a guest, a forged token and a posing header
  are refused by every guarded route. An unguarded one belongs in `routes::public` or carries its reason.
- **Identity is `req.user()?`.** Never a body, a path or a header.
- **Numbers are `f64` or integers, never text.** Use `js::round` for `Math.round` and `js::utf16_len` for `.length`.
- **Statements stay within `port/routes.toml`.** Independent reads run together with `tokio::try_join!`.
- **Student data never goes to a log.** Log what failed, not for whom.

## The session check costs no extra trip

A signed-in user's role and session version are looked up on every request, before anything leaves. A route marked
`.reads()` does that beside or inside its own first statement. An ended session is refused whatever that found, and
if the handler never asked, the pipeline asks before the answer goes out.

| The first statement                                     | Use                                                                         |
| ------------------------------------------------------- | --------------------------------------------------------------------------- |
| Reads                                                   | `req.read(…)`; `req.beside_session(…)` when the handler answers its failure |
| Reads the caller's own `User` row anyway                | `req.read_with_session(…, \|found\| …)`, one statement for both             |
| Writes, and tests in its `WHERE` that the session lives | `req.proven(…)`: a row that comes back is the proof                         |
| Writes, and cannot test that                            | `req.writer().await?` first                                                 |

## Writes

- One statement where one is enough: a common table expression finds, checks, changes and says which of these failed.
- Several belong in `db::in_time`, which undoes them after 5 seconds, as Prisma does. Lock first, then read what decides
  in a new statement: the locking one still sees the rows as they were.
- Never rely on two statements outside a transaction reaching the same connection: behind a pooler they may not
  (`db::Db`).
- Inside a transaction, use only its connection. A second one from the pool can wait for ever.
- Lock `Progress`, then `Avatar`, then abilities.

## Queries

`sqlx::query!` checks each statement against a database when it compiles. Set `DATABASE_URL` to a migrated one, or leave
it unset to use the checked-in `.sqlx`. After changing a query:

```bash
cargo sqlx prepare --workspace -- --all-targets
```
