// Exercise the exported page's headset requests without a browser or headset.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import vm from "node:vm";

const source = await readFile(new URL("../blockloom-core/src/web_build/xr.js", import.meta.url), "utf8");
function browser(modes) {
  const requests = [];
  const xr = {
    async isSessionSupported(mode) { return modes.includes(mode); },
    async requestSession(mode) {
      requests.push(mode);
      throw Error("Permission denied");
    },
  };
  const context = {
    navigator: { xr },
    window: { requestAnimationFrame() {}, cancelAnimationFrame() {} },
    document: { createElement() { return {}; } },
  };
  vm.runInNewContext(source, context);
  return { page: context.blockloomXr, requests };
}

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
