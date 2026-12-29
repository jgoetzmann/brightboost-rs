> **Canonical for:** how a deploy works and how to set one up. Last verified against code: 2026-12-29.

# Deployment

One image, built from `Dockerfile`, holds the server and the client it serves. It needs a PostgreSQL database and
nothing else. When a deploy goes wrong, read the [runbook](docs/ops/runbook.md).

| Part     | Where             |
| -------- | ----------------- |
| Site     | Railway           |
| Database | Supabase Postgres |

**This describes the Rust server.** Until upstream has taken it over, production runs the Node server, as upstream's own
`DEPLOYMENT.md` says. The change from one to the other is in the
[port-over handbook](docs/port/HANDBOOK.md#cutover-runbook).

## What a deploy does

1. A push to `main` makes Railway build the image: the client with Vite, the server with Cargo.
2. The container starts `brightboost-server release`. In one transaction it runs the migrations that are missing and
   compares the whole schema with the one the queries were checked against. If anything is wrong it says what and how to
   repair it, changes nothing, and exits; Railway keeps the version before.
3. It runs the jobs that a variable asks for (below), then serves.

It prints:

```text
[release] ran migration 20261213210000_machine_workshop
[release] the schema is the one this release needs
[release] no seed: RUN_SEED is not true
Server running on port 3000
```

To go back, deploy the image before. The schema only gains, so an older release works on a newer database.

## Variables

[repository-secrets.md](docs/repository-secrets.md) lists every one. A deploy needs these. Without `DATABASE_URL` or
`SESSION_SECRET` the server says so and does not start.

| Variable         | Value                                                                                            |
| ---------------- | ------------------------------------------------------------------------------------------------ |
| `DATABASE_URL`   | The session pooler, port 5432. [Why, and what else works](docs/port/PLAN.md#database-connection) |
| `DIRECT_URL`     | A session connection for migrations; the same one will do                                        |
| `SESSION_SECRET` | `openssl rand -hex 32`. Keep it: a new one signs everyone out                                    |
| `SERVE_FRONTEND` | `true`                                                                                           |
| `FRONTEND_URL`   | The public address, for links in mail                                                            |

`VITE_*` variables are read while the image is built. The `Dockerfile` names the ones it takes; without them it is right
for a site on one address.

## Set one up

1. **Database.** Make a project on Supabase. Under **Connect**, copy the session pooler's URL and end it with
   `?sslmode=require`.
2. **Service.** Make a Railway project from the GitHub repository. It finds the `Dockerfile`.
3. Set the variables above, and `/api/ready` as the health check of the deployment. It answers 200 when the database
   does, and 503 within 1.5 seconds when not. Something that watches only the process asks `/health`.
4. Give Railway more seconds before it kills an old container than `SHUTDOWN_GRACE_MS`, 8000 milliseconds by default:
   in that time the old one finishes its requests and sends its last events.
5. Deploy, then do what the runbook says for [after a deploy](docs/ops/runbook.md#after-a-deploy).
6. Fill an empty database once, as below.

Any other host works the same way: `docker build --tag brightboost .`, and run it with the variables.
`scripts/check-image.sh brightboost` tries an image on a database of its own.

## Fill the database

The seed writes the curriculum and the demo accounts. It is for an empty database: on every run it also **sets the demo
accounts' passwords again**, and those are public. Each switch counts only as exactly `true`.

| Variable                    | What `true` does                                                              |
| --------------------------- | ----------------------------------------------------------------------------- |
| `RUN_SEED`                  | The deploy runs the seed before it serves                                     |
| `SEED_ALLOW_PRODUCTION`     | The seed may write to a database that is not on this machine                  |
| `SEED_RESET`                | The seed **empties its tables first**, people and progress included           |
| `RUN_GAMIFICATION_BACKFILL` | The deploy pays for work in Pathways from before there was XP. Safe to repeat |

1. Set `RUN_SEED` and `SEED_ALLOW_PRODUCTION`, and deploy.
2. The log says what it wrote. `refusing to seed` names what is missing.
3. Remove both variables, and see `no seed: RUN_SEED is not true` in the next deploy.

A seed that fails changes nothing, and the server starts all the same.

**What is emptied.** Never a database on another machine or with `NODE_ENV=production`, unless `SEED_RESET=true`. By
itself the seed empties only a local database with `test`, `tests` or `e2e` as a word of its name: `brightboost_test` is
one, `contest` is not. `SEED_RESET=false` forbids that too. The first lines say what was decided and why.

## Donations

`/donate` starts at $2,023 of $3,000. Without a checkout it shows the nonprofit's address,
`info@brightbotsint.org`.

| Variable                | Value                                                                                                                            |
| ----------------------- | -------------------------------------------------------------------------------------------------------------------------------- |
| `DONATION_CHECKOUT_URL` | The nonprofit's public checkout, HTTPS. `VITE_DONATION_URL`, for the build, is the same address for when the API does not answer |
| `DONATION_CAMPAIGN_ID`  | What the payment provider calls this campaign. Forward only its payments                                                         |
| `DONATION_SYNC_START`   | From when gifts count, ISO 8601 with a time zone. The opening balance covers those before. Never move it                         |
| `DONATION_SYNC_TOKEN`   | A random secret of at least 32 characters, shared only with the workflow that sends                                              |

That workflow checks the provider's notification itself and then sends each payment to `POST /api/donations/receipts`, as
JSON, with `Authorization: Bearer <DONATION_SYNC_TOKEN>`:

| Field                        | Value                                                                                  |
| ---------------------------- | -------------------------------------------------------------------------------------- |
| `campaignId`, `paymentId`    | The campaign, and the id of the original payment. Refunds and retries use the same one |
| `paidAt`                     | When it was first paid, with its time zone                                             |
| `live`, `status`, `currency` | `true`, `"paid"`, `"USD"`. Send no other gifts. A refund still describes the paid gift |
| `paidCents`, `refundedCents` | The gift without tips for the platform, and everything refunded of it so far, in cents |

204 means stored; a payment counts once, however often it comes and in whatever order. 409 means that amount or time
differ from what is stored. Send again after any other failure. `GET /api/donations/progress` is public and says only the
checkout's address and the cents gained.
