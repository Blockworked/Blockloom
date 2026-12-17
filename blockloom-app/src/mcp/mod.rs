//! Built-in Model Context Protocol server for the desktop editor.
//!
//! The editor is the authority: an opt-in host exposes one curated tool set
//! for creators, tracks connected clients and enforces an access level. AI
//! clients launch the small `blockloom-mcp` stdio bridge, which discovers
//! running editors over local sockets (a token-guarded loopback port on
//! Windows) and routes every call by `studio_id`.
//! Tools are explicit and local. Publishing, account changes, builds, plugin
//! installs and destructive project commands are not on the surface.

pub mod bridge;
mod host;
mod quick;
mod skills;
mod tools;
pub mod transport;

pub use host::Host;
pub use quick::{
    CLIENTS as QUICK_CLIENTS, QuickClient, bridge_path, config_snippet, quick_apply, quick_status,
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::path::PathBuf;

/// Where editors publish their endpoints: sockets or `.port` files.
pub fn socket_dir() -> PathBuf {
    blockloom_core::project::data_dir().join("mcp")
}

/// Where the editor stores its MCP settings.
pub fn settings_path() -> PathBuf {
    blockloom_core::project::data_dir().join("mcp-server.json")
}

/// How much an MCP client may do in the editor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    /// Read and inspect only.
    Read,
    /// Read, edit, playtest and save the open project.
    #[default]
    Edit,
    /// Also open or create other projects.
    Full,
}

impl Access {
    pub fn label(self) -> &'static str {
        match self {
            Self::Read => "Read-only",
            Self::Edit => "Edit & playtest",
            Self::Full => "Full local access",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Edit => "edit",
            Self::Full => "full",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "read" | "read-only" => Some(Self::Read),
            "edit" | "playtest" => Some(Self::Edit),
            "full" => Some(Self::Full),
            _ => None,
        }
    }

    pub fn allows(self, needed: Self) -> bool {
        self >= needed
    }
}

/// The editor's persisted MCP server choice.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub schema: u32,
    pub enabled: bool,
    pub access: Access,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema: 1,
            enabled: false,
            access: Access::Edit,
        }
    }
}

impl Settings {
    /// Reads the settings file. A missing or malformed file fails closed.
    pub fn load() -> Self {
        let text = std::fs::read_to_string(settings_path()).unwrap_or_default();
        match serde_json::from_str::<Settings>(&text) {
            Ok(settings) if settings.schema == 1 => settings,
            _ => Self::default(),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())? + "\n";
        blockloom_core::hub::write_file_atomic(&settings_path(), &text).map_err(|e| {
            format!(
                "Couldn't save the MCP settings to {}: check folder permissions. {e}",
                settings_path().display()
            )
        })
    }
}

/// Stable id for one running editor process.
pub(crate) fn studio_id_for(state: &crate::state::AppState) -> String {
    let short: String = state.session_id.chars().take(8).collect();
    format!("bloom-{short}")
}

/// One creator-facing tool. `studio_id` is part of every schema except
/// `list_studios`, which the bridge answers itself.
#[derive(Clone, Debug)]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub access: Access,
    pub schema: Value,
}

fn with_studio(properties: Map<String, Value>, required: &[&str]) -> Value {
    let mut fields = Map::new();
    fields.insert(
        "studio_id".into(),
        json!({
            "type": "string",
            "description": "Target Blockloom editor from list_studios."
        }),
    );
    fields.extend(properties);
    let mut needed = vec![json!("studio_id")];
    needed.extend(required.iter().map(|name| json!(name)));
    json!({
        "type": "object",
        "properties": fields,
        "required": needed,
        "additionalProperties": false
    })
}

fn props(pairs: Vec<(&str, Value)>) -> Map<String, Value> {
    pairs
        .into_iter()
        .map(|(name, schema)| (name.to_string(), schema))
        .collect()
}

fn text(description: &str) -> Value {
    json!({"type": "string", "description": description})
}

pub fn tools() -> Vec<ToolSpec> {
    let mut list = vec![
        ToolSpec {
            name: "list_studios",
            description: "List running Blockloom editors with the MCP server turned on. Call this first, then pass the studio_id you want to every other tool.",
            access: Access::Read,
            schema: json!({
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }),
        },
        ToolSpec {
            name: "get_studio_state",
            description: "Get the open project, revision, scenes, selected actor and play state for a Blockloom editor. Call this before editing.",
            access: Access::Read,
            schema: with_studio(Map::new(), &[]),
        },
        ToolSpec {
            name: "list_skills",
            description: "List Blockloom's built-in guidance skills you can load with get_skill before building or debugging.",
            access: Access::Read,
            schema: with_studio(Map::new(), &[]),
        },
        ToolSpec {
            name: "get_skill",
            description: "Load a built-in Blockloom guidance skill by name. Read blockloom-basics before your first edit.",
            access: Access::Read,
            schema: with_studio(
                props(vec![("name", text("Skill name from list_skills."))]),
                &["name"],
            ),
        },
        ToolSpec {
            name: "list_projects",
            description: "List projects remembered by the Blockloom Dashboard with their folders, dimensions and availability.",
            access: Access::Read,
            schema: with_studio(Map::new(), &[]),
        },
        ToolSpec {
            name: "open_project",
            description: "Open an existing project folder in the Blockloom editor, replacing the project currently open. Requires Full local access.",
            access: Access::Full,
            schema: with_studio(
                props(vec![(
                    "path",
                    text("Absolute folder path of the Blockloom project to open."),
                )]),
                &["path"],
            ),
        },
        ToolSpec {
            name: "create_project",
            description: "Create a new project under the default projects folder and open it. Requires Full local access.",
            access: Access::Full,
            schema: with_studio(
                props(vec![
                    ("name", text("Project name and folder name.")),
                    (
                        "mode",
                        json!({"type": "string", "enum": ["TwoD", "ThreeD"], "description": "Project dimension; TwoD by default."}),
                    ),
                    (
                        "sample",
                        text(
                            "Optional starter template, for example platformer or physics-playground.",
                        ),
                    ),
                ]),
                &["name"],
            ),
        },
        ToolSpec {
            name: "save_project",
            description: "Save the open project to its folder now. Never publishes or shares the project.",
            access: Access::Edit,
            schema: with_studio(Map::new(), &[]),
        },
        ToolSpec {
            name: "search_game_tree",
            description: "List actors across scenes with ids, positions, component names, scripts and block counts. Filter by query text and/or scene_id.",
            access: Access::Read,
            schema: with_studio(
                props(vec![
                    (
                        "query",
                        text(
                            "Case-insensitive text to match against actor names, ids, components or scripts.",
                        ),
                    ),
                    ("scene_id", text("Only search this scene id.")),
                ]),
                &[],
            ),
        },
        ToolSpec {
            name: "inspect_actor",
            description: "Return an actor's placement, components, variables, comments and block graph summary.",
            access: Access::Read,
            schema: with_studio(
                props(vec![
                    ("actor_id", text("Actor id from search_game_tree.")),
                    ("scene_id", text("Optional scene id when actor ids repeat.")),
                ]),
                &["actor_id"],
            ),
        },
        ToolSpec {
            name: "read_blocks",
            description: "Return an actor's complete block graph (strands, instructions, variables, comments) in the editor's flat wire JSON shape.",
            access: Access::Read,
            schema: with_studio(
                props(vec![
                    ("actor_id", text("Actor id from search_game_tree.")),
                    ("scene_id", text("Optional scene id when actor ids repeat.")),
                ]),
                &["actor_id"],
            ),
        },
        ToolSpec {
            name: "get_block_vocabulary",
            description: "Return every block type with its slots, dropdowns, bodies and value types. Use it when writing block-editing commands.",
            access: Access::Read,
            schema: with_studio(Map::new(), &[]),
        },
        ToolSpec {
            name: "get_problems",
            description: "List errors and warnings that stop or complicate Play and Build (plugins, scripts, imports, assets, screens).",
            access: Access::Read,
            schema: with_studio(Map::new(), &[]),
        },
        ToolSpec {
            name: "get_console_output",
            description: "Return recent lines from the open project's run log.",
            access: Access::Read,
            schema: with_studio(
                props(vec![(
                    "limit",
                    json!({"type": "integer", "minimum": 1, "maximum": 200, "description": "How many of the newest lines to return; 50 by default."}),
                )]),
                &[],
            ),
        },
        ToolSpec {
            name: "script_read",
            description: "Read a text file under the project's assets/ folder, such as a script at assets/scripts/player.rs. Optional 1-based line range.",
            access: Access::Read,
            schema: with_studio(
                props(vec![
                    (
                        "path",
                        text(
                            "Project-relative path under assets/, for example assets/scripts/player.rs.",
                        ),
                    ),
                    (
                        "start_line",
                        json!({"type": "integer", "minimum": 1, "description": "First line to return, 1-based."}),
                    ),
                    (
                        "end_line",
                        json!({"type": "integer", "minimum": 1, "description": "Last line to return, inclusive."}),
                    ),
                ]),
                &["path"],
            ),
        },
        ToolSpec {
            name: "script_search",
            description: "Find scripts under assets/scripts by fuzzy path and name match. Returns up to 10 paths and the actors that use them.",
            access: Access::Read,
            schema: with_studio(
                props(vec![("query", text("Text to match against script paths."))]),
                &["query"],
            ),
        },
        ToolSpec {
            name: "script_grep",
            description: "Search for an exact string across scripts under assets/scripts. Returns up to 50 matches with path, line and text.",
            access: Access::Read,
            schema: with_studio(
                props(vec![
                    ("pattern", text("Exact text to find.")),
                    (
                        "max_results",
                        json!({"type": "integer", "minimum": 1, "maximum": 200, "description": "Match cap; 50 by default."}),
                    ),
                ]),
                &["pattern"],
            ),
        },
        ToolSpec {
            name: "multi_edit",
            description: "Apply exact string replacements to one script or text asset atomically. Read the file first; if any edit does not match, nothing is written. Set create=true to create a missing file with an edit from an empty old_string. Optional expected_revision refuses stale edits.",
            access: Access::Edit,
            schema: with_studio(
                props(vec![
                    (
                        "path",
                        text(
                            "Project-relative path under assets/, for example assets/scripts/player.rs.",
                        ),
                    ),
                    (
                        "edits",
                        json!({
                            "type": "array",
                            "minItems": 1,
                            "items": {
                                "type": "object",
                                "properties": {
                                    "old_string": {"type": "string", "description": "Exact text currently in the file; empty only for a new empty file."},
                                    "new_string": {"type": "string", "description": "Replacement text; must differ from old_string."},
                                    "replace_all": {"type": "boolean", "description": "Replace every occurrence instead of requiring one."}
                                },
                                "required": ["old_string", "new_string"],
                                "additionalProperties": false
                            }
                        }),
                    ),
                    (
                        "create",
                        json!({"type": "boolean", "description": "Create the file when it does not exist."}),
                    ),
                    (
                        "expected_revision",
                        json!({"type": "integer", "minimum": 0, "description": "Refuse the edit when the project is at another revision."}),
                    ),
                ]),
                &["path", "edits"],
            ),
        },
        ToolSpec {
            name: "run_commands",
            description: "Run one or more Blockloom authoring commands, using blockloom-shell line syntax (for example: add-actor shape=Circle name=Coin). Only project authoring commands are allowed; destructive, project-management, build, plugin and account commands are refused. Commands run in order and the whole batch is one undo step. By default it is atomic: if any command fails, every earlier one is rolled back. Optional expected_revision refuses stale edits.",
            access: Access::Edit,
            schema: with_studio(
                props(vec![
                    (
                        "commands",
                        json!({
                            "type": "array",
                            "minItems": 1,
                            "maxItems": 50,
                            "items": {"type": "string", "description": "One blockloom-shell command line."}
                        }),
                    ),
                    (
                        "expected_revision",
                        json!({"type": "integer", "minimum": 0, "description": "Refuse the batch when the project is at another revision."}),
                    ),
                    (
                        "atomic",
                        json!({"type": "boolean", "description": "Roll back the whole batch when a command fails (default true). False keeps the commands that ran, still as one undo step."}),
                    ),
                ]),
                &["commands"],
            ),
        },
        ToolSpec {
            name: "undo",
            description: "Undo the last document edit in the open project.",
            access: Access::Edit,
            schema: with_studio(Map::new(), &[]),
        },
        ToolSpec {
            name: "redo",
            description: "Redo the last undone document edit in the open project.",
            access: Access::Edit,
            schema: with_studio(Map::new(), &[]),
        },
        ToolSpec {
            name: "start_stop_play",
            description: "Start, stop, pause or resume Play for the open project. action is start, stop, pause or resume.",
            access: Access::Edit,
            schema: with_studio(
                props(vec![(
                    "action",
                    json!({"type": "string", "enum": ["start", "stop", "pause", "resume"], "description": "Play action to take."}),
                )]),
                &["action"],
            ),
        },
        ToolSpec {
            name: "step_play",
            description: "Advance the paused game by one fixed tick.",
            access: Access::Edit,
            schema: with_studio(Map::new(), &[]),
        },
        ToolSpec {
            name: "run_tests",
            description: "Run the project's playmode tests (when test runs strands) headless, optionally filtered by name and with a tick limit.",
            access: Access::Edit,
            schema: with_studio(
                props(vec![
                    ("name", text("Only run the test with this name.")),
                    (
                        "ticks",
                        json!({"type": "integer", "minimum": 1, "maximum": 100000, "description": "Default tick limit."}),
                    ),
                ]),
                &[],
            ),
        },
        ToolSpec {
            name: "preview_input",
            description: "Send one viewport input event to the running game preview, such as a key down or up. Input uses PreviewInput shape: {\"kind\":\"key\",\"code\":\"Space\",\"down\":true}.",
            access: Access::Edit,
            schema: with_studio(
                props(vec![(
                    "input",
                    json!({
                        "type": "object",
                        "description": "PreviewInput event, tagged by kind: key, text, mouse_move, mouse_button, scroll, touch, mouse_delta or focus.",
                        "additionalProperties": true
                    }),
                )]),
                &["input"],
            ),
        },
        ToolSpec {
            name: "capture_screenshot",
            description: "Capture the running game's view as a JPEG image, scaled to at most max_width pixels across (1024 by default). Needs Play running and the Game view showing in Blockloom. Use it to check what a playtest looks like after start_stop_play or preview_input.",
            access: Access::Read,
            schema: with_studio(
                props(vec![(
                    "max_width",
                    json!({"type": "integer", "minimum": 64, "maximum": 2048, "description": "Widest the image may be, in pixels; 1024 by default."}),
                )]),
                &[],
            ),
        },
        ToolSpec {
            name: "get_play_state",
            description: "Return the latest live state of the running game: time, fps, each actor's position, rotation and visibility, global variable values and the environment volumes at the camera. Optional actor_ids narrows the actors.",
            access: Access::Read,
            schema: with_studio(
                props(vec![
                    (
                        "actor_ids",
                        json!({"type": "array", "items": {"type": "string"}, "description": "Only return these actors."}),
                    ),
                    (
                        "limit",
                        json!({"type": "integer", "minimum": 1, "maximum": 2000, "description": "Most actors to return; 200 by default."}),
                    ),
                ]),
                &[],
            ),
        },
    ];
    list.sort_by_key(|tool| tool.name);
    list
}

/// The tools as MCP `tools/list` entries.
pub fn tools_json() -> Vec<Value> {
    tools()
        .into_iter()
        .map(|tool| {
            json!({
                "name": tool.name,
                "description": tool.description,
                "inputSchema": tool.schema,
            })
        })
        .collect()
}

/// Checks the access level and runs one tool against the editor's backend.
pub fn call_tool(
    backend: &crate::Backend,
    settings: &Settings,
    tool: &str,
    args: &Value,
) -> Result<Value, String> {
    let spec = tools()
        .into_iter()
        .find(|spec| spec.name == tool)
        .ok_or_else(|| {
            format!("Unknown tool \"{tool}\": call tools/list for the available tools.")
        })?;
    if tool == "list_studios" {
        return Err("list_studios is answered by blockloom-mcp. Restart your MCP client.".into());
    }
    if !settings.access.allows(spec.access) {
        return Err(match spec.access {
            Access::Read => format!(
                "MCP access is {} but {tool} needs read access.",
                settings.access.label()
            ),
            Access::Edit => format!(
                "MCP access is {}: enable Edit & playtest in Blockloom's AI dialog before using {tool}.",
                settings.access.label()
            ),
            Access::Full => format!(
                "MCP access is {}: enable Full local access in Blockloom's AI dialog before using {tool}.",
                settings.access.label()
            ),
        });
    }
    tools::call(backend, settings, tool, args)
}
