//! The default web build is one `.html` carrying the wasm player, its JS
//! glue, the pack, every game file and each script's wasm module.
//!
//! Everything goes into one gzip'd archive, base64'd into the page, which the
//! page unpacks with the browser's own `DecompressionStream` and hands to the
//! player from memory (see `blockloom-runtime/src/web.rs`). Gzip first keeps
//! the file near the size the parts would be served compressed anyway;
//! base64 then adds a third, which is the price of opening from anywhere,
//! `file://` included, with no server. Hosted builds split the archive by scene.

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod stream;

use base64::Engine;
use flate2::Compression;
use flate2::write::GzEncoder;
use std::io::Write;

/// The staged web player's two files, as `just web-player` names them.
pub const PLAYER_WASM: &str = "blockloom_runtime_bg.wasm";
pub const PLAYER_GLUE: &str = "blockloom_runtime.js";

/// Where each part sits in the archive. Game files go under [`GAME`] with
/// their path in the game folder.
const ENTRY_WASM: &str = "player.wasm";
const ENTRY_GLUE: &str = "player.js";
const ENTRY_WORKER_GLUE: &str = "player-worker.js";
const GAME: &str = "game/";

/// Packs `(path, bytes)` entries: a little-endian `u32` name length, the
/// name, a `u32` data length, the data - the shape the page's `unpack` reads.
pub fn archive(entries: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
    for (name, data) in entries {
        let name_len = u32::try_from(name.len()).map_err(|_| format!("{name}: path too long"))?;
        let data_len = u32::try_from(data.len())
            .map_err(|_| format!("{name} is over 4 GB, too big for a web build"))?;
        encoder
            .write_all(&name_len.to_le_bytes())
            .and_then(|_| encoder.write_all(name.as_bytes()))
            .and_then(|_| encoder.write_all(&data_len.to_le_bytes()))
            .and_then(|_| encoder.write_all(data))
            .map_err(|e| format!("couldn't compress {name}: {e}"))?;
    }
    encoder
        .finish()
        .map_err(|e| format!("couldn't compress the web build: {e}"))
}

/// Reads an [`archive`] back, gzip and all. The page does this in JS; this is
/// its twin for tests.
#[cfg(test)]
pub fn unarchive(gzipped: &[u8]) -> Vec<(String, Vec<u8>)> {
    use std::io::Read;
    let mut bytes = Vec::new();
    flate2::read::GzDecoder::new(gzipped)
        .read_to_end(&mut bytes)
        .unwrap();
    let mut entries = Vec::new();
    let mut at = 0;
    let next = |at: &mut usize, len: usize| {
        let part = bytes[*at..*at + len].to_vec();
        *at += len;
        part
    };
    while at < bytes.len() {
        let len = u32::from_le_bytes(next(&mut at, 4).try_into().unwrap()) as usize;
        let name = String::from_utf8(next(&mut at, len)).unwrap();
        let len = u32::from_le_bytes(next(&mut at, 4).try_into().unwrap()) as usize;
        entries.push((name, next(&mut at, len)));
    }
    entries
}

/// Everything one page is made of.
pub struct Page<'a> {
    pub title: &'a str,
    /// A PNG, shown as the tab's icon.
    pub icon: &'a [u8],
    pub player_wasm: Vec<u8>,
    pub player_glue: Vec<u8>,
    /// `(path in the game folder, bytes)`, `game.pack` among them.
    pub files: Vec<(String, Vec<u8>)>,
}

/// The page itself.
pub fn page(page: Page) -> Result<String, String> {
    let worker_glue = classic_glue(&String::from_utf8_lossy(&page.player_glue))?;
    let mut entries = vec![
        (ENTRY_GLUE.to_string(), page.player_glue),
        (ENTRY_WORKER_GLUE.to_string(), worker_glue.into_bytes()),
        (ENTRY_WASM.to_string(), page.player_wasm),
    ];
    entries.extend(
        page.files
            .into_iter()
            .map(|(path, bytes)| (format!("{GAME}{path}"), bytes)),
    );
    let data = base64::engine::general_purpose::STANDARD.encode(archive(&entries)?);
    Ok(render(page.title, page.icon, &data))
}

fn render(title: &str, icon: &[u8], data: &str) -> String {
    let icon = base64::engine::general_purpose::STANDARD.encode(icon);
    let loader = if data == "scenes.json" {
        include_str!("web_build/stream.js")
    } else {
        ""
    };
    TEMPLATE
        .replace("// HOSTED_LOADER", loader)
        .replace("// VR_SESSION", include_str!("web_build/xr.js"))
        .replace("{{ICON}}", &icon)
        .replace("{{DATA}}", data)
        .replace("{{TITLE}}", &escape(title))
}

/// The glue as a classic script for the server's worker, which a page
/// opened from disk can't import a module into. Its exports land on
/// `self.blockloomPlayer`.
fn classic_glue(glue: &str) -> Result<String, String> {
    let mut body = String::new();
    let mut names = Vec::new();
    for line in glue.lines() {
        let line = line.replace("import.meta.url", "self.location.href");
        if line.starts_with("import ") {
            return Err(format!(
                "the web player's glue imports another file ({line}): stage a player without JS snippets"
            ));
        }
        if let Some(list) = line.strip_prefix("export {") {
            let list = list.trim_end().trim_end_matches(';').trim_end_matches('}');
            for name in list.split(',').map(str::trim).filter(|n| !n.is_empty()) {
                names.push(match name.split_once(" as ") {
                    Some((inner, outer)) => format!("{}: {}", outer.trim(), inner.trim()),
                    None => name.to_string(),
                });
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("export ") {
            let declared = ["function ", "class ", "const ", "let "]
                .iter()
                .find_map(|kind| rest.strip_prefix(kind))
                .ok_or_else(|| {
                    format!("the web player's glue has an export this page can't read ({line}): restage it with `just web-player`")
                })?;
            let name: String = declared
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
                .collect();
            names.push(name);
            body.push_str(rest);
        } else {
            body.push_str(&line);
        }
        body.push('\n');
    }
    Ok(format!(
        "(() => {{\n{body}self.blockloomPlayer = {{ {} }};\n}})();\n",
        names.join(", ")
    ))
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The host page. `{{DATA}}` is the base64 archive; nothing in base64 can
/// close the script element it sits in.
const TEMPLATE: &str = r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, user-scalable=no">
<title>{{TITLE}}</title>
<link rel="icon" href="data:image/png;base64,{{ICON}}">
<style>
html, body { margin: 0; height: 100%; background: #1b212c; overflow: hidden; }
#stage { position: fixed; inset: 0; }
#stage canvas { display: block; width: 100%; height: 100%; outline: none; touch-action: none; }
#cover { position: fixed; inset: 0; display: flex; flex-direction: column; align-items: center;
  justify-content: center; gap: 16px; background: #1b212c; color: #e8ecf3;
  font: 16px system-ui, sans-serif; cursor: default; }
#cover h1 { margin: 0; font-size: 28px; font-weight: 600; }
#cover button { font: inherit; font-size: 18px; padding: 12px 28px; border: 0; border-radius: 8px;
  background: #4f7cff; color: white; cursor: pointer; }
#cover #vr { background: #2c3547; }
#cover button[hidden], #go-vr[hidden] { display: none; }
#go-vr { position: fixed; right: 16px; bottom: 16px; font: 16px system-ui, sans-serif; padding: 10px 20px;
  border: 0; border-radius: 8px; background: #4f7cff; color: white; cursor: pointer; }
#cover button:disabled { background: #3a4252; color: #9aa3b5; cursor: progress; }
#scene-loading:not([hidden]) { position: absolute; left: 16px; bottom: 16px; display: flex;
  align-items: center; justify-content: center; gap: 12px; padding: 12px 16px;
  background: #1b212c; color: #e8ecf3; border-radius: 8px; font: 16px system-ui, sans-serif; }
#scene-loading.blocking { inset: 0; border-radius: 0; }
#scene-loading button { font: inherit; padding: 6px 12px; cursor: pointer; }
#mouse-hint { position: fixed; top: 12px; left: 50%; transform: translateX(-50%); pointer-events: none;
  background: #1b212c; color: #e8ecf3; padding: 8px 12px; border-radius: 8px; font: 14px system-ui, sans-serif; }
#vr-note { position: fixed; right: 16px; bottom: 72px; max-width: 320px; background: #1b212c; color: #e8ecf3;
  padding: 8px 12px; border-radius: 8px; font: 14px system-ui, sans-serif; }
#problem { position: fixed; left: 16px; right: 16px; bottom: 16px; padding: 12px 16px;
  background: #3a1414; color: #ffd7d7; font: 14px sans-serif; white-space: pre-wrap;
  border: 1px solid #a33; border-radius: 8px; display: none; }
</style>
</head>
<body>
<div id="stage"><canvas id="blockloom-canvas" tabindex="0"></canvas></div>
<div id="cover"><h1>{{TITLE}}</h1><button id="play" disabled>Loading…</button>
<button id="vr" hidden>Play in VR</button></div>
<button id="go-vr" hidden>Play in VR</button>
<div id="vr-note" role="status" hidden></div>
<div id="mouse-hint" role="status" hidden>Click the game to capture the mouse</div>
<div id="problem"></div>
<script type="application/octet-stream" id="blockloom-data">{{DATA}}</script>
<script type="module">
const problem = (message) => {
  // The player shows a panic itself; the trap after it only says "unreachable".
  if (document.querySelector("[data-blockloom-error]")) return;
  const box = document.getElementById("problem");
  box.textContent = "Blockloom: " + message;
  box.style.display = "block";
};
window.addEventListener("error", (event) => problem(event.message));
window.addEventListener("unhandledrejection", (event) => problem(String(event.reason)));

// The runtime also calls this on scene changes, outside a user gesture.
function mouseCapture(canvas) {
  const request = canvas.requestPointerLock?.bind(canvas);
  const hint = document.getElementById("mouse-hint");
  let timer;
  let wanted = false;
  let raw = true;
  function released() {
    clearTimeout(timer);
    hint.hidden = !wanted || !!document.pointerLockElement || !matchMedia("(any-pointer: fine)").matches;
    if (!hint.hidden) timer = setTimeout(() => { hint.hidden = true; }, 4000);
  }
  // Raw input skips the pointer warping that can make movement jump.
  async function lock() {
    if (!raw) return request();
    try {
      await request({ unadjustedMovement: true });
    } catch (error) {
      if (error?.name !== "NotSupportedError") throw error;
      raw = false;
      await request();
    }
  }
  document.addEventListener("pointerlockchange", released);
  document.addEventListener("pointerlockerror", released);
  canvas.addEventListener("blockloom-unlock", () => {
    wanted = false;
    released();
  });
  // A free cursor must not turn the view. The runtime reads movement on the window.
  canvas.addEventListener("pointermove", (event) => {
    if (!wanted || !event.isTrusted || event.pointerType !== "mouse" || document.pointerLockElement) return;
    event.stopPropagation();
    if (hint.hidden) released();
  });
  // Browsers keep Ctrl+W for themselves, and games use both keys.
  window.addEventListener("beforeunload", (event) => {
    if (document.pointerLockElement) event.preventDefault();
  });
  canvas.requestPointerLock = async () => {
    if (!request || !matchMedia("(any-pointer: fine)").matches) return;
    wanted = true;
    try {
      await lock();
    } catch {
      // Escape can block immediate recapture. The runtime retries on the next click.
      released();
    }
  };
}

// Browsers open a phone's keyboard only for a real field focused inside the tap.
function touchTyping(canvas, player) {
  if (!player.text_input_at) return;
  const field = document.createElement("input");
  field.setAttribute("aria-label", "Text");
  field.autocomplete = field.autocapitalize = "off";
  field.enterKeyHint = "done";
  field.tabIndex = -1;
  // Under 16px, Safari zooms the page in on focus.
  field.style.cssText = "position:fixed;width:1px;height:1px;padding:0;border:0;opacity:0;" +
    "font-size:16px;pointer-events:none";
  document.body.append(field);
  // The game stays in focus while its own field types.
  function between(event) {
    if (event.target === canvas && event.relatedTarget === field) event.stopImmediatePropagation();
  }
  window.addEventListener("blur", between, true);
  window.addEventListener("focus", between, true);
  canvas.addEventListener("pointerup", (event) => {
    if (event.pointerType !== "touch") return;
    const text = player.text_input_at(event.offsetX, event.offsetY);
    if (text === undefined) return;
    // The browser scrolls this spot clear of the keyboard.
    field.style.left = event.clientX + "px";
    field.style.top = event.clientY + "px";
    field.value = text;
    field.focus();
  });
  field.addEventListener("input", () => {
    const kept = player.type_text(field.value);
    if (kept !== field.value) field.value = kept;
  });
  field.addEventListener("keydown", (event) => {
    if (event.key !== "Enter" || event.isComposing) return;
    event.preventDefault();
    const key = { key: "Enter", code: "Enter", bubbles: true };
    canvas.dispatchEvent(new KeyboardEvent("keydown", key));
    // Long enough for a slow frame to see it held.
    setTimeout(() => canvas.dispatchEvent(new KeyboardEvent("keyup", key)), 120);
    canvas.focus({ preventScroll: true });
  });
}

// The integrated server's worker: the same player module, stepping the
// simulation on a timer and posting each tick (see `web_server.rs`).
const WORKER = `
(() => {
let player = null;
let server = null;
const waiting = [];
const fail = (error) => {
  if (server) clearInterval(server);
  server = null;
  postMessage({ kind: "error", message: "the game's server stopped: " + (error && error.message ? error.message : String(error)) });
};
function run(rate) {
  const step = 1000 / rate;
  let next = performance.now();
  server = setInterval(() => {
    try {
      const now = performance.now();
      // Far behind (a hidden tab, a stall): drop the debt rather than race.
      if (now - next > step * 10) next = now - step;
      const ticks = [];
      while (next <= now) {
        const done = player.server_step();
        if (done === undefined) {
          clearInterval(server);
          postMessage({ kind: "ticks", ticks });
          postMessage({ kind: "stopped" });
          return;
        }
        ticks.push(...done);
        next += step;
      }
      if (ticks.length) postMessage({ kind: "ticks", ticks });
    } catch (error) { fail(error); }
  }, Math.max(1, step / 2));
}
function handle(message) {
  if (message.kind === "start") {
    run(player.server_start(message.mode, message.rate, message.saves));
  } else if (message.kind === "scene-files") {
    player.mount_scene_assets(message.id, message.files);
    postMessage({ kind: "scene-mounted", id: message.id });
  } else if (message.kind === "input") {
    player.server_input(message.json);
  } else if (message.kind === "editor") {
    player.server_editor(message.json);
  } else if (message.kind === "kept") {
    player.server_kept(message.why);
  }
}
onmessage = async (event) => {
  const message = event.data;
  try {
    if (message.kind === "init") {
      const glue = self.blockloomPlayer;
      await glue.default({ module_or_path: message.module });
      if (glue.register_engine_modules) glue.register_engine_modules();
      glue.server_init(message.files, message.scripts);
      if (message.dependencies) {
        glue.configure_scene_assets(message.dependencies, id => postMessage({ kind: "scene-needed", id }));
      }
      player = glue;
      for (const queued of waiting.splice(0)) handle(queued);
    } else if (!player) {
      waiting.push(message);
    } else {
      handle(message);
    }
  } catch (error) { fail(error); }
};
})();
`;

// A worker links the project's generators without starting a game or a renderer.
function computeWorker() {
  const player = self.blockloomPlayer;
  onmessage = async ({ data }) => {
    try {
      if (data.module) {
        await player.default({ module_or_path: data.module });
        player.register_engine_modules?.();
        player.compute_start();
        postMessage(null);
        return;
      }
      const result = player.compute_run(data.name, data.config, data.input);
      postMessage(result, [result.buffer]);
    } catch (error) {
      postMessage({ error: String(error) });
    }
  };
}

function computePool(module, glue) {
  // Leave a core for the renderer and one for the simulation.
  const cores = navigator.hardwareConcurrency || 2;
  const memory = navigator.deviceMemory;
  const max = memory && memory <= 4 ? 2 : 4;
  let limit = Math.min(max, Math.max(0, cores - 2));
  const slots = [];
  const configs = new Map();
  const jobs = new Map();
  let next = 0;
  function stop(reason) {
    if (limit && reason) console.warn("Blockloom: using local compute", reason);
    limit = 0;
    for (const slot of slots) {
      clearTimeout(slot.timer);
      slot.worker.terminate();
    }
    slots.length = 0;
    jobs.clear();
    configs.clear();
  }
  function send(slot, data, transfer = []) {
    clearTimeout(slot.timer);
    slot.timer = setTimeout(() => stop("worker timed out"), 30000);
    slot.worker.postMessage(data, transfer);
  }
  function launch() {
    const url = URL.createObjectURL(new Blob([glue, "\n(", computeWorker.toString(), ")();"],
      { type: "text/javascript" }));
    try {
      const slot = { worker: new Worker(url, { name: "Blockloom compute" }), ready: false };
      slots.push(slot);
      slot.worker.onerror = slot.worker.onmessageerror = stop;
      slot.worker.onmessage = ({ data }) => {
        clearTimeout(slot.timer);
        if (data?.error) return stop(data.error);
        if (slot.ready) {
          if (jobs.has(slot.id)) jobs.set(slot.id, data);
          slot.id = 0;
        } else {
          slot.ready = true;
          if (!jobs.has(slot.id)) slot.id = 0;
          else {
            try { slot.start(); } catch (error) { stop(error); }
          }
        }
        slot.start = null;
      };
      send(slot, { module });
    } finally {
      URL.revokeObjectURL(url);
    }
  }
  return {
    capacity() { return limit; },
    configure(name, config) {
      if (limit) configs.set(name, config);
    },
    submit(name, input) {
      const config = configs.get(name);
      if (!limit || !config) return 0;
      try {
        if (slots.length < limit && slots.every(s => s.id)) launch();
        const slot = slots.find(s => !s.id);
        if (!slot) return 0;
        do { next = (next + 1) >>> 0; } while (!next || jobs.has(next));
        const id = next;
        slot.id = id;
        jobs.set(id, undefined);
        const start = () => {
          const changed = slot.config !== config;
          slot.config = config;
          send(slot, { name, config: changed ? config : undefined, input }, [input.buffer]);
        };
        if (slot.ready) start();
        else slot.start = start;
        return id;
      } catch (error) {
        stop(error);
        return 0;
      }
    },
    poll(id) {
      if (!jobs.has(id)) return null;
      const data = jobs.get(id);
      if (data !== undefined) jobs.delete(id);
      return data;
    },
    cancel(id) { jobs.delete(id); },
  };
}

// HOSTED_LOADER

// VR_SESSION

// The archive: gzip'd entries of a u32 name length, the name, a u32 data
// length and the data (see `web_build.rs`).
async function unpack() {
  const text = document.getElementById("blockloom-data").textContent.trim();
  const gzipped = await (await fetch("data:application/octet-stream;base64," + text)).blob();
  return decodeArchive(gzipped.stream());
}
async function decodeArchive(gzipped, limit = Infinity) {
  let stream = gzipped.pipeThrough(new DecompressionStream("gzip"));
  if (Number.isFinite(limit)) {
    stream = stream.pipeThrough(new TransformStream({
      transform(chunk, controller) {
        limit -= chunk.byteLength;
        if (limit < 0) throw Error("Game pack is too large: reduce its assets");
        controller.enqueue(chunk);
      }
    }));
  }
  const bytes = new Uint8Array(await new Response(stream).arrayBuffer());
  const view = new DataView(bytes.buffer);
  const names = new TextDecoder();
  const files = Object.create(null);
  let at = 0;
  while (at < bytes.length) {
    const nameLength = view.getUint32(at, true); at += 4;
    const name = names.decode(bytes.subarray(at, at + nameLength)); at += nameLength;
    const length = view.getUint32(at, true); at += 4;
    if (at + length > bytes.length || Object.hasOwn(files, name)) {
      throw Error("Invalid game archive: rebuild the game");
    }
    files[name] = bytes.subarray(at, at + length); at += length;
  }
  return files;
}

async function preparePlayer(files) {
  const glue = URL.createObjectURL(new Blob([files["player.js"]], { type: "text/javascript" }));
  try {
    const [player, module] = await Promise.all([import(glue), WebAssembly.compile(files["player.wasm"])]);
    await player.default({ module_or_path: module });
    return { player, module, workerGlue: files["player-worker.js"].slice() };
  } finally {
    URL.revokeObjectURL(glue);
  }
}

try {
  // The player renders through WebGPU; say so plainly rather than failing
  // somewhere inside it.
  const adapter = navigator.gpu && await navigator.gpu.requestAdapter();
  if (!adapter) {
    throw new Error("This game needs WebGPU, which this browser doesn't offer. " +
      "Try a current Chrome, Edge, Firefox or Safari.");
  }
  const hosted = typeof hostedGame === "function" ? await hostedGame() : null;
  const files = hosted ? hosted.files : await unpack();
  const { player, module, workerGlue } = hosted ? hosted.engine : await preparePlayer(files);
  if (player.connect_compute) player.connect_compute(computePool(module, workerGlue));
  const pack = new TextDecoder().decode(files["game/game.pack"]);
  // Game files by their path in the game folder; script libraries compiled
  // here, since a large module can't be compiled synchronously.
  const game = {};
  const scripts = {};
  const compiling = [];
  for (const [name, data] of Object.entries(files)) {
    if (!name.startsWith("game/")) continue;
    const path = name.slice(5);
    if (path === "__proto__") throw Error("Invalid game path: rebuild the project");
    if (path.startsWith(".blockloom/build/") && path.endsWith(".wasm")) {
      compiling.push(WebAssembly.compile(data).then(module => { scripts[path] = module; }));
    } else if (path !== "game.pack") {
      game[path] = data;
    }
  }
  await Promise.all(compiling);
  // The game runs on an integrated server in a worker; this page draws it.
  // A browser that can't start one plays it on the page instead.
  let server = null;
  try {
    // A classic worker: one from a page opened from disk can't import modules.
    const source = URL.createObjectURL(new Blob([workerGlue, WORKER], { type: "text/javascript" }));
    server = new Worker(source);
    server.postMessage({ kind: "init", module, files: game, scripts, dependencies: hosted?.dependencies });
  } catch (error) {
    console.warn("Blockloom: no worker for the game's server, playing on the page", error);
    server = null;
  }
  const play = document.getElementById("play");
  play.textContent = "▶ Click to play";
  play.disabled = false;
  // Starting on a click is what lets the game make sound.
  let started = false;
  const start = () => {
    if (started) return;
    started = true;
    vr.hidden = true;
    play.disabled = true;
    play.textContent = "Preparing scene…";
    const canvas = document.getElementById("blockloom-canvas");
    mouseCapture(canvas);
    canvas.focus();
    // A project runtime adds its engine plugins first.
    if (player.register_engine_modules) player.register_engine_modules();
    hosted?.start(player, server);
    player.start_game(pack, "#blockloom-canvas", game, scripts, server);
    touchTyping(canvas, player);
    window.blockloomStarted = new Promise((resolve) => {
      // Older players have no warm-up signal.
      function reveal() {
        if (player.game_ready && !player.game_ready()) return requestAnimationFrame(reveal);
        document.getElementById("cover").remove();
        canVr.then(can => { go.hidden = !can || headset.playing; });
        resolve();
      }
      requestAnimationFrame(reveal);
    });
  };
  play.addEventListener("click", start);
  // Only a 3D game plays in VR, on a player and in a browser that can. A host
  // that makes its own page may leave the headset's side out.
  const headset = globalThis.blockloomXr;
  const vr = document.getElementById("vr");
  const go = document.getElementById("go-vr");
  const note = document.getElementById("vr-note");
  const enter = async () => {
    try {
      await headset.enter();
    } catch (error) {
      // The game itself is fine, so this isn't a problem that ends it.
      note.textContent = "VR didn't start: check the headset is connected, then try again. (" + error.message + ")";
      note.hidden = false;
      return false;
    }
    note.hidden = go.hidden = true;
    return true;
  };
  vr.addEventListener("click", async () => {
    vr.disabled = true;
    if (await enter()) start();
    vr.disabled = false;
  });
  // A running game can go into VR and come back whenever its player likes.
  go.addEventListener("click", async () => {
    go.disabled = true;
    await enter();
    go.disabled = false;
  });
  const { project } = JSON.parse(pack);
  const canVr = Promise.resolve(project.world.mode === "ThreeD" && player.has_vr?.() && headset?.supported(project));
  if (headset) headset.onleave = () => { go.hidden = false; };
  canVr.then(can => { vr.hidden = !can || started; });
  window.blockloom = player;
  window.blockloomServer = server;
  window.blockloomReady = true;
} catch (error) {
  document.getElementById("play").textContent = "Can't start";
  problem(error && error.message ? error.message : String(error));
  console.error(error);
}
</script>
</body>
</html>
"##;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_archive_reads_back_entry_for_entry() {
        let entries = vec![
            ("player.js".to_string(), b"export default 1".to_vec()),
            ("game/assets/a b.png".to_string(), vec![0, 1, 2, 255]),
            ("game/empty".to_string(), Vec::new()),
        ];
        assert_eq!(unarchive(&archive(&entries).unwrap()), entries);
    }

    #[test]
    fn a_page_carries_everything_and_escapes_its_title() {
        let html = page(Page {
            title: "Pond <Game>",
            icon: b"png",
            player_wasm: b"\0asm".to_vec(),
            player_glue: b"glue".to_vec(),
            files: vec![("game.pack".to_string(), b"{}".to_vec())],
        })
        .unwrap();
        assert!(html.contains("<title>Pond &lt;Game&gt;</title>"));
        assert!(html.contains("globalThis.blockloomXr = blockloomXr"));
        assert!(!html.contains("// VR_SESSION") && !html.contains("// HOSTED_LOADER"));
        let start = html.find("id=\"blockloom-data\">").unwrap() + "id=\"blockloom-data\">".len();
        let end = start + html[start..].find("</script>").unwrap();
        let gzipped = base64::engine::general_purpose::STANDARD
            .decode(&html[start..end])
            .unwrap();
        let names: Vec<String> = unarchive(&gzipped).into_iter().map(|(n, _)| n).collect();
        assert_eq!(
            names,
            [
                "player.js",
                "player-worker.js",
                "player.wasm",
                "game/game.pack"
            ]
        );
    }

    #[test]
    fn the_workers_glue_is_a_classic_script_with_the_same_exports() {
        let glue = "let wasm;\nexport function server_step() {\n    return wasm.step();\n}\n\
                    export class StreamConfig {}\nexport const Mode = 1;\n\
                    function __wbg_init(m) { return new URL('a.wasm', import.meta.url); }\n\
                    export { initSync, __wbg_init as default };\n";
        let classic = classic_glue(glue).unwrap();
        assert!(
            !classic.contains("export") && !classic.contains("import.meta"),
            "{classic}"
        );
        assert!(classic.contains("function server_step()"));
        assert!(classic.contains(
            "self.blockloomPlayer = { server_step, StreamConfig, Mode, initSync, default: __wbg_init };"
        ));
        assert!(classic_glue("import { a } from './snippets/x.js';\n").is_err());
    }
}
