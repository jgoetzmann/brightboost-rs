import { spawn } from "node:child_process";
import http from "node:http";
import fs from "node:fs";
const env = {
  ...process.env,
  NODE_ENV: "production",
  SESSION_SECRET: "baseline-local-only",
  DATABASE_URL: "postgresql://postgres@localhost:5435/brightboost_test",
  DIRECT_URL: "postgresql://postgres@localhost:5435/brightboost_test",
};
const hit = (p, path) =>
  new Promise((ok) => {
    const r = http.get({ port: p, path, host: "127.0.0.1" }, (x) => {
      x.resume();
      x.on("end", () => ok(x.statusCode === 200));
    });
    r.on("error", () => ok(false));
  });
const once = async (cmd, args, cwd, port, path, extra) => {
  const t = performance.now();
  const c = spawn(cmd, args, {
    cwd,
    env: { ...env, PORT: port, ...extra },
    stdio: "ignore",
  });
  while (!(await hit(port, path))) await new Promise((r) => setTimeout(r, 1));
  const ms = performance.now() - t;
  const rss =
    +/VmRSS:\s+(\d+)/.exec(
      fs.readFileSync(`/proc/${c.pid}/status`, "utf8"),
    )[1] / 1024;
  c.kill();
  await new Promise((r) => c.on("exit", r));
  return [ms, rss];
};
for (const [n, ...a] of [
  [
    "node",
    "node",
    ["dist/src/server.js"],
    process.env.BRIGHTBOOST + "/backend",
    3500,
    "/api/ready",
    {},
  ],
  [
    "rust",
    process.cwd() + "/../target/release/slice-server",
    [],
    "/tmp",
    3501,
    "/api/ready",
    { VARIANT: "folded" },
  ],
]) {
  const r = [];
  for (let i = 0; i < 9; i++) r.push(await once(...a));
  r.sort((a, b) => a[0] - b[0]);
  console.log(
    n,
    "start to first ready: median",
    r[4][0].toFixed(1),
    "ms, range",
    r[0][0].toFixed(1),
    "-",
    r[8][0].toFixed(1),
    "| rss at ready",
    r[4][1].toFixed(0),
    "MB",
  );
}
