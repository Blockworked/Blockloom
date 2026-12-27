// VR in the browser: the WebXR session, the headset's frames, and getting the
// eyes from WebGPU onto it. The player (blockloom-runtime/src/xr/web.rs) reads
// `frame` and draws each eye on its canvas in `eyes`. Browsers don't let WebGPU
// draw to a headset without a flag yet, so each frame those are copied over
// with WebGL.
const blockloomXr = (() => {
  // How `frame` is laid out. web.rs reads the same numbers.
  const EYE = 11, HAND = 23, START = 7, BARE = 101, HANDS = START + 2 * EYE,
    BARES = HANDS + 2 * HAND, LENGTH = BARES + 2 * BARE;
  const frame = new Float32Array(LENGTH);
  const eyes = [0, 1].map(() => document.createElement("canvas"));
  const windowFrame = window.requestAnimationFrame.bind(window);
  let session = null, space = null, floor = null, gl = null, layer = null, draw = null;
  const windowCancel = window.cancelAnimationFrame.bind(window);
  let waiting = new Map(), nextId = 0, asked = false;
  // A simulated headset paces itself on the window's frames, and is what asks
  // for them first as a session starts. Those stay the window's.
  const games = new WeakSet(), simulators = new WeakSet();
  let starting = false, canShowRoom = false;
  let rates = [], originalRate = 0, requestedRate = 0;
  let pending = null;

  // A new choice can arrive while the browser is still applying the last one.
  const changeRate = async () => {
    if (pending || !session?.updateTargetFrameRate) return;
    const active = session;
    pending = active;
    let sent;
    try {
      do {
        sent = requestedRate;
        // frameRate can still reflect the previous request until the next frame.
        if (!sent) break;
        try {
          await active.updateTargetFrameRate(sent);
        } catch {
          // A runtime can withdraw a rate or end the session mid-request.
        }
      } while (session === active && sent !== requestedRate);
    } finally {
      if (pending === active) pending = null;
    }
  };

  // The headset's own pace drives the game while it is on: the window's
  // frames stop when a headset takes over the screen.
  const run = (time) => {
    const now = waiting;
    waiting = new Map();
    for (const callback of now.values()) callback(time);
  };
  const askWindow = () => {
    if (asked || session) return;
    asked = true;
    windowFrame((time) => {
      asked = false;
      if (!session) run(time);
    });
  };
  // Before the game asks for its first: one the window has already promised
  // wouldn't come until the headset is off.
  if (navigator.xr) {
    window.requestAnimationFrame = (callback) => {
      if (starting && !games.has(callback)) simulators.add(callback);
      if (simulators.has(callback)) return windowFrame(callback);
      games.add(callback);
      waiting.set(--nextId, callback);
      askWindow();
      return nextId;
    };
    // The window's own are never negative.
    window.cancelAnimationFrame = (id) => id < 0 ? waiting.delete(id) : windowCancel(id);
  }

  const place = (at, transform) => {
    const { position: p, orientation: q } = transform;
    frame.set([p.x, p.y, p.z, q.x, q.y, q.z, q.w], at);
  };

  // A controller's sticks and buttons, wherever its maker put them.
  const feel = (at, pad) => {
    if (!pad) return;
    const value = (i) => pad.buttons[i]?.value ?? 0;
    const down = (i) => Number(pad.buttons[i]?.pressed ?? false);
    const stick = pad.axes.length >= 4 ? 2 : 0;
    frame.set([1, pad.axes[stick] ?? 0, -(pad.axes[stick + 1] ?? 0), down(3) || down(2),
      value(0), value(1), down(4), down(5)], at);
  };

  // A hand with no controller in it: every joint from the wrist to the little
  // finger's tip, in the order WebXR lists them, or nothing unless all are seen.
  const readBare = (at, hand, xrFrame) => {
    let to = at + 1;
    for (const joint of hand.values()) {
      const pose = xrFrame.getJointPose(joint, space);
      if (!pose) return;
      const { x, y, z } = pose.transform.position;
      frame.set([x, y, z, pose.radius || 0.008], to);
      to += 4;
    }
    frame[at] = 1;
  };

  const read = (xrFrame) => {
    frame.fill(0);
    frame[0] = 1;
    const pose = xrFrame.getViewerPose(space);
    if (!pose) return;
    const views = pose.views;
    const size = views.map((view) => layer.getViewport(view));
    const ground = floor && xrFrame.getPose(floor, space);
    frame.set([2, Math.max(...size.map((s) => s.width)), Math.max(...size.map((s) => s.height)),
      Number(!!ground), ground?.transform.position.y ?? 0, session.frameRate ?? 0,
      Number(seesRoom())]);
    for (const eye of [0, 1]) {
      const view = views.find((v) => v.eye === (eye ? "right" : "left")) ?? views[0];
      const at = START + eye * EYE;
      place(at, view.transform);
      // The edges of the view, as slopes from straight ahead.
      const m = view.projectionMatrix;
      frame.set([(m[8] - 1) / m[0], (m[8] + 1) / m[0], (m[9] - 1) / m[5], (m[9] + 1) / m[5]], at + 7);
    }
    for (const source of session.inputSources) {
      if (source.handedness === "none") continue;
      const right = Number(source.handedness === "right");
      const at = HANDS + right * HAND;
      if (source.hand) {
        const points = xrFrame.getPose(source.targetRaySpace, space);
        if (!points) continue;
        place(at + 8, points.transform);
        readBare(BARES + right * BARE, source.hand, xrFrame);
        continue;
      }
      if (!source.gripSpace) continue;
      const grip = xrFrame.getPose(source.gripSpace, space);
      const aim = xrFrame.getPose(source.targetRaySpace, space);
      feel(at + 15, source.gamepad);
      if (!grip || !aim) continue;
      frame[at] = 1;
      place(at + 1, grip.transform);
      place(at + 8, aim.transform);
    }
    return views;
  };

  const program = () => {
    const shader = (type, source) => {
      const made = gl.createShader(type);
      gl.shaderSource(made, source);
      gl.compileShader(made);
      return made;
    };
    const made = gl.createProgram();
    // One triangle over the viewport.
    gl.attachShader(made, shader(gl.VERTEX_SHADER, `#version 300 es
      out vec2 uv;
      void main() {
        vec2 at = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2);
        uv = vec2(at.x, 1.0 - at.y);
        gl_Position = vec4(at * 2.0 - 1.0, 0.0, 1.0);
      }`));
    gl.attachShader(made, shader(gl.FRAGMENT_SHADER, `#version 300 es
      precision mediump float; uniform sampler2D picture; uniform bool room; in vec2 uv; out vec4 color;
      void main() { color = texture(picture, uv); if (!room) color.a = 1.0; }`));
    gl.linkProgram(made);
    if (!gl.getProgramParameter(made, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(made));
    const texture = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, texture);
    for (const [key, value] of [[gl.TEXTURE_MIN_FILTER, gl.LINEAR], [gl.TEXTURE_MAG_FILTER, gl.LINEAR],
      [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE]]) {
      gl.texParameteri(gl.TEXTURE_2D, key, value);
    }
    return { made, texture, room: gl.getUniformLocation(made, "room") };
  };

  // The player's two pictures onto the headset, while the browser still has
  // this frame's.
  const show = (views) => {
    if (!page.drawn) return;
    page.drawn = false;
    gl.bindFramebuffer(gl.FRAMEBUFFER, layer.framebuffer);
    gl.useProgram(draw.made);
    gl.uniform1i(draw.room, Number(page.roomShown));
    // The player's pictures come ready multiplied, and stay so.
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, true);
    gl.bindTexture(gl.TEXTURE_2D, draw.texture);
    for (const view of views) {
      const { x, y, width, height } = layer.getViewport(view);
      gl.viewport(x, y, width, height);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, eyes[view.eye === "right" ? 1 : 0]);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    }
  };

  // Only a session asked for with the room in it can show it.
  const seesRoom = () => (session?.environmentBlendMode ?? "opaque") === "alpha-blend";
  const can = async (mode) => !!(await navigator.xr?.isSessionSupported(mode).catch(() => false));

  // The cover can enter VR before the runtime has read its first frame.
  // Match vr_player::player_of for the local seat.
  const startsInRoom = (project) => {
    let first;
    for (const actor of project?.actors ?? []) {
      const parts = actor.components ?? [];
      const player = parts.find(part => part.component === "VrPlayer")?.vr_player;
      if (!player || player.enabled === false) continue;
      const motor = parts.find(part => part.component === "CharacterMotor")?.motor;
      if ((motor ? motor.player ?? 0 : player.player ?? 0) !== 0) continue;
      if (!first || actor.id < first.id) first = { id: actor.id, room: player.real_room };
    }
    return !!first?.room;
  };

  const step = (time, xrFrame) => {
    if (!session || session !== xrFrame.session) return;
    session.requestAnimationFrame(step);
    const views = read(xrFrame);
    run(time);
    if (views) show(views);
  };

  const page = {
    frame,
    eyes,
    /** Set by the player once it has drawn this frame's eyes. */
    drawn: false,
    /** Set by the player: whether the game wants the room the player is in
     *  behind it, which is settled when the headset goes on, and whether it
     *  shows it now. */
    wantsRoom: false,
    roomShown: false,
    /** Called when the headset stops showing the game. */
    onleave: null,
    get playing() { return !!session; },
    get maxHz() { return rates.at(-1) ?? 0; },
    set targetHz(hz) {
      if (!session || !rates.length) return;
      const next = rates.filter(rate => rate <= hz + 0.1).at(-1) ?? originalRate;
      if (next === requestedRate) return;
      requestedRate = next;
      changeRate();
    },
    /** Whether this browser has a headset to play on. */
    async supported(project) {
      page.wantsRoom = startsInRoom(project);
      // Finish capability checks before the click that grants user activation.
      const [vr, ar] = await Promise.all([can("immersive-vr"), can("immersive-ar")]);
      canShowRoom = ar;
      return vr || (ar && page.wantsRoom);
    },
    /** Puts the game on the headset. Browsers want this from a click. */
    async enter() {
      starting = true;
      const mode = page.wantsRoom && canShowRoom ? "immersive-ar" : "immersive-vr";
      const started = await navigator.xr.requestSession(mode, { optionalFeatures: ["local-floor", "hand-tracking"] })
        .finally(() => { starting = false; });
      try {
        if (!gl) {
          gl = document.createElement("canvas").getContext("webgl2", { xrCompatible: true, alpha: false, antialias: false });
          if (!gl) throw new Error("this browser has no WebGL to show the headset with");
          draw = program();
        }
        await gl.makeXRCompatible();
        layer = new XRWebGLLayer(started, gl, { antialias: false, depth: false, alpha: mode === "immersive-ar" });
        await started.updateRenderState({ baseLayer: layer });
        // Starts at the player's eyes, wherever they sit or stand.
        space = await started.requestReferenceSpace("local");
        floor = await started.requestReferenceSpace("local-floor").catch(() => null);
      } catch (error) {
        started.end().catch(() => {});
        throw error;
      }
      started.addEventListener("end", () => {
        if (session !== started) return;
        session = null;
        rates = [];
        pending = null;
        frame.fill(0);
        page.drawn = page.roomShown = false;
        askWindow();
        page.onleave?.();
      });
      session = started;
      rates = Array.from(started.supportedFrameRates ?? [])
        .filter(hz => Number.isFinite(hz) && hz > 0).sort((a, b) => a - b);
      originalRate = requestedRate = rates.find(rate => Math.abs(rate - started.frameRate) < 0.1) ?? 0;
      session.requestAnimationFrame(step);
    },
    /** Rumbles one controller; no strength stops it. */
    buzz(right, strength, seconds) {
      for (const source of session?.inputSources ?? []) {
        if (source.handedness !== (right ? "right" : "left")) continue;
        source.gamepad?.hapticActuators?.[0]?.pulse?.(strength, seconds * 1000);
      }
    },
  };
  return page;
})();
globalThis.blockloomXr = blockloomXr;
