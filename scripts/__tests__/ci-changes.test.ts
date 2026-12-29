/* @vitest-environment node */

/**
 * ci-changes.sh decides whether a pull request may skip the Node jobs. A wrong
 * "false" hides a broken build behind a green check, so each skippable area is
 * tested alone and together with one file that is not skippable.
 */
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterEach, describe, expect, it } from "vitest";

const script = path.resolve(__dirname, "../ci-changes.sh");
const temp: string[] = [];

afterEach(() => {
  for (const dir of temp.splice(0)) rmSync(dir, { recursive: true });
});

function decide(changed: string[], withBase = true): string {
  const dir = mkdtempSync(path.join(tmpdir(), "ci-changes-"));
  temp.push(dir);
  const git = (...args: string[]) =>
    execFileSync(
      "git",
      ["-c", "user.name=t", "-c", "user.email=t@example.invalid", ...args],
      { cwd: dir, encoding: "utf8" },
    ).trim();
  git("init", "-q");
  git("commit", "-q", "--allow-empty", "-m", "base");
  const base = git("rev-parse", "HEAD");
  for (const file of changed) {
    mkdirSync(path.dirname(path.join(dir, file)), { recursive: true });
    writeFileSync(path.join(dir, file), "x\n");
  }
  git("add", "-A");
  git("commit", "-q", "--allow-empty", "-m", "change");
  return execFileSync("bash", [script, ...(withBase ? [base] : [])], {
    cwd: dir,
    encoding: "utf8",
  }).trim();
}

describe("ci-changes.sh", () => {
  it.each([
    [["docs/port/PLAN.md"]],
    [["CLAUDE.md", "README.md"]],
    [[".github/workflows/rust.yml", "deny.toml"]],
  ])("skips everything for %j", (files) => {
    expect(decide(files)).toBe("code=false\ne2e=false");
  });

  it.each([
    [["crates/engine/src/lib.rs", "Cargo.lock", "port/routes.toml"]],
    [["docs/README.md", ".sqlx/query-1.json"]],
    [["migrations/1_x.sql"]],
    [["seed/demo.json"]],
  ])("runs only the browser tests of the server for %j", (files) => {
    expect(decide(files)).toBe("code=false\ne2e=true");
  });

  it.each([
    ["src/App.tsx"],
    ["seed/curriculum.json"],
    ["src/shared/index.ts"],
    ["package-lock.json"],
    [".github/workflows/ci-cd.yml"],
    ["src/docs/page.ts"],
    ["something-new.txt"],
  ])("runs everything when %s is among the changes", (file) => {
    expect(decide(["docs/README.md", "crates/a.rs", file])).toBe(
      "code=true\ne2e=true",
    );
  });

  it("runs the client's tests for every file outside src/ that they import", () => {
    const imported = execFileSync(
      "git",
      ["grep", "-hoE", "(\\.\\./)+(seed|crates)/[^\"']+", "--", "src"],
      { cwd: path.resolve(__dirname, "../.."), encoding: "utf8" },
    )
      .trim()
      .split("\n")
      .map((found) => found.replace(/^(\.\.\/)+/, ""));
    expect(new Set(imported).size).toBeGreaterThan(2);
    for (const file of imported) {
      expect(decide([file]), file).toBe("code=true\ne2e=true");
    }
  });

  it("runs everything when there is no base or no change to judge", () => {
    expect(decide(["docs/README.md"], false)).toBe("code=true\ne2e=true");
    expect(decide([])).toBe("code=true\ne2e=true");
  });
});
