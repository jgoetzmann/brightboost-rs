/** #720: read-only exact emitted-file comparison. Never repairs before checking. */
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
  assertPlainTree,
  freshCompilation,
  listFiles,
} from "./lib/shared-compiler.mjs";

export function verifySharedFreshness(root, options = {}) {
  root = fs.realpathSync(root);
  const output = path.join(root, "shared", "dist");
  assertPlainTree(output, true);
  if (!fs.existsSync(output))
    return { ok: false, findings: ["missing:shared/dist"] };
  const fresh = freshCompilation(root, options);
  try {
    const disk = listFiles(output),
      actual = new Set(disk),
      expected = new Set(fresh.files),
      findings = [];
    for (const file of fresh.files) {
      if (!actual.has(file)) findings.push(`missing:${file}`);
      else if (
        !fs
          .readFileSync(path.join(output, file))
          .equals(fs.readFileSync(path.join(fresh.output, file)))
      )
        findings.push(`stale:${file}`);
    }
    for (const file of disk)
      if (!expected.has(file)) findings.push(`extra:${file}`);
    return {
      ok: findings.length === 0,
      files: fresh.files.length,
      findings,
    };
  } finally {
    fresh.cleanup();
  }
}

if (
  process.argv[1] &&
  path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)
) {
  if (process.argv.length !== 2) {
    console.error("Usage: node scripts/verify-shared-freshness.mjs");
    process.exitCode = 2;
  } else {
    try {
      const root = path.resolve(
        path.dirname(fileURLToPath(import.meta.url)),
        "..",
      );
      const verdict = verifySharedFreshness(root);
      console.log(JSON.stringify(verdict));
      if (!verdict.ok) {
        console.error(
          "Shared emit does not match source. Run npm run build:shared, then retry.",
        );
        process.exitCode = 1;
      }
    } catch (error) {
      console.error(error.message);
      process.exitCode = 2;
    }
  }
}
