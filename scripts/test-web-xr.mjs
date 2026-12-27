// Exercise the exported page's headset requests without a browser or headset.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import vm from "node:vm";

const source = await readFile(new URL("../blockloom-core/src/web_build/xr.js", import.meta.url), "utf8");
function browser(modes, session) {
  const requests = [];
  const xr = {
    async isSessionSupported(mode) { return modes.includes(mode); },
    async requestSession(mode) {
      requests.push(mode);
      if (session) return session;
      throw Error("Permission denied");
    },
  };
  const context = {
    navigator: { xr },
    window: { requestAnimationFrame() {}, cancelAnimationFrame() {} },
    document: { createElement() { return { getContext: () => new Proxy({}, { get: () => () => true }) }; } },
    XRWebGLLayer: class {},
  };
  vm.runInNewContext(source, context);
  return { page: context.blockloomXr, requests };
}

function display(rates) {
  const calls = [];
  const session = {
    frameRate: 72,
    supportedFrameRates: rates,
    async updateTargetFrameRate(hz) {
      calls.push(hz);
      await Promise.resolve();
      this.frameRate = hz;
    },
    updateRenderState() {},
    async requestReferenceSpace() { return {}; },
    requestAnimationFrame() {},
    addEventListener(event, callback) { if (event === "end") this.end = callback; },
  };
  return { ...browser(["immersive-vr"], session), session, calls };
}

test("refresh requests follow advertised rates and restore the initial rate", async () => {
  const { page, session, calls } = display(new Float32Array([90, NaN, 72, 120]));
  await page.enter();
  assert.equal(page.maxHz, 120);
  page.targetHz = 0;
  assert.deepEqual(calls, []);
  page.targetHz = 120;
  page.targetHz = 100;
  page.targetHz = 100;
  await new Promise(setImmediate);
  assert.deepEqual(calls, [120, 90]);
  page.targetHz = 0;
  await new Promise(setImmediate);
  assert.equal(session.frameRate, 72);
  session.end();
  assert.equal(page.maxHz, 0);
  page.targetHz = 90;
  assert.deepEqual(calls, [120, 90, 72]);
});

test("unsupported or rejected requests keep the headset session running", async () => {
  for (const rates of [undefined, [72], [72, 90]]) {
    const { page, session, calls } = display(rates);
    session.updateTargetFrameRate = async hz => { calls.push(hz); throw Error("Unavailable"); };
    await page.enter();
    page.targetHz = 120;
    await new Promise(setImmediate);
    assert.equal(page.playing, true);
    assert.deepEqual(calls, rates?.length === 2 ? [90] : []);
  }
});

test("returning to default while a rate is pending uses the exact original rate", async () => {
  const { page, session, calls } = display([119.99, 71.99, 90]);
  // The active frameRate will not update until a later frame.
  session.updateTargetFrameRate = async hz => { calls.push(hz); };
  await page.enter();
  page.targetHz = 120;
  page.targetHz = 0;
  await new Promise(setImmediate);
  assert.deepEqual(calls, [119.99, 71.99]);
});

test("ending a session abandons queued refresh changes", async () => {
  const { page, session, calls } = display([72, 90, 120]);
  await page.enter();
  page.targetHz = 120;
  page.targetHz = 90;
  session.end();
  await new Promise(setImmediate);
  assert.deepEqual(calls, [120]);
  assert.equal(page.playing, false);
});

const room = { component: "VrPlayer", vr_player: { real_room: true } };
const project = { actors: [{ id: "me", components: [room] }] };

test("the cover can start in the real room before the first game frame", async () => {
  const { page, requests } = browser(["immersive-ar", "immersive-vr"]);
  assert.equal(await page.supported(project), true);
  await assert.rejects(page.enter(), /Permission denied/);
  page.wantsRoom = false;
  await assert.rejects(page.enter(), /Permission denied/);
  assert.deepEqual(requests, ["immersive-ar", "immersive-vr"]);
});

test("a headset without passthrough uses VR", async () => {
  const { page, requests } = browser(["immersive-vr"]);
  assert.equal(await page.supported(project), true);
  await assert.rejects(page.enter(), /Permission denied/);
  assert.deepEqual(requests, ["immersive-vr"]);
});

test("another player's settings do not request the room", async () => {
  const { page, requests } = browser(["immersive-ar", "immersive-vr"]);
  const motor = { component: "CharacterMotor", motor: { player: 1 } };
  await page.supported({ actors: [{ id: "guest", components: [room, motor] }] });
  await assert.rejects(page.enter(), /Permission denied/);
  assert.deepEqual(requests, ["immersive-vr"]);
});
