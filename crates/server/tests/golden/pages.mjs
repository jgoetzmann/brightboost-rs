// Writes pages.json: which file the nginx that stood before Node gives for each address of files.json.
// Run: node crates/server/tests/golden/pages.mjs <its configuration: git show 78ffae6:docs/nginx.conf > nginx.conf>
import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const PORT = 4992;
const here = path.dirname(fileURLToPath(import.meta.url));
const { files, rows } = JSON.parse(
  fs.readFileSync(path.join(here, "files.json"), "utf8"),
);
// The build writes this page too. Node never sends it.
files["404.html"] = "<!doctype html><title>Missing</title>";

const root = fs.mkdtempSync(path.join(os.tmpdir(), "bb-pages-"));
for (const [name, text] of Object.entries(files)) {
  const file = path.join(root, "dist", name);
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, text);
}
const site = fs
  .readFileSync(process.argv[2], "utf8")
  .replace("${PORT}", `127.0.0.1:${PORT}`)
  .replace("${BACKEND_URL}", "http://127.0.0.1:1")
  .replace("/usr/share/nginx/html", path.join(root, "dist"));
const folders = ["client_body", "proxy", "fastcgi", "uwsgi", "scgi"]
  .map((kind) => `${kind}_temp_path ${root}/${kind};`)
  .join(" ");
fs.writeFileSync(
  path.join(root, "nginx.conf"),
  `daemon off; ${process.getuid() === 0 ? "user root;" : ""} pid ${root}/pid; error_log stderr crit;
events {} http { include /etc/nginx/mime.types; access_log off; ${folders} ${site} }`,
);
const nginx = spawn("nginx", ["-c", path.join(root, "nginx.conf")], {
  stdio: "inherit",
});

const get = (target) =>
  new Promise((done, failed) => {
    http
      .get({ host: "127.0.0.1", port: PORT, path: target }, (response) => {
        const parts = [];
        response.on("data", (d) => parts.push(d));
        response.on("end", () =>
          done([response, Buffer.concat(parts).toString()]),
        );
      })
      .on("error", failed);
  });
for (let tries = 0; tries < 50; tries++)
  if (await get("/").catch(() => null)) break;
  else await new Promise((again) => setTimeout(again, 100));

// What is below /api went on to Node.
const targets = new Set(
  rows
    .filter(([method, target]) => method === "GET" && !/^\/api\b/.test(target))
    .map(([, target]) => target),
);
for (const more of [
  "/404.html",
  "/app-shell.html",
  "/teachers/?x=1",
  "/login/",
  "/login/x",
  "/TEACHER",
  "/pathways/x.png",
])
  targets.add(more);
const names = new Map(
  Object.entries(files).map(([name, text]) => [text, name]),
);
const pages = {};
for (const target of targets) {
  const [{ statusCode, headers }, body] = await get(target);
  const to = headers.location && new URL(headers.location);
  pages[target] = [
    statusCode,
    to ? to.pathname + to.search : (names.get(body) ?? null),
  ];
}
nginx.kill();
await new Promise((done) => nginx.on("exit", done));
fs.rmSync(root, { recursive: true });
const lines = Object.entries(pages).map(
  ([target, page]) => `  ${JSON.stringify(target)}: ${JSON.stringify(page)}`,
);
fs.writeFileSync(path.join(here, "pages.json"), `{\n${lines.join(",\n")}\n}\n`);
console.log(lines.length, "addresses");
