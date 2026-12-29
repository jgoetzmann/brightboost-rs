<!-- title: Patch (part 2 of 4): serve the read-only endpoints from Rust -->
<!-- labels: architecture -->

Part of the tracking issue. Starts when part 1's gate has passed.

- [ ] `crates/server`: security headers, CORS, gzip, ETags, body limits, 13 rate limiters, tokens, session check
- [ ] The front: owns the public port, passes unported routes to `NODE_UPSTREAM` untouched
- [ ] The 77 GET endpoints that only read, by route file; the 8 that write on first use wait for part 3
- [ ] Session check folded into each route's first statement
- [ ] Each rate limiter moves together with all of its routes
- [ ] The release image, built and run locally

**Gate**

- [ ] Corpus identical in status, headers and bytes
- [ ] CPU per request at least 15× lower than Node, p50 never worse, statement counts recorded
- [ ] An hour of generated classroom traffic to both servers with no unexplained difference
- [ ] Undo rehearsed locally, under load

**Undo:** set the routes to `node`. No data changed.

**At port-back:** which Railway project is production, and how far it is from its database.
