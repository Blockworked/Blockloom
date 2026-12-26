import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { gunzipSync } from "node:zlib";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

const loom = process.env.LOOM_TEST_DIR
  ? pathToFileURL(resolve(process.env.LOOM_TEST_DIR) + "/")
  : new URL("../../../blockworked.com/apps/loom/", import.meta.url);
const { validateProject } = await import(new URL("src/validate.js", loom));
const { measure, withinBudget, parts, joinMedia, assetFiles } = await import(new URL("public/media.js", loom));
const { decodeImage } = await import(new URL("public/image-codec.js", loom));
globalThis.document = { getElementById: () => null };
const { default: init, Preview, addFile } = await import(new URL("public/blockloom_web.js", loom));
await init({ module_or_path: gunzipSync(readFileSync(new URL("public/blockloom_web.bin", loom))) });
for (const project of JSON.parse(readFileSync(0, "utf8"))) {
  validateProject(project);
  validateProject(project, { publish: true });
  const pack = measure(project);
  withinBudget(pack);
  validateProject(pack.manifest, { publish: true, detached: true });
  const restored = joinMedia(structuredClone(pack.manifest), [...parts(pack.media)]);
  assert.deepEqual(restored, project);
  if (project.actors[0].name === "Gazer") {
    // Mouse moves, the right stick and the camera heading reach the blocks.
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      const said = () => {
        const [delta, stick, south, connected, ...heading] = JSON.parse(vm.step(1 / 60, "[]"))[0].say.split(" ");
        return { delta: Number(delta), stick: Number(stick), south, connected, heading: heading.map(Number) };
      };
      vm.step(1 / 60, "[]");
      let now = said();
      assert.deepEqual([now.delta, now.stick, now.south, now.connected], [0, 0, "false", "false"]);
      // The fov and pitch blocks reach the camera the page draws.
      let camera = JSON.parse(vm.step(1 / 60, "[]"))[0].components.find((c) => c.component === "Camera").camera;
      assert.deepEqual([camera.fov, camera.pitch], [70, 10]);
      // Looking 10 degrees up and straight ahead along -Z.
      now = said();
      const up = Math.sin((10 * Math.PI) / 180);
      assert.ok(Math.abs(now.heading[0]) < 1e-3 && Math.abs(now.heading[1] - up) < 1e-3 && now.heading[2] < -0.9, String(now.heading));
      // A mouse move reads once, then the view has turned right by its sensitivity.
      vm.orbit(50, 0, 0);
      assert.equal(said().delta, 50);
      now = said();
      assert.equal(now.delta, 0);
      assert.ok(now.heading[0] > 0.1, "the heading turned right: " + now.heading);
      // A held right stick keeps turning the view and reads through the blocks.
      vm.setGamepad(JSON.stringify({ axes: { rightstickx: 1, leftstickx: 9, bogus: 1 }, buttons: ["south", "bogus"] }));
      const before = now.heading[0];
      now = said();
      assert.deepEqual([now.stick, now.south, now.connected], [1, "true", "true"]);
      for (let i = 0; i < 10; i++) now = said();
      assert.ok(now.heading[0] > before + 0.05, "the stick turned the view: " + now.heading);
      vm.setGamepad("null");
      now = said();
      assert.deepEqual([now.stick, now.south, now.connected], [0, "false", "false"]);
      assert.throws(() => vm.setGamepad("{}"));
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.actors[0].name === "Jumper") {
    // Actions answer keys, the mouse and the gamepad: a press fires once,
    // a hold stays down, and an axis reads its value.
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      const say = (keys = []) => {
        vm.step(1 / 60, JSON.stringify(keys));
        return JSON.parse(vm.step(1 / 60, JSON.stringify(keys)))[0].say;
      };
      assert.equal(say(), "0 false 0");
      assert.equal(say(["Space"]), "1 true 0");
      assert.equal(say(["Space"]), "1 true 0", "a held action fires once");
      assert.equal(say(), "1 false 0");
      vm.setMouseButtons('["left","bogus"]');
      assert.equal(say(), "2 true 0");
      vm.setMouseButtons("[]");
      assert.equal(say(), "2 false 0");
      vm.setGamepad(JSON.stringify({ axes: { rightz: 0.5 }, buttons: ["south"] }));
      assert.equal(say(), "3 true 0.5");
      vm.setGamepad("null");
      assert.equal(say(), "3 false 0");
      assert.throws(() => vm.setMouseButtons("{}"));
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.actors.some((a) => a.name === "Scripted")) {
    // The actor's script runs in the player's sandbox: it moves the actor
    // every tick and answers the blocks' broadcast with one of its own. The
    // page hands the packed files over beside the project, as the player does.
    for (const [id, bytes] of assetFiles(project)) addFile(id, bytes);
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      const at = project.actors.findIndex((a) => a.name === "Scripted");
      const x = (actor) => actor.components.find((c) => c.component === "Place").placement.position[0];
      const start = x(project.actors[at]);
      let me;
      for (let i = 0; i < 10; i++) me = JSON.parse(vm.step(1 / 60, "[]"))[at];
      const log = vm.takeLog();
      assert.equal(me.say, "pong", "the script heard ping and broadcast pong: " + log);
      assert.ok(x(me) >= start + 9 && x(me) <= start + 10, "the script moved the actor: " + x(me) + " " + log);
      // A script's clone and new actor join the frame like the blocks' do.
      const frame = JSON.parse(vm.step(1 / 60, "[]"));
      const ground = project.actors.find((a) => a.name === "Ground");
      assert.ok(frame.some((a) => a.of === ground.id), "the script cloned the ground: " + vm.takeLog());
      const made = frame.find((a) => a.name === "Marker");
      assert.ok(made && x(made) === 2, "the script made an actor");
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.actors.some((a) => a.name === "Ruled")) {
    // Game systems run in the player: one answers the blocks' broadcast, and
    // one that panics loses what it asked for that step and stops.
    for (const [id, bytes] of assetFiles(project)) addFile(id, bytes);
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      const at = project.actors.findIndex((a) => a.name === "Ruled");
      let me;
      let log = [];
      for (let i = 0; i < 10; i++) {
        me = JSON.parse(vm.step(1 / 60, "[]"))[at];
        const lines = vm.takeLog();
        if (lines) log.push(...JSON.parse(lines));
      }
      assert.equal(me.say, "ready", "the system answered hello: " + log);
      assert.ok(
        log.some((line) => line.startsWith('System "breaker" stopped')),
        "the panicking system was stopped: " + log,
      );
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.actors.some((a) => a.name === "Digger")) {
    // The voxel plugin runs inside the player: its reporters and statements
    // reach it, its chunks come out as meshes, and the player stands on them.
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      const at = project.actors.findIndex((a) => a.name === "Digger");
      const ops = [];
      const step = (keys = []) => {
        const actor = JSON.parse(vm.step(1 / 60, JSON.stringify(keys)))[at];
        const meshes = vm.takePluginMeshes();
        if (meshes) ops.push(...JSON.parse(meshes));
        return actor;
      };
      let me;
      for (let i = 0; i < 180; i++) me = step();
      const log = vm.takeLog();
      const puts = ops.filter((op) => op.op === "put");
      assert.ok(puts.length > 0 && puts.every((op) => op.mesh.positions.length > 0 && op.mesh.collider), JSON.stringify(ops.slice(0, 3)).slice(0, 400) + " " + log);
      const [ground, cell, grounded] = me.say.split("|");
      const y = me.components.find((c) => c.component === "Place").placement.position[1];
      assert.equal(grounded, "1", "standing on the voxel ground: " + me.say + " at " + y + " " + log);
      assert.ok(y > Number(ground) - 0.1 && y < 8, "the ground held at " + ground + ": " + y);
      assert.equal(cell, "0", "an empty cell reads as material 0");
      // A plugin statement changes the world, and the chunk is drawn again.
      ops.length = 0;
      step(["KeyK"]);
      for (let i = 0; i < 3; i++) me = step();
      assert.notEqual(me.say.split("|")[1], "0", "the cell is stone now: " + me.say);
      assert.ok(ops.some((op) => op.op === "put"), "the edited chunk is redrawn");
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.actors[0].name === "Walker") {
    // The walker heads for x 300 past a wall 400 tall at the origin, so its
    // route bends round the wall's end before it arrives.
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      let frame,
        wide = 0;
      for (let i = 0; i < 120; i++) {
        frame = JSON.parse(vm.step(1 / 60, "[]"));
        const [x, y] = frame[0].components.find((c) => c.component === "Place").placement.position;
        wide = Math.max(wide, Math.abs(y));
        if (Math.abs(x) < 10) assert.ok(Math.abs(y) > 190, "passes the wall at its end: " + x + " " + y);
      }
      const [x, y] = frame[0].components.find((c) => c.component === "Place").placement.position;
      assert.ok(Math.hypot(x - 300, y) < 1, "arrives: " + x + " " + y);
      assert.ok(wide > 190, "went round the wall: " + wide);
      const log = vm.takeLog();
      assert.ok(!log || !log.includes("Loom"), "no refusals: " + log);
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.actors[0].name === "Tweener") {
    // Scale, turn and color ease linearly over half a second: halfway at a
    // quarter second, there and no longer tweening after it.
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      const at = (frame) => {
        const actor = frame[0];
        const { placement } = actor.components.find((c) => c.component === "Place");
        const { visual } = actor.components.find((c) => c.component === "Look");
        return { scale: placement.scale, turn: placement.rotation[2], color: visual.color, say: actor.say };
      };
      let frame;
      for (let i = 0; i < 15; i++) frame = JSON.parse(vm.step(1 / 60, "[]"));
      let now = at(frame);
      assert.ok(Math.abs(now.scale - 1.5) < 0.1, "halfway scale: " + now.scale);
      assert.ok(Math.abs(now.turn - 45) < 5, "halfway turn: " + now.turn);
      assert.ok(/^#[23][0-9A-F]4[0-9A-F][78][0-9A-F]$/.test(now.color), "halfway color: " + now.color);
      assert.equal(now.say, "true");
      for (let i = 0; i < 30; i++) frame = JSON.parse(vm.step(1 / 60, "[]"));
      now = at(frame);
      assert.equal(now.scale, 2);
      assert.equal(now.turn, 90);
      assert.equal(now.color, "#000000");
      assert.equal(now.say, "false");
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.actors[0].name === "Clocker") {
    // A 2D world runs the day clock, the original knows the clone it made
    // and is no clone itself, and touches count.
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      vm.step(1 / 60, "[]");
      vm.setTouches(JSON.stringify([[{ id: 1, position: [10, 20] }, { id: 2, position: [30, 40] }], true]));
      const frame = JSON.parse(vm.step(1 / 60, "[]"));
      const [time, night, clone, made, touches, parent] = frame[0].say.split(" ");
      assert.ok(Math.abs(time - 22) < 0.01, frame[0].say);
      // 2D lighting is off, so night reads false, as on desktop.
      assert.equal(night, "false", frame[0].say);
      assert.equal(clone, "false", frame[0].say);
      assert.ok(frame.some((a, i) => i > 0 && a.id === made && a.of === frame[0].id), frame[0].say);
      assert.equal(touches, "2", frame[0].say);
      assert.equal(parent, "parent:", frame[0].say);
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.actors[0].name === "Flipper") {
    // The sprite keeps its Y-sort, flips and takes order 3 (rounded).
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      const frame = JSON.parse(vm.step(1 / 60, "[]"));
      const { sprite } = frame[0].components.find((c) => c.component === "Sprite");
      assert.deepEqual([sprite.flip_x, sprite.flip_y, sprite.order, sprite.y_sort], [true, false, 3, true]);
      // The pop squashes one way and stretches the other; the -5 floats up
      // red from the top of the sprite.
      const [px, py] = frame[0].pop;
      assert.ok(px < 1 && py > 1 && Math.abs(px * py - 1) < 1e-4, String(frame[0].pop));
      const [[x, y, rise, alpha, label, tone]] = JSON.parse(vm.floaters());
      const place = frame[0].components.find((c) => c.component === "Place").placement;
      assert.deepEqual([x, label, tone], [place.position[0], "-5", -1]);
      assert.ok(y > place.position[1] && rise > 0 && alpha > 0.9, String([y, rise, alpha]));
      let last;
      for (let i = 0; i < 60; i++) last = JSON.parse(vm.step(1 / 60, "[]"));
      assert.equal(last[0].pop, undefined);
      assert.equal(vm.floaters(), "[]");
      assert.equal(vm.floaters(), undefined);
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.actors[0].name === "Layers") {
    // The layer's live scroll reaches the player through its component; a
    // missing layer is logged, as desktop reports it.
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      const frame = JSON.parse(vm.step(1 / 60, "[]"));
      const { parallax } = frame[0].components.find((c) => c.component === "Parallax");
      assert.deepEqual(parallax, { scroll: [0.25, 0.5], wrap: [true, false], dim: 0.5 });
      const log = JSON.parse(vm.takeLog() ?? "[]");
      assert.ok(log.includes('there\'s no actor named "Ghost"'), JSON.stringify(log));
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.actors[0].name === "Trailer") {
    // A ghost is stamped where the actor stands every 0.05 s in the trail's
    // color, at half alpha fading to nothing; once the trail turns off, the
    // last ghost fades and the page hears it once.
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      // The first ghost lands on the third 60 Hz frame, where the actor
      // stands in that frame.
      let frame, shown;
      for (let i = 0; i < 3; i++) {
        frame = JSON.parse(vm.step(1 / 60, "[]"));
        shown = vm.ghosts();
        assert.equal(shown === undefined, i < 2, String(shown));
      }
      const ghosts = JSON.parse(shown);
      assert.equal(ghosts.length, 1, JSON.stringify(ghosts));
      const [of, x, y, , , scale, , , frameIndex, clip, alpha, color] = ghosts[0];
      const place = frame[0].components.find((c) => c.component === "Place").placement;
      assert.deepEqual([of, x, y, scale, frameIndex, clip, color], [frame[0].id, place.position[0], place.position[1], place.scale, -1, -1, "#FF8800"]);
      assert.equal(alpha, 0.5);
      for (let i = 0; i < 30; i++) vm.step(1 / 60, "[]");
      assert.ok(JSON.parse(vm.ghosts()).length >= 5);
      let last;
      for (let i = 0; i < 60; i++) last = vm.ghosts() ?? last;
      for (let i = 0; i < 60; i++) {
        vm.step(1 / 60, "[]");
        last = vm.ghosts() ?? last;
      }
      assert.equal(last, "[]");
      assert.equal(vm.ghosts(), undefined);
      const log = vm.takeLog();
      assert.ok(!log || !log.includes("Loom"), "no refusals: " + log);
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.actors[0].name === "Stormer") {
    // A far strike flashes the background at once and its thunder comes a
    // second later, quiet for the distance; the storm then strikes on its own.
    assert.equal(project.world.lightning.seed, 7);
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      vm.step(1 / 60, "[]");
      const [level, pulse, color] = JSON.parse(vm.lightning());
      assert.ok(level > 0.8 && level <= 1, String(level));
      assert.deepEqual([pulse, color], [6, "#D8E4FF"]);
      assert.equal(vm.thunderSound(), undefined);
      let flash,
        sound,
        voices,
        frames = 1;
      // Dark again by 1.5 times the decay, heard at 34300 px / 100 / 343 m/s.
      while (frames < 62) {
        vm.step(1 / 60, "[]");
        frames++;
        flash = vm.lightning() ?? flash;
        sound = vm.thunderSound() ?? sound;
        const audio = vm.audio();
        if (audio && !voices) voices = { frames, list: JSON.parse(audio) };
      }
      assert.equal(JSON.parse(flash)[0], 0);
      assert.equal(vm.lightning(), undefined);
      assert.ok(sound instanceof Int16Array && sound.length === 110250, String(sound?.length));
      assert.ok(Math.max(...sound.subarray(0, 22050).map(Math.abs)) > 10000);
      assert.ok(voices.frames >= 60 && voices.frames <= 61, String(voices.frames));
      assert.equal(voices.list.length, 1);
      const [, name, gain, pitch, loop, pan] = voices.list[0];
      assert.deepEqual([name, pitch, loop, pan], ["", 1, false, 0]);
      assert.ok(Math.abs(gain - 0.8 / (1 + 34300 / 1500)) < 1e-4, String(gain));
      // The storm starts at two seconds and strikes near the camera.
      let flashes = 0;
      for (let i = 0; i < 120; i++) {
        vm.step(1 / 60, "[]");
        const now = vm.lightning();
        if (now && JSON.parse(now)[0] > 0.5) flashes++;
        assert.equal(vm.thunderSound(), undefined);
      }
      assert.ok(flashes > 20, String(flashes));
      assert.ok(JSON.parse(vm.audio()).filter((v) => v[1] === "").length > 2);
      const log = vm.takeLog();
      assert.ok(!log || !log.includes("Loom"), "no refusals: " + log);
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.actors[0].name === "Rainer") {
    // Desktop's 2D motes: a storm rains every drop, `set precipitation`
    // leaves them be, an overcast wind blows leaves and a clear sky stops.
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      const kinds = (motes) => {
        const count = [0, 0, 0, 0];
        for (let i = 0; i < motes.length; i += 7) count[motes[i]]++;
        return count;
      };
      vm.step(1 / 60, "[]");
      const storm = vm.motes();
      assert.ok(storm instanceof Float32Array && storm.length === 160 * 7, String(storm?.length));
      const [rain, snow, leaves, splashes] = kinds(storm);
      assert.deepEqual([rain + splashes, snow, leaves], [160, 0, 0]);
      for (let i = 0; i < storm.length; i += 7) {
        const [kind, x, y, w, h, turn, alpha] = storm.subarray(i, i + 7);
        assert.ok(x >= 0 && x < 1 && y >= -0.05 && y <= 1 && alpha >= 0 && alpha <= 1);
        if (kind === 0) {
          assert.equal(w, 1.5);
          assert.ok(h >= 10 && h <= 18 && turn !== 0 && Math.abs(turn) <= 0.6 + 1e-6, String([h, turn]));
        } else assert.ok(Math.abs(h - w * 0.3) < 1e-5 && w >= 6 && w <= 20, String([w, h]));
      }
      // The drops fall between frames.
      vm.step(1 / 60, "[]");
      assert.notDeepEqual([...vm.motes().subarray(0, 3)], [...storm.subarray(0, 3)]);
      let overcast;
      for (let i = 0; i < 60 && !overcast; i++) {
        vm.step(1 / 60, "[]");
        const motes = vm.motes();
        if (motes && kinds(motes)[2]) overcast = motes;
      }
      assert.deepEqual(kinds(overcast), [0, 0, 27, 0]);
      let ended,
        after = 0;
      for (let i = 0; i < 90; i++) {
        vm.step(1 / 60, "[]");
        const motes = vm.motes();
        if (motes?.length === 0) ended = true;
        else if (ended && motes !== undefined) after++;
      }
      assert.ok(ended && after === 0, String([ended, after]));
      const log = vm.takeLog();
      assert.ok(!log || !log.includes("Loom"), "no refusals: " + log);
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.actors[0].name === "Smoker") {
    // One puff rises from just above where it was puffed as a grey density
    // plane, fades as it goes, and the page hears once when it is gone.
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      vm.step(1 / 60, "[]");
      assert.deepEqual(JSON.parse(vm.smoke()), [[1, 10, 20, 0, 2]]);
      const rows = (alpha) => {
        let sum = 0,
          weight = 0;
        for (let i = 0; i < alpha.length; i++) {
          sum += Math.floor(i / 64) * alpha[i];
          weight += alpha[i];
        }
        return [sum / weight, weight];
      };
      const first = vm.smokeAlpha();
      assert.equal(first.length, 64 * 64);
      // Seeded a fifth of the way up, top row first, at most 180.
      assert.ok(first[52 * 64 + 32] > 150 && Math.max(...first) <= 180, String(first[52 * 64 + 32]));
      assert.equal(first[0], 0);
      for (let i = 0; i < 60; i++) vm.step(1 / 60, "[]");
      assert.equal(JSON.parse(vm.smoke()).length, 1);
      const later = vm.smokeAlpha();
      const [was, before] = rows(first);
      const [now, after] = rows(later);
      assert.ok(now < was - 2, `rises: ${was} to ${now}`);
      assert.ok(after < before, `fades: ${before} to ${after}`);
      let last;
      for (let i = 0; i < 1200; i++) {
        vm.step(1 / 60, "[]");
        last = vm.smoke() ?? last;
      }
      assert.equal(last, "[]");
      assert.equal(vm.smokeAlpha().length, 0);
      assert.equal(vm.smoke(), undefined);
      const log = vm.takeLog();
      assert.ok(!log || !log.includes("Loom"), "no refusals: " + log);
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.actors[0].name === "Rebinder") {
    // The run's remap moves Fire from F to G, and the rumble reaches the
    // page once, at half strength for two seconds.
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      const say = (keys) => JSON.parse(vm.step(1 / 60, JSON.stringify(keys)))[0].say;
      say([]);
      assert.equal(vm.takeRumble(), "[0.5,2.0]");
      assert.equal(vm.takeRumble(), undefined);
      assert.equal(say(["KeyF"]), "false");
      assert.equal(say(["KeyG"]), "true");
      const log = vm.takeLog();
      assert.ok(!log || !log.includes("Loom"), "no refusals: " + log);
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.actors[0].name === "Prober") {
    // The ray, its query reporters and the one-shot ray reporter all find
    // the wall's near face 280 along; the torque spins the box at 3.
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      let frame;
      for (let i = 0; i < 5; i++) frame = JSON.parse(vm.step(1 / 60, "[]"));
      const [actor, distance, hit, reach, spin] = frame.find((a) => a.name === "Prober").say.split(" ");
      assert.equal(actor, "Wall", frame[0].say);
      assert.equal(hit, "Wall", frame[0].say);
      assert.ok(Math.abs(distance - 280) < 1 && Math.abs(reach - 280) < 1, frame[0].say);
      assert.ok(Math.abs(spin - 3) < 0.3, "the torque spins the box: " + spin);
      const log = vm.takeLog();
      assert.ok(!log || !log.includes("Loom"), "no refusals: " + log);
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.actors[0].name === "Weatherman") {
    // The world blocks reach the page's environment, half time slows the
    // timer, and a hitstop holds it for its frames.
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      const step = (keys = []) => JSON.parse(vm.step(1 / 60, JSON.stringify(keys)));
      let frame;
      for (let i = 0; i < 5; i++) frame = step();
      // The kick lands at once, in the camera's axes, within desktop's reach.
      const kick = JSON.parse(vm.screen()).slice(3);
      assert.ok(kick.some((n) => n !== 0) && kick.every((n) => Math.abs(n) <= 0.45), String(kick));
      for (let i = 5; i < 60; i++) frame = step();
      const timer = Number(frame[0].say);
      assert.ok(timer > 0.4 && timer < 0.6, "half time: " + timer);
      const [post, fog, , director] = JSON.parse(vm.environment());
      assert.equal(post.exposure_ev, 3);
      assert.ok(fog.height.enabled && Math.abs(fog.height.distance - 20) < 1e-3, JSON.stringify(fog.height));
      assert.equal(director[6], 12);
      // Bars and the white wash are full after a second.
      const [bar, wash, white] = JSON.parse(vm.screen());
      assert.deepEqual([bar, wash, white], [1, 1, 1]);
      for (let i = 0; i < 60; i++) step();
      assert.ok(JSON.parse(vm.screen()).slice(3).every((n) => n === 0), "the shake settles");
      const lamp = frame.find((a) => a.name === "Lamp").components.find((c) => c.component === "Light").light;
      assert.deepEqual([lamp.shadows, lamp.intensity], [true, 1234]);
      step(["KeyH"]);
      const held = Number(step()[0].say);
      for (let i = 0; i < 20; i++) frame = step();
      assert.equal(Number(frame[0].say), held, "the hitstop holds the timer");
      for (let i = 0; i < 20; i++) frame = step();
      assert.ok(Number(frame[0].say) > held, "time runs again after the hitstop");
      const log = vm.takeLog();
      assert.ok(!log || !log.includes("Loom"), "no refusals: " + log);
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.actors[0].name === "Stepper") {
    // The world steps 30 times a second, so a second of 60 Hz frames runs
    // its forever loop about 30 times, not 60.
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      let frame;
      for (let i = 0; i < 60; i++) frame = JSON.parse(vm.step(1 / 60, "[]"));
      const steps = Number(frame[0].say);
      assert.ok(steps >= 28 && steps <= 32, "30 steps a second: " + steps);
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.actors[0].name === "Shaker") {
    // Look dials zoom and shake the 2D view and the reporters read them back;
    // the hitstop holds the world, timer included, for a quarter second.
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      vm.setViewport(800, 450);
      let frame;
      for (let i = 0; i < 30; i++) frame = JSON.parse(vm.step(1 / 60, "[]"));
      const [zoom, shaking, bounded, timer] = frame[0].say.split(" ");
      assert.equal(zoom, "2", frame[0].say);
      assert.equal(shaking, "true", frame[0].say);
      assert.equal(bounded, "false", frame[0].say);
      assert.ok(Number(timer) > 0.1 && Number(timer) < 0.4, "the hitstop held the timer: " + timer);
      const [vx, vy, scale] = JSON.parse(vm.view2d());
      assert.equal(scale, 2);
      const [x, y] = frame[0].components.find((c) => c.component === "Place").placement.position;
      assert.ok(Math.hypot(vx - x, vy - y) > 1e-3, "the shake moves the view: " + vx + " " + vy);
      const log = vm.takeLog();
      assert.ok(!log || !log.includes("Loom"), "no refusals: " + log);
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.actors[0].name === "Follower") {
    // The 2D view follows the camera actor with its offset, at the zoom its
    // view height gives, held inside the bounds: 1000 less half of 800.
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      vm.setViewport(800, 450);
      const frame = JSON.parse(vm.step(0, "[]"));
      const [, y] = frame[0].components.find((c) => c.component === "Place").placement.position;
      const [vx, vy, zoom] = JSON.parse(vm.view2d());
      assert.equal(vx, 600);
      assert.ok(Math.abs(vy - (y + 50)) < 1e-3, "lifted by the offset: " + vy + " " + y);
      assert.equal(zoom, 1);
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.name === "Playground") {
    // Rigidbodies, colliders and constraints run: something dynamic falls.
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      const height = (frame) => frame.map((a) => a.components.find((c) => c.component === "Place").placement.position[1]);
      const before = height(JSON.parse(vm.step(1 / 60, "[]")));
      let frame;
      for (let i = 0; i < 60; i++) frame = JSON.parse(vm.step(1 / 60, "[]"));
      const after = height(frame);
      assert.ok(after.some((y, i) => y < before[i] - 1e-3), "something fell: " + vm.takeLog());
      const log = vm.takeLog();
      assert.ok(!log || !log.includes("Loom"), "no refusals: " + log);
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.actors[0].name === "Cloner") {
    // Clones and made actors join the frame with their own ids, a clone
    // names its template in "of", and a deleted one leaves the frame.
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      const template = project.actors[0].id;
      let frame = JSON.parse(vm.step(1 / 60, "[]"));
      for (let i = 0; i < 3 && frame.length === project.actors.length; i++) frame = JSON.parse(vm.step(1 / 60, "[]"));
      const clone = frame.find((a) => a.of === template);
      assert.ok(clone && clone.id !== template, "the clone joined the frame: " + JSON.stringify(frame.map((a) => a.id)));
      const made = frame.find((a) => a.name === "Made");
      assert.ok(made && !made.of, "the made actor joined the frame");
      assert.equal(made.components.find((c) => c.component === "Place").placement.position[0], 5);
      for (let i = 0; i < 4; i++) frame = JSON.parse(vm.step(1 / 60, "[]"));
      assert.equal(frame.find((a) => a.of === template)?.say, "clone");
      for (let i = 0; i < 30; i++) frame = JSON.parse(vm.step(1 / 60, "[]"));
      assert.ok(!frame.some((a) => a.of === template), "the clone deleted itself");
      assert.equal(frame.length, project.actors.length + 1, "the made actor stays");
      const log = vm.takeLog();
      assert.ok(!log || !log.includes("can't"), "no refusals: " + log);
      // The page gives the clone its template's static parts.
      const { playbackScenes } = await import(new URL("public/playback.js", loom));
      const playback = playbackScenes(project);
      const index = project.scenes.findIndex((scene) => scene.id === project.active_scene);
      frame = JSON.parse(vm.step(1 / 60, "[]"));
      const drawn = playback.actors(Math.max(index, 0), JSON.stringify(frame));
      assert.equal(drawn.length, frame.length, "the page draws every live actor");
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.actors.some((a) => a.name === "Runner")) {
    // The motor's readings and a jump, and ball queries that hit the near
    // wall or nothing, as on desktop.
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      const at = project.actors.findIndex((a) => a.name === "Runner");
      const say = (keys = []) => JSON.parse(vm.step(1 / 60, JSON.stringify(keys)))[at].say.split("|");
      let now;
      for (let i = 0; i < 90; i++) now = say();
      assert.deepEqual(now, ["1", "0", "Wall", "", "0", "3", "1"]);
      say(["KeyJ"]);
      now = say();
      assert.equal(now[0], "0", "the jump leaves the ground");
      assert.ok(Number(now[1]) > 1, "and rises: " + now);
      // The motor reports its jump after the step, so the hat runs on the next.
      now = say();
      assert.deepEqual(now.slice(4), ["1", "2", "0"], "one jump spent of three, off the ground");
      // Holding crouch once landed lowers a first-person eye that follows the stance.
      let me;
      for (let i = 0; i < 120; i++) me = JSON.parse(vm.step(1 / 60, '["KeyC"]'))[at];
      assert.ok(me.crouch > 0.9 && me.crouch < 1.1, "the crouch reaches the camera: " + me.crouch);
      for (let i = 0; i < 120; i++) me = JSON.parse(vm.step(1 / 60, "[]"))[at];
      assert.equal(me.crouch, undefined, "standing again");
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.actors[0].name === "Saver") {
    // Saves leave through takeSaves and come back through loadSaves, as
    // the page keeps them across reloads.
    const run = (saves) => {
      const vm = new Preview(JSON.stringify(pack.manifest));
      vm.loadSaves(saves);
      return vm;
    };
    const say = (vm, keys = []) => {
      vm.step(1 / 60, JSON.stringify(keys));
      return JSON.parse(vm.step(1 / 60, "[]"))[0].say;
    };
    let vm = run("{}");
    let saves;
    try {
      assert.equal(say(vm), "default:0:[]");
      assert.equal(vm.takeSaves(), undefined);
      assert.equal(say(vm, ["KeyS"]), 'default:7:["default"]');
      saves = vm.takeSaves();
      assert.deepEqual(Object.keys(JSON.parse(saves)), ["default"]);
      assert.equal(vm.takeSaves(), undefined);
      assert.throws(() => vm.loadSaves("[]"));
      assert.throws(() => vm.loadSaves("x".repeat(300 * 1024)));
    } finally {
      vm.free();
    }
    vm = run(saves);
    try {
      assert.equal(say(vm), 'default:7:["default"]');
      assert.equal(say(vm, ["KeyK"]), 'slot-2:3:["default","slot-2"]');
      assert.deepEqual(Object.keys(JSON.parse(vm.takeSaves())), ["default", "slot-2"]);
      assert.equal(say(vm, ["KeyD"]), 'slot-2:3:["default"]');
      assert.deepEqual(Object.keys(JSON.parse(vm.takeSaves())), ["default"]);
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.actors[0].name === "Pump A") {
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      const advance = (steps) => {
        for (let i = 0; i < steps; ++i) vm.step(1 / 60, "[]");
        return JSON.parse(vm.audioV2())[1];
      };
      const [a, b] = advance(30);
      assert.equal(a[1], "hum");
      assert.equal(b[1], "hum");
      assert.ok(a[5] < 0 && b[5] > 0);
      const [changed, same] = advance(72);
      assert.equal(changed[0], a[0]);
      assert.equal(changed[3], 2);
      assert.ok(Math.abs(changed[2] - a[2] / 2) < 0.0001);
      const [remaining] = advance(72);
      for (const [voice, seconds] of [[same, 1.2], [remaining, 2.4]]) {
        assert.deepEqual(voice.slice(0, 6), b.slice(0, 6));
        assert.ok(Math.abs(voice[6] - b[6] - seconds) < 0.0001);
      }
      assert.deepEqual(advance(72), []);
      assert.equal(vm.audioV2(), undefined);
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.actors[0].name === "Chirper") {
    // The tone plays, looping, on the effects bus at half volume.
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      vm.step(1 / 60, "[]");
      assert.equal(JSON.parse(vm.step(1 / 60, "[]"))[0].say, "50");
      const voices = JSON.parse(vm.audio());
      assert.equal(voices.length, 2);
      const [[sfx, name, gain, pitch, loop], [music]] = voices;
      assert.equal(vm.audioRoom(), undefined);
      for (let i = 0; i < 10; ++i) vm.step(1 / 60, "[]");
      const [version, , room, sends] = JSON.parse(vm.audioRoom());
      assert.equal(version, 1);
      assert.deepEqual(room.map(n => +n.toFixed(2)), [0.5, 0.8, 3.5, 0.3, 0.35]);
      assert.deepEqual(sends, [[sfx, 0.5], [music, 0]]);
      assert.equal(vm.audioRoom(), undefined);
      assert.deepEqual([name, pitch, loop], ["chirp", 1, true]);
      // The render settings reach the page and last across scenes.
      const environment = vm.environment();
      assert.deepEqual(JSON.parse(environment)[5], ["Low", 0.5, 30]);
      const { playbackScenes } = await import(new URL("public/playback.js", loom));
      const playback = playbackScenes(project);
      playback.actors(0, JSON.stringify(JSON.parse(vm.step(1 / 60, "[]"))), environment);
      assert.deepEqual(playback.scenes[0].world.render, { quality: "Low", scale: 0.5, shadows: 30 });
      assert.throws(() => playback.actors(0, vm.step(1 / 60, "[]"), environment.replace('"Low"', '"Max"')));
      assert.ok(Math.abs(gain - 0.5 * project.settings.sound.sfx_volume * project.settings.sound.master_volume) < 0.05, String(gain));
    } finally {
      vm.free();
    }
    continue;
  }
  if (project.world.mode === "ThreeD") {
    const vm = new Preview(JSON.stringify(pack.manifest));
    try {
      const step = (keys = []) => JSON.parse(vm.step(1 / 60, JSON.stringify(keys)));
      const position = (a) => a.components.find(c => c.component === "Place").placement.position;
      let frame = step();
      if (frame[0].name === "Looker") {
        // A mouse turn moves the first-person view and, with turn_body, the body too.
        vm.orbit(100, 0, 0);
        frame = step();
        const rig = frame[0].components.find(c => c.component === "PlayerCamera").player_camera;
        const yaw = -100 * rig.sensitivity;
        assert.ok(Math.abs(frame[0].orbitYaw + yaw) < 1e-3, "the view turns");
        const turned = frame[0].components.find(c => c.component === "Place").placement.rotation[1];
        assert.ok(Math.abs(turned - yaw) < 1e-3, "the body turns with the view");
        // The look camera asks for the pointer; MouseLocked waits for the page to hold it.
        assert.equal(vm.wantsPointerLock(), true);
        assert.equal(frame[0].say, "false");
        vm.setPointerLocked(true);
        frame = step();
        assert.equal(frame[0].say, "true");
        // A pause freezes the view until the game resumes.
        frame = step(["KeyP"]);
        vm.orbit(100, 0, 0);
        frame = step();
        assert.ok(Math.abs(frame[0].orbitYaw + yaw) < 1e-3, "a paused view holds still");
        frame = step(["Escape"]);
        assert.equal(vm.wantsPointerLock(), false);
        frame = step();
        assert.equal(frame[0].say, "false");
        vm.orbit(100, 0, 0);
        frame = step();
        assert.ok(Math.abs(frame[0].orbitYaw + 2 * yaw) < 1e-3, "the view turns again");
        continue;
      }
      if (frame.some(a => a.name === "Brazier")) {
        // A start burst spawns 20 sparks the browser draws, and the spawn wakes WhenParticles.
        for (let i = 0; i < 3; i++) frame = step();
        const brazier = frame.find(a => a.name === "Brazier");
        assert.equal(brazier.particles?.stride, 9);
        assert.equal(brazier.particles.data.length, 20 * 9);
        assert.ok(brazier.particles.data.every(Number.isFinite));
        assert.equal(brazier.say, "lit");
        continue;
      }
      const lamp = frame.find(a => a.name === "Lantern");
      if (lamp) {
        const start = position(lamp)[1];
        for (let i = 0; i < 60; i++) frame = step();
        const [x, y, z] = position(frame[0]);
        const [a, b, c] = position(frame.find(a => a.name === "Lantern"));
        assert.ok(b < start, "the lantern falls with its parent");
        assert.ok(Math.abs(Math.hypot(a - x, b - y, c - z) - 1) < 1e-3, "the lantern keeps its offset");
        continue;
      }
      if (!frame.some(a => a.name === "Boulder")) continue;
      assert.equal(frame[0].lookTarget, frame[2].id);
      for (let i = 0; i < 120; i++) frame = step();
      assert.ok(position(frame[2])[1] < 1);
      const model=Object.values(project.plugin_resources[0].payload)[0];
      assert.equal(frame[0].doll?.transforms.length,model.skeleton.names.length);
      const {modelGeometry,animateModel}=await import(new URL("src/model-geometry.js",loom));
      const visual=project.actors[0].components.find(c=>c.component==="Look").visual;
      const geometry=modelGeometry(visual,project.plugin_resources);
      const mesh={geometry,material:{}};
      animateModel(mesh,visual,2000,frame[0].modelPose,null,frame[0]);
      assert.ok(geometry.attributes.position.array.every(Number.isFinite));
      const firstPose=geometry.attributes.position.array.slice();
      const impact=frame[0].doll.transforms;
      assert.ok(new Set(impact.map(t=>JSON.stringify(t.slice(3)))).size>=9);
      for(let i=0;i<15;i++) frame=step();
      assert.notDeepEqual(impact,frame[0].doll.transforms);
      animateModel(mesh,visual,2250,frame[0].modelPose,null,frame[0]);
      assert.notDeepEqual(firstPose,geometry.attributes.position.array);
      geometry.dispose();
      assert.equal(frame[0].lookTarget, undefined);
      for (let i = 0; i < 130; i++) frame = step();
      assert.equal(frame[0].lookTarget, frame[2].id);
      assert.ok(frame[0].modelPose.some(([name]) => name === "Idle"));
      vm.orbit(750, 50, 1);
      const startX=position(frame[0])[0];
      assert.equal(frame[0].doll,undefined);
      for(let i=0;i<45;i++) frame=step(["KeyW"]);
      assert.equal(frame[0].orbitYaw, 90);
      const camera = frame[0].components.find(c => c.component === "Camera").camera;
      assert.equal(camera.distance, 4);
      assert.equal(camera.pitch, 21);
      assert.ok(position(frame[0])[0] - startX > 2, JSON.stringify(position(frame[0])));
      assert.ok(frame[0].modelPose.some(([name]) => name === "Walk"));
      for (let i = 0; i < 15; i++) frame = step(["Space"]);
      assert.ok(position(frame[0])[1] > 1.7);
    } finally { vm.free(); }
    continue;
  }
  for (const chunks of pack.media.values()) {
    const pixels = decodeImage(chunks);
    assert.equal(pixels.length, 256 * 128 * 4);
    for (let i = 0; i < pixels.length; i++) {
      assert.equal(pixels[i], [(i >> 2) & 255, i >> 10, 255, 128][i % 4]);
    }
  }
  const vm = new Preview(JSON.stringify(pack.manifest));
  try {
    const first = JSON.parse(vm.step(1 / 60, "[]"))[0];
    if (project.actors[0].strands.length) assert.equal(first.say, "Hello");
    const step = () => JSON.parse(vm.step(1 / 60, "[]"))[0].components
      .find((c) => c.component === "Place").placement.position[1];
    const start = step();
    for (let i = 0; i < 30; i++) step();
    assert.ok(step() < start - 10);
    for (let i = 0; i < 120; i++) step();
    const landed = step();
    assert.ok(Math.abs(landed + 170) < 2, String(landed));
    assert.ok(Math.abs(step() - landed) < 0.1);
  } finally {
    vm.free();
  }
}
