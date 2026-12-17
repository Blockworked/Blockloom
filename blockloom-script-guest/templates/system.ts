// The SYSTEM_NAME system, in TypeScript. It runs once per fixed tick with no
// actor of its own, after every actor's scripts, in its place in the Systems
// list. It has no "myself": broadcast, set variables or name the actor it
// acts on. Play bundles it with esbuild and builds it with componentize-js.
import { act } from 'blockloom:script/acts@0.2.0';

// abi.rs verb numbers (blockloom-core/src/script/abi.rs).
const ACT_BROADCAST = 13;
const ACT_LOG = 19;

const BEAT_SECONDS = 10;
let clock = 0;

export const entry = {
  start(): void {
    act(ACT_LOG, 'SYSTEM_NAME started', '', '', []);
  },
  tick(dt: number): void {
    clock += dt;
    if (clock >= BEAT_SECONDS) {
      clock -= BEAT_SECONDS;
      act(ACT_BROADCAST, 'beat', '', '', []);
    }
  },
  frame(dt: number): void {},
  ui(dt: number): void {},
  stop(): void {},
  destroy(): void {},
  // Broadcasts and input from the tick before, once each, in the order they
  // fired. `kind` is an abi.rs EVENT_* number.
  onEvent(kind: number, n0: number, n1: number, n2: number, n3: number): void {},
};
