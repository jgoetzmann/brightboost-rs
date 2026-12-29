> **Canonical for:** the content the seed writes, and how to change it.
> Last verified against code: 2026-12-29.

# seed

The curriculum and the demo accounts, as data. `cargo bright seed` and `brightboost-server seed` write them
(`crates/server/src/jobs/seed`). Edit these files by hand: nothing generates them.

| File              | What is in it                                                                                    |
| ----------------- | ------------------------------------------------------------------------------------------------ |
| `curriculum.json` | Abilities, and modules with their unit, lesson and activities                                    |
| `families.json`   | Module families with a variant for each grade band                                               |
| `demo.json`       | Made-up accounts with their classes, progress, creations and Pathways. Never put a real one here |

## Change something

1. Edit the file. A misspelled key or name fails `cargo test -p brightboost-server seed`.
2. `BB_WRITE_GOLDEN=1 cargo test -p brightboost-server --test seed` writes the rows a database gets to
   `crates/server/tests/seed`. Their diff in the pull request is what your change does.

The files are compiled into the program, so a change needs a new build. The order in a file is the order in the
database, which some lists show: add at the end, unless you mean another place.

## What a second run does

The seed looks for what it wrote before. What it finds, it changes only where the file says so.

- **Modules** are found by `slug`. Title, description and level are written again, and the module is published. Its unit
  and lesson are found by `find`: `id`; `title`; or `first`, whatever they are called, and then leftovers beyond the last
  activity are deleted.
- **Activities** are written again. With `"refresh": "empty"` only one without content is, since teachers write their own
  rounds into it; with `"never"` none is. `removed` names activities to delete, by title.
- **Abilities** are made once, in an empty table.
- **Families** are found by `key`, variants by family, band and version. The status of a `k2` variant stays as it is in
  the database.
- **Demo accounts** are found by email, or by id without one; classes and cohorts by `joinCode`. `refresh` names the
  columns that are written again. Everything else about them stays.

To retire a module, unpublish it in a migration: a module that is no longer in the file stays in every database.

Which databases may be written to or emptied, and the variables that decide: [DEPLOYMENT.md](../DEPLOYMENT.md).
