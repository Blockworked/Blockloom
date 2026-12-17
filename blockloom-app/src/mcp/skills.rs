//! Built-in guidance skills, loaded by the `get_skill` tool.

pub struct Skill {
    pub name: &'static str,
    pub description: &'static str,
    pub body: &'static str,
}

pub const SKILLS: &[Skill] = &[
    Skill {
        name: "blockloom-basics",
        description: "Project model, safe MCP workflow, editing tools and permissions.",
        body: include_str!("skills/basics.md"),
    },
    Skill {
        name: "blocks-and-scripts",
        description: "How blocks, actors, components and Rust scripts fit together and how to edit them.",
        body: include_str!("skills/blocks-and-scripts.md"),
    },
    Skill {
        name: "playtesting-and-debugging",
        description: "Run tests, start and drive Play, read the console and fix problems.",
        body: include_str!("skills/playtesting-and-debugging.md"),
    },
];

pub fn list() -> serde_json::Value {
    serde_json::Value::Array(
        SKILLS
            .iter()
            .map(|skill| {
                serde_json::json!({
                    "name": skill.name,
                    "description": skill.description,
                })
            })
            .collect(),
    )
}

pub fn get(name: &str) -> Result<&'static str, String> {
    SKILLS
        .iter()
        .find(|skill| skill.name == name)
        .map(|skill| skill.body)
        .ok_or_else(|| {
            let names = SKILLS
                .iter()
                .map(|skill| skill.name)
                .collect::<Vec<_>>()
                .join(", ");
            format!("Unknown skill \"{name}\": choose one of {names}.")
        })
}
