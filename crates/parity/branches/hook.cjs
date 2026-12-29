/** `node -r hook.cjs`: loads the backend's own files through instrument.cjs. */
const Module = require("node:module");
const path = require("node:path");
const { instrument } = require("./instrument.cjs");

const root = process.env.PARITY_COVERAGE_ROOT;
const load = Module.createRequire(path.join(root, "package.json"));
const [acorn, walk] = [load("acorn"), load("acorn-walk")];
const own = ["backend/dist/src", "shared"].map(
  (d) => path.join(root, d) + path.sep,
);

globalThis.__v = undefined;
globalThis.__yes = true;
const compile = Module.prototype._compile;
Module.prototype._compile = function (source, file) {
  const ours =
    own.some((d) => file.startsWith(d)) && !file.includes("node_modules");
  return compile.call(
    this,
    ours ? instrument(source, acorn, walk) : source,
    file,
  );
};
