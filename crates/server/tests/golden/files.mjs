// Writes files.json: what the Node server answers when it serves the built client.
// Run: <node 20> crates/server/tests/golden/files.mjs <a checkout with backend/dist built>
import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import zlib from "node:zlib";
import { fileURLToPath } from "node:url";

const built = path.resolve(process.argv[2]);
const PORT = 4991;
// Long enough to be compressed.
const LONG = "abcdefghij klmnop\n".repeat(60);

// --- The client's folder: path, text, when it was written ----------------------
const WRITTEN = 1_790_000_000_123;
const files = {
  "index.html": "<!doctype html><title>Home</title>" + LONG,
  "app-shell.html": "<!doctype html><title>Shell</title>",
  "about/index.html": "<!doctype html><title>About</title>",
  "assets/app-1a2b.js": "console.log(1);" + LONG,
  "assets/app-1a2b.css": "body{}" + LONG,
  "assets/small.js": "1",
  "assets/empty.txt": "",
  "assets/a b é.txt": "spaces",
  "assets/plus+sign.txt": "plus",
  "games/x/Build/x.wasm": "\u0000asm" + LONG,
  "games/x/Build/x.data": "UnityWebData" + LONG,
  "games/x/Build/.gitkeep": "kept",
  ".well-known/security.txt": "Contact: x",
  ".env": "SECRET=no",
  "api/inside.txt": "a file below /api",
  "context/inside.txt": "a file below /context",
  "no-extension": "plain",
  "folder.with.dot/a.txt": "a",
};
for (const extension of [
  "json",
  "map",
  "xml",
  "txt",
  "md",
  "csv",
  "mjs",
  "svg",
  "png",
  "jpg",
  "jpeg",
  "gif",
  "webp",
  "avif",
  "ico",
  "woff",
  "woff2",
  "ttf",
  "otf",
  "eot",
  "webmanifest",
  "mp3",
  "wav",
  "ogg",
  "m4a",
  "mp4",
  "webm",
  "pdf",
  "wasm",
  "data",
  "bin",
  "unityweb",
  "gz",
  "br",
  "zip",
  "JS",
  "unknown",
])
  files["types/file." + extension] = LONG;

// --- The requests ----------------------------------------------------------------
const tag = (name) =>
  `W/"${Buffer.byteLength(files[name]).toString(16)}-${WRITTEN.toString(16)}"`;
const modified = new Date(WRITTEN).toUTCString();
const all = "gzip, deflate, br, zstd";
const asks = [];
const ask = (target, headers = {}, method = "GET") =>
  asks.push([method, target, headers]);
for (const name of Object.keys(files))
  if (name.startsWith("types/")) ask("/" + name, { "accept-encoding": all });
for (const target of [
  "/",
  "/index.html",
  "/INDEX.html",
  "/?a=1",
  "//",
  "/about",
  "/about?x=1&y=%20",
  "/about/",
  "//about",
  "/about//",
  "/about/index.html",
  "/about/index.html/",
  "/assets",
  "/assets/",
  "/assets/missing.js",
  "/assets/app-1a2b.js",
  "/assets/app-1a2b.js/",
  "/assets//app-1a2b.js",
  "/assets/./app-1a2b.js",
  "/assets/../index.html",
  "/assets/x/../app-1a2b.js",
  "/../index.html",
  "/..",
  "/a/../../index.html",
  "/%2e%2e/index.html",
  "/assets%2fapp-1a2b.js",
  "/assets%2F..%2Findex.html",
  "/assets\\app-1a2b.js",
  "/..%5cindex.html",
  "/assets/a%20b%20%C3%A9.txt",
  "/assets/plus+sign.txt",
  "/assets/plus%2Bsign.txt",
  "/assets/app-1a2b.js%00",
  "/%00",
  "/%E0%A4%A",
  "/%",
  "/teacher/dashboard",
  "/teachers",
  "/no-extension",
  "/no-extension/",
  "/folder.with.dot",
  "/.env",
  "/.well-known/security.txt",
  "/.well-known",
  "/games/x/Build/.gitkeep",
  "/games/x/Build/x.wasm",
  "/api",
  "/api/",
  "/api/inside.txt",
  "/apix",
  "/API/inside.txt",
  "/api/nothing/here",
  "/context/inside.txt",
  "/" + "x".repeat(300),
  "/" + "x".repeat(300) + "/",
])
  ask(target);
const script = "/assets/app-1a2b.js";
for (const encoding of [
  all,
  "gzip",
  "deflate",
  "br;q=0, gzip",
  "identity",
  "*",
]) {
  ask(script, { "accept-encoding": encoding });
  ask("/teacher", { "accept-encoding": encoding });
}
ask("/assets/small.js", { "accept-encoding": all });
ask("/games/x/Build/x.wasm", { "accept-encoding": all });
for (const headers of [
  { "if-none-match": tag("assets/app-1a2b.js") },
  { "if-none-match": tag("assets/app-1a2b.js").slice(2) },
  { "if-none-match": '"other"' },
  { "if-none-match": '"other", ' + tag("assets/app-1a2b.js") },
  { "if-none-match": "*" },
  { "if-none-match": tag("assets/app-1a2b.js"), "cache-control": "no-cache" },
  { "if-none-match": tag("assets/app-1a2b.js"), "accept-encoding": all },
  { "if-modified-since": modified },
  { "if-modified-since": new Date(WRITTEN - 5000).toUTCString() },
  { "if-modified-since": new Date(WRITTEN + 5000).toUTCString() },
  { "if-modified-since": "yesterday" },
  { "if-modified-since": modified, "if-none-match": '"other"' },
  { "if-match": tag("assets/app-1a2b.js") },
  { "if-match": tag("assets/app-1a2b.js").slice(2) },
  { "if-match": "*" },
  { "if-match": '"other"' },
  { "if-unmodified-since": modified },
  { "if-unmodified-since": new Date(WRITTEN - 5000).toUTCString() },
  { "if-unmodified-since": "yesterday" },
  { range: "bytes=0-9" },
  { range: "bytes=10-" },
  { range: "bytes=-5" },
  { range: "bytes=0-99999" },
  { range: "bytes=99999-" },
  { range: "bytes=5-2" },
  { range: "bytes=0-1,5-6" },
  { range: "bytes=0-1,2-6" },
  { range: "bytes=0-1,99999-" },
  { range: "bytes=x-y" },
  { range: "bytes = 0-4" },
  { range: "items=0-4" },
  { range: "bytes=0-9", "if-range": tag("assets/app-1a2b.js") },
  { range: "bytes=0-9", "if-range": '"other"' },
  { range: "bytes=0-9", "if-range": modified },
  { range: "bytes=0-9", "if-range": new Date(WRITTEN - 5000).toUTCString() },
  { range: "bytes=0-1999", "accept-encoding": all },
  { range: "bytes=0-9", "accept-encoding": all },
  { range: "bytes=0-9", "if-none-match": tag("assets/app-1a2b.js") },
  { origin: "https://brightboost.org" },
]) {
  ask(script, headers);
  if ("if-match" in headers || "range" in headers) ask("/student", headers);
}
ask("/assets/empty.txt", { range: "bytes=0-" });
for (const method of ["HEAD", "POST", "PUT", "DELETE", "OPTIONS"])
  for (const target of [
    "/",
    script,
    "/about",
    "/teacher",
    "/assets/missing.js",
    "/api/nothing",
  ])
    ask(target, { "accept-encoding": all }, method);
ask("/", { authorization: "Bearer nonsense" });
ask(script, { authorization: "Bearer nonsense" });

// --- The server -------------------------------------------------------------------
const root = fs.mkdtempSync(path.join(os.tmpdir(), "bb-files-"));
fs.cpSync(path.join(built, "backend/dist"), path.join(root, "backend/dist"), {
  recursive: true,
});
fs.symlinkSync(
  path.join(built, "backend/node_modules"),
  path.join(root, "backend/node_modules"),
);
for (const [name, text] of Object.entries(files)) {
  const file = path.join(root, "dist", name);
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, text);
  fs.utimesSync(file, WRITTEN / 1000, WRITTEN / 1000);
}
const server = spawn(
  process.execPath,
  [path.join(root, "backend/dist/src/server.js")],
  {
    env: {
      NODE_ENV: "production",
      SERVE_FRONTEND: "true",
      PORT,
      SESSION_SECRET: "only-for-these-files",
      DATABASE_URL: "postgresql://nobody@127.0.0.1:1/none",
    },
    stdio: ["ignore", "pipe", "inherit"],
  },
);
await new Promise((up) =>
  server.stdout.on("data", (d) => /running/.test(d) && up()),
);

const CHANGING = [
  "date",
  "connection",
  "keep-alive",
  "ratelimit-reset",
  "ratelimit-remaining",
];
function send([method, target, headers]) {
  return new Promise((done, failed) => {
    const request = http.request(
      { host: "127.0.0.1", port: PORT, method, path: target, headers },
      (response) => {
        const parts = [];
        response.on("data", (d) => parts.push(d));
        response.on("end", () => {
          let body = Buffer.concat(parts);
          const unpack = {
            br: zlib.brotliDecompressSync,
            gzip: zlib.gunzipSync,
            deflate: zlib.inflateSync,
          }[response.headers["content-encoding"]];
          if (unpack) body = unpack(body);
          const kept = Object.entries(response.headers).filter(
            ([name]) => !CHANGING.includes(name),
          );
          done([
            response.statusCode,
            Object.fromEntries(kept.sort()),
            body.toString("latin1"),
          ]);
        });
      },
    );
    request.on("error", failed);
    request.end();
  });
}
const rows = [];
for (const a of asks) rows.push([...a, ...(await send(a))]);
server.kill();
fs.rmSync(root, { recursive: true });

// What every answer has is said once, and a whole file by its name.
const every = Object.fromEntries(
  Object.entries(rows[0][4]).filter(([name, value]) =>
    rows.every((r) => r[4][name] === value),
  ),
);
const named = new Map(
  Object.entries(files).map(([name, text]) => [
    Buffer.from(text).toString("latin1"),
    name,
  ]),
);
const lines = rows.map(([method, target, headers, status, sent, body]) => {
  for (const name of Object.keys(every)) delete sent[name];
  const file = body && named.get(body);
  return JSON.stringify([
    method,
    target,
    headers,
    status,
    sent,
    file ? { file } : body,
  ]);
});
fs.writeFileSync(
  path.join(path.dirname(fileURLToPath(import.meta.url)), "files.json"),
  `{"written":${WRITTEN},"files":${JSON.stringify(files)},"every":${JSON.stringify(every)},"rows":[\n${lines.join(",\n")}\n]}\n`,
);
console.log(rows.length, "answers");
