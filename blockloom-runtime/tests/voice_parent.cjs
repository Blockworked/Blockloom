// Isolated player experiment. Only the numbered routes come from Rust.
// A local 1 kHz test track stands in for a microphone. No device or network is opened.
const assert = require("node:assert/strict");
const { chromium } = require("playwright");
const [grants, routes] = process.argv.slice(2).map((arg) => JSON.parse(arg));

function mount({ grants, routes }) {
  const enable = document.querySelector("#enable");
  const talk = document.querySelector("#talk");
  const stop = document.querySelector("#stop");
  const status = document.querySelector("output");
  let permitted = false, current;
  const trusted = (event) => event.isTrusted && !document.hidden && document.hasFocus();
  const delivered = [[], [], [], []];
  const trace = (window.trace = { starts: 0, packets: 0, tracks: [], errors: [] });

  function release(disarm) {
    const session = current;
    current = null;
    if (disarm) talk.disabled = true;
    status.textContent = talk.disabled ? "Off" : "Ready";
    talk.setAttribute("aria-pressed", "false");
    if (!session) return;
    session.track.stop();
    session.reader.cancel().catch(() => {});
    if (session.encoder.state !== "closed") session.encoder.close();
    session.context.close().catch(() => {});
  }

  window.select = (role) => {
    release(true);
    permitted = grants[role] === true;
    enable.disabled = !permitted;
  };
  window.select(0);
  enable.onclick = (event) => {
    if (!trusted(event) || !permitted) return;
    talk.disabled = false;
    status.textContent = "Ready";
  };

  async function press(event) {
    if (!trusted(event) || !permitted || talk.disabled || current || event.repeat) return;
    const context = new AudioContext({ sampleRate: 48000 });
    const sink = context.createMediaStreamDestination();
    sink.channelCount = 1;
    const test = context.createOscillator();
    test.frequency.value = 1000;
    test.connect(sink);
    test.start();
    const [track] = sink.stream.getAudioTracks();
    trace.tracks.push(track);
    trace.starts++;
    const reader = new MediaStreamTrackProcessor({ track }).readable.getReader();
    const session = { track, reader, context };
    const fail = (error) => {
      if (session !== current) return;
      trace.errors.push(String(error));
      release(true);
    };
    const encoder = new AudioEncoder({
      error: fail,
      output(chunk, metadata) {
        if (session !== current || trace.packets >= routes.length) return;
        if (metadata.decoderConfig) trace.config = metadata.decoderConfig;
        const sequence = ++trace.packets;
        for (const recipient of routes[sequence - 1]) delivered[recipient].push({ sequence, chunk });
      },
    });
    current = Object.assign(session, { encoder });
    status.textContent = "Talking";
    talk.setAttribute("aria-pressed", "true");
    track.onended = () => {
      if (session === current) release(true);
    };
    try {
      encoder.configure({ codec: "opus", sampleRate: 48000, numberOfChannels: 1, bitrate: 24000 });
      await context.resume();
      while (current === session && trace.packets < routes.length) {
        const { value, done } = await reader.read();
        if (done) break;
        if (current === session && encoder.encodeQueueSize < 8) encoder.encode(value);
        value.close();
      }
    } catch (error) {
      fail(error);
    }
  }
  talk.onpointerdown = (event) => {
    if (event.button !== 0) return;
    talk.setPointerCapture(event.pointerId);
    press(event);
  };
  talk.onkeydown = (event) => {
    if (event.code === "Space") press(event);
  };
  talk.onpointerup = talk.onlostpointercapture = () => release(false);
  talk.onkeyup = (event) => {
    if (event.code === "Space") release(false);
  };
  talk.onpointercancel = talk.onblur = stop.onclick = window.onblur = window.onpagehide = () => release(true);
  document.onvisibilitychange = () => {
    if (document.hidden) release(true);
  };

  window.inspect = async () => {
    const pcm = [];
    const decoder = new AudioDecoder({
      error(error) { trace.errors.push(String(error)); },
      output(frame) {
        const samples = new Float32Array(frame.numberOfFrames);
        frame.copyTo(samples, { planeIndex: 0, format: "f32-planar" });
        frame.close();
        pcm.push(samples);
      },
    });
    decoder.configure(trace.config);
    for (const { chunk } of delivered[1]) decoder.decode(chunk);
    await decoder.flush();
    decoder.close();
    const samples = pcm.find((p) => p.some((s) => s > 0.25));
    if (!samples) throw Error("Missing Opus signal: check the synthetic input track");
    const levels = [];
    for (const pan of [-1, 1, 0]) {
      const context = new OfflineAudioContext(2, samples.length, 48000);
      const voice = context.createBufferSource();
      voice.buffer = context.createBuffer(1, samples.length, 48000);
      voice.buffer.copyToChannel(samples, 0);
      const position = context.createStereoPanner();
      position.pan.value = pan;
      const bus = context.createGain();
      bus.gain.value = 0.5;
      voice.connect(position).connect(bus).connect(context.destination);
      voice.start();
      const mix = await context.startRendering();
      levels.push([0, 1].map((ear) => Math.max(...mix.getChannelData(ear).map(Math.abs))));
    }
    return { levels, errors: trace.errors, ids: delivered.map((all) => all.map((p) => p.sequence)) };
  };
}

(async () => {
  const browser = await chromium.launch({ executablePath: process.env.CHROMIUM || undefined });
  try {
    const page = await browser.newPage();
    const errors = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await page.route("**/*", (route) => route.fulfill({
      contentType: "text/html",
      headers: { "Permissions-Policy": "microphone=()" },
      body: '<button id="enable">Enable voice</button><button id="talk" disabled>Hold to talk</button>' +
        '<button id="stop">Stop</button><output></output><iframe sandbox="allow-scripts"></iframe>',
    }));
    await page.goto("http://localhost/");
    await page.evaluate(mount, { grants, routes });
    const talk = page.locator("#talk");
    assert.equal(await page.evaluate(() => document.featurePolicy.allowsFeature("microphone")), false);
    const game = page.frames().find((frame) => frame.parentFrame());
    assert.equal(await game.evaluate(() => {
      try {
        return parent.document.querySelector("#talk") !== null;
      } catch (error) {
        if (error.name !== "SecurityError") throw error;
        return false;
      }
    }), false);
    for (const role of [0, 1, 2]) {
      await page.evaluate((role) => window.select(role), role);
      if (role < 2) assert.ok(await page.locator("#enable").isDisabled());
      await page.evaluate(() => {
        document.querySelector("#enable").click();
        document.querySelector("#talk").dispatchEvent(new KeyboardEvent("keydown", { code: "Space" }));
      });
      assert.ok(await talk.isDisabled());
    }
    await page.locator("#enable").click();
    await talk.focus();
    await talk.dispatchEvent("keydown", { code: "Space" });
    assert.equal(await page.evaluate(() => trace.starts), 0);
    await page.keyboard.down("Space");
    await page.waitForFunction(() => trace.packets === 36 || trace.errors.length);
    await page.keyboard.up("Space");
    const { levels, ids, errors: codec } = await page.evaluate(() => window.inspect());
    assert.deepEqual(codec, []);
    const accepted = Array.from({ length: 36 }, (_, i) => i + 1)
      .filter((seq) => seq < 9 || (seq >= 17 && seq < 25) || seq >= 29);
    assert.deepEqual(ids, [[], accepted, [], []]);
    const [[left, quietR], [quietL, right], [a, b]] = levels;
    assert.ok(left > 0.1 && right > 0.1 && quietR < 1e-6 && quietL < 1e-6);
    assert.ok(Math.abs(a - b) < 1e-6 && Math.abs(a * Math.SQRT2 - left) < 1e-5);
    assert.ok(await page.evaluate(() => trace.starts === 1 && trace.tracks[0].readyState === "ended"));
    // Each interruption must require a fresh opt-in, including while Space remains down.
    for (const change of ["ended", "expired", "blur", "stop"]) {
      await page.evaluate(() => window.select(2));
      assert.ok(await talk.isDisabled());
      await page.locator("#enable").click();
      await talk.focus();
      if (change === "ended") {
        await talk.hover();
        await page.mouse.down();
      } else {
        await page.keyboard.down("Space");
      }
      assert.equal(await talk.getAttribute("aria-pressed"), "true");
      if (change === "ended") {
        await page.evaluate(() => trace.tracks.at(-1).dispatchEvent(new Event("ended")));
        await page.mouse.up();
      } else {
        if (change === "expired") await page.evaluate(() => window.select(1));
        if (change === "blur") await page.locator("iframe").focus();
        if (change === "stop") await page.locator("#stop").click();
        assert.ok(await talk.isDisabled());
        await page.keyboard.up("Space");
      }
      assert.ok(await talk.isDisabled());
      assert.equal(await talk.getAttribute("aria-pressed"), "false");
      assert.ok(await page.evaluate(() => trace.tracks.every((t) => t.readyState === "ended")));
    }
    assert.equal(await page.evaluate(() => trace.starts), 5);
    assert.deepEqual(await page.evaluate(() => trace.errors), []);
    assert.deepEqual(errors, []);
    console.log("Verified 36 encoded packets, 24 deliveries to the teammate, both orientations and centered playback");
  } finally {
    await browser.close();
  }
})();
