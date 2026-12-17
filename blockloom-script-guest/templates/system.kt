// The SYSTEM_NAME system, in Kotlin. It runs once per fixed tick with no actor
// of its own, after every actor's scripts, in its place in the Systems list.
// It has no "myself": broadcast, set variables or name the actor it acts on.
// Play builds it through kotlin/build.sh.
private const val BEAT_SECONDS = 10f

private class GameSystem : Script() {
    private var clock = 0f

    override fun start() = World.log("SYSTEM_NAME started")

    override fun tick(dt: Float) {
        clock += dt
        if (clock >= BEAT_SECONDS) {
            clock -= BEAT_SECONDS
            World.broadcast("beat")
        }
    }

    // Broadcasts and input from the tick before, once each, in the order they
    // fired. [kind] is an abi.rs EVENT_* number.
    override fun onEvent(kind: Int, n0: Double, n1: Double, n2: Double, n3: Double) {}
}

// The one thing a script defines: which Script the host runs.
fun createScript(): Script = GameSystem()

// Kotlin/Wasm wants an entry point; the host never calls it.
fun main() {}
