//! A shell onto the backend: a text command line is parsed into the same
//! (name, JSON args) shape the editor's `invokeCommand` sends, so an AI agent
//! can create and edit projects exactly as a user can - every command the
//! editor offers is here, and `help` documents each one.
//!
//! The `blockloom-shell` binary hosts a backend and reads these lines from
//! stdin, writing one JSON response per line to stdout:
//!
//! ```text
//! create-project name=MyGame mode=TwoD
//! add-actor shape=Circle name=Ball
//! ```
//!
//! Each response carries `ok`, `result`, and `state` - the same fresh full
//! snapshot the editor window gives the frontend after every edit, so an agent
//! can read the world straight back after each step.

use crate::Backend;
use serde::Serialize;
use serde_json::{Map, Value, json};

/// One argument a command takes.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct ArgSpec {
    pub name: &'static str,
    pub ty: &'static str,
    pub required: bool,
}

/// One command an agent can issue. `name` is the shell spelling (kebab-case),
/// `cmd` is the name `Backend::dispatch` knows it by (camelCase) - so the two
/// halves can drift without either side noticing.
#[derive(Debug, Serialize)]
pub struct CommandSpec {
    pub name: &'static str,
    pub cmd: &'static str,
    pub aliases: &'static [&'static str],
    pub summary: &'static str,
    pub args: &'static [ArgSpec],
}

const A: ArgSpec = ArgSpec {
    name: "actorId",
    ty: "id",
    required: true,
};

/// Everything the shell can say, in the order `help` lists it.
pub(crate) const COMMANDS: &[CommandSpec] = &[
    // ── State ─────────────────────────────────────────────────────────────
    CommandSpec {
        name: "get-state",
        cmd: "get_state",
        aliases: &["state"],
        summary: "The whole snapshot: Dashboard list, project, actors, log.",
        args: &[],
    },
    CommandSpec {
        name: "block-vocabulary",
        cmd: "block_vocabulary",
        aliases: &["blocks", "vocabulary"],
        summary: "Every block with its slots, dropdowns and bodies, as JSON.",
        args: &[],
    },
    // ── Projects ──────────────────────────────────────────────────────────
    CommandSpec {
        name: "refresh-library",
        cmd: "refresh_library",
        aliases: &["refresh_library"],
        summary: "Re-read the project list, picking up projects the Hub added or another editor forgot.",
        args: &[],
    },
    CommandSpec {
        name: "open-project",
        cmd: "open_project",
        aliases: &["open_project"],
        summary: "Open the project in a folder, replacing whatever was open. Attaches to a live owner's copy unless force takes it over. Refused when the Hub set the project to another editor unless other_editor is true (the project file is copied to .blockloom/backups first, and rebind makes this editor the project's), and when saving the open project failed unless discard is true.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "folder path",
                required: true,
            },
            ArgSpec {
                name: "force",
                ty: "bool",
                required: false,
            },
            ArgSpec {
                name: "other_editor",
                ty: "bool",
                required: false,
            },
            ArgSpec {
                name: "discard",
                ty: "bool",
                required: false,
            },
            ArgSpec {
                name: "rebind",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "create-project",
        cmd: "create_project",
        aliases: &["create_project"],
        summary: "Make a project folder under location and open it, empty or from a sample (physics-playground: a player, crates, a pendulum, a motor wheel, a door, a breakable joint and a trigger zone; third-person, 3D only: a rigged figure that walks, runs and jumps on a blended animator with foot and head IK, and a boulder that knocks it limp; platformer, 2D: platforms, coins and a flag; top-down, 2D: walls, gems and a patrolling guard; first-person, 3D: orbs, stairs and a door that opens; vr-starter, 3D: things to throw, cans to shoot, a frame to climb and a wrist menu for a VR headset, playable flat; vr-co-op, 3D: the same for up to four players on one network, in headsets or at desks; ui-puzzle: a lights puzzle made of interface buttons). Doorways sends a crate between a hall and a shaft in 2D or 3D. LAN co-op is a four-player gem hunt in 2D or 3D. Lily Pad Launch is a two-scene game. Two villages, 3D: named people farm, forge and trade in a living world that goes on in another scene and while the game is closed. Wild meadows, 2D: grass, rabbits and foxes with no player at all. Thaw valley, 2D: snow melts into a river that two fields share, with a dam to work. Sluice yard uses finite water, a sinking clay bank and a parcel lift in 3D. Firefly trail, Ink drift and Island hopper are 2D path puzzles with simulation graphs.",
        args: &[
            ArgSpec {
                name: "name",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "location",
                ty: "parent folder",
                required: false,
            },
            ArgSpec {
                name: "mode",
                ty: "TwoD|ThreeD",
                required: false,
            },
            ArgSpec {
                name: "sample",
                ty: "physics-playground|third-person|platformer|top-down|first-person|vr-starter|vr-co-op|ui-puzzle|lan-co-op|doorways|lily-pad-launch|two-villages|wild-meadows|thaw-valley|sluice-yard|lift-tower|shifting-ground|ferry-crossing|firefly-trail|ink-drift|island-hopper|corridor-valley|sketched-valley|gatehouse|captured-workshop|captured-outcrop|terrarium|round-worlds|star-system",
                required: false,
            },
            ArgSpec {
                name: "discard",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "creature-status",
        cmd: "creature_kit_status",
        aliases: &["creature_kit_status"],
        summary: "Open a family recipe or start a blank graph from Projects. Returns a review ID.",
        args: &[
            ArgSpec {
                name: "expectedProject",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "surfaces",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "creature-preview",
        cmd: "creature_kit_preview",
        aliases: &["creature_kit_preview"],
        summary: "Check the edited recipe and freeze the new project for this review.",
        args: &[
            ArgSpec {
                name: "review",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "family",
                ty: "object",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "creature-cancel",
        cmd: "creature_kit_cancel",
        aliases: &["creature_kit_cancel"],
        summary: "Discard this family review and its preview.",
        args: &[ArgSpec {
            name: "review",
            ty: "string",
            required: true,
        }],
    },
    CommandSpec {
        name: "creature-apply",
        cmd: "creature_kit_apply",
        aliases: &["creature_kit_apply"],
        summary: "Create and open a new project for the exact reviewed recipe.",
        args: &[
            ArgSpec {
                name: "review",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "token",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "family",
                ty: "object",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "create-checkpoint-project",
        cmd: "create_checkpoint_project",
        aliases: &["create_checkpoint_project"],
        summary: "Create an offline checkpoint project. Supply spec with scenario (Bridge or Supply), archive, import, travel and export_archive.",
        args: &[
            ArgSpec {
                name: "name",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "location",
                ty: "parent folder",
                required: false,
            },
            ArgSpec {
                name: "spec",
                ty: "object",
                required: true,
            },
            ArgSpec {
                name: "discard",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "enable-checkpoint-scene",
        cmd: "enable_checkpoint_scene",
        aliases: &["enable_checkpoint_scene"],
        summary: "Enable offline checkpoints on the owner's saved ordinary 2D scene. Supply the absolute project path and id. Keeps the scene and clears edit undo.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "folder path",
                required: true,
            },
            ArgSpec {
                name: "projectId",
                ty: "string",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "set-checkpoint-room",
        cmd: "set_checkpoint_room",
        aliases: &["set_checkpoint_room"],
        summary: "Edit permissions on a stopped checkpoint project. Supply the open path, expected current spec and replacement spec with the same scenario.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "folder path",
                required: true,
            },
            ArgSpec {
                name: "expected",
                ty: "object",
                required: true,
            },
            ArgSpec {
                name: "spec",
                ty: "object",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "layout-status",
        cmd: "layout_status",
        aliases: &["layout_status"],
        summary: "Read the next editable room layout specification and source revision. Start from Projects for a new game.",
        args: &[ArgSpec {
            name: "expectedProject",
            ty: "string",
            required: false,
        }],
    },
    CommandSpec {
        name: "layout-analyze",
        cmd: "layout_analyze",
        aliases: &["layout_analyze"],
        summary: "Check the open layout against its actual actors, prefab sources, routes and game rules. No edits.",
        args: &[ArgSpec {
            name: "expectedProject",
            ty: "string",
            required: false,
        }],
    },
    CommandSpec {
        name: "layout-preview",
        cmd: "layout_preview",
        aliases: &["layout_preview"],
        summary: "Review a new project or a regenerated copy. Send sourceFingerprint from layout-status with a revised spec. Only a verified preview returns a token.",
        args: &[
            ArgSpec {
                name: "requestId",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "spec",
                ty: "object",
                required: false,
            },
            ArgSpec {
                name: "name",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "location",
                ty: "parent folder",
                required: false,
            },
            ArgSpec {
                name: "expectedProject",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "expectedRevision",
                ty: "number",
                required: false,
            },
            ArgSpec {
                name: "sourceFingerprint",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "layout-cancel",
        cmd: "layout_cancel",
        aliases: &["layout_cancel"],
        summary: "Discard the reviewed token or stop a running request by requestId. No project changes.",
        args: &[
            ArgSpec {
                name: "requestId",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "token",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "layout-apply",
        cmd: "layout_apply",
        aliases: &["layout_apply"],
        summary: "Open the reviewed layout as a new local project. Use the exact token from layout-preview in this session.",
        args: &[ArgSpec {
            name: "token",
            ty: "string",
            required: true,
        }],
    },
    CommandSpec {
        name: "close-project",
        cmd: "close_project",
        aliases: &["close_project"],
        summary: "Save and go back to the Dashboard. Stays open when the save fails unless discard is true.",
        args: &[ArgSpec {
            name: "discard",
            ty: "bool",
            required: false,
        }],
    },
    CommandSpec {
        name: "forget-project",
        cmd: "forget_project",
        aliases: &["forget_project"],
        summary: "Drop a project from the Dashboard without touching its folder.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "folder path",
                required: true,
            },
            ArgSpec {
                name: "discard",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "take-focus-request",
        cmd: "take_focus_request",
        aliases: &["take_focus_request"],
        summary: "True when the Hub asked this editor to come to the front since the last call.",
        args: &[],
    },
    CommandSpec {
        name: "locate-project",
        cmd: "locate_project",
        aliases: &["locate_project"],
        summary: "Point a remembered project whose folder went missing at the folder it moved to.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "folder path",
                required: true,
            },
            ArgSpec {
                name: "folder",
                ty: "folder path",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "delete-project",
        cmd: "delete_project",
        aliases: &["delete_project"],
        summary: "Move a project folder to the OS trash, or delete it for good with permanent=true. Refused while another editor has it open.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "folder path",
                required: true,
            },
            ArgSpec {
                name: "permanent",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "set-project-name",
        cmd: "set_project_name",
        aliases: &["set_project_name"],
        summary: "Rename the open project, and its folder with it.",
        args: &[ArgSpec {
            name: "name",
            ty: "string",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-project-icon",
        cmd: "set_project_icon",
        aliases: &["set_project_icon"],
        summary: "Choose an image asset to brand packaged builds.",
        args: &[ArgSpec {
            name: "path",
            ty: "image asset path (blank clears)",
            required: true,
        }],
    },
    CommandSpec {
        name: "save-project",
        cmd: "save_project",
        aliases: &["save_project"],
        summary: "Write the open project to disk now.",
        args: &[],
    },
    CommandSpec {
        name: "sync-status",
        cmd: "sync_status",
        aliases: &["sync_status", "sync"],
        summary: "Where the open project stands against its folder: revisions, staleness, lock owner, attach mode.",
        args: &[],
    },
    CommandSpec {
        name: "reload-project",
        cmd: "reload_project",
        aliases: &["reload_project", "reload"],
        summary: "Load the open project back off disk. Refuses when unsaved in-memory edits would be lost, unless take_theirs takes the folder's side.",
        args: &[ArgSpec {
            name: "take_theirs",
            ty: "bool",
            required: false,
        }],
    },
    CommandSpec {
        name: "take-over-lock",
        cmd: "take_over_lock",
        aliases: &["take_over_lock", "take-over"],
        summary: "Take the open folder's owner lock explicitly, so headless edits stop deferring to whoever held it.",
        args: &[],
    },
    CommandSpec {
        name: "export-project",
        cmd: "export_project",
        aliases: &["export_project"],
        summary: "Write the open project to a .blockloom file.",
        args: &[ArgSpec {
            name: "path",
            ty: "file path",
            required: true,
        }],
    },
    CommandSpec {
        name: "import-project",
        cmd: "import_project",
        aliases: &["import_project"],
        summary: "Read a .blockloom file into a folder of its own and open it.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "file path",
                required: true,
            },
            ArgSpec {
                name: "discard",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "list-build-targets",
        cmd: "list_build_targets",
        aliases: &["list_build_targets", "build-targets"],
        summary: "Every platform a build can be made for, and whether it can be right now.",
        args: &[],
    },
    CommandSpec {
        name: "list-export-platforms",
        cmd: "list_export_platforms",
        aliases: &["list_export_platforms", "export-platforms"],
        summary: "The other desktops this Blockloom can build games for, and which are set up on this computer.",
        args: &[],
    },
    CommandSpec {
        name: "add-export-platform",
        cmd: "add_export_platform",
        aliases: &["add_export_platform"],
        summary: "Download what building games for another desktop needs: its player, and what links scripts, compiled blocks and plugins for it. Every project shares it.",
        args: &[
            ArgSpec {
                name: "platform",
                ty: "target triple",
                required: false,
            },
            ArgSpec {
                name: "engine",
                ty: "boolean (its engine too, for a project with engine plugins, default: off)",
                required: false,
            },
            ArgSpec {
                name: "file",
                ty: "file path",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "remove-export-platform",
        cmd: "remove_export_platform",
        aliases: &["remove_export_platform"],
        summary: "Delete what add-export-platform downloaded for a desktop.",
        args: &[ArgSpec {
            name: "platform",
            ty: "target triple",
            required: true,
        }],
    },
    CommandSpec {
        name: "build-game",
        cmd: "build_game",
        aliases: &["build_game", "build"],
        summary: "Build the open project into a folder under path that runs on its own.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "folder path",
                required: true,
            },
            ArgSpec {
                name: "target",
                ty: "target triple (default: this machine)",
                required: false,
            },
            ArgSpec {
                name: "streamScenes",
                ty: "boolean (hosted Web build, default off)",
                required: false,
            },
            ArgSpec {
                name: "sharedAssets",
                ty: "asset paths or folders to load at startup (JSON array)",
                required: false,
            },
            ArgSpec {
                name: "fast",
                ty: "boolean (default: on when available)",
                required: false,
            },
            ArgSpec {
                name: "hdr",
                ty: "bool",
                required: false,
            },
            ArgSpec {
                name: "storePass",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "keyPass",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "rememberPasswords",
                ty: "boolean (default: off)",
                required: false,
            },
            ArgSpec {
                name: "dedicated",
                ty: "boolean (sealed headless server for this computer)",
                required: false,
            },
            ArgSpec {
                name: "playBundle",
                ty: "bool",
                required: false,
            },
            ArgSpec {
                name: "playAssetPacks",
                ty: "boolean (deliver media in install-time Play asset packs)",
                required: false,
            },
            ArgSpec {
                name: "playX64",
                ty: "boolean (add an x86_64 split to the Play bundle)",
                required: false,
            },
            ArgSpec {
                name: "sealWorkbench",
                ty: "boolean (strip Workbench to Off in export, default: off)",
                required: false,
            },
            ArgSpec {
                name: "addPlatform",
                ty: "boolean (download what the platform needs first, default: off)",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "start-build-game",
        cmd: "start_build_game",
        aliases: &["start_build_game"],
        summary: "Start a background build. Poll build-job-status or cancel-build-job using its id. Optional device installs and launches an Android build. Build the open project into a folder under path that runs on its own.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "folder path",
                required: true,
            },
            ArgSpec {
                name: "target",
                ty: "target triple (default: this machine)",
                required: false,
            },
            ArgSpec {
                name: "streamScenes",
                ty: "boolean (hosted Web build, default off)",
                required: false,
            },
            ArgSpec {
                name: "sharedAssets",
                ty: "asset paths or folders to load at startup (JSON array)",
                required: false,
            },
            ArgSpec {
                name: "fast",
                ty: "boolean (default: on when available)",
                required: false,
            },
            ArgSpec {
                name: "hdr",
                ty: "bool",
                required: false,
            },
            ArgSpec {
                name: "storePass",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "keyPass",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "rememberPasswords",
                ty: "boolean (default: off)",
                required: false,
            },
            ArgSpec {
                name: "dedicated",
                ty: "boolean (sealed headless server for this computer)",
                required: false,
            },
            ArgSpec {
                name: "playBundle",
                ty: "bool",
                required: false,
            },
            ArgSpec {
                name: "playAssetPacks",
                ty: "boolean (deliver media in install-time Play asset packs)",
                required: false,
            },
            ArgSpec {
                name: "playX64",
                ty: "boolean (add an x86_64 split to the Play bundle)",
                required: false,
            },
            ArgSpec {
                name: "sealWorkbench",
                ty: "boolean (strip Workbench to Off in export, default: off)",
                required: false,
            },
            ArgSpec {
                name: "device",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "addPlatform",
                ty: "boolean (download what the platform needs first, default: off)",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "build-job-status",
        cmd: "build_job_status",
        aliases: &["build_job_status"],
        summary: "Read a background build's stage, tool output and final result.",
        args: &[ArgSpec {
            name: "id",
            ty: "number",
            required: true,
        }],
    },
    CommandSpec {
        name: "cancel-build-job",
        cmd: "cancel_build_job",
        aliases: &["cancel_build_job"],
        summary: "Cancel a background build and its active tools. Poll until cancelled before starting another.",
        args: &[ArgSpec {
            name: "id",
            ty: "number",
            required: true,
        }],
    },
    CommandSpec {
        name: "crash-reports",
        cmd: "crash_reports",
        aliases: &["crash_reports"],
        summary: "Crash reports waiting to be sent, and whether new ones are sent without asking.",
        args: &[],
    },
    CommandSpec {
        name: "set-crash-reports",
        cmd: "set_crash_reports",
        aliases: &["set_crash_reports"],
        summary: "Opt in to (send=true) or out of sending crash reports to Blockworked.",
        args: &[ArgSpec {
            name: "send",
            ty: "bool",
            required: true,
        }],
    },
    CommandSpec {
        name: "send-crash-reports",
        cmd: "send_crash_reports",
        aliases: &["send_crash_reports"],
        summary: "Send every waiting crash report to Blockworked now.",
        args: &[],
    },
    CommandSpec {
        name: "discard-crash-reports",
        cmd: "discard_crash_reports",
        aliases: &["discard_crash_reports"],
        summary: "Delete every waiting crash report without sending it.",
        args: &[],
    },
    CommandSpec {
        name: "android-status",
        cmd: "android_status",
        aliases: &["android_status", "android-check"],
        summary: "The Android toolchain as it stands: SDK/NDK paths, license stamp, JDK and Rust target probes. No device needed.",
        args: &[],
    },
    CommandSpec {
        name: "android-device-status",
        cmd: "android_device_status",
        aliases: &["android_device_status", "android-devices"],
        summary: "What adb devices sees through the installed platform-tools, or why there is no adb to ask.",
        args: &[],
    },
    CommandSpec {
        name: "android-install-players",
        cmd: "android_install_players",
        aliases: &["android_install_players"],
        summary: "Install verified stock players for this release. Supply a local archive to install offline.",
        args: &[ArgSpec {
            name: "path",
            ty: "file path",
            required: false,
        }],
    },
    CommandSpec {
        name: "android-install-bundletool",
        cmd: "android_install_bundletool",
        aliases: &["android_install_bundletool"],
        summary: "Download and verify Google's bundletool for Play exports.",
        args: &[],
    },
    CommandSpec {
        name: "android-install-page-image",
        cmd: "android_install_page_image",
        aliases: &["android_install_page_image"],
        summary: "Install the optional Android 16 emulator image with 16 KB pages.",
        args: &[],
    },
    CommandSpec {
        name: "android-install-sdk",
        cmd: "android_install_sdk",
        aliases: &["android_install_sdk", "android-sdk-install"],
        summary: "Install the pinned SDK, NDK and emulator after reviewing the stable SDK agreement with android-accept-licenses.",
        args: &[],
    },
    CommandSpec {
        name: "android-accept-licenses",
        cmd: "android_accept_licenses",
        aliases: &["android_accept_licenses"],
        summary: "Show the SDK license texts, or accept them when accept is true and record the stamp in the app config.",
        args: &[ArgSpec {
            name: "accept",
            ty: "bool",
            required: false,
        }],
    },
    CommandSpec {
        name: "android-registration",
        cmd: "android_registration",
        aliases: &["android_registration"],
        summary: "Create a separate signed package registration APK for manual verification in Play Console. Pass the snippet file path and eligible certificate fingerprint. Uses environment or keyring passwords. No upload.",
        args: &[
            ArgSpec {
                name: "app",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "keystore",
                ty: "file path",
                required: true,
            },
            ArgSpec {
                name: "alias",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "certificateSha256",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "snippet",
                ty: "file path",
                required: true,
            },
            ArgSpec {
                name: "path",
                ty: "file path",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "android-symbolize",
        cmd: "android_symbolize",
        aliases: &["android_symbolize"],
        summary: "Resolve native crash frames from a text log using the matching Play export.",
        args: &[
            ArgSpec {
                name: "bundle",
                ty: "file path",
                required: true,
            },
            ArgSpec {
                name: "log",
                ty: "file path",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "android-listing",
        cmd: "android_listing",
        aliases: &["android_listing"],
        summary: "Prepare local listing files beside the Play export. Keep existing artwork and text.",
        args: &[ArgSpec {
            name: "bundle",
            ty: "file path",
            required: true,
        }],
    },
    CommandSpec {
        name: "android-check-listing",
        cmd: "android_check_listing",
        aliases: &["android_check_listing"],
        summary: "Check one locale's text, icon, feature graphic and phone screenshots for Google Play.",
        args: &[ArgSpec {
            name: "folder",
            ty: "folder path",
            required: true,
        }],
    },
    CommandSpec {
        name: "android-capture",
        cmd: "android_capture",
        aliases: &["android_capture"],
        summary: "Save a phone screenshot to the listing when this bundle's game is in front.",
        args: &[
            ArgSpec {
                name: "bundle",
                ty: "file path",
                required: true,
            },
            ArgSpec {
                name: "device",
                ty: "string",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "android-smoke",
        cmd: "android_smoke",
        aliases: &["android_smoke"],
        summary: "Install the specified APK or AAB and verify two game frames from its process. Select a device for a bundle.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "app",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "device",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "android-test-bundle",
        cmd: "android_test_bundle",
        aliases: &["android_test_bundle"],
        summary: "Install debug-signed APK splits from an AAB and launch on the selected device.",
        args: &[
            ArgSpec {
                name: "bundle",
                ty: "file path",
                required: true,
            },
            ArgSpec {
                name: "device",
                ty: "string",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "android-install",
        cmd: "android_install",
        aliases: &["android_install"],
        summary: "Install an APK on a connected device or emulator and launch it.",
        args: &[
            ArgSpec {
                name: "apk",
                ty: "file path",
                required: true,
            },
            ArgSpec {
                name: "app",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "device",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "android-logcat",
        cmd: "android_logcat",
        aliases: &["android_logcat"],
        summary: "Show Blockloom markers and crash reports from the device log.",
        args: &[ArgSpec {
            name: "device",
            ty: "string",
            required: false,
        }],
    },
    CommandSpec {
        name: "android-logcat-tail",
        cmd: "android_logcat_tail",
        aliases: &["android_logcat_tail"],
        summary: "Append new device log lines to the RunLog in this session. Keeps the device log intact.",
        args: &[ArgSpec {
            name: "device",
            ty: "string",
            required: false,
        }],
    },
    CommandSpec {
        name: "android-keyring-status",
        cmd: "android_keyring_status",
        aliases: &["android_keyring_status"],
        summary: "What the OS keyring keeps for the open project's release key: whether this machine has a scriptable store, and which passwords it holds. Needs no device.",
        args: &[],
    },
    CommandSpec {
        name: "android-forget-passwords",
        cmd: "android_forget_passwords",
        aliases: &["android_forget_passwords"],
        summary: "Forget whatever the OS keyring keeps for the open project's release key. Needs no device.",
        args: &[],
    },
    CommandSpec {
        name: "android-emulator-status",
        cmd: "android_emulator_status",
        aliases: &["android_emulator_status"],
        summary: "The emulator rows as they stand: whether this machine can boot anything, and every AVD with its run state. Needs no device.",
        args: &[],
    },
    CommandSpec {
        name: "android-create-avd",
        cmd: "android_create_avd",
        aliases: &["android_create_avd"],
        summary: "Make an Android 15 AVD or use page16k for an Android 16 AVD with 16 KB pages.",
        args: &[
            ArgSpec {
                name: "name",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "page16k",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "android-rename-avd",
        cmd: "android_rename_avd",
        aliases: &["android_rename_avd"],
        summary: "Rename a stopped virtual device.",
        args: &[
            ArgSpec {
                name: "name",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "newName",
                ty: "string",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "android-delete-avd",
        cmd: "android_delete_avd",
        aliases: &["android_delete_avd"],
        summary: "Delete a stopped virtual device and its saved data.",
        args: &[ArgSpec {
            name: "name",
            ty: "string",
            required: true,
        }],
    },
    CommandSpec {
        name: "android-start-emulator",
        cmd: "android_start_emulator",
        aliases: &["android_start_emulator"],
        summary: "Boot an AVD (the managed default when unset, created on the spot when no AVDs exist at all) and wait up to waitSecs for adb to see it booted: 5 minutes when unset, 0 to return right after spawning. headless hides the host window for the embedded view. Needs no device.",
        args: &[
            ArgSpec {
                name: "avd",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "waitSecs",
                ty: "number",
                required: false,
            },
            ArgSpec {
                name: "headless",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "android-stop-emulator",
        cmd: "android_stop_emulator",
        aliases: &["android_stop_emulator"],
        summary: "Stop the running emulator on serial. Empty stops the only running emulator; a physical serial is refused. Needs no device.",
        args: &[ArgSpec {
            name: "serial",
            ty: "string",
            required: false,
        }],
    },
    CommandSpec {
        name: "android-mirror-frame",
        cmd: "android_mirror_frame",
        aliases: &["android_mirror_frame"],
        summary: "Grab the device's screen as a downscaled PNG data URL for the embedded emulator view. Empty device means the only device; maxWidth caps the frame width (default 360).",
        args: &[
            ArgSpec {
                name: "device",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "maxWidth",
                ty: "number",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "android-mirror-tap",
        cmd: "android_mirror_tap",
        aliases: &["android_mirror_tap"],
        summary: "Tap the device at the fractional point x, y (0..1 across the mirror image). What a click on the embedded screen becomes.",
        args: &[
            ArgSpec {
                name: "device",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "x",
                ty: "number",
                required: false,
            },
            ArgSpec {
                name: "y",
                ty: "number",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "android-mirror-swipe",
        cmd: "android_mirror_swipe",
        aliases: &["android_mirror_swipe"],
        summary: "Swipe the device from one fractional point to another over durationMs (default 300). What a drag on the embedded screen becomes.",
        args: &[
            ArgSpec {
                name: "device",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "x1",
                ty: "number",
                required: false,
            },
            ArgSpec {
                name: "y1",
                ty: "number",
                required: false,
            },
            ArgSpec {
                name: "x2",
                ty: "number",
                required: false,
            },
            ArgSpec {
                name: "y2",
                ty: "number",
                required: false,
            },
            ArgSpec {
                name: "durationMs",
                ty: "number",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "android-mirror-key",
        cmd: "android_mirror_key",
        aliases: &["android_mirror_key"],
        summary: "Press a named key on the device: back, home, recents, enter, delete, tab, power, volume_up, volume_down, volume_mute. The embedded screen's hardware buttons.",
        args: &[
            ArgSpec {
                name: "device",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "code",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "android-set-sdk-path",
        cmd: "android_set_sdk_path",
        aliases: &["android_set_sdk_path"],
        summary: "Point the SDK row at a folder (empty clears back to the default).",
        args: &[ArgSpec {
            name: "path",
            ty: "folder path",
            required: false,
        }],
    },
    CommandSpec {
        name: "android-set-ndk-path",
        cmd: "android_set_ndk_path",
        aliases: &["android_set_ndk_path"],
        summary: "Point the NDK row at a folder (empty clears back to the pinned NDK inside the SDK).",
        args: &[ArgSpec {
            name: "path",
            ty: "folder path",
            required: false,
        }],
    },
    CommandSpec {
        name: "set-android-settings",
        cmd: "set_android_settings",
        aliases: &["set_android_settings"],
        summary: "Set Android app identity, version, orientation, screen timeout, backup and upload key. Leave the key blank for debug APKs. Set headset=true for standalone VR and roomSurfaces=true only for games that request physical surfaces.",
        args: &[
            ArgSpec {
                name: "applicationId",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "versionCode",
                ty: "number",
                required: false,
            },
            ArgSpec {
                name: "versionName",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "orientation",
                ty: "Automatic|Landscape|Portrait",
                required: false,
            },
            ArgSpec {
                name: "keepScreenOn",
                ty: "bool",
                required: false,
            },
            ArgSpec {
                name: "allowBackup",
                ty: "bool",
                required: false,
            },
            ArgSpec {
                name: "keystore",
                ty: "file path",
                required: false,
            },
            ArgSpec {
                name: "keyAlias",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "headset",
                ty: "bool",
                required: false,
            },
            ArgSpec {
                name: "roomSurfaces",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "android-create-keystore",
        cmd: "android_create_keystore",
        aliases: &["android_create_keystore"],
        summary: "Make a release key: a new RSA keypair under alias in the key file at path, creating the file when needed. Passwords come from storePass/keyPass, the env, then the OS keyring, and are kept there only with rememberPasswords.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "file path",
                required: true,
            },
            ArgSpec {
                name: "alias",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "storePass",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "keyPass",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "rememberPasswords",
                ty: "boolean (default: off)",
                required: false,
            },
        ],
    },
    // ── The world ─────────────────────────────────────────────────────────
    CommandSpec {
        name: "set-mode",
        cmd: "set_mode",
        aliases: &["set_mode"],
        summary: "Switch the active scene between 2D and 3D.",
        args: &[ArgSpec {
            name: "mode",
            ty: "TwoD|ThreeD",
            required: true,
        }],
    },
    CommandSpec {
        name: "add-scene",
        cmd: "add_scene",
        aliases: &["add_scene"],
        summary: "Add an empty scene (active scene's dimension unless mode is given) and make it active.",
        args: &[
            ArgSpec {
                name: "name",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "mode",
                ty: "TwoD|ThreeD",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "duplicate-scene",
        cmd: "duplicate_scene",
        aliases: &["duplicate_scene"],
        summary: "Copy a scene with fresh ids and make the copy active.",
        args: &[ArgSpec {
            name: "sceneId",
            ty: "id",
            required: true,
        }],
    },
    CommandSpec {
        name: "rename-scene",
        cmd: "rename_scene",
        aliases: &["rename_scene"],
        summary: "Rename a scene, keeping names unique.",
        args: &[
            ArgSpec {
                name: "sceneId",
                ty: "id",
                required: true,
            },
            ArgSpec {
                name: "name",
                ty: "string",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "remove-scene",
        cmd: "remove_scene",
        aliases: &["remove_scene"],
        summary: "Delete a scene. The last one stays.",
        args: &[ArgSpec {
            name: "sceneId",
            ty: "id",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-active-scene",
        cmd: "set_active_scene",
        aliases: &["set_active_scene", "switch-scene"],
        summary: "Make a scene the edited one. A switch across dimensions rebuilds the runtime like set-mode.",
        args: &[ArgSpec {
            name: "sceneId",
            ty: "id",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-default-scene",
        cmd: "set_default_scene",
        aliases: &["set_default_scene"],
        summary: "Set which scene a fresh open - and a built game - boots into.",
        args: &[ArgSpec {
            name: "sceneId",
            ty: "id",
            required: true,
        }],
    },
    CommandSpec {
        name: "scene-components",
        cmd: "scene_components",
        aliases: &["scene_components"],
        summary: "List a scene's settings as components (active scene by default).",
        args: &[ArgSpec {
            name: "sceneId",
            ty: "id",
            required: false,
        }],
    },
    CommandSpec {
        name: "set-scene-component",
        cmd: "set_scene_component",
        aliases: &["set_scene_component"],
        summary: "Set one scene component (lighting, sky, fog, wind, post, physics and the rest).",
        args: &[
            ArgSpec {
                name: "sceneId",
                ty: "id",
                required: false,
            },
            ArgSpec {
                name: "component",
                ty: "object",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "remove-scene-component",
        cmd: "remove_scene_component",
        aliases: &["remove_scene_component"],
        summary: "Drop one scene component; reads of it fall back to its default.",
        args: &[
            ArgSpec {
                name: "sceneId",
                ty: "id",
                required: false,
            },
            ArgSpec {
                name: "name",
                ty: "string",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "set-cutscene",
        cmd: "set_cutscene",
        aliases: &["set_cutscene"],
        summary: "Add a cutscene to the open scene, or replace the one called `name` (`play cutscene` blocks follow a new name). Answers the name it is kept under. See docs/cinematics.md for the shots, keys and markers.",
        args: &[
            ArgSpec {
                name: "name",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "cutscene",
                ty: "object {\"name\", \"shots\", \"signals\", \"slowmo\", \"volumes\"}",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "remove-cutscene",
        cmd: "remove_cutscene",
        aliases: &["remove_cutscene"],
        summary: "Remove a cutscene from the open scene.",
        args: &[ArgSpec {
            name: "name",
            ty: "string",
            required: true,
        }],
    },
    CommandSpec {
        name: "show-cutscene",
        cmd: "show_cutscene",
        aliases: &["show_cutscene"],
        summary: "Show a cutscene in the scene view while nothing runs: {name, time, playing, follow, shot, key}. No view puts the scene view back.",
        args: &[ArgSpec {
            name: "view",
            ty: "object {\"name\", \"time\", \"playing\", \"follow\"}",
            required: false,
        }],
    },
    CommandSpec {
        name: "import-scene",
        cmd: "import_scene",
        aliases: &["import_scene"],
        summary: "Bring a .blockscene file into this project (absolute or project-relative) and make it active.",
        args: &[ArgSpec {
            name: "path",
            ty: "file path",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-background",
        cmd: "set_background",
        aliases: &["set_background"],
        summary: "Set the world's background color.",
        args: &[ArgSpec {
            name: "color",
            ty: "#RRGGBB",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-gravity",
        cmd: "set_gravity",
        aliases: &["set_gravity"],
        summary: "Set world gravity, in units per second squared.",
        args: &[ArgSpec {
            name: "gravity",
            ty: "[x, y, z]",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-fixed-rate",
        cmd: "set_fixed_rate",
        aliases: &["set_fixed_rate"],
        summary: "How many times a second the world's blocks and physics advance.",
        args: &[ArgSpec {
            name: "fixedRate",
            ty: "number",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-camera",
        cmd: "set_camera",
        aliases: &["set_camera"],
        summary: "Set the world camera's position, look_at and zoom.",
        args: &[ArgSpec {
            name: "camera",
            ty: "object",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-navigation",
        cmd: "set_navigation",
        aliases: &["set_navigation"],
        summary: "Set navigation cost areas and off-mesh links in XY or XZ coordinates.",
        args: &[ArgSpec {
            name: "navigation",
            ty: "object",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-lighting",
        cmd: "set_lighting",
        aliases: &["set_lighting"],
        summary: "Set the 3D world's light direction, colors, brightness, AO, shadows and ray tracing.",
        args: &[ArgSpec {
            name: "lighting",
            ty: "object",
            required: true,
        }],
    },
    CommandSpec {
        name: "save-interface-asset",
        cmd: "save_interface_asset",
        aliases: &["save_interface_asset"],
        summary: "Save the interface to a reusable JSON asset in assets/ui.",
        args: &[ArgSpec {
            name: "name",
            ty: "string",
            required: true,
        }],
    },
    CommandSpec {
        name: "load-interface-asset",
        cmd: "load_interface_asset",
        aliases: &["load_interface_asset"],
        summary: "Load an interface JSON asset as one undoable edit.",
        args: &[ArgSpec {
            name: "path",
            ty: "string",
            required: true,
        }],
    },
    CommandSpec {
        name: "preview-interface",
        cmd: "preview_interface",
        aliases: &["preview_interface"],
        summary: "Preview a temporary {revision, generation, document, viewport?, screen?, hidden?, animation?} without saving or starting gameplay. Screen names a top-level widget tree; hidden lists widget ids to hide (with their subtrees) in the preview only; world (default true) false hides the project's actors so only the interface draws; animation is {name, time} and shows that document animation frozen at the time. Omit design to close it.",
        args: &[ArgSpec {
            name: "design",
            ty: "object",
            required: false,
        }],
    },
    CommandSpec {
        name: "interface-layout",
        cmd: "interface_layout",
        aliases: &["interface_layout"],
        summary: "Read the latest design geometry in physical viewport pixels, tagged by revision and generation.",
        args: &[],
    },
    CommandSpec {
        name: "interface-properties",
        cmd: "interface_properties",
        aliases: &["interface_properties"],
        summary: "List every property path SetProperty accepts with its label, group, type, choices and the widget kinds it applies to.",
        args: &[],
    },
    CommandSpec {
        name: "interface-overrides",
        cmd: "interface_overrides",
        aliases: &["interface_overrides"],
        summary: "List the fields a component instance (its root widget id) changed from its source, as `widget id: path`.",
        args: &[
            ArgSpec {
                name: "id",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "screen",
                ty: "asset path",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "begin-interface-edit",
        cmd: "begin_interface_edit",
        aliases: &["begin_interface_edit"],
        summary: "Begin a move/resize draft at the saved project revision; returns a token. With screen, the draft is that .blockui file (as screen-document shows it), written back to the file on commit.",
        args: &[
            ArgSpec {
                name: "revision",
                ty: "number",
                required: true,
            },
            ArgSpec {
                name: "screen",
                ty: "asset path",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "screen-document",
        cmd: "screen_document",
        aliases: &["screen_document"],
        summary: "A .blockui screen as the flat interface document it draws, which the designer and the interface edit commands work on.",
        args: &[ArgSpec {
            name: "path",
            ty: "asset path",
            required: true,
        }],
    },
    CommandSpec {
        name: "update-interface-edit",
        cmd: "update_interface_edit",
        aliases: &["update_interface_edit"],
        summary: "Replace the draft with Move, Resize, SetProperty {id, property: {path, value}}, Reorder {id, index: zero-based sibling position}, Batch {edits: [..]} (applied in order as one, all or nothing), Create {widget: full widget; a Canvas parent makes it free, other parents flow}, Delete {id} (removes descendants), Duplicate {id, new_id, offset?} (copies the subtree as new_id and new_id.<old id>) or Reparent {id, parent, placement: {mode: Free, offset, size} or {mode: Flow}}. SetDocument {theme?, scale?}, SetClass {name, styles|null}, SavePrefab {name, root, update_instances?} (store the subtree as a component; true rebuilds its instances and keeps widgets they changed), InstantiatePrefab {name, prefix, parent?}, DeletePrefab {name}, DetachInstance {id}, ResetInstance {id: instance root; drops its changes}, SetAnimation {name, animation: {duration, looping?, tracks: [{widget, property: Width|Height|TextSize|CornerRadius|Padding|Value|Background|TextColor, keys: [{time, value: number or #rrggbb[aa], ease?: Linear|EaseIn|EaseOut|EaseInOut}]}]} or null to delete}, ExposeProperty {prefab, name, widget, path}, ExposeSlot {prefab, name, widget}, Unexpose {prefab, name}, SetExposed {instance, name, value}, FillSlot {instance, slot, widget}, ResetField {instance, widget, path: one of interface-overrides' paths such as element.offset} and Rename {id, new_id} (follows parents, scroll targets and animation tracks in this document, not blocks or scripts). Property paths (see interface-properties): element.kind/content/anchor/modal/range, layout (object or null), style, class, bindings, actions ([{on: Click|Change, run: {Broadcast: {message}} or {SetVariable: {actor?, name, value}} or {PlayAnimation|StopAnimation: {name}}}]; $value is the new value on Change), variants ([{when: {min_width?, max_width?, min_height?, max_height?}, layout?, visible?}]; the first match for the viewport wins), items, tooltip, scroll_target, tab_index, transition, fx {opacity, offset, rotation}, world_actor. Does not save. With patch=true the reply is {document (no widgets), order (every id), widgets (new or changed)} instead of the whole document.",
        args: &[
            ArgSpec {
                name: "token",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "edit",
                ty: "object",
                required: true,
            },
            ArgSpec {
                name: "patch",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "commit-interface-edit",
        cmd: "commit_interface_edit",
        aliases: &["commit_interface_edit"],
        summary: "Commit a current draft as one saved undo step. Rejects stale transactions.",
        args: &[ArgSpec {
            name: "token",
            ty: "string",
            required: true,
        }],
    },
    CommandSpec {
        name: "cancel-interface-edit",
        cmd: "cancel_interface_edit",
        aliases: &["cancel_interface_edit"],
        summary: "Discard a draft without saving. Also accepts a stale draft token.",
        args: &[ArgSpec {
            name: "token",
            ty: "string",
            required: true,
        }],
    },
    CommandSpec {
        name: "create-screen",
        cmd: "create_screen",
        aliases: &["create_screen"],
        summary: "Write a new .blockui screen (default assets/ui/<name>.blockui) and answer its path. fromInterface=true moves the open scene's own interface into it and draws the file there instead.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: false,
            },
            ArgSpec {
                name: "name",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "fromInterface",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "create-style",
        cmd: "create_style",
        aliases: &["create_style"],
        summary: "Write a starter .blockstyle theme (default assets/ui/<name>.blockstyle) over a built-in theme and answer its path. A screen lists it in its stylesheets, or set-property target=settings path=style makes it the game's theme.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: false,
            },
            ArgSpec {
                name: "name",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "base",
                ty: "Dark|Light|HighContrast",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "read-screen",
        cmd: "read_screen",
        aliases: &["read_screen"],
        summary: "Read a .blockui screen's node tree.",
        args: &[ArgSpec {
            name: "path",
            ty: "asset path",
            required: true,
        }],
    },
    CommandSpec {
        name: "write-screen",
        cmd: "write_screen",
        aliases: &["write_screen"],
        summary: "Replace a .blockui screen's node tree; every scene drawing it redraws.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: true,
            },
            ArgSpec {
                name: "screen",
                ty: "object",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "add-screen-layer",
        cmd: "add_screen_layer",
        aliases: &["add_screen_layer"],
        summary: "Draw a .blockui screen over the open scene (scope=scene) or every scene (scope=game). open=false starts it hidden; inputs sets the screen's inputs by name. space puts it on a panel in a 3D world: on (Window, World, Actor, Head, LeftHand, RightHand), actor, position and rotation from that, width in metres, resolution, follow, face_player, on_top, clickable.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: true,
            },
            ArgSpec {
                name: "scope",
                ty: "scene|game",
                required: false,
            },
            ArgSpec {
                name: "open",
                ty: "bool",
                required: false,
            },
            ArgSpec {
                name: "inputs",
                ty: "object",
                required: false,
            },
            ArgSpec {
                name: "space",
                ty: "object",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "select-screen",
        cmd: "select_screen",
        aliases: &["select_screen"],
        summary: "Select a screen the open scene draws, to move, turn and size it in the scene view as an actor is. One on a head or a hand stands on a stand-in player there.",
        args: &[ArgSpec {
            name: "path",
            ty: "asset path",
            required: true,
        }],
    },
    CommandSpec {
        name: "place-screen",
        cmd: "place_screen",
        aliases: &["place_screen"],
        summary: "Set where a screen the open scene draws stands in a 3D world, leaving whether it is open and its inputs alone: the same space as add-screen-layer's.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: true,
            },
            ArgSpec {
                name: "space",
                ty: "object",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "remove-screen-layer",
        cmd: "remove_screen_layer",
        aliases: &["remove_screen_layer"],
        summary: "Stop drawing a .blockui screen over the open scene or every scene; the file stays.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: true,
            },
            ArgSpec {
                name: "scope",
                ty: "scene|game",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "set-interface",
        cmd: "set_interface",
        aliases: &["set_interface"],
        summary: "Save the interface designer document, including widgets, styles, bindings and prefabs.",
        args: &[ArgSpec {
            name: "document",
            ty: "object",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-sound-mixer",
        cmd: "set_sound_mixer",
        aliases: &["set_sound_mixer"],
        summary: "Set the saved mix: master, music and effects gains, linear 0-2.",
        args: &[ArgSpec {
            name: "mixer",
            ty: "object",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-soundscape",
        cmd: "set_soundscape",
        aliases: &["set_soundscape"],
        summary: "Replace the scene soundscape including weather, ducking, underwater, reverb, occlusion, hearing cues, strict_emitters, finish_room_echo, prioritize_audible_weather and the optional two-stem desktop score.",
        args: &[ArgSpec {
            name: "soundscape",
            ty: "object",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-sky",
        cmd: "set_sky",
        aliases: &["set_sky"],
        summary: "Set the 3D sky: kind (Flat, Physical, Gradient, Hdri), sun placement, each kind's settings, background/reflections/lighting, stars and aurora.",
        args: &[ArgSpec {
            name: "sky",
            ty: "object",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-fog",
        cmd: "set_fog",
        aliases: &["set_fog"],
        summary: "Set the 3D air: height fog, volumetric fog (froxels lit by sun, moon and lights) and aerial perspective.",
        args: &[ArgSpec {
            name: "fog",
            ty: "object",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-clouds",
        cmd: "set_clouds",
        aliases: &["set_clouds"],
        summary: "Set volumetric clouds: shape, altitude, erosion, lighting, shadows and quality.",
        args: &[ArgSpec {
            name: "clouds",
            ty: "object",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-lighting-2d",
        cmd: "set_lighting_2d",
        aliases: &["set_lighting_2d"],
        summary: "Set the 2D lighting: on/off, ambient color and level, the lights-off height, and the time-of-day ramp.",
        args: &[ArgSpec {
            name: "lighting",
            ty: "object",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-post-2d",
        cmd: "set_post_2d",
        aliases: &["set_post_2d"],
        summary: "Set the 2D post look: pixelation, color levels or a palette, dither, outline and the CRT preset (scanlines, curvature, vignette, mask), with an optional split for comparing.",
        args: &[ArgSpec {
            name: "post",
            ty: "object",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-camera-2d",
        cmd: "set_camera_2d",
        aliases: &["set_camera_2d"],
        summary: "Set the 2D camera rules: axis locks, world bounds with a soft edge, zoom or view height, pixel snap, roll and shake.",
        args: &[ArgSpec {
            name: "camera",
            ty: "object",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-cloud-layers",
        cmd: "set_cloud_layers",
        aliases: &["set_cloud_layers"],
        summary: "Set the planar cloud layers (up to 4): coverage texture or seeded FBM, coverage, contrast, tiling, opacity, altitude, parallax, tints and ramps, horizon fade, scroll, wind, flow map and spin.",
        args: &[ArgSpec {
            name: "layers",
            ty: "[layer objects]",
            required: true,
        }],
    },
    CommandSpec {
        name: "paint-cloud-layer",
        cmd: "paint_cloud_layer",
        aliases: &["paint_cloud_layer"],
        summary: "Paint a stroke into a cloud layer's coverage (assets/clouds/layer-N.png): layer index from 0, brush {tool: Cloud|Eraser|Blur|Advect, radius, strength, falloff}, points [[u,v],...] across the tile.",
        args: &[
            ArgSpec {
                name: "layer",
                ty: "number",
                required: true,
            },
            ArgSpec {
                name: "brush",
                ty: "object {tool, radius, strength, falloff}",
                required: true,
            },
            ArgSpec {
                name: "points",
                ty: "[[u, v]]",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "bake-cloud-noise",
        cmd: "bake_cloud_noise",
        aliases: &["bake_cloud_noise"],
        summary: "Bake the clouds' shape and erosion noise from the cloud seed into assets/clouds/*.png volume strips and point the clouds at them.",
        args: &[],
    },
    CommandSpec {
        name: "set-lightning",
        cmd: "set_lightning",
        aliases: &["set_lightning"],
        summary: "Set lightning: flash light, sky pulse, thunder, and the random-strike storm (rate a minute, region box).",
        args: &[ArgSpec {
            name: "lightning",
            ty: "object",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-wind",
        cmd: "set_wind",
        aliases: &["set_wind"],
        summary: "Set the wind: direction (degrees clockwise from north), speed, gusts, log-law profile, storm 0-1, and the clouds' drift, erosion, layer scroll, time-lapse and seed.",
        args: &[ArgSpec {
            name: "wind",
            ty: "object",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-director",
        cmd: "set_director",
        aliases: &["set_director"],
        summary: "Set the time-of-day and weather director: enabled, time_of_day (0-24), day_length seconds per day (0 freezes), loop_enabled, one 24h Bezier track per dial (sun/moon azimuth and elevation, exposure, temperature, fog_density, cloud_coverage, cloud_type, precipitation, wetness, wind_speed, wind_direction, aurora_kp, lut_weight; each {keys: [{time, value, in_tangent, out_tangent}], loop_enabled}) and presets (Clear, Overcast, Storm, Sunset, Night built in, plus project ones).",
        args: &[ArgSpec {
            name: "director",
            ty: "object",
            required: true,
        }],
    },
    CommandSpec {
        name: "apply-director-preset",
        cmd: "apply_director_preset",
        aliases: &["apply_director_preset"],
        summary: "Replace the director with a keyframe preset (dawn, noon, dusk or midnight): a sun track through that moment plus matching exposure, fog and cloud tracks.",
        args: &[ArgSpec {
            name: "preset",
            ty: "dawn|noon|dusk|midnight",
            required: true,
        }],
    },
    CommandSpec {
        name: "save-director-preset",
        cmd: "save_director_preset",
        aliases: &["save_director_preset"],
        summary: "Copy a weather preset (a project one, or a built-in like Storm) to a project preset under a new name, replacing the project preset of that name when one exists.",
        args: &[
            ArgSpec {
                name: "name",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "from",
                ty: "string",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "set-locale",
        cmd: "set_locale",
        aliases: &["set_locale"],
        summary: "Write one localized string: the text a key reads in a language. A blank text removes the language's entry instead.",
        args: &[
            ArgSpec {
                name: "key",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "language",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "text",
                ty: "string",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "remove-locale",
        cmd: "remove_locale",
        aliases: &["remove_locale"],
        summary: "Forget one localized text key in every language.",
        args: &[ArgSpec {
            name: "key",
            ty: "string",
            required: true,
        }],
    },
    CommandSpec {
        name: "remove-language",
        cmd: "remove_language",
        aliases: &["remove_language"],
        summary: "Forget one language everywhere, plus as the default when it was.",
        args: &[ArgSpec {
            name: "language",
            ty: "string",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-default-language",
        cmd: "set_default_language",
        aliases: &["set_default_language"],
        summary: "Set the language a fresh run speaks. Empty reads as English.",
        args: &[ArgSpec {
            name: "language",
            ty: "string",
            required: true,
        }],
    },
    CommandSpec {
        name: "list-locales",
        cmd: "list_locales",
        aliases: &["list_locales"],
        summary: "Every language with at least one string, plus the default first.",
        args: &[],
    },
    CommandSpec {
        name: "save-slots",
        cmd: "save_slots",
        aliases: &["save_slots"],
        summary: "Every save slot with a file on disk for the open project, default first. A slot name doubles as a profile name.",
        args: &[],
    },
    CommandSpec {
        name: "delete-save-slot",
        cmd: "delete_save_slot",
        aliases: &["delete_save_slot"],
        summary: "Delete one save slot's file for the open project without touching the live run.",
        args: &[ArgSpec {
            name: "slot",
            ty: "string",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-vfx",
        cmd: "set_vfx",
        aliases: &["set_vfx"],
        summary: "Set the particle budget (live particles across every emitter) and cpu_only, which keeps every emitter off the GPU.",
        args: &[ArgSpec {
            name: "vfx",
            ty: "object",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-quality",
        cmd: "set_quality",
        aliases: &["set_quality"],
        summary: "Set rendering quality: preset (Low, Medium, High, Ultra), resolution_scale, dynamic_resolution, min_scale, target_ms, auto_drop, over_budget_frames, upscaler (Spatial, Taa, Dlss), dlss_mode, sharpness, vr_edges (Full, Softer, Softest), vr_mode (Default, Battery, Clarity, Balanced, Performance) and vr_refresh_hz (0 uses the mode).",
        args: &[ArgSpec {
            name: "quality",
            ty: "object",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-post-process",
        cmd: "set_post_process",
        aliases: &["set_post_process"],
        summary: "Set the camera's post chain: exposure_ev and auto_exposure, tonemapping and tone (toe, shoulder), bloom (threshold, knee, scatter, dirt), grading (white balance, lift/gamma/gain, saturation, contrast, lut), vignette, depth_of_field, motion_blur, ao (radius, intensity), ssr, chromatic_aberration, grain and sharpen.",
        args: &[ArgSpec {
            name: "post",
            ty: "object",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-display-output",
        cmd: "set_display_output",
        aliases: &["set_display_output"],
        summary: "Set the output signal (Sdr, Hdr10, Scrgb), peak_nits and paper_white_nits.",
        args: &[ArgSpec {
            name: "display",
            ty: "object",
            required: true,
        }],
    },
    // ── Actors ────────────────────────────────────────────────────────────
    CommandSpec {
        name: "select-actor",
        cmd: "select_actor",
        aliases: &["select_actor"],
        summary: "Choose whose canvas the editor shows; an empty id clears selection.",
        args: &[A],
    },
    CommandSpec {
        name: "add-actor",
        cmd: "add_actor",
        aliases: &["add_actor"],
        summary: "Add an actor with a default look for the shape.",
        args: &[
            ArgSpec {
                name: "shape",
                ty: "Rect|Circle|Image|Cuboid|Sphere|Capsule|Plane",
                required: true,
            },
            ArgSpec {
                name: "name",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "duplicate-actor",
        cmd: "duplicate_actor",
        aliases: &["duplicate_actor"],
        summary: "Copy an actor (blocks, components) under a fresh id.",
        args: &[A],
    },
    CommandSpec {
        name: "create-prefab",
        cmd: "create_prefab",
        aliases: &["create_prefab"],
        summary: "Save an actor as a .blockprefab (default assets/prefabs/<name>.blockprefab) and make it the first instance.",
        args: &[
            A,
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "instantiate-prefab",
        cmd: "instantiate_prefab",
        aliases: &["instantiate_prefab", "place-prefab"],
        summary: "Place a prefab in the open scene; answers the new actor's id.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: true,
            },
            ArgSpec {
                name: "position",
                ty: "[x, y, z]",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "apply-prefab",
        cmd: "apply_prefab",
        aliases: &["apply_prefab"],
        summary: "Write an instance's state into its prefab and rebuild every other instance (their overrides stay).",
        args: &[A],
    },
    CommandSpec {
        name: "revert-prefab",
        cmd: "revert_prefab",
        aliases: &["revert_prefab"],
        summary: "Drop one override (path like Look.visual) or all of them, taking the prefab's values back.",
        args: &[
            A,
            ArgSpec {
                name: "path",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "unpack-prefab",
        cmd: "unpack_prefab",
        aliases: &["unpack_prefab"],
        summary: "Keep an instance as it is but forget its prefab.",
        args: &[A],
    },
    CommandSpec {
        name: "create-environment-asset",
        cmd: "create_environment_asset",
        aliases: &["create_environment_asset", "save-environment"],
        summary: "Save the open scene's look (sky, lighting, fog, clouds, wind, post, 2D look) as a .blockenv (default assets/environments/<scene>.blockenv) and make the scene follow it.",
        args: &[ArgSpec {
            name: "path",
            ty: "asset path",
            required: false,
        }],
    },
    CommandSpec {
        name: "assign-environment",
        cmd: "assign_environment",
        aliases: &["assign_environment", "use-environment"],
        summary: "Make the open scene follow a .blockenv file, taking its whole look.",
        args: &[ArgSpec {
            name: "path",
            ty: "asset path",
            required: true,
        }],
    },
    CommandSpec {
        name: "apply-environment",
        cmd: "apply_environment",
        aliases: &["apply_environment"],
        summary: "Write the open scene's look into its .blockenv and rebuild every other scene following it (their overrides stay).",
        args: &[],
    },
    CommandSpec {
        name: "revert-environment",
        cmd: "revert_environment",
        aliases: &["revert_environment"],
        summary: "Drop one environment override (path like fog.height or background) or all of them.",
        args: &[ArgSpec {
            name: "path",
            ty: "string",
            required: false,
        }],
    },
    CommandSpec {
        name: "unlink-environment",
        cmd: "unlink_environment",
        aliases: &["unlink_environment"],
        summary: "Keep the open scene's look but stop it following its .blockenv.",
        args: &[],
    },
    CommandSpec {
        name: "create-material-asset",
        cmd: "create_material_asset",
        aliases: &["create_material_asset", "save-material"],
        summary: "Save an actor's material as a .blockmaterial (default assets/materials/<name>.blockmaterial) and make the actor follow it.",
        args: &[
            A,
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "assign-material",
        cmd: "assign_material",
        aliases: &["assign_material", "use-material"],
        summary: "Make an actor's material follow a .blockmaterial file.",
        args: &[
            A,
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "apply-material",
        cmd: "apply_material",
        aliases: &["apply_material"],
        summary: "Write an actor's material into its file and rebuild every other actor following it (their overrides stay).",
        args: &[A],
    },
    CommandSpec {
        name: "revert-material",
        cmd: "revert_material",
        aliases: &["revert_material"],
        summary: "Drop one material override (path like roughness or shader.source) or all of them.",
        args: &[
            A,
            ArgSpec {
                name: "path",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "unlink-material",
        cmd: "unlink_material",
        aliases: &["unlink_material"],
        summary: "Keep an actor's material as it is but stop it following its file.",
        args: &[A],
    },
    CommandSpec {
        name: "list-captures",
        cmd: "list_captures",
        aliases: &["list_captures"],
        summary: "The captures of real places this project keeps, and which of them are in the scene.",
        args: &[],
    },
    CommandSpec {
        name: "create-capture",
        cmd: "create_capture",
        aliases: &["create_capture"],
        summary: "Make an empty capture for photos, depth maps and scans of one place. It is kept under references/, which no game carries.",
        args: &[ArgSpec {
            name: "name",
            ty: "string",
            required: true,
        }],
    },
    CommandSpec {
        name: "read-capture",
        cmd: "read_capture",
        aliases: &["read_capture"],
        summary: "A capture's whole document, what its marks and rulers say of its size, and what is missing.",
        args: &[ArgSpec {
            name: "capture",
            ty: "path of a .blockcapture (list-captures)",
            required: true,
        }],
    },
    CommandSpec {
        name: "add-capture-files",
        cmd: "add_capture_files",
        aliases: &["add_capture_files"],
        summary: "Copy photos, depth maps, scans, splats or a camera list (COLMAP cameras.txt and images.txt, or transforms.json) into a capture. A photo and a depth map of one name become one shot.",
        args: &[
            ArgSpec {
                name: "capture",
                ty: "path of a .blockcapture (list-captures)",
                required: true,
            },
            ArgSpec {
                name: "files",
                ty: "[source paths]",
                required: true,
            },
            ArgSpec {
                name: "about",
                ty: "object {focal?, centre?, step?, off?, far?, range?, stood?, pose?, pass?, held?, kind?: photo|depth|scan|splats|cameras}",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "edit-capture",
        cmd: "edit_capture",
        aliases: &["edit_capture"],
        summary: "Change parts of a capture's document: leave {basis, note, share}, marks, rulers, level, size_from, region, cell, land, stereo, shots, decisions by piece id, added. Objects are joined, null takes away. Refused when it isn't at that revision any more.",
        args: &[
            ArgSpec {
                name: "capture",
                ty: "path of a .blockcapture (list-captures)",
                required: true,
            },
            ArgSpec {
                name: "change",
                ty: "object with the parts that change",
                required: true,
            },
            ArgSpec {
                name: "revision",
                ty: "number the document was read at",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "undo-capture",
        cmd: "undo_capture",
        aliases: &["undo_capture"],
        summary: "Take the last change of a capture's document back.",
        args: &[ArgSpec {
            name: "capture",
            ty: "path of a .blockcapture (list-captures)",
            required: true,
        }],
    },
    CommandSpec {
        name: "work-out-capture",
        cmd: "work_out_capture",
        aliases: &["work_out_capture"],
        summary: "Work a capture out into pieces: what each is, what it rests on, what nobody saw. Changes nothing in the scene.",
        args: &[ArgSpec {
            name: "capture",
            ty: "path of a .blockcapture (list-captures)",
            required: true,
        }],
    },
    CommandSpec {
        name: "same-capture-piece",
        cmd: "same_capture_piece",
        aliases: &["same_capture_piece"],
        summary: "Say which piece of before a new one is, when it could be more than one. Leave was out when it is new.",
        args: &[
            ArgSpec {
                name: "capture",
                ty: "path of a .blockcapture (list-captures)",
                required: true,
            },
            ArgSpec {
                name: "piece",
                ty: "piece id",
                required: true,
            },
            ArgSpec {
                name: "was",
                ty: "piece id of before",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "view-capture",
        cmd: "view_capture",
        aliases: &["view_capture"],
        summary: "A picture of a capture as PNG: how it looks, what it rests on, its pieces, what stops a body, splats, or a shot's photo.",
        args: &[
            ArgSpec {
                name: "capture",
                ty: "path of a .blockcapture (list-captures)",
                required: true,
            },
            ArgSpec {
                name: "look",
                ty: "object {mode?: look|support|pieces|solids|splats|photo, shot?, yaw?, pitch?, far?, at?, size?, piece?, pick?: [x, y]}",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "check-capture",
        cmd: "check_capture",
        aliases: &["check_capture"],
        summary: "Hold the pieces against shots that were kept out, and what stops a body against what the shots looked through. Changes nothing.",
        args: &[
            ArgSpec {
                name: "capture",
                ty: "path of a .blockcapture (list-captures)",
                required: true,
            },
            ArgSpec {
                name: "body",
                ty: "object {radius, height, step}",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "adopt-capture",
        cmd: "adopt_capture",
        aliases: &["adopt_capture"],
        summary: "Put a capture's pieces in the scene as ordinary actors, or bring them up to date. Parts of a piece that somebody changed stay as they are, unless again names it.",
        args: &[
            ArgSpec {
                name: "capture",
                ty: "path of a .blockcapture (list-captures)",
                required: true,
            },
            ArgSpec {
                name: "revision",
                ty: "number the pieces were looked at",
                required: true,
            },
            ArgSpec {
                name: "again",
                ty: "[piece ids]",
                required: false,
            },
            ArgSpec {
                name: "plan",
                ty: "boolean: only say what would change",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "try-capture",
        cmd: "try_capture",
        aliases: &["try_capture"],
        summary: "Walk a body through every opening of an adopted capture in a world of its own, with real physics. Changes nothing.",
        args: &[ArgSpec {
            name: "capture",
            ty: "path of a .blockcapture (list-captures)",
            required: true,
        }],
    },
    CommandSpec {
        name: "capture-land-reference",
        cmd: "capture_land_reference",
        aliases: &["capture_land_reference"],
        summary: "Save the ground a capture saw as an example that a world graph can be matched to. Ground nobody saw is left unknown.",
        args: &[ArgSpec {
            name: "capture",
            ty: "path of a .blockcapture (list-captures)",
            required: true,
        }],
    },
    CommandSpec {
        name: "delete-capture",
        cmd: "delete_capture",
        aliases: &["delete_capture"],
        summary: "Delete a capture's document and raw files from the disk. What was adopted from it stays.",
        args: &[ArgSpec {
            name: "capture",
            ty: "path of a .blockcapture (list-captures)",
            required: true,
        }],
    },
    CommandSpec {
        name: "create-machine",
        cmd: "create_machine",
        aliases: &["create_machine"],
        summary: "Make an empty machine: an actor with a Machine, to add parts to. Machines are 3D.",
        args: &[
            ArgSpec {
                name: "name",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "at",
                ty: "[x, y, z] in the world",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "add-machine-part",
        cmd: "add_machine_part",
        aliases: &["add_machine_part"],
        summary: "Add a part to a machine: one made from a kit, an actor of the scene that already is one (its hinge, slider, kinematic body or trigger says what it does), or one that is nowhere in the world. A crate becomes cargo.",
        args: &[
            A,
            ArgSpec {
                name: "kit",
                ty: "door|gate|lift|platform|turntable|lever|button|plate|crate|lamp|tank, or {kit, wide?, high?, deep?, long?, open?, run?, rise?}",
                required: false,
            },
            ArgSpec {
                name: "actor",
                ty: "id or name of an actor in the scene",
                required: false,
            },
            ArgSpec {
                name: "does",
                ty: "object {kind: control|plate|mover|logic|light|store|flow, ...}",
                required: false,
            },
            ArgSpec {
                name: "name",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "at",
                ty: "[x, y, z] in the world: the floor under it",
                required: false,
            },
            ArgSpec {
                name: "turn",
                ty: "degrees round",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "remove-machine-part",
        cmd: "remove_machine_part",
        aliases: &["remove_machine_part"],
        summary: "Take a part out of a machine, with its wires and rules. Its actor stays unless andActor is on.",
        args: &[
            A,
            ArgSpec {
                name: "part",
                ty: "part id",
                required: true,
            },
            ArgSpec {
                name: "andActor",
                ty: "boolean (default: off)",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "wire-machine",
        cmd: "wire_machine",
        aliases: &["wire_machine"],
        summary: "Join an output of one part to an input of another: signals to signals, shafts to shafts, stock to stock. check-machine lists the ports.",
        args: &[
            A,
            ArgSpec {
                name: "from",
                ty: "part.output, such as lever.on",
                required: true,
            },
            ArgSpec {
                name: "to",
                ty: "part.input, such as gate.drive",
                required: true,
            },
            ArgSpec {
                name: "ratio",
                ty: "number (shafts only: how far the far end goes for each metre or degree)",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "unwire-machine",
        cmd: "unwire_machine",
        aliases: &["unwire_machine"],
        summary: "Take a wire out of a machine.",
        args: &[
            A,
            ArgSpec {
                name: "wire",
                ty: "wire id",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "edit-machine",
        cmd: "edit_machine",
        aliases: &["edit_machine"],
        summary: "Replace a machine's whole document. Refused when the machine isn't at that revision any more.",
        args: &[
            A,
            ArgSpec {
                name: "machine",
                ty: "object (see the Machine component)",
                required: true,
            },
            ArgSpec {
                name: "revision",
                ty: "number the document was read at",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "open-machine",
        cmd: "open_machine",
        aliases: &["open_machine"],
        summary: "Draw a machine in the scene view and follow it while the game runs. Leave actorId out to stop.",
        args: &[ArgSpec {
            name: "actorId",
            ty: "id",
            required: false,
        }],
    },
    CommandSpec {
        name: "check-machine",
        cmd: "check_machine",
        aliases: &["check_machine"],
        summary: "What is wrong with a machine, the shortest way through it and the shortest way to get stuck. Works through every state it can get into, and changes nothing.",
        args: &[A],
    },
    CommandSpec {
        name: "offer-machines",
        cmd: "offer_machines",
        aliases: &["offer_machines"],
        summary: "Work out whole machines that get a player from one place to another past a wall, a gap or a climb. Every offer was checked and played through. Nothing is added until take-machine-offer.",
        args: &[ArgSpec {
            name: "brief",
            ty: "object {places: [actor, actor, ...], name?, locks?: [lever|timer|order|crate|charge|airlock], steps?, seed?, offers?}",
            required: true,
        }],
    },
    CommandSpec {
        name: "show-machine-offer",
        cmd: "show_machine_offer",
        aliases: &["show_machine_offer"],
        summary: "Outline an offer in the scene view. Leave offer out to show none.",
        args: &[ArgSpec {
            name: "offer",
            ty: "offer id",
            required: false,
        }],
    },
    CommandSpec {
        name: "take-machine-offer",
        cmd: "take_machine_offer",
        aliases: &["take_machine_offer"],
        summary: "Add an offer to the scene as ordinary actors. Refused when the scene changed since it was worked out.",
        args: &[ArgSpec {
            name: "offer",
            ty: "offer id",
            required: true,
        }],
    },
    CommandSpec {
        name: "repair-machine",
        cmd: "repair_machine",
        aliases: &["repair_machine"],
        summary: "Look for the smallest changes that make a machine work while keeping everything its author insists on. Changes nothing.",
        args: &[A],
    },
    CommandSpec {
        name: "use-machine-repair",
        cmd: "use_machine_repair",
        aliases: &["use_machine_repair"],
        summary: "Make one of the changes repair-machine found.",
        args: &[
            A,
            ArgSpec {
                name: "repair",
                ty: "number: its place in the list, from 0",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "try-machine",
        cmd: "try_machine",
        aliases: &["try_machine"],
        summary: "Play the shortest way through a machine in a world of its own, with real physics and someone who walks it. Changes nothing.",
        args: &[A],
    },
    CommandSpec {
        name: "create-planet",
        cmd: "create_planet",
        aliases: &["create_planet"],
        summary: "Make a round world from a starter and stand it in the open 3D scene. Radius is in metres, 60 to 65536; at is the latitude and longitude that comes to the scene's origin.",
        args: &[
            ArgSpec {
                name: "name",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "starter",
                ty: "Temperate | Ocean | Desert | Ice | Moon",
                required: false,
            },
            ArgSpec {
                name: "radius",
                ty: "number",
                required: false,
            },
            ArgSpec {
                name: "seed",
                ty: "int",
                required: false,
            },
            ArgSpec {
                name: "add",
                ty: "bool",
                required: false,
            },
            ArgSpec {
                name: "at",
                ty: "[latitude, longitude]",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "copy-planet",
        cmd: "copy_planet",
        aliases: &["copy_planet"],
        summary: "Copy a planet into another one with a body id of its own.",
        args: &[
            ArgSpec {
                name: "body",
                ty: "body id or name",
                required: true,
            },
            ArgSpec {
                name: "name",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "remove-planet",
        cmd: "remove_planet",
        aliases: &["remove_planet"],
        summary: "Take a planet out of the project. One that a scene shows needs force, which takes it out of the scenes too.",
        args: &[
            ArgSpec {
                name: "body",
                ty: "body id or name",
                required: true,
            },
            ArgSpec {
                name: "force",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "change-planet",
        cmd: "change_planet",
        aliases: &["change_planet"],
        summary: "Change a planet in one undo step, all of it or nothing. Each change is {do: set, at: land.mountainHeight, to: 300}, {do: feature, feature: {name, kind: Peak|Ridge|Stack|Plain|Basin|Island|Crater, at, size, height, turn, long}}, {do: site, site: {name, at, cells, down, up}}, {do: remove, id}, {do: stroke, act: Raise|Level|Soften|PaintShore|PaintLow|PaintRock|PaintSnow, size, amount, along} or {do: dig, site, fill, from, to, size}. Answers the ids it made.",
        args: &[
            ArgSpec {
                name: "body",
                ty: "body id or name",
                required: true,
            },
            ArgSpec {
                name: "changes",
                ty: "[object, ...]",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "add-planet",
        cmd: "add_planet",
        aliases: &["add_planet"],
        summary: "Stand a planet in the open scene so that a place on its ground is at the scene's origin, or put it in the sky where its motion has it. The one that was there is moved.",
        args: &[
            ArgSpec {
                name: "body",
                ty: "body id or name",
                required: true,
            },
            ArgSpec {
                name: "at",
                ty: "[latitude, longitude]",
                required: false,
            },
            ArgSpec {
                name: "stands",
                ty: "Here | Sky",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "check-planet",
        cmd: "check_planet",
        aliases: &["check_planet"],
        summary: "Answer a planet's whole document, its problems and warnings, how high and deep its ground goes, and the scenes it is in.",
        args: &[ArgSpec {
            name: "body",
            ty: "body id or name",
            required: true,
        }],
    },
    CommandSpec {
        name: "watch-planet",
        cmd: "watch_planet",
        aliases: &["watch_planet"],
        summary: "Show a planet in the scene view: from orbit, its levels of detail, seams, the ground that can be stood on and the pull. `status.planet` then says what is drawn, whether it is whole and how many edges meet nothing. Leave body out to stop.",
        args: &[
            ArgSpec {
                name: "body",
                ty: "body id",
                required: false,
            },
            ArgSpec {
                name: "fromOrbit",
                ty: "bool",
                required: false,
            },
            ArgSpec {
                name: "levels",
                ty: "bool",
                required: false,
            },
            ArgSpec {
                name: "seams",
                ty: "bool",
                required: false,
            },
            ArgSpec {
                name: "support",
                ty: "bool",
                required: false,
            },
            ArgSpec {
                name: "gravity",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "hold-planet-tool",
        cmd: "hold_planet_tool",
        aliases: &["hold_planet_tool"],
        summary: "Choose what the Planet scene tool does on the ground. Size is metres from the middle to the edge; amount is metres, or a share for soften. Kind is for feature, chosen is the landmark or dig site that move moves.",
        args: &[
            ArgSpec {
                name: "tool",
                ty: "raise | lower | level | soften | paintShore | paintLow | paintRock | paintSnow | dig | fill | feature | move | stand",
                required: true,
            },
            ArgSpec {
                name: "size",
                ty: "number",
                required: false,
            },
            ArgSpec {
                name: "amount",
                ty: "number",
                required: false,
            },
            ArgSpec {
                name: "kind",
                ty: "Peak | Ridge | Stack | Plain | Basin | Island | Crater",
                required: false,
            },
            ArgSpec {
                name: "chosen",
                ty: "id",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "stroke-planet",
        cmd: "stroke_planet",
        aliases: &["stroke_planet"],
        summary: "Use the planet tool in hand over latitudes and longitudes, as a drag over the ground would.",
        args: &[
            ArgSpec {
                name: "body",
                ty: "body id or name",
                required: true,
            },
            ArgSpec {
                name: "along",
                ty: "[[latitude, longitude], ...]",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "export-planet",
        cmd: "export_planet",
        aliases: &["export_planet"],
        summary: "Write a planet to a .blockplanet file, to use in another project.",
        args: &[
            ArgSpec {
                name: "body",
                ty: "body id or name",
                required: true,
            },
            ArgSpec {
                name: "path",
                ty: "path",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "import-planet",
        cmd: "import_planet",
        aliases: &["import_planet"],
        summary: "Bring a .blockplanet file into the project. A newer format or a broken planet is refused and changes nothing. With replace, one with the same body id takes the place of the planet that is here.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "path",
                required: true,
            },
            ArgSpec {
                name: "replace",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "create-star-system",
        cmd: "create_star_system",
        aliases: &["create_star_system"],
        summary: "Put a star in the project with its planets round it, so that they move by their own gravity. What their Motion says is kept for when the system is off.",
        args: &[],
    },
    CommandSpec {
        name: "remove-star-system",
        cmd: "remove_star_system",
        aliases: &["remove_star_system"],
        summary: "Take the star system out of the project: planets go as their own Motion says again.",
        args: &[],
    },
    CommandSpec {
        name: "change-star-system",
        cmd: "change_star_system",
        aliases: &["change_star_system"],
        summary: "Change the star system in one undo step, all of it or nothing. Each change is {do: set, at: bodies.star-1.star.power, to: 2e15} (to: null takes out what may be missing), {do: body, body: {name, mass, radius, start: {orbit: {around, size, stretch, tilt}} or {placed: {at, velocity}}, spin: {day, lean}, star, tide, climate}}, {do: post, post: {name, body, at}}, {do: region, region: {region, post, light, warmth, shade}}, {do: free, body}, {do: bind, body, around}, {do: phase, body} or {do: remove, at: bodies.body-4}. Metres, kilograms, seconds, degrees and watts. Answers the ids it made.",
        args: &[
            ArgSpec {
                name: "changes",
                ty: "[object, ...]",
                required: true,
            },
            ArgSpec {
                name: "digest",
                ty: "string (from check-star-system: change only that very system)",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "check-star-system",
        cmd: "check_star_system",
        aliases: &["check_star_system"],
        summary: "Answer what is wrong with the star system and what its numbers come to: how hard each body pulls, how fast one has to go to leave it and how long its orbit takes.",
        args: &[],
    },
    CommandSpec {
        name: "preview-star-system",
        cmd: "preview_star_system",
        aliases: &["preview_star_system"],
        summary: "Work out where every body would go if nobody did anything, and the next eclipse each light post sees. A forecast: it changes nothing, and is turned down when the system changed meanwhile.",
        args: &[
            ArgSpec {
                name: "seconds",
                ty: "number",
                required: false,
            },
            ArgSpec {
                name: "points",
                ty: "number",
                required: false,
            },
            ArgSpec {
                name: "around",
                ty: "body id",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "watch-star-system",
        cmd: "watch_star_system",
        aliases: &["watch_star_system"],
        summary: "Have `status.system` say how the star system goes, and show the scene as it would be so many seconds from the start while nothing plays.",
        args: &[
            ArgSpec {
                name: "on",
                ty: "bool",
                required: true,
            },
            ArgSpec {
                name: "ahead",
                ty: "seconds",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "ask-star-system",
        cmd: "ask_star_system",
        aliases: &["ask_star_system"],
        summary: "Ask the star system of the running game for something: {pause: true}, {speed: 60}, {step: 30}, startOver, or {change: {seen: generation, change: {mass: {body, kilograms}} or {power: {body, watts}} or {push: {body, by}} or {remove: {body}}}}. Nothing of it gets into the project.",
        args: &[ArgSpec {
            name: "ask",
            ty: "object",
            required: true,
        }],
    },
    CommandSpec {
        name: "export-star-system",
        cmd: "export_star_system",
        aliases: &["export_star_system"],
        summary: "Write the star system to a .blocksystem file, to use in another project.",
        args: &[ArgSpec {
            name: "path",
            ty: "path",
            required: true,
        }],
    },
    CommandSpec {
        name: "import-star-system",
        cmd: "import_star_system",
        aliases: &["import_star_system"],
        summary: "Bring a .blocksystem file into the project. A newer format or a broken system is refused and changes nothing.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "path",
                required: true,
            },
            ArgSpec {
                name: "replace",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "create-creature-family",
        cmd: "create_creature_family",
        aliases: &["create_creature_family"],
        summary: "Add a family of made-up creatures to the living world: a recipe, a few to begin with, and whatever they need to live that isn't there yet (a kind, food, a region, rules). Everything it adds is ordinary and can be edited.",
        args: &[
            ArgSpec {
                name: "starter",
                ty: "crawler|strider|reed (default: crawler)",
                required: false,
            },
            ArgSpec {
                name: "name",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "region",
                ty: "region id (default: the first)",
                required: false,
            },
            ArgSpec {
                name: "stuff",
                ty: "[food, hard material, name of the actors it feeds at] (default: [nectar, shell, Feeder])",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "edit-creature-family",
        cmd: "edit_creature_family",
        aliases: &["edit_creature_family"],
        summary: "Replace a whole family: {id, name, kind, body: record|real, most, recipe: {root, parts, genes, breeding, mind}, starts}. Those alive keep the recipe they were born under. Refused when `was` isn't its mark any more.",
        args: &[
            ArgSpec {
                name: "id",
                ty: "family id",
                required: true,
            },
            ArgSpec {
                name: "family",
                ty: "object, as in living.creatures.families",
                required: true,
            },
            ArgSpec {
                name: "was",
                ty: "mark from check-creature-family",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "remove-creature-family",
        cmd: "remove_creature_family",
        aliases: &["remove_creature_family"],
        summary: "Take a family out, with the rules that are only for its kind.",
        args: &[ArgSpec {
            name: "id",
            ty: "family id",
            required: true,
        }],
    },
    CommandSpec {
        name: "check-creature-family",
        cmd: "check_creature_family",
        aliases: &["check_creature_family"],
        summary: "What is wrong with a family, the body it grows, its measures and what isn't known about it yet. Changes nothing.",
        args: &[ArgSpec {
            name: "id",
            ty: "family id",
            required: true,
        }],
    },
    CommandSpec {
        name: "propose-creatures",
        cmd: "propose_creatures",
        aliases: &["propose_creatures"],
        summary: "Offer variants of a family that keep every limit, or say what the others failed on. Locked genes stay. Nothing is added until adopt-creature-variant.",
        args: &[
            ArgSpec {
                name: "id",
                ty: "family id",
                required: true,
            },
            ArgSpec {
                name: "wish",
                ty: "{how?: sample|nudge, count?, seed?, keep?: [gene], bounds?: [{measure: parts|feet|eyes|leaves|height|width|length|grams|speed|cost, least?, most?}], prefer?: measure}",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "edit-creature-variant",
        cmd: "edit_creature_variant",
        aliases: &["edit_creature_variant"],
        summary: "Set some genes of an offered variant by hand and look at it anew. Answers it under its new id.",
        args: &[
            ArgSpec {
                name: "variant",
                ty: "variant id",
                required: true,
            },
            ArgSpec {
                name: "genes",
                ty: "object {gene id: number}",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "reject-creature-variant",
        cmd: "reject_creature_variant",
        aliases: &["reject_creature_variant"],
        summary: "Turn a variant down. It isn't offered again while the family's recipe stays as it is.",
        args: &[ArgSpec {
            name: "variant",
            ty: "variant id",
            required: true,
        }],
    },
    CommandSpec {
        name: "adopt-creature-variant",
        cmd: "adopt_creature_variant",
        aliases: &["adopt_creature_variant"],
        summary: "Take a variant: into its own family for newcomers from now on, or, with a name, as a family of its own. Refused when the family changed since it was made.",
        args: &[
            ArgSpec {
                name: "variant",
                ty: "variant id",
                required: true,
            },
            ArgSpec {
                name: "name",
                ty: "new name",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "place-creature",
        cmd: "place_creature",
        aliases: &["place_creature"],
        summary: "Put a whole body of a family or a variant into the open 3D scene as ordinary actors, bodies and joints. The living world knows nothing of it.",
        args: &[
            ArgSpec {
                name: "id",
                ty: "family id",
                required: false,
            },
            ArgSpec {
                name: "variant",
                ty: "variant id",
                required: false,
            },
            ArgSpec {
                name: "name",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "at",
                ty: "[x, y, z] in the world: where its feet stand",
                required: false,
            },
            ArgSpec {
                name: "turn",
                ty: "degrees round",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "try-creature",
        cmd: "try_creature",
        aliases: &["try_creature"],
        summary: "Stand a family's body or a variant on real physics in a world of its own: whether every part holds, how far it walks, and whether a part that is lost grows back. Changes nothing.",
        args: &[
            ArgSpec {
                name: "id",
                ty: "family id",
                required: false,
            },
            ArgSpec {
                name: "variant",
                ty: "variant id",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "create-corridor",
        cmd: "create_corridor",
        aliases: &["create_corridor"],
        summary: "Make a road, path, rail line, river or pipe: an actor with a Corridor through the points you give and a collider of its shape. Answers what it baked to.",
        args: &[
            ArgSpec {
                name: "preset",
                ty: "Road|Path|Rails|River|Pipe",
                required: true,
            },
            ArgSpec {
                name: "points",
                ty: "[[x, y, z], ...] in the world (default: 20 m ahead)",
                required: false,
            },
            ArgSpec {
                name: "closed",
                ty: "boolean (joins the end to the start, default: off)",
                required: false,
            },
            ArgSpec {
                name: "name",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "add-knot",
        cmd: "add_knot",
        aliases: &["add_knot"],
        summary: "Carry a corridor on from its end, or from its start: straight ahead as far again unless you say where. Places are in the corridor's own space.",
        args: &[
            A,
            ArgSpec {
                name: "start",
                ty: "boolean (default: off, at the end)",
                required: false,
            },
            ArgSpec {
                name: "knot",
                ty: "object {at?, mode?: Auto|Smooth, back?, ahead?, width?, bank?}",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "insert-knot",
        cmd: "insert_knot",
        aliases: &["insert_knot"],
        summary: "Add a knot part way along a corridor without changing its shape.",
        args: &[
            A,
            ArgSpec {
                name: "metres",
                ty: "number",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "set-knot",
        cmd: "set_knot",
        aliases: &["set_knot"],
        summary: "Move one knot of a corridor, or set its handles, width factor or bank in degrees. Setting a handle makes it Smooth.",
        args: &[
            A,
            ArgSpec {
                name: "knot",
                ty: "number (see corridor-report)",
                required: true,
            },
            ArgSpec {
                name: "change",
                ty: "object {at?, mode?: Auto|Smooth, back?, ahead?, width?, bank?}",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "remove-knot",
        cmd: "remove_knot",
        aliases: &["remove_knot"],
        summary: "Take a knot out of a corridor.",
        args: &[
            A,
            ArgSpec {
                name: "knot",
                ty: "number (see corridor-report)",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "join-corridor",
        cmd: "join_corridor",
        aliases: &["join_corridor"],
        summary: "Tie an end of a corridor to another one, so routes lead from one to the other. Crossing is not joining. Leave to out to untie the end.",
        args: &[
            A,
            ArgSpec {
                name: "end",
                ty: "Start|End",
                required: true,
            },
            ArgSpec {
                name: "to",
                ty: "id",
                required: false,
            },
            ArgSpec {
                name: "at",
                ty: "number (metres along the other, default: where the end is)",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "bake-corridor",
        cmd: "bake_corridor",
        aliases: &["bake_corridor"],
        summary: "Bake a corridor now, or all of them, whatever changed: after its texture or model files changed, or when it bakes by hand.",
        args: &[ArgSpec {
            name: "actorId",
            ty: "id",
            required: false,
        }],
    },
    CommandSpec {
        name: "add-land",
        cmd: "add_land",
        aliases: &["add_land"],
        summary: "Add land grown from a new graph under assets/worlds, ready to play and to edit: a Terrain with trees and water, or Solid for 3D ground with overhangs and a cave.",
        args: &[
            ArgSpec {
                name: "form",
                ty: "Terrain|Solid",
                required: false,
            },
            ArgSpec {
                name: "name",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "use-worldgen-graph",
        cmd: "use_worldgen_graph",
        aliases: &["use_worldgen_graph"],
        summary: "Give an actor a World generator that reads a .blockgen graph (a 3D one gets a Terrain to grow on). grow-world then grows it into the scene.",
        args: &[
            A,
            ArgSpec {
                name: "path",
                ty: "string",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "grow-world",
        cmd: "grow_world",
        aliases: &["grow_world"],
        summary: "Grow a World generator's graph into the scene as one undo step: ground, layers, plants, buildings, water and ways. A seed becomes the generator's own; without actorId it is the scene's first. Brush strokes, kept areas and anything moved, changed or deleted by hand stay as they are. plugin-call blockloom.worldgen/preview_worldgen looks first.",
        args: &[
            ArgSpec {
                name: "actorId",
                ty: "id",
                required: false,
            },
            ArgSpec {
                name: "seed",
                ty: "number",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "discard-corridor-edit",
        cmd: "discard_corridor_edit",
        aliases: &["discard_corridor_edit"],
        summary: "Drop an edit that couldn't be baked, back to the corridor in use.",
        args: &[A],
    },
    CommandSpec {
        name: "corridor-report",
        cmd: "corridor_report",
        aliases: &["corridor_report"],
        summary: "What each corridor baked to (length, rings, triangles, revision), or why it couldn't and where.",
        args: &[ArgSpec {
            name: "actorId",
            ty: "id",
            required: false,
        }],
    },
    CommandSpec {
        name: "use-corridor-profile",
        cmd: "use_corridor_profile",
        aliases: &["use_corridor_profile"],
        summary: "Give a corridor a stock cross-section, or make it follow a .blockprofile file.",
        args: &[
            A,
            ArgSpec {
                name: "profile",
                ty: "Road|Path|Rails|River|Pipe, or an asset path",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "save-corridor-profile",
        cmd: "save_corridor_profile",
        aliases: &["save_corridor_profile"],
        summary: "Save a corridor's cross-section as a .blockprofile (default assets/profiles/<name>.blockprofile) and make it follow the file.",
        args: &[
            A,
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "apply-corridor-profile",
        cmd: "apply_corridor_profile",
        aliases: &["apply_corridor_profile"],
        summary: "Write a corridor's cross-section into its file and rebuild every other corridor following it (their overrides stay).",
        args: &[A],
    },
    CommandSpec {
        name: "unlink-corridor-profile",
        cmd: "unlink_corridor_profile",
        aliases: &["unlink_corridor_profile"],
        summary: "Keep a corridor's cross-section but stop it following its file.",
        args: &[A],
    },
    CommandSpec {
        name: "remove-actor",
        cmd: "remove_actor",
        aliases: &["remove_actor"],
        summary: "Delete an actor and everything on its canvas.",
        args: &[A],
    },
    CommandSpec {
        name: "move-actor",
        cmd: "move_actor",
        aliases: &["move_actor", "reparent-actor", "reorder-actor"],
        summary: "Move an actor within the list and optionally under another one: parent is the id it hangs off afterwards (blank for the top level) and before the level-mate it lands in front of (blank for the end). Resolves to whether anything changed.",
        args: &[
            A,
            ArgSpec {
                name: "parent",
                ty: "id",
                required: false,
            },
            ArgSpec {
                name: "before",
                ty: "id",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "rename-actor",
        cmd: "rename_actor",
        aliases: &["rename_actor"],
        summary: "Give an actor a new name.",
        args: &[
            A,
            ArgSpec {
                name: "name",
                ty: "string",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "set-actor-visual",
        cmd: "set_actor_visual",
        aliases: &["set_actor_visual"],
        summary: "Replace an actor's look, and with it its collider shape.",
        args: &[
            A,
            ArgSpec {
                name: "visual",
                ty: "object {\"shape\", ...}",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "set-actor-placement",
        cmd: "set_actor_placement",
        aliases: &["set_actor_placement"],
        summary: "Set an actor's position, rotation and scale.",
        args: &[
            A,
            ArgSpec {
                name: "placement",
                ty: "object {position, rotation, scale, stretch}",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "set-actor-physics",
        cmd: "set_actor_physics",
        aliases: &["set_actor_physics"],
        summary: "Set an actor's body kind and physics dials.",
        args: &[
            A,
            ArgSpec {
                name: "physics",
                ty: "object {body, gravity_scale, lock_rotation, restitution, friction}",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "set-actor-visible",
        cmd: "set_actor_visible",
        aliases: &["set_actor_visible"],
        summary: "Show or hide an actor.",
        args: &[
            A,
            ArgSpec {
                name: "visible",
                ty: "bool",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "validate-project",
        cmd: "validate_project",
        aliases: &["validate_project"],
        summary: "Check a saved project folder for Git without opening or repairing it. Defaults to the open project. Inspect result.valid and result.issues.",
        args: &[ArgSpec {
            name: "path",
            ty: "string",
            required: false,
        }],
    },
    CommandSpec {
        name: "init-project-git",
        cmd: "init_project_git",
        aliases: &["init_project_git"],
        summary: "Initialize local Git on main in the open project folder. Set objectFormat to sha1 or sha256, or omit it for Git's default. Nothing is staged or uploaded.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "objectFormat",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "problems",
        cmd: "problems",
        aliases: &[],
        summary: "List what stops Play or Build and what will surprise later: plugin preflight and audit, script build errors, stale imports and asset warnings.",
        args: &[],
    },
    CommandSpec {
        name: "editor-commands",
        cmd: "editor_commands",
        aliases: &["editor_commands", "keymap"],
        summary: "List every command with the editor's keymap (the user's rebindings over the defaults), which the menu bar and command palette are built from.",
        args: &[],
    },
    CommandSpec {
        name: "set-keybinding",
        cmd: "set_keybinding",
        aliases: &["set_keybinding", "bind-key"],
        summary: "Bind an action (a command or an editor.* action) to keys for this user: keys=[] unbinds it, no keys puts the default back. A key another action holds is refused.",
        args: &[
            ArgSpec {
                name: "action",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "keys",
                ty: "[key sequences]",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "reset-keymap",
        cmd: "reset_keymap",
        aliases: &["reset_keymap"],
        summary: "Forget this user's key rebindings and use the defaults again.",
        args: &[],
    },
    // ── Components ────────────────────────────────────────────────────────
    CommandSpec {
        name: "type-registry",
        cmd: "type_registry",
        aliases: &["type_registry", "types"],
        summary: "List every component kind and world setting with its field schema and defaults, plus the open project's plugin types. set-property and add-component write what it describes.",
        args: &[],
    },
    CommandSpec {
        name: "set-property",
        cmd: "set_property",
        aliases: &["set_property"],
        summary: "Set one field anywhere type-registry describes, checked against its schema: target \"world\" (a scene setting, path like fog.height.density), \"settings\" (the project's quality, input, sound and display, path like quality.resolution_scale) or \"actor:<id>/<Component>\" (path like light.intensity; plugin:<plugin>/<Type> for a plugin component).",
        args: &[
            ArgSpec {
                name: "target",
                ty: "property target",
                required: true,
            },
            ArgSpec {
                name: "path",
                ty: "property path",
                required: true,
            },
            ArgSpec {
                name: "value",
                ty: "any value",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "add-component",
        cmd: "add_component",
        aliases: &["add_component"],
        summary: "Add a component of any kind type-registry lists, with its registry defaults (plugin:<plugin>/<Type> for a plugin component).",
        args: &[
            A,
            ArgSpec {
                name: "type",
                ty: "component type",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "add-actor-component",
        cmd: "add_actor_component",
        aliases: &["add_actor_component"],
        summary: "Add a component to an actor, or replace the one of the same name.",
        args: &[
            A,
            ArgSpec {
                name: "component",
                ty: "object {\"component\", ...}",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "animate-from-model",
        cmd: "animate_from_model",
        aliases: &["animate_from_model"],
        summary: "Give a model actor a clip and a state for every animation in its glTF file (one-shot names play once and return to idle), keeping clips it already has. Looping idle, walk and run clips also become one Locomotion blend state over the motor's speed, with the jump state left and rejoined on grounded. Answers how many clips and states it added.",
        args: &[A],
    },
    CommandSpec {
        name: "name-body-parts",
        cmd: "name_body_parts",
        aliases: &["name_body_parts"],
        summary: "Find a model actor's hips, head, eyes, hands and feet by its bones' names and fill in the ones its Animation component has none for, so it can look at things, hold props and plant its feet. Answers {named, parts, problems}: how many it filled in, every part with its bone, and a line for each bone the model doesn't have.",
        args: &[A],
    },
    CommandSpec {
        name: "set-actor-component",
        cmd: "set_actor_component",
        aliases: &["set_actor_component"],
        summary: "Replace the component called name in place.",
        args: &[
            A,
            ArgSpec {
                name: "name",
                ty: "component name",
                required: true,
            },
            ArgSpec {
                name: "component",
                ty: "object {\"component\", ...}",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "remove-actor-component",
        cmd: "remove_actor_component",
        aliases: &["remove_actor_component"],
        summary: "Take a component off an actor. Place can't go.",
        args: &[
            A,
            ArgSpec {
                name: "name",
                ty: "component name",
                required: true,
            },
        ],
    },
    // ── Physics ───────────────────────────────────────────────────────────
    CommandSpec {
        name: "add-collider",
        cmd: "add_collider",
        aliases: &[],
        summary: "Add a collider to an actor and answer its id. The object is a collider spec: {geometry: {kind: \"Shape\", shape: {...}} or {kind: \"FromLook\"}, center, rotation, material, trigger, layer, ...}. Refused when it would leave the actor invalid.",
        args: &[
            A,
            ArgSpec {
                name: "collider",
                ty: "object {\"geometry\", ...}",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "set-collider",
        cmd: "set_collider",
        aliases: &[],
        summary: "Replace the collider whose id the object carries, in place. The id never changes.",
        args: &[ArgSpec {
            name: "collider",
            ty: "object {\"id\", \"geometry\", ...}",
            required: true,
        }],
    },
    CommandSpec {
        name: "remove-collider",
        cmd: "remove_collider",
        aliases: &[],
        summary: "Remove a collider by id. Answers the actor it was on.",
        args: &[ArgSpec {
            name: "colliderId",
            ty: "id",
            required: true,
        }],
    },
    CommandSpec {
        name: "add-constraint",
        cmd: "add_constraint",
        aliases: &[],
        summary: "Add a joint to an actor and answer its id. The object is a constraint spec: {kind: Fixed|Hinge|Ball|Slider|Spring|Distance|Wheel|Configurable, name, target (an actor id; empty anchors to the world), anchor, axis, limit: {enabled, min, max}, motor: {mode: Off|Velocity|Position, target, max_force}, spring, min_distance, max_distance, break_force, break_torque, break_message, enable_collision}. The actor and its target need Rigidbodies.",
        args: &[
            A,
            ArgSpec {
                name: "constraint",
                ty: "object {\"kind\", ...}",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "set-constraint",
        cmd: "set_constraint",
        aliases: &[],
        summary: "Replace the constraint whose id the object carries, in place. The id never changes.",
        args: &[ArgSpec {
            name: "constraint",
            ty: "object {\"id\", \"kind\", ...}",
            required: true,
        }],
    },
    CommandSpec {
        name: "remove-constraint",
        cmd: "remove_constraint",
        aliases: &[],
        summary: "Remove a constraint by id. Answers the actor it was on.",
        args: &[ArgSpec {
            name: "constraintId",
            ty: "id",
            required: true,
        }],
    },
    CommandSpec {
        name: "list-constraints",
        cmd: "list_constraints",
        aliases: &[],
        summary: "List the active scene's constraints with the name blocks use for each, optionally for one actor.",
        args: &[ArgSpec {
            name: "actorId",
            ty: "id",
            required: false,
        }],
    },
    CommandSpec {
        name: "fit-collider-to-look",
        cmd: "fit_collider_to_look",
        aliases: &[],
        summary: "Save a collider's shape from its actor's Look, so it stops following the Look.",
        args: &[ArgSpec {
            name: "colliderId",
            ty: "id",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-rigidbody",
        cmd: "set_rigidbody",
        aliases: &[],
        summary: "Give an actor a Rigidbody, or replace the one it has (its id stays). The object is a rigidbody spec: {body_type, mass, use_gravity, constraints, ...}. Answers the body's id.",
        args: &[
            A,
            ArgSpec {
                name: "rigidbody",
                ty: "object {...}",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "remove-rigidbody",
        cmd: "remove_rigidbody",
        aliases: &[],
        summary: "Take the Rigidbody off an actor. Its colliders stay, as static scenery or on an ancestor's body.",
        args: &[A],
    },
    CommandSpec {
        name: "set-character-controller",
        cmd: "set_character_controller",
        aliases: &[],
        summary: "Give an actor a CharacterController, or replace the one it has (its id stays). The object is {radius, height, slope_limit, step_offset, skin_width, min_move_distance, detect_collisions, overlap_recovery, layer, center, up}; omitted fields take Unity's defaults. Answers the component's id.",
        args: &[
            A,
            ArgSpec {
                name: "controller",
                ty: "object {...}",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "remove-character-controller",
        cmd: "remove_character_controller",
        aliases: &[],
        summary: "Take the CharacterController off an actor.",
        args: &[A],
    },
    CommandSpec {
        name: "set-character-motor",
        cmd: "set_character_motor",
        aliases: &[],
        summary: "Give an actor a CharacterMotor (walking, sprinting, jumping, crouching on top of its CharacterController), or replace the one it has. The object is {owner, space, walk_speed, sprint_speed, crouch_speed, ground_acceleration, ground_braking, air_acceleration, air_control, turn_speed, gravity_scale, terminal_fall_speed, ground_snap_distance, slide_on_steep, jump_height, max_jumps, jump_cut, coyote_time, jump_buffer, crouch_height, top_down}; omitted fields take the 3D defaults and the whole object replaces the old one. Answers the component's id.",
        args: &[
            A,
            ArgSpec {
                name: "motor",
                ty: "object {...}",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "remove-character-motor",
        cmd: "remove_character_motor",
        aliases: &[],
        summary: "Take the CharacterMotor off an actor.",
        args: &[A],
    },
    CommandSpec {
        name: "preview-player-preset",
        cmd: "preview_player_preset",
        aliases: &[],
        summary: "What a player preset would add, replace or convert on an actor, and why it might be refused. Changes nothing. Presets: first-person-3d, third-person-3d, top-down-3d, platformer-2d, top-down-2d.",
        args: &[
            A,
            ArgSpec {
                name: "preset",
                ty: "first-person-3d|third-person-3d|top-down-3d|platformer-2d|top-down-2d",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "apply-player-preset",
        cmd: "apply_player_preset",
        aliases: &[],
        summary: "Make an actor a playable character in one undoable step: a visual if it has none, a CharacterController, a CharacterMotor, the Camera and PlayerCamera, and the standard Move, Look, Jump, Sprint, Crouch and Interact actions. An actor that already moves another way (a dynamic Rigidbody, a legacy Body) needs convert=true.",
        args: &[
            A,
            ArgSpec {
                name: "preset",
                ty: "first-person-3d|third-person-3d|top-down-3d|platformer-2d|top-down-2d",
                required: true,
            },
            ArgSpec {
                name: "convert",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "save-player-profile",
        cmd: "save_player_profile",
        aliases: &[],
        summary: "Save an actor's controller, motor, camera and input actions as assets/profiles/<name>.profile.json, to reuse here or in another project. Answers the file's project path.",
        args: &[
            A,
            ArgSpec {
                name: "name",
                ty: "string",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "list-player-profiles",
        cmd: "list_player_profiles",
        aliases: &[],
        summary: "The player profiles saved in this project.",
        args: &[],
    },
    CommandSpec {
        name: "apply-player-profile",
        cmd: "apply_player_profile",
        aliases: &[],
        summary: "Install a saved player profile on an actor as one undoable step. Input actions the project already has keep their own bindings.",
        args: &[
            A,
            ArgSpec {
                name: "name",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "convert",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "import-player-profile",
        cmd: "import_player_profile",
        aliases: &[],
        summary: "Copy a profile file from another project into this one. Answers the profile's name.",
        args: &[ArgSpec {
            name: "path",
            ty: "file path",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-physics-profile",
        cmd: "set_physics_profile",
        aliases: &[],
        summary: "Choose how the project's collisions behave: Legacy (as before this system) or Unity (the documented matrix).",
        args: &[ArgSpec {
            name: "profile",
            ty: "Legacy|Unity",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-physics-layer-name",
        cmd: "set_physics_layer_name",
        aliases: &[],
        summary: "Name one of the 32 collision layers; an empty name goes back to \"Layer N\".",
        args: &[
            ArgSpec {
                name: "layer",
                ty: "number",
                required: true,
            },
            ArgSpec {
                name: "name",
                ty: "string",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "set-layer-collision",
        cmd: "set_layer_collision",
        aliases: &[],
        summary: "Switch collisions between two layers on or off in the 2D or 3D matrix. Layers are 1 to 32; everything collides until a pair is switched off.",
        args: &[
            ArgSpec {
                name: "mode",
                ty: "TwoD|ThreeD",
                required: true,
            },
            ArgSpec {
                name: "a",
                ty: "number",
                required: true,
            },
            ArgSpec {
                name: "b",
                ty: "number",
                required: true,
            },
            ArgSpec {
                name: "collides",
                ty: "bool",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "physics-plan",
        cmd: "physics_plan",
        aliases: &[],
        summary: "What Play would install for the active scene: each body's mass split, each shape's pose, material and filter groups, and every problem (errors stop Play and Build).",
        args: &[],
    },
    CommandSpec {
        name: "add-physics-material",
        cmd: "add_physics_material",
        aliases: &[],
        summary: "Store a reusable surface material and answer its id. 3D: {dimension: \"Three\", material: {static_friction, dynamic_friction, bounciness, friction_combine, bounce_combine}}; 2D: {dimension: \"Two\", material: {friction, bounciness}}.",
        args: &[
            ArgSpec {
                name: "name",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "material",
                ty: "object {\"dimension\", \"material\"}",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "set-physics-material",
        cmd: "set_physics_material",
        aliases: &[],
        summary: "Change a stored material's values (and name, when given). Colliders using it follow.",
        args: &[
            ArgSpec {
                name: "id",
                ty: "id",
                required: true,
            },
            ArgSpec {
                name: "name",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "material",
                ty: "object {\"dimension\", \"material\"}",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "remove-physics-material",
        cmd: "remove_physics_material",
        aliases: &[],
        summary: "Forget a stored material. Refused while a collider still uses it.",
        args: &[ArgSpec {
            name: "id",
            ty: "id",
            required: true,
        }],
    },
    CommandSpec {
        name: "physics-check",
        cmd: "physics_check",
        aliases: &[],
        summary: "Every physics problem in the project's scenes: errors block Play, warnings do not.",
        args: &[],
    },
    CommandSpec {
        name: "physics-cook",
        cmd: "physics_cook",
        aliases: &[],
        summary: "Make (or reuse) the collision data of every mesh collider in the project and answer each mesh's kind and statistics (vertices, triangles, hulls, worst error). A mesh that cannot cook is an error here, in Play and in a build.",
        args: &[],
    },
    CommandSpec {
        name: "set-physics-cooking",
        cmd: "set_physics_cooking",
        aliases: &[],
        summary: "Change how meshes become collision: the weld distance, the most points a hull keeps and, with mesh, a decomposition ({max_hulls, max_hull_vertices, concavity, resolution}, or null to forget it) so a concave mesh can be a solid shape on a dynamic body.",
        args: &[
            ArgSpec {
                name: "weld",
                ty: "number",
                required: false,
            },
            ArgSpec {
                name: "maxHullVertices",
                ty: "number",
                required: false,
            },
            ArgSpec {
                name: "mesh",
                ty: "asset path",
                required: false,
            },
            ArgSpec {
                name: "decompose",
                ty: "object {...}",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "physics-ownership",
        cmd: "physics_ownership",
        aliases: &[],
        summary: "Which body carries each collider in the active scene (itself or the nearest ancestor with a Rigidbody), the shape's pose in the body's frame, static colliders, bodies with no shape and actors still on the legacy Body.",
        args: &[],
    },
    CommandSpec {
        name: "physics-properties",
        cmd: "physics_properties",
        aliases: &[],
        summary: "The units, bounds and visibility of every Rigidbody, Collider and material field.",
        args: &[],
    },
    CommandSpec {
        name: "physics-migration-preview",
        cmd: "physics_migration_preview",
        aliases: &[],
        summary: "What converting each legacy Body to a Rigidbody and Collider would store, in every scene or for one actor. Changes nothing.",
        args: &[ArgSpec {
            name: "actorId",
            ty: "id",
            required: false,
        }],
    },
    CommandSpec {
        name: "migrate-physics",
        cmd: "migrate_physics",
        aliases: &[],
        summary: "Convert legacy Body components to Rigidbody and Collider in every scene, or on one actor. One undo step, and the project file is copied to .blockloom/backups first. Running it again converts nothing.",
        args: &[ArgSpec {
            name: "actorId",
            ty: "id",
            required: false,
        }],
    },
    // ── Assets ────────────────────────────────────────────────────────────
    CommandSpec {
        name: "find-assets",
        cmd: "find_assets",
        aliases: &["find_assets"],
        summary: "Every file or folder in the project whose path holds query (any case), searching every folder; at most 500.",
        args: &[ArgSpec {
            name: "query",
            ty: "string",
            required: true,
        }],
    },
    CommandSpec {
        name: "list-assets",
        cmd: "list_assets",
        aliases: &["list_assets"],
        summary: "List the files in one folder of the project.",
        args: &[ArgSpec {
            name: "path",
            ty: "folder, default the root",
            required: false,
        }],
    },
    CommandSpec {
        name: "create-asset-folder",
        cmd: "create_asset_folder",
        aliases: &["create_asset_folder"],
        summary: "Make a folder for assets.",
        args: &[
            ArgSpec {
                name: "parent",
                ty: "folder path",
                required: false,
            },
            ArgSpec {
                name: "name",
                ty: "string",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "create-asset",
        cmd: "create_asset",
        aliases: &["create_asset"],
        summary: "Make an empty asset (a text file, a starter script, or a scene with .blockscene).",
        args: &[
            ArgSpec {
                name: "parent",
                ty: "folder path",
                required: false,
            },
            ArgSpec {
                name: "name",
                ty: "file name",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "import-assets",
        cmd: "import_assets",
        aliases: &["import_assets"],
        summary: "Copy files from anywhere on the machine into the project.",
        args: &[
            ArgSpec {
                name: "parent",
                ty: "folder path",
                required: false,
            },
            ArgSpec {
                name: "paths",
                ty: "[source paths]",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "rename-asset",
        cmd: "rename_asset",
        aliases: &["rename_asset"],
        summary: "Rename a file or folder, repointing the document at it.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: true,
            },
            ArgSpec {
                name: "name",
                ty: "new name",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "move-asset",
        cmd: "move_asset",
        aliases: &["move_asset"],
        summary: "Move a file or folder under another, repointing the document.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: true,
            },
            ArgSpec {
                name: "parent",
                ty: "folder path",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "delete-asset",
        cmd: "delete_asset",
        aliases: &["delete_asset"],
        summary: "Delete a file or folder from the project.",
        args: &[ArgSpec {
            name: "path",
            ty: "asset path",
            required: true,
        }],
    },
    CommandSpec {
        name: "asset-used-by",
        cmd: "asset_used_by",
        aliases: &["asset_used_by", "used-by"],
        summary: "Every place the document names a file (or anything under a folder): scene, actor and field.",
        args: &[ArgSpec {
            name: "path",
            ty: "asset path",
            required: true,
        }],
    },
    CommandSpec {
        name: "resource-index",
        cmd: "resource_index",
        aliases: &["resource_index"],
        summary: "The assets.index: each file's stable id and import choices, by path.",
        args: &[],
    },
    CommandSpec {
        name: "read-lighting-asset",
        cmd: "read_lighting_asset",
        aliases: &["read_lighting_asset"],
        summary: "Read a reusable Lighting asset.",
        args: &[ArgSpec {
            name: "path",
            ty: "asset path",
            required: true,
        }],
    },
    CommandSpec {
        name: "write-lighting-asset",
        cmd: "write_lighting_asset",
        aliases: &["write_lighting_asset"],
        summary: "Update a Lighting asset and all scenes using it.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: true,
            },
            ArgSpec {
                name: "lighting",
                ty: "JSON object",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "set-scene-lighting-asset",
        cmd: "set_scene_lighting_asset",
        aliases: &["set_scene_lighting_asset"],
        summary: "Assign a Lighting asset to a scene (active by default); empty detaches it.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: true,
            },
            ArgSpec {
                name: "sceneId",
                ty: "id",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "read-asset",
        cmd: "read_asset",
        aliases: &["read_asset"],
        summary: "A file's bytes as a data: URL (for thumbnails, not editing).",
        args: &[ArgSpec {
            name: "path",
            ty: "asset path",
            required: true,
        }],
    },
    CommandSpec {
        name: "read-text-asset",
        cmd: "read_text_asset",
        aliases: &["read_text_asset"],
        summary: "A text file under assets/ as a string, up to 4 MiB.",
        args: &[ArgSpec {
            name: "path",
            ty: "asset path",
            required: true,
        }],
    },
    CommandSpec {
        name: "write-text-asset",
        cmd: "write_text_asset",
        aliases: &["write_text_asset"],
        summary: "Writes a text file under assets/ whole (made if missing) and reloads the world.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: true,
            },
            ArgSpec {
                name: "text",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "expected",
                ty: "object",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "inspect-asset",
        cmd: "inspect_asset",
        aliases: &["inspect_asset"],
        summary: "What the pipeline makes of one asset (rig counts, texture/audio plan, dirt).",
        args: &[ArgSpec {
            name: "path",
            ty: "asset path",
            required: true,
        }],
    },
    CommandSpec {
        name: "pipeline-status",
        cmd: "pipeline_status",
        aliases: &["pipeline_status"],
        summary: "Every asset with its pipeline report and reimport dirt.",
        args: &[],
    },
    CommandSpec {
        name: "set-import-role",
        cmd: "set_import_role",
        aliases: &["set_import_role"],
        summary: "What an asset imports as (a PNG can be a heightmap, cookie or volume strip); auto follows the extension.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: true,
            },
            ArgSpec {
                name: "role",
                ty: "auto|texture|hdr|volume|heightmap|ies|cookie",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "bake-sound-effects",
        cmd: "bake_sound_effects",
        aliases: &["bake_sound_effects"],
        summary: "Bake four WAV variants and a .sfx.json manifest in a new assets/sounds folder. Seed 0-4294967295, durationMs 80-1000, pitch 50-200 percent.",
        args: &[
            ArgSpec {
                name: "name",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "preset",
                ty: "pickup|landing",
                required: true,
            },
            ArgSpec {
                name: "seed",
                ty: "number",
                required: false,
            },
            ArgSpec {
                name: "durationMs",
                ty: "number",
                required: false,
            },
            ArgSpec {
                name: "pitch",
                ty: "number",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "check-sound-effects",
        cmd: "check_sound_effects",
        aliases: &["check_sound_effects"],
        summary: "Verify a .sfx.json manifest and its four WAVs against the original recipe.",
        args: &[ArgSpec {
            name: "path",
            ty: "asset path",
            required: true,
        }],
    },
    CommandSpec {
        name: "add-sound-block",
        cmd: "add_sound_block",
        aliases: &["add_sound_block"],
        summary: "Add a custom block to the selected actor that plays one baked sound variant by event number. Pass the .sfx.json path.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: true,
            },
            ArgSpec {
                name: "actorId",
                ty: "id",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "bake-normal-map",
        cmd: "bake_normal_map",
        aliases: &["bake_normal_map"],
        summary: "Bake an image's brightness into a normal map beside it (art.png -> art_n.png) and return the path. Strength 0-32.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: true,
            },
            ArgSpec {
                name: "strength",
                ty: "number",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "preview-normal-map",
        cmd: "preview_normal_map",
        aliases: &["preview_normal_map"],
        summary: "A normal map lit by a light dot over it (x, y 0-1 from the top left, height over the sprite), as a PNG data URL no larger than size pixels.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: true,
            },
            ArgSpec {
                name: "x",
                ty: "number",
                required: true,
            },
            ArgSpec {
                name: "y",
                ty: "number",
                required: true,
            },
            ArgSpec {
                name: "height",
                ty: "number",
                required: true,
            },
            ArgSpec {
                name: "size",
                ty: "number",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "set-exposure-bias",
        cmd: "set_exposure_bias",
        aliases: &["set_exposure_bias"],
        summary: "Scale an HDR image by some stops (ev, -16 to 16) wherever it is decoded.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: true,
            },
            ArgSpec {
                name: "ev",
                ty: "number",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "reimport-assets",
        cmd: "reimport_assets",
        aliases: &["reimport_assets"],
        summary: "Re-inspect assets and refresh fingerprints (empty paths means everything dirty).",
        args: &[ArgSpec {
            name: "paths",
            ty: "[source paths]",
            required: false,
        }],
    },
    CommandSpec {
        name: "pack-atlas",
        cmd: "pack_atlas",
        aliases: &["pack_atlas"],
        summary: "Lay images into one atlas sheet; with output, bake it to <output>.png and .json.",
        args: &[
            ArgSpec {
                name: "paths",
                ty: "[source paths]",
                required: true,
            },
            ArgSpec {
                name: "output",
                ty: "asset path",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "export-shader",
        cmd: "export_shader",
        aliases: &["export_shader"],
        summary: "Write an actor's custom effect out as a .wesl asset and draw with that file from now on.",
        args: &[
            A,
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "check-shader",
        cmd: "check_shader",
        aliases: &["check_shader"],
        summary: "Check the .wesl file an actor's effect draws with, and log the verdict.",
        args: &[A],
    },
    // ── Scripts ───────────────────────────────────────────────────────────
    CommandSpec {
        name: "create-script",
        cmd: "create_script",
        aliases: &["create_script"],
        summary: "Give an actor its first script, made from a language's starter template (Rust by default).",
        args: &[
            A,
            ArgSpec {
                name: "language",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "add-script",
        cmd: "add_script",
        aliases: &["add_script"],
        summary: "Attach another script to an actor; scripts run in component order. A new file is in `language` (Rust by default).",
        args: &[
            A,
            ArgSpec {
                name: "path",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "language",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "remove-script",
        cmd: "remove_script",
        aliases: &["remove_script"],
        summary: "Detach one script from an actor; the file stays on disk.",
        args: &[
            A,
            ArgSpec {
                name: "path",
                ty: "string",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "move-script",
        cmd: "move_script",
        aliases: &["move_script"],
        summary: "Move one of an actor's scripts to an index among its scripts.",
        args: &[
            A,
            ArgSpec {
                name: "path",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "index",
                ty: "number",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "check-script",
        cmd: "check_script",
        aliases: &["check_script"],
        summary: "Compile one of an actor's scripts and log what rustc says.",
        args: &[
            A,
            ArgSpec {
                name: "path",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "read-script",
        cmd: "read_script",
        aliases: &["read_script"],
        summary: "One of an actor's scripts source.",
        args: &[
            A,
            ArgSpec {
                name: "path",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "write-script",
        cmd: "write_script",
        aliases: &["write_script"],
        summary: "Replace one of an actor's scripts source.",
        args: &[
            A,
            ArgSpec {
                name: "source",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "path",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "script-toolchain",
        cmd: "script_toolchain",
        aliases: &["script_toolchain", "toolchain"],
        summary: "Whether this machine can compile scripts, and what it would use.",
        args: &[],
    },
    CommandSpec {
        name: "script-diagnostics",
        cmd: "script_diagnostics",
        aliases: &["script_diagnostics", "diagnostics"],
        summary: "One of an actor's scripts errors pinned to their lines, for inline display.",
        args: &[
            A,
            ArgSpec {
                name: "path",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "format-script",
        cmd: "format_script",
        aliases: &["format_script"],
        summary: "Run rustfmt over one of an actor's scripts and write the result back.",
        args: &[
            A,
            ArgSpec {
                name: "path",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "clippy-script",
        cmd: "clippy_script",
        aliases: &["clippy_script", "clippy"],
        summary: "Run cargo clippy over the script project, filtered to one actor's script.",
        args: &[
            A,
            ArgSpec {
                name: "path",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "script-completions",
        cmd: "script_completions",
        aliases: &["script_completions", "completions"],
        summary: "Completion rows for the script editor: API methods plus project symbols.",
        args: &[ArgSpec {
            name: "prefix",
            ty: "string",
            required: false,
        }],
    },
    CommandSpec {
        name: "script-hover",
        cmd: "script_hover",
        aliases: &["script_hover", "hover"],
        summary: "One or two lines about a script name: API doc, symbol or keyword note.",
        args: &[ArgSpec {
            name: "symbol",
            ty: "string",
            required: true,
        }],
    },
    CommandSpec {
        name: "sync-script-ide",
        cmd: "sync_script_ide",
        aliases: &["sync_script_ide", "sync-ide"],
        summary: "Regenerate the Cargo project rust-analyzer opens for this project's scripts.",
        args: &[],
    },
    CommandSpec {
        name: "open-script-ide",
        cmd: "open_script_ide",
        aliases: &["open_script_ide", "open-ide"],
        summary: "Point the user's own editor at the project folder (VS Code, Zed, or the file manager).",
        args: &[],
    },
    // ── Running ───────────────────────────────────────────────────────────
    CommandSpec {
        name: "run-project",
        cmd: "run_project",
        aliases: &["run_project"],
        summary: "Press Play: open the game window and run the project. headset=true plays a 3D project on the VR headset connected to this computer, in a window of its own that shows what it draws; without a headset it plays flat and the log says why.",
        args: &[ArgSpec {
            name: "headset",
            ty: "bool",
            required: false,
        }],
    },
    CommandSpec {
        name: "run-tests",
        cmd: "run_tests",
        aliases: &["run_tests", "test"],
        summary: "Play the project's playmode tests (strands under \"when test runs\") headless, each in a fresh world, and answer which passed. A test passes at pass test and fails at fail test, a false expect, a block error or ticks (default 600) without a verdict.",
        args: &[
            ArgSpec {
                name: "name",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "ticks",
                ty: "number",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "stop-project",
        cmd: "stop_project",
        aliases: &["stop_project"],
        summary: "Stop the run, keeping the game window.",
        args: &[],
    },
    CommandSpec {
        name: "add-guest-player",
        cmd: "add_guest_player",
        aliases: &["add_guest_player"],
        summary: "Add one guest using Player 1's look and movement, plus join and leave blocks and missing input actions. Stop playback first.",
        args: &[ArgSpec {
            name: "player",
            ty: "number",
            required: true,
        }],
    },
    CommandSpec {
        name: "add-guest-actions",
        cmd: "add_guest_actions",
        aliases: &["add_guest_actions"],
        summary: "Add missing action copies for all guest seats, preserving existing bindings.",
        args: &[],
    },
    CommandSpec {
        name: "set-multiplayer",
        cmd: "set_multiplayer",
        aliases: &["set_multiplayer"],
        summary: "Set project LAN opt-in and guest limit for the next run.",
        args: &[ArgSpec {
            name: "settings",
            ty: "object",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-workbench",
        cmd: "set_workbench",
        aliases: &["set_workbench"],
        summary: "Set opt-in in-game Workbench mode, variation policy, Encounter zones and caps for the next run.",
        args: &[ArgSpec {
            name: "settings",
            ty: "object",
            required: true,
        }],
    },
    CommandSpec {
        name: "rehearse-encounter",
        cmd: "rehearse_encounter",
        aliases: &["rehearse_encounter"],
        summary: "Run an isolated shadow rehearsal for an EncounterZone actor without mutating live world state.",
        args: &[
            ArgSpec {
                name: "actorId",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "subject",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "conditionOk",
                ty: "boolean",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "set-systems",
        cmd: "set_systems",
        aliases: &["set_systems"],
        summary: "Replace the project's game systems list ({id, path, enabled?, scenes?} rows): script files (Rust or another script language) that run once per fixed tick with no actor, in list order, after every actor's scripts.",
        args: &[ArgSpec {
            name: "systems",
            ty: "array",
            required: true,
        }],
    },
    CommandSpec {
        name: "check-simulation",
        cmd: "check_simulation",
        aliases: &["check_simulation"],
        summary: "Check the current graph, a draft or a preset without editing. Returns the graph, revision, costs, generated WGSL and up to 16 CPU output words for the first step.",
        args: &[
            ArgSpec {
                name: "simulation",
                ty: "object",
                required: false,
            },
            ArgSpec {
                name: "preset",
                ty: "Fireflies|Ink|Islands",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "set-simulation",
        cmd: "set_simulation",
        aliases: &["set_simulation"],
        summary: "Replace one decorative graph while stopped. Supply the project path, active scene ID, expected current graph and new simulation. Use null for an absent graph.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "folder path",
                required: true,
            },
            ArgSpec {
                name: "scene",
                ty: "id",
                required: true,
            },
            ArgSpec {
                name: "expected",
                ty: "any value",
                required: true,
            },
            ArgSpec {
                name: "simulation",
                ty: "any value",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "set-living-world",
        cmd: "set_living_world",
        aliases: &["set_living_world"],
        summary: "Replace the project's living world using {enabled, clock, resources, kinds, regions, routes, entities, rules, crowds, limits, changes, saves, materials}. Optional materials define finite storage cells, links and actor bindings. Returns warnings and refuses invalid enabled worlds with suggested fixes.",
        args: &[ArgSpec {
            name: "world",
            ty: "object",
            required: true,
        }],
    },
    CommandSpec {
        name: "check-living-world",
        cmd: "check_living_world",
        aliases: &["check_living_world"],
        summary: "Check a living world without changing anything: the one given, or the project's own. Answers {problems, warnings}, each with its fix.",
        args: &[ArgSpec {
            name: "world",
            ty: "object",
            required: false,
        }],
    },
    CommandSpec {
        name: "watch-living-world",
        cmd: "watch_living_world",
        aliases: &["watch_living_world"],
        summary: "Follow the clock, queued work, stock, people, trips and blocked events in `status.living`. A region or person id adds rules, signals and history. With finite materials enabled, `status.living.materials` reports the tick, inventory and control rows, and any trouble.",
        args: &[
            ArgSpec {
                name: "on",
                ty: "bool",
                required: true,
            },
            ArgSpec {
                name: "region",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "person",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "restart-living-world",
        cmd: "restart_living_world",
        aliases: &["restart_living_world"],
        summary: "Begin the running game's living world again. The old one is put aside in the save's folder.",
        args: &[],
    },
    CommandSpec {
        name: "create-system",
        cmd: "create_system",
        aliases: &["create_system"],
        summary: "Add a game system at the end of the list, with a new file from the system starter: Rust, or the language named (python, go, ...). Scenes limit where it runs; none means every scene.",
        args: &[
            ArgSpec {
                name: "id",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "scenes",
                ty: "array",
                required: false,
            },
            ArgSpec {
                name: "language",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "open-lan",
        cmd: "open_lan",
        aliases: &["open_lan"],
        summary: "Open a running world to LAN guests; session-status reports the result and invite.",
        args: &[
            ArgSpec {
                name: "bind",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "max_guests",
                ty: "number",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "open-relay",
        cmd: "open_relay",
        aliases: &["open_relay"],
        summary: "Host through a private relay using the operator's host pass file. Use session-status for the guest invite.",
        args: &[
            ArgSpec {
                name: "file",
                ty: "file path",
                required: true,
            },
            ArgSpec {
                name: "max_guests",
                ty: "number",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "lock-lan",
        cmd: "lock_lan",
        aliases: &["lock_lan"],
        summary: "Pause or resume new joins and announcements without disconnecting existing players.",
        args: &[ArgSpec {
            name: "locked",
            ty: "boolean",
            required: true,
        }],
    },
    CommandSpec {
        name: "close-lan",
        cmd: "close_lan",
        aliases: &["close_lan"],
        summary: "Disconnect LAN guests and keep the host's current run.",
        args: &[],
    },
    CommandSpec {
        name: "join-lan",
        cmd: "join_lan",
        aliases: &["join_lan"],
        summary: "Join the same game with a private invite file or invite text. Prefer a file to keep invites out of shell history.",
        args: &[
            ArgSpec {
                name: "file",
                ty: "file path",
                required: false,
            },
            ArgSpec {
                name: "invite",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "leave-lan",
        cmd: "leave_lan",
        aliases: &["leave_lan"],
        summary: "Leave the host and return to a local run of the game.",
        args: &[],
    },
    CommandSpec {
        name: "session-status",
        cmd: "session_status",
        aliases: &["session_status"],
        summary: "The runtime's private multiplayer status, invite, guests and error. Do not share the output publicly.",
        args: &[],
    },
    CommandSpec {
        name: "share-edit",
        cmd: "share_edit",
        aliases: &["share_edit"],
        summary: "Share the open project for editing on the LAN; answers the invite to send.",
        args: &[ArgSpec {
            name: "bind",
            ty: "string",
            required: false,
        }],
    },
    CommandSpec {
        name: "join-edit",
        cmd: "join_edit",
        aliases: &["join_edit"],
        summary: "Join a shared project from its invite; the open project becomes the shared one.",
        args: &[ArgSpec {
            name: "invite",
            ty: "string",
            required: true,
        }],
    },
    CommandSpec {
        name: "stop-edit",
        cmd: "stop_edit",
        aliases: &["stop_edit"],
        summary: "Stop sharing or leave a shared project, keeping the project as it is.",
        args: &[],
    },
    CommandSpec {
        name: "coedit-status",
        cmd: "coedit_status",
        aliases: &["coedit_status"],
        summary: "Who is editing together: role, invite and people connected.",
        args: &[],
    },
    CommandSpec {
        name: "kick-guest",
        cmd: "kick_guest",
        aliases: &["kick_guest"],
        summary: "Disconnect one LAN guest by its server-issued id.",
        args: &[ArgSpec {
            name: "id",
            ty: "number",
            required: true,
        }],
    },
    CommandSpec {
        name: "pause-project",
        cmd: "pause_project",
        aliases: &["pause_project"],
        summary: "Pause or resume the run.",
        args: &[ArgSpec {
            name: "paused",
            ty: "bool",
            required: true,
        }],
    },
    CommandSpec {
        name: "step-project",
        cmd: "step_project",
        aliases: &["step_project", "step"],
        summary: "Advance a paused run by one fixed tick.",
        args: &[],
    },
    CommandSpec {
        name: "set-preview-enabled",
        cmd: "set_preview_enabled",
        aliases: &["set_preview_enabled", "preview"],
        summary: "Turn the embedded preview sidecar on or off.",
        args: &[ArgSpec {
            name: "enabled",
            ty: "bool",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-preview-headless",
        cmd: "set_preview_headless",
        aliases: &["set_preview_headless", "preview-headless"],
        summary: "Hide the game window while the preview stream runs.",
        args: &[ArgSpec {
            name: "headless",
            ty: "bool",
            required: true,
        }],
    },
    CommandSpec {
        name: "preview-input",
        cmd: "preview_input",
        aliases: &["preview_input"],
        summary: "Forward one viewport input event to the run.",
        args: &[ArgSpec {
            name: "input",
            ty: "object {\"kind\": ...}",
            required: true,
        }],
    },
    CommandSpec {
        name: "open-world",
        cmd: "open_world",
        aliases: &["open_world", "scene"],
        summary: "Bring up the world with the project loaded but not running, for the scene view.",
        args: &[],
    },
    CommandSpec {
        name: "set-scene-view",
        cmd: "set_scene_view",
        aliases: &["set_scene_view"],
        summary: "How the scene view edits: {enabled, tool: move|rotate|scale, local, snap, grid, angle, scale, show_grid, debug_view: lit|false_color|clipping|histogram|waveform|calibration|hdr_preview, volumes: {bounds, heatmap, freeze}}.",
        args: &[ArgSpec {
            name: "view",
            ty: "object {\"tool\": ...}",
            required: true,
        }],
    },
    CommandSpec {
        name: "watch-blocks",
        cmd: "watch_blocks",
        aliases: &["watch_blocks"],
        summary: "Follow what the blocks do in Play: state's `block_run` lists the blocks running and waiting on the selected actor's canvas, and every block that failed with its message, by actor.",
        args: &[ArgSpec {
            name: "on",
            ty: "bool",
            required: true,
        }],
    },
    CommandSpec {
        name: "frame-selected",
        cmd: "frame_selected",
        aliases: &["frame_selected", "frame"],
        summary: "Point the scene view's camera at the selected actor.",
        args: &[],
    },
    CommandSpec {
        name: "capture-exr",
        cmd: "capture_exr",
        aliases: &["capture_exr", "exr"],
        summary: "Save the Game view's next frame, linear and before tonemapping, as an OpenEXR file under the project's screenshots/. Returns its path.",
        args: &[],
    },
    CommandSpec {
        name: "bake-probes",
        cmd: "bake_probes",
        aliases: &["bake_probes"],
        summary: "Bake light probes (reflection cubemaps, irradiance grids) from where they stand into .blockloom/probes. Empty actors bakes every probe. Needs the world open; each bake says so in the run log.",
        args: &[ArgSpec {
            name: "actors",
            ty: "[actor ids]",
            required: false,
        }],
    },
    CommandSpec {
        name: "probe-status",
        cmd: "probe_status",
        aliases: &["probe_status"],
        summary: "Every light probe's bake: whether one is on disk and whether the probe or the scene around it changed since.",
        args: &[],
    },
    CommandSpec {
        name: "paint-tiles",
        cmd: "paint_tiles",
        aliases: &["paint_tiles", "tile-stroke"],
        summary: "Run one tile brush stroke on a tilemap, as one undo step. brush is {\"tool\": paint, erase, fill, line, rect or scatter, \"tiles\": [sheet indices], \"autotile\": set name, \"size\", \"density\", \"jitter\", \"seed\"}; segments are [x0, y0, x1, y1] grid cells (y down from the top-left), run in order. Answers how many cells changed.",
        args: &[
            A,
            ArgSpec {
                name: "brush",
                ty: "object {\"tool\", \"tiles\", ...}",
                required: true,
            },
            ArgSpec {
                name: "segments",
                ty: "[[x0, y0, x1, y1]]",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "import-tileset",
        cmd: "import_tileset",
        aliases: &["import_tileset"],
        summary: "Take a Tiled JSON tileset (.tsj/.json asset) onto a tilemap: image, tile size, collision and passable tiles, animations, `region` tiles and edge or mixed wang sets as autotiles. Painted cells stay. Answers what didn't come across.",
        args: &[
            A,
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "tilemap-stats",
        cmd: "tilemap_stats",
        aliases: &["tilemap_stats"],
        summary: "A tilemap's tiles, draw batches, colliding rectangles, animated and region tiles.",
        args: &[A],
    },
    CommandSpec {
        name: "add-autotile",
        cmd: "add_autotile",
        aliases: &["add_autotile"],
        summary: "Add (or replace) a tilemap's autotile set laid out as consecutive sheet cells from `first`: 16 for Edge (mask N=1 E=2 S=4 W=8 added to first), 47 for Blob (edges and corners, ascending mask order).",
        args: &[
            A,
            ArgSpec {
                name: "name",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "mode",
                ty: "Edge|Blob",
                required: true,
            },
            ArgSpec {
                name: "first",
                ty: "number",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "paint-terrain",
        cmd: "paint_terrain",
        aliases: &["paint_terrain", "sculpt-terrain"],
        summary: "Apply one brush stroke to a terrain, as one undo step. stroke is {\"brush\": {\"op\": Raise, Lower, Smooth, Flatten, Noise, Terrace, Paint or Erase, \"target\": {\"kind\": \"Heights\"} or {\"kind\": \"Layer\", \"layer\": 1} (also Holes, Grass, Scatter), \"radius\", \"strength\", \"falloff\"}, \"stamps\": [[x, z], ...]} in metres from the terrain's centre.",
        args: &[
            A,
            ArgSpec {
                name: "stroke",
                ty: "object {\"brush\", \"stamps\"}",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "import-terrain-heightmap",
        cmd: "import_terrain_heightmap",
        aliases: &["import_terrain_heightmap"],
        summary: "Replace a terrain's heights with a heightmap asset (16-bit PNG, .r16/.r32 RAW, or an image marked as a heightmap), stretched to its resolution.",
        args: &[
            A,
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "erode-terrain",
        cmd: "erode_terrain",
        aliases: &["erode_terrain"],
        summary: "Run an erosion filter over a terrain's heights, as one undo step: {\"kind\": \"thermal\", \"iterations\", \"talus\"} or {\"kind\": \"hydraulic\", \"droplets\", \"seed\", \"erosion\", \"deposition\", \"inertia\"}.",
        args: &[
            A,
            ArgSpec {
                name: "erosion",
                ty: "object {\"kind\", ...}",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "preview-terrain-erosion",
        cmd: "preview_terrain_erosion",
        aliases: &["preview_terrain_erosion"],
        summary: "Show an erosion filter on a terrain in the Game view without saving it (same shape as erode-terrain); leave erosion out to put the saved ground back.",
        args: &[
            A,
            ArgSpec {
                name: "erosion",
                ty: "object {\"kind\", ...}",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "close-runtime",
        cmd: "close_runtime",
        aliases: &["close_runtime"],
        summary: "Close the game window without touching the project.",
        args: &[],
    },
    // ── Canvas: instructions ──────────────────────────────────────────────
    CommandSpec {
        name: "add-instruction",
        cmd: "add_instruction",
        aliases: &["add_instruction"],
        summary: "Add a block to a strand at a path.",
        args: &[
            ArgSpec {
                name: "strandId",
                ty: "id",
                required: true,
            },
            ArgSpec {
                name: "path",
                ty: "[{index, slot?}] address",
                required: true,
            },
            ArgSpec {
                name: "instruction",
                ty: "block object {\"id\", \"type\", ...}",
                required: true,
            },
            ArgSpec {
                name: "targetY",
                ty: "number",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "edit-instruction",
        cmd: "edit_instruction",
        aliases: &["edit_instruction"],
        summary: "Replace a block's whole value (its dropdown choice, say).",
        args: &[
            ArgSpec {
                name: "strandId",
                ty: "id",
                required: true,
            },
            ArgSpec {
                name: "path",
                ty: "[{index, slot?}] address",
                required: true,
            },
            ArgSpec {
                name: "instruction",
                ty: "block object {\"id\", \"type\", ...}",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "remove-instruction",
        cmd: "remove_instruction",
        aliases: &["remove_instruction"],
        summary: "Take blocks out (one, or count of them from path down), closing the gap.",
        args: &[
            ArgSpec {
                name: "strandId",
                ty: "id",
                required: true,
            },
            ArgSpec {
                name: "path",
                ty: "[{index, slot?}] address",
                required: true,
            },
            ArgSpec {
                name: "count",
                ty: "number",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "delete-instruction",
        cmd: "delete_instruction",
        aliases: &["delete_instruction"],
        summary: "Delete one block, splitting the rest off into its own strand.",
        args: &[
            ArgSpec {
                name: "strandId",
                ty: "id",
                required: true,
            },
            ArgSpec {
                name: "path",
                ty: "[{index, slot?}] address",
                required: true,
            },
            ArgSpec {
                name: "x",
                ty: "number",
                required: true,
            },
            ArgSpec {
                name: "y",
                ty: "number",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "paste-instructions",
        cmd: "paste_instructions",
        aliases: &["paste_instructions"],
        summary: "Drop a stack of blocks at (x, y) as a new strand, with fresh ids.",
        args: &[
            ArgSpec {
                name: "x",
                ty: "number",
                required: true,
            },
            ArgSpec {
                name: "y",
                ty: "number",
                required: true,
            },
            ArgSpec {
                name: "instructions",
                ty: "[block objects]",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "copy-instructions",
        cmd: "copy_instructions",
        aliases: &["copy_instructions"],
        summary: "Copy count blocks from path (the rest of that stack if left out) with their notes, as a fragment for paste-fragment.",
        args: &[
            ArgSpec {
                name: "strandId",
                ty: "id",
                required: true,
            },
            ArgSpec {
                name: "path",
                ty: "[{index, slot?}] address",
                required: true,
            },
            ArgSpec {
                name: "count",
                ty: "number",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "paste-fragment",
        cmd: "paste_fragment",
        aliases: &["paste_fragment"],
        summary: "Drop a copied fragment at (x, y) as a new strand with fresh ids and its notes, as one undo step.",
        args: &[
            ArgSpec {
                name: "x",
                ty: "number",
                required: true,
            },
            ArgSpec {
                name: "y",
                ty: "number",
                required: true,
            },
            ArgSpec {
                name: "fragment",
                ty: "object {...}",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "duplicate-instruction",
        cmd: "duplicate_instruction",
        aliases: &["duplicate_instruction"],
        summary: "Copy the block at path, with its bodies and notes, in right after it as one undo step.",
        args: &[
            ArgSpec {
                name: "strandId",
                ty: "id",
                required: true,
            },
            ArgSpec {
                name: "path",
                ty: "[{index, slot?}] address",
                required: true,
            },
        ],
    },
    // ── Canvas: strands ───────────────────────────────────────────────────
    CommandSpec {
        name: "add-strand",
        cmd: "add_strand",
        aliases: &["add_strand"],
        summary: "Start a fresh stack on the canvas, optionally with one block.",
        args: &[
            ArgSpec {
                name: "x",
                ty: "number",
                required: false,
            },
            ArgSpec {
                name: "y",
                ty: "number",
                required: false,
            },
            ArgSpec {
                name: "instruction",
                ty: "block object",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "remove-strand",
        cmd: "remove_strand",
        aliases: &["remove_strand"],
        summary: "Delete a whole stack from the canvas.",
        args: &[ArgSpec {
            name: "strandId",
            ty: "id",
            required: true,
        }],
    },
    CommandSpec {
        name: "move-strand",
        cmd: "move_strand",
        aliases: &["move_strand"],
        summary: "Move a stack to a new spot on the canvas.",
        args: &[
            ArgSpec {
                name: "strandId",
                ty: "id",
                required: true,
            },
            ArgSpec {
                name: "x",
                ty: "number",
                required: true,
            },
            ArgSpec {
                name: "y",
                ty: "number",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "split-strand",
        cmd: "split_strand",
        aliases: &["split_strand"],
        summary: "Split a stack from the block at path into its own strand.",
        args: &[
            ArgSpec {
                name: "strandId",
                ty: "id",
                required: true,
            },
            ArgSpec {
                name: "path",
                ty: "[{index, slot?}] address",
                required: true,
            },
            ArgSpec {
                name: "x",
                ty: "number",
                required: true,
            },
            ArgSpec {
                name: "y",
                ty: "number",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "merge-strand",
        cmd: "merge_strand",
        aliases: &["merge_strand"],
        summary: "Snap one stack onto another at a path.",
        args: &[
            ArgSpec {
                name: "draggedId",
                ty: "id",
                required: true,
            },
            ArgSpec {
                name: "targetId",
                ty: "id",
                required: true,
            },
            ArgSpec {
                name: "path",
                ty: "[{index, slot?}] address",
                required: true,
            },
            ArgSpec {
                name: "targetY",
                ty: "number",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "merge-tail",
        cmd: "merge_tail",
        aliases: &["merge_tail"],
        summary: "Move a stack's tail from a path onto another stack at a path.",
        args: &[
            ArgSpec {
                name: "strandId",
                ty: "id",
                required: true,
            },
            ArgSpec {
                name: "path",
                ty: "[{index, slot?}] address",
                required: true,
            },
            ArgSpec {
                name: "targetId",
                ty: "id",
                required: true,
            },
            ArgSpec {
                name: "targetPath",
                ty: "[{index, slot?}] address",
                required: true,
            },
            ArgSpec {
                name: "targetY",
                ty: "number",
                required: false,
            },
        ],
    },
    // ── Canvas: values ────────────────────────────────────────────────────
    CommandSpec {
        name: "edit-value-field",
        cmd: "edit_value_field",
        aliases: &["edit_value_field"],
        summary: "Type into a value slot (numbers can arrive half-written).",
        args: &[
            ArgSpec {
                name: "location",
                ty: "value location object",
                required: true,
            },
            ArgSpec {
                name: "text",
                ty: "string",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "set-value-kind",
        cmd: "set_value_kind",
        aliases: &["set_value_kind"],
        summary: "What occupies a slot: a variable, reporter, or a plain value.",
        args: &[
            ArgSpec {
                name: "location",
                ty: "value location object",
                required: true,
            },
            ArgSpec {
                name: "kind",
                ty: "kind name",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "take-value",
        cmd: "take_value",
        aliases: &["take_value"],
        summary: "Unplug whatever is in a slot, returning it.",
        args: &[ArgSpec {
            name: "location",
            ty: "value location object",
            required: true,
        }],
    },
    CommandSpec {
        name: "put-value",
        cmd: "put_value",
        aliases: &["put_value"],
        summary: "Plug a value node into a slot.",
        args: &[
            ArgSpec {
                name: "location",
                ty: "value location object",
                required: true,
            },
            ArgSpec {
                name: "value",
                ty: "value object {\"kind\", ...}",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "move-value",
        cmd: "move_value",
        aliases: &["move_value"],
        summary: "Drag a value block into another slot, or onto the canvas at x, y, as one undo step.",
        args: &[
            ArgSpec {
                name: "from",
                ty: "value location object",
                required: true,
            },
            ArgSpec {
                name: "to",
                ty: "value location object",
                required: false,
            },
            ArgSpec {
                name: "x",
                ty: "number",
                required: false,
            },
            ArgSpec {
                name: "y",
                ty: "number",
                required: false,
            },
            ArgSpec {
                name: "originBlockId",
                ty: "id",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "preview-value",
        cmd: "preview_value",
        aliases: &["preview_value"],
        summary: "What a value block would report right now.",
        args: &[ArgSpec {
            name: "value",
            ty: "value object",
            required: true,
        }],
    },
    CommandSpec {
        name: "create-floating-value",
        cmd: "create_floating_value",
        aliases: &["create_floating_value"],
        summary: "Park a value block on the canvas on its own.",
        args: &[
            ArgSpec {
                name: "x",
                ty: "number",
                required: true,
            },
            ArgSpec {
                name: "y",
                ty: "number",
                required: true,
            },
            ArgSpec {
                name: "value",
                ty: "value object",
                required: true,
            },
            ArgSpec {
                name: "originBlockId",
                ty: "id",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "move-floating-value",
        cmd: "move_floating_value",
        aliases: &["move_floating_value"],
        summary: "Move a parked value block.",
        args: &[
            ArgSpec {
                name: "floatingId",
                ty: "id",
                required: true,
            },
            ArgSpec {
                name: "x",
                ty: "number",
                required: true,
            },
            ArgSpec {
                name: "y",
                ty: "number",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "remove-floating-value",
        cmd: "remove_floating_value",
        aliases: &["remove_floating_value"],
        summary: "Delete a parked value block.",
        args: &[ArgSpec {
            name: "floatingId",
            ty: "id",
            required: true,
        }],
    },
    // ── Canvas: comments ──────────────────────────────────────────────────
    CommandSpec {
        name: "create-comment",
        cmd: "create_comment",
        aliases: &["create_comment"],
        summary: "Add a sticky note to the canvas.",
        args: &[
            ArgSpec {
                name: "x",
                ty: "number",
                required: true,
            },
            ArgSpec {
                name: "y",
                ty: "number",
                required: true,
            },
            ArgSpec {
                name: "text",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "attachedTo",
                ty: "id",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "move-comment",
        cmd: "move_comment",
        aliases: &["move_comment"],
        summary: "Move a sticky note.",
        args: &[
            ArgSpec {
                name: "commentId",
                ty: "id",
                required: true,
            },
            ArgSpec {
                name: "x",
                ty: "number",
                required: true,
            },
            ArgSpec {
                name: "y",
                ty: "number",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "edit-comment-text",
        cmd: "edit_comment_text",
        aliases: &["edit_comment_text"],
        summary: "Rewrite a sticky note's text.",
        args: &[
            ArgSpec {
                name: "commentId",
                ty: "id",
                required: true,
            },
            ArgSpec {
                name: "text",
                ty: "string",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "set-comment-collapsed",
        cmd: "set_comment_collapsed",
        aliases: &["set_comment_collapsed"],
        summary: "Collapse or expand a sticky note.",
        args: &[
            ArgSpec {
                name: "commentId",
                ty: "id",
                required: true,
            },
            ArgSpec {
                name: "collapsed",
                ty: "bool",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "remove-comment",
        cmd: "remove_comment",
        aliases: &["remove_comment"],
        summary: "Delete a sticky note.",
        args: &[ArgSpec {
            name: "commentId",
            ty: "id",
            required: true,
        }],
    },
    // ── Variables and custom blocks ───────────────────────────────────────
    CommandSpec {
        name: "create-variable",
        cmd: "create_variable",
        aliases: &["create_variable"],
        summary: "Make a global or actor-scoped variable.",
        args: &[
            ArgSpec {
                name: "name",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "scope",
                ty: "actor|global",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "rename-variable",
        cmd: "rename_variable",
        aliases: &["rename_variable"],
        summary: "Rename a variable, wherever it lives.",
        args: &[
            ArgSpec {
                name: "oldName",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "newName",
                ty: "string",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "delete-variable",
        cmd: "delete_variable",
        aliases: &["delete_variable"],
        summary: "Delete a variable, wherever it lives.",
        args: &[ArgSpec {
            name: "name",
            ty: "string",
            required: true,
        }],
    },
    CommandSpec {
        name: "create-input-action",
        cmd: "create_input_action",
        aliases: &["create_input_action"],
        summary: "Declare a named input action with no bindings.",
        args: &[ArgSpec {
            name: "name",
            ty: "string",
            required: true,
        }],
    },
    CommandSpec {
        name: "rename-input-action",
        cmd: "rename_input_action",
        aliases: &["rename_input_action"],
        summary: "Rename an input action and every block that names it.",
        args: &[
            ArgSpec {
                name: "oldName",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "newName",
                ty: "string",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "delete-input-action",
        cmd: "delete_input_action",
        aliases: &["delete_input_action"],
        summary: "Delete an input action. Blocks naming it read as unheld.",
        args: &[ArgSpec {
            name: "name",
            ty: "string",
            required: true,
        }],
    },
    CommandSpec {
        name: "add-input-binding",
        cmd: "add_input_binding",
        aliases: &["add_input_binding"],
        summary: "Add one binding (space, mouse:left, gamepad:south) to an action.",
        args: &[
            ArgSpec {
                name: "name",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "binding",
                ty: "string",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "remove-input-binding",
        cmd: "remove_input_binding",
        aliases: &["remove_input_binding"],
        summary: "Remove one binding from an action.",
        args: &[
            ArgSpec {
                name: "name",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "binding",
                ty: "string",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "clear-input-bindings",
        cmd: "clear_input_bindings",
        aliases: &["clear_input_bindings"],
        summary: "Forget every binding an action has.",
        args: &[ArgSpec {
            name: "name",
            ty: "string",
            required: true,
        }],
    },
    CommandSpec {
        name: "create-list",
        cmd: "create_list",
        aliases: &["create_list"],
        summary: "Make a global or actor-scoped list.",
        args: &[
            ArgSpec {
                name: "name",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "scope",
                ty: "actor|global",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "rename-list",
        cmd: "rename_list",
        aliases: &["rename_list"],
        summary: "Rename a list, wherever it lives.",
        args: &[
            ArgSpec {
                name: "oldName",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "newName",
                ty: "string",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "delete-list",
        cmd: "delete_list",
        aliases: &["delete_list"],
        summary: "Delete a list, wherever it lives.",
        args: &[ArgSpec {
            name: "name",
            ty: "string",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-list-items",
        cmd: "set_list_items",
        aliases: &["set_list_items"],
        summary: "Replace a list's items with literal numbers/text.",
        args: &[
            ArgSpec {
                name: "name",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "items",
                ty: "[{kind: Number|Text, value}]",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "set-list-editor-state",
        cmd: "set_list_editor_state",
        aliases: &["set_list_editor_state"],
        summary: "Show or hide a list's canvas editor and where it sits.",
        args: &[
            ArgSpec {
                name: "name",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "visible",
                ty: "bool",
                required: true,
            },
            ArgSpec {
                name: "x",
                ty: "number",
                required: true,
            },
            ArgSpec {
                name: "y",
                ty: "number",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "create-dict",
        cmd: "create_dict",
        aliases: &["create_dict"],
        summary: "Make a global or actor-scoped dict.",
        args: &[
            ArgSpec {
                name: "name",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "scope",
                ty: "actor|global",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "rename-dict",
        cmd: "rename_dict",
        aliases: &["rename_dict"],
        summary: "Rename a dict, wherever it lives.",
        args: &[
            ArgSpec {
                name: "oldName",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "newName",
                ty: "string",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "delete-dict",
        cmd: "delete_dict",
        aliases: &["delete_dict"],
        summary: "Delete a dict, wherever it lives.",
        args: &[ArgSpec {
            name: "name",
            ty: "string",
            required: true,
        }],
    },
    CommandSpec {
        name: "set-dict-entries",
        cmd: "set_dict_entries",
        aliases: &["set_dict_entries"],
        summary: "Replace a dict's entries with literal keys and number/text values.",
        args: &[
            ArgSpec {
                name: "name",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "entries",
                ty: "[{key, value: {kind: Number|Text, value}}]",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "set-dict-editor-state",
        cmd: "set_dict_editor_state",
        aliases: &["set_dict_editor_state"],
        summary: "Show or hide a dict's canvas editor and where it sits.",
        args: &[
            ArgSpec {
                name: "name",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "visible",
                ty: "bool",
                required: true,
            },
            ArgSpec {
                name: "x",
                ty: "number",
                required: true,
            },
            ArgSpec {
                name: "y",
                ty: "number",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "create-block",
        cmd: "create_block",
        aliases: &["create_block"],
        summary: "Make a custom block (My Blocks) from pieces.",
        args: &[
            ArgSpec {
                name: "pieces",
                ty: "[{kind: Label|Input, id, ...}]",
                required: true,
            },
            ArgSpec {
                name: "shape",
                ty: "Normal|Ending|ReturnsValue|ReturnsBool",
                required: true,
            },
            ArgSpec {
                name: "color",
                ty: "#RRGGBB",
                required: true,
            },
            ArgSpec {
                name: "identifier",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "description",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "icon",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "edit-block",
        cmd: "edit_block",
        aliases: &["edit_block"],
        summary: "Redefine a custom block's prototype.",
        args: &[
            ArgSpec {
                name: "blockId",
                ty: "id",
                required: true,
            },
            ArgSpec {
                name: "pieces",
                ty: "[{kind: Label|Input, id, ...}]",
                required: true,
            },
            ArgSpec {
                name: "shape",
                ty: "Normal|Ending|ReturnsValue|ReturnsBool",
                required: true,
            },
            ArgSpec {
                name: "color",
                ty: "#RRGGBB",
                required: true,
            },
            ArgSpec {
                name: "identifier",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "description",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "icon",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "delete-block",
        cmd: "delete_block",
        aliases: &["delete_block"],
        summary: "Delete a custom block and every call of it.",
        args: &[ArgSpec {
            name: "blockId",
            ty: "id",
            required: true,
        }],
    },
    // ── Undo, log ─────────────────────────────────────────────────────────
    CommandSpec {
        name: "undo",
        cmd: "undo",
        aliases: &[],
        summary: "Undo the last edit.",
        args: &[],
    },
    CommandSpec {
        name: "redo",
        cmd: "redo",
        aliases: &[],
        summary: "Redo the undone edit.",
        args: &[],
    },
    CommandSpec {
        name: "push-log",
        cmd: "push_log",
        aliases: &["push_log"],
        summary: "Add a line to the run log yourself.",
        args: &[
            ArgSpec {
                name: "kind",
                ty: "say|error",
                required: true,
            },
            ArgSpec {
                name: "text",
                ty: "string",
                required: true,
            },
        ],
    },
    // ── Plugins ───────────────────────────────────────────────────────────
    CommandSpec {
        name: "plugin-list",
        cmd: "plugin_list",
        aliases: &["plugins"],
        summary: "The open project's plugins: what is installed, what failed to load, direct dependencies and the dependency tree.",
        args: &[],
    },
    CommandSpec {
        name: "plugin-catalog",
        cmd: "plugin_catalog",
        aliases: &[],
        summary: "Browse the Blockworked Community plugin catalog. Each item shows the installed version in the open project, whether an update is available and whether this editor and machine can run it.",
        args: &[
            ArgSpec {
                name: "q",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "offline",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "plugin-check",
        cmd: "plugin_check",
        aliases: &[],
        summary: "Every plugin record that needs attention (missing plugin, unknown type, newer or older schema, invalid payload) and whether the project may run.",
        args: &[],
    },
    CommandSpec {
        name: "plugin-diagnostics",
        cmd: "plugin_diagnostics",
        aliases: &[],
        summary: "What plugin calls cost and report: per-op call counts and timings, counters, gauges, markers and recent errors, for the editor's modules and for the running world.",
        args: &[],
    },
    CommandSpec {
        name: "plugin-commands",
        cmd: "plugin_commands",
        aliases: &[],
        summary: "The commands installed plugins contribute, as plugin-id/name with their arguments. Run one as a shell command by that name, or through plugin-call.",
        args: &[],
    },
    CommandSpec {
        name: "plugin-install",
        cmd: "plugin_install",
        aliases: &["plugin-add"],
        summary: "Install a plugin and its dependencies into the project. The whole graph is resolved first and nothing changes if it fails. Sources: path:<dir>, archive:<zip>, git:<url>#<commit>, registry:<name>; none means the project's registries.",
        args: &[
            ArgSpec {
                name: "id",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "version",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "source",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "features",
                ty: "[plugin ids]",
                required: false,
            },
            ArgSpec {
                name: "dryRun",
                ty: "bool",
                required: false,
            },
            ArgSpec {
                name: "offline",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "plugin-remove",
        cmd: "plugin_remove",
        aliases: &[],
        summary: "Remove a direct plugin dependency. Records the plugin owned stay in the project; the answer lists them.",
        args: &[
            ArgSpec {
                name: "id",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "dryRun",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "plugin-update",
        cmd: "plugin_update",
        aliases: &[],
        summary: "Move plugins (all when ids is empty) to the newest versions their requirements allow. Nothing else ever changes a locked version.",
        args: &[
            ArgSpec {
                name: "ids",
                ty: "[plugin ids]",
                required: false,
            },
            ArgSpec {
                name: "dryRun",
                ty: "bool",
                required: false,
            },
            ArgSpec {
                name: "offline",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "plugin-pin",
        cmd: "plugin_pin",
        aliases: &[],
        summary: "Hold a direct dependency at exactly one version.",
        args: &[
            ArgSpec {
                name: "id",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "version",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "offline",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "plugin-sync",
        cmd: "plugin_sync",
        aliases: &[],
        summary: "Install exactly what plugins.lock says, fetching what the cache lacks and verifying every hash. Never upgrades.",
        args: &[
            ArgSpec {
                name: "dryRun",
                ty: "bool",
                required: false,
            },
            ArgSpec {
                name: "offline",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "plugin-rollback",
        cmd: "plugin_rollback",
        aliases: &[],
        summary: "Undo the last plugin install, update or removal, restoring plugins.json and plugins.lock. Works offline.",
        args: &[],
    },
    CommandSpec {
        name: "plugin-registry",
        cmd: "plugin_registry",
        aliases: &[],
        summary: "Add a registry to plugins.json under a name: a folder (relative to the project) or an https:// URL serving a published registry folder (index.json and archives/).",
        args: &[
            ArgSpec {
                name: "name",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "path",
                ty: "string",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "plugin-data-gc",
        cmd: "plugin_data_gc",
        aliases: &[],
        summary: "Remove content blobs (storage put/get) that no plugin record, stored key or other blob names, from the project's plugin data and saves. dryRun=true only reports. Refused while a game runs.",
        args: &[ArgSpec {
            name: "dryRun",
            ty: "bool",
            required: false,
        }],
    },
    CommandSpec {
        name: "export-manifest",
        cmd: "export_manifest",
        aliases: &[],
        summary: "Packaging tool: write export.json into out, an export platform's folder, and check the folder is whole.",
        args: &[
            ArgSpec {
                name: "out",
                ty: "folder path",
                required: true,
            },
            ArgSpec {
                name: "target",
                ty: "target triple (default: this machine)",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "engine-kit",
        cmd: "engine_kit",
        aliases: &[],
        summary: "Packaging tool: write the engine kit an install carries (sources, vendored crates, the compiled engine and its link flags) into out, so engine plugins build without a source tree or Cargo. platform=<export platform folder> writes that desktop's engine instead.",
        args: &[
            ArgSpec {
                name: "out",
                ty: "folder path",
                required: true,
            },
            ArgSpec {
                name: "source",
                ty: "folder path",
                required: false,
            },
            ArgSpec {
                name: "platform",
                ty: "folder path",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "build-project-runtime",
        cmd: "build_project_runtime",
        aliases: &[],
        summary: "Build the open project's own runtime with its plugins' engine crates linked in; Play then starts it as a child process. An engine plugin not installed from a path: folder must be trusted in the editor first.",
        args: &[],
    },
    CommandSpec {
        name: "start-build-project-runtime",
        cmd: "start_build_project_runtime",
        aliases: &[],
        summary: "Start building the open project's runtime in the background and return its job status. Poll project-runtime-build-status; only one build runs at a time.",
        args: &[],
    },
    CommandSpec {
        name: "project-runtime-build-status",
        cmd: "project_runtime_build_status",
        aliases: &[],
        summary: "Status of a project runtime build job, with step, compiler detail and the first error.",
        args: &[ArgSpec {
            name: "id",
            ty: "number",
            required: true,
        }],
    },
    CommandSpec {
        name: "cancel-build-project-runtime",
        cmd: "cancel_build_project_runtime",
        aliases: &[],
        summary: "Cancel a running project runtime build job.",
        args: &[ArgSpec {
            name: "id",
            ty: "number",
            required: true,
        }],
    },
    CommandSpec {
        name: "plugin-gc",
        cmd: "plugin_gc",
        aliases: &[],
        summary: "Delete cached packages no project on the Dashboard (or its plugin history) still needs.",
        args: &[],
    },
    CommandSpec {
        name: "plugin-migrate",
        cmd: "plugin_migrate",
        aliases: &[],
        summary: "Upgrade every record of a plugin to its schema's current version. All records or none; a snapshot of the old ones is kept.",
        args: &[
            ArgSpec {
                name: "id",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "dryRun",
                ty: "bool",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "plugin-call",
        cmd: "plugin_call",
        aliases: &[],
        summary: "Run a command a plugin contributes, by plugin-id/name, with its arguments as an object.",
        args: &[
            ArgSpec {
                name: "command",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "args",
                ty: "object {...}",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "plugin-apply-output",
        cmd: "plugin_apply_output",
        aliases: &[],
        summary: "Apply a reviewed editor query. Pass the command and arguments from plugin-call with its review object as expected.",
        args: &[
            ArgSpec {
                name: "command",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "args",
                ty: "object {...}",
                required: true,
            },
            ArgSpec {
                name: "expected",
                ty: "object {...}",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "plugin-importers",
        cmd: "plugin_importers",
        aliases: &[],
        summary: "List the importers and build hooks installed plugins add, and how each imported file stands against its source.",
        args: &[],
    },
    CommandSpec {
        name: "plugin-imports",
        cmd: "plugin_imports",
        aliases: &[],
        summary: "Every remembered import and whether it is current (fresh, source changed, dependency changed, output missing or edited, source missing).",
        args: &[],
    },
    CommandSpec {
        name: "plugin-import",
        cmd: "plugin_import",
        aliases: &[],
        summary: "Run a plugin's importer over a project file under assets/ and write what it makes to <file>.imported/. Replaces what the last import of that file wrote.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "asset path",
                required: true,
            },
            ArgSpec {
                name: "importer",
                ty: "string",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "plugin-reimport",
        cmd: "plugin_reimport",
        aliases: &[],
        summary: "Import again every file whose source, dependency or output changed since its last import (Play and Build do this too). With a path, imports that one file again even if its output was edited by hand.",
        args: &[ArgSpec {
            name: "path",
            ty: "asset path",
            required: false,
        }],
    },
    CommandSpec {
        name: "plugin-run-block",
        cmd: "plugin_run_block",
        aliases: &[],
        summary: "Run a plugin block as a game strand would: its command with the slot values in the schema's slot order. The actor is who a command that wants one defaults to.",
        args: &[
            ArgSpec {
                name: "plugin",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "block",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "args",
                ty: "[slot values]",
                required: false,
            },
            ArgSpec {
                name: "actor",
                ty: "id",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "plugin-run-tool",
        cmd: "plugin_run_tool",
        aliases: &[],
        summary: "Run a plugin's scene-view tool as a click or a stroke would: the tool's command with its arguments read from `hit` (the cast's answer), or from each of `hits`, and `options`. A stroke is one undo step.",
        args: &[
            ArgSpec {
                name: "plugin",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "tool",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "hit",
                ty: "object",
                required: false,
            },
            ArgSpec {
                name: "hits",
                ty: "[{cast answers}]",
                required: false,
            },
            ArgSpec {
                name: "options",
                ty: "object",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "plugin-inspect",
        cmd: "plugin_inspect",
        aliases: &[],
        summary: "Verify a package folder and say what it is (id, version, tier, capabilities, what it contributes) without installing it.",
        args: &[ArgSpec {
            name: "path",
            ty: "folder path",
            required: true,
        }],
    },
    CommandSpec {
        name: "plugin-new",
        cmd: "plugin_new",
        aliases: &[],
        summary: "Author tool: write a starter package folder (template declarative, sealed and installable; portable, a Rust crate with a test harness and build.sh; native, the same crate plus native libraries; or engine, a sealed crate against blockloom-engine linked into the project runtime).",
        args: &[
            ArgSpec {
                name: "path",
                ty: "folder path",
                required: true,
            },
            ArgSpec {
                name: "id",
                ty: "id",
                required: true,
            },
            ArgSpec {
                name: "name",
                ty: "string",
                required: false,
            },
            ArgSpec {
                name: "template",
                ty: "declarative | portable | native",
                required: false,
            },
            ArgSpec {
                name: "sdk",
                ty: "folder path",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "plugin-add-native",
        cmd: "plugin_add_native",
        aliases: &[],
        summary: "Author tool: record a built native library (a file in the package) under a target triple in a package folder's plugin.json, mark it native and seal it.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "folder path",
                required: true,
            },
            ArgSpec {
                name: "target",
                ty: "string",
                required: true,
            },
            ArgSpec {
                name: "library",
                ty: "file path",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "plugin-seal",
        cmd: "plugin_seal",
        aliases: &[],
        summary: "Author tool: write the sha256 of every file into a package folder's plugin.json and verify the package.",
        args: &[ArgSpec {
            name: "path",
            ty: "folder path",
            required: true,
        }],
    },
    CommandSpec {
        name: "plugin-publish",
        cmd: "plugin_publish",
        aliases: &[],
        summary: "Author tool: publish a sealed package folder to a folder registry. A published version is immutable.",
        args: &[
            ArgSpec {
                name: "path",
                ty: "folder path",
                required: true,
            },
            ArgSpec {
                name: "registry",
                ty: "folder path",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "add-plugin-component",
        cmd: "add_plugin_component",
        aliases: &[],
        summary: "Add a plugin's component (plugin-id/Type) to an actor, validated against the plugin's schema and starting from its defaults.",
        args: &[
            A,
            ArgSpec {
                name: "component",
                ty: "component name",
                required: true,
            },
            ArgSpec {
                name: "payload",
                ty: "object {...}",
                required: false,
            },
        ],
    },
    CommandSpec {
        name: "set-plugin-component",
        cmd: "set_plugin_component",
        aliases: &[],
        summary: "Replace the payload of a plugin component an actor already has.",
        args: &[
            A,
            ArgSpec {
                name: "component",
                ty: "component name",
                required: true,
            },
            ArgSpec {
                name: "payload",
                ty: "object {...}",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "set-plugin-resource",
        cmd: "set_plugin_resource",
        aliases: &[],
        summary: "Set a project resource a plugin owns (plugin-id/Type).",
        args: &[
            ArgSpec {
                name: "resource",
                ty: "component name",
                required: true,
            },
            ArgSpec {
                name: "payload",
                ty: "object {...}",
                required: true,
            },
        ],
    },
    CommandSpec {
        name: "remove-plugin-resource",
        cmd: "remove_plugin_resource",
        aliases: &[],
        summary: "Remove a project resource a plugin owns.",
        args: &[ArgSpec {
            name: "resource",
            ty: "component name",
            required: true,
        }],
    },
    CommandSpec {
        name: "clear-log",
        cmd: "clear_log",
        aliases: &["clear_log"],
        summary: "Empty the run log.",
        args: &[],
    },
];

fn command(name: &str) -> Option<&'static CommandSpec> {
    COMMANDS
        .iter()
        .find(|spec| spec.name == name || spec.cmd == name || spec.aliases.contains(&name))
}

// ─── Parsing ─────────────────────────────────────────────────────────────

/// What a parsed line wants the shell to do.
#[derive(Debug)]
pub enum Action {
    Exit,
    Help(Option<String>),
    /// Run `spec`'s backend command with these arguments.
    Run {
        spec: &'static CommandSpec,
        args: Map<String, Value>,
    },
    /// Run a command an installed plugin contributes, named `plugin-id/name`.
    /// Its arguments are checked against the plugin's own schema.
    Plugin {
        command: String,
        args: Map<String, Value>,
    },
}

/// Splits a line into (name, rest) at the first run of whitespace.
fn split_command(line: &str) -> (&str, &str) {
    let line = line.trim();
    match line.find(char::is_whitespace) {
        Some(i) => (&line[..i], line[i..].trim()),
        None => (line, ""),
    }
}

/// Splits the rest into `key=value` tokens. Quotes and brackets are tracked
/// so whitespace inside them doesn't split the token, but the raw text is
/// preserved untouched - a value that is JSON stays JSON, whatever it contains.
fn tokenize(line: &str) -> Vec<String> {
    let chars: Vec<char> = line.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        let start = i;
        let mut quote = None;
        let mut depth: i32 = 0;
        while i < chars.len() {
            let c = chars[i];
            match quote {
                Some(q) => {
                    if c == q {
                        quote = None;
                    }
                }
                None => match c {
                    '"' | '\'' => quote = Some(c),
                    '{' | '[' => depth += 1,
                    '}' | ']' => depth -= 1,
                    c if c.is_whitespace() && depth == 0 => break,
                    _ => {}
                },
            }
            i += 1;
        }
        if i > start {
            tokens.push(chars[start..i].iter().collect());
        }
    }
    tokens
}

/// A value that parses as JSON keeps its type; anything else is a string,
/// with a pair of matching quotes that were just grouping stripped off.
fn coerce_value(raw: &str) -> Value {
    if let Ok(value) = serde_json::from_str(raw) {
        return value;
    }
    let raw = raw.trim();
    let bare = if raw.len() >= 2
        && ((raw.starts_with('"') && raw.ends_with('"'))
            || (raw.starts_with('\'') && raw.ends_with('\'')))
    {
        &raw[1..raw.len() - 1]
    } else {
        raw
    };
    Value::String(bare.to_string())
}

/// Parses the argument half of a command line into a JSON object.
fn parse_args(rest: &str) -> Result<Map<String, Value>, String> {
    if rest.is_empty() {
        return Ok(Map::new());
    }
    if rest.starts_with('{') {
        let value: Value =
            serde_json::from_str(rest).map_err(|e| format!("Bad JSON arguments: {e}"))?;
        return match value {
            Value::Object(map) => Ok(map),
            _ => Err("The JSON arguments must be an object".to_string()),
        };
    }
    let mut args = Map::new();
    for token in tokenize(rest) {
        let Some(eq) = token.find('=') else {
            return Err(format!(
                "Expected \"key=value\", got \"{token}\". See \"help <command>\"."
            ));
        };
        let name = &token[..eq];
        let value = coerce_value(&token[eq + 1..]);
        if name.is_empty() {
            return Err("Expected \"key=value\", got an empty key".to_string());
        }
        args.insert(name.to_string(), value);
    }
    Ok(args)
}

/// Parses one shell line. `#` comments and blank lines come back as nothing
/// for the caller to skip.
pub fn parse(line: &str) -> Result<Option<Action>, String> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return Ok(None);
    }
    let (name, rest) = split_command(line);
    match name {
        "exit" | "quit" | "q" => return Ok(Some(Action::Exit)),
        "help" | "commands" => {
            let topic = if rest.is_empty() {
                None
            } else {
                Some(rest.to_string())
            };
            return Ok(Some(Action::Help(topic)));
        }
        _ => {}
    }
    if name.contains('/') {
        return Ok(Some(Action::Plugin {
            command: name.to_string(),
            args: parse_args(rest)?,
        }));
    }
    let Some(spec) = command(name) else {
        return Err(format!(
            "Unknown command \"{name}\". Type \"help\" for the list."
        ));
    };
    Ok(Some(Action::Run {
        spec,
        args: parse_args(rest)?,
    }))
}

// ─── Help ────────────────────────────────────────────────────────────────

/// The one-line documentation every command gets in the `help` list.
fn help_line(spec: &CommandSpec) -> String {
    format!("{}: {}", spec.name, spec.summary)
}

/// Lists every command with its summary.
pub(crate) fn help() -> String {
    let mut lines = vec![
        "A shell onto Blockloom's backend. Each line is a command; each has".to_string(),
        "key=value arguments (or one JSON object), and a fresh full state snapshot".to_string(),
        "comes back with every response. \"help <command>\" shows one command's".to_string(),
        "arguments.".to_string(),
        String::new(),
    ];
    lines.extend(COMMANDS.iter().map(help_line));
    lines.push(String::new());
    lines.push(
        "Shell words: help, commands, exit, quit. Lines starting with # are ignored.".to_string(),
    );
    lines.join("\n")
}

/// One command's full documentation.
fn help_for(topic: &str) -> Result<String, String> {
    let spec = command(topic)
        .ok_or_else(|| format!("\"{topic}\" isn't a command. Type \"help\" for the list."))?;
    let mut lines = vec![format!("{} - {}", spec.name, spec.summary)];
    if !spec.args.is_empty() {
        lines.push(String::from("Arguments:"));
        for arg in spec.args {
            let optional = if arg.required { "" } else { " (optional)" };
            lines.push(format!("  {}: {}{}", arg.name, arg.ty, optional));
        }
    } else {
        lines.push("No arguments.".to_string());
    }
    lines.push(format!("Dispatcher name: \"{}\".", spec.cmd));
    Ok(lines.join("\n"))
}

// ─── Specs ────────────────────────────────────────────────────────────────

/// The whole command registry as JSON, keyed so a machine can build a tool
/// list straight from it. Printed by the shell's `--specs` flag, and what an
/// MCP host reads at startup so its tools can't drift from the commands.
pub fn specs_json() -> String {
    let payload = serde_json::json!({ "commands": COMMANDS });
    serde_json::to_string(&payload).unwrap_or_else(|e| e.to_string())
}

// ─── Running ─────────────────────────────────────────────────────────────

// Routine shell snapshots should never carry a reusable game invite.
fn public_state(mut state: Value) -> Value {
    if let Some(session) = state.get_mut("lan_session").and_then(Value::as_object_mut) {
        session.remove("invite");
    }
    state
}

fn command_result(cmd: &str, result: Value) -> Value {
    if cmd == "get_state" {
        public_state(result)
    } else {
        result
    }
}

/// Runs one shell line and returns the JSON response object. `with_state`
/// false leaves `state` null, for callers who only want the result.
pub fn run(backend: &Backend, line: &str, with_state: bool) -> Value {
    let state = || {
        if with_state {
            backend
                .dispatch("get_state", json!({}))
                .map(public_state)
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        }
    };
    let action = match parse(line) {
        Ok(Some(action)) => action,
        Ok(None) => return json!({"ok": true, "result": null, "error": null, "state": state()}),
        Err(error) => {
            return json!({"ok": false, "result": null, "error": error, "state": state()});
        }
    };
    match action {
        Action::Exit | Action::Help(_) => {
            // The binary reads these itself; this is only reached if it didn't.
            let result = match action {
                Action::Help(None) => Value::String(help()),
                Action::Help(Some(topic)) => match help_for(&topic) {
                    Ok(text) => Value::String(text),
                    Err(error) => {
                        return json!({"ok": false, "result": null, "error": error, "state":
                            state()});
                    }
                },
                _ => Value::Null,
            };
            json!({"ok": true, "result": result, "error": null, "state": state()})
        }
        Action::Run { spec, args } => match backend.dispatch(spec.cmd, Value::Object(args)) {
            Ok(result) => {
                json!({"ok": true, "result": command_result(spec.cmd, result), "error": null, "state": state()})
            }
            Err(error) => json!({"ok": false, "result": null, "error": error, "state": state()}),
        },
        Action::Plugin { command, args } => {
            match backend.dispatch("plugin_call", plugin_call_args(command, args)) {
                Ok(result) => {
                    json!({"ok": true, "result": result, "error": null, "state": state()})
                }
                Err(error) => {
                    json!({"ok": false, "result": null, "error": error, "state": state()})
                }
            }
        }
    }
}

/// Arguments of a `plugin_call` made from a `plugin-id/name` shell line.
fn plugin_call_args(command: String, args: Map<String, Value>) -> Value {
    json!({"command": command, "args": Value::Object(args)})
}

/// Runs one shell line against an attached editor and returns the same JSON
/// response object as [`run`]. Blank lines, comments and `help` are answered
/// locally; every real command goes through `forward`, which should send
/// `(cmd, args)` down the attach socket and answer the server's whole
/// response object.
pub fn run_forwarded(
    forward: &mut dyn FnMut(&str, Value) -> Result<Value, String>,
    line: &str,
    with_state: bool,
) -> Value {
    let state = |forward: &mut dyn FnMut(&str, Value) -> Result<Value, String>| {
        if !with_state {
            return Value::Null;
        }
        match forward("get_state", json!({})) {
            Ok(response) => public_state(response.get("state").cloned().unwrap_or(Value::Null)),
            Err(_) => Value::Null,
        }
    };
    let action = match parse(line) {
        Ok(Some(action)) => action,
        Ok(None) => {
            return json!({"ok": true, "result": null, "error": null, "state": state(forward)});
        }
        Err(error) => {
            return json!({"ok": false, "result": null, "error": error, "state": state(forward)});
        }
    };
    match action {
        Action::Exit => {
            json!({"ok": true, "result": null, "error": null, "state": Value::Null})
        }
        Action::Help(topic) => {
            let result = match topic {
                None => Value::String(help()),
                Some(topic) => match help_for(&topic) {
                    Ok(text) => Value::String(text),
                    Err(error) => {
                        return json!({"ok": false, "result": null, "error": error, "state":
                            state(forward)});
                    }
                },
            };
            json!({"ok": true, "result": result, "error": null, "state": state(forward)})
        }
        action @ (Action::Run { .. } | Action::Plugin { .. }) => {
            let (cmd, args) = match action {
                Action::Run { spec, args } => (spec.cmd, Value::Object(args)),
                Action::Plugin { command, args } => {
                    ("plugin_call", plugin_call_args(command, args))
                }
                _ => unreachable!(),
            };
            match forward(cmd, args) {
                Ok(response) => {
                    let state = if with_state {
                        public_state(response.get("state").cloned().unwrap_or(Value::Null))
                    } else {
                        Value::Null
                    };
                    json!({
                        "ok": response.get("ok").cloned().unwrap_or(Value::Bool(false)),
                        "result": command_result(cmd, response.get("result").cloned().unwrap_or(Value::Null)),
                        "error": response.get("error").cloned().unwrap_or(Value::Null),
                        "state": state,
                    })
                }
                Err(error) => {
                    json!({"ok": false, "result": null, "error": error, "state": state(forward)})
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_args_ok(rest: &str) -> Map<String, Value> {
        parse_args(rest).unwrap()
    }

    #[test]
    fn kebab_names_map_onto_dispatch_commands() {
        assert_eq!(command("create-project").unwrap().cmd, "create_project");
        assert_eq!(command("add-actor").unwrap().cmd, "add_actor");
        assert_eq!(command("set-fixed-rate").unwrap().cmd, "set_fixed_rate");
    }

    #[test]
    fn camel_case_and_aliases_work_too() {
        assert_eq!(command("create_project").unwrap().name, "create-project");
        assert_eq!(command("state").unwrap().cmd, "get_state");
        assert_eq!(command("get-state").unwrap().cmd, "get_state");
    }

    #[test]
    fn every_registry_name_is_unique() {
        let mut names: Vec<&str> = COMMANDS.iter().map(|c| c.name).collect();
        names.sort();
        let before = names.len();
        names.dedup();
        assert_eq!(before, names.len());
    }

    #[test]
    fn every_command_has_a_summary() {
        assert!(COMMANDS.iter().all(|c| !c.summary.is_empty()));
    }

    #[test]
    fn simple_key_value_args_parse() {
        let args = parse_args_ok("shape=Circle name=Ball");
        assert_eq!(args["shape"], "Circle");
        assert_eq!(args["name"], "Ball");
    }

    #[test]
    fn numbers_keep_their_type() {
        let args = parse_args_ok("x=10 y=-3.5");
        assert_eq!(args["x"], 10);
        assert_eq!(args["y"], -3.5);
    }

    #[test]
    fn quoted_numbers_stay_text() {
        let args = parse_args_ok("name=\"123\"");
        assert_eq!(args["name"], "123");
    }

    #[test]
    fn quoted_values_keep_the_spaces() {
        let args = parse_args_ok("name=\"two words\" source='a b c'");
        assert_eq!(args["name"], "two words");
        assert_eq!(args["source"], "a b c");
    }

    #[test]
    fn arrays_and_objects_parse_as_json() {
        let args = parse_args_ok("gravity=[0,-981,0] value={\"kind\":\"Number\",\"value\":5}");
        assert_eq!(args["gravity"][1], -981.0);
        assert_eq!(args["value"]["kind"], "Number");
    }

    #[test]
    fn json_arguments_with_spaces_stay_one_token() {
        let args = parse_args_ok("placement={\"position\": [1, 2, 3], \"rotation\": [0, 0, 0]}");
        assert_eq!(args["placement"]["position"], json!([1, 2, 3]));
    }

    #[test]
    fn a_whole_json_object_takes_over_the_arguments() {
        let (name, rest) = split_command("set-camera {\"zoom\": 2}");
        assert_eq!(name, "set-camera");
        let args = parse_args_ok(rest);
        assert_eq!(args["zoom"], 2);
    }

    #[test]
    fn missing_equals_is_an_error() {
        assert!(parse_args("just a token").is_err());
    }

    #[test]
    fn only_session_status_returns_a_private_invite() {
        let session = json!({"open":true,"invite":"private-marker"});
        let state = json!({"lan_session":session});
        let mut forward = |cmd: &str, _: Value| {
            Ok(json!({"ok":true, "state":state,
            "result":if cmd == "session_status" { &session } else { &state }}))
        };
        let public = run_forwarded(&mut forward, "state", true);
        assert_eq!(public["result"]["lan_session"]["open"], true);
        assert!(!public.to_string().contains("private-marker"));
        let private = run_forwarded(&mut forward, "session-status", true);
        assert_eq!(private["result"]["invite"], "private-marker");
        assert!(private["state"]["lan_session"]["invite"].is_null());
        assert!(parse("join-lan file=join.txt").is_ok());
        assert!(parse("open-relay file=host-1.txt max_guests=2").is_ok());
    }

    #[test]
    fn forwarded_commands_keep_the_response_shape() {
        let mut forward = |cmd: &str, _args: Value| -> Result<Value, String> {
            assert_eq!(cmd, "add_actor");
            Ok(json!({
                "ok": true,
                "result": "a1",
                "error": null,
                "state": {"project": null},
            }))
        };
        let response = run_forwarded(&mut forward, "add-actor shape=Circle", true);
        assert_eq!(response["ok"], Value::Bool(true));
        assert_eq!(response["result"], "a1");
        assert_eq!(response["state"]["project"], Value::Null);
    }

    #[test]
    fn forwarded_help_is_answered_locally() {
        let mut forward = |_: &str, _: Value| -> Result<Value, String> {
            panic!("help must not reach the editor");
        };
        let response = run_forwarded(&mut forward, "help sync-status", false);
        assert_eq!(response["ok"], Value::Bool(true));
        assert!(response["result"].as_str().unwrap().contains("sync-status"));
    }

    #[test]
    fn a_dead_attach_server_errors_like_a_failed_command() {
        let mut forward = |_: &str, _: Value| -> Result<Value, String> {
            Err("The editor closed the attach connection".to_string())
        };
        let response = run_forwarded(&mut forward, "get-state", false);
        assert_eq!(response["ok"], Value::Bool(false));
        assert!(response["error"].as_str().unwrap().contains("attach"));
    }

    #[test]
    fn blank_lines_and_comments_are_skipped() {
        assert!(parse("").unwrap().is_none());
        assert!(parse("  # a comment").unwrap().is_none());
        assert!(matches!(parse("help").unwrap(), Some(Action::Help(None))));
    }

    #[test]
    fn unknown_commands_error_with_a_hint() {
        assert!(
            parse("nonsense x=1")
                .unwrap_err()
                .contains("Unknown command")
        );
    }

    #[test]
    fn a_slash_names_a_plugin_command() {
        let Ok(Some(Action::Plugin { command, args })) =
            parse("com.example.health/set_hp actor=a value=3")
        else {
            panic!("not a plugin command");
        };
        assert_eq!(command, "com.example.health/set_hp");
        assert_eq!(args["value"], 3);
        assert_eq!(
            plugin_call_args(command, args)["args"]["actor"],
            Value::String("a".into())
        );
    }

    #[test]
    fn create_project_offers_every_template_in_the_gallery() {
        let create = COMMANDS
            .iter()
            .find(|c| c.name == "create-project")
            .unwrap();
        let sample = create.args.iter().find(|arg| arg.name == "sample").unwrap();
        assert_eq!(
            sample.ty,
            blockloom_core::physics::sample::SAMPLES.join("|")
        );
    }

    #[test]
    fn help_reaches_every_command() {
        for spec in COMMANDS {
            assert!(help_for(spec.name).is_ok(), "no help for {}", spec.name);
            assert!(help_for(spec.cmd).is_ok(), "no help for {}", spec.cmd);
        }
    }

    #[test]
    fn a_block_object_survives_the_wire_fold() {
        use blockloom_core::blocks::{Instruction, InstructionKind};
        use blockloom_core::wire;
        let args = parse_args_ok("instruction={\"id\":\"e1\",\"type\":\"WhenStarted\"}");
        let block: Instruction = wire::from_wire(args["instruction"].clone()).unwrap();
        assert_eq!(block.id, "e1");
        assert_eq!(block.kind, InstructionKind::WhenStarted);
    }
}
