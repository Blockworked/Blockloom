import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import test from "node:test";
import { pathToFileURL } from "node:url";

const loom = process.env.LOOM_TEST_DIR
  ? pathToFileURL(resolve(process.env.LOOM_TEST_DIR) + "/")
  : new URL("../../../blockworked.com/apps/loom/", import.meta.url);
const { launch } = await import(new URL("test-browser/studio-session.js", loom));
const fixture = process.env.LOOM_TEST_PUMPS;
assert.ok(fixture, "Missing Pumps fixture: set LOOM_TEST_PUMPS as described in docs/audio.md");
const project = JSON.parse(readFileSync(resolve(fixture, "pumps.json"), "utf8"));

test("Studio plays the exported Pumps, then retunes and stops only the left machine", async (t) => {
  const { origin, page, read, ready, click } = await launch(t);
  page.setDefaultTimeout(30000);
  await page.route("**/api/examples/platformer", (route) => route.fulfill({ json: project }));
  await page.goto(origin + "/studio?example=platformer&view=game");
  await ready();
  const doc = await read();
  assert.deepEqual(doc.actors.map((a) => a.name), ["Pump A", "Pump B"]);
  await page.evaluate(() => {
    const voices = (window.pumps = []);
    // Tap the real PCM after per-voice gain without changing the output path.
    const outputs = new WeakMap();
    const connect = AudioNode.prototype.connect;
    AudioNode.prototype.connect = function (target, ...args) {
      outputs.set(this, target);
      return connect.call(this, target, ...args);
    };
    const start = AudioBufferSourceNode.prototype.start;
    AudioBufferSourceNode.prototype.start = function (...args) {
      const gain = outputs.get(this);
      const pan = outputs.get(gain);
      const tap = this.context.createAnalyser();
      tap.fftSize = 4096;
      const pcm = new Float32Array(tap.fftSize);
      connect.call(gain, tap);
      const voice = { rows: [], pan: pan.pan.value, ended: false };
      voices.push(voice);
      const timer = setInterval(() => {
        tap.getFloatTimeDomainData(pcm);
        let crossings = 0;
        let square = 0;
        for (let i = 1; i < pcm.length; i++) {
          square += pcm[i] ** 2;
          if (pcm[i - 1] < 0 && pcm[i] >= 0) crossings++;
        }
        voice.rows.push({
          time: this.context.currentTime,
          pitch: this.playbackRate.value,
          gain: gain.gain.value,
          pan: pan.pan.value,
          rms: Math.sqrt(square / pcm.length),
          hz: crossings * this.context.sampleRate / pcm.length,
        });
      }, 40);
      this.addEventListener("ended", () => {
        voice.ended = this.context.currentTime;
        gain.disconnect(tap);
        clearInterval(timer);
      });
      return start.apply(this, args);
    };
  });
  await click("Play");
  await page.waitForFunction(() => window.pumps.length >= 2 && window.pumps.every((v) => v.ended));
  const voices = await page.evaluate(() => window.pumps);
  assert.equal(voices.length, 2);
  const [a, b] = voices.sort((a, b) => a.pan - b.pan);
  assert.ok(a.pan < 0 && b.pan > 0);
  assert.ok(a.ended < b.ended);
  // Skip the analyser history at each transition.
  const first = a.rows.filter((r) => r.pitch === 1).slice(5, -2);
  const faster = a.rows.filter((r) => r.pitch === 2).slice(5, -2);
  const guard = b.rows.slice(5, -2);
  assert.ok(guard.length > 3);
  for (const [span, pitch, gain] of [
    [first, 1, 1],
    [faster, 2, 0.5],
    [guard, 1, 1],
  ]) {
    assert.ok(span.length > 3);
    for (const row of span) {
      assert.equal(row.pitch, pitch);
      assert.ok(Math.abs(row.hz - 440 * pitch) < 20, JSON.stringify(row));
      assert.ok(Math.abs(row.gain / guard[0].gain - gain) < 1e-4);
      assert.ok(Math.abs(row.rms / guard[0].rms - gain) < 0.03);
    }
  }
  assert.ok(guard.every((r) => r.pan === b.pan));
  assert.ok(guard.at(-1).time > a.ended + 0.3);
  assert.ok(a.rows.every((r) => r.pan === a.pan));
  await click("Stop");
  assert.deepEqual((await read()).actors, doc.actors);
});
