// Bundles the TypeScript once, as the server and the client compile it, for Node to run.
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath } from "node:url";

export const root = fileURLToPath(new URL("../../../", import.meta.url));

const metadata = spawnSync(
  "cargo",
  ["metadata", "--quiet", "--format-version", "1", "--no-deps"],
  { cwd: root, encoding: "utf8", maxBuffer: 1 << 26 },
);
if (metadata.status !== 0)
  throw new Error(metadata.stderr || "cargo not found");
export const target = JSON.parse(metadata.stdout).target_directory;

export async function bundle() {
  const { build } = createRequire(path.join(root, "package.json"))("esbuild");
  const outfile = path.join(target, "oracle/engine.mjs");
  fs.mkdirSync(path.dirname(outfile), { recursive: true });
  await build({
    entryPoints: [path.join(root, "crates/engine/oracle/entry.ts")],
    outfile,
    bundle: true,
    platform: "node",
    format: "esm",
    logLevel: "error",
    // The backend resolves these from its own node_modules. The oracle uses the root's copies.
    nodePaths: [path.join(root, "node_modules")],
    alias: {
      "@brightboost/greatwork-engine": path.join(
        root,
        "shared/greatwork-engine/index.ts",
      ),
    },
  });
  return outfile;
}
