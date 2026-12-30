> **Canonical for:** what "identical" means for the port, and how to add a case that proves it.
> Last verified against code: 2026-12-29.

# parity

Sends one corpus of requests to two servers and reports everything that differs. Each server gets its own database,
cloned from one template, and its own mail server and HTTP recorder. Run it with [`cargo bright`](../tools/README.md):

```sh
cargo bright parity pulse/              # one corpus file, on Node and on our server as the sources are now
cargo bright parity --right node        # Node against Node: the harness itself must be quiet
cargo bright planted                    # 32 planted differences, each of which must be reported
cargo bright fuzz                       # requests of the corpus with something changed
cargo bright coverage                   # branches of the endpoints that no case takes
```

With `--right node` a run says nothing about our server.

The reference runs on Node 20, like production. Other versions word `JSON.parse` errors differently, and clients see
those words, so anything else is refused. `BB_NODE` names the binary.

## What is compared

After every request: status, every header, the body, and every changed row of every table. At the end of a scenario:
mail, Slack messages, analytics events, rows written after the last answer, and how the process ended.

Left out, and why:

| Not compared                                      | Reason                                                                      |
| ------------------------------------------------- | --------------------------------------------------------------------------- |
| `Date`                                            | The clock. It must be well-formed and within a second of the request        |
| `Connection`, `Keep-Alive`                        | Between the server and the host's proxy; no client sees them                |
| The number in `RateLimit-Reset` and `Retry-After` | The clock. It must be whole seconds inside the limiter's window             |
| `Content-Length: 0` of a 204                      | HTTP forbids the header there, see [differences](../../port/differences.md) |
| Compressed bytes                                  | Encoders differ. `Content-Encoding` is compared, and so is the decoded body |
| Header name case and order, the reason phrase     | HTTP gives them no meaning                                                  |
| Line wrapping, transfer encoding and id of a mail | The mail library chooses them; decoded headers and body are compared        |
| What PostHog's library says about itself          | Its name and version                                                        |

`RateLimit-Limit` and `RateLimit-Remaining` are compared. `Content-Length` and `ETag` are recomputed from the body.

**Random and clock values are never blanked.** A new id, token, hash, join code or time becomes a name such as
`<cuid 2 in request 3>`, numbered by first appearance, if it is well-formed and its clock part lies inside a request.
Two swapped ids, a time with two decimals or a time from before the request therefore still differ. A value that
the template holds, or that fails a check, is compared as it is.

**Statements** are counted on the wire to Postgres. An answer below 400 that takes more than Node's fails the run
when the right side is not Node. A refusal may take more: the port may read beside the session check.

**A deliberate difference** is declared by the step it shows in. `differs` names its entry in
[differences](../../port/differences.md), under "Changed" or "Different on Rust", and the facts that differ, with
what each server answers:

```toml
{ get = "/api/a", expect = 500, differs = { entry = "The title in bold", node = { status = "500", body = "x" }, rust = { status = "200", body = "y" } } }
```

Against Rust, the run fails when both answer the same, when either answers something else, and when there is no such
entry. A fact is a line of a report: `status`, `body`, `header etag`; a header that is not there is `(absent)`. All that
is not named must be equal, and so must the changed rows. Node against Node, nothing may differ. A step with `chance` is
compared by its statuses: there, `differs` names the one answer of each server that is not like the other's.

`--pooler` runs both servers with `pgbouncer=true` behind a pooler of our own, which makes the connection forget
everything after every transaction. Statements are not counted then.

## Traffic

`cargo bright traffic` compares what a corpus cannot: thousands of requests by many people on one server and one
database. `traffic/school.sql` is the school, `traffic/sessions.toml` what its people do, and every endpoint occurs in an
hour of it. `--seed` decides the rest, so a run can be repeated. Requests go out in waves; those of one wave are sent at
once and do not touch each other's data, so the answers do not depend on which is first. `--minutes` is the time in the
school. Without `--pace` it passes as fast as the servers answer, an hour in about a minute; `--pace 1` is real
time. Each hour has new servers and a new database, so a run of any length keeps its size.

Any difference, a 429 and a failure of the left server fail the run. Lists that no query sorts are compared without their
order, are named in `UNSORTED` (`src/order.rs`), and are counted in the summary. Any other list in another order fails
the run, and the report says where it is. `--shuffle` stores the rows of the right database in a new order again and
again on the way, so that such a list shows itself in every run and not by chance. `--plant` puts a bug in the right
server that only shows when somebody plays a game twice.

## Requests nobody wrote down

`cargo bright fuzz` takes requests of the corpus, with their user and all that their scenario does before them, and
changes one or two things in each: a field or a query key left out, another, twice or nearly right; the body, its type,
framing or encoding; the path, an id, the caller, the method, a header (`src/mutate.rs`). `--seed` and the number of a
case decide everything, so `--seed 7 --case 1234` sends one request of a run again, and the report prints that command.
Endpoints are drawn alike, however many cases they have in the corpus.

After a case, what it changed is undone on both sides, so that one difference is reported once. Differences of one kind
are shown twice and then counted. What differs on purpose is known by a rule for the entry of `port/differences.md`, which
looks at what was sent and at both answers (`on_purpose` in `src/fuzz.rs`); no endpoint and no field is left out. The
table at the end says how often each kind of change was answered, was refused only after a handler had asked the database,
or failed: a kind that is never answered tests little.

`--plant` lets the first of two fields with one name count on the right server, and fails unless differences come from
there and from nowhere else. A difference that is found belongs in the corpus, as the smallest request that shows it.

A case never runs after its scenario renamed a table away, and the server must allow the sign-in for development (a build
with debug assertions), or all of `development/` differs.

## Limits

- Order that no query asks for comes from how Postgres stores rows. Both databases are stored alike, never analysed
  again and never tidied, so equal queries give equal order. `--shuffle` stores the right one in another order and shows
  which answers depend on it. Keep sort keys in fixtures distinct.
- Times are checked to the request, not to the millisecond.
- Requests sent at once are compared as a set, because which one wins is chance. Where even the set is chance, the
  case says what must be true afterwards instead (`chance`, `holds`).
- A row that is `hold`-en is passed on in order to two requests. Postgres lets a third overtake the second, and either of
  two go first that wait for a new unique key. Those must be interchangeable, or `chance`.
- Two servers given as URLs must share a database (`cargo bright local --fixtures`); rows are not compared, and
  scenarios that need their own server are skipped.
- `cargo bright coverage` does not measure what a file does once, while it loads. That leaves out `SERVE_FRONTEND`,
  which the port takes over in Step 4.

## Add a case

`corpus/<route file>.toml` holds scenarios, `corpus/_names.toml` the users and values, `fixtures/*.sql` the data.
Refusals (no token, 20 bad tokens, wrong roles) are generated for every endpoint from `port/routes.toml`.
`ended sessions/<user>` is generated from the corpus: one read of each endpoint, then every session ends, then the same
reads again, all refused.

```toml
[[scenario]]
name = "a teacher closes a class"       # shown as courses/a teacher closes a class
env = { NODE_ENV = "production" }       # over the defaults; `unset = ["NAME"]` removes one
as = "teacher"                          # default user of the steps
step = [
  { get = ["/api/a", "/api/b?x=1"], as = { teacher = 200, student = 403, guest = 401 } },
  { post = "/api/courses", json = { name = "Ünï", note = "<null>" }, expect = 201, save = { course = "/id" } },
  { delete = "/api/courses/{{course}}", expect = 204 },
]
```

1. Write the step with `expect = 0`. The run fails and prints what Node answers; check it against the TypeScript.
   `cargo bright parity --show <text>` prints every answer and the statements each server took.
2. Write that status. A step without one fails, so a case cannot pass by accident.
3. Run `cargo bright parity <file>/`, then `cargo bright coverage`. A branch nobody can reach goes in
   `branches/unreached.json` with the reason. An entry that is reached after all fails too.

| Key                                   | Meaning                                                                                                 |
| ------------------------------------- | ------------------------------------------------------------------------------------------------------- |
| `json`, `body`, `body_of`             | JSON in the order written; raw text; `["x", 60000]` repeats a text                                      |
| `but`                                 | The request once per change to `json`: `[{ name = 1 }, { name = "<absent>" }]`                          |
| `bodies`                              | The request once per raw text                                                                           |
| `"<null>"`, `"<raw:1e400>"`           | In `json`: a null; a text that TOML cannot say                                                          |
| `body_base64`, `content_type`         | Raw bytes; the type, or `"none"`                                                                        |
| `headers`, `without`                  | Replaces or removes a default header, `[["Origin", "null"]]`                                            |
| `save`, `save_header`, `save_mail`    | Keeps a JSON pointer, a header, or a regex group of the last mail as `{{name}}`                         |
| `repeat`                              | One after the other                                                                                     |
| `parallel`, `together`, `statuses`    | At once: n copies, or a list of steps, with how many of each status                                     |
| `hold`                                | On requests sent at once: a statement whose locks are held until all of them wait, in the order written |
| `keep`                                | Commits what `hold` did instead of undoing it: somebody else was first                                  |
| `chance`                              | On requests sent at once: only the statuses are compared, and `hold` has no order                       |
| `gone`                                | With `hold`: the clients hang up while they wait, and only what is done all the same is compared        |
| `holds`                               | A query that must be true on both databases                                                             |
| `differs`                             | Rust answers something else on purpose, [see above](#what-is-compared)                                  |
| `outside`                             | `{ mail = "refuse" }`, also `slack` and `analytics`; `"reject"`, `"stall"`, `"ok"`                      |
| `reached`                             | `{ slack = 3 }`: waits until it was called that often. Before `outside`, where an answer does not wait  |
| `from`                                | `from = 2`: the second client address, for limiters that count by address                               |
| `sql`                                 | Runs on both databases: change data, or rename a table away to see the failure                          |
| `db`                                  | `"refuse"`, `"stall"` or `"ok"`: what the connection to Postgres does                                   |
| `lock`                                | Locks a table during the request, longer than the server waits                                          |
| `as = "bad:expired"`, `as = "raw:…"`  | A token by its fault (`src/auth.rs`); a literal `Authorization` value                                   |
| `{{id:student}}`, `{{token:student}}` | A user's id and token                                                                                   |
| `{{times:101:x}}`                     | The text 101 times                                                                                      |
| `{{at:-3}}`                           | The time three hours before the run                                                                     |

A scenario of read-only requests shares a server with others and fails if a row changes. Any other, or one with
`own = true`, gets a fresh clone and a fresh server.

A new kind of comparison goes in with its planted difference in `src/plant.rs`.
