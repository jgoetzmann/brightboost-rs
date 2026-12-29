/**
 * Rewrites a compiled backend file so that V8's block coverage has a range for every branch.
 *
 * V8 counts blocks. An `if` without `else`, a short-circuited `&&` and a default parameter have no
 * block, so "taken" could only be inferred by subtraction, and an exception earlier in the same
 * block makes that inference wrong. Each gets an explicit, empty counterpart instead:
 *
 *   if (a) b;     if (a) b; else {;}
 *   a && b        ((v = a) ? (b) : v)
 *   a || b        ((v = a) ? v : (b))
 *   (p = 1) =>    (p = (yes ? (1) : 0)) =>
 *
 * No line is added, so line numbers stay those of backend/dist. The coverage run compares the
 * rewritten server with the untouched one over the whole corpus, which is the proof that this
 * changes nothing.
 */
const V = "globalThis.__v";
const YES = "globalThis.__yes";

/** `a !== null && a !== void 0` is one TypeScript `??` or `?.`, not two decisions. */
const isNullishTest = (node) =>
  node.type === "LogicalExpression" &&
  node.right.type === "BinaryExpression" &&
  /^[!=]==$/.test(node.right.operator) &&
  node.right.right.type === "UnaryExpression" &&
  node.right.right.operator === "void" &&
  node.left.type === "BinaryExpression" &&
  node.left.right.type === "Literal" &&
  node.left.right.value === null;

function instrument(source, acorn, walk) {
  const tokens = [];
  const tree = acorn.parse(source, {
    ecmaVersion: "latest",
    sourceType: "script",
    allowReturnOutsideFunction: true,
    onToken: tokens,
  });
  /** The operator is the first such token after the left side; closing parentheses come before it. */
  const operator = (node) => {
    let [low, high] = [0, tokens.length];
    while (low < high) {
      const middle = (low + high) >> 1;
      if (tokens[middle].start < node.left.end) low = middle + 1;
      else high = middle;
    }
    while (tokens[low].value !== node.operator) low += 1;
    return tokens[low];
  };
  const edits = []; // { at, to, text, depth, opens }
  const insert = (at, text, depth, opens, to = at) =>
    edits.push({ at, to, text, depth, opens });
  walk.fullAncestor(tree, (node, _state, ancestors) => {
    const depth = ancestors.length;
    if (node.type === "IfStatement" && !node.alternate)
      insert(node.end, " else {;}", depth, false);
    if (node.type === "SwitchStatement" && node.cases.every((c) => c.test))
      insert(node.end - 1, " default: ; ", depth, false);
    if (node.type === "LogicalExpression" && !isNullishTest(node)) {
      const op = operator(node);
      const and = node.operator === "&&";
      insert(node.start, `((${V} = (`, depth, true);
      insert(op.start, and ? ")) ? (" : `)) ? ${V} : (`, depth, true, op.end);
      insert(node.end, and ? `) : ${V})` : "))", depth, false);
    }
    if (node.type === "AssignmentPattern") {
      insert(node.right.start, `(${YES} ? (`, depth, true);
      insert(node.right.end, ") : 0)", depth, false);
    }
  });
  // At one position the inner node closes first, then the outer node opens first.
  edits.sort(
    (a, b) =>
      a.at - b.at ||
      a.opens - b.opens ||
      (a.opens ? a.depth - b.depth : b.depth - a.depth),
  );
  let out = "";
  let from = 0;
  for (const e of edits) {
    out += source.slice(from, e.at) + e.text;
    from = e.to;
  }
  return out + source.slice(from);
}

module.exports = { instrument, isNullishTest, V, YES };
