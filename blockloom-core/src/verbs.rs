//! Block verbs declared once. A [`VerbSpec`] names a statement or reporter,
//! its typed arguments, its label and where the palette files it, and every
//! surface reads that one row: the VM and compiled logic (one generic
//! `Verb` instruction and the `Verb` reporter operator), scripts (the
//! `ACT_VERB`/`READ_VERB`/`TEXT_VERB` ABI verbs plus generated typed
//! methods), the shell and MCP (the vocabulary) and the palette (a
//! generated table in `Blocks.qml`). A new verb is one row here plus, for a
//! statement, the runtime system that acts on it.

use crate::sense;
use crate::value::{Evaluated, json_of};
use crate::vm::Effect;

/// What an argument holds. Coerced the same way by every scheduler.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ArgType {
    Number,
    Text,
    Bool,
    /// An actor by id or name; empty, `me` or `myself` is the running one.
    /// Resolved to an id against this frame's snapshot.
    Actor,
    /// One of the listed words, matched without case.
    Choice(&'static [&'static str]),
    /// Whatever the slot evaluated to.
    Any,
}

impl ArgType {
    /// The palette's slot type, as plugin block schemas spell it.
    pub fn schema_name(self) -> &'static str {
        match self {
            ArgType::Number => "number",
            ArgType::Text => "text",
            ArgType::Bool => "bool",
            ArgType::Actor => "actor",
            ArgType::Choice(_) => "choice",
            ArgType::Any => "any",
        }
    }
}

/// One argument of a verb.
#[derive(Debug, Clone, Copy)]
pub struct VerbArg {
    pub name: &'static str,
    pub ty: ArgType,
    /// The fresh block's value, as text (`"1"`, `"myself"`).
    pub default: &'static str,
}

/// What a reporter answers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Returns {
    Number,
    Text,
    Bool,
    /// Whatever the read found: a number, text or a switch.
    Any,
}

/// A reporter's answer from its coerced arguments, read off the published
/// snapshot as the asking actor. Plain data in, so the VM, compiled logic
/// and scripts land on the same answer.
pub type ReadFn = fn(me: &str, args: &[Evaluated]) -> Result<Evaluated, String>;

#[derive(Debug, Clone, Copy)]
pub enum Shape {
    /// A statement: queues `Effect::Verb`, which a runtime system acts on.
    Statement,
    Reporter {
        returns: Returns,
        read: ReadFn,
    },
}

/// One verb, declared once.
#[derive(Debug, Clone, Copy)]
pub struct VerbSpec {
    /// The stable id saved in documents and named by scripts (`set_property`).
    pub name: &'static str,
    /// The block's words with `{arg}` where each argument's slot goes.
    pub label: &'static str,
    /// The palette category id (`actors`, `interface`, ...).
    pub category: &'static str,
    /// The titled section inside it the block joins (made if missing).
    pub section: &'static str,
    /// One line for agents and the palette's details.
    pub purpose: &'static str,
    /// A Lucide icon name for the row.
    pub icon: &'static str,
    pub args: &'static [VerbArg],
    pub shape: Shape,
}

impl VerbSpec {
    pub fn is_reporter(&self) -> bool {
        matches!(self.shape, Shape::Reporter { .. })
    }
}

/// The wire `type` of the one statement every verb shares.
pub const INSTRUCTION: &str = "Verb";
/// The reporter operator every verb reporter shares; args are the verb's
/// name, then its slots.
pub const OPERATOR: &str = "Verb";

const ACTOR: VerbArg = VerbArg {
    name: "actor",
    ty: ArgType::Actor,
    default: "myself",
};

const SCREEN: VerbArg = VerbArg {
    name: "screen",
    ty: ArgType::Text,
    default: "pause",
};

const AXIS: VerbArg = VerbArg {
    name: "axis",
    ty: ArgType::Choice(&["x", "y", "z"]),
    default: "x",
};

const VR_PART: VerbArg = VerbArg {
    name: "part",
    ty: ArgType::Choice(&["head", "left hand", "right hand"]),
    default: "right hand",
};

const VR_HAND: VerbArg = HAND;

/// Which hand: my model's, or the player's in VR.
const HAND: VerbArg = VerbArg {
    name: "hand",
    ty: ArgType::Choice(&["left hand", "right hand"]),
    default: "right hand",
};

const VR_SETTING: VerbArg = VerbArg {
    name: "setting",
    ty: ArgType::Choice(crate::vr_player::SETTINGS),
    default: "vignette",
};

const fn number(name: &'static str, default: &'static str) -> VerbArg {
    VerbArg {
        name,
        ty: ArgType::Number,
        default,
    }
}

/// Every verb. Names are saved in documents and scripts: never rename one.
pub static VERBS: &[VerbSpec] = &[
    VerbSpec {
        name: "set_property",
        label: "set {property} of {actor} to {value}",
        category: "actors",
        section: "Components",
        purpose: "Writes one property of a component on an actor for the rest of the run, by its registry path (Light.intensity, Look.visual.color).",
        icon: "sliders-horizontal",
        args: &[
            VerbArg {
                name: "property",
                ty: ArgType::Text,
                default: "Light.intensity",
            },
            ACTOR,
            VerbArg {
                name: "value",
                ty: ArgType::Any,
                default: "800",
            },
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "set_surface",
        label: "set surface {property} to {value}",
        category: "world",
        section: "Sky and weather",
        purpose: "Sets the world's snow cover or surface wetness (0 to 1) for the rest of the run, over the director and volumes.",
        icon: "cloud",
        args: &[
            VerbArg {
                name: "property",
                ty: ArgType::Choice(&["snow", "wetness"]),
                default: "snow",
            },
            VerbArg {
                name: "value",
                ty: ArgType::Number,
                default: "1",
            },
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "set_bounce",
        label: "set live bounce of {actor} to {on}",
        category: "world",
        section: "Bounce light",
        purpose: "Turns an irradiance probe's live bounce light on or off for the rest of the run: on, it relights itself as lights and actors move; off, it goes back to its bake.",
        icon: "sun",
        args: &[
            ACTOR,
            VerbArg {
                name: "on",
                ty: ArgType::Bool,
                default: "true",
            },
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "set_bounce_strength",
        label: "set bounce strength of {actor} to {strength}",
        category: "world",
        section: "Bounce light",
        purpose: "Scales the light a probe gives back for the rest of the run: 1 as captured, 0 none, 2 twice as bright.",
        icon: "sun",
        args: &[
            ACTOR,
            VerbArg {
                name: "strength",
                ty: ArgType::Number,
                default: "1",
            },
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "set_bounce_quality",
        label: "set bounce quality of {actor} to {quality}",
        category: "world",
        section: "Bounce light",
        purpose: "How finely a live bounce probe sees the scene and how many rays it casts, for the rest of the run. Higher costs more time each frame.",
        icon: "sun",
        args: &[
            ACTOR,
            VerbArg {
                name: "quality",
                ty: ArgType::Choice(&["low", "medium", "high"]),
                default: "medium",
            },
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "play_layer",
        label: "play animation {clip} on layer {layer}",
        category: "looks",
        section: "Animation",
        purpose: "Plays a clip on one of my Animation component's bone layers over the state machine, fading in by the crossfade. A clip that plays once fades back out at its end.",
        icon: "layers",
        args: &[
            VerbArg {
                name: "clip",
                ty: ArgType::Text,
                default: "wave",
            },
            VerbArg {
                name: "layer",
                ty: ArgType::Text,
                default: "upper body",
            },
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "stop_layer",
        label: "stop animation layer {layer}",
        category: "looks",
        section: "Animation",
        purpose: "Fades one of my animation layers out by the crossfade, handing its bones back to the state machine.",
        icon: "layers",
        args: &[VerbArg {
            name: "layer",
            ty: ArgType::Text,
            default: "upper body",
        }],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "set_layer_weight",
        label: "set animation layer {layer} weight to {weight}",
        category: "looks",
        section: "Animation",
        purpose: "How much of its bones one of my animation layers takes from the state machine, 0 to 1, easing there by the crossfade.",
        icon: "layers",
        args: &[
            VerbArg {
                name: "layer",
                ty: ArgType::Text,
                default: "upper body",
            },
            VerbArg {
                name: "weight",
                ty: ArgType::Number,
                default: "0.5",
            },
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "look_at",
        label: "make me look at {target}",
        category: "looks",
        section: "Animation",
        purpose: "Turns my model's eyes and head toward another actor every frame, at its head when its own Animation component names one, as far as my look limits allow, until stop looking. The eyes get there first when my Animation component names them.",
        icon: "eye",
        args: &[VerbArg {
            name: "target",
            ty: ArgType::Actor,
            default: "Player",
        }],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "look_at_point",
        label: "make me look at x {x} y {y} z {z}",
        category: "looks",
        section: "Animation",
        purpose: "Turns my model's eyes and head toward a point in the world, as far as my look limits allow, until stop looking.",
        icon: "eye",
        args: &[
            VerbArg {
                name: "x",
                ty: ArgType::Number,
                default: "0",
            },
            VerbArg {
                name: "y",
                ty: ArgType::Number,
                default: "1.5",
            },
            VerbArg {
                name: "z",
                ty: ArgType::Number,
                default: "0",
            },
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "stop_looking",
        label: "stop looking",
        category: "looks",
        section: "Animation",
        purpose: "Hands my model's head and eyes back to the animation.",
        icon: "square",
        args: &[],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "put_in_hand",
        label: "put {prop} in my {hand}",
        category: "looks",
        section: "Animation",
        purpose: "Has my model carry an actor in one of the hands my Animation component names, following every move the hand makes. It sits at its Grabbable's grip point when it has one, else at its middle. It leaves whatever else held it.",
        icon: "hand",
        args: &[
            VerbArg {
                name: "prop",
                ty: ArgType::Actor,
                default: "Lantern",
            },
            HAND,
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "hold_onto",
        label: "hold onto {target} with my {hand}",
        category: "looks",
        section: "Animation",
        purpose: "Keeps one of my model's hands on an actor while either of us moves: a railing, a handle, the far end of a rifle in my other hand. It takes its Grabbable's grip point when it has one, else the nearest place on it, sliding along as I pass. It doesn't move me or the actor.",
        icon: "hand",
        args: &[
            VerbArg {
                name: "target",
                ty: ArgType::Actor,
                default: "Railing",
            },
            HAND,
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "let_go",
        label: "let go with my {hand}",
        category: "looks",
        section: "Animation",
        purpose: "Hands one or both of my model's arms back to the animation. A carried actor with a dynamic body falls, keeping the hand's speed.",
        icon: "hand",
        args: &[VerbArg {
            name: "hand",
            ty: ArgType::Choice(&["left hand", "right hand", "both hands"]),
            default: "both hands",
        }],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "in_hand",
        label: "actor in my {hand}",
        category: "looks",
        section: "Animation",
        purpose: "The id of the actor one of my model's hands carries or holds onto, or empty for none.",
        icon: "hand",
        args: &[HAND],
        shape: Shape::Reporter {
            returns: Returns::Text,
            read: read_in_hand,
        },
    },
    VerbSpec {
        name: "hand_gap",
        label: "how far my {hand} is from its hold",
        category: "looks",
        section: "Animation",
        purpose: "How far, in metres, my arm falls short of what that hand holds onto: 0 while it reaches or holds nothing. Let go or step closer when it grows.",
        icon: "ruler",
        args: &[HAND],
        shape: Shape::Reporter {
            returns: Returns::Number,
            read: read_hand_gap,
        },
    },
    VerbSpec {
        name: "wag_tail",
        label: "wag my tail at {amount}",
        category: "looks",
        section: "Animation",
        purpose: "Sets how hard my model's tail wags, from 0 (it hangs and only trails my turns) to 1, easing into it. My Animation component's IK names the tail.",
        icon: "waves",
        args: &[VerbArg {
            name: "amount",
            ty: ArgType::Number,
            default: "1",
        }],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "pass_test",
        label: "pass test",
        category: "events",
        section: "Testing",
        purpose: "Ends the running playmode test as passed. Outside a test run it does nothing.",
        icon: "circle-check",
        args: &[],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "fail_test",
        label: "fail test {reason}",
        category: "events",
        section: "Testing",
        purpose: "Ends the running playmode test as failed, giving the reason. Outside a test run it does nothing.",
        icon: "circle-x",
        args: &[VerbArg {
            name: "reason",
            ty: ArgType::Text,
            default: "",
        }],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "expect",
        label: "expect {condition} else fail with {message}",
        category: "events",
        section: "Testing",
        purpose: "Fails the running playmode test with message when condition is false, and carries on when it is true.",
        icon: "flask-conical",
        args: &[
            VerbArg {
                name: "condition",
                ty: ArgType::Bool,
                default: "true",
            },
            VerbArg {
                name: "message",
                ty: ArgType::Text,
                default: "",
            },
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "go_limp",
        label: "go limp",
        category: "looks",
        section: "Animation",
        purpose: "Hands my model's ragdoll bones to physics, keeping how fast I was moving, until get up. My own body stops colliding meanwhile.",
        icon: "user",
        args: &[],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "get_up",
        label: "get up",
        category: "looks",
        section: "Animation",
        purpose: "Ends my ragdoll where it lies: my body comes back there and the animation blends back in over the ragdoll's get up time.",
        icon: "user",
        args: &[],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "property",
        label: "{property} of {actor}",
        category: "actors",
        section: "Components",
        purpose: "Reads one property of a component on an actor by its registry path, as the run has it now.",
        icon: "sliders-horizontal",
        args: &[
            VerbArg {
                name: "property",
                ty: ArgType::Text,
                default: "Light.intensity",
            },
            ACTOR,
        ],
        shape: Shape::Reporter {
            returns: Returns::Any,
            read: read_property,
        },
    },
    VerbSpec {
        name: "screen_open",
        label: "is screen {screen} open?",
        category: "interface",
        section: "Screens",
        purpose: "Whether a screen the scene or game lists is open, by its file name without the extension or its path.",
        icon: "app-window",
        args: &[VerbArg {
            name: "screen",
            ty: ArgType::Text,
            default: "pause",
        }],
        shape: Shape::Reporter {
            returns: Returns::Bool,
            read: read_screen_open,
        },
    },
    VerbSpec {
        name: "place_screen",
        label: "put screen {screen} on {place} at x {x} y {y} z {z}",
        category: "interface",
        section: "Screens",
        purpose: "Moves a screen onto a panel in a 3D world: at a world position, or that many metres from a headset player's head or hand (z -1 is a metre ahead). window puts it back flat over the game. Without a headset, head and hand screens show flat.",
        icon: "panels-top-left",
        args: &[
            SCREEN,
            VerbArg {
                name: "place",
                ty: ArgType::Choice(&["world", "head", "left hand", "right hand", "window"]),
                default: "world",
            },
            number("x", "0"),
            number("y", "1.5"),
            number("z", "0"),
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "attach_screen",
        label: "put screen {screen} on actor {actor} at x {x} y {y} z {z}",
        category: "interface",
        section: "Screens",
        purpose: "Moves a screen onto a panel that rides an actor, that many metres from its middle, moving and turning with it.",
        icon: "panels-top-left",
        args: &[
            SCREEN,
            ACTOR,
            number("x", "0"),
            number("y", "1"),
            number("z", "0"),
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "turn_screen",
        label: "turn screen {screen} to x {x} y {y} z {z}",
        category: "interface",
        section: "Screens",
        purpose: "Turns a screen that is on a panel, in degrees from what it is on. At 0 it reads from its +Z side.",
        icon: "rotate",
        args: &[SCREEN, number("x", "0"), number("y", "0"), number("z", "0")],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "size_screen",
        label: "make screen {screen} {width} metres wide",
        category: "interface",
        section: "Screens",
        purpose: "Sets how wide a screen's panel is in a 3D world. Its height follows its resolution.",
        icon: "maximize",
        args: &[SCREEN, number("width", "1")],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "vr_on",
        label: "playing in VR?",
        category: "events",
        section: "VR",
        purpose: "Whether a VR headset is showing the game.",
        icon: "eye",
        args: &[],
        shape: Shape::Reporter {
            returns: Returns::Bool,
            read: read_vr_on,
        },
    },
    VerbSpec {
        name: "vr_performance",
        label: "VR {reading}",
        category: "events",
        section: "VR",
        purpose: "A live reading from this headset. Refresh rate is the display speed, FPS counts game frames. Unavailable readings return zero.",
        icon: "gauge",
        args: &[VerbArg {
            name: "reading",
            ty: ArgType::Choice(&[
                "refresh Hz",
                "maximum Hz",
                "FPS",
                "CPU ms",
                "GPU ms",
                "dropped frames",
                "resolution scale",
            ]),
            default: "refresh Hz",
        }],
        shape: Shape::Reporter {
            returns: Returns::Number,
            read: read_vr_performance,
        },
    },
    VerbSpec {
        name: "vr_tracked",
        label: "is VR {part} tracked?",
        category: "events",
        section: "VR",
        purpose: "Whether the headset knows where the player's head or a controller is right now.",
        icon: "eye",
        args: &[VR_PART],
        shape: Shape::Reporter {
            returns: Returns::Bool,
            read: read_vr_tracked,
        },
    },
    VerbSpec {
        name: "vr_position",
        label: "{axis} of VR {part}",
        category: "events",
        section: "VR",
        purpose: "Where the player's head or a controller is in the world; its last known place while it isn't tracked, and 0 without a headset.",
        icon: "move-3d",
        args: &[AXIS, VR_PART],
        shape: Shape::Reporter {
            returns: Returns::Number,
            read: read_vr_position,
        },
    },
    VerbSpec {
        name: "vr_direction",
        label: "{axis} direction of VR {part}",
        category: "events",
        section: "VR",
        purpose: "Which way the player's head looks or a controller points, as a direction one long.",
        icon: "move-3d",
        args: &[AXIS, VR_PART],
        shape: Shape::Reporter {
            returns: Returns::Number,
            read: read_vr_direction,
        },
    },
    VerbSpec {
        name: "vr_rumble",
        label: "rumble VR {hand} at {strength} for {seconds} seconds",
        category: "events",
        section: "VR",
        purpose: "Rumbles one VR controller at strength 0-100. Does nothing without a headset.",
        icon: "vibrate",
        args: &[
            VerbArg {
                name: "hand",
                ty: ArgType::Choice(&["left hand", "right hand"]),
                default: "right hand",
            },
            number("strength", "50"),
            number("seconds", "0.2"),
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "vr_turn",
        label: "turn VR player {degrees} degrees",
        category: "events",
        section: "VR",
        purpose: "Turns a headset player on the spot, positive to the left. Turning in steps of 30 or so is easier on the stomach than turning smoothly.",
        icon: "rotate-ccw",
        args: &[number("degrees", "30")],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "vr_recenter",
        label: "recenter VR player",
        category: "events",
        section: "VR",
        purpose: "Puts a headset player back at the game's camera, facing its way, wherever they have moved in their room.",
        icon: "crosshair",
        args: &[],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "vr_set",
        label: "set VR player's {setting} to {value}",
        category: "events",
        section: "VR",
        purpose: "Changes how the VR player stands and how their sticks move them for the rest of the run, for a comfort menu: it goes over the VR player and VR stick movement components of any scene's actor. Switches take 1 for on and 0 for off; angles are degrees, lengths metres and the vignette 0 to 100. A stick setting does nothing without VR stick movement.",
        icon: "sliders-horizontal",
        args: &[VR_SETTING, number("value", "1")],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "vr_setting",
        label: "VR player's {setting}",
        category: "events",
        section: "VR",
        purpose: "How the VR player is set up now: a number, with 1 and 0 for a switch that is on or off. Stick settings are 0 without VR stick movement.",
        icon: "sliders-horizontal",
        args: &[VR_SETTING],
        shape: Shape::Reporter {
            returns: Returns::Number,
            read: read_vr_setting,
        },
    },
    VerbSpec {
        name: "vr_velocity",
        label: "{axis} speed of VR {part}",
        category: "events",
        section: "VR",
        purpose: "How fast the player is moving their head or a controller themselves, metres a second along the world's axes. Walking, falling or climbing in the game isn't in it, so it can drive climbing, swinging arms or a push off a wall.",
        icon: "trending-up",
        args: &[AXIS, VR_PART],
        shape: Shape::Reporter {
            returns: Returns::Number,
            read: read_vr_velocity,
        },
    },
    VerbSpec {
        name: "vr_squeeze",
        label: "how far VR {hand} squeezes its {control}",
        category: "events",
        section: "VR",
        purpose: "How far a controller's grip or trigger is squeezed, 0 to 1. A bare hand's fist is the grip and its pinch the trigger.",
        icon: "hand",
        args: &[
            VR_HAND,
            VerbArg {
                name: "control",
                ty: ArgType::Choice(&["grip", "trigger"]),
                default: "grip",
            },
        ],
        shape: Shape::Reporter {
            returns: Returns::Number,
            read: read_vr_squeeze,
        },
    },
    VerbSpec {
        name: "vr_finger",
        label: "how far VR {hand} bends its {finger}",
        category: "events",
        section: "VR",
        purpose: "How far a hand's finger is bent, from 0 straight to 1 in a fist, for a glove or a hand that moves like the player's own. Bare hands are seen by the headset; around a controller the index finger follows the trigger and the others the grip.",
        icon: "hand",
        args: &[
            VR_HAND,
            VerbArg {
                name: "finger",
                ty: ArgType::Choice(FINGERS),
                default: "index",
            },
        ],
        shape: Shape::Reporter {
            returns: Returns::Number,
            read: read_vr_finger,
        },
    },
    VerbSpec {
        name: "vr_bare",
        label: "is VR {hand} without a controller?",
        category: "events",
        section: "VR",
        purpose: "Whether the headset sees the player's bare hand instead of a controller. A fist works as the grip and a pinch as the trigger, but there are no sticks or buttons, and nothing to rumble.",
        icon: "hand",
        args: &[VR_HAND],
        shape: Shape::Reporter {
            returns: Returns::Bool,
            read: read_vr_bare,
        },
    },
    VerbSpec {
        name: "vr_room",
        label: "does the VR player see their real room?",
        category: "events",
        section: "VR",
        purpose: "Whether the player sees the room they are in behind the game: the VR player's real room setting is on, and their headset can show it.",
        icon: "eye",
        args: &[],
        shape: Shape::Reporter {
            returns: Returns::Bool,
            read: read_vr_room,
        },
    },
    VerbSpec {
        name: "vr_aim_teleport",
        label: "aim VR teleport from {hand} up to {reach} metres",
        category: "events",
        section: "VR",
        purpose: "Starts aiming a teleport along a curve from a hand and shows it to the player, until it is made or stopped. VR stick movement does this by itself; this is for a game with controls of its own.",
        icon: "crosshair",
        args: &[VR_HAND, number("reach", "8")],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "vr_stop_aiming",
        label: "stop aiming VR teleport",
        category: "events",
        section: "VR",
        purpose: "Calls off the teleport being aimed.",
        icon: "x",
        args: &[],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "vr_teleport",
        label: "make the aimed VR teleport",
        category: "events",
        section: "VR",
        purpose: "Moves the VR player to where the teleport being aimed comes down, and stops aiming. Nowhere they can stand moves nobody.",
        icon: "zap",
        args: &[],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "vr_can_teleport",
        label: "does the aimed VR teleport land?",
        category: "events",
        section: "VR",
        purpose: "Whether the teleport being aimed comes down on ground the player can stand on.",
        icon: "crosshair",
        args: &[],
        shape: Shape::Reporter {
            returns: Returns::Bool,
            read: read_vr_can_teleport,
        },
    },
    VerbSpec {
        name: "vr_landing",
        label: "{axis} of the aimed VR teleport",
        category: "events",
        section: "VR",
        purpose: "Where the teleport being aimed comes down, for a game with rules of its own about where to; 0 while it lands nowhere.",
        icon: "move-3d",
        args: &[AXIS],
        shape: Shape::Reporter {
            returns: Returns::Number,
            read: read_vr_landing,
        },
    },
    VerbSpec {
        name: "vr_holding",
        label: "actor in VR {hand}",
        category: "events",
        section: "VR",
        purpose: "The id of the Grabbable actor a VR hand is holding, or empty for none.",
        icon: "hand",
        args: &[VR_HAND],
        shape: Shape::Reporter {
            returns: Returns::Text,
            read: read_vr_holding,
        },
    },
    VerbSpec {
        name: "vr_held",
        label: "is {actor} held in VR?",
        category: "events",
        section: "VR",
        purpose: "Whether either VR hand is holding the actor.",
        icon: "hand",
        args: &[ACTOR],
        shape: Shape::Reporter {
            returns: Returns::Bool,
            read: read_vr_held,
        },
    },
    VerbSpec {
        name: "vr_holder",
        label: "VR hand holding {actor}",
        category: "events",
        section: "VR",
        purpose: "Which VR hand holds the actor, `left hand` or `right hand`, or empty for neither: put it in another VR block's hand so a tool answers the trigger of the hand it is in.",
        icon: "hand",
        args: &[ACTOR],
        shape: Shape::Reporter {
            returns: Returns::Text,
            read: read_vr_holder,
        },
    },
    VerbSpec {
        name: "vr_grab",
        label: "make VR {hand} grab {actor}",
        category: "events",
        section: "VR",
        purpose: "Puts a Grabbable actor in a VR hand, wherever it is, as if the hand had closed on it: at its grip point when it snaps, otherwise where it stands. The hand holds it until the grip opens, and nobody else's does any more. Does nothing without a headset.",
        icon: "hand",
        args: &[VR_HAND, ACTOR],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "vr_reachable",
        label: "actor VR {hand} can grab",
        category: "events",
        section: "VR",
        purpose: "The id of the Grabbable actor a VR hand would pick up if it closed now, by touch or from afar, or empty for none.",
        icon: "hand",
        args: &[VR_HAND],
        shape: Shape::Reporter {
            returns: Returns::Text,
            read: read_vr_reachable,
        },
    },
    VerbSpec {
        name: "vr_call",
        label: "make VR {hand} call {actor}",
        category: "events",
        section: "VR",
        purpose: "Has a Grabbable actor fly to a VR hand from wherever it is, colliding on the way. The hand catches it by closing its grip; it falls when it can't get there or nobody catches it. For calling things with a flick, a word or a button.",
        icon: "hand",
        args: &[VR_HAND, ACTOR],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "vr_drop",
        label: "make VR {hand} let go",
        category: "events",
        section: "VR",
        purpose: "Makes a VR hand drop what it holds, moving at the hand's speed. It can't pick anything up again until its grip opens.",
        icon: "hand",
        args: &[VR_HAND],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "host_lan",
        label: "open game to LAN",
        category: "events",
        section: "Players",
        purpose: "Opens this run to LAN guests on the port in Project settings, up to its guest limit; each guest plays the next player. Needs multiplayer on in Project settings.",
        icon: "wifi",
        args: &[],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "close_lan",
        label: "close LAN game",
        category: "events",
        section: "Players",
        purpose: "Closes this run to LAN guests. They go back to their own game; the run carries on.",
        icon: "wifi-off",
        args: &[],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "join_lan",
        label: "join LAN game {game}",
        category: "events",
        section: "Players",
        purpose: "Leaves this run and joins a LAN game of the same build as the next player: a number from the games found (1 is the first), a game's name, or an invite.",
        icon: "log-in",
        args: &[VerbArg {
            name: "game",
            ty: ArgType::Text,
            default: "1",
        }],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "lan_game_count",
        label: "LAN games found",
        category: "events",
        section: "Players",
        purpose: "How many LAN games of this build are announcing themselves nearby. Hosts announce when Project settings say so.",
        icon: "search",
        args: &[],
        shape: Shape::Reporter {
            returns: Returns::Number,
            read: read_lan_game_count,
        },
    },
    VerbSpec {
        name: "lan_game_name",
        label: "name of LAN game {index}",
        category: "events",
        section: "Players",
        purpose: "The name of one LAN game found, 1 for the first; empty past the end.",
        icon: "search",
        args: &[VerbArg {
            name: "index",
            ty: ArgType::Number,
            default: "1",
        }],
        shape: Shape::Reporter {
            returns: Returns::Text,
            read: read_lan_game_name,
        },
    },
    VerbSpec {
        name: "hosting_lan",
        label: "hosting LAN game?",
        category: "events",
        section: "Players",
        purpose: "Whether this run is open to LAN guests.",
        icon: "wifi",
        args: &[],
        shape: Shape::Reporter {
            returns: Returns::Bool,
            read: read_hosting_lan,
        },
    },
];

/// The verb called `name`.
pub fn find(name: &str) -> Option<&'static VerbSpec> {
    VERBS.iter().find(|verb| verb.name == name)
}

/// The actor an `Actor` argument names, as an id: the running actor for an
/// empty name, `me` or `myself`, else an id or name from this frame.
pub fn resolve_actor(me: &str, named: &str) -> Result<String, String> {
    let named = named.trim();
    if named.is_empty() || named.eq_ignore_ascii_case("me") || named.eq_ignore_ascii_case("myself")
    {
        return Ok(me.to_string());
    }
    sense::read(|sensors| sensors.find_id(named).map(str::to_string))
        .ok_or_else(|| format!("there is no actor called \"{named}\""))
}

/// Checks and coerces a verb's arguments: one per declared argument, a
/// missing one taking its default. Actors come back as ids.
pub fn coerce(spec: &VerbSpec, me: &str, args: &[Evaluated]) -> Result<Vec<Evaluated>, String> {
    if args.len() > spec.args.len() {
        return Err(format!(
            "{} takes {} values, not {}",
            spec.name,
            spec.args.len(),
            args.len()
        ));
    }
    let mut out = Vec::with_capacity(spec.args.len());
    for (i, arg) in spec.args.iter().enumerate() {
        let given = args
            .get(i)
            .cloned()
            .unwrap_or_else(|| Evaluated::Text(arg.default.to_string()));
        let value = match arg.ty {
            ArgType::Number => Evaluated::Number(
                given
                    .as_number()
                    .map_err(|e| format!("{} of {}: {e}", arg.name, spec.name))?,
            ),
            ArgType::Text => Evaluated::Text(given.as_text()),
            ArgType::Bool => Evaluated::Bool(given.as_bool()),
            ArgType::Actor => Evaluated::Text(resolve_actor(me, &given.as_text())?),
            ArgType::Choice(options) => {
                let text = given.as_text();
                let found = options
                    .iter()
                    .find(|option| option.eq_ignore_ascii_case(text.trim()))
                    .ok_or_else(|| {
                        format!(
                            "{} of {} is one of {}, not \"{text}\"",
                            arg.name,
                            spec.name,
                            options.join(", ")
                        )
                    })?;
                Evaluated::Text(found.to_string())
            }
            ArgType::Any => given,
        };
        out.push(value);
    }
    Ok(out)
}

/// What a statement verb queues when `me` runs it: `Effect::Verb` with the
/// coerced arguments, or the reason it can't run as an error.
pub fn effect(me: &str, name: &str, args: &[Evaluated]) -> Effect {
    let checked = match find(name) {
        Some(spec) if !spec.is_reporter() => coerce(spec, me, args),
        Some(_) => Err(format!(
            "{name} is a reporter, not a block that does something"
        )),
        None => Err(format!("there is no block called \"{name}\"")),
    };
    match checked {
        Ok(args) => Effect::Verb {
            actor: me.to_string(),
            verb: name.to_string(),
            args: args.iter().map(json_of).collect(),
        },
        Err(message) => Effect::Error {
            actor: me.to_string(),
            message,
        },
    }
}

/// A reporter verb's answer for the running actor.
pub fn read(name: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let spec = find(name).ok_or_else(|| format!("there is no reporter called \"{name}\""))?;
    let Shape::Reporter { read, .. } = spec.shape else {
        return Err(format!("{name} is a block, not a reporter"));
    };
    let me = sense::current_actor().unwrap_or_default();
    let args = coerce(spec, &me, args)?;
    read(&me, &args)
}

/// A statement's arguments as `Effect::Verb` carries them, read back.
pub fn args_of(args: &[serde_json::Value]) -> Vec<Evaluated> {
    args.iter()
        .map(|arg| crate::value::typed_from_json(arg).unwrap_or(Evaluated::Text(String::new())))
        .collect()
}

/// Splits `Light.intensity` into the component and the path inside it.
pub fn split_property(property: &str) -> Result<(&str, &str), String> {
    let property = property.trim();
    let (component, path) = property.split_once('.').unwrap_or((property, ""));
    if component.is_empty() {
        return Err("name a component and a property, like Light.intensity".into());
    }
    Ok((component, path))
}

fn read_property(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let property = args[0].as_text();
    let actor = args[1].as_text();
    let (component, path) = split_property(&property)?;
    sense::read(|sensors| {
        let spec = sensors
            .actors
            .get(&actor)
            .and_then(|a| a.spec.as_ref())
            .ok_or_else(|| format!("{actor}'s components aren't known yet"))?;
        let found = spec
            .json(component)
            .ok_or_else(|| format!("{actor} has no {component}"))?;
        let path = crate::registry::resolve_path_in(found, path);
        match crate::registry::value_at(found, &path)? {
            serde_json::Value::Null => Err(format!("{property} is empty")),
            other => crate::value::evaluated_from_json(other),
        }
    })
}

fn read_screen_open(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let screen = args[0].as_text();
    let screen = screen.trim();
    sense::read(|sensors| {
        sensors
            .screens
            .iter()
            .find(|(path, _)| {
                path == screen || crate::ui_layers::screen_name(path).eq_ignore_ascii_case(screen)
            })
            .map(|(_, open)| Evaluated::Bool(*open))
    })
    .ok_or_else(|| format!("no screen called \"{screen}\" is listed"))
}

/// The headset of the player an actor's blocks mean.
fn vr_of(me: &str) -> sense::VrSense {
    sense::vr(crate::vr_player::seat_of(me))
}

fn read_vr_on(me: &str, _: &[Evaluated]) -> Result<Evaluated, String> {
    Ok(Evaluated::Bool(vr_of(me).on))
}

fn vr_part(me: &str, part: &Evaluated) -> sense::VrPoseSense {
    let vr = vr_of(me);
    match part.as_text().as_str() {
        "head" => vr.head,
        "left hand" => vr.left,
        _ => vr.right,
    }
}

fn along(axis: &Evaluated, of: [f32; 3]) -> Evaluated {
    let i = ["x", "y", "z"]
        .iter()
        .position(|name| *name == axis.as_text())
        .unwrap_or(0);
    Evaluated::Number(f64::from(of[i]))
}

fn read_vr_tracked(me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    Ok(Evaluated::Bool(vr_part(me, &args[0]).tracked))
}

fn read_vr_position(me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    Ok(along(&args[0], vr_part(me, &args[1]).position))
}

fn read_vr_direction(me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    Ok(along(&args[0], vr_part(me, &args[1]).forward))
}

fn read_vr_velocity(me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    Ok(along(&args[0], vr_part(me, &args[1]).velocity))
}

fn read_vr_squeeze(me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let hand = vr_part(me, &args[0]);
    let far = if args[1].as_text() == "trigger" {
        hand.trigger
    } else {
        hand.grip
    };
    Ok(Evaluated::Number(f64::from(far)))
}

const FINGERS: &[&str] = &["thumb", "index", "middle", "ring", "little"];

fn read_vr_finger(me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let finger = args[1].as_text();
    let which = FINGERS.iter().position(|name| *name == finger).unwrap_or(1);
    let far = vr_part(me, &args[0]).fingers[which];
    Ok(Evaluated::Number(f64::from(far)))
}

fn read_vr_bare(me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    Ok(Evaluated::Bool(vr_part(me, &args[0]).bare))
}

fn read_vr_room(me: &str, _: &[Evaluated]) -> Result<Evaluated, String> {
    Ok(Evaluated::Bool(vr_of(me).room))
}

fn read_vr_performance(_: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let vr = sense::read(|s| s.performance.vr);
    let value = match args[0].as_text().as_str() {
        "refresh Hz" => f64::from(vr.refresh_hz),
        "maximum Hz" => f64::from(vr.max_hz),
        "FPS" => f64::from(vr.fps),
        "CPU ms" => f64::from(vr.cpu_ms),
        "GPU ms" => f64::from(vr.gpu_ms),
        "dropped frames" => f64::from(vr.dropped_frames),
        "resolution scale" => f64::from(vr.scale),
        _ => 0.0,
    };
    Ok(Evaluated::Number(value))
}

fn read_vr_can_teleport(me: &str, _: &[Evaluated]) -> Result<Evaluated, String> {
    Ok(Evaluated::Bool(
        crate::vr_player::landing(crate::vr_player::seat_of(me)).is_some(),
    ))
}

fn read_vr_landing(me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let at = crate::vr_player::landing(crate::vr_player::seat_of(me)).unwrap_or_default();
    Ok(along(&args[0], at))
}

fn read_vr_setting(me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    Ok(Evaluated::Number(crate::vr_player::setting(
        crate::vr_player::seat_of(me),
        &args[0].as_text(),
    )))
}

/// The hand of the player whose blocks these are.
fn whose(me: &str, hand: &Evaluated) -> crate::grab::Whose {
    let hand = crate::grab::Hand::parse(&hand.as_text());
    (crate::vr_player::seat_of(me), hand)
}

fn read_vr_reachable(me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    Ok(Evaluated::Text(crate::grab::reachable(whose(me, &args[0]))))
}

fn read_vr_holding(me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    Ok(Evaluated::Text(crate::grab::held(whose(me, &args[0]))))
}

fn read_in_hand(me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let hand = crate::grab::Hand::parse(&args[0].as_text());
    let held = crate::limb::in_hand(me, hand);
    Ok(Evaluated::Text(
        held.map(|held| held.target).unwrap_or_default(),
    ))
}

fn read_hand_gap(me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let hand = crate::grab::Hand::parse(&args[0].as_text());
    let gap = crate::limb::in_hand(me, hand).map_or(0.0, |held| held.gap);
    Ok(Evaluated::Number(f64::from(gap)))
}

fn read_vr_held(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    Ok(Evaluated::Bool(
        crate::grab::holder(&args[0].as_text()).is_some(),
    ))
}

fn read_vr_holder(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let holder = crate::grab::holder(&args[0].as_text());
    Ok(Evaluated::Text(
        holder.map_or("", |(_, hand)| hand.name()).to_owned(),
    ))
}

fn read_lan_game_count(_me: &str, _: &[Evaluated]) -> Result<Evaluated, String> {
    Ok(Evaluated::Number(
        sense::read(|sensors| sensors.lan_games.len()) as f64,
    ))
}

fn read_lan_game_name(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let index = args[0].as_number()?;
    Ok(Evaluated::Text(sense::read(|sensors| {
        (index >= 1.0)
            .then(|| sensors.lan_games.get(index as usize - 1).cloned())
            .flatten()
            .unwrap_or_default()
    })))
}

fn read_hosting_lan(_me: &str, _: &[Evaluated]) -> Result<Evaluated, String> {
    Ok(Evaluated::Bool(sense::read(|sensors| sensors.lan_hosting)))
}

// ─── Generated surfaces ─────────────────────────────────────────────────────

/// The verbs as the shell, MCP and the palette read them: plugin block
/// schemas' shape, so the palette draws both with the same code.
pub fn to_json() -> serde_json::Value {
    serde_json::Value::Array(VERBS.iter().map(verb_json).collect())
}

fn verb_json(verb: &VerbSpec) -> serde_json::Value {
    let slots: Vec<_> = verb
        .args
        .iter()
        .map(|arg| {
            let mut slot = serde_json::json!({
                "name": arg.name,
                "type": arg.ty.schema_name(),
                "default": default_json(arg),
            });
            if let ArgType::Choice(options) = arg.ty {
                slot["options"] = serde_json::json!(options);
            }
            slot
        })
        .collect();
    let mut out = serde_json::json!({
        "type_id": verb.name,
        "kind": if verb.is_reporter() { "reporter" } else { "statement" },
        "label": verb.label,
        "category": verb.category,
        "section": verb.section,
        "purpose": verb.purpose,
        "icon": verb.icon,
        "slots": slots,
    });
    if let Shape::Reporter { returns, .. } = verb.shape {
        out["returns"] = serde_json::json!({ "type": match returns {
            Returns::Number => "number",
            Returns::Text => "text",
            Returns::Bool => "bool",
            Returns::Any => "any",
        }});
    }
    out
}

fn default_json(arg: &VerbArg) -> serde_json::Value {
    match arg.ty {
        ArgType::Number => arg
            .default
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map_or(serde_json::Value::Null, serde_json::Value::Number),
        ArgType::Bool => serde_json::Value::Bool(arg.default == "true"),
        _ => serde_json::Value::String(arg.default.to_string()),
    }
}

/// The table `Blocks.qml` carries between its generated markers.
pub fn render_qml(indent: &str) -> String {
    let mut out = String::from("[\n");
    for verb in VERBS {
        out.push_str(indent);
        out.push_str("    ");
        // Sorted, since another crate can switch on serde_json's preserve_order.
        let mut json = verb_json(verb);
        json.sort_all_objects();
        out.push_str(&json.to_string());
        out.push_str(",\n");
    }
    out.push_str(indent);
    out.push(']');
    out
}

/// A typed method per verb on a script's `Actor`, generated into
/// `script/verbs.rs` (`BLESS=1 cargo test -p blockloom-core --test verbs`).
pub fn render_prelude() -> String {
    let mut out = String::from(
        "// Generated from blockloom-core/src/verbs.rs; BLESS=1 cargo test -p blockloom-core --test verbs rewrites it.\n\
         // One typed method per block verb, over the generic `verb` calls.\n\n\
         impl Actor {\n",
    );
    for (i, verb) in VERBS.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let params: Vec<String> = verb
            .args
            .iter()
            .map(|arg| {
                let ty = match arg.ty {
                    ArgType::Number => "f64",
                    ArgType::Bool => "bool",
                    ArgType::Any => "impl Into<PluginArg>",
                    _ => "&str",
                };
                format!("{}: {ty}", arg.name)
            })
            .collect();
        let values: Vec<String> = verb
            .args
            .iter()
            .map(|arg| match arg.ty {
                ArgType::Any => format!("{}.into()", arg.name),
                _ => format!("PluginArg::from({})", arg.name),
            })
            .collect();
        let call = format!("&[{}]", values.join(", "));
        out.push_str(&format!("    /// {}\n", verb.purpose));
        let params = params.join(", ");
        let comma = if params.is_empty() { "" } else { ", " };
        match verb.shape {
            Shape::Statement => out.push_str(&format!(
                "    pub fn {}(&self{comma}{params}) {{\n        self.verb(\"{}\", {call});\n    }}\n",
                verb.name, verb.name
            )),
            Shape::Reporter { returns, .. } => {
                let (ty, body) = match returns {
                    Returns::Number => ("Option<f64>", format!("self.verb_number(\"{}\", {call})", verb.name)),
                    Returns::Bool => (
                        "Option<bool>",
                        format!("self.verb_number(\"{}\", {call}).map(|n| n != 0.0)", verb.name),
                    ),
                    Returns::Text | Returns::Any => {
                        ("Option<String>", format!("self.verb_text(\"{}\", {call})", verb.name))
                    }
                };
                out.push_str(&format!(
                    "    pub fn {}(&self{comma}{params}) -> {ty} {{\n        {body}\n    }}\n",
                    verb.name
                ));
            }
        }
    }
    out.push_str("}\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_labels_name_every_argument() {
        let mut seen = std::collections::HashSet::new();
        for verb in VERBS {
            assert!(seen.insert(verb.name), "{} is declared twice", verb.name);
            assert!(
                verb.name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
                "{} must be a snake_case name scripts can call",
                verb.name
            );
            for arg in verb.args {
                assert!(
                    verb.label.contains(&format!("{{{}}}", arg.name)),
                    "{}'s label doesn't place {}",
                    verb.name,
                    arg.name
                );
            }
        }
    }

    #[test]
    fn display_speed_and_rendered_frames_are_distinct() {
        let reading = |key: &str| read("vr_performance", &[Evaluated::Text(key.into())]);
        sense::publish(sense::Sensors::default());
        assert_eq!(reading("FPS"), Ok(Evaluated::Number(0.0)));
        let mut sensors = sense::Sensors::default();
        sensors.performance.vr = crate::quality::VrPerformance {
            refresh_hz: 120.0,
            max_hz: 144.0,
            fps: 93.0,
            cpu_ms: 3.0,
            gpu_ms: 9.0,
            scale: 0.5,
            dropped_frames: 17,
        };
        sense::publish(sensors);
        for (key, expected) in [
            ("refresh Hz", 120.0),
            ("maximum Hz", 144.0),
            ("fps", 93.0),
            ("CPU ms", 3.0),
            ("GPU ms", 9.0),
            ("resolution scale", 0.5),
            ("dropped frames", 17.0),
        ] {
            assert_eq!(reading(key), Ok(Evaluated::Number(expected)), "{key}");
        }
        sense::publish(sense::Sensors::default());
    }

    #[test]
    fn vr_reporters_read_the_headset_and_answer_flat_games_with_nothing() {
        let word = |text: &str| Evaluated::Text(text.into());
        sense::publish(sense::Sensors::default());
        assert_eq!(read("vr_on", &[]), Ok(Evaluated::Bool(false)));
        assert_eq!(
            read("vr_position", &[word("y"), word("head")]),
            Ok(Evaluated::Number(0.0))
        );
        sense::publish(sense::Sensors {
            vr: sense::VrSense {
                on: true,
                left: sense::VrPoseSense {
                    tracked: true,
                    position: [1.0, 2.0, 3.0],
                    forward: [0.0, 0.0, -1.0],
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        });
        assert_eq!(read("vr_on", &[]), Ok(Evaluated::Bool(true)));
        assert_eq!(
            read("vr_position", &[word("Y"), word("Left Hand")]),
            Ok(Evaluated::Number(2.0))
        );
        assert_eq!(
            read("vr_direction", &[word("z"), word("left hand")]),
            Ok(Evaluated::Number(-1.0))
        );
        assert_eq!(
            read("vr_tracked", &[word("right hand")]),
            Ok(Evaluated::Bool(false))
        );
        sense::publish(sense::Sensors::default());
    }

    #[test]
    fn missing_arguments_take_their_defaults_and_choices_are_checked() {
        static PICK: VerbSpec = VerbSpec {
            name: "pick",
            label: "pick {mode} {n}",
            category: "control",
            section: "",
            purpose: "test",
            icon: "",
            args: &[
                VerbArg {
                    name: "mode",
                    ty: ArgType::Choice(&["Fast", "Slow"]),
                    default: "Fast",
                },
                VerbArg {
                    name: "n",
                    ty: ArgType::Number,
                    default: "3",
                },
            ],
            shape: Shape::Statement,
        };
        let got = coerce(&PICK, "me", &[Evaluated::Text("slow".into())]).unwrap();
        assert_eq!(
            got,
            vec![Evaluated::Text("Slow".into()), Evaluated::Number(3.0)]
        );
        assert!(coerce(&PICK, "me", &[Evaluated::Text("medium".into())]).is_err());
        assert!(
            coerce(
                &PICK,
                "me",
                &[Evaluated::Text("Fast".into()), Evaluated::Text("x".into())]
            )
            .is_err()
        );
    }

    #[test]
    fn an_actor_argument_names_the_runner_by_default() {
        assert_eq!(resolve_actor("a1", "myself").unwrap(), "a1");
        assert_eq!(resolve_actor("a1", "").unwrap(), "a1");
        assert!(resolve_actor("a1", "Nobody").is_err());
    }

    #[test]
    fn a_reporter_can_not_be_queued_and_an_unknown_verb_errs() {
        assert!(matches!(effect("a", "property", &[]), Effect::Error { .. }));
        assert!(matches!(effect("a", "nope", &[]), Effect::Error { .. }));
        assert!(matches!(
            effect("a", "set_property", &[]),
            Effect::Verb { ref verb, ref args, .. } if verb == "set_property" && args.len() == 3
        ));
    }
}

#[cfg(test)]
mod cost {
    use super::*;

    /// What a generic `property of` read costs against a typed reporter
    /// (`my x position`). `cargo test -p blockloom-core --release --lib
    /// verbs::cost -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn property_read_cost() {
        crate::init();
        let mut components = crate::components::Components::default();
        components.insert(
            crate::registry::default_component("Light", crate::scene::Mode::ThreeD).unwrap(),
        );
        let mut actors = sense::IdMap::default();
        actors.insert(
            "a1".to_string(),
            sense::ActorSense {
                name: "Lamp".into(),
                spec: Some(std::sync::Arc::new(sense::ActorSpec::new(components))),
                ..Default::default()
            },
        );
        sense::publish(sense::Sensors {
            actors,
            ..Default::default()
        });
        let args = [
            Evaluated::Text("Light.intensity".into()),
            Evaluated::Text("myself".into()),
        ];
        let n = 20_000;
        let generic = sense::with_actor("a1", || {
            let start = std::time::Instant::now();
            for _ in 0..n {
                std::hint::black_box(read("property", &args).unwrap());
            }
            start.elapsed()
        });
        let typed = sense::with_actor("a1", || {
            let start = std::time::Instant::now();
            for _ in 0..n {
                std::hint::black_box(sense::with_me(|me| me.position[0]).unwrap());
            }
            start.elapsed()
        });
        println!(
            "property of: {:.0} ns, my x position: {:.0} ns",
            generic.as_nanos() as f64 / n as f64,
            typed.as_nanos() as f64 / n as f64
        );
    }
}
