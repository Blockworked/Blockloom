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
}
