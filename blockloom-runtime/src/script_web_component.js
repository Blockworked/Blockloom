// The browser host for a guest language's component (see script.rs, `mod
// browser`). It is a function body: `host` is the player's own way in (the
// same reads and acts a core script reaches through its three imports) and
// `codes` the ABI numbers those take. It returns `run(instantiate,
// getCoreModule)`, which instantiates one component that jco's bindgen
// turned into core wasm plus JS, and answers its `entry` and its core
// instances.
//
// The WASI here grants what the desktop host grants: no files, network,
// environment or arguments. Output goes to the console, clocks and random
// numbers work, and anything else a guest's runtime links in but never calls
// is there as a stub that fails if it is called.

const missing = (name) => {
  throw name;
};

// --- Blockloom's own interfaces, as the desktop host links them.

const number = (what, a, b, arg) => host.readNumber(what, a, b, arg);
const text = (what, a, b) => host.readText(what, a, b);
const act = (what, a, b, c, numbers) => host.act(what, a, b, c, Array.from(numbers || []));
const orMissing = (value) => (value === undefined ? missing("missing") : value);
const f32 = (bytes, i) => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength).getFloat32(i * 4, true);
const asked = (block, slots) => `${block}${codes.PLUGIN_SEP}${slots}`;

const blockloom = {
  "blockloom:script/sensors": {
    read: (what, a, b, arg) => orMissing(number(what, a, b, arg)),
  },
  "blockloom:script/texts": {
    readText: (what, a, b) => orMissing(text(what, a, b)),
  },
  "blockloom:script/acts": {
    act: (what, a, b, c, numbers) => act(what, a, b, c, numbers),
  },
  "blockloom:script/lifecycle": {
    pose: (target) => {
      const bytes = orMissing(host.pose(target));
      const vec = (at) => ({ x: f32(bytes, at), y: f32(bytes, at + 1), z: f32(bytes, at + 2) });
      return { position: vec(0), rotation: vec(3), scale: f32(bytes, 6) };
    },
    poseBytes: (target) => orMissing(host.pose(target)),
  },
  "blockloom:script/event": {},
  "blockloom:script/state": {
    getNumber: (key) => orMissing(number(codes.READ_DATA, key, "", 0)),
    getText: (key) => orMissing(text(codes.TEXT_DATA, key, "")),
    setNumber: (key, value) => act(codes.ACT_SET_DATA, key, "", "", [value]),
    setText: (key, value) => act(codes.ACT_SET_DATA_TEXT, key, "", value, []),
    clear: (key) => act(codes.ACT_CLEAR_DATA, key, "", "", []),
  },
  "blockloom:script/vars": {
    getNumber: (name) => number(codes.READ_VARIABLE, name, "", 0) ?? 0,
    getText: (name) => text(codes.TEXT_VARIABLE, name, "") ?? "",
    setNumber: (name, value) => act(codes.ACT_SET_VARIABLE, name, "", "", [value]),
    setText: (name, value) => act(codes.ACT_SET_VARIABLE_TEXT, name, "", value, []),
  },
  "blockloom:script/lists": {
    len: (name) => (number(codes.READ_LIST_LENGTH, name, "", 0) ?? 0) >>> 0,
    getNumber: (name, index) => orMissing(number(codes.READ_LIST_ITEM, name, "", index)),
    getText: (name, index) => orMissing(text(codes.TEXT_LIST_ITEM, name, String(index))),
    addNumber: (name, value) => act(codes.ACT_LIST_ADD, name, "", "", [value]),
    addText: (name, value) => act(codes.ACT_LIST_ADD_TEXT, name, "", value, []),
    insertNumber: (name, index, value) => act(codes.ACT_LIST_INSERT, name, "", "", [index, value]),
    insertText: (name, index, value) => act(codes.ACT_LIST_INSERT_TEXT, name, "", value, [index]),
    replaceNumber: (name, index, value) => act(codes.ACT_LIST_REPLACE, name, "", "", [index, value]),
    replaceText: (name, index, value) => act(codes.ACT_LIST_REPLACE_TEXT, name, "", value, [index]),
    delete: (name, index) => act(codes.ACT_LIST_DELETE, name, "", "", [index]),
    clear: (name) => act(codes.ACT_LIST_CLEAR, name, "", "", []),
  },
  "blockloom:script/physics": {
    query: (kind, policy, mask, numbers) =>
      act(codes.ACT_PHYSICS_QUERY, kind, policy, "", [mask, ...Array.from(numbers || [])]),
    queryNumber: (field, hit) => number(codes.READ_QUERY, field, "", hit) ?? 0,
    queryText: (field, hit) => orMissing(text(codes.TEXT_QUERY, field, String(hit))),
    controllerMove: (op, value) => act(codes.ACT_CONTROLLER, op, "", "", value),
    controllerNumber: (field, obstacle) => number(codes.READ_CONTROLLER, field, "", obstacle) ?? 0,
    controllerText: (field, obstacle) => orMissing(text(codes.TEXT_CONTROLLER, field, String(obstacle))),
    addForce: (mode, torque, target, v) => {
      const turn = torque ? "torque" : "";
      const vector = [v.x, v.y, v.z];
      if (target.trim() === "") act(codes.ACT_ADD_FORCE, mode, turn, "", vector);
      else act(codes.ACT_ADD_FORCE_OTHER, target, mode, turn, vector);
    },
  },
  "blockloom:script/plugins": {
    readNumber: (plugin, block, slots) => orMissing(number(codes.READ_PLUGIN, plugin, asked(block, slots), 0)),
    readText: (plugin, block, slots) => orMissing(text(codes.TEXT_PLUGIN, plugin, asked(block, slots))),
    call: (plugin, block, slots) => act(codes.ACT_PLUGIN_CALL, plugin, block, slots, []),
  },
};

// --- A WASI that grants nothing beyond output, time and randomness.

class Pollable {
  ready() {
    return true;
  }
  block() {}
}

class IoError {
  toDebugString() {
    return "error";
  }
}

class InputStream {
  read() {
    throw { tag: "closed" };
  }
  blockingRead() {
    throw { tag: "closed" };
  }
  skip() {
    throw { tag: "closed" };
  }
  blockingSkip() {
    throw { tag: "closed" };
  }
  subscribe() {
    return new Pollable();
  }
}

class OutputStream {
  constructor(stream) {
    this.stream = stream;
    this.decoder = new TextDecoder();
    this.line = "";
  }
  checkWrite() {
    return 1048576n;
  }
  write(contents) {
    if (this.stream === 0) return;
    this.line += this.decoder.decode(contents, { stream: true });
    let end;
    while ((end = this.line.indexOf("\n")) >= 0) {
      host.log(this.stream, this.line.slice(0, end));
      this.line = this.line.slice(end + 1);
    }
  }
  blockingWriteAndFlush(contents) {
    this.write(contents);
  }
  flush() {}
  blockingFlush() {}
  writeZeroes() {}
  blockingWriteZeroesAndFlush() {}
  splice() {
    throw { tag: "closed" };
  }
  blockingSplice() {
    throw { tag: "closed" };
  }
  subscribe() {
    return new Pollable();
  }
}

const stdin = new InputStream();
const stdout = new OutputStream(1);
const stderr = new OutputStream(2);

const randomBytes = (len) => {
  const bytes = new Uint8Array(Number(len));
  for (let at = 0; at < bytes.length; at += 65536) {
    crypto.getRandomValues(bytes.subarray(at, Math.min(at + 65536, bytes.length)));
  }
  return bytes;
};
const randomU64 = () => new DataView(randomBytes(8).buffer).getBigUint64(0, true);

class Stub {}
class Descriptor {}
class DirectoryEntryStream {}
class TerminalInput {}
class TerminalOutput {}
class Network {}
class TcpSocket {}
class UdpSocket {}
class IncomingDatagramStream {}
class OutgoingDatagramStream {}
class ResolveAddressStream {}

const denied = () => {
  throw "access-denied";
};

const wasi = {
  "wasi:cli/environment": {
    getEnvironment: () => [],
    getArguments: () => [],
    initialCwd: () => undefined,
  },
  "wasi:cli/exit": {
    exit: () => {
      throw new Error("the script exited");
    },
    exitWithCode: (code) => {
      throw new Error(`the script exited with code ${code}`);
    },
  },
  "wasi:cli/stdin": { getStdin: () => stdin },
  "wasi:cli/stdout": { getStdout: () => stdout },
  "wasi:cli/stderr": { getStderr: () => stderr },
  "wasi:cli/terminal-input": { TerminalInput },
  "wasi:cli/terminal-output": { TerminalOutput },
  "wasi:cli/terminal-stdin": { getTerminalStdin: () => undefined },
  "wasi:cli/terminal-stdout": { getTerminalStdout: () => undefined },
  "wasi:cli/terminal-stderr": { getTerminalStderr: () => undefined },
  "wasi:clocks/monotonic-clock": {
    now: () => BigInt(Math.floor(performance.now() * 1e6)),
    resolution: () => 1000n,
    subscribeInstant: () => new Pollable(),
    subscribeDuration: () => new Pollable(),
  },
  "wasi:clocks/wall-clock": {
    now: () => {
      const ms = Date.now();
      return { seconds: BigInt(Math.floor(ms / 1000)), nanoseconds: (ms % 1000) * 1e6 };
    },
    resolution: () => ({ seconds: 0n, nanoseconds: 1e6 }),
  },
  "wasi:filesystem/preopens": { getDirectories: () => [] },
  "wasi:filesystem/types": {
    Descriptor,
    DirectoryEntryStream,
    filesystemErrorCode: () => undefined,
  },
  "wasi:io/error": { Error: IoError },
  "wasi:io/poll": {
    Pollable,
    poll: (list) => new Uint32Array(list.map((_, i) => i)),
  },
  "wasi:io/streams": { InputStream, OutputStream },
  "wasi:random/random": { getRandomBytes: randomBytes, getRandomU64: randomU64 },
  "wasi:random/insecure": {
    getInsecureRandomBytes: randomBytes,
    getInsecureRandomU64: randomU64,
  },
  "wasi:random/insecure-seed": { insecureSeed: () => [randomU64(), randomU64()] },
  "wasi:sockets/instance-network": { instanceNetwork: () => new Network() },
  "wasi:sockets/network": { Network },
  "wasi:sockets/tcp": { TcpSocket },
  "wasi:sockets/udp": { UdpSocket, IncomingDatagramStream, OutgoingDatagramStream },
  "wasi:sockets/tcp-create-socket": { createTcpSocket: denied },
  "wasi:sockets/udp-create-socket": { createUdpSocket: denied },
  "wasi:sockets/ip-name-lookup": { ResolveAddressStream, resolveAddresses: denied },
};

// Anything not above: a class for a resource name, and for a function one
// that fails if it is ever called, the way the desktop host denies http.
const stubbed = (name, known) =>
  new Proxy(known, {
    get(target, member) {
      if (member in target || typeof member !== "string") return target[member];
      if (/^[A-Z]/.test(member)) return Stub;
      return () => {
        throw new Error(`${name} ${member} isn't available to scripts in the browser`);
      };
    },
  });

const known = { ...blockloom, ...wasi };
const imports = new Proxy(
  {},
  {
    get(_, name) {
      if (typeof name !== "string") return undefined;
      return stubbed(name, known[name] || {});
    },
  },
);

return function run(instantiate, getCoreModule) {
  const instances = [];
  const root = instantiate(getCoreModule, imports, (module, wanted) => {
    const instance = new WebAssembly.Instance(module, wanted);
    instances.push(instance);
    return instance;
  });
  const entry = root.entry || root["blockloom:script/entry@0.2.0"];
  if (!entry) throw new Error("it exports no entry interface");
  return { entry, instances };
};
