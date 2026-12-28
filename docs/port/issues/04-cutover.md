<!-- title: Patch (part 4 of 4): remove Node and finish the port -->
<!-- labels: architecture -->

Part of the tracking issue. Starts when every endpoint runs on Rust and has passed its gate.

- [ ] Cutover runbook in `docs/port/HANDBOOK.md` rehearsed locally, undo included
- [ ] `backend/`, `shared/`, Prisma, `NODE_UPSTREAM` and their jobs, scripts and variables removed
- [ ] One image, one service; the last commit with Node tagged `node-final`
- [ ] Docs trimmed as the plan lists
- [ ] Performance measured again on the whole server
- [ ] Deliberate fixes from `port/differences.md`, one pull request each

**Gate**

- [ ] Every line of the definition of done has a link
- [ ] A second maintainer has built it, run it locally and fixed a planted bug from the docs alone
- [ ] The completion record is signed

**Undo:** go back to `node-final`. The schema only gains columns, so it keeps working.
