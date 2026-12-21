// A hosted Web export with two possible destinations. Run from the repository root.
const assert = require("node:assert/strict");
const { execFileSync } = require("node:child_process");
const { mkdirSync, mkdtempSync, readFileSync, writeFileSync, rmSync } = require("node:fs");
const { tmpdir } = require("node:os");
const { join, resolve } = require("node:path");
const { chromium } = require("playwright");

const tmp = mkdtempSync(join(tmpdir(), "blockloom-stream-"));
const game = join(tmp, "Scenes (Web)");
const text = (value) => ({ kind: "Text", value });

function build() {
  const root = join(tmp, "source");
  mkdirSync(join(root, "assets/scenes"), { recursive: true });
  mkdirSync(join(root, "assets/scripts"), { recursive: true });
  writeFileSync(
    join(root, "assets/scripts/travel.rs"),
    `
    use blockloom::*;
    fn tick(me: &Actor, _dt: f32) {
      if me.key_down("h") { me.switch_scene("Hill", "none"); }
    }
    blockloom::export!(tick = tick);
  `,
  );
  const names = ["Start", "Lake", "Hill"];
  const scenes = names.map((name) => ({
    id: name,
    name,
    path: "assets/scenes/" + name + ".blockscene",
    mode: "TwoD",
  }));
  writeFileSync(
    join(root, "project.blockloom"),
    JSON.stringify({
      name: "Scenes",
      scenes,
      active_scene: "Hill",
      default_scene: "Start",
    }),
  );
  for (const { name, path } of scenes) {
    const image = "assets/" + name + ".png";
    writeFileSync(
      join(root, image),
      Buffer.from(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
        "base64",
      ),
    );
    const strands = [
      {
        id: name + "strand",
        x: 0,
        y: 0,
        instructions: [
          { id: name + "key", kind: { type: "WhenKeyPressed", key: "l" } },
          { id: name + "go", kind: { type: "SwitchScene", scene: text("Lake"), transition: text("fade") } },
        ],
      },
    ];
    writeFileSync(
      join(root, path),
      JSON.stringify({
        id: name,
        name,
        components: [{ component: "Dimension", mode: "TwoD" }],
        actors: [
          {
            id: name + "actor",
            name,
            strands: name === "Lake" ? [] : strands,
            components: [
              ...(name === "Lake" ? [{ component: "Script", path: "assets/scripts/travel.rs" }] : []),
              { component: "Look", visual: { shape: "Image", path: image, size: [32, 32] } },
            ],
          },
        ],
      }),
    );
  }
  const shell = process.env.BLOCKLOOM_SHELL || resolve("target/release/blockloom-shell");
  execFileSync(shell, ["--no-state"], {
    input: [
      `open-project path=${JSON.stringify(root)}`,
      `build-game path=${JSON.stringify(tmp)} target=wasm32-unknown-unknown streamScenes=true`,
      "exit",
      "",
    ].join("\n"),
    env: { ...process.env, XDG_DATA_HOME: join(tmp, "data"), XDG_CONFIG_HOME: join(tmp, "config") },
    stdio: ["pipe", "inherit", "inherit"],
  });
  const manifest = JSON.parse(readFileSync(join(game, "scenes.json")));
  assert.deepEqual(Object.keys(manifest.scenes), ["Hill", "Lake"]);
  return manifest;
}

async function check(browser, manifest, direct) {
  const page = await browser.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  page.on("console", (message) => {
    if (message.text().includes("%cERROR%c")) errors.push(message.text());
  });
  if (direct)
    await page.addInitScript(() => {
      window.Worker = class {
        constructor() {
          throw Error("Test direct mode");
        }
      };
    });
  const requests = [];
  const lake = manifest.scenes.Lake.part.file;
  const hill = manifest.scenes.Hill.part.file;
  const files = new Set([
    "Scenes.html",
    "scenes.json",
    manifest.player.file,
    manifest.opening.file,
    lake,
    hill,
  ]);
  await page.route("**/*", (route) => {
    const path = new URL(route.request().url()).pathname.slice(1);
    if (!files.has(path)) return route.abort();
    if (path === lake || path === hill) requests.push(path);
    if (requests.length === 1 && path === lake) return route.fulfill({ status: 503 });
    if (requests.length === 3 && path === hill) {
      // A complete, same-length response with the wrong digest must also stay pending.
      const body = readFileSync(join(game, path));
      body[0] ^= 1;
      return route.fulfill({ body });
    }
    return route.fulfill({ path: join(game, path) });
  });
  await page.goto("http://localhost/Scenes.html");
  await page.waitForFunction(() => window.blockloomReady);
  assert.equal(await page.evaluate(() => !!window.blockloomServer), !direct);
  await page.click("#play");
  const scene = (name) =>
    page.waitForFunction(
      (name) => Object.values(JSON.parse(blockloom.game_actors())).some((a) => a.name === name),
      name,
      { timeout: 12000 },
    );
  const press = (key) => page.keyboard.press(key, { delay: 150 });
  await scene("Start");
  await page.waitForFunction(() => blockloom.game_ready() && !document.getElementById("cover"));
  await page.waitForTimeout(300);
  assert.deepEqual(requests, []);
  await press("l");
  await page.locator("#scene-loading.blocking button").waitFor({ timeout: 5000 });
  await scene("Start");
  await page.getByText("Retry").click();
  await scene("Lake");
  await page.waitForTimeout(850);
  await press("h");
  await page.locator("#scene-loading.blocking button").waitFor({ timeout: 5000 });
  await scene("Lake");
  await page.getByText("Retry").click();
  await scene("Hill");
  await page.waitForTimeout(850);
  await press("l");
  await scene("Lake");
  assert.deepEqual(requests, [lake, lake, hill, hill]);
  assert.equal(await page.locator("#problem").textContent(), "");
  assert.equal(await page.locator("[data-blockloom-error]").count(), 0);
  assert.deepEqual(errors, []);
  await page.close();
  console.log("Scene downloads, retry and revisit passed in " + (direct ? "direct" : "worker") + " mode");
}

(async () => {
  const manifest = build();
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM || undefined,
    ignoreDefaultArgs: ["--enable-unsafe-swiftshader"],
    args: ["--enable-gpu", "--enable-features=Vulkan", "--use-angle=vulkan"],
  });
  try {
    await check(browser, manifest, false);
    await check(browser, manifest, true);
  } finally {
    await browser.close();
  }
})().finally(() => rmSync(tmp, { recursive: true, force: true }));
