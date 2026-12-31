> **Canonical for:** what the port changes on purpose, and the Node behaviour it keeps although it looks wrong.
> Last verified against code: 2026-12-30.

# Differences

A case of the corpus names the entry that explains what it expects of Rust, so a title stays as it is.

## Changed

- **What an act in Pathways earns is stored whole or not at all.** Node writes the XP event, the total, the goals and the
  badges one after another without a transaction. If one of them fails, or two requests of a learner overlap, it can keep
  a part, lose an update, pay the same act twice or answer 500. Rust stores all of it in one statement, and plays the act
  again if the learner has changed since they were read, so the total is always the sum of the events. Node can give each
  of these answers too, when nothing overlaps.
- **XP events and badges of one moment are listed latest id first.** Rust stores all events of an act at one moment; Node
  stores them milliseconds apart, and leaves the order of a tie to Postgres.
- **One damaged machine no longer hides the shelf.** Node answers `GET /api/great-work/machines` with 500 when a single
  stored machine does not parse. Rust leaves that one out and logs its id. The client checks each machine of the list and
  drops the whole list if one fails, so it could not show a damaged one anyway. Asked for by its id, it is still a 500.
  Held by `greatWorkMachines/a damaged machine on the shelf`.
- **A challenge solved twice at once is no error.** Two right answers of one learner can both find the challenge
  unsolved. Both servers pay the first. Node answers the second with 500, because the solve is stored by then; Rust tells
  it what it would hear a moment later: that the challenge is solved already. Held by
  `pathways_play/at once: one challenge solved twice`.
- **An IPv4 client is counted by its address, however it is written.** `::ffff:203.0.113.7` is an IPv4 address in IPv6's
  notation. Node counts IPv6 clients by the first 56 bits, which all such addresses share, so they spend one budget
  together. Rust counts each by its IPv4 address (upstream
  [#882](https://github.com/Bright-Bots-Initiative/brightboost/issues/882)). Held by
  `limiters/a client by its mapped address`.
- **The client's pages come as nginx sent them, with a policy that lets them work.** Upstream can serve the client in
  two ways: nginx, from `Dockerfile.frontend`, or Node with `SERVE_FRONTEND`. Of 265 addresses, 137 get another answer
  from one than from the other. The build is made for nginx, so Rust follows that: `app-shell.html` for sign-in and the
  app, where Node sends the front page; 404 for a wrong address, where Node says 200; `/teachers` goes to
  `/for-teachers`; and a file in `assets/` is kept, where Node has the browser ask again each time. nginx kept every
  script and picture for ten years. Rust keeps only those whose name changes with their content. The headers are Node's,
  and nginx sent none. Node's `Content-Security-Policy` stops the four Unity games, `/qubitgame`, the font, PostHog and
  the preview of a photo (which no page offers yet), so the pages have one that allows these. The API keeps Node's. Held
  by `crates/server/tests/files.rs` and, in Chromium, by `scripts/verify-served-pages.mjs`.

## Different on Rust

No client of ours can tell these apart. Everything else that differs is a bug, and the corpus reports it.

| What                                                          | Node                                                                      | Rust                                              | Held by                                                                          |
| ------------------------------------------------------------- | ------------------------------------------------------------------------- | ------------------------------------------------- | -------------------------------------------------------------------------------- |
| An empty 204                                                  | Sends `Content-Length: 0`, which HTTP forbids                             | Leaves it out                                     | `only_a_204_may_leave_out_its_length`                                            |
| Compressed bytes                                              | zlib's                                                                    | Others, which unpack to the same                  | The harness compares what they unpack to                                         |
| A file of the client, for a browser that accepts only deflate | Compressed for this request                                               | Sent as it is                                     | No case: every browser that takes deflate takes gzip                             |
| A part of a file of 1 KB or more                              | Compressed, so its length is lost                                         | Sent as it is                                     | `a_part_is_never_compressed`                                                     |
| A file added to the client while the server runs              | Served                                                                    | Unknown until the next start                      | No case: a release never changes them                                            |
| A number of more than 16 digits inside stored JSON            | Prisma changes the last digit                                             | Keeps the digits                                  | No case: no client sends one                                                     |
| JSON nested deeper than 128                                   | A 500 when it is stored                                                   | Stored, and refused beyond 2,000                  | `nesting_ends_before_the_stack_does`                                             |
| A JSON body in UTF-7, UTF-16 or UTF-32                        | Read                                                                      | 415                                               | `planted/a body in UTF-16`                                                       |
| A request target with characters no URL may hold              | Answered                                                                  | A bare 400 from the HTTP library                  | No case: browsers escape them                                                    |
| The development sign-in, in a release build                   | With `NODE_ENV` development or test                                       | Is not in the program                             | `only_a_debug_build_signs_a_developer_in`, the `e2e` job                         |
| A role that does not exist, in the development sign-in        | A user without rights: 403                                                | Nobody: 401                                       | No case: only a development build has it                                         |
| The database refuses connections                              | The error at once                                                         | The same error after up to 5 s of trying          | `server/the database refuses connections`                                        |
| A connection in use when the server is told to stop           | Kept 5 s; its next request gets a bare 503                                | Its answer says `Connection: close`, then closed  | `a_stop_waits_for_the_rest_of_a_request`                                         |
| A server whose own time zone is not UTC                       | Its zone decides when a week begins, and what a date without a zone means | Both are in UTC                                   | No case: the containers run in UTC, and the client sends dates that name no hour |
| A class or a training session goes while it is being changed  | 500                                                                       | 404, as a moment later                            | No case: chance decides                                                          |
| A training session given as an object, for a reflection       | 404 if none of the teacher's fits, else 500                               | 500, unless the object is empty                   | `pd/a reflection`                                                                |
| Two notes on one lab at the same moment                       | One can overwrite the other                                               | Both are kept                                     | `pathways_play/at once: a section finished twice, and a lab`                     |
| Pathways points one act earns                                 | Written moments apart                                                     | Written at one moment; the list orders ties by id | `pathways_play`                                                                  |

The scripts a deploy or a developer runs:

| What                              | Node                                                                 | Rust                                                       | Held by                                       |
| --------------------------------- | -------------------------------------------------------------------- | ---------------------------------------------------------- | --------------------------------------------- |
| A seed that fails                 | Leaves what it wrote before; goes on without families or demos       | Changes nothing, and says why                              | `a_seed_that_fails_changes_nothing`           |
| A reset of the browser tests      | Deletes, then may find that it cannot write                          | Changes nothing                                            | `somebody_elses_class_with_our_code_survives` |
| `[::1]` in the browser tests' URL | Not local                                                            | Local                                                      | No case                                       |
| The backfill                      | Prints names and emails; a failed learner keeps a part and is a line | Prints ids; a failed group keeps nothing, and exits with 1 | `crates/server/tests/backfill.rs`             |
| A `.env` file                     | Read by Prisma                                                       | Not read                                                   | No case                                       |

A transaction that takes longer than 5 seconds is undone and answers 500 on both.

## Ported as is

Each is what Node does today. The corpus holds the case unless the entry says otherwise.

### Kept on purpose

- **Work done again in Pathways is paid again.** A section, a quiz or homework that was set back and is then completed
  earns its XP a second time, and completing any section of a completed module sets it to `in_progress`. Paying once was
  considered for the port and turned down:
  - The payment is also a proof. A facilitator sees work from after the learner agreed to share only if its XP event is
    from after that ([the rules](../docs/architecture/pathways-enrollment-consent.md)). Without a second event, work that
    was done before and again after would stay hidden from the facilitator.
  - The app never sets work back; only a request made by hand does.
  - XP opens nothing, and no badge depends on it. What a learner could gain is a higher number and level, progress on
    the day's goals, and a place among the week's top learners on the facilitator's page.

  To pay once after all, a repeat must still write its event, with an amount of 0. Held by
  `pathways_play/work done again after consent, as the facilitator sees it`.

### Worth fixing upstream

- **The activity numbers of the admin page miss plays.** `GET /api/admin/metrics` counts `Progress` rows, one for each
  learner and activity: all of them as "started", those that are `COMPLETED` as "completed", and as "active" the learners
  with one that changed in seven days. An activity that was opened and left has no row, because the client sends no
  checkpoints. A replay changes the row only if its game sends a report; the others leave just a receipt
  (`ActivityFinishReceipt`). Upstream [#891](https://github.com/Bright-Bots-Initiative/brightboost/issues/891) waits for
  somebody to say what the numbers should count.

### Answers that depend on the process

- Modules are kept in memory for five minutes. `/api/module/:slug?structure=true` and `/api/progress/:studentId` have
  more fields if somebody asked for the whole module before. The expiry itself is not in the corpus: it is
  longer than a run.
- `/context` is kept for a minute, and a failure for five seconds.
- The date of the default daily goals is the day the process started.

### Order that no query asks for

These lists have no `ORDER BY`, or one that leaves ties, so Postgres decides: class and cohort rosters and login cards,
courses with their classes, class and cohort lists of a student or facilitator, everything about a facilitator's
learners, tracks and reports, modules and module families, assignments, creations, progress, glossary statistics,
professional development sessions and the impact report. `cargo bright parity --shuffle --all` names each request. A port
that asks in another way can return another order, and the corpus reports it.

### Small

- A benchmark with no questions divides by zero, and the answer has `null` where a percentage belongs.
- `/api/progress/:studentId` without a module asks for `stem-1`, which does not exist, and answers 400.
- `/api//profile` reaches the profile; `/api/%70rofile` does not.
- A blocked `Origin` answers 500, not 403.
