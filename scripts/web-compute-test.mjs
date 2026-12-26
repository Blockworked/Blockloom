// Exercise the same classic worker pool that Loom extracts from the Web template.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import vm from "node:vm";

const source = await readFile(
  new URL("../blockloom-core/src/web_build.rs", import.meta.url),
  "utf8",
);
const workers = [];
class Worker {
  constructor() {
    workers.push(this);
    this.messages = [];
  }
  postMessage(message, transfer) {
    this.messages.push(structuredClone(message, { transfer }));
  }
  reply(data) {
    this.onmessage({ data });
  }
  terminate() {
    this.stopped = true;
  }
}
function make(cores, worker = Worker, deviceMemory = 8) {
  return vm.runInNewContext(
    source.slice(
      source.indexOf("function computeWorker("),
      source.indexOf("// HOSTED_LOADER\n"),
    ) + "\ncomputePool({}, '');",
    {
      Worker: worker,
      URL,
      Blob,
      setTimeout,
      clearTimeout,
      navigator: { hardwareConcurrency: cores, deviceMemory },
      console: { warn() {} },
    },
  );
}
const input = () => new Uint8Array([1]);
assert.equal(make(2).capacity(), 0);
assert.equal(make(64).capacity(), 4);
assert.equal(make(8, Worker, 4).capacity(), 2);
const pool = make(4);
assert.equal(pool.capacity(), 2);
assert.equal(workers.length, 0);
pool.configure("mesh", input());
const first = pool.submit("mesh", input());
const second = pool.submit("mesh", input());
assert.equal(pool.submit("mesh", input()), 0);
assert.equal(workers.length, 2);
assert.equal(pool.poll(first), undefined);
const [a, b] = workers;
a.reply(null);
b.reply(null);
assert.deepEqual(a.messages[1].config, input());
pool.cancel(first);
b.reply(new Uint8Array([3]));
a.reply(input());
assert.equal(pool.poll(first), null);
assert.deepEqual(pool.poll(second), new Uint8Array([3]));
const data = input();
const reused = pool.submit("mesh", data);
assert.equal(data.byteLength, 0);
assert.equal(a.messages[2].config, undefined);
pool.configure("mesh", new Uint8Array([2]));
const changed = pool.submit("mesh", input());
assert.deepEqual(b.messages[2].config, new Uint8Array([2]));
a.onerror(new Error("worker stopped"));
assert.ok(a.stopped && b.stopped);
assert.equal(pool.capacity(), 0);
assert.equal(pool.poll(changed), null);
assert.equal(pool.poll(reused), null);
const blocked = make(
  8,
  class {
    constructor() {
      throw Error("workers disabled");
    }
  },
);
blocked.configure("mesh", input());
assert.equal(blocked.submit("mesh", input()), 0);
assert.equal(blocked.capacity(), 0);
const late = make(3);
late.configure("mesh", input());
late.cancel(late.submit("mesh", input()));
const booting = workers.at(-1);
booting.reply(null);
assert.equal(booting.messages.length, 1);
const replacement = late.submit("mesh", input());
assert.ok(replacement);
booting.reply({ error: "bad setup" });
assert.equal(late.poll(replacement), null);
assert.equal(late.capacity(), 0);
console.log("Web compute checks passed");
