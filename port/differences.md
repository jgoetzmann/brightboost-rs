> **Canonical for:** what the port changes on purpose, and the Node behaviour it keeps although it looks wrong.
> Last verified against code: 2026-12-29.

# Differences

## Ported as is

Each is what Node does today. The corpus holds the case unless the entry says otherwise.

### Worth fixing upstream

- **One damaged machine hides the whole shelf.** `GET /api/great-work/machines` answers 500 for a class when a single
  stored machine does not parse.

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
