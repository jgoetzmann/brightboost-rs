# Security

> Canonical for: vulnerability reporting and secret-handling · Last verified: 2026-08-10

## Reporting a vulnerability

Do **not** open a public GitHub issue for security reports.

Email the maintainers (pod leads / Nathaniel) via the private Slack channel used for
security, or open a private report with the GitHub Security Advisories flow for this
repository when enabled.

Include: impact, reproduction steps, and whether an exploit is known in the wild. Do not
include production secrets or real student data in the report body if you can avoid it.

## Never commit secrets

- Do **not** commit `.env`, `.env.*`, credentials, API keys, tokens, or session secrets.
- Prefer `*.example` templates with placeholder values only.
- A test in `crates/scans` fails the build if any `.env*` file other than an `*.example`
  template is tracked. There are no exceptions (**#754**).
- Never paste real `.env` values into docs, fixtures, tests, commits, or PR descriptions.

See also [CONTRIBUTING.md](CONTRIBUTING.md) and [SETUP.md](SETUP.md).
