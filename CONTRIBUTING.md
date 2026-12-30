# Contributing to Bright Boost

> Canonical for: human contribution workflow · Last verified: 2026-12-29

[SETUP.md](SETUP.md) gets the site running. [CLAUDE.md](CLAUDE.md) has the rules for the code, for people and for
agents.

## From an idea to `main`

1. **Branch** from `main`, never push to it: `your-name/short-description`, for example `alice/fix-maze-maps-scoring`.
2. **Write the test first**, see it fail, then change the code. [docs/TESTING.md](docs/TESTING.md) says where it goes.
3. **Check** what you changed: `cargo bright check`.
4. **Commit** in the conventional form, the subject in lower case: `fix: cap Maze Maps score at 100%`. The kinds are
   `feat`, `fix`, `refactor`, `docs`, `style`, `test`, `chore`, `perf` and `ci`. A hook refuses files that Prettier
   would change (`npx prettier --write <file>`), and before a push another one runs `npm run verify`: the
   client only, up to the first failure, with port 5173 free.
5. **Open a pull request** with one change. Say what changed, the commands you ran with their output, and what could
   break. A change to what people see comes with a picture.
6. **One review** from a pod lead or Nathaniel, and every check green. [What a red one means](docs/ops/runbook.md#checks-on-a-pull-request).
7. **Merge** as a squash.

## What a reviewer looks for

- [ ] A test that fails without the change
- [ ] No English in the code: text is a key in all four languages ([docs/i18n.md](docs/i18n.md))
- [ ] It works on a phone and with the keyboard
- [ ] It looks like the code around it
- [ ] A new endpoint refuses a stranger ([crates/server](crates/server/README.md))

## Where client code goes

| Folder                    | What                                                                                                 |
| ------------------------- | ---------------------------------------------------------------------------------------------------- |
| `src/pages`               | A screen with a route                                                                                |
| `src/components`          | Everything smaller; `ui/` is shadcn, `games/` the games                                              |
| `src/hooks`, `src/lib`    | Hooks; functions without React                                                                       |
| `src/services`, `src/api` | Requests to the server                                                                               |
| `src/shared`              | Rules the server has too, in Rust ([why, and how they stay equal](docs/architecture/shared-code.md)) |
| `src/locales`             | All text                                                                                             |

Components are functions, and their files are in `PascalCase`; everything else is in `camelCase`. `npm run storybook`
shows components by themselves.

## People

- **Build Pod:** Alice (@alitlin) reviews its pull requests.
- **Experience Pod:** Catarina (@Cat-a-rina) reviews its pull requests.
- **Both,** when a change concerns both.

Labels, priorities and who works on what: [docs/team-workflow.md](docs/team-workflow.md).

> The repository is for code. Schedules, travel, availability and contacts are in Slack, never in a page, an issue or a
> pull request.

Stuck for more than 30 minutes? Ask in `#help` on Slack.
