> **Canonical for:** documentation map. Last verified against code: 2026-12-29.

# Docs map

One page per topic. A page says what it is canonical for in its first line; if two pages disagree, that one is right.

## Build and run

| Topic                                         | Page                                                                                                     |
| --------------------------------------------- | -------------------------------------------------------------------------------------------------------- |
| Set up your machine                           | [SETUP.md](../SETUP.md)                                                                                  |
| Contribute                                    | [CONTRIBUTING.md](../CONTRIBUTING.md)                                                                    |
| Rules for the code                            | [CLAUDE.md](../CLAUDE.md)                                                                                |
| Tests and guards                              | [TESTING.md](TESTING.md)                                                                                 |
| Deploy                                        | [DEPLOYMENT.md](../DEPLOYMENT.md)                                                                        |
| Operate: checks, smoke test, staging, trouble | [ops/runbook.md](ops/runbook.md)                                                                         |
| Secrets and variables                         | [repository-secrets.md](repository-secrets.md)                                                           |
| Security policy                               | [SECURITY.md](../SECURITY.md)                                                                            |
| Working with coding agents                    | [guides/ai-coding-practices.md](guides/ai-coding-practices.md), [prompting-guide.md](prompting-guide.md) |

## How it works

| Topic                              | Page                                                                                                     |
| ---------------------------------- | -------------------------------------------------------------------------------------------------------- |
| Every endpoint, generated          | [api.md](api.md)                                                                                         |
| The server, the tools, the content | The `README.md` of each folder in [`crates/`](../crates/), and [`seed/`](../seed/README.md)              |
| Progress and rewards               | [architecture/progress-integrity.md](architecture/progress-integrity.md)                                 |
| Rules that client and server share | [architecture/shared-code.md](architecture/shared-code.md)                                               |
| Grade bands                        | [architecture/grade-banding.md](architecture/grade-banding.md)                                           |
| Signing in from home               | [architecture/home-access-credentials.md](architecture/home-access-credentials.md)                       |
| Consent in Pathways                | [architecture/pathways-enrollment-consent.md](architecture/pathways-enrollment-consent.md)               |
| XP, badges and streaks             | [gamification.md](gamification.md)                                                                       |
| Analytics                          | [analytics.md](analytics.md)                                                                             |
| Text in four languages             | [i18n.md](i18n.md), [pathways-translation-status.md](pathways-translation-status.md)                     |
| The port from Node to Rust         | [port/PLAN.md](port/PLAN.md), [port/EVIDENCE.md](port/EVIDENCE.md), [port/HANDBOOK.md](port/HANDBOOK.md) |

## Product, teaching and partners

| Folder or page                                                                                                                                                 | What                                               |
| -------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------- |
| [`pilot/`](pilot/)                                                                                                                                             | For partners and evaluators, and the demo accounts |
| [facilitator-guide.md](facilitator-guide.md), [pathways-assessment.md](pathways-assessment.md)                                                                 | Pathways                                           |
| [`games/`](games/), [game-audit.md](game-audit.md), [design-principles.md](design-principles.md)                                                               | Game design                                        |
| [`accessibility/`](accessibility/), [safe-exploration-accessibility.md](safe-exploration-accessibility.md)                                                     | Accessibility                                      |
| [`frontend/`](frontend/), [brightboost-style-reference.md](brightboost-style-reference.md), [brightboost-homepage-v2-spec.md](brightboost-homepage-v2-spec.md) | Design of the client                               |
| [upper-elementary-mvp.md](upper-elementary-mvp.md)                                                                                                             | Grades 3–5                                         |
| [`internship-program/`](internship-program/), [team-workflow.md](team-workflow.md)                                                                             | The internship, and how the team works             |
| [roadmap-notes.md](roadmap-notes.md)                                                                                                                           | Ideas for later                                    |

`npm run docs:check` finds dead links and two pages for one topic.
