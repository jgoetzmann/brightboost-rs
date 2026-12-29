# BrightBoost

> Canonical for: project front door · Last verified: 2026-12-29

A STEM learning platform for K-8 classrooms, after-school programs and teen Pathways, in English, Spanish,
Vietnamese and Chinese. Character-driven stories, small games, and a teacher dashboard to assign and follow the
work.

## Run it

```bash
git clone <this repository>
cd <its folder>
npm ci
cargo bright local   # the server, on a database of its own
npm run dev          # in a second terminal: the client, on http://localhost:5173
```

[SETUP.md](SETUP.md) says what to install first, who to sign in as, and what to do when something does not work.

## How it is built

| Part     | Technology                                       | Where                                               |
| -------- | ------------------------------------------------ | --------------------------------------------------- |
| Client   | React 18, TypeScript, Vite, Tailwind, i18next    | `src/`                                              |
| Server   | Rust: axum and sqlx                              | [`crates/server`](crates/server/README.md)          |
| Database | PostgreSQL                                       | [`migrations/`](crates/server/README.md#migrations) |
| Content  | The curriculum and the demo accounts, as JSON    | [`seed/`](seed/README.md)                           |
| Tools    | `cargo bright`: run, seed, compare, check        | [`crates/tools`](crates/tools/README.md)            |
| Games    | React in `src/components/games`; three are Unity | `unity-*/`, built into `public/games`               |

One image holds the server and the client it serves. Until December 2026 the server was written for Node;
[docs/port](docs/port/PLAN.md) is the record of the change.

## Where to read on

| You want to               | Read                                                                                        |
| ------------------------- | ------------------------------------------------------------------------------------------- |
| Change something          | [CONTRIBUTING.md](CONTRIBUTING.md), [CLAUDE.md](CLAUDE.md): the rules for people and agents |
| Find an endpoint          | [docs/api.md](docs/api.md)                                                                  |
| Write or run a test       | [docs/TESTING.md](docs/TESTING.md)                                                          |
| Deploy, or fix a deploy   | [DEPLOYMENT.md](DEPLOYMENT.md), [docs/ops/runbook.md](docs/ops/runbook.md)                  |
| Report a security problem | [SECURITY.md](SECURITY.md)                                                                  |
| Anything else             | [docs/README.md](docs/README.md), the map of all pages                                      |
