//! What running a script asks the host to do. Every effect names the actor it
//! applies to by id, and carries already-evaluated numbers - the host never
//! evaluates a [`crate::value::Value`] itself.

use crate::animation::TweenEasing;
use crate::components::CameraView;
use crate::scene::{Axis, BodyKind};
use crate::sound::SoundBus;
use crate::ui::{UiElement, UiProp, UiTheme};
use crate::value::Evaluated;
use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(tag = "effect")]
pub enum Effect {
    /// Forward along the actor's own facing.
    Move {
        actor: String,
        steps: f32,
    },
    GoTo {
        actor: String,
        position: [f32; 3],
    },
    /// One step toward `target` along the navmesh, at `speed` units per
    /// second. The host resolves the path and moves at most one step.
    NavigateTo {
        actor: String,
        target: [f32; 3],
        speed: f32,
    },
    ChangePosition {
        actor: String,
        axis: Axis,
        by: f32,
    },
    /// Starts a slide to `target`; the host interpolates over `seconds` while
    /// the script sleeps for exactly as long. `easing` shapes the motion.
    Glide {
        actor: String,
        seconds: f32,
        target: [f32; 3],
        easing: TweenEasing,
    },
    /// Tweens the size towards `factor`, eased. The script sleeps like a glide.
    TweenScale {
        actor: String,
        factor: f32,
        seconds: f32,
        easing: TweenEasing,
    },
    /// Tweens one axis towards `degrees`, eased.
    TweenRotation {
        actor: String,
        axis: Axis,
        degrees: f32,
        seconds: f32,
        easing: TweenEasing,
    },
    /// Tweens the tint towards `color`, eased. No-op on an image actor.
    TweenColor {
        actor: String,
        color: String,
        seconds: f32,
        easing: TweenEasing,
    },
    /// Stops every tween on the actor where it stands: glides included.
    StopTweens {
        actor: String,
    },
    /// Plays the named flipbook clip at `speed`. Unknown names are an error.
    PlayAnimation {
        actor: String,
        clip: String,
        speed: f32,
    },
    /// Stops the animation player, keeping the frame it shows.
    StopAnimation {
        actor: String,
    },
    /// Retunes the playing clip's speed. 1 is as authored, 0 freezes.
    SetAnimationSpeed {
        actor: String,
        speed: f32,
    },
    /// A named trigger for the animation state machine, this tick only.
    FireAnimationTrigger {
        actor: String,
        name: String,
    },
    /// Shows `attachment` in a rig slot; empty hides it.
    SetRigSlot {
        actor: String,
        slot: String,
        attachment: String,
    },
    /// Tints a rig slot over its authored color.
    SetSlotTint {
        actor: String,
        slot: String,
        color: String,
    },
    /// Points a rig IK constraint at a spot relative to the actor.
    SetIkTarget {
        actor: String,
        constraint: String,
        x: f32,
        y: f32,
    },
    /// Changes one 2D sprite dial for the run.
    SetSpriteDial {
        actor: String,
        dial: crate::blocks::SpriteDial,
        value: f32,
    },
    Turn {
        actor: String,
        axis: Axis,
        degrees: f32,
    },
    SetRotation {
        actor: String,
        axis: Axis,
        degrees: f32,
    },
    PointTowards {
        actor: String,
        target: String,
    },
    SetScale {
        actor: String,
        factor: f32,
    },
    /// The camera's exposure in EV100 for the rest of the run. World-global,
    /// like gravity: no actor.
    SetRenderSetting {
        setting: crate::quality::Setting,
        value: String,
    },
    /// One dial of the 2D lit look for the rest of the run. World-global.
    SetLook2d {
        dial: crate::blocks::Look2dDial,
        value: String,
    },
    SetExposure {
        ev: f32,
    },
    /// The actor's light, in lumens.
    SetLightIntensity {
        actor: String,
        intensity: f32,
    },
    /// The actor's light color (`#RRGGBB`), for the rest of the run.
    SetLightColor {
        actor: String,
        color: String,
    },
    /// How strongly the actor's surface glows, times its emissive tint.
    SetEmissiveStrength {
        actor: String,
        strength: f32,
    },
    /// HDR output on or off for the rest of the run. World-global.
    SetHdrOutput {
        enabled: bool,
    },
    /// The display's peak brightness in nits for the rest of the run.
    SetPeakBrightness {
        nits: f32,
    },
    /// An environment volume on or off for the rest of the run. `volume` is
    /// whatever the block said - empty for `actor` itself, an id or a name -
    /// which the host resolves, the way it does a parent.
    SetVolumeEnabled {
        actor: String,
        volume: String,
        enabled: bool,
    },
    /// An environment volume's weight, 0-1, for the rest of the run.
    SetVolumeWeight {
        actor: String,
        volume: String,
        weight: f32,
    },
    /// Re-capture every light probe where it stands. Window-global.
    CaptureProbes,
    /// Metres the sun's shadows reach, for the rest of the run.
    SetShadowDistance {
        distance: f32,
    },
    /// Whether an actor's light casts shadows, for the rest of the run.
    SetLightShadows {
        actor: String,
        enabled: bool,
    },
    /// Ray-traced lighting on or off for the rest of the run. World-global.
    SetRayTracing {
        enabled: bool,
    },
    /// Most bounces a traced light path takes, for the rest of the run.
    SetGiBounces {
        bounces: f32,
    },
    /// Light samples per pixel when tracing, for the rest of the run.
    SetGiSamples {
        samples: f32,
    },
    /// Height fog's extinction per metre, for the rest of the run.
    SetFogDensity {
        density: f32,
    },
    /// The aurora's KP index, for the rest of the run.
    SetAurora {
        kp: f32,
    },
    /// A lightning strike landing at a point. Window-global.
    StrikeLightning {
        at: [f32; 3],
    },
    Fracture {
        actor: String,
    },
    Splash {
        at: [f32; 3],
        radius: f32,
        strength: f32,
    },
    PuffSmoke {
        at: [f32; 3],
        radius: f32,
        strength: f32,
    },
    SpawnDecal(crate::decals::Spawn),
    FadeDecals {
        at: [f32; 3],
        radius: f32,
        seconds: f32,
    },
    /// Strikes a minute the storm throws, for the rest of the run.
    SetLightningRate {
        rate: f32,
    },
    /// One of the wind's dials, for the rest of the run. Window-global.
    SetWind {
        property: crate::wind::WindProperty,
        value: f32,
    },
    /// A volumetric cloud dial, for the rest of the run. Window-global.
    SetClouds {
        property: crate::clouds::CloudProperty,
        value: f32,
    },
    /// The clock in hours, 0-24, for the rest of the run. Window-global.
    SetTimeOfDay {
        time: f32,
    },
    /// Moves the director's clock by hours, for the rest of the run.
    AdvanceTime {
        hours: f32,
    },
    /// Rain or snow intensity, 0-1, for the rest of the run. Window-global.
    SetPrecipitation {
        property: crate::director::PrecipitationKind,
        value: f32,
    },
    /// Blends the weather towards a preset over seconds. Window-global.
    BlendWeather {
        weather: String,
        seconds: f32,
    },
    /// Plays the named cutscene reel. Window-global, like a broadcast.
    PlayCutscene {
        cutscene: String,
    },
    /// Jumps the playing cutscene to its end marker. Window-global.
    SkipCutscene,
    /// Kicks the camera trauma 0-1 higher. Window-global.
    CameraShake {
        amount: f32,
    },
    /// Scales world time for the rest of the run. Window-global.
    SetTimeScale {
        scale: f32,
    },
    /// Freezes world strands for `frames` render frames. Window-global.
    Hitstop {
        frames: f32,
    },
    /// Shows the letterbox bars for a nonzero value. Window-global.
    SetLetterbox {
        on: f32,
    },
    /// Fades the screen to `black` or `white`, or clears it. Window-global.
    FadeScreen {
        color: String,
    },
    /// A water dial for the rest of the run: `actor`'s own water when it has
    /// some, every body's otherwise.
    SetWater {
        actor: String,
        property: crate::water::WaterProperty,
        value: f32,
    },
    /// Sets an actor's moisture, 0 dry to 1 full, by id: `set moisture of`.
    SetMoisture {
        actor: String,
        value: f32,
    },
    /// Paints one tilemap cell at a world point for the rest of the run
    /// (z only matters in 3D). `map` is as the block spelled it: empty for
    /// `actor` itself if it is a tilemap, else whichever map covers the
    /// point. `tile` -1 erases.
    PaintTile {
        actor: String,
        map: String,
        tile: i32,
        x: f32,
        y: f32,
        z: f32,
    },
    /// A parallax layer's scroll factor for the rest of the run. `layer`
    /// names the layer actor as the block spelled it.
    SetParallax {
        actor: String,
        layer: String,
        axis: crate::tilemap::ParallaxAxis,
        value: f32,
    },
    /// One cloud layer's dial, for the rest of the run. `layer` counts from
    /// 1 and is checked where it lands. Window-global.
    SetCloudLayer {
        layer: f32,
        property: crate::cloud_layers::CloudLayerProperty,
        value: f32,
    },
    /// Extra cloud drift, for the rest of the run. Window-global.
    SetCloudDrift {
        drift: [f32; 3],
    },
    SetBody {
        actor: String,
        body: BodyKind,
    },
    ApplyImpulse {
        actor: String,
        impulse: [f32; 3],
    },
    /// A force on the actor's body for one fixed step, read per `mode`. With
    /// `torque` the vector turns it instead (2D bodies use z only).
    AddForce {
        actor: String,
        mode: crate::physics::ForceMode,
        torque: bool,
        vector: [f32; 3],
    },
    /// A character controller statement (`move`, `simple move` or `set
    /// <property>`) that ran on the spot; `flags` is the move's collision
    /// flags with 8 added when it ended grounded.
    Controller {
        actor: String,
        op: String,
        vector: [f32; 3],
        flags: u32,
    },
    SetVelocity {
        actor: String,
        velocity: [f32; 3],
    },
    SetGravity {
        gravity: [f32; 3],
    },
    /// How heavy a unit of this actor's collider area or volume is - the dial
    /// between a balloon and a lead ball of the same size.
    SetDensity {
        actor: String,
        density: f32,
    },
    /// An explicit body mass, overriding whatever `density` would derive.
    SetMass {
        actor: String,
        mass: f32,
    },
    /// Whether the actor's collider pushes back or only senses overlap.
    SetTrigger {
        actor: String,
        trigger: bool,
    },
    /// Which layer the actor lives on, 1-8.
    SetCollisionLayer {
        actor: String,
        layer: u8,
    },
    /// Bitmask of the layers the actor pairs with.
    SetCollisionMask {
        actor: String,
        mask: u8,
    },
    BurstParticles {
        actor: String,
        count: u32,
    },
    SetEmitterDial {
        actor: String,
        dial: crate::blocks::EmitterDial,
        value: f32,
    },
    SetTrailEnabled {
        actor: String,
        enabled: bool,
    },
    SetEmitterPlaying {
        actor: String,
        playing: bool,
    },
    /// A speech bubble over the actor; an empty text clears it.
    Say {
        actor: String,
        text: String,
    },
    SetVisible {
        actor: String,
        visible: bool,
    },
    SetColor {
        actor: String,
        color: String,
    },
    /// Starts a voice for `sound` (a project-relative asset path, already
    /// evaluated). `volume` is a linear gain, `pitch` a speed factor, `loop_`
    /// whether it repeats. `at` is `None` for a global voice or the actor id
    /// a positional one follows - resolved by the VM, so the host never
    /// evaluates a `Value` itself.
    PlaySound {
        actor: String,
        sound: String,
        volume: f32,
        pitch: f32,
        loop_: bool,
        bus: SoundBus,
        at: Option<String>,
    },
    /// Stops the voices playing `sound`. Empty stops every voice at once.
    StopSound {
        actor: String,
        sound: String,
    },
    /// Stops only sounds following this actor. Empty selects all its files.
    StopEmitterSound {
        actor: String,
        sound: String,
    },
    /// Updates positional voices without restarting their playheads.
    RetuneEmitterSound {
        actor: String,
        sound: String,
        volume: f32,
        pitch: f32,
    },
    /// Changes the synchronized layer on the next beat.
    SetScoreIntensity {
        intensity: f32,
    },
    /// Retunes the live voices playing `sound`.
    SetSoundVolume {
        actor: String,
        sound: String,
        volume: f32,
    },
    /// Rebends the live voices playing `sound`.
    SetSoundPitch {
        actor: String,
        sound: String,
        pitch: f32,
    },
    /// Moves a whole mixing bus. Window-global, like gravity: no actor.
    SetBusVolume {
        bus: SoundBus,
        volume: f32,
    },
    /// Replaces the project's reverb with a named preset. Window-global.
    SetReverb {
        preset: String,
    },
    /// Whether a bus sinks while the camera is underwater. Window-global.
    SetUnderwaterMuffle {
        bus: SoundBus,
        enabled: bool,
    },
    /// Writes one field of one of the actor's custom components.
    SetComponentField {
        actor: String,
        component: String,
        field: String,
        value: Evaluated,
    },
    /// Switches the actor's camera component between first person, third
    /// person and plain follow.
    SetCameraView {
        actor: String,
        view: CameraView,
    },
    /// Tilts a first-person camera up or down, in degrees. Positive looks up.
    SetCameraPitch {
        actor: String,
        degrees: f32,
    },
    /// Sets the camera's vertical field of view, in degrees.
    SetCameraFov {
        actor: String,
        fov: f32,
    },
    /// Gives the actor a component mid-run, with whatever the project
    /// authored for it or that component's defaults.
    AttachComponent {
        actor: String,
        component: String,
    },
    /// Takes a component off the actor mid-run.
    DetachComponent {
        actor: String,
        component: String,
    },
    /// Hangs `actor` off `parent`, so the two move together. An empty
    /// `parent` takes it off whatever it was on. `parent` is whatever the
    /// block said - an id or a name - which the host resolves.
    SetParent {
        actor: String,
        parent: String,
    },
    /// A running copy of `of`, already registered with the scheduler under
    /// `clone`: the host's job is the entity. `actor` is whoever asked, so
    /// "the actor I just made" can answer.
    CreateClone {
        actor: String,
        clone: String,
        of: String,
    },
    /// A brand-new actor the document never had, at `position`.
    CreateActor {
        actor: String,
        id: String,
        name: String,
        position: [f32; 3],
    },
    /// An actor the host put together by itself, for the worlds that follow
    /// it. The host has it already.
    Arrive {
        made: Box<crate::project::Actor>,
    },
    /// Takes an actor out of the world for the rest of the run.
    DeleteActor {
        actor: String,
    },
    /// Loads another scene by name and continues the run there. `transition`
    /// is `none`, `fade`, `wipe` or `circle`. The strand that asked ends
    /// where it stands, like a `delete myself`.
    SwitchScene {
        actor: String,
        scene: String,
        transition: String,
    },
    /// Every script stopped, by a `stop all` block.
    Stopped,
    /// Grabs the pointer for first-person play, or frees it. Window-global,
    /// like gravity: no actor.
    SetMouseLocked {
        locked: bool,
    },
    /// A plugin block ran: the editor looks the block up in its plugin and
    /// runs the command. `args` follow the block's slot order.
    PluginCall {
        actor: String,
        plugin: String,
        block: String,
        args: Vec<serde_json::Value>,
    },
    /// A declared verb ran (`verbs::VERBS`): its arguments checked and
    /// coerced, an actor argument as an id. A runtime system acts on it.
    Verb {
        actor: String,
        verb: String,
        args: Vec<serde_json::Value>,
    },
    /// A physics query ran and its answer is filed under `actor`; the world
    /// has nothing to apply, so this only keeps the two schedulers honest.
    PhysicsQuery {
        actor: String,
        kind: String,
        hits: usize,
    },
    /// Rumbles connected gamepads. Window-global: no actor.
    RumbleGamepad {
        strength: f32,
        duration: f32,
    },
    /// Adds one binding to an action for the rest of the run.
    BindAction {
        actor: String,
        action: String,
        binding: String,
    },
    /// Forgets every binding an action has for the rest of the run.
    ClearActionBindings {
        actor: String,
        action: String,
    },
    /// Makes an interface element, or updates the one that id already names.
    /// Screen-space, so no actor - the block's owner is only ever who to
    /// blame in the log.
    ShowElement {
        element: UiElement,
    },
    /// Takes an element off the screen, children and all, without forgetting
    /// it. `all` hides everything and drops keyboard focus with it.
    HideElement {
        id: String,
        all: bool,
    },
    /// Forgets an element entirely, children and all.
    DeleteElement {
        id: String,
    },
    /// Shows or hides every widget of one of the scene's screens.
    SetScreenOpen {
        screen: String,
        open: bool,
    },
    SetUiProp {
        id: String,
        prop: UiProp,
        value: Evaluated,
    },
    /// Gives the keyboard to a text input, or takes it back when the id is
    /// empty or names something that can't hold it.
    SetFocus {
        id: String,
    },
    SetUiTheme {
        theme: UiTheme,
    },
    /// Freezes or thaws the world. Strands a UI event started carry on
    /// either way, which is what keeps a pause menu alive.
    SetPaused {
        paused: bool,
    },
    SaveVariable {
        actor: String,
        name: String,
        clear: bool,
    },
    /// Switches which save slot this run writes to, loading that slot's
    /// saved variables. Window-global: the actor is only who to blame.
    SwitchSaveSlot {
        actor: String,
        slot: String,
    },
    /// Deletes one save slot's file without touching the live run.
    DeleteSaveSlot {
        actor: String,
        slot: String,
    },
    /// Speaks the run's language for the rest of the run. Window-global.
    SetLanguage {
        actor: String,
        language: String,
    },
    /// A block couldn't be evaluated. The script carries on with a zero, and
    /// the editor shows this in its log.
    Error {
        actor: String,
        message: String,
    },
}
