> **Canonical for:** who may write progress, what a finish earns, and the set-lock boundary. Last verified against code: 2026-12-29.

# Progress integrity

`Progress` rows decide rewards, the level, repairs of an avatar, the specialty, the module maps, reports and the
student's numbers. `Progress.activityId` has no foreign key to `Activity` (#918), so the endpoints that write are what
keeps the table honest.

## Who writes

| Endpoint                               | Writes                                                                          | Only if                                                                                                                                                                                            |
| -------------------------------------- | ------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `POST /api/progress/complete-activity` | `COMPLETED`, rewards, level, abilities, in one transaction; then the best score | The activity exists (404); `moduleSlug` and `lessonId` are those of its own chain (400); BioTrail's prerequisite holds (400, 403); `result.gameKey` is the activity's game or an alias of it (400) |
| `POST /api/progress/checkpoint`        | An `IN_PROGRESS` row, `timeSpentS`                                              | It is the learner's own (403); it does not say `completed: true` (400); the same chain and prerequisite                                                                                            |

Both store the `moduleSlug` and `lessonId` of the activity, never those of the request (#876).

A checkpoint never changes a status, so a row that is `COMPLETED` stays so. One endpoint completes, because everything
else trusts the status:

| What reads it                                                   | Trusts                            |
| --------------------------------------------------------------- | --------------------------------- |
| The level, 1 + half the finished activities                     | The count of `COMPLETED` rows     |
| A new avatar, and the repair of one without XP                  | The count of `COMPLETED` rows     |
| `GET /avatar/specialty-status`, `POST /avatar/select-archetype` | The `COMPLETED` ids of STEM set 3 |
| Module map, reports, student numbers, assignments               | `moduleSlug`, `lessonId`, status  |

## What a result means

`result.gameKey` decides how the report of a game is checked and which `GamePersonalBest` it can raise. It must be the
game in `Activity.content.gameKey`, or another name the client has for the same one (`crates/server/src/services/games.rs`).
An activity without a game takes none.

Points are the game's own. Nothing compares `score` with `total` beyond what the reward uses.

## What the server does not enforce

- **The locks of sets 1, 2 and 3 are only shown** (#856, decided by the owner). Finishing an activity of a locked set is
  accepted. The one prerequisite the server checks is BioTrail's: its specialty, and all of set 3.
- **A teacher may assign any module** (#856). Finishing it passes the same checks as ever.
- **All five games of set 3 count toward Mastery:** Boost Track Builder, The Great Work, Echo Avenue, Waterworks and
  Biome Buddy. All five together open the choice of a specialty. An activity of a specialty never counts as one of
  them (`src/shared/progression/stemSetIds.ts`, `crates/shared`).

## The reward, and its locks (#877, #878)

`reward` in `crates/server/src/services/rewards.rs`, in one transaction:

1. **Claim.** One statement makes the `Progress` row `COMPLETED` if it was not, and then locks the learner's `Avatar`
   row. If it was, nothing is written, and the request answers as a replay.
2. **Pay.** XP, meters and the level go into the locked row. The XP of a finish is known before: `XP_PER_ACTIVITY`, 1.2
   times that for a learner with a class of grades 3–5, which is read from the enrollments and never from the request
   (#628). A partly played game earns its part, never more than the whole. The level is counted by this statement, which
   starts after the wait for the lock, so of two finishes at once the second counts the first.
3. **Abilities,** when a specialist reached a new level.

Then it commits. Analytics and the records come after, and cannot undo it. If anything fails, the claim is undone with
the rest, the answer is 500, and a retry earns everything once.

`xpDelta` and `levelDelta` are the difference to the locked row. If the request also made the avatar, what that brought
is added.

**Records.** `record`, in the same file, keeps a learner's best score, longest streak and most rounds of each game in
`GamePersonalBest`. They only rise, also when two plays end at once (#809); `lastScore` is the last play. They bring no XP.

**Order of locks: `Progress`, then `Avatar`, then abilities.** Two finishes of one activity wait at the `Progress` row,
and the second finds nothing to do. Two of different activities wait at the `Avatar`. Nobody waits in a circle.

Others that write an `Avatar`:

| What                            | How                                                                                                           |
| ------------------------------- | ------------------------------------------------------------------------------------------------------------- |
| The repair in `GET /avatar/me`  | One conditional statement: it matches nothing if a reward came in between                                     |
| The first avatar of a learner   | One insert, for one of the requests that try; the others read it                                              |
| `POST /avatar/select-archetype` | One statement that matches only a `GENERAL` avatar, then the abilities. Of several choices at once one counts |
| `ledger check --repair`         | Locks in the same order, and only raises                                                                      |

`cargo bright finishes` finishes many activities at once and adds up every ledger.
