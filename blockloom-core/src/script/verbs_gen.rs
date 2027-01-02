// Generated from blockloom-core/src/verbs.rs; BLESS=1 cargo test -p blockloom-core --test verbs rewrites it.
// One typed method per block verb, over the generic `verb` calls.

impl Actor {
    /// Writes one property of a component on an actor for the rest of the run, by its registry path (Light.intensity, Look.visual.color).
    pub fn set_property(&self, property: &str, actor: &str, value: impl Into<PluginArg>) {
        self.verb("set_property", &[PluginArg::from(property), PluginArg::from(actor), value.into()]);
    }

    /// Sets the world's snow cover or surface wetness (0 to 1) for the rest of the run, over the director and volumes.
    pub fn set_surface(&self, property: &str, value: f64) {
        self.verb("set_surface", &[PluginArg::from(property), PluginArg::from(value)]);
    }

    /// Turns an irradiance probe's live bounce light on or off for the rest of the run: on, it relights itself as lights and actors move; off, it goes back to its bake.
    pub fn set_bounce(&self, actor: &str, on: bool) {
        self.verb("set_bounce", &[PluginArg::from(actor), PluginArg::from(on)]);
    }

    /// Scales the light a probe gives back for the rest of the run: 1 as captured, 0 none, 2 twice as bright.
    pub fn set_bounce_strength(&self, actor: &str, strength: f64) {
        self.verb("set_bounce_strength", &[PluginArg::from(actor), PluginArg::from(strength)]);
    }

    /// How finely a live bounce probe sees the scene and how many rays it casts, for the rest of the run. Higher costs more time each frame.
    pub fn set_bounce_quality(&self, actor: &str, quality: &str) {
        self.verb("set_bounce_quality", &[PluginArg::from(actor), PluginArg::from(quality)]);
    }

    /// Plays a clip on one of my Animation component's bone layers over the state machine, fading in by the crossfade. A clip that plays once fades back out at its end.
    pub fn play_layer(&self, clip: &str, layer: &str) {
        self.verb("play_layer", &[PluginArg::from(clip), PluginArg::from(layer)]);
    }

    /// Fades one of my animation layers out by the crossfade, handing its bones back to the state machine.
    pub fn stop_layer(&self, layer: &str) {
        self.verb("stop_layer", &[PluginArg::from(layer)]);
    }

    /// How much of its bones one of my animation layers takes from the state machine, 0 to 1, easing there by the crossfade.
    pub fn set_layer_weight(&self, layer: &str, weight: f64) {
        self.verb("set_layer_weight", &[PluginArg::from(layer), PluginArg::from(weight)]);
    }

    /// Turns my model's eyes and head toward another actor every frame, at its head when its own Animation component names one, as far as my look limits allow, until stop looking. The eyes get there first when my Animation component names them.
    pub fn look_at(&self, target: &str) {
        self.verb("look_at", &[PluginArg::from(target)]);
    }

    /// Turns my model's eyes and head toward a point in the world, as far as my look limits allow, until stop looking.
    pub fn look_at_point(&self, x: f64, y: f64, z: f64) {
        self.verb("look_at_point", &[PluginArg::from(x), PluginArg::from(y), PluginArg::from(z)]);
    }

    /// Hands my model's head and eyes back to the animation.
    pub fn stop_looking(&self) {
        self.verb("stop_looking", &[]);
    }

    /// Has my model carry an actor in one of the hands my Animation component names, following every move the hand makes. It sits at its Grabbable's grip point when it has one, else at its middle. It leaves whatever else held it.
    pub fn put_in_hand(&self, prop: &str, hand: &str) {
        self.verb("put_in_hand", &[PluginArg::from(prop), PluginArg::from(hand)]);
    }

    /// Keeps one of my model's hands on an actor while either of us moves: a railing, a handle, the far end of a rifle in my other hand. It takes its Grabbable's grip point when it has one, else the nearest place on it, sliding along as I pass. It doesn't move me or the actor.
    pub fn hold_onto(&self, target: &str, hand: &str) {
        self.verb("hold_onto", &[PluginArg::from(target), PluginArg::from(hand)]);
    }

    /// Hands one or both of my model's arms back to the animation. A carried actor with a dynamic body falls, keeping the hand's speed.
    pub fn let_go(&self, hand: &str) {
        self.verb("let_go", &[PluginArg::from(hand)]);
    }

    /// The id of the actor one of my model's hands carries or holds onto, or empty for none.
    pub fn in_hand(&self, hand: &str) -> Option<String> {
        self.verb_text("in_hand", &[PluginArg::from(hand)])
    }

    /// How far, in metres, my arm falls short of what that hand holds onto: 0 while it reaches or holds nothing. Let go or step closer when it grows.
    pub fn hand_gap(&self, hand: &str) -> Option<f64> {
        self.verb_number("hand_gap", &[PluginArg::from(hand)])
    }

    /// Sets how hard my model's tail wags, from 0 (it hangs and only trails my turns) to 1, easing into it. My Animation component's IK names the tail.
    pub fn wag_tail(&self, amount: f64) {
        self.verb("wag_tail", &[PluginArg::from(amount)]);
    }

    /// Ends the running playmode test as passed. Outside a test run it does nothing.
    pub fn pass_test(&self) {
        self.verb("pass_test", &[]);
    }

    /// Ends the running playmode test as failed, giving the reason. Outside a test run it does nothing.
    pub fn fail_test(&self, reason: &str) {
        self.verb("fail_test", &[PluginArg::from(reason)]);
    }

    /// Fails the running playmode test with message when condition is false, and carries on when it is true.
    pub fn expect(&self, condition: bool, message: &str) {
        self.verb("expect", &[PluginArg::from(condition), PluginArg::from(message)]);
    }

    /// Hands my model's ragdoll bones to physics, keeping how fast I was moving, until get up. My own body stops colliding meanwhile.
    pub fn go_limp(&self) {
        self.verb("go_limp", &[]);
    }

    /// Ends my ragdoll where it lies: my body comes back there and the animation blends back in over the ragdoll's get up time.
    pub fn get_up(&self) {
        self.verb("get_up", &[]);
    }

    /// Reads one property of a component on an actor by its registry path, as the run has it now.
    pub fn property(&self, property: &str, actor: &str) -> Option<String> {
        self.verb_text("property", &[PluginArg::from(property), PluginArg::from(actor)])
    }

    /// Whether a screen the scene or game lists is open, by its file name without the extension or its path.
    pub fn screen_open(&self, screen: &str) -> Option<bool> {
        self.verb_number("screen_open", &[PluginArg::from(screen)]).map(|n| n != 0.0)
    }

    /// Moves a screen onto a panel in a 3D world: at a world position, or that many metres from a headset player's head or hand (z -1 is a metre ahead). window puts it back flat over the game. Without a headset, head and hand screens show flat.
    pub fn place_screen(&self, screen: &str, place: &str, x: f64, y: f64, z: f64) {
        self.verb("place_screen", &[PluginArg::from(screen), PluginArg::from(place), PluginArg::from(x), PluginArg::from(y), PluginArg::from(z)]);
    }

    /// Moves a screen onto a panel that rides an actor, that many metres from its middle, moving and turning with it.
    pub fn attach_screen(&self, screen: &str, actor: &str, x: f64, y: f64, z: f64) {
        self.verb("attach_screen", &[PluginArg::from(screen), PluginArg::from(actor), PluginArg::from(x), PluginArg::from(y), PluginArg::from(z)]);
    }

    /// Turns a screen that is on a panel, in degrees from what it is on. At 0 it reads from its +Z side.
    pub fn turn_screen(&self, screen: &str, x: f64, y: f64, z: f64) {
        self.verb("turn_screen", &[PluginArg::from(screen), PluginArg::from(x), PluginArg::from(y), PluginArg::from(z)]);
    }

    /// Sets how wide a screen's panel is in a 3D world. Its height follows its resolution.
    pub fn size_screen(&self, screen: &str, width: f64) {
        self.verb("size_screen", &[PluginArg::from(screen), PluginArg::from(width)]);
    }

    /// Whether a VR headset is showing the game.
    pub fn vr_on(&self) -> Option<bool> {
        self.verb_number("vr_on", &[]).map(|n| n != 0.0)
    }

    /// A live reading from this headset. Refresh rate is the display speed, FPS counts game frames. Unavailable readings return zero.
    pub fn vr_performance(&self, reading: &str) -> Option<f64> {
        self.verb_number("vr_performance", &[PluginArg::from(reading)])
    }

    /// Whether the headset knows where the player's head or a controller is right now.
    pub fn vr_tracked(&self, part: &str) -> Option<bool> {
        self.verb_number("vr_tracked", &[PluginArg::from(part)]).map(|n| n != 0.0)
    }

    /// Where the player's head or a controller is in the world; its last known place while it isn't tracked, and 0 without a headset.
    pub fn vr_position(&self, axis: &str, part: &str) -> Option<f64> {
        self.verb_number("vr_position", &[PluginArg::from(axis), PluginArg::from(part)])
    }

    /// Which way the player's head looks or a controller points, as a direction one long.
    pub fn vr_direction(&self, axis: &str, part: &str) -> Option<f64> {
        self.verb_number("vr_direction", &[PluginArg::from(axis), PluginArg::from(part)])
    }

    /// Rumbles one VR controller at strength 0-100. Does nothing without a headset.
    pub fn vr_rumble(&self, hand: &str, strength: f64, seconds: f64) {
        self.verb("vr_rumble", &[PluginArg::from(hand), PluginArg::from(strength), PluginArg::from(seconds)]);
    }

    /// Turns a headset player on the spot, positive to the left. Turning in steps of 30 or so is easier on the stomach than turning smoothly.
    pub fn vr_turn(&self, degrees: f64) {
        self.verb("vr_turn", &[PluginArg::from(degrees)]);
    }

    /// Puts a headset player back at the game's camera, facing its way, wherever they have moved in their room.
    pub fn vr_recenter(&self) {
        self.verb("vr_recenter", &[]);
    }

    /// Changes how the VR player stands and how their sticks move them for the rest of the run, for a comfort menu: it goes over the VR player and VR stick movement components of any scene's actor. Switches take 1 for on and 0 for off; angles are degrees, lengths metres and the vignette 0 to 100. A stick setting does nothing without VR stick movement.
    pub fn vr_set(&self, setting: &str, value: f64) {
        self.verb("vr_set", &[PluginArg::from(setting), PluginArg::from(value)]);
    }

    /// How the VR player is set up now: a number, with 1 and 0 for a switch that is on or off. Stick settings are 0 without VR stick movement.
    pub fn vr_setting(&self, setting: &str) -> Option<f64> {
        self.verb_number("vr_setting", &[PluginArg::from(setting)])
    }

    /// How fast the player is moving their head or a controller themselves, metres a second along the world's axes. Walking, falling or climbing in the game isn't in it, so it can drive climbing, swinging arms or a push off a wall.
    pub fn vr_velocity(&self, axis: &str, part: &str) -> Option<f64> {
        self.verb_number("vr_velocity", &[PluginArg::from(axis), PluginArg::from(part)])
    }

    /// How far a controller's grip or trigger is squeezed, 0 to 1. A bare hand's fist is the grip and its pinch the trigger.
    pub fn vr_squeeze(&self, hand: &str, control: &str) -> Option<f64> {
        self.verb_number("vr_squeeze", &[PluginArg::from(hand), PluginArg::from(control)])
    }

    /// How far a hand's finger is bent, from 0 straight to 1 in a fist, for a glove or a hand that moves like the player's own. Bare hands are seen by the headset; around a controller the index finger follows the trigger and the others the grip.
    pub fn vr_finger(&self, hand: &str, finger: &str) -> Option<f64> {
        self.verb_number("vr_finger", &[PluginArg::from(hand), PluginArg::from(finger)])
    }

    /// Whether the headset sees the player's bare hand instead of a controller. A fist works as the grip and a pinch as the trigger, but there are no sticks or buttons, and nothing to rumble.
    pub fn vr_bare(&self, hand: &str) -> Option<bool> {
        self.verb_number("vr_bare", &[PluginArg::from(hand)]).map(|n| n != 0.0)
    }

    /// Whether the player sees the room they are in behind the game: the VR player's real room setting is on, and their headset can show it.
    pub fn vr_room(&self) -> Option<bool> {
        self.verb_number("vr_room", &[]).map(|n| n != 0.0)
    }

    /// Starts aiming a teleport along a curve from a hand and shows it to the player, until it is made or stopped. VR stick movement does this by itself; this is for a game with controls of its own.
    pub fn vr_aim_teleport(&self, hand: &str, reach: f64) {
        self.verb("vr_aim_teleport", &[PluginArg::from(hand), PluginArg::from(reach)]);
    }

    /// Calls off the teleport being aimed.
    pub fn vr_stop_aiming(&self) {
        self.verb("vr_stop_aiming", &[]);
    }

    /// Moves the VR player to where the teleport being aimed comes down, and stops aiming. Nowhere they can stand moves nobody.
    pub fn vr_teleport(&self) {
        self.verb("vr_teleport", &[]);
    }

    /// Whether the teleport being aimed comes down on ground the player can stand on.
    pub fn vr_can_teleport(&self) -> Option<bool> {
        self.verb_number("vr_can_teleport", &[]).map(|n| n != 0.0)
    }

    /// Where the teleport being aimed comes down, for a game with rules of its own about where to; 0 while it lands nowhere.
    pub fn vr_landing(&self, axis: &str) -> Option<f64> {
        self.verb_number("vr_landing", &[PluginArg::from(axis)])
    }

    /// The id of the Grabbable actor a VR hand is holding, or empty for none.
    pub fn vr_holding(&self, hand: &str) -> Option<String> {
        self.verb_text("vr_holding", &[PluginArg::from(hand)])
    }

    /// Whether either VR hand is holding the actor.
    pub fn vr_held(&self, actor: &str) -> Option<bool> {
        self.verb_number("vr_held", &[PluginArg::from(actor)]).map(|n| n != 0.0)
    }

    /// Which VR hand holds the actor, `left hand` or `right hand`, or empty for neither: put it in another VR block's hand so a tool answers the trigger of the hand it is in.
    pub fn vr_holder(&self, actor: &str) -> Option<String> {
        self.verb_text("vr_holder", &[PluginArg::from(actor)])
    }

    /// Puts a Grabbable actor in a VR hand, wherever it is, as if the hand had closed on it: at its grip point when it snaps, otherwise where it stands. The hand holds it until the grip opens, and nobody else's does any more. Does nothing without a headset.
    pub fn vr_grab(&self, hand: &str, actor: &str) {
        self.verb("vr_grab", &[PluginArg::from(hand), PluginArg::from(actor)]);
    }

    /// The id of the Grabbable actor a VR hand would pick up if it closed now, by touch or from afar, or empty for none.
    pub fn vr_reachable(&self, hand: &str) -> Option<String> {
        self.verb_text("vr_reachable", &[PluginArg::from(hand)])
    }

    /// Has a Grabbable actor fly to a VR hand from wherever it is, colliding on the way. The hand catches it by closing its grip; it falls when it can't get there or nobody catches it. For calling things with a flick, a word or a button.
    pub fn vr_call(&self, hand: &str, actor: &str) {
        self.verb("vr_call", &[PluginArg::from(hand), PluginArg::from(actor)]);
    }

    /// Makes a VR hand drop what it holds, moving at the hand's speed. It can't pick anything up again until its grip opens.
    pub fn vr_drop(&self, hand: &str) {
        self.verb("vr_drop", &[PluginArg::from(hand)]);
    }

    /// Opens this run to LAN guests on the port in Project settings, up to its guest limit; each guest plays the next player. Needs multiplayer on in Project settings.
    pub fn host_lan(&self) {
        self.verb("host_lan", &[]);
    }

    /// Closes this run to LAN guests. They go back to their own game; the run carries on.
    pub fn close_lan(&self) {
        self.verb("close_lan", &[]);
    }

    /// Leaves this run and joins a LAN game of the same build as the next player: a number from the games found (1 is the first), a game's name, or an invite.
    pub fn join_lan(&self, game: &str) {
        self.verb("join_lan", &[PluginArg::from(game)]);
    }

    /// How many LAN games of this build are announcing themselves nearby. Hosts announce when Project settings say so.
    pub fn lan_game_count(&self) -> Option<f64> {
        self.verb_number("lan_game_count", &[])
    }

    /// The name of one LAN game found, 1 for the first; empty past the end.
    pub fn lan_game_name(&self, index: f64) -> Option<String> {
        self.verb_text("lan_game_name", &[PluginArg::from(index)])
    }

    /// Whether this run is open to LAN guests.
    pub fn hosting_lan(&self) -> Option<bool> {
        self.verb_number("hosting_lan", &[]).map(|n| n != 0.0)
    }

    /// Moves an actor to a place along a corridor and faces it along it. Line is a lane's name, or metres to the right of the middle. A lane that runs back counts from its own start. Call it each tick with a growing number to drive a cart.
    pub fn place_on_corridor(&self, actor: &str, corridor: &str, metres: f64, line: &str, up: f64) {
        self.verb("place_on_corridor", &[PluginArg::from(actor), PluginArg::from(corridor), PluginArg::from(metres), PluginArg::from(line), PluginArg::from(up)]);
    }

    /// How many metres long a corridor is.
    pub fn corridor_length(&self, corridor: &str) -> Option<f64> {
        self.verb_number("corridor_length", &[PluginArg::from(corridor)])
    }

    /// Where a corridor is so many metres along: x, y or z, its heading in degrees, its slope in degrees (up is positive) or how many times as wide as its profile. Line is a lane's name, or metres to the right of the middle.
    pub fn corridor_at(&self, reading: &str, corridor: &str, metres: f64, line: &str) -> Option<f64> {
        self.verb_number("corridor_at", &[PluginArg::from(reading), PluginArg::from(corridor), PluginArg::from(metres), PluginArg::from(line)])
    }

    /// Where an actor is beside a corridor: metres along it, metres right of the middle, metres above it, or metres away from its middle.
    pub fn corridor_near(&self, reading: &str, actor: &str, corridor: &str) -> Option<f64> {
        self.verb_number("corridor_near", &[PluginArg::from(reading), PluginArg::from(actor), PluginArg::from(corridor)])
    }

    /// The shortest way over corridors that are joined, from the one nearest an actor to the one nearest a target: metres in all (-1 when none leads there), the corridor to take now, how far along it to leave it, or the one after it. Only a join leads from one corridor to another, never a crossing.
    pub fn corridor_route(&self, reading: &str, actor: &str, target: &str) -> Option<String> {
        self.verb_text("corridor_route", &[PluginArg::from(reading), PluginArg::from(actor), PluginArg::from(target)])
    }

    /// Walks me up to an actor along a path and waits until I am really there or it is clear I won't be: ask have I arrived at, or how my approach went, next. Counts where physics left me, so pushing at a closed door or standing on the floor above isn't arriving. It ends early when nowhere near enough can be walked to. My Brain's own moves wait meanwhile, unless its tree has a Go on with approach step.
    pub fn approach(&self, target: &str, speed: f64, within: f64, seconds: f64) {
        self.verb("approach", &[PluginArg::from(target), PluginArg::from(speed), PluginArg::from(within), PluginArg::from(seconds)]);
    }

    /// Calls off the walk an approach block started. It can no longer arrive.
    pub fn stop_approach(&self) {
        self.verb("stop_approach", &[]);
    }

    /// Whether my latest approach was to that actor and I got there.
    pub fn arrived_at(&self, target: &str) -> Option<bool> {
        self.verb_number("arrived_at", &[PluginArg::from(target)]).map(|n| n != 0.0)
    }

    /// My latest approach: walking, arrived, no route (nowhere near enough can be walked to), timed out, target gone or stopped. Empty before the first.
    pub fn approach_result(&self) -> Option<String> {
        self.verb_text("approach_result", &[])
    }

    /// Whether I am not walking an approach right now, however the last one went.
    pub fn approach_over(&self) -> Option<bool> {
        self.verb_number("approach_over", &[]).map(|n| n != 0.0)
    }

    /// How far a Pathfinder has come: planning, walking, waiting (for a deck or its turn), boarding, riding, leaving, crossing or arrived. No way is said only once every way out was seen. Unknown means ground that isn't loaded, or is moving, may hold one. Too far means it gave up looking. Resting means it isn't going anywhere.
    pub fn route_state(&self, actor: &str) -> Option<String> {
        self.verb_text("route_state", &[PluginArg::from(actor)])
    }

    /// A Pathfinder gets a new number each time physics leaves it standing where it was going, and no two arrivals share one. Keep it in a variable to do something once for each. 0 before its first.
    pub fn route_arrival(&self, actor: &str) -> Option<f64> {
        self.verb_number("route_arrival", &[PluginArg::from(actor)])
    }

    /// Whether a Pathfinder is walking onto or off a Moving deck right now, given the deck or one of its stops. Keep the deck still until this is no.
    pub fn deck_busy(&self, actor: &str) -> Option<bool> {
        self.verb_number("deck_busy", &[PluginArg::from(actor)]).map(|n| n != 0.0)
    }

    /// How many Pathfinders are on a Moving deck or have been let on, given the deck or one of its stops.
    pub fn deck_riders(&self, actor: &str) -> Option<f64> {
        self.verb_number("deck_riders", &[PluginArg::from(actor)])
    }

    /// Whether a Pathfinder waits at a Deck stop, or rides towards it. Send the deck where this is yes.
    pub fn stop_wanted(&self, actor: &str) -> Option<bool> {
        self.verb_number("stop_wanted", &[PluginArg::from(actor)]).map(|n| n != 0.0)
    }

    /// The id of a Pathfinder on a Crossing now, or empty. With more than one, the first by id.
    pub fn crossing_walker(&self, actor: &str) -> Option<String> {
        self.verb_text("crossing_walker", &[PluginArg::from(actor)])
    }

    /// For a Crossing crossed by Action: once your blocks have moved the walker to the far end, this lets it walk on. If it isn't really there, it looks for another way.
    pub fn finish_crossing(&self, actor: &str) {
        self.verb("finish_crossing", &[PluginArg::from(actor)]);
    }

    /// The id of the actor a Brain is after, or empty for nobody. A Brain that picks the nearest one it can see is after nobody while none is in sight.
    pub fn brain_target(&self, actor: &str) -> Option<String> {
        self.verb_text("brain_target", &[PluginArg::from(actor)])
    }

    /// Whether a Brain had its target in sight on the last tick: in range, in its field of view and with nothing solid between. Its tree needs a sight step.
    pub fn brain_sees(&self, actor: &str) -> Option<bool> {
        self.verb_number("brain_sees", &[PluginArg::from(actor)]).map(|n| n != 0.0)
    }

    /// Where a Brain last saw its target, or how many seconds ago that was: -1 seconds with nothing remembered. It stays the place it was seen, wherever the target went since. The Brain's memory setting says how long it lasts.
    pub fn last_seen(&self, reading: &str, actor: &str) -> Option<f64> {
        self.verb_number("last_seen", &[PluginArg::from(reading), PluginArg::from(actor)])
    }

    /// Clears where a Brain last saw its target, so it gives up the search. It remembers again as soon as it sees one.
    pub fn forget_last_seen(&self, actor: &str) {
        self.verb("forget_last_seen", &[PluginArg::from(actor)]);
    }

    /// Asks for a free Job spot with this job and waits until I have one or time is up: job spot of myself is then its id, or empty. Only one actor has a spot at a time. The highest priority goes first, then whoever asked first; nobody is pushed off a spot. I let go of any other job I have.
    pub fn claim_job(&self, job: &str, priority: f64, seconds: f64) {
        self.verb("claim_job", &[PluginArg::from(job), PluginArg::from(priority), PluginArg::from(seconds)]);
    }

    /// Gives up an actor's Job spot, or its place in the queue, without finishing. A finish that comes later from that turn doesn't count.
    pub fn release_job(&self, actor: &str) {
        self.verb("release_job", &[PluginArg::from(actor)]);
    }

    /// Finishes the job I have and frees its spot, once: ask did my last finish count next. It counts only while the claim is still mine. Keep my claim in a variable when you start and give it here if something could take the job away meanwhile; empty is whatever claim I have now.
    pub fn finish_job(&self, claim: &str) {
        self.verb("finish_job", &[PluginArg::from(claim)]);
    }

    /// Whether my latest finish my job was accepted. Give the reward only when it was.
    pub fn job_finished(&self) -> Option<bool> {
        self.verb_number("job_finished", &[]).map(|n| n != 0.0)
    }

    /// Whether I am not waiting for a Job spot right now.
    pub fn job_answered(&self) -> Option<bool> {
        self.verb_number("job_answered", &[]).map(|n| n != 0.0)
    }

    /// The id of the Job spot an actor has right now, or empty. Approach it, or read where it is.
    pub fn job_spot(&self, actor: &str) -> Option<String> {
        self.verb_text("job_spot", &[PluginArg::from(actor)])
    }

    /// The claim I have my Job spot under, or empty. Each turn at a spot has its own.
    pub fn my_claim(&self) -> Option<String> {
        self.verb_text("my_claim", &[])
    }

    /// The id of the actor that has a Job spot now, or that last finished a job there, or empty.
    pub fn job_worker(&self, role: &str, spot: &str) -> Option<String> {
        self.verb_text("job_worker", &[PluginArg::from(role), PluginArg::from(spot)])
    }

    /// Adds to or uses up a resource a region or somebody in the living world holds. Whole numbers. Taking more than there is changes nothing.
    pub fn living_change(&self, resource: &str, place: &str, amount: f64) {
        self.verb("living_change", &[PluginArg::from(resource), PluginArg::from(place), PluginArg::from(amount)]);
    }

    /// Hands a resource over between a region and somebody in it, or between two people there. All of it or none.
    pub fn living_move(&self, amount: f64, resource: &str, from: &str, to: &str) {
        self.verb("living_move", &[PluginArg::from(amount), PluginArg::from(resource), PluginArg::from(from), PluginArg::from(to)]);
    }

    /// Sends goods along a route to another region. They are on the road until they arrive, on screen or not.
    pub fn living_send(&self, amount: f64, resource: &str, from: &str, to: &str, carrier: &str) {
        self.verb("living_send", &[PluginArg::from(amount), PluginArg::from(resource), PluginArg::from(from), PluginArg::from(to), PluginArg::from(carrier)]);
    }

    /// Somebody in the living world sets out along a route to another region.
    pub fn living_travel(&self, person: &str, region: &str) {
        self.verb("living_travel", &[PluginArg::from(person), PluginArg::from(region)]);
    }

    /// Writes a field of a region or somebody in the living world: a whole number or words.
    pub fn living_set(&self, field: &str, place: &str, value: impl Into<PluginArg>) {
        self.verb("living_set", &[PluginArg::from(field), PluginArg::from(place), value.into()]);
    }

    /// Sends a signal the living world's rules can wait for, now or later. It still comes when the region is far away or the game was closed.
    pub fn living_signal(&self, signal: &str, region: &str, person: &str, ticks: f64) {
        self.verb("living_signal", &[PluginArg::from(signal), PluginArg::from(region), PluginArg::from(person), PluginArg::from(ticks)]);
    }

    /// Calls off every waiting signal of this name in a region.
    pub fn living_cancel(&self, signal: &str, region: &str) {
        self.verb("living_cancel", &[PluginArg::from(signal), PluginArg::from(region)]);
    }

    /// Opens or closes a route of the living world. Who gets to the end of a closed one waits there.
    pub fn living_route(&self, state: &str, route: &str) {
        self.verb("living_route", &[PluginArg::from(state), PluginArg::from(route)]);
    }

    /// Stops a traveller of the living world where they are on the road, like one a player talks to or blocks. They go on by themselves after so many world ticks, or with 0 when they are let go. It holds near or far.
    pub fn living_hold(&self, person: &str, ticks: f64) {
        self.verb("living_hold", &[PluginArg::from(person), PluginArg::from(ticks)]);
    }

    /// Lets a held traveller of the living world go on from where they are.
    pub fn living_release(&self, person: &str) {
        self.verb("living_release", &[PluginArg::from(person)]);
    }

    /// Somebody in the living world is gone for good. What they held stays in their region.
    pub fn living_retire(&self, person: &str, reason: &str) {
        self.verb("living_retire", &[PluginArg::from(person), PluginArg::from(reason)]);
    }

    /// Hurts a creature of the living world. The creature can be its name or an actor of its body, which is then the part that is hit. Any is any part, or name a role such as foot. A part that gives way falls off with all that hangs on it.
    pub fn living_hurt(&self, creature: &str, part: &str, amount: f64) {
        self.verb("living_hurt", &[PluginArg::from(creature), PluginArg::from(part), PluginArg::from(amount)]);
    }

    /// Runs any steps a rule could, as JSON, all or none. With a name in once it happens a single time in the world's life.
    pub fn living_ask(&self, steps: &str, region: &str, once: &str) {
        self.verb("living_ask", &[PluginArg::from(steps), PluginArg::from(region), PluginArg::from(once)]);
    }

    /// Binds one key to one command in an offline checkpoint room.
    pub fn checkpoint_command(&self, command: &str) {
        self.verb("checkpoint_command", &[PluginArg::from(command)]);
    }

    /// Chooses one local action using an imported observation. Without permission or a note, neither action runs.
    pub fn checkpoint_decision(&self, fact: &str, yes: &str, no: &str) {
        self.verb("checkpoint_decision", &[PluginArg::from(fact), PluginArg::from(yes), PluginArg::from(no)]);
    }

    /// Offers a dialogue choice if an imported observation shows this actor in the chosen state. The key selects the reply without changing the actor.
    pub fn checkpoint_reply(&self, state: &str, choice: &str, answer: &str) {
        self.verb("checkpoint_reply", &[PluginArg::from(state), PluginArg::from(choice), PluginArg::from(answer)]);
    }

    /// Writes the living world down as it is now. Only needed when the project saves it on request.
    pub fn living_save(&self) {
        self.verb("living_save", &[]);
    }

    /// Begins the living world again from what the project says, in this save.
    pub fn living_restart(&self) {
        self.verb("living_restart", &[]);
    }

    /// How much of a resource a region or somebody in the living world has.
    pub fn living_stock(&self, resource: &str, place: &str) -> Option<f64> {
        self.verb_number("living_stock", &[PluginArg::from(resource), PluginArg::from(place)])
    }

    /// A field of a region or somebody in the living world.
    pub fn living_field(&self, field: &str, place: &str) -> Option<String> {
        self.verb_text("living_field", &[PluginArg::from(field), PluginArg::from(place)])
    }

    /// Where somebody in the living world is or is going, and who they are. Their region is empty while they travel.
    pub fn living_about(&self, what: &str, person: &str) -> Option<String> {
        self.verb_text("living_about", &[PluginArg::from(what), PluginArg::from(person)])
    }

    /// How many of a kind are in a region of the living world right now. Any counts everybody.
    pub fn living_count(&self, kind: &str, region: &str) -> Option<f64> {
        self.verb_number("living_count", &[PluginArg::from(kind), PluginArg::from(region)])
    }

    /// The living world's own time, and how far it is behind its clock.
    pub fn living_time(&self, part: &str) -> Option<f64> {
        self.verb_number("living_time", &[PluginArg::from(part)])
    }

    /// The living world's name for the person an actor stands in for, or nothing.
    pub fn living_who(&self, actor: &str) -> Option<String> {
        self.verb_text("living_who", &[PluginArg::from(actor)])
    }

    /// The actor of whoever of a kind stands nearest, or nothing when nobody does. Any is anybody of the living world.
    pub fn living_nearest(&self, kind: &str, distance: f64, actor: &str) -> Option<String> {
        self.verb_text("living_nearest", &[PluginArg::from(kind), PluginArg::from(distance), PluginArg::from(actor)])
    }

    /// Which part of a creature's body an actor is, or nothing when it is none.
    pub fn living_part(&self, what: &str, actor: &str) -> Option<String> {
        self.verb_text("living_part", &[PluginArg::from(what), PluginArg::from(actor)])
    }

    /// The actor on screen standing in for somebody of the living world, or nothing while they are out of sight.
    pub fn living_actor(&self, person: &str) -> Option<String> {
        self.verb_text("living_actor", &[PluginArg::from(person)])
    }

    /// Why the last thing this actor asked of the living world didn't happen. Empty when it did.
    pub fn living_answer(&self) -> Option<String> {
        self.verb_text("living_answer", &[])
    }

    /// Which region or person the message the living world just sent is about.
    pub fn living_news(&self, part: &str) -> Option<String> {
        self.verb_text("living_news", &[PluginArg::from(part)])
    }

    /// Works the nearest lever or button of a machine that this actor may work from where it stands. Put it under a key on the player.
    pub fn use_control(&self) {
        self.verb("use_control", &[]);
    }

    /// What the control is called that 'work the control in reach' would work now, or empty. Only for actors a player steers.
    pub fn control_in_reach(&self) -> Option<String> {
        self.verb_text("control_in_reach", &[])
    }

    /// Works one control of a machine, by its name or id. This actor has to be near enough and allowed to, unless the control's reach is 0.
    pub fn work_control(&self, part: &str, machine: &str) {
        self.verb("work_control", &[PluginArg::from(part), PluginArg::from(machine)]);
    }

    /// Sends a door, lift or other mover that no signal drives to one of its stops. Rules, Allow and what it costs still hold.
    pub fn send_part(&self, part: &str, machine: &str, stop: &str) {
        self.verb("send_part", &[PluginArg::from(part), PluginArg::from(machine), PluginArg::from(stop)]);
    }

    /// Turns a mover round that was sent and isn't there yet. It gets back what the trip would have cost.
    pub fn call_back_part(&self, part: &str, machine: &str) {
        self.verb("call_back_part", &[PluginArg::from(part), PluginArg::from(machine)]);
    }

    /// Gets a mover going again that gave up because something was in its way. Leave the part empty for all of them.
    pub fn reset_part(&self, part: &str, machine: &str) {
        self.verb("reset_part", &[PluginArg::from(part), PluginArg::from(machine)]);
    }

    /// Cuts a wire of a machine or mends it while the game plays, for one with 'Wires can change' on. A cut wire carries nothing.
    pub fn set_wire(&self, what: &str, wire: &str, machine: &str) {
        self.verb("set_wire", &[PluginArg::from(what), PluginArg::from(wire), PluginArg::from(machine)]);
    }

    /// The same asks, safe to send again: a number that was used before gets its first answer and does nothing more. With a wiring above 0 it is turned down once the wiring changed. Read the answer with 'answer to number'.
    pub fn ask_machine(&self, machine: &str, what: &str, part: &str, stop: &str, number: f64, wiring: f64) {
        self.verb("ask_machine", &[PluginArg::from(machine), PluginArg::from(what), PluginArg::from(part), PluginArg::from(stop), PluginArg::from(number), PluginArg::from(wiring)]);
    }

    /// What became of something this actor asked with a number: 'done', why not, or empty while there is no answer.
    pub fn machine_answer(&self, machine: &str, number: f64) -> Option<String> {
        self.verb_text("machine_answer", &[PluginArg::from(machine), PluginArg::from(number)])
    }

    /// A number that changes whenever a wire of the machine is cut, mended or edited.
    pub fn machine_wiring(&self, machine: &str) -> Option<f64> {
        self.verb_number("machine_wiring", &[PluginArg::from(machine)])
    }

    /// How a part stands: on or off, the name of the stop a mover was seen at, moving, stuck, how much a store holds, or unknown while nobody can say.
    pub fn part_state(&self, part: &str, machine: &str) -> Option<String> {
        self.verb_text("part_state", &[PluginArg::from(part), PluginArg::from(machine)])
    }

    /// Why a part isn't doing what it was asked, in words. Empty when nothing holds it back.
    pub fn part_why(&self, part: &str, machine: &str) -> Option<String> {
        self.verb_text("part_why", &[PluginArg::from(part), PluginArg::from(machine)])
    }

    /// Takes ground out or puts it in, in a dig site of the planet there. Nothing outside a dig site can be dug.
    pub fn planet_dig(&self, what: &str, size: f64, x: f64, y: f64, z: f64) {
        self.verb("planet_dig", &[PluginArg::from(what), PluginArg::from(size), PluginArg::from(x), PluginArg::from(y), PluginArg::from(z)]);
    }

    /// Lifts a planet's ground in a soft round hill, or lowers it with a number under 0. Away from the planet's middle is up.
    pub fn planet_raise(&self, x: f64, y: f64, z: f64, metres: f64, size: f64) {
        self.verb("planet_raise", &[PluginArg::from(x), PluginArg::from(y), PluginArg::from(z), PluginArg::from(metres), PluginArg::from(size)]);
    }

    /// Moves the camera out from the player until the whole planet is in the picture, or back. Only the camera goes: the player stays and goes on playing.
    pub fn planet_view(&self, way: &str, seconds: f64) {
        self.verb("planet_view", &[PluginArg::from(way), PluginArg::from(seconds)]);
    }

    /// Metres from an actor straight down to the ground of the nearest planet, before anything was dug there. 0 in a scene without one.
    pub fn planet_height(&self, actor: &str) -> Option<f64> {
        self.verb_number("planet_height", &[PluginArg::from(actor)])
    }

    /// Where an actor is on the nearest planet, in degrees: latitude from -90 at the south pole to 90, longitude from -180 to 180.
    pub fn planet_place(&self, what: &str, actor: &str) -> Option<f64> {
        self.verb_number("planet_place", &[PluginArg::from(what), PluginArg::from(actor)])
    }

    /// Degrees the sun stands over the level at an actor's place on a planet. Under 0 it is night there.
    pub fn planet_sun(&self, actor: &str) -> Option<f64> {
        self.verb_number("planet_sun", &[PluginArg::from(actor)])
    }

    /// How hard planets pull an actor, in metres a second squared. 0 where none reaches. Ask 'is the pull known?' too: while nobody knows, this is 0 as well.
    pub fn planet_pull(&self, actor: &str) -> Option<f64> {
        self.verb_number("planet_pull", &[PluginArg::from(actor)])
    }

    /// False while a planet that should pull has no place, so nothing falls and nothing floats: everything waits.
    pub fn planet_known(&self, actor: &str) -> Option<bool> {
        self.verb_number("planet_known", &[PluginArg::from(actor)]).map(|n| n != 0.0)
    }

    /// Seconds of the star system that go by in one of play, 0 to 100000. It works out every one of them, so a system that costs too much goes slower than asked. People and things keep their own pace.
    pub fn system_speed(&self, times: f64) {
        self.verb("system_speed", &[PluginArg::from(times)]);
    }

    /// Has every star, planet and moon stand still, or go on. Start over puts them back to how the project has them, whatever was saved.
    pub fn system_pause(&self, what: &str) {
        self.verb("system_pause", &[PluginArg::from(what)]);
    }

    /// Lets this much of its time go by, paused or not, as fast as it can be worked out.
    pub fn system_step(&self, seconds: f64) {
        self.verb("system_step", &[PluginArg::from(seconds)]);
    }

    /// Gives a body another mass in kilograms, or a star another power in watts, from now on. What it pulled and lit before stays as it was.
    pub fn system_change(&self, what: &str, body: &str, value: f64) {
        self.verb("system_change", &[PluginArg::from(what), PluginArg::from(body), PluginArg::from(value)]);
    }

    /// Changes how fast a body goes, all at once, in the star system's own directions: y is its north.
    pub fn system_push(&self, body: &str, x: f64, y: f64, z: f64) {
        self.verb("system_push", &[PluginArg::from(body), PluginArg::from(x), PluginArg::from(y), PluginArg::from(z)]);
    }

    /// For good in this run. One that has ground to stand on stays.
    pub fn system_remove(&self, body: &str) {
        self.verb("system_remove", &[PluginArg::from(body)]);
    }

    /// Goes over to a scene that stands on another body of the star system. Actors with Persist come along where they are and as fast as they go, between the stars and not on the screen, so nothing jumps. The star system has to run at its normal speed.
    pub fn system_cross(&self, scene: &str) {
        self.verb("system_cross", &[PluginArg::from(scene)]);
    }

    /// How a star system goes: the seconds since it began, how fast it was asked to run and how fast it got to lately, whether it stands still and why, and the last thing that happened in it. Empty or 0 without one.
    pub fn system_number(&self, what: &str) -> Option<String> {
        self.verb_text("system_number", &[PluginArg::from(what)])
    }

    /// A body of the star system: kilograms, metres, watts, degrees Celsius over all of its ground, metres from whoever asks to its surface, or how fast the two come nearer. Empty when it isn't there any more.
    pub fn body_number(&self, what: &str, body: &str) -> Option<String> {
        self.verb_text("body_number", &[PluginArg::from(what), PluginArg::from(body)])
    }

    /// Where the middle of a body of the star system is in this scene, in metres. It can be far outside of it.
    pub fn body_place(&self, axis: &str, body: &str) -> Option<f64> {
        self.verb_number("body_place", &[PluginArg::from(axis), PluginArg::from(body)])
    }

    /// How fast a body goes past this scene, in metres a second. Zero against it is what landing on it needs.
    pub fn body_speed(&self, axis: &str, body: &str) -> Option<f64> {
        self.verb_number("body_speed", &[PluginArg::from(axis), PluginArg::from(body)])
    }

    /// Starlight on level ground under an actor, in watts a square metre, or high over it on what faces the star. Or the share of it that gets past moons and planets: 1 in the open, 0 in a whole eclipse or at night. Or the share they keep off, which is 0 at night too.
    pub fn system_light(&self, what: &str, actor: &str) -> Option<f64> {
        self.verb_number("system_light", &[PluginArg::from(what), PluginArg::from(actor)])
    }

    /// Degrees Celsius at an actor's latitude, when the body it stands on has a climate. Empty without one.
    pub fn system_warmth(&self, actor: &str) -> Option<String> {
        self.verb_text("system_warmth", &[PluginArg::from(actor)])
    }
}
