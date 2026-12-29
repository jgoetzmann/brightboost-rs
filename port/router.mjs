#!/usr/bin/env node
/**
 * Prints the live Express router of a built backend as JSON.
 *
 *   node port/router.mjs [root]     root holds backend/dist and backend/node_modules
 *
 * It loads the compiled server (without listening) and walks the route stack Express itself
 * matches against, so a route is listed because it can be reached and not because a text search
 * found it. The order is the order Express tries them in.
 */
import { createRequire } from "node:module";
import path from "node:path";
import fs from "node:fs";

const root = path.resolve(process.argv[2] ?? ".");
const dist = path.join(root, "backend/dist/src");
const require = createRequire(path.join(root, "backend/package.json"));
const Module = require("node:module");

process.env.NODE_ENV = "production"; // the limits that ship, not the ones tests lower
process.env.SESSION_SECRET ||= "router-walk-only";
process.env.DATABASE_URL ||= "postgresql://localhost:1/unused";
process.env.DIRECT_URL ||= process.env.DATABASE_URL;
delete process.env.SLACK_WEBHOOK_URL;

/** The first stack frame inside the compiled backend: who called us. */
function caller() {
  const frame = new Error().stack
    .split("\n")
    .find((l) => l.includes(dist + path.sep) && !l.includes("port/router.mjs"));
  const m = frame?.match(/(\/[^():]+\.js):(\d+)/);
  return m ? { file: m[1], line: Number(m[2]) } : null;
}

const limiters = new Map();
const roles = new Map();
const load = Module._load;
Module._load = function (request, parent, isMain) {
  const loaded = load.call(this, request, parent, isMain);
  if (request === "express-rate-limit") {
    const rateLimit = (options) => {
      const middleware = loaded.rateLimit(options);
      const at = caller();
      const text = fs.readFileSync(at.file, "utf8").split("\n")[at.line - 1];
      limiters.set(middleware, {
        name: text.match(/(?:const |exports\.)(\w+) = /)?.[1] ?? null,
        file: at.file,
        limit: options.limit,
        window_s: options.windowMs / 1000,
        keyed: Boolean(options.keyGenerator),
        skips_success: Boolean(options.skipSuccessfulRequests),
      });
      return middleware;
    };
    return { ...loaded, rateLimit };
  }
  if (request.endsWith("/httpLifecycle"))
    return { ...loaded, startHttpServer: () => undefined };
  if (request.endsWith("utils/auth") && !loaded.requireRole.wrapped) {
    const original = loaded.requireRole;
    loaded.requireRole = (role) => {
      const middleware = original(role);
      roles.set(middleware, role);
      return middleware;
    };
    loaded.requireRole.wrapped = true;
  }
  return loaded;
};

const express = require("express");
// express-async-errors replaces every handler by a wrapper and copies only its own enumerable
// properties, so each function is marked with its original before Express sees it.
const mark = (args) => {
  for (const fn of args.flat(Infinity))
    if (typeof fn === "function" && !fn.original)
      fn.original = { fn, text: Function.prototype.toString.call(fn) };
};
for (const target of [express.Router, express.Route.prototype])
  for (const verb of [
    "use",
    "get",
    "put",
    "post",
    "patch",
    "delete",
    "options",
  ]) {
    const add = target[verb];
    if (add)
      target[verb] = function (...args) {
        mark(args);
        return add.apply(this, args);
      };
  }
const routes = [];
const routeAt = new Map();
const makeRoute = express.Router.route;
express.Router.route = function (p) {
  const route = makeRoute.call(this, p);
  routeAt.set(route, caller());
  return route;
};

const app = require(path.join(dist, "server.js")).default;
const auth = require(path.join(dist, "utils/auth.js"));
const staff = require(path.join(dist, "utils/staff.js"));
const security = require(path.join(dist, "utils/security.js"));
for (const [name, value] of Object.entries(security))
  if (limiters.has(value)) limiters.get(value).name = name;
for (const l of limiters.values())
  l.name ??= path.basename(l.file, ".js") + "Limiter";

const toSource = (file) =>
  path
    .relative(dist, file)
    .replace(/^/, "backend/src/")
    .replace(/\.js$/, ".ts");

const AUTH_RANK = { none: 0, optional: 1, session: 2 };
/** What one middleware demands. */
function meaning(handle) {
  const { fn, text } = handle.original ?? { fn: handle, text: "" };
  if (fn === auth.authenticateToken) return { auth: "optional" };
  if (fn === auth.requireAuth) return { auth: "session" };
  if (fn === staff.requireStaff) return { auth: "staff" };
  if (roles.has(fn)) return { auth: roles.get(fn) };
  if (limiters.has(fn)) return { limiters: [limiters.get(fn).name] };
  // PUT /great-work/machines/:id picks one of two limiters inside a closure.
  const named = [...text.matchAll(/security_1\.(\w+Limiter)\b/g)].map(
    (m) => m[1],
  );
  return named.length ? { limiters: named } : {};
}

const mountOf = (layer) =>
  layer.regexp.fast_slash
    ? ""
    : layer.regexp.source
        .replace(/^\^/, "")
        .replace(/\\\/\?\(\?=\\\/\|\$\)$/, "")
        .replace(/\\/g, "");

/** `before` is every middleware already passed, with the path prefix it is mounted on. */
function walk(stack, prefix, before) {
  for (const layer of stack) {
    if (layer.route) {
      const own = layer.route.stack.map((s) => meaning(s.handle));
      const full = prefix + layer.route.path;
      const passed = before
        .filter((b) => (full + "/").startsWith(b.prefix + "/"))
        .map((b) => b.meaning);
      const all = [...passed, ...own];
      let level = "none";
      for (const m of all)
        if (m.auth && (AUTH_RANK[m.auth] ?? 3) >= (AUTH_RANK[level] ?? 3))
          level = m.auth;
      const at = routeAt.get(layer.route);
      for (const method of Object.keys(layer.route.methods))
        routes.push({
          method: method.toUpperCase(),
          path: full.length > 1 ? full.replace(/\/$/, "") : full,
          auth: level,
          limiters: all.flatMap((m) => m.limiters ?? []),
          source: toSource(at.file),
        });
    } else if (layer.name === "router") {
      walk(layer.handle.stack, prefix + mountOf(layer), before);
    } else {
      const m = meaning(layer.handle);
      if (Object.keys(m).length)
        before.push({ prefix: prefix + mountOf(layer), meaning: m });
    }
  }
}
walk(app._router.stack, "", []);

/** Every repository file each route file loads, itself included. */
const imports = {};
for (const source of new Set(routes.map((r) => r.source))) {
  const start = path.join(
    dist,
    source.slice("backend/src/".length, -3) + ".js",
  );
  const seen = new Set();
  const visit = (id) => {
    const real = fs.realpathSync(id);
    if (seen.has(real) || !require.cache[id]) return;
    const inDist = id.startsWith(dist + path.sep);
    const inShared = real.startsWith(path.join(root, "shared") + path.sep);
    if (!inDist && !inShared) return;
    seen.add(real);
    // Every router is a child of the server; those belong to their own routes.
    const router = (c) => c.startsWith(path.join(dist, "routes") + path.sep);
    for (const child of require.cache[id].children)
      if (!(start.endsWith("server.js") && router(child.id))) visit(child.id);
  };
  visit(start);
  imports[source] = [...seen]
    .map((f) =>
      f.startsWith(dist)
        ? toSource(f)
        : path
            .relative(root, f)
            .replace("shared/dist/", "shared/")
            .replace(/\.js$/, ".ts"),
    )
    .sort();
}

const out = {
  routes,
  limiters: [...limiters.values()].map(({ file, ...l }) => ({
    ...l,
    source: toSource(file),
  })),
  imports,
};
fs.writeSync(1, JSON.stringify(out, null, 1) + "\n");
process.exit(0);
