"""The SYSTEM_NAME system, in Python. It runs once per fixed tick with no
actor of its own, after every actor's scripts, in its place in the Systems
list. It has no "myself": broadcast, set variables or name the actor it acts
on. Play builds it with componentize-py through python/build.sh.
"""
from blockloom import acts, script

# abi.rs verb numbers (blockloom-core/src/script/abi.rs).
ACT_BROADCAST = 13
ACT_LOG = 19

BEAT_SECONDS = 10.0


@script
class Entry:
    def __init__(self):
        self.clock = 0.0

    def start(self):
        acts.act(ACT_LOG, "SYSTEM_NAME started", "", "", [])

    def tick(self, dt):
        self.clock += dt
        if self.clock >= BEAT_SECONDS:
            self.clock -= BEAT_SECONDS
            acts.act(ACT_BROADCAST, "beat", "", "", [])

    def frame(self, dt):
        pass

    def ui(self, dt):
        pass

    def stop(self):
        pass

    def destroy(self):
        pass

    # Broadcasts and input from the tick before, once each, in the order they
    # fired. `kind` is an abi.rs EVENT_* number.
    def on_event(self, kind, n0, n1, n2, n3):
        pass
