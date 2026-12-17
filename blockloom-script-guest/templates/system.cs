// The SYSTEM_NAME system, in C#. It runs once per fixed tick with no actor of
// its own, after every actor's scripts, in its place in the Systems list. It
// has no "myself": broadcast, set variables or name the actor it acts on.
// Play builds it through csharp/build.sh.
using Blockloom;

public static class Guest
{
    // The trimmer wants an entry point to root; the host never calls it.
    public static void Main() { }

    // The one thing a script defines: which Script the host runs.
    public static Script Create() => new GameSystem();
}

sealed class GameSystem : Script
{
    const float BeatSeconds = 10f;
    float clock;

    public override void Start() => World.Log("SYSTEM_NAME started");

    public override void Tick(float dt)
    {
        clock += dt;
        if (clock >= BeatSeconds)
        {
            clock -= BeatSeconds;
            World.Broadcast("beat");
        }
    }

    // Broadcasts and input from the tick before, once each, in the order they
    // fired. `kind` is an abi.rs EVENT_* number.
    public override void OnEvent(uint kind, double n0, double n1, double n2, double n3) { }
}
