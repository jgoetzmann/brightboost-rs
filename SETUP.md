> **Canonical for:** zero-to-running setup. Last verified against code: 2026-12-29.

# Local setup

From a fresh clone to the site on your machine. No secret and no account is needed: everything runs locally, on
made-up data.

## 1. Install

| Tool         | Version | Notes                                                                                                         |
| ------------ | ------- | ------------------------------------------------------------------------------------------------------------- |
| Node.js      | 20      | `.nvmrc` has it: `nvm install && nvm use`                                                                     |
| Rust         | pinned  | [rustup](https://rustup.rs). It reads `rust-toolchain.toml` and installs that version itself                  |
| A C compiler | any     | With `cmake` and `make`: two libraries of the server are written in C                                         |
| PostgreSQL   | 16      | The programs only: the tools start a server of their own. Ubuntu 24.04 packages 16; CI tests no other version |
| Git          | any     |                                                                                                               |

| On             | Command                                                                                         |
| -------------- | ----------------------------------------------------------------------------------------------- |
| Debian, Ubuntu | `sudo apt-get install build-essential cmake postgresql`                                         |
| macOS          | `xcode-select --install`, then `brew install cmake postgresql@16`; put its `bin` on your `PATH` |
| Windows        | Work inside WSL 2 and follow the line for Ubuntu. The tools stop servers with Unix signals      |

Clone into a path without spaces: Storybook cannot load its tests from one that has them.

No PostgreSQL programs? Start a server any way you like, in Docker for instance, and name it with `--pg`:

```bash
docker run --detach --name brightboost-db --publish 5435:5432 --env POSTGRES_PASSWORD=local postgres:16
cargo bright local --pg postgresql://postgres:local@localhost:5435
```

## 2. Run

```bash
npm ci
cargo bright local
```

The first time, this compiles the server for some minutes and prints nothing until it is done. Then it makes a database, fills it with the curriculum
and the demo accounts, and prints:

```text
server   http://localhost:3000   log …/target/local/server.log
```

Leave it running. In a second terminal:

```bash
npm run dev
```

Open <http://localhost:5173>. Vite sends every request for `/api` to the server on port 3000.

| Sign in as          | Where            | With                                 |
| ------------------- | ---------------- | ------------------------------------ |
| Teacher             | `/teacher-login` | `teacher@school.com` / `password123` |
| Student, just begun | `/student-login` | `student@test.com` / `password`      |
| Student with a code | `/class-login`   | `STARS1`, then an icon               |
| Learner in Pathways | `/student-login` | `marcus@test.com` / `marcus123`      |

[All demo accounts](docs/pilot/demo-accounts.md).

Mail, Slack messages and analytics go nowhere: they are printed where `cargo bright local` runs. A link to reset a
password is there too.

- **The database stays** until `cargo bright local --reset`. Its address is printed at the start, for `psql`.
- **After a change in Rust,** press Ctrl-C and start it again. The client reloads by itself. If you changed a query,
  [do this first](crates/server/README.md#queries), while it still runs.
- **An `.env` file is not needed.** `.env.example` lists what the client can be built with. The server reads none.

## 3. Test

```bash
npm run test:unit    # the client, a few minutes
cargo test           # the server and the tools, on databases made for each test
cargo bright check   # only what your change can break
```

Stop `npm run dev` first: some tests of the client start one of their own on its port.

`cargo test` finds PostgreSQL as `cargo bright local` does, or uses `BB_PG_URL`. [docs/TESTING.md](docs/TESTING.md)
says which kind of test goes where and how to run the browser suites.

## When something does not work

| You see                                               | Do                                                                                     |
| ----------------------------------------------------- | -------------------------------------------------------------------------------------- |
| `no Postgres programs found`                          | Install PostgreSQL, or pass `--pg` as above                                            |
| `the server did not start; see …`                     | Read that log. Most often port 3000 is taken: stop the other program                   |
| The page loads, everything on it fails                | `cargo bright local` is not running, or on another port                                |
| Requests go to `http://localhost:3000` without `/api` | `VITE_API_BASE` is set to a bare host. It must be `/api`, or unset                     |
| Vitest asks for a browser                             | You ran `npm test`. Run `npm run test:unit`, or `npx playwright install chromium` once |
| `Unsupported engine`, or odd errors from `npm ci`     | `node --version` must print 20                                                         |
| `ciWiring.test.ts` fails                              | Port 5173 is taken, or Cypress is not installed: `npx cypress install`                 |
| `EAFNOSUPPORT … :::5173`                              | The machine has no IPv6: `npm run dev -- --host 127.0.0.1`                             |
| A test of the client fails after five seconds         | The machine is busy: run that file alone, `npm run test:unit -- path/to/file`          |

## Two checkouts on one machine

Give the second one a database prefix and a port of its own:

```bash
cargo bright local --prefix two_ --port 3010
npm run dev -- --port 5183
```

Its client must find that server, which knows only the usual address of a client. Change the proxy in `vite.config.ts`,
and do not commit it:

```ts
target: "http://localhost:3010",
headers: { origin: "http://localhost:5173" },
```
