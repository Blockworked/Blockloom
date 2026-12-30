// Smoke run of a single-file or hosted web build. Loads the local export,
// waits for it to unpack, clicks to play, and checks the world
// built, its scripts opened, and the world moves. Movement is read from the
// player's `game_actors()`, since headless Chromium can't screenshot a
// WebGPU canvas.
//
//   node scripts/web-smoke.cjs <game.html> [--scripts N] [--moves ACTOR] [--doorways]
//       [--direct] [--headed] [--hosted] [--no-worker] [--simulation cpu|hide]
//       [--revision HASH] [--trail KEYS]
//
// The game must run on its integrated server's worker unless `--direct`
// says the page plays it itself or `--no-worker` removes worker support.
//
// Needs Playwright (`npm i -g playwright`, found through NODE_PATH) and a
// Chromium with WebGPU. Use --headed for drivers that need a display surface.

const path = require("path");
const { chromium } = require("playwright");

const args = process.argv.slice(2);
const page_file = args.find((arg) => !arg.startsWith("--"));
const option = (name) => {
  const at = args.indexOf(name);
  if (at < 0) return undefined;
  const value = args[at + 1];
  if (!value || value.startsWith("--")) fail("missing value: supply a value for " + name);
  return value;
};
if (!page_file) {
  console.error("usage: node scripts/web-smoke.cjs <game.html> [--scripts N] [--moves ACTOR] [--doorways] [--direct] [--headed] [--hosted] [--no-worker] [--simulation cpu|hide] [--revision HASH] [--trail KEYS]");
  process.exit(2);
}
const want_scripts = option("--scripts");
const moves = option("--moves");
const simulation = option("--simulation");
const revision = option("--revision");
const trail = option("--trail");
if (simulation && !["cpu", "hide"].includes(simulation)) fail("unknown simulation policy: use cpu or hide");
if (revision && (simulation !== "cpu" || !/^[0-9a-f]{12}$/.test(revision))) {
  fail("invalid revision: use --simulation cpu with the first 12 hex digits of the graph revision");
}
if (trail && !/^[wasd]+$/.test(trail)) fail("unknown trail: use a sequence of wasd keys");
if (trail && (moves || args.includes("--doorways"))) fail("conflicting routes: use --trail alone");

function fail(message) {
  console.error("web smoke: FAILED: " + message);
  process.exit(1);
}

(async () => {
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM || undefined,
    headless: !args.includes("--headed"),
    // Chromium's Vulkan path (lavapipe in CI); its SwiftShader default loses
    // the device on start here.
    args: ["--enable-unsafe-webgpu", "--ignore-gpu-blocklist", "--enable-features=Vulkan", "--use-vulkan=native", "--use-angle=vulkan"],
  });
  const page = await browser.newPage({ viewport: { width: 800, height: 600 } });
  const log = [];
  page.on("console", (message) => log.push(`[${message.type()}] ${message.text()}`));
  page.on("pageerror", (error) => log.push(`[pageerror] ${error.message}`));
  // The game's server runs in a worker, which logs on its own.
  page.on("worker", (worker) => worker.on("console", (message) => log.push(`[worker ${message.type()}] ${message.text()}`)));
  const dump = () => console.error(log.filter((line) => !line.includes("un-applied commands")).slice(-40).join("\n"));

  if (args.includes("--no-worker")) {
    // Exercise the page's own fallback on browsers without workers.
    await page.addInitScript(() => { window.Worker = undefined; });
  }
  if (args.includes("--hosted")) {
    // Serve the manifest and its packs locally without opening a listener.
    const root = path.dirname(path.resolve(page_file));
    const entry = path.basename(page_file);
    const files = new Set(require("fs").readdirSync(root, { withFileTypes: true })
      .filter((file) => file.isFile() && (file.name === entry || file.name === "scenes.json" ||
        /^(player|opening|scene)-[0-9a-f]{64}\.pack$/.test(file.name)))
      .map((file) => file.name));
    await page.route("**/*", (route) => {
      const url = new URL(route.request().url());
      const name = decodeURIComponent(url.pathname.slice(1));
      if (url.origin !== "http://localhost" || !files.has(name)) return route.abort();
      return route.fulfill({ path: path.join(root, name) });
    });
    await page.goto("http://localhost/" + encodeURIComponent(entry));
  } else {
    await page.goto(require("url").pathToFileURL(page_file).href);
  }
  const ready = await page
    .waitForFunction(
      () => window.blockloomReady || document.getElementById("problem").style.display === "block",
      null,
      { timeout: 120000 },
    )
    .then(() => page.evaluate(() => !!window.blockloomReady))
    .catch(() => false);
  if (!ready) {
    dump();
    fail(await page.evaluate(() => document.getElementById("problem").textContent || "never unpacked"));
  }
  const worker = await page.evaluate(() => !!window.blockloomServer);
  if (worker === (args.includes("--direct") || args.includes("--no-worker"))) {
    fail(worker ? "the page started a server worker" : "the page started no server worker");
  }
  console.log("web smoke: " + (worker ? "the game runs on its server's worker" : "the page plays the game itself"));
  await page.click("#play");

  const started = Date.now();
  let built;
  while (Date.now() - started < 120000) {
    built = log.find((line) => line.includes("built ") && line.includes(" actors"));
    if (built) break;
    await page.waitForTimeout(250);
  }
  if (!built) {
    dump();
    fail("the world never built");
  }
  console.log("web smoke: " + built.replace(/^\[\w+\]\s*/, ""));
  if (want_scripts !== undefined) {
    const opened = /opened (\d+) scripts/.exec(built);
    if (!opened || opened[1] !== want_scripts) {
      dump();
      fail(`expected ${want_scripts} scripts open`);
    }
  }

  // Warm-up holds the green flag until pipelines compile, which on a
  // software adapter can take a while, so poll rather than sample once.
  const actors = () => page.evaluate(() => JSON.parse(window.blockloom.game_actors()));
  const errors = () => log.filter((line) => /panic|\[pageerror\]|blockloom: /.test(line));
  const checkPlayer = async () => {
    const problem = await page.evaluate(() => {
      const box = document.getElementById("problem");
      return document.querySelector("[data-blockloom-error]")?.textContent ||
        (box.style.display === "block" ? box.textContent : "");
    });
    if (problem) fail(problem);
  };
  if (simulation !== undefined) {
    const expected = simulation === "cpu"
      ? /Simulation ([0-9a-f]{12}) on CPU fallback/
      : /Simulation hidden because GPU compute is unavailable/;
    const deadline = Date.now() + 90000;
    while (!log.some((line) => expected.test(line)) && Date.now() < deadline && !errors().length) {
      await checkPlayer();
      await page.waitForTimeout(200);
    }
    const outcome = log.find((line) => expected.test(line));
    if (!outcome) {
      dump();
      fail("the drawing world did not confirm the simulation policy " + simulation);
    }
    if (revision && outcome.match(expected)[1] !== revision) {
      fail("wrong simulation revision: expected " + revision + " in " + outcome);
    }
    console.log("web smoke: " + outcome);
  }
  if (trail !== undefined) {
    await page.waitForFunction(() => window.blockloom.game_ready(), null, { timeout: 90000 });
  }
  const before = await actors();
  if (trail !== undefined) {
    const id = Object.keys(before).find((id) => before[id].name === "Player");
    if (!id) fail("the trail has no player: open a trail sample");
    const start = before[id].position;
    const step = { w: [0, 80], a: [-80, 0], s: [0, -80], d: [80, 0] };
    const pads = Object.values(before).filter((a) => /^(light|drop|port)( \d+)?$/.test(a.name));
    const remaining = new Set(pads.map((a) => a.position.slice(0, 2).join(",")));
    let [x, y] = start;
    if (remaining.size !== pads.length || !remaining.delete(`${x},${y}`) || remaining.size !== trail.length) {
      fail("trail does not cover the board: start on a pad and visit all the others once");
    }
    for (const key of trail + "r") {
      [x, y] = key === "r" ? start : [x + step[key][0], y + step[key][1]];
      if (key !== "r" && !remaining.delete(`${x},${y}`)) {
        fail(`invalid move to (${x}, ${y}): choose an unvisited pad`);
      }
      await page.keyboard.press(key, { delay: 180 });
      const deadline = Date.now() + 10000;
      const reached = (p) => p && p[0] === x && p[1] === y;
      let pos = (await actors())[id]?.position;
      while (!reached(pos) && Date.now() < deadline && !errors().length) {
        await page.waitForTimeout(100);
        pos = (await actors())[id]?.position;
      }
      if (!reached(pos)) {
        dump();
        fail(`after ${key} expected (${x}, ${y}), got ${JSON.stringify(pos)}`);
      }
      await page.waitForTimeout(150);
    }
    console.log(`web smoke: ${trail.length} trail moves and reset matched`);
  } else if (args.includes("--doorways")) {
    // The same relay runs in pixels in 2D and metres in 3D.
    let home;
    let crate;
    const near = (value, target, span) => Math.abs(value - target) < Math.abs(span) * 0.05;
    const retracted = (s) => near(s.Player[0], home.Player[0], home.Hall[0] - home.Player[0]);
    const waitFor = async (where, reached, start = false) => {
      const deadline = Date.now() + 60000;
      let retry = 0;
      while (Date.now() < deadline && !errors().length) {
        await checkPlayer();
        const all = await actors();
        const crates = Object.keys(all).filter((id) => all[id].name === "Crate");
        if (crates.length > 1 || (crate !== undefined && crates[0] !== crate)) {
          fail("expected the same single crate at " + where + ", got " + JSON.stringify(crates));
        }
        const state = Object.fromEntries(Object.values(all).map((a) => [a.name, a.position]));
        if (!state.Hall || !state.Shaft || !state.Player || !state.Return || !state.Crate) {
          await page.waitForTimeout(100);
          continue;
        }
        home ??= state;
        crate ??= crates[0];
        if (reached(state)) {
          console.log("web smoke: " + where, state.Crate);
          return;
        }
        // Warm-up may still hold the green flag when the first press arrives.
        if (start && retracted(state) && Date.now() >= retry) {
          await page.keyboard.press("d", { delay: 200 });
          retry = Date.now() + 3000;
        }
        await page.waitForTimeout(100);
      }
      dump();
      fail("never reached " + where);
    };
    for (let pass = 0; pass < 2; pass++) {
      await waitFor("crate in shaft", (s) =>
        near(s.Crate[0], s.Shaft[0], s.Shaft[0] - s.Hall[0]) && s.Crate[1] > s.Shaft[1], true);
      await page.keyboard.press("a", { delay: 200 });
      await waitFor("teal paddle retracted", retracted);
      if (home.Camera && pass === 0) {
        await page.keyboard.press("2", { delay: 200 });
        await waitFor("view from the hall", (s) => s.Camera[0] < -1 && s.Camera[2] < 1);
      }
      await page.keyboard.press("s", { delay: 200 });
      await waitFor("crate back in hall", (s) =>
        s.Crate[0] < s.Hall[0] && near(s.Crate[1], s.Hall[1], home.Return[1] - s.Shaft[1]));
      await page.keyboard.press("w", { delay: 200 });
      await waitFor("violet paddle retracted", (s) =>
        near(s.Return[1], home.Return[1], home.Return[1] - s.Shaft[1]));
      if (home.Camera) {
        await page.keyboard.press(pass === 0 ? "3" : "1", { delay: 200 });
        await waitFor(pass === 0 ? "view from the shaft" : "overview", (s) =>
          pass === 0 ? s.Camera[0] > 1 && s.Camera[2] < 1 : near(s.Camera[2], home.Camera[2], 1));
      }
    }
  } else if (moves !== undefined) {
    const id = Object.keys(before).find((id) => before[id].name === moves);
    if (!id) fail(`no actor called ${moves}: ${JSON.stringify(before)}`);
    const where = (all) => JSON.stringify(all[id] && all[id].position);
    let now = where(before);
    const until = Date.now() + 60000;
    while (now === where(before) && Date.now() < until && !errors().length) {
      await page.waitForTimeout(1000);
      now = where(await actors());
    }
    if (now === where(before) && !errors().length) {
      dump();
      fail(`${moves} stood still at ${now}`);
    }
    console.log(`web smoke: ${moves} moved from ${where(before)} to ${now}`);
  } else {
    await page.waitForTimeout(3000);
  }
  await checkPlayer();
  if (errors().length) {
    dump();
    fail("errors in the console:\n" + errors().join("\n"));
  }
  console.log("web smoke: ok, the game is running");
  await browser.close();
})().catch((error) => fail(error.stack || String(error)));
