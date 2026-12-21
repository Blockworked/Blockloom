// Run with Node 22+ after staging the Web player. No browser or GPU needed.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

const dir = process.argv[2] ?? "target/release/players/wasm32-unknown-unknown";
const base = resolve(dir, "blockloom_runtime");
const player = await import(pathToFileURL(base + ".js"));
await player.default({ module_or_path: await readFile(base + "_bg.wasm") });
const data = new Uint8Array([1, 2, 3]);
player.server_init({ "assets/a.png": data }, {});
const manifest = {
  next: { "assets/b.png": 3, "assets/c.png": 3 },
  conflict: { "assets/a.png": 3 },
  escape: { "assets/../a.png": 3 },
};
player.configure_scene_assets(JSON.stringify(manifest), () => {});
const mount = player.mount_scene_assets;
assert.throws(() => mount("none", {}));
assert.throws(() => mount("next", { "assets/b.png": data }));
assert.throws(() => mount("next", { "assets/b.png": data, "assets/c.png": data.slice(1) }));
assert.throws(() => mount("next", { "assets/b.png": data, "assets/d.png": data }));
assert.throws(() => mount("conflict", { "assets/a.png": data }));
assert.throws(() => mount("escape", { "assets/../a.png": data }));
const both = { "assets/b.png": data, "assets/c.png": data };
mount("next", both);
assert.throws(() => mount("next", both));
console.log("Scene mount checks passed");
