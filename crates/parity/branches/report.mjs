#!/usr/bin/env node
/**
 * Reads the V8 coverage of a corpus run and says which branches of the endpoints below it missed.
 *
 *   node report.mjs ROOT COVERAGE_DIR UNREACHED < routes.json     (use `cargo bright coverage`)
 *
 * In scope is what a step 2 route, or any route of a file in WHOLE, can run: its handler and
 * middleware, every top-level function or class they name, directly or through another file of the
 * backend, and the middleware of the whole application. Names are followed without asking whether
 * the call happens, so the scope errs on the large side. What a file does once, while it loads, is
 * not measured. A branch that stays uncovered must be in UNREACHED with its reason, and an entry
 * there that is covered after all is an error too.
 */
import fs from "node:fs";
import path from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

const { instrument, V, YES } = createRequire(import.meta.url)(
  "./instrument.cjs",
);
const [root, dir, list] = process.argv.slice(2);
const load = createRequire(path.join(root, "package.json"));
const [acorn, walk] = [load("acorn"), load("acorn-walk")];
const routes = JSON.parse(fs.readFileSync(0, "utf8"));
const unreached = JSON.parse(fs.readFileSync(list, "utf8"));
const dist = path.join(root, "backend/dist/src");
const own = [dist, path.join(root, "shared")].map((d) => d + path.sep);

// --- what was executed: per file, the block ranges of every process -------------------------

const runs = new Map();
let processes = 0;
for (const name of fs.readdirSync(dir)) {
  const { result } = JSON.parse(fs.readFileSync(path.join(dir, name), "utf8"));
  processes += 1;
  for (const { url, functions } of result) {
    if (!url.startsWith("file://")) continue;
    const file = fileURLToPath(url);
    if (!own.some((d) => file.startsWith(d)) || file.includes("node_modules"))
      continue;
    if (!runs.has(file)) runs.set(file, []);
    // Outer ranges come before the ranges inside them, so the last match is the innermost.
    runs.get(file).push(functions.flatMap((f) => f.ranges));
  }
}

/** How often each position ran, over all processes. A sweep: positions and ranges are sorted. */
function counts(file, positions) {
  const total = new Map(positions.map((p) => [p, 0]));
  const sorted = [...total.keys()].sort((a, b) => a - b);
  for (const ranges of runs.get(file) ?? []) {
    const order = ranges
      .map((r, i) => ({ ...r, i }))
      .sort(
        (a, b) =>
          a.startOffset - b.startOffset ||
          b.endOffset - a.endOffset ||
          a.i - b.i,
      );
    const open = [];
    let next = 0;
    for (const p of sorted) {
      while (next < order.length && order[next].startOffset <= p)
        open.push(order[next++]);
      while (open.length && open.at(-1).endOffset <= p) open.pop();
      // Ranges nest, so once the top contains p nothing under it has ended.
      if (open.length) total.set(p, total.get(p) + open.at(-1).count);
    }
  }
  return total;
}

// --- the files, and which names each top-level statement declares and uses ------------------

const files = new Map();
function parse(file) {
  if (files.has(file)) return files.get(file);
  const text = fs.readFileSync(file, "utf8");
  const code = instrument(text, acorn, walk);
  const tree = acorn.parse(code, {
    ecmaVersion: "latest",
    locations: true,
    allowReturnOutsideFunction: true,
  });
  const entry = {
    file,
    code,
    tree,
    lines: text.split("\n"),
    requires: new Map(),
    declares: new Map(),
  };
  files.set(file, entry);
  const link = createRequire(file);
  for (const statement of tree.body) {
    if (
      statement.type === "FunctionDeclaration" ||
      statement.type === "ClassDeclaration"
    )
      entry.declares.set(statement.id.name, statement);
    if (statement.type === "VariableDeclaration")
      for (const d of statement.declarations) {
        const found = code
          .slice(d.start, d.end)
          .match(/require\("(\.[^"]+)"\)/);
        if (found && d.id.type === "Identifier")
          entry.requires.set(
            d.id.name,
            fs.realpathSync(link.resolve(found[1])),
          );
        else for (const name of namesIn(d.id)) entry.declares.set(name, d);
      }
    // exports.name = …
    const set =
      statement.type === "ExpressionStatement" && statement.expression;
    if (
      set &&
      set.type === "AssignmentExpression" &&
      code.slice(set.left.start, set.left.end).startsWith("exports.")
    )
      if (!entry.declares.has(set.left.property.name))
        entry.declares.set(set.left.property.name, set);
  }
  return entry;
}

function namesIn(pattern) {
  const names = [];
  walk.full(pattern, (n) => {
    if (n.type === "Identifier") names.push(n.name);
  });
  return names;
}

// --- the scope ------------------------------------------------------------------------------

const scope = new Map(); // file -> Set of nodes
const queue = [];
function reach(file, node) {
  const entry = parse(file);
  if (!scope.has(file)) scope.set(file, new Set());
  if (scope.get(file).has(node)) return;
  scope.get(file).add(node);
  queue.push([entry, node]);
}
function follow([entry, node]) {
  const seen = (name) => {
    // `__importDefault` and its kind are TypeScript's, the same in every file.
    if (!name.startsWith("__") && entry.declares.has(name))
      reach(entry.file, entry.declares.get(name));
  };
  walk.full(node, (n) => {
    if (n.type === "Identifier") seen(n.name);
    if (n.type !== "MemberExpression" || n.object.type !== "Identifier") return;
    if (n.object.name === "exports") seen(n.property.name);
    const target = entry.requires.get(n.object.name);
    if (!target || !own.some((d) => target.startsWith(d))) return;
    let to = target;
    // A barrel file re-exports: look through `__exportStar(require("./x"), exports)`.
    const name = n.computed ? null : n.property.name;
    const has = (f) => parse(f).declares.has(name) && f;
    to = has(target) || barrel(target).find(has) || target;
    const declared = parse(to).declares.get(name);
    if (declared) reach(to, declared);
  });
}
function barrel(file) {
  const link = createRequire(file);
  return [
    ...parse(file).code.matchAll(
      /(?:__exportStar\(|get: function \(\) \{ return |)require\("(\.[^"]+)"\)/g,
    ),
  ].map((m) => fs.realpathSync(link.resolve(m[1])));
}

/** Files whose writing endpoints have cases for every branch too. */
const WHOLE = ["backend/src/routes/pathways.ts"];
const measured = routes.filter((r) => r.step === 2 || WHOLE.includes(r.source));
const found = new Set();
/** The path of a registration as a pattern; a `${part}` of it stands for any text. */
function pattern(node, inRouter) {
  // Only the static frontend is served by one, and it is no endpoint.
  if (node.regex) return /$^/;
  const quote = (t) => t.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const parts =
    node.type === "TemplateLiteral"
      ? node.quasis.map((q) => q.value.cooked)
      : [node.value];
  // A "/" inside a router is the place where the router is mounted.
  return inRouter && parts.join("") === "/"
    ? /^/
    : new RegExp(`(^|[^/])${parts.map(quote).join("[^/]+")}$`);
}
const VERBS = ["get", "post", "put", "patch", "delete", "options"];
for (const source of new Set(routes.map((r) => r.source))) {
  const file = path.join(
    dist,
    source.slice("backend/src/".length).replace(/\.ts$/, ".js"),
  );
  const entry = parse(file);
  walk.simple(entry.tree, {
    CallExpression(call) {
      const { callee, arguments: args } = call;
      if (
        callee.type !== "MemberExpression" ||
        callee.object.type !== "Identifier"
      )
        return;
      if (!["app", "router"].includes(callee.object.name)) return;
      const verb = callee.property.name;
      const route =
        VERBS.includes(verb) &&
        args.length > 1 &&
        args[0].type !== "Identifier";
      const path = route && pattern(args[0], callee.object.name === "router");
      const serves = measured.filter(
        (r) =>
          route &&
          r.source === source &&
          r.method.toLowerCase() === verb &&
          path.test(r.path),
      );
      for (const r of serves) found.add(r);
      if (serves.length || (!route && verb !== "listen"))
        for (const a of args) reach(file, a);
    },
  });
}
while (queue.length) follow(queue.shift());

// --- branches and lines ---------------------------------------------------------------------

const text = (entry, node) => entry.code.slice(node.start, node.end);
/** Every branch below a node: where to look up its count, and what it is called. */
function branches(entry, node, out) {
  const add = (at, inside, name) =>
    out.set(at.start, { at: at.start, line: inside.loc.start.line, name });
  walk.full(node, (n) => {
    if (/Function/.test(n.type)) add(n.body, n, "called");
    if (n.type === "IfStatement") {
      add(n.consequent, n, "if");
      add(n.alternate, n, "else");
    }
    if (n.type === "CatchClause") add(n.body, n, "catch");
    if (n.type === "SwitchStatement")
      for (const c of n.cases)
        add(c, c, c.test ? `case ${text(entry, c.test)}` : "default");
    if (n.type !== "ConditionalExpression") return;
    const test = text(entry, n.test);
    if (test === YES) return add(n.consequent, n, "default value");
    if (!test.startsWith(`${V} = `)) {
      add(n.consequent, n, "? yes");
      return add(n.alternate, n, ": no");
    }
    const and = text(entry, n.alternate) === V;
    add(
      and ? n.consequent : n.alternate,
      n,
      and ? "&& right side" : "|| right side",
    );
    add(
      and ? n.alternate : n.consequent,
      n,
      and ? "&& left is false" : "|| left is true",
    );
  });
}

const problems = [];
const used = new Set();
const table = [];
const missing = [];
for (const [file, nodes] of [...scope].sort()) {
  const entry = parse(file);
  const found = new Map();
  const lines = new Map();
  for (const node of nodes) {
    branches(entry, node, found);
    walk.full(node, (n) => {
      if (
        /Statement$|Declaration$/.test(n.type) &&
        n.type !== "BlockStatement" &&
        n.type !== "EmptyStatement"
      )
        if (!lines.has(n.loc.start.line)) lines.set(n.loc.start.line, n.start);
    });
  }
  const all = [...found.values()];
  const ran = counts(file, [...all.map((b) => b.at), ...lines.values()]);
  const name = path.relative(root, file).replace(/^backend\/dist\/src\//, "");
  const missed = all.filter((b) => !ran.get(b.at));
  for (const b of missed) {
    const source = entry.lines[b.line - 1].trim();
    // Inside a block that never ran, the block is the finding.
    const outer = missed.some((o) => o !== b && encloses(entry, o.at, b.at));
    if (outer) continue;
    const known = unreached.find(
      (u) => u.file === name && u.line === source && u.branch === b.name,
    );
    if (known) used.add(known);
    else problems.push(`${name}:${b.line} ${b.name}\n    ${source}`);
    missing.push({ name, ...b, reason: known?.reason });
  }
  const linesRun = [...lines.values()].filter((p) => ran.get(p)).length;
  table.push([
    name,
    all.length - missed.length,
    all.length,
    linesRun,
    lines.size,
  ]);
}
function encloses(entry, outer, inner) {
  if (inner < outer) return false;
  entry.ends ??= new Map();
  if (!entry.ends.has(outer)) {
    let end = outer;
    walk.full(entry.tree, (n) => {
      if (n.start === outer) end = Math.max(end, n.end);
    });
    entry.ends.set(outer, end);
  }
  return inner < entry.ends.get(outer);
}
for (const u of unreached)
  if (!used.has(u))
    problems.push(
      `unreached.json lists a branch that is covered or gone: ${u.file} ${u.branch}\n    ${u.line}`,
    );
for (const r of measured)
  if (!found.has(r))
    problems.push(`no handler found for ${r.method} ${r.path} in ${r.source}`);

const sum = table.reduce(
  (a, r) => a.map((v, i) => (i ? v + r[i] : "total")),
  ["total", 0, 0, 0, 0],
);
const percent = (a, b) =>
  (b ? ((100 * a) / b).toFixed(1) : "100.0").padStart(6);
console.log(`${"file".padEnd(44)} branches            lines`);
for (const [name, b, bs, l, ls] of [...table, sum])
  console.log(
    `${name.padEnd(44)} ${percent(b, bs)}% ${`${b}/${bs}`.padEnd(11)} ${percent(l, ls)}% ${l}/${ls}`,
  );
const reasons = new Map();
for (const m of missing)
  if (m.reason) reasons.set(m.reason, (reasons.get(m.reason) ?? 0) + 1);
if (reasons.size) console.log("\nuncovered, with a reason:");
for (const [reason, n] of reasons)
  console.log(`${String(n).padStart(4)}  ${reason}`);
if (problems.length) console.log(`\n${problems.join("\n")}`);
console.log(
  `\n${processes} server runs, ${found.size} endpoints, ${problems.length} unexplained`,
);
process.exit(problems.length ? 1 : 0);
