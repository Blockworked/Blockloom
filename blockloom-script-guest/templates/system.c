/* The SYSTEM_NAME system, in C. It runs once per fixed tick with no actor of
 * its own, after every actor's scripts, in its place in the Systems list. It
 * has no "myself": broadcast, set variables or name the actor it acts on.
 * Play builds it with one clang run, the way it builds minimal.c.
 */
#include "blockloom.h"

#define BEAT_SECONDS 10.0f

static float clock_seconds = 0.0f;

BL_EXPORT("blockloom_script_abi") u32 blockloom_script_abi(void) { return BL_ABI_VERSION; }

BL_EXPORT("blockloom_script_start") void system_start(i32 ctx, i32 api) {
    (void)api;
    bl_enter(ctx);
    bl_log("SYSTEM_NAME started");
}

BL_EXPORT("blockloom_script_tick") void system_tick(i32 ctx, i32 api, float dt) {
    (void)api;
    bl_enter(ctx);
    clock_seconds += dt;
    if (clock_seconds >= BEAT_SECONDS) {
        clock_seconds -= BEAT_SECONDS;
        bl_broadcast("beat");
    }
}

/* Broadcasts and input from the tick before, once each, in the order they
 * fired. `kind` is an abi.rs EVENT_* number. */
BL_EXPORT("blockloom_script_event")
void system_event(i32 ctx, i32 api, i32 kind, double n0, double n1, double n2, double n3) {
    (void)api; (void)kind; (void)n0; (void)n1; (void)n2; (void)n3;
    bl_enter(ctx);
}
