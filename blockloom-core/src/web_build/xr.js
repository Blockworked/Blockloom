// VR in the browser: the WebXR session, the headset's frames, and getting the
// eyes from WebGPU onto it. The player (blockloom-runtime/src/xr/web.rs) reads
// `frame` and draws each eye on its canvas in `eyes`. Browsers don't let WebGPU
// draw to a headset without a flag yet, so each frame those are copied over
// with WebGL.
const blockloomXr = (() => {
  // How `frame` is laid out. web.rs reads the same numbers.
  const EYE = 11, HAND = 23, START = 6, LENGTH = START + 2 * EYE + 2 * HAND;
  const frame = new Float32Array(LENGTH);
  const eyes = [0, 1].map(() => document.createElement("canvas"));
  const windowFrame = window.requestAnimationFrame.bind(window);
  let session = null, space = null, floor = null, gl = null, layer = null, draw = null;
  const windowCancel = window.cancelAnimationFrame.bind(window);
  let waiting = new Map(), nextId = 0, asked = false;
  // A simulated headset paces itself on the window's frames, and is what asks
  // for them first as a session starts. Those stay the window's.
  const games = new WeakSet(), simulators = new WeakSet();
  let starting = false;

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

  const read = (xrFrame) => {
    frame.fill(0);
    frame[0] = 1;
    const pose = xrFrame.getViewerPose(space);
    if (!pose) return;
    const views = pose.views;
    const size = views.map((view) => layer.getViewport(view));
    const ground = floor && xrFrame.getPose(floor, space);
    frame.set([2, Math.max(...size.map((s) => s.width)), Math.max(...size.map((s) => s.height)),
      Number(!!ground), ground?.transform.position.y ?? 0, session.frameRate ?? 0]);
    for (const eye of [0, 1]) {
      const view = views.find((v) => v.eye === (eye ? "right" : "left")) ?? views[0];
      const at = START + eye * EYE;
      place(at, view.transform);
      // The edges of the view, as slopes from straight ahead.
      const m = view.projectionMatrix;
      frame.set([(m[8] - 1) / m[0], (m[8] + 1) / m[0], (m[9] - 1) / m[5], (m[9] + 1) / m[5]], at + 7);
    }
    for (const source of session.inputSources) {
      if (source.handedness === "none" || !source.gripSpace) continue;
      const at = START + 2 * EYE + (source.handedness === "right" ? HAND : 0);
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
      precision mediump float; uniform sampler2D picture; in vec2 uv; out vec4 color;
      void main() { color = vec4(texture(picture, uv).rgb, 1.0); }`));
    gl.linkProgram(made);
    if (!gl.getProgramParameter(made, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(made));
    const texture = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, texture);
    for (const [key, value] of [[gl.TEXTURE_MIN_FILTER, gl.LINEAR], [gl.TEXTURE_MAG_FILTER, gl.LINEAR],
      [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE]]) {
      gl.texParameteri(gl.TEXTURE_2D, key, value);
    }
    return { made, texture };
  };

  // The player's two pictures onto the headset, while the browser still has
  // this frame's.
  const show = (views) => {
    if (!page.drawn) return;
    page.drawn = false;
    gl.bindFramebuffer(gl.FRAMEBUFFER, layer.framebuffer);
    gl.useProgram(draw.made);
    gl.bindTexture(gl.TEXTURE_2D, draw.texture);
    for (const view of views) {
      const { x, y, width, height } = layer.getViewport(view);
      gl.viewport(x, y, width, height);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, eyes[view.eye === "right" ? 1 : 0]);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    }
  };

  const step = (time, xrFrame) => {
    if (!session) return;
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
    /** Called when the headset stops showing the game. */
    onleave: null,
    get playing() { return !!session; },
    /** Whether this browser has a headset to play on. */
    supported: async () => !!(await navigator.xr?.isSessionSupported("immersive-vr").catch(() => false)),
    /** Puts the game on the headset. Browsers want this from a click. */
    async enter() {
      starting = true;
      const started = await navigator.xr.requestSession("immersive-vr", { optionalFeatures: ["local-floor"] })
        .finally(() => { starting = false; });
      try {
        if (!gl) {
          gl = document.createElement("canvas").getContext("webgl2", { xrCompatible: true, alpha: false, antialias: false });
          if (!gl) throw new Error("this browser has no WebGL to show the headset with");
          draw = program();
        }
        await gl.makeXRCompatible();
        layer = new XRWebGLLayer(started, gl, { antialias: false, depth: false, alpha: false });
        await started.updateRenderState({ baseLayer: layer });
        // Starts at the player's eyes, wherever they sit or stand.
        space = await started.requestReferenceSpace("local");
        floor = await started.requestReferenceSpace("local-floor").catch(() => null);
      } catch (error) {
        started.end().catch(() => {});
        throw error;
      }
      started.addEventListener("end", () => {
        session = null;
        frame.fill(0);
        askWindow();
        page.onleave?.();
      });
      session = started;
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
