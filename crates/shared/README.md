> **Canonical for:** what `brightboost-shared` promises.
> Last verified against code: 2026-12-29.

# brightboost-shared

`src/shared/progression` in Rust, and the JavaScript semantics it and the engine rest on. `no_std`, pure, and without
dependencies.

| Module                                       | From                                                               |
| -------------------------------------------- | ------------------------------------------------------------------ |
| `progression::{advanced, stem_set_ids}`      | specialty modules, STEM set ids                                    |
| `progression::{lagoon, workshop, reedlight}` | the rules of those activities                                      |
| `js::number`                                 | `String(x)`, `Math.round`, `>>>`, `Object.is`                      |
| `js::json`, `js::string`                     | `JSON.parse`, `JSON.stringify`, `isDeepStrictEqual`, UTF-16 length |
| `string_enum!`                               | a union of string literals as an enum                              |

## Contract

- Every function gives what its TypeScript namesake gives, for every input the TypeScript type allows. Verdict
  strings and saved ids are the same text.
- JavaScript numbers are `f64`. Turn one into an integer only after `is_integer`.
- `Value` keeps what `JSON.parse` keeps: a repeated key has its first place and last value, index-like keys come
  first, and a lone surrogate survives. Parsing, printing, cloning, comparing and dropping do not recurse.
- `Value::deep_strict_equal` tells `0` from `-0`, as Node does. JSON text does not.

No XP or reward arithmetic is here, because none is in `src/shared`: it lives in the server.

`node crates/engine/oracle/run.mjs` compares every function with the TypeScript.
