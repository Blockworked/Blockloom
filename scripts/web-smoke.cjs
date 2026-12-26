// Smoke run of a single-file web build: opens the page straight
// from disk, waits for it to unpack, clicks to play, and checks the world
// built, its scripts opened, and the world moves. Movement is read from the
// player's `game_actors()`, since headless Chromium can't screenshot a
// WebGPU canvas.
//
//   node scripts/web-smoke.cjs <game.html> [--scripts N] [--moves ACTOR] [--doorways] [--direct] [--headed]
//
// The game must run on its integrated server's worker unless `--direct`
// says the page plays it itself.
//
// Needs Playwright (`npm i -g playwright`, found through NODE_PATH) and a
// Chromium with WebGPU. Use --headed for drivers that need a display surface.

const path = require("path");
const { chromium } = require("playwright");

const args = process.argv.slice(2);
const page_file = args.find((arg) => !arg.startsWith("--"));
const option = (name) => {
  const at = args.indexOf(name);
  return at >= 0 ? args[at + 1] : undefined;
};
if (!page_file) {
  console.error("usage: node scripts/web-smoke.cjs <game.html> [--scripts N] [--moves ACTOR] [--doorways] [--direct] [--headed]");
  process.exit(2);
}
const want_scripts = option("--scripts");
const moves = option("--moves");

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

  await page.goto("file://" + path.resolve(page_file));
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
  if (worker === args.includes("--direct")) {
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
  const before = await actors();
  if (args.includes("--doorways")) {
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
