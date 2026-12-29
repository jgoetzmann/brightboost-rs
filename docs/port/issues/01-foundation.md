<!-- title: Patch (part 1 of 4): Rust workspace, parity harness and the Great Work engine -->
<!-- labels: architecture -->

Part of the tracking issue. Users see nothing: no product code calls any of this yet.

- [ ] Workspace, pinned toolchain, `deny.toml`, lints; `rust` and `web` jobs, path scoping, superseded runs canceled
- [ ] `CLAUDE.md` from `docs/port/CONTRACT.md`; `AGENTS.md` points to it; `docs/agents/`, adapters and `prompts/` removed
- [ ] `crates/engine` from `spike/engine`, plus the validator the spike left out
- [ ] `crates/shared`: progression and reward arithmetic
- [ ] `crates/parity` from `spike/bench`, with a corpus for all 164 endpoints
- [ ] `cargo bright local`: Postgres, Node and Rust with one command, generated keys, no secrets
- [ ] `port/routes.toml` and `cargo bright sync`
- [ ] `crates/wasm`, loaded only on the Great Work route, at most 60 KB gzipped, or the client keeps its engine
- [ ] `crates/scans`: the secrets page, the route ledger, one page per topic
- [ ] `spike/` deleted

**Gate**

- [ ] 14 goldens and 10,000 generated machines byte-identical to TypeScript, invalid machines refused with the same code
- [ ] Every planted bug caught
- [ ] Engine at least 40× native on every bench case
- [ ] The corpus is identical Node against Node, twice
- [ ] Pull request CI under 8 minutes

**Undo:** revert. Nothing depends on it.
