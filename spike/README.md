# Spike

Disposable measurement code behind [docs/port/EVIDENCE.md](../docs/port/EVIDENCE.md). **Not product code:** it
covers 8 endpoints, refuses what it does not port, and Step 1 deletes it once `crates/parity` replaces it.

| Path      | What it is                                                                                                           |
| --------- | -------------------------------------------------------------------------------------------------------------------- |
| `server/` | The axum slice (`VARIANT=straight`, `folded` or `cached`) and `delay-proxy`, a fixed round trip in front of Postgres |
| `engine/` | The Great Work engine: `engine trace` prints results and full traces, `engine bench` times runs                      |
| `bench/`  | Parity checks, load scripts, `pgbench` floors, the machine generator                                                 |
| `data/`   | Raw results                                                                                                          |

Needs Postgres 16 with `pg_stat_statements` on port 5435 (user `postgres`, trust, a throwaway database
`brightboost_test`, migrated and seeded), a built Node backend, `wrk`, `psql` and `pgbench`.

```sh
export BRIGHTBOOST=$(git rev-parse --show-toplevel)
cd spike && cargo build --release && cd bench
./start-node.sh &                          # :3000
./start-rust.sh straight 3101 &  ./start-rust.sh folded 3102 &
node mktok.mjs                             # tokens for the load scripts
node parity.mjs && node parity-write.mjs   # must match before any timing counts
./load.sh folded 3102 <pid> 64 2           # throughput, p50, p99, CPU per request
./wload.sh folded 3102 <pid> 32 3 1500     # first completions, then a ledger check
./rtt.sh 5000 3300  &&  ./rtt-pooler.sh 5000 3400
../../node_modules/.bin/esbuild entry.ts --bundle --format=esm --platform=node --outfile=fixtures.mjs
node gen.mjs 11 2500 && ../target/release/engine trace < c11.jsonl | cmp - e11.txt
```

The scripts only insert into the database (fresh students for each run) and never remove rows.
