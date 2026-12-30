// Opens the client from the server that sends it in production, in Chromium: does the browser allow everything that the
// pages use? Neither Vite's preview nor Cypress can tell, because they send no Content-Security-Policy.
// Run: node scripts/verify-served-pages.mjs http://localhost:3000
import assert from "node:assert/strict";
import { readdirSync } from "node:fs";
import { chromium } from "playwright";

const base = process.argv[2]?.replace(/\/$/, "");
assert(base, "Name the server, such as http://localhost:3000");

// A game is 10 MB and more, and a runner draws it without a graphics card.
const GAME_MS = 120_000;
const GAMES = readdirSync("public/games", { withFileTypes: true })
  .filter((entry) => entry.isDirectory())
  .map(({ name }) => [name, name.replaceAll("-", "_")]);
assert(GAMES.length > 0, "no Unity game in public/games");

// What other sites answer here. A request that the policy forbids never gets this far.
const ELSEWHERE = {
  "fonts.googleapis.com": ["text/css", "body { --font: 1 }"],
  "cl-quantum-game.appspot.com": ["text/html", "<title>Qubits</title>"],
  "us.i.posthog.com": ["application/json", "{}"],
  "eu-assets.i.posthog.com": ["text/javascript", "window.recorder = 1"],
  "photos.example": [
    "image/svg+xml",
    '<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>',
  ],
  "elsewhere.example": ["text/javascript", "window.stranger = 1"],
};
const ANYBODY = { "access-control-allow-origin": "*" };

/** Runs in the page: each returns true if the browser allows it. */
const USES = {
  "WebAssembly, for the Unity games": () =>
    WebAssembly.compile(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0])).then(
      () => true,
    ),
  "a photo before it is sent": () => {
    const svg =
      '<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>';
    return window.loads(
      "img",
      URL.createObjectURL(new Blob([svg], { type: "image/svg+xml" })),
    );
  },
  "a photo that a profile links to": () =>
    window.loads("img", "https://photos.example/me.svg"),
  "the font": () =>
    window.loads("link", "https://fonts.googleapis.com/css2?family=Montserrat"),
  "events for PostHog": () =>
    fetch("https://us.i.posthog.com/e/", { method: "POST", body: "{}" }).then(
      (r) => r.ok,
    ),
  "PostHog's recorder": () =>
    window.loads(
      "script",
      "https://eu-assets.i.posthog.com/static/recorder.js",
    ),
  "the quantum game": () =>
    window.framed("https://cl-quantum-game.appspot.com/"),
  "a worker from memory": () =>
    new Promise((done) => {
      const worker = new Worker(
        URL.createObjectURL(
          new Blob(["postMessage(1)"], { type: "text/javascript" }),
        ),
      );
      worker.onmessage = () => done(true);
      worker.onerror = () => done(false);
    }),
};
const DANGERS = {
  // Later, because the browser forgives what Playwright itself runs.
  eval: () =>
    new Promise((done) => {
      setTimeout(() => {
        try {
          done((0, eval)("true"));
        } catch {
          done(false);
        }
      });
    }),
  "a script written into the page": () => {
    const script = document.createElement("script");
    script.textContent = "window.injected = 1";
    document.body.append(script);
    return window.injected === 1;
  },
  "a script from another site": () =>
    window.loads("script", "https://elsewhere.example/x.js"),
  "data for another site": () =>
    fetch("https://elsewhere.example/", { method: "POST", body: "x" }).then(
      () => true,
    ),
  "another site in a frame": () => window.framed("https://elsewhere.example/"),
};

const browser = await chromium.launch({
  args: [
    "--use-gl=angle",
    "--use-angle=swiftshader",
    "--enable-unsafe-swiftshader",
    "--ignore-gpu-blocklist",
  ],
});
const wrong = [];
const check = (is, what) => {
  console.log(`${is ? "ok  " : "FAIL"} ${what}`);
  if (!is) wrong.push(what);
};

/** A page of the client. `policy` stands in for the one that the server sends. */
async function open(path, policy) {
  const context = await browser.newContext();
  const page = await context.newPage();
  const refused = [];
  await page.exposeFunction("refused", (what) => refused.push(what));
  await page.addInitScript(() => {
    addEventListener("securitypolicyviolation", (e) =>
      window.refused(
        `${e.effectiveDirective} ${e.blockedURI} on ${location.pathname}`,
      ),
    );
    window.loads = (tag, address) =>
      new Promise((done) => {
        const element = document.createElement(tag);
        element.onload = () => done(true);
        element.onerror = () => done(false);
        if (tag === "link") element.rel = "stylesheet";
        element[tag === "link" ? "href" : "src"] = address;
        document.body.append(element);
      });
    // A frame that is refused loads an empty page, and says so only as a violation.
    window.framed = (address) =>
      new Promise((done) => {
        addEventListener("securitypolicyviolation", () => done(false));
        const frame = document.createElement("iframe");
        frame.onload = () => setTimeout(done, 100, true);
        frame.src = address;
        document.body.append(frame);
      });
  });
  await page.route(
    (url) => url.origin !== new URL(base).origin,
    (route) => {
      const [contentType, body] = ELSEWHERE[
        new URL(route.request().url()).hostname
      ] ?? ["text/plain", ""];
      return route.fulfill({ contentType, body, headers: ANYBODY });
    },
  );
  if (policy)
    await page.route(base + path, async (route) => {
      const response = await route.fetch();
      const headers = {
        ...response.headers(),
        "content-security-policy": policy,
      };
      return route.fulfill({ response, headers });
    });
  const response = await page.goto(base + path, { waitUntil: "load" });
  return { context, page, refused, response };
}

const allows = (page, use) => page.evaluate(use).catch(() => false);

try {
  // The pages as they are.
  for (const [path, status] of [
    ["/", 200],
    ["/es", 200],
    ["/login", 200],
    ["/student/dashboard", 200],
    ["/teacher-login", 200],
    ["/pathways", 200],
    ["/qubitgame", 200],
    ["/donate", 200],
    ["/try", 200],
    ["/no-such-page", 404],
  ]) {
    const { context, page, refused, response } = await open(path);
    await page.waitForTimeout(1000);
    check(
      response.status() === status,
      `${path} answers ${status} (${response.status()})`,
    );
    check(
      refused.length === 0,
      `${path} is refused nothing ${refused.join(", ")}`,
    );
    await context.close();
  }

  // The script in the page's head has taken the secret out of the address before anything else loads.
  const link = await open("/reset-password#token=a-secret");
  check(
    !link.page.url().includes("a-secret"),
    "an emailed link loses its secret at once",
  );
  await link.context.close();

  const { context, page } = await open("/login");
  for (const [what, use] of Object.entries(USES))
    check(await allows(page, use), what);
  for (const [what, use] of Object.entries(DANGERS))
    check(!(await allows(page, use)), `refused: ${what}`);
  for (const [folder, name] of GAMES) {
    const start = async ([build, ms]) => {
      await window.loads("script", `${build}.loader.js`);
      const canvas = document.body.appendChild(
        document.createElement("canvas"),
      );
      canvas.id = "unity-canvas";
      const late = new Promise((_, no) =>
        setTimeout(no, ms, "it takes too long"),
      );
      const files = {
        dataUrl: `${build}.data`,
        frameworkUrl: `${build}.framework.js`,
        codeUrl: `${build}.wasm`,
      };
      const game = await Promise.race([
        window.createUnityInstance(canvas, files),
        late,
      ]);
      await game.Quit();
      return true;
    };
    const began = Date.now();
    const says = await page
      .evaluate(start, [`/games/${folder}/Build/${name}`, GAME_MS])
      .catch(String);
    check(
      says === true,
      `${folder} starts (${says === true ? `${Date.now() - began} ms` : says})`,
    );
    await page.goto(`${base}/login`);
  }
  await context.close();

  // The planted fault: with the policy of the API, none of this works.
  const api = (await fetch(`${base}/api/ready`)).headers.get(
    "content-security-policy",
  );
  assert(api, "the API has a policy");
  const planted = await open("/login", api);
  for (const [what, use] of Object.entries(USES))
    check(
      !(await allows(planted.page, use)),
      `planted, the API's policy refuses: ${what}`,
    );
  check(
    planted.refused.length > 0,
    "planted: the page says what it was refused",
  );
} finally {
  await browser.close();
}
assert.equal(
  wrong.length,
  0,
  `${wrong.length} wrong:\n  ${wrong.join("\n  ")}`,
);
