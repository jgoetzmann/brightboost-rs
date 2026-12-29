> **Canonical for:** what `brightboost-engine` promises, and how it is proved equal to the TypeScript engine.
> Last verified against code: 2026-12-29.

# brightboost-engine

The Great Work engine: `src/shared/greatwork-engine` in Rust, `validation.ts` included. The server runs a submitted
machine with it before it saves the machine or credits a student.

## Contract

- **Same answers.** For any JSON the TypeScript accepts, the result, every tick's state and every trace are the
  same bytes as `JSON.stringify` makes of TypeScript's. For any other, the findings are the same codes and paths
  in the same order. TypeScript's quirks are part of this.
- **Pure.** `no_std`: no clock, I/O, threads, randomness or hash-ordered collection, and no dependency but
  `brightboost-shared`. A caller with a deadline passes `should_stop`.
- **No unchecked machine.** `Machine` and `StudioDraft` can only be made by their `parse`, so whatever holds one
  may run it.
- **No panic, no recursion** on input, however it nests.

## Use

| TypeScript                                 | Rust                                                            |
| ------------------------------------------ | --------------------------------------------------------------- |
| `parseStudioDraft(content)`                | `StudioDraft::parse(Value::parse(text)?)?`                      |
| `verifyStudioDraft(draft, shouldStop)`     | `draft.verify(should_stop)?`                                    |
| `greatWorkMachines.ts`: the row it saves   | `title`, `level`, `value`, `personal_best_key`, `verified_json` |
| `greatWorkCompletion.ts`: may this finish? | `draft.finishes(solved, counts)`                                |
| `validateMachine(level, program)`          | `Machine::parse(&level, &program)`: `Err` holds the findings    |
| `runMachine(level, program)`               | `run(&machine)`, then `stringify()`                             |
| `createSimState`, `step`, `resultOf`       | `Simulation::new`, `step`, `result`                             |

Read request bodies with `js::Value` and print numbers with `js::number`. serde_json and `format!` disagree with
JavaScript on repeated keys, lone surrogates, `1.0`, `-0` and which of two equally short decimals to print.

Tracks (`kind: "track"`, `MOVE_*`, `PIVOT_*`) are refused, as in TypeScript, so `Machine` has no such part.

## Proof

| Run                                     | What it does                                                                    |
| --------------------------------------- | ------------------------------------------------------------------------------- |
| `cargo test`                            | The 14 goldens and unit tests. No Node.                                         |
| `node crates/engine/oracle/run.mjs`     | The real TypeScript and this crate answer the same questions. About a minute.   |
| `node crates/engine/oracle/mutants.mjs` | Plants 38 bugs, one at a time, and requires that the run above catches each.    |
| `node crates/engine/bench/bench.mjs`    | Times both on eight machines. Fails under 40 times.                             |
| `node crates/engine/oracle/goldens.mjs` | Rewrites `tests/goldens.tsv` after the TypeScript changes. `run.mjs` says when. |

`run.mjs` compares 24,000 valid machines tick by tick, 24,000 invalid ones, 8,000 studio drafts through the
server's own `saveMachine` and `finishGreatWork`, and every function of `brightboost-shared`. It prints its seed,
and it fails if a run did not exercise what its list of minimums names. `--seed` tries another.

Four of the planted bugs cannot change any valid machine. `mutants.mjs` gives the reason beside each, and fails
if one of them is ever caught.
