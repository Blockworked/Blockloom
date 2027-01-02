//! Block verbs declared once. A [`VerbSpec`] names a statement or reporter,
//! its typed arguments, its label and where the palette files it, and every
//! surface reads that one row: the VM and compiled logic (one generic
//! `Verb` instruction and the `Verb` reporter operator), scripts (the
//! `ACT_VERB`/`READ_VERB`/`TEXT_VERB` ABI verbs plus generated typed
//! methods), the shell and MCP (the vocabulary) and the palette. A new verb is one row here plus, for a
//! statement, the runtime system that acts on it.

use crate::corridor::measure;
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
    /// A statement its strand waits on: from the next tick until the reporter
    /// verb `until`, which takes no arguments, reads true. Scripts don't
    /// wait: they ask `until` themselves.
    Waits {
        until: &'static str,
    },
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

const SPOT: VerbArg = VerbArg {
    name: "target",
    ty: ArgType::Actor,
    default: "Player",
};

const CORRIDOR: VerbArg = VerbArg {
    name: "corridor",
    ty: ArgType::Actor,
    default: "Road",
};

const MACHINE: VerbArg = VerbArg {
    name: "machine",
    ty: ArgType::Actor,
    default: "Machine",
};

const PART: VerbArg = VerbArg {
    name: "part",
    ty: ArgType::Text,
    default: "Door",
};

/// The planets' part of a palette (`crate::planet`).
const fn planets(
    name: &'static str,
    label: &'static str,
    purpose: &'static str,
    icon: &'static str,
    args: &'static [VerbArg],
    shape: Shape,
) -> VerbSpec {
    VerbSpec {
        name,
        label,
        category: "world",
        section: "Planets",
        purpose,
        icon,
        args,
        shape,
    }
}

/// The same for the star system that moves them (`crate::celestial`).
const fn system(
    name: &'static str,
    label: &'static str,
    purpose: &'static str,
    icon: &'static str,
    args: &'static [VerbArg],
    shape: Shape,
) -> VerbSpec {
    VerbSpec {
        section: "Star system",
        ..planets(name, label, purpose, icon, args, shape)
    }
}

const BODY: VerbArg = text("body", "Moon");

const fn reads(returns: Returns, read: ReadFn) -> Shape {
    Shape::Reporter { returns, read }
}

const fn text(name: &'static str, default: &'static str) -> VerbArg {
    VerbArg {
        name,
        ty: ArgType::Text,
        default,
    }
}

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
    VerbSpec {
        name: "place_on_corridor",
        label: "put {actor} on corridor {corridor} at {metres} m, line {line}, {up} m up",
        category: "motion",
        section: "Corridors",
        purpose: "Moves an actor to a place along a corridor and faces it along it. Line is a lane's name, or metres to the right of the middle. A lane that runs back counts from its own start. Call it each tick with a growing number to drive a cart.",
        icon: "route",
        args: &[
            ACTOR,
            CORRIDOR,
            number("metres", "0"),
            VerbArg {
                name: "line",
                ty: ArgType::Text,
                default: "0",
            },
            number("up", "0"),
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "corridor_length",
        label: "length of corridor {corridor}",
        category: "motion",
        section: "Corridors",
        purpose: "How many metres long a corridor is.",
        icon: "ruler",
        args: &[CORRIDOR],
        shape: Shape::Reporter {
            returns: Returns::Number,
            read: read_corridor_length,
        },
    },
    VerbSpec {
        name: "corridor_at",
        label: "{reading} of corridor {corridor} at {metres} m, line {line}",
        category: "motion",
        section: "Corridors",
        purpose: "Where a corridor is so many metres along: x, y or z, its heading in degrees, its slope in degrees (up is positive) or how many times as wide as its profile. Line is a lane's name, or metres to the right of the middle.",
        icon: "route",
        args: &[
            VerbArg {
                name: "reading",
                ty: ArgType::Choice(&["x", "y", "z", "heading", "slope", "width"]),
                default: "x",
            },
            CORRIDOR,
            number("metres", "0"),
            VerbArg {
                name: "line",
                ty: ArgType::Text,
                default: "0",
            },
        ],
        shape: Shape::Reporter {
            returns: Returns::Number,
            read: read_corridor_at,
        },
    },
    VerbSpec {
        name: "corridor_near",
        label: "{reading} {actor} is on corridor {corridor}",
        category: "motion",
        section: "Corridors",
        purpose: "Where an actor is beside a corridor: metres along it, metres right of the middle, metres above it, or metres away from its middle.",
        icon: "ruler",
        args: &[
            VerbArg {
                name: "reading",
                ty: ArgType::Choice(&[
                    "metres along",
                    "metres right",
                    "metres above",
                    "metres away",
                ]),
                default: "metres along",
            },
            ACTOR,
            CORRIDOR,
        ],
        shape: Shape::Reporter {
            returns: Returns::Number,
            read: read_corridor_near,
        },
    },
    VerbSpec {
        name: "corridor_route",
        label: "{reading} from {actor} to {target} by corridor",
        category: "motion",
        section: "Corridors",
        purpose: "The shortest way over corridors that are joined, from the one nearest an actor to the one nearest a target: metres in all (-1 when none leads there), the corridor to take now, how far along it to leave it, or the one after it. Only a join leads from one corridor to another, never a crossing.",
        icon: "waypoints",
        args: &[
            VerbArg {
                name: "reading",
                ty: ArgType::Choice(&["metres", "corridor now", "leave it at", "corridor next"]),
                default: "metres",
            },
            ACTOR,
            SPOT,
        ],
        shape: Shape::Reporter {
            returns: Returns::Any,
            read: read_corridor_route,
        },
    },
    VerbSpec {
        name: "approach",
        label: "approach {target} at speed {speed} until within {within}, for up to {seconds} seconds",
        category: "motion",
        section: "Approaching",
        purpose: "Walks me up to an actor along a path and waits until I am really there or it is clear I won't be: ask have I arrived at, or how my approach went, next. Counts where physics left me, so pushing at a closed door or standing on the floor above isn't arriving. It ends early when nowhere near enough can be walked to. My Brain's own moves wait meanwhile, unless its tree has a Go on with approach step.",
        icon: "footprints",
        args: &[
            SPOT,
            number("speed", "4"),
            number("within", "1"),
            number("seconds", "10"),
        ],
        shape: Shape::Waits {
            until: "approach_over",
        },
    },
    VerbSpec {
        name: "stop_approach",
        label: "stop my approach",
        category: "motion",
        section: "Approaching",
        purpose: "Calls off the walk an approach block started. It can no longer arrive.",
        icon: "square",
        args: &[],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "arrived_at",
        label: "have I arrived at {target}?",
        category: "motion",
        section: "Approaching",
        purpose: "Whether my latest approach was to that actor and I got there.",
        icon: "map-pin",
        args: &[SPOT],
        shape: Shape::Reporter {
            returns: Returns::Bool,
            read: read_arrived_at,
        },
    },
    VerbSpec {
        name: "approach_result",
        label: "how my approach went",
        category: "motion",
        section: "Approaching",
        purpose: "My latest approach: walking, arrived, no route (nowhere near enough can be walked to), timed out, target gone or stopped. Empty before the first.",
        icon: "map-pin",
        args: &[],
        shape: Shape::Reporter {
            returns: Returns::Text,
            read: read_approach_result,
        },
    },
    VerbSpec {
        name: "approach_over",
        label: "is my approach over?",
        category: "motion",
        section: "Approaching",
        purpose: "Whether I am not walking an approach right now, however the last one went.",
        icon: "map-pin",
        args: &[],
        shape: Shape::Reporter {
            returns: Returns::Bool,
            read: read_approach_over,
        },
    },
    VerbSpec {
        name: "route_state",
        label: "how the way of {actor} stands",
        category: "motion",
        section: "Finding a way",
        purpose: "How far a Pathfinder has come: planning, walking, waiting (for a deck or its turn), boarding, riding, leaving, crossing or arrived. No way is said only once every way out was seen. Unknown means ground that isn't loaded, or is moving, may hold one. Too far means it gave up looking. Resting means it isn't going anywhere.",
        icon: "route",
        args: &[ACTOR],
        shape: Shape::Reporter {
            returns: Returns::Text,
            read: read_route_state,
        },
    },
    VerbSpec {
        name: "route_arrival",
        label: "number of the latest arrival of {actor}",
        category: "motion",
        section: "Finding a way",
        purpose: "A Pathfinder gets a new number each time physics leaves it standing where it was going, and no two arrivals share one. Keep it in a variable to do something once for each. 0 before its first.",
        icon: "map-pin",
        args: &[ACTOR],
        shape: Shape::Reporter {
            returns: Returns::Number,
            read: read_route_arrival,
        },
    },
    VerbSpec {
        name: "deck_busy",
        label: "is anyone getting on or off at {actor}?",
        category: "motion",
        section: "Moving decks",
        purpose: "Whether a Pathfinder is walking onto or off a Moving deck right now, given the deck or one of its stops. Keep the deck still until this is no.",
        icon: "arrow-left-right",
        args: &[ACTOR],
        shape: Shape::Reporter {
            returns: Returns::Bool,
            read: read_deck_busy,
        },
    },
    VerbSpec {
        name: "deck_riders",
        label: "how many ride {actor}",
        category: "motion",
        section: "Moving decks",
        purpose: "How many Pathfinders are on a Moving deck or have been let on, given the deck or one of its stops.",
        icon: "users",
        args: &[ACTOR],
        shape: Shape::Reporter {
            returns: Returns::Number,
            read: read_deck_riders,
        },
    },
    VerbSpec {
        name: "stop_wanted",
        label: "does anyone want the deck at {actor}?",
        category: "motion",
        section: "Moving decks",
        purpose: "Whether a Pathfinder waits at a Deck stop, or rides towards it. Send the deck where this is yes.",
        icon: "bell",
        args: &[ACTOR],
        shape: Shape::Reporter {
            returns: Returns::Bool,
            read: read_stop_wanted,
        },
    },
    VerbSpec {
        name: "crossing_walker",
        label: "who is on the crossing {actor}",
        category: "motion",
        section: "Finding a way",
        purpose: "The id of a Pathfinder on a Crossing now, or empty. With more than one, the first by id.",
        icon: "user",
        args: &[ACTOR],
        shape: Shape::Reporter {
            returns: Returns::Text,
            read: read_crossing_walker,
        },
    },
    VerbSpec {
        name: "finish_crossing",
        label: "say {actor} is across its crossing",
        category: "motion",
        section: "Finding a way",
        purpose: "For a Crossing crossed by Action: once your blocks have moved the walker to the far end, this lets it walk on. If it isn't really there, it looks for another way.",
        icon: "check",
        args: &[ACTOR],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "brain_target",
        label: "who the Brain of {actor} is after",
        category: "actors",
        section: "Characters",
        purpose: "The id of the actor a Brain is after, or empty for nobody. A Brain that picks the nearest one it can see is after nobody while none is in sight.",
        icon: "eye",
        args: &[ACTOR],
        shape: Shape::Reporter {
            returns: Returns::Text,
            read: read_brain_target,
        },
    },
    VerbSpec {
        name: "brain_sees",
        label: "does the Brain of {actor} see its target?",
        category: "actors",
        section: "Characters",
        purpose: "Whether a Brain had its target in sight on the last tick: in range, in its field of view and with nothing solid between. Its tree needs a sight step.",
        icon: "eye",
        args: &[ACTOR],
        shape: Shape::Reporter {
            returns: Returns::Bool,
            read: read_brain_sees,
        },
    },
    VerbSpec {
        name: "last_seen",
        label: "{reading} of the last sighting by {actor}",
        category: "actors",
        section: "Characters",
        purpose: "Where a Brain last saw its target, or how many seconds ago that was: -1 seconds with nothing remembered. It stays the place it was seen, wherever the target went since. The Brain's memory setting says how long it lasts.",
        icon: "eye",
        args: &[
            VerbArg {
                name: "reading",
                ty: ArgType::Choice(&["x", "y", "z", "seconds"]),
                default: "seconds",
            },
            ACTOR,
        ],
        shape: Shape::Reporter {
            returns: Returns::Number,
            read: read_last_seen,
        },
    },
    VerbSpec {
        name: "forget_last_seen",
        label: "make {actor} forget its last sighting",
        category: "actors",
        section: "Characters",
        purpose: "Clears where a Brain last saw its target, so it gives up the search. It remembers again as soon as it sees one.",
        icon: "eye-off",
        args: &[ACTOR],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "claim_job",
        label: "ask for a {job} job with priority {priority}, waiting up to {seconds} seconds",
        category: "actors",
        section: "Jobs",
        purpose: "Asks for a free Job spot with this job and waits until I have one or time is up: job spot of myself is then its id, or empty. Only one actor has a spot at a time. The highest priority goes first, then whoever asked first; nobody is pushed off a spot. I let go of any other job I have.",
        icon: "hammer",
        args: &[
            VerbArg {
                name: "job",
                ty: ArgType::Text,
                default: "work",
            },
            number("priority", "0"),
            number("seconds", "10"),
        ],
        shape: Shape::Waits {
            until: "job_answered",
        },
    },
    VerbSpec {
        name: "release_job",
        label: "make {actor} let go of its job",
        category: "actors",
        section: "Jobs",
        purpose: "Gives up an actor's Job spot, or its place in the queue, without finishing. A finish that comes later from that turn doesn't count.",
        icon: "log-out",
        args: &[ACTOR],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "finish_job",
        label: "finish my job under claim {claim}",
        category: "actors",
        section: "Jobs",
        purpose: "Finishes the job I have and frees its spot, once: ask did my last finish count next. It counts only while the claim is still mine. Keep my claim in a variable when you start and give it here if something could take the job away meanwhile; empty is whatever claim I have now.",
        icon: "check",
        args: &[VerbArg {
            name: "claim",
            ty: ArgType::Text,
            default: "",
        }],
        shape: Shape::Waits {
            until: "job_answered",
        },
    },
    VerbSpec {
        name: "job_finished",
        label: "did my last finish count?",
        category: "actors",
        section: "Jobs",
        purpose: "Whether my latest finish my job was accepted. Give the reward only when it was.",
        icon: "check",
        args: &[],
        shape: Shape::Reporter {
            returns: Returns::Bool,
            read: read_job_finished,
        },
    },
    VerbSpec {
        name: "job_answered",
        label: "is my job request answered?",
        category: "actors",
        section: "Jobs",
        purpose: "Whether I am not waiting for a Job spot right now.",
        icon: "hammer",
        args: &[],
        shape: Shape::Reporter {
            returns: Returns::Bool,
            read: read_job_answered,
        },
    },
    VerbSpec {
        name: "job_spot",
        label: "job spot of {actor}",
        category: "actors",
        section: "Jobs",
        purpose: "The id of the Job spot an actor has right now, or empty. Approach it, or read where it is.",
        icon: "map-pin",
        args: &[ACTOR],
        shape: Shape::Reporter {
            returns: Returns::Text,
            read: read_job_spot,
        },
    },
    VerbSpec {
        name: "my_claim",
        label: "my job claim",
        category: "actors",
        section: "Jobs",
        purpose: "The claim I have my Job spot under, or empty. Each turn at a spot has its own.",
        icon: "hash",
        args: &[],
        shape: Shape::Reporter {
            returns: Returns::Text,
            read: read_my_claim,
        },
    },
    VerbSpec {
        name: "job_worker",
        label: "actor {role} at {spot}",
        category: "actors",
        section: "Jobs",
        purpose: "The id of the actor that has a Job spot now, or that last finished a job there, or empty.",
        icon: "user",
        args: &[
            VerbArg {
                name: "role",
                ty: ArgType::Choice(&["working", "who last finished"]),
                default: "working",
            },
            VerbArg {
                name: "spot",
                ty: ArgType::Actor,
                default: "myself",
            },
        ],
        shape: Shape::Reporter {
            returns: Returns::Text,
            read: read_job_worker,
        },
    },
    VerbSpec {
        name: "living_change",
        label: "change {resource} of {place} by {amount}",
        category: "world",
        section: "Living world",
        purpose: "Adds to or uses up a resource a region or somebody in the living world holds. Whole numbers. Taking more than there is changes nothing.",
        icon: "package-plus",
        args: &[
            VerbArg {
                name: "resource",
                ty: ArgType::Text,
                default: "grain",
            },
            VerbArg {
                name: "place",
                ty: ArgType::Text,
                default: "village",
            },
            VerbArg {
                name: "amount",
                ty: ArgType::Number,
                default: "1",
            },
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "living_move",
        label: "move {amount} {resource} from {from} to {to}",
        category: "world",
        section: "Living world",
        purpose: "Hands a resource over between a region and somebody in it, or between two people there. All of it or none.",
        icon: "arrow-left-right",
        args: &[
            VerbArg {
                name: "amount",
                ty: ArgType::Number,
                default: "1",
            },
            VerbArg {
                name: "resource",
                ty: ArgType::Text,
                default: "grain",
            },
            VerbArg {
                name: "from",
                ty: ArgType::Text,
                default: "village",
            },
            VerbArg {
                name: "to",
                ty: ArgType::Text,
                default: "me",
            },
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "living_send",
        label: "send {amount} {resource} from {from} to {to} with {carrier}",
        category: "world",
        section: "Living world",
        purpose: "Sends goods along a route to another region. They are on the road until they arrive, on screen or not.",
        icon: "truck",
        args: &[
            VerbArg {
                name: "amount",
                ty: ArgType::Number,
                default: "1",
            },
            VerbArg {
                name: "resource",
                ty: ArgType::Text,
                default: "grain",
            },
            VerbArg {
                name: "from",
                ty: ArgType::Text,
                default: "village",
            },
            VerbArg {
                name: "to",
                ty: ArgType::Text,
                default: "town",
            },
            VerbArg {
                name: "carrier",
                ty: ArgType::Text,
                default: "nobody",
            },
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "living_travel",
        label: "send {person} to {region}",
        category: "world",
        section: "Living world",
        purpose: "Somebody in the living world sets out along a route to another region.",
        icon: "footprints",
        args: &[
            VerbArg {
                name: "person",
                ty: ArgType::Text,
                default: "me",
            },
            VerbArg {
                name: "region",
                ty: ArgType::Text,
                default: "town",
            },
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "living_set",
        label: "set {field} of {place} to {value}",
        category: "world",
        section: "Living world",
        purpose: "Writes a field of a region or somebody in the living world: a whole number or words.",
        icon: "pencil",
        args: &[
            VerbArg {
                name: "field",
                ty: ArgType::Text,
                default: "mood",
            },
            VerbArg {
                name: "place",
                ty: ArgType::Text,
                default: "village",
            },
            VerbArg {
                name: "value",
                ty: ArgType::Any,
                default: "happy",
            },
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "living_signal",
        label: "signal {signal} in {region} about {person} after {ticks} ticks",
        category: "world",
        section: "Living world",
        purpose: "Sends a signal the living world's rules can wait for, now or later. It still comes when the region is far away or the game was closed.",
        icon: "bell-ring",
        args: &[
            VerbArg {
                name: "signal",
                ty: ArgType::Text,
                default: "festival",
            },
            VerbArg {
                name: "region",
                ty: ArgType::Text,
                default: "village",
            },
            VerbArg {
                name: "person",
                ty: ArgType::Text,
                default: "nobody",
            },
            VerbArg {
                name: "ticks",
                ty: ArgType::Number,
                default: "0",
            },
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "living_cancel",
        label: "call off {signal} in {region}",
        category: "world",
        section: "Living world",
        purpose: "Calls off every waiting signal of this name in a region.",
        icon: "bell-off",
        args: &[
            VerbArg {
                name: "signal",
                ty: ArgType::Text,
                default: "festival",
            },
            VerbArg {
                name: "region",
                ty: ArgType::Text,
                default: "village",
            },
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "living_route",
        label: "{state} the route {route}",
        category: "world",
        section: "Living world",
        purpose: "Opens or closes a route of the living world. Who gets to the end of a closed one waits there.",
        icon: "route",
        args: &[
            VerbArg {
                name: "state",
                ty: ArgType::Choice(&["open", "close"]),
                default: "close",
            },
            VerbArg {
                name: "route",
                ty: ArgType::Text,
                default: "road",
            },
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "living_hold",
        label: "hold {person} on the road for {ticks} ticks",
        category: "world",
        section: "Living world",
        purpose: "Stops a traveller of the living world where they are on the road, like one a player talks to or blocks. They go on by themselves after so many world ticks, or with 0 when they are let go. It holds near or far.",
        icon: "hand",
        args: &[
            VerbArg {
                name: "person",
                ty: ArgType::Text,
                default: "me",
            },
            VerbArg {
                name: "ticks",
                ty: ArgType::Number,
                default: "10",
            },
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "living_release",
        label: "let {person} go on",
        category: "world",
        section: "Living world",
        purpose: "Lets a held traveller of the living world go on from where they are.",
        icon: "footprints",
        args: &[VerbArg {
            name: "person",
            ty: ArgType::Text,
            default: "me",
        }],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "living_retire",
        label: "{person} is gone because {reason}",
        category: "world",
        section: "Living world",
        purpose: "Somebody in the living world is gone for good. What they held stays in their region.",
        icon: "user-x",
        args: &[
            VerbArg {
                name: "person",
                ty: ArgType::Text,
                default: "me",
            },
            VerbArg {
                name: "reason",
                ty: ArgType::Text,
                default: "",
            },
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "living_hurt",
        label: "hurt {creature}'s {part} by {amount}",
        category: "world",
        section: "Living world",
        purpose: "Hurts a creature of the living world. The creature can be its name or an actor of its body, which is then the part that is hit. Any is any part, or name a role such as foot. A part that gives way falls off with all that hangs on it.",
        icon: "bone",
        args: &[
            VerbArg {
                name: "creature",
                ty: ArgType::Text,
                default: "me",
            },
            VerbArg {
                name: "part",
                ty: ArgType::Text,
                default: "any",
            },
            VerbArg {
                name: "amount",
                ty: ArgType::Number,
                default: "5",
            },
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "living_ask",
        label: "ask the living world {steps} in {region} once {once}",
        category: "world",
        section: "Living world",
        purpose: "Runs any steps a rule could, as JSON, all or none. With a name in once it happens a single time in the world's life.",
        icon: "message-square-code",
        args: &[
            VerbArg {
                name: "steps",
                ty: ArgType::Text,
                default: "{\"do\": \"note\", \"text\": \"hello\"}",
            },
            VerbArg {
                name: "region",
                ty: ArgType::Text,
                default: "village",
            },
            VerbArg {
                name: "once",
                ty: ArgType::Text,
                default: "",
            },
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "checkpoint_command",
        label: "checkpoint room {command}",
        category: "world",
        section: "Checkpoint room",
        purpose: "Binds one key to one command in an offline checkpoint room.",
        icon: "git-branch",
        args: &[VerbArg {
            name: "command",
            ty: ArgType::Choice(crate::checkpoint_room::COMMANDS),
            default: "save",
        }],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "checkpoint_decision",
        label: "if the note shows {fact} then {yes} else {no}",
        category: "world",
        section: "Checkpoint room",
        purpose: "Chooses one local action using an imported observation. Without permission or a note, neither action runs.",
        icon: "git-branch",
        args: &[
            VerbArg {
                name: "fact",
                ty: ArgType::Choice(crate::checkpoint_room::FACTS),
                default: "bridge_intact",
            },
            VerbArg {
                name: "yes",
                ty: ArgType::Choice(crate::checkpoint_room::ACTIONS),
                default: "right",
            },
            VerbArg {
                name: "no",
                ty: ArgType::Choice(crate::checkpoint_room::ACTIONS),
                default: "left",
            },
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "checkpoint_reply",
        label: "if recorded {state} offer {choice} reply {answer}",
        category: "world",
        section: "Checkpoint room",
        purpose: "Offers a dialogue choice if an imported observation shows this actor in the chosen state. The key selects the reply without changing the actor.",
        icon: "message-square",
        args: &[
            VerbArg {
                name: "state",
                ty: ArgType::Choice(&["visible", "hidden"]),
                default: "visible",
            },
            VerbArg {
                name: "choice",
                ty: ArgType::Text,
                default: "I saw it",
            },
            VerbArg {
                name: "answer",
                ty: ArgType::Text,
                default: "I believe you.",
            },
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "living_save",
        label: "save the living world",
        category: "world",
        section: "Living world",
        purpose: "Writes the living world down as it is now. Only needed when the project saves it on request.",
        icon: "save",
        args: &[],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "living_restart",
        label: "start the living world over",
        category: "world",
        section: "Living world",
        purpose: "Begins the living world again from what the project says, in this save.",
        icon: "rotate-ccw",
        args: &[],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "living_stock",
        label: "{resource} of {place}",
        category: "world",
        section: "Living world",
        purpose: "How much of a resource a region or somebody in the living world has.",
        icon: "package",
        args: &[
            VerbArg {
                name: "resource",
                ty: ArgType::Text,
                default: "grain",
            },
            VerbArg {
                name: "place",
                ty: ArgType::Text,
                default: "village",
            },
        ],
        shape: Shape::Reporter {
            returns: Returns::Number,
            read: crate::living::sense::read_stock,
        },
    },
    VerbSpec {
        name: "living_field",
        label: "{field} of {place}",
        category: "world",
        section: "Living world",
        purpose: "A field of a region or somebody in the living world.",
        icon: "tag",
        args: &[
            VerbArg {
                name: "field",
                ty: ArgType::Text,
                default: "mood",
            },
            VerbArg {
                name: "place",
                ty: ArgType::Text,
                default: "village",
            },
        ],
        shape: Shape::Reporter {
            returns: Returns::Any,
            read: crate::living::sense::read_field,
        },
    },
    VerbSpec {
        name: "living_about",
        label: "{what} of {person}",
        category: "world",
        section: "Living world",
        purpose: "Where somebody in the living world is or is going, and who they are. Their region is empty while they travel.",
        icon: "user-search",
        args: &[
            VerbArg {
                name: "what",
                ty: ArgType::Choice(crate::living::sense::ABOUT),
                default: "region",
            },
            VerbArg {
                name: "person",
                ty: ArgType::Text,
                default: "me",
            },
        ],
        shape: Shape::Reporter {
            returns: Returns::Any,
            read: crate::living::sense::read_about,
        },
    },
    VerbSpec {
        name: "living_count",
        label: "number of {kind} in {region}",
        category: "world",
        section: "Living world",
        purpose: "How many of a kind are in a region of the living world right now. Any counts everybody.",
        icon: "users",
        args: &[
            VerbArg {
                name: "kind",
                ty: ArgType::Text,
                default: "any",
            },
            VerbArg {
                name: "region",
                ty: ArgType::Text,
                default: "village",
            },
        ],
        shape: Shape::Reporter {
            returns: Returns::Number,
            read: crate::living::sense::read_count,
        },
    },
    VerbSpec {
        name: "living_time",
        label: "living world {part}",
        category: "world",
        section: "Living world",
        purpose: "The living world's own time, and how far it is behind its clock.",
        icon: "clock",
        args: &[VerbArg {
            name: "part",
            ty: ArgType::Choice(crate::living::sense::TIMES),
            default: "day",
        }],
        shape: Shape::Reporter {
            returns: Returns::Number,
            read: crate::living::sense::read_time,
        },
    },
    VerbSpec {
        name: "living_who",
        label: "who {actor} is",
        category: "world",
        section: "Living world",
        purpose: "The living world's name for the person an actor stands in for, or nothing.",
        icon: "id-card",
        args: &[ACTOR],
        shape: Shape::Reporter {
            returns: Returns::Text,
            read: crate::living::sense::read_who,
        },
    },
    VerbSpec {
        name: "living_nearest",
        label: "nearest {kind} within {distance} of {actor}",
        category: "world",
        section: "Living world",
        purpose: "The actor of whoever of a kind stands nearest, or nothing when nobody does. Any is anybody of the living world.",
        icon: "locate",
        args: &[
            VerbArg {
                name: "kind",
                ty: ArgType::Text,
                default: "any",
            },
            VerbArg {
                name: "distance",
                ty: ArgType::Number,
                default: "5",
            },
            ACTOR,
        ],
        shape: Shape::Reporter {
            returns: Returns::Text,
            read: crate::living::sense::read_nearest,
        },
    },
    VerbSpec {
        name: "living_part",
        label: "{what} of the part {actor} is",
        category: "world",
        section: "Living world",
        purpose: "Which part of a creature's body an actor is, or nothing when it is none.",
        icon: "bone",
        args: &[
            VerbArg {
                name: "what",
                ty: ArgType::Choice(crate::living::sense::PARTS),
                default: "name",
            },
            ACTOR,
        ],
        shape: Shape::Reporter {
            returns: Returns::Text,
            read: crate::living::sense::read_part,
        },
    },
    VerbSpec {
        name: "living_actor",
        label: "actor of {person}",
        category: "world",
        section: "Living world",
        purpose: "The actor on screen standing in for somebody of the living world, or nothing while they are out of sight.",
        icon: "person-standing",
        args: &[VerbArg {
            name: "person",
            ty: ArgType::Text,
            default: "mara",
        }],
        shape: Shape::Reporter {
            returns: Returns::Text,
            read: crate::living::sense::read_actor,
        },
    },
    VerbSpec {
        name: "living_answer",
        label: "the living world's answer",
        category: "world",
        section: "Living world",
        purpose: "Why the last thing this actor asked of the living world didn't happen. Empty when it did.",
        icon: "message-circle-question",
        args: &[],
        shape: Shape::Reporter {
            returns: Returns::Text,
            read: crate::living::sense::read_answer,
        },
    },
    VerbSpec {
        name: "living_news",
        label: "{part} in the news",
        category: "world",
        section: "Living world",
        purpose: "Which region or person the message the living world just sent is about.",
        icon: "newspaper",
        args: &[VerbArg {
            name: "part",
            ty: ArgType::Choice(crate::living::sense::NEWS),
            default: "region",
        }],
        shape: Shape::Reporter {
            returns: Returns::Text,
            read: crate::living::sense::read_news,
        },
    },
    VerbSpec {
        name: "use_control",
        label: "work the control in reach",
        category: "motion",
        section: "Machines",
        purpose: "Works the nearest lever or button of a machine that this actor may work from where it stands. Put it under a key on the player.",
        icon: "hand",
        args: &[],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "control_in_reach",
        label: "control in reach",
        category: "motion",
        section: "Machines",
        purpose: "What the control is called that 'work the control in reach' would work now, or empty. Only for actors a player steers.",
        icon: "hand",
        args: &[],
        shape: Shape::Reporter {
            returns: Returns::Text,
            read: read_control_in_reach,
        },
    },
    VerbSpec {
        name: "work_control",
        label: "work {part} of machine {machine}",
        category: "motion",
        section: "Machines",
        purpose: "Works one control of a machine, by its name or id. This actor has to be near enough and allowed to, unless the control's reach is 0.",
        icon: "toggle-right",
        args: &[PART, MACHINE],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "send_part",
        label: "send {part} of machine {machine} to {stop}",
        category: "motion",
        section: "Machines",
        purpose: "Sends a door, lift or other mover that no signal drives to one of its stops. Rules, Allow and what it costs still hold.",
        icon: "move-right",
        args: &[PART, MACHINE, text("stop", "open")],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "call_back_part",
        label: "call back {part} of machine {machine}",
        category: "motion",
        section: "Machines",
        purpose: "Turns a mover round that was sent and isn't there yet. It gets back what the trip would have cost.",
        icon: "undo-2",
        args: &[PART, MACHINE],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "reset_part",
        label: "reset {part} of machine {machine}",
        category: "motion",
        section: "Machines",
        purpose: "Gets a mover going again that gave up because something was in its way. Leave the part empty for all of them.",
        icon: "rotate-ccw",
        args: &[PART, MACHINE],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "set_wire",
        label: "{what} wire {wire} of machine {machine}",
        category: "motion",
        section: "Machines",
        purpose: "Cuts a wire of a machine or mends it while the game plays, for one with 'Wires can change' on. A cut wire carries nothing.",
        icon: "unplug",
        args: &[
            VerbArg {
                name: "what",
                ty: ArgType::Choice(&["cut", "mend"]),
                default: "cut",
            },
            text("wire", "lever_door"),
            MACHINE,
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "ask_machine",
        label: "ask machine {machine} to {what} {part} {stop} as number {number}, wiring {wiring}",
        category: "motion",
        section: "Machines",
        purpose: "The same asks, safe to send again: a number that was used before gets its first answer and does nothing more. With a wiring above 0 it is turned down once the wiring changed. Read the answer with 'answer to number'.",
        icon: "receipt",
        args: &[
            MACHINE,
            VerbArg {
                name: "what",
                ty: ArgType::Choice(&["work", "send", "call back", "reset"]),
                default: "work",
            },
            PART,
            text("stop", ""),
            number("number", "1"),
            number("wiring", "0"),
        ],
        shape: Shape::Statement,
    },
    VerbSpec {
        name: "machine_answer",
        label: "answer of machine {machine} to number {number}",
        category: "motion",
        section: "Machines",
        purpose: "What became of something this actor asked with a number: 'done', why not, or empty while there is no answer.",
        icon: "receipt",
        args: &[MACHINE, number("number", "1")],
        shape: Shape::Reporter {
            returns: Returns::Text,
            read: read_machine_answer,
        },
    },
    VerbSpec {
        name: "machine_wiring",
        label: "wiring of machine {machine}",
        category: "motion",
        section: "Machines",
        purpose: "A number that changes whenever a wire of the machine is cut, mended or edited.",
        icon: "cable",
        args: &[MACHINE],
        shape: Shape::Reporter {
            returns: Returns::Number,
            read: read_machine_wiring,
        },
    },
    VerbSpec {
        name: "part_state",
        label: "state of {part} of machine {machine}",
        category: "motion",
        section: "Machines",
        purpose: "How a part stands: on or off, the name of the stop a mover was seen at, moving, stuck, how much a store holds, or unknown while nobody can say.",
        icon: "activity",
        args: &[PART, MACHINE],
        shape: Shape::Reporter {
            returns: Returns::Text,
            read: read_part_state,
        },
    },
    VerbSpec {
        name: "part_why",
        label: "why {part} of machine {machine} waits",
        category: "motion",
        section: "Machines",
        purpose: "Why a part isn't doing what it was asked, in words. Empty when nothing holds it back.",
        icon: "circle-help",
        args: &[PART, MACHINE],
        shape: Shape::Reporter {
            returns: Returns::Text,
            read: read_part_why,
        },
    },
    planets(
        "planet_dig",
        "{what} a ball of ground {size} m across at x {x} y {y} z {z}",
        "Takes ground out or puts it in, in a dig site of the planet there. Nothing outside a dig site can be dug.",
        "shovel",
        &[
            VerbArg {
                name: "what",
                ty: ArgType::Choice(&["dig", "fill"]),
                default: "dig",
            },
            number("size", "3"),
            number("x", "0"),
            number("y", "0"),
            number("z", "0"),
        ],
        Shape::Statement,
    ),
    planets(
        "planet_raise",
        "raise the ground at x {x} y {y} z {z} by {metres} m over {size} m",
        "Lifts a planet's ground in a soft round hill, or lowers it with a number under 0. Away from the planet's middle is up.",
        "mountain",
        &[
            number("x", "0"),
            number("y", "0"),
            number("z", "0"),
            number("metres", "2"),
            number("size", "12"),
        ],
        Shape::Statement,
    ),
    planets(
        "planet_view",
        "pull the view {way} over {seconds} seconds",
        "Moves the camera out from the player until the whole planet is in the picture, or back. Only the camera goes: the player stays and goes on playing.",
        "orbit",
        &[
            VerbArg {
                name: "way",
                ty: ArgType::Choice(&["out to the whole planet", "back to the player"]),
                default: "out to the whole planet",
            },
            number("seconds", "8"),
        ],
        Shape::Statement,
    ),
    planets(
        "planet_height",
        "height of {actor} over the ground",
        "Metres from an actor straight down to the ground of the nearest planet, before anything was dug there. 0 in a scene without one.",
        "ruler",
        &[ACTOR],
        reads(Returns::Number, read_planet_height),
    ),
    planets(
        "planet_place",
        "{what} of {actor}",
        "Where an actor is on the nearest planet, in degrees: latitude from -90 at the south pole to 90, longitude from -180 to 180.",
        "map-pin",
        &[
            VerbArg {
                name: "what",
                ty: ArgType::Choice(&["latitude", "longitude"]),
                default: "latitude",
            },
            ACTOR,
        ],
        reads(Returns::Number, read_planet_place),
    ),
    planets(
        "planet_sun",
        "height of the sun over {actor}",
        "Degrees the sun stands over the level at an actor's place on a planet. Under 0 it is night there.",
        "sunrise",
        &[ACTOR],
        reads(Returns::Number, read_planet_sun),
    ),
    planets(
        "planet_pull",
        "pull of planets on {actor}",
        "How hard planets pull an actor, in metres a second squared. 0 where none reaches. Ask 'is the pull known?' too: while nobody knows, this is 0 as well.",
        "arrow-down-to-dot",
        &[ACTOR],
        reads(Returns::Number, read_planet_pull),
    ),
    planets(
        "planet_known",
        "is the pull on {actor} known?",
        "False while a planet that should pull has no place, so nothing falls and nothing floats: everything waits.",
        "circle-help",
        &[ACTOR],
        reads(Returns::Bool, read_planet_known),
    ),
    system(
        "system_speed",
        "run the star system {times} times as fast",
        "Seconds of the star system that go by in one of play, 0 to 100000. It works out every one of them, so a system that costs too much goes slower than asked. People and things keep their own pace.",
        "fast-forward",
        &[number("times", "100")],
        Shape::Statement,
    ),
    system(
        "system_pause",
        "{what} the star system",
        "Has every star, planet and moon stand still, or go on. Start over puts them back to how the project has them, whatever was saved.",
        "pause",
        &[VerbArg {
            name: "what",
            ty: ArgType::Choice(&["pause", "resume", "start over"]),
            default: "pause",
        }],
        Shape::Statement,
    ),
    system(
        "system_step",
        "move the star system on by {seconds} seconds",
        "Lets this much of its time go by, paused or not, as fast as it can be worked out.",
        "step-forward",
        &[number("seconds", "10")],
        Shape::Statement,
    ),
    system(
        "system_change",
        "set {what} of body {body} to {value}",
        "Gives a body another mass in kilograms, or a star another power in watts, from now on. What it pulled and lit before stays as it was.",
        "scale",
        &[
            VerbArg {
                name: "what",
                ty: ArgType::Choice(&["mass", "power"]),
                default: "power",
            },
            BODY,
            number("value", "1e15"),
        ],
        Shape::Statement,
    ),
    system(
        "system_push",
        "push body {body} by x {x} y {y} z {z} m/s",
        "Changes how fast a body goes, all at once, in the star system's own directions: y is its north.",
        "move-3d",
        &[BODY, number("x", "0"), number("y", "0"), number("z", "0")],
        Shape::Statement,
    ),
    system(
        "system_remove",
        "take body {body} out of the star system",
        "For good in this run. One that has ground to stand on stays.",
        "circle-minus",
        &[BODY],
        Shape::Statement,
    ),
    system(
        "system_cross",
        "fly on in scene {scene}",
        "Goes over to a scene that stands on another body of the star system. Actors with Persist come along where they are and as fast as they go, between the stars and not on the screen, so nothing jumps. The star system has to run at its normal speed.",
        "rocket",
        &[text("scene", "Moon")],
        Shape::Statement,
    ),
    system(
        "system_number",
        "{what} of the star system",
        "How a star system goes: the seconds since it began, how fast it was asked to run and how fast it got to lately, whether it stands still and why, and the last thing that happened in it. Empty or 0 without one.",
        "timer",
        &[VerbArg {
            name: "what",
            ty: ArgType::Choice(&[
                "seconds",
                "speed",
                "speed reached",
                "state",
                "last event",
                "number of events",
            ]),
            default: "seconds",
        }],
        reads(Returns::Any, read_system_number),
    ),
    system(
        "body_number",
        "{what} of body {body}",
        "A body of the star system: kilograms, metres, watts, degrees Celsius over all of its ground, metres from whoever asks to its surface, or how fast the two come nearer. Empty when it isn't there any more.",
        "circle-dot",
        &[
            VerbArg {
                name: "what",
                ty: ArgType::Choice(&[
                    "mass",
                    "radius",
                    "power",
                    "warmth",
                    "distance",
                    "speed towards here",
                ]),
                default: "distance",
            },
            BODY,
        ],
        reads(Returns::Any, read_body_number),
    ),
    system(
        "body_place",
        "{axis} of body {body}",
        "Where the middle of a body of the star system is in this scene, in metres. It can be far outside of it.",
        "crosshair",
        &[AXIS, BODY],
        reads(Returns::Number, read_body_place),
    ),
    system(
        "body_speed",
        "speed {axis} of body {body}",
        "How fast a body goes past this scene, in metres a second. Zero against it is what landing on it needs.",
        "gauge",
        &[AXIS, BODY],
        reads(Returns::Number, read_body_speed),
    ),
    system(
        "system_light",
        "{what} at {actor}",
        "Starlight on level ground under an actor, in watts a square metre, or high over it on what faces the star. Or the share of it that gets past moons and planets: 1 in the open, 0 in a whole eclipse or at night. Or the share they keep off, which is 0 at night too.",
        "eclipse",
        &[
            VerbArg {
                name: "what",
                ty: ArgType::Choice(&["light", "share of the sun", "share kept off"]),
                default: "light",
            },
            ACTOR,
        ],
        reads(Returns::Number, read_system_light),
    ),
    system(
        "system_warmth",
        "warmth at {actor}",
        "Degrees Celsius at an actor's latitude, when the body it stands on has a climate. Empty without one.",
        "thermometer",
        &[ACTOR],
        reads(Returns::Any, read_system_warmth),
    ),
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
/// `f` of the asking actor's latest approach, if it ever made one.
fn my_approach<R>(me: &str, f: impl FnOnce(&crate::ai::approach::ApproachSense) -> R) -> Option<R> {
    sense::read(|s| s.npcs.approaches.get(me).map(f))
}

fn read_arrived_at(me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let target = args[0].as_text();
    Ok(Evaluated::Bool(
        my_approach(me, |a| {
            a.state == crate::ai::approach::Arrival::Arrived && a.target == target
        })
        .unwrap_or(false),
    ))
}

fn read_approach_result(me: &str, _: &[Evaluated]) -> Result<Evaluated, String> {
    let word = my_approach(me, |a| a.state.name()).unwrap_or_default();
    Ok(Evaluated::Text(word.to_string()))
}

fn read_approach_over(me: &str, _: &[Evaluated]) -> Result<Evaluated, String> {
    let walking = my_approach(me, |a| a.state == crate::ai::approach::Arrival::Walking);
    Ok(Evaluated::Bool(!walking.unwrap_or(false)))
}

fn number_of(value: Result<f64, String>) -> Result<Evaluated, String> {
    value.map(Evaluated::Number)
}

fn read_control_in_reach(me: &str, _args: &[Evaluated]) -> Result<Evaluated, String> {
    let title = sense::read(|s| s.machines.near.get(me).map(|near| near.title.clone()));
    Ok(Evaluated::Text(title.unwrap_or_default()))
}

/// Asks the planets about the place of an actor.
fn on_planet<R>(
    at: &Evaluated,
    f: impl FnOnce(&crate::planet::sense::PlanetSense, [f32; 3]) -> R,
) -> Result<R, String> {
    let at = at.as_text();
    sense::read(|s| match s.actors.get(&at) {
        Some(actor) => Ok(f(&s.planets, actor.position)),
        None => Err(format!("\"{at}\" is no actor in this scene")),
    })
}

fn read_planet_height(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    on_planet(&args[0], |p, at| Evaluated::Number(p.height(at)))
}

fn read_planet_place(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let which = usize::from(args[0].as_text() == "longitude");
    on_planet(&args[1], |p, at| Evaluated::Number(p.lat_lon(at)[which]))
}

fn read_planet_sun(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    on_planet(&args[0], |p, at| Evaluated::Number(p.sun_over(at)))
}

fn read_planet_pull(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    on_planet(&args[0], |p, at| Evaluated::Number(p.pull(at)))
}

fn read_planet_known(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    on_planet(&args[0], |p, at| Evaluated::Bool(p.known(at)))
}

/// Asks the star system about the place of an actor.
fn in_system<R>(
    at: &Evaluated,
    f: impl FnOnce(&crate::celestial::sense::SystemSense, [f32; 3]) -> R,
) -> Result<R, String> {
    let at = at.as_text();
    sense::read(|s| match s.actors.get(&at) {
        Some(actor) => Ok(f(&s.system, actor.position)),
        None => Err(format!("\"{at}\" is no actor in this scene")),
    })
}

fn read_system_number(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    sense::read(|s| {
        let now = s.system.now.as_ref();
        let pace = now.map(|n| &n.pace);
        Ok(match args[0].as_text().as_str() {
            "seconds" => Evaluated::Number(now.and_then(|n| n.epoch).map_or(0.0, |e| e.seconds())),
            "speed" => Evaluated::Number(pace.map_or(0.0, |p| f64::from(p.speed))),
            "speed reached" => Evaluated::Number(pace.map_or(0.0, |p| p.reached)),
            "last event" => Evaluated::Text(pace.map_or(String::new(), |p| p.news.clone())),
            "number of events" => Evaluated::Number(pace.map_or(0.0, |p| p.happened as f64)),
            _ => Evaluated::Text(match pace {
                _ if !s.system.trouble.is_empty() => s.system.trouble.clone(),
                None => "off".into(),
                Some(p) if !p.stopped.is_empty() => format!("stopped: {}", p.stopped),
                Some(p) if p.paused => "paused".into(),
                Some(_) => "going".into(),
            }),
        })
    })
}

fn read_body_number(me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    use crate::celestial::kernel::glam::DVec3;
    let name = args[1].as_text();
    Ok(sense::read(|s| {
        let now = s.system.now.as_ref()?;
        let body = now.named(&name)?;
        let about = &body.about;
        Some(match args[0].as_text().as_str() {
            "mass" => about.mass,
            "radius" => about.radius,
            "power" => about.shine?[0],
            "warmth" => {
                let bands = (!about.warm.is_empty()).then_some(about.warm.len())?;
                about.warm.iter().sum::<f64>() / bands as f64
            }
            what => {
                let me = s.actors.get(me)?;
                let here = DVec3::from_array(me.position.map(f64::from));
                let way = s.system.seen(body)?.at - here;
                if what == "distance" {
                    (way.length() - about.radius).max(0.0)
                } else {
                    let mine = DVec3::from_array(me.velocity.map(f64::from));
                    (mine - s.system.speed(body)?).dot(way.try_normalize()?)
                }
            }
        })
    })
    .map_or(Evaluated::Text(String::new()), Evaluated::Number))
}

fn read_body_place(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    on_body(args, |s, body| s.seen(body).map(|f| f.at))
}

fn read_body_speed(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    on_body(args, |s, body| s.speed(body))
}

/// One number of three about a body that is there.
fn on_body(
    args: &[Evaluated],
    f: impl FnOnce(
        &crate::celestial::sense::SystemSense,
        &crate::celestial::sense::Body,
    ) -> Option<crate::celestial::kernel::glam::DVec3>,
) -> Result<Evaluated, String> {
    let (axis, name) = (args[0].as_text(), args[1].as_text());
    let found = sense::read(|s| {
        let now = s.system.now.clone()?;
        f(&s.system, now.named(&name)?)
    });
    let v = found.ok_or_else(|| {
        format!("There is no body {name} in the star system now: use a name from its panel")
    })?;
    Ok(Evaluated::Number(match axis.as_str() {
        "y" => v.y,
        "z" => v.z,
        _ => v.x,
    }))
}

fn read_system_light(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let what = args[0].as_text();
    in_system(&args[1], |s, at| {
        let [light, clear] = s.light(at);
        Evaluated::Number(match what.as_str() {
            "light" => light,
            // At night nothing is there to be kept off.
            _ if clear <= 0.0 => 0.0,
            "share kept off" => 1.0 - light / clear,
            _ => light / clear,
        })
    })
}

fn read_system_warmth(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    in_system(&args[0], |s, at| {
        (s.warmth(at)).map_or(Evaluated::Text(String::new()), Evaluated::Number)
    })
}

fn machine_of<R>(
    at: &Evaluated,
    f: impl FnOnce(&crate::machine::sense::View) -> Result<R, String>,
) -> Result<R, String> {
    let at = at.as_text();
    sense::read(|s| match s.machines.views.get(&at) {
        Some(view) => f(view),
        None => Err(format!(
            "\"{at}\" is no running machine: pick an actor with a Machine"
        )),
    })
}

fn part_of<R>(
    args: &[Evaluated],
    f: impl FnOnce(&crate::machine::sense::PartView) -> R,
) -> Result<R, String> {
    let name = args[0].as_text();
    machine_of(&args[1], |view| {
        let part = view
            .part(&name)
            .ok_or_else(|| format!("the machine has no one part called \"{name}\": use its id"))?;
        Ok(f(part))
    })
}

fn read_machine_answer(me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let number = args[1].as_number()?;
    machine_of(&args[0], |view| {
        let found = (view.answers.iter()).find(|(who, n, _)| who == me && *n as f64 == number);
        Ok(Evaluated::Text(match found {
            None => String::new(),
            Some((_, _, why)) if why.is_empty() => "done".into(),
            Some((_, _, why)) => why.clone(),
        }))
    })
}

fn read_machine_wiring(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    machine_of(&args[0], |view| Ok(Evaluated::Number(view.wiring as f64)))
}

fn read_part_state(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    part_of(args, |part| Evaluated::Text(part.state.clone()))
}

fn read_part_why(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    part_of(args, |part| Evaluated::Text(part.why.clone()))
}

fn read_corridor_length(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    number_of(measure::length(&args[0].as_text()))
}

fn read_corridor_at(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let line = args[3].as_text();
    let pose = measure::at(&args[1].as_text(), &line, args[2].as_number()?, 0.0)?;
    Ok(Evaluated::Number(match args[0].as_text().as_str() {
        "x" => pose.place.x,
        "y" => pose.place.y,
        "z" => pose.place.z,
        "heading" => pose.heading(),
        "slope" => pose.slope(),
        _ => pose.width,
    }))
}

fn read_corridor_near(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let near = measure::near(&args[2].as_text(), &args[1].as_text())?;
    Ok(Evaluated::Number(match args[0].as_text().as_str() {
        "metres along" => near.along,
        "metres right" => near.right,
        "metres above" => near.above,
        _ => near.distance,
    }))
}

fn read_corridor_route(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let way = measure::route(&args[1].as_text(), &args[2].as_text())?;
    let name = |i: usize| {
        way.as_ref()
            .and_then(|w| w.get(i))
            .map(|l| l.corridor.clone())
    };
    Ok(match args[0].as_text().as_str() {
        "corridor now" => Evaluated::Text(name(0).unwrap_or_default()),
        "corridor next" => Evaluated::Text(name(1).unwrap_or_default()),
        "leave it at" => Evaluated::Number(
            way.as_ref()
                .and_then(|w| w.first())
                .map_or(0.0, |leg| leg.to),
        ),
        _ => Evaluated::Number(way.map_or(-1.0, |way| way.iter().map(measure::long).sum())),
    })
}

/// `f` of what an actor's Brain knows. Refuses an actor that has none.
fn mind_of<R>(
    actor: &Evaluated,
    f: impl FnOnce(Option<&crate::ai::MindSense>) -> R,
) -> Result<R, String> {
    let actor = actor.as_text();
    sense::read(|s| {
        if let Some(mind) = s.npcs.minds.get(&actor) {
            return Ok(f(Some(mind)));
        }
        let here = s.actors.get(&actor);
        if here.is_some_and(|a| !a.attached.contains("Brain")) {
            return Err(format!(
                "{} has no Brain: add one to the actor",
                here.map_or(actor.as_str(), |a| &a.name)
            ));
        }
        // It hasn't had its first tick yet.
        Ok(f(None))
    })
}

fn read_brain_target(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    mind_of(&args[0], |mind| {
        Evaluated::Text(mind.map(|m| m.target.clone()).unwrap_or_default())
    })
}

fn read_brain_sees(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    mind_of(&args[0], |mind| {
        Evaluated::Bool(mind.is_some_and(|m| m.sees))
    })
}

fn read_last_seen(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let reading = args[0].as_text();
    mind_of(&args[1], |mind| {
        let seen = mind.and_then(|m| m.seen.as_ref());
        Evaluated::Number(match (reading.as_str(), seen) {
            ("seconds", None) => -1.0,
            ("seconds", Some(seen)) => f64::from(seen.ago),
            (axis, Some(seen)) => {
                f64::from(seen.at[["x", "y", "z"].iter().position(|a| *a == axis).unwrap_or(0)])
            }
            (_, None) => 0.0,
        })
    })
}

/// `f` of a Pathfinder's way. Refuses an actor that isn't one.
fn way_of<R>(
    actor: &Evaluated,
    f: impl FnOnce(&crate::nav::agent::RouteSense) -> R,
) -> Result<R, String> {
    let actor = actor.as_text();
    sense::read(|s| {
        if let Some(way) = s.npcs.routes.get(&actor) {
            return Ok(f(way));
        }
        let here = s.actors.get(&actor);
        if here.is_some_and(|a| !a.attached.contains("Pathfinder")) {
            return Err(format!(
                "{} is no Pathfinder: add the component to the actor",
                here.map_or(actor.as_str(), |a| &a.name)
            ));
        }
        Ok(f(&Default::default()))
    })
}

fn read_route_state(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    way_of(&args[0], |way| {
        Evaluated::Text(way.state.name().to_string())
    })
}

fn read_route_arrival(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    way_of(&args[0], |way| Evaluated::Number(way.arrival as f64))
}

/// `f` of a deck in use, named by itself or by one of its stops. A deck
/// nobody waits for or rides has nothing to tell.
fn deck_of<R>(at: &Evaluated, f: impl FnOnce(&crate::nav::agent::DeckSense) -> R) -> Option<R> {
    let at = at.as_text();
    sense::read(|s| {
        let decks = &s.npcs.decks;
        decks
            .get(&at)
            .or_else(|| decks.values().find(|deck| deck.stops.contains(&at)))
            .map(f)
    })
}

fn read_deck_busy(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    Ok(Evaluated::Bool(
        deck_of(&args[0], |deck| deck.busy).unwrap_or(false),
    ))
}

fn read_deck_riders(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    Ok(Evaluated::Number(
        deck_of(&args[0], |deck| deck.riders.len()).unwrap_or(0) as f64,
    ))
}

fn read_stop_wanted(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let stop = args[0].as_text();
    Ok(Evaluated::Bool(
        deck_of(&args[0], |deck| deck.wanted.contains(&stop)).unwrap_or(false),
    ))
}

fn read_crossing_walker(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let crossing = args[0].as_text();
    let who = sense::read(|s| s.npcs.crossings.get(&crossing)?.first().cloned());
    Ok(Evaluated::Text(who.unwrap_or_default()))
}

/// `f` of the asking actor's place on the job board, if it was ever on it.
fn my_job<R>(me: &str, f: impl FnOnce(&crate::ai::jobs::WorkerSense) -> R) -> Option<R> {
    sense::read(|s| s.npcs.jobs.workers.get(me).map(f))
}

fn read_job_finished(me: &str, _: &[Evaluated]) -> Result<Evaluated, String> {
    Ok(Evaluated::Bool(my_job(me, |w| w.finished).unwrap_or(false)))
}

fn read_job_answered(me: &str, _: &[Evaluated]) -> Result<Evaluated, String> {
    Ok(Evaluated::Bool(!my_job(me, |w| w.waiting).unwrap_or(false)))
}

fn read_job_spot(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let spot = my_job(&args[0].as_text(), |w| w.spot.clone());
    Ok(Evaluated::Text(spot.unwrap_or_default()))
}

fn read_my_claim(me: &str, _: &[Evaluated]) -> Result<Evaluated, String> {
    let claim = my_job(me, |w| w.claim.clone());
    Ok(Evaluated::Text(claim.unwrap_or_default()))
}

fn read_job_worker(_me: &str, args: &[Evaluated]) -> Result<Evaluated, String> {
    let (role, spot) = (args[0].as_text(), args[1].as_text());
    sense::read(|s| {
        let Some(found) = s.npcs.jobs.spots.get(&spot) else {
            let here = s.actors.get(&spot);
            if here.is_some_and(|a| !a.attached.contains("JobSpot")) {
                return Err(format!(
                    "{} is not a Job spot: add the component to the actor",
                    here.map_or(spot.as_str(), |a| &a.name)
                ));
            }
            return Ok(Evaluated::Text(String::new()));
        };
        let who = if role == "working" {
            &found.worker
        } else {
            &found.last
        };
        Ok(Evaluated::Text(who.clone()))
    })
}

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
            Shape::Statement | Shape::Waits { .. } => out.push_str(&format!(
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
            if let Shape::Waits { until } = verb.shape {
                let until = find(until).expect("a verb to wait on");
                assert!(until.is_reporter() && until.args.is_empty());
            }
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
