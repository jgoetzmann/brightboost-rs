> **Canonical for:** which repository rules are tests, and how to add one.
> Last verified against code: 2026-12-29.

# scans

Rules about the repository itself. `cargo test -p brightboost-scans` runs them.

| Test              | Rule                                                                                                                       |
| ----------------- | -------------------------------------------------------------------------------------------------------------------------- |
| `secrets_page.rs` | `docs/repository-secrets.md` lists every environment variable the code reads, and no other                                 |
| `ledger.rs`       | `port/routes.toml` lists every endpoint once and matches the live router                                                   |
| `api_page.rs`     | `docs/api.md` says what `port/routes.toml` says                                                                            |
| `doc_headers.rs`  | A canonical page has a real `Last verified` date; a crate with code has a README with the two lines                        |
| `env_files.rs`    | No `.env` file is tracked                                                                                                  |
| `node_is_gone.rs` | Outside history, nothing names Express, Prisma, `backend/` or the proxy to them                                            |
| `node_sources.rs` | The files kept from the Node server are the ones it ran, to the byte                                                       |
| `workflows.rs`    | Every action is pinned by commit, no token may write that need not, no two checks share a name, and the runbook lists them |

The live router needs the Node build, so that test is ignored by default and `parity.yml` runs it. Links, duplicate
topics and stray root pages are checked by `scripts/docs-check.mjs`.

## Add a rule

Write a function from file contents to a list of problems. Call it twice: on the repository, where the list must be
empty, and on a planted fault, where the test names what must be reported. An exception is a constant with its reason
beside it.
