// Check the streamed Pumps export in a disposable browser using the real Web player.
const assert = require("node:assert/strict");
const { readdirSync } = require("node:fs");
const { join, resolve } = require("node:path");
const { chromium } = require("playwright");

assert.ok(process.argv[2], "Missing build: pass the exported Pumps (Web) directory");
const game = resolve(process.argv[2]);
const files = new Set(readdirSync(game, { withFileTypes: true }).filter((f) => f.isFile()).map((f) => f.name));
assert.ok(files.has("Pumps.html") && files.has("scenes.json"), "Missing game: build Pumps with streamScenes=true");

// CPAL submits stereo buffers. Record measurements at submission without changing their schedule.
function monitor(direct) {
  if (direct) {
    window.Worker = class {
      constructor() {
        throw Error("Test direct mode");
      }
    };
  }
  const out = (window.monitor = { blocks: [], silent: 0 });
  const start = AudioBufferSourceNode.prototype.start;
  AudioBufferSourceNode.prototype.start = function (...args) {
    const result = start.apply(this, args);
    const buf = this.buffer;
    if (buf?.numberOfChannels !== 2) return result;
    const l = buf.getChannelData(0);
    const r = buf.getChannelData(1);
    const block = { rate: buf.sampleRate, n: l.length, a: 0, b: 0, ac: 0, bc: 0, state: this.context.state };
    let pa = 0, pb = 0;
    for (let i = 0; i < l.length; i++) {
      // The nearer ear gets twice as much of each machine as the other ear.
      const a = (2 * l[i] - r[i]) / 1.5;
      const b = (2 * r[i] - l[i]) / 1.5;
      block.a += a ** 2;
      block.b += b ** 2;
      if (pa < 0 && a >= 0) block.ac++;
      if (pb < 0 && b >= 0) block.bc++;
      pa = a;
      pb = b;
    }
    block.a = Math.sqrt(block.a / l.length);
    block.b = Math.sqrt(block.b / l.length);
    if (block.b > 0.001 || block.a > 0.001) {
      out.blocks.push({ ...block, gap: out.silent });
      out.silent = 0;
    } else if (out.blocks.length) out.silent += buf.duration;
    return result;
  };
}

function checkLevels(blocks) {
  const level = 12000 / 32768 * 0.8 * (1 - 250 / 900) / Math.SQRT2;
  const near = (v, target) => Math.abs(v / level - target) < 0.035;
  const runs = [];
  let transitions = 0;
  // The initial and final device buffers can include silence.
  for (const row of blocks.slice(1, -1)) {
    const { n, a, b, ac, bc, rate, state, gap } = row;
    assert.equal(state, "running");
    assert.equal(gap, 0);
    const matches = (cycles, hz) => Math.abs(cycles - hz * n / rate) <= 1.1;
    assert.ok(near(b, 1) && matches(bc, 440), JSON.stringify(row));
    let hz;
    if (near(a, 1) && matches(ac, 440)) hz = 440;
    else if (near(a, 0.5) && matches(ac, 880)) hz = 880;
    else if (near(a, 0)) hz = 0;
    else {
      // A pitch or gain change can fall inside a buffer.
      assert.ok(++transitions <= 4, JSON.stringify(row));
      continue;
    }
    if (runs.at(-1)?.hz !== hz) runs.push({ hz, seconds: 0 });
    runs.at(-1).seconds += n / rate;
  }
  assert.deepEqual(runs.map((v) => v.hz), [440, 880, 0]);
  assert.ok(runs.every((v) => v.seconds > 0.4), JSON.stringify(runs));
}

async function check(browser, direct) {
  const page = await browser.newPage({ viewport: { width: 820, height: 580 } });
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  page.setDefaultTimeout(60000);
  await page.addInitScript(monitor, direct);
  await page.route("**/*", (route) => {
    const url = new URL(route.request().url());
    const file = decodeURIComponent(url.pathname.slice(1));
    if (url.origin !== "http://localhost" || !files.has(file)) return route.abort();
    return route.fulfill({ path: join(game, file) });
  });
  await page.goto("http://localhost/Pumps.html");
  await page.waitForFunction(() => window.blockloomReady);
  assert.equal(await page.evaluate(() => !!window.blockloomServer), !direct);
  await page.click("#play");
  await page.waitForFunction(() => blockloom.game_ready() && window.monitor.silent > 0.5);
  const blocks = await page.evaluate(() => window.monitor.blocks);
  assert.deepEqual(errors, []);
  checkLevels(blocks);
  console.log(direct ? "Direct" : "Worker", "passed", blocks.length, "stereo buffers at", blocks[0].rate, "Hz");
  await page.close();
}

(async () => {
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM || undefined,
    args: [
      "--enable-unsafe-webgpu", "--enable-features=Vulkan", "--use-vulkan=swiftshader",
      "--use-angle=swiftshader", "--enable-unsafe-swiftshader",
    ],
  });
  try {
    await check(browser, false);
    await check(browser, true);
  } finally {
    await browser.close();
  }
})();
