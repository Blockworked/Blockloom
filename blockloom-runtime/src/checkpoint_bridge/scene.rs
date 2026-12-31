//! One stopped batch per key. No scripts, collision bodies or audio enter the projection.

mod projection;
#[cfg(test)]
mod tests;
use super::*;
use blockloom_core::{
    checkpoint_room::scene::{Edit, Input, color},
    project::Project,
    scene::Visual,
};
use std::collections::BTreeMap;

pub(super) use projection::{Layer, hud, install, turn};

const INVALID: &str = "Incomplete scene state: reopen the matching scene and save";
const LOCKED: &str = "Choice unavailable: import a matching authorized recording";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Look {
    visible: bool,
    color: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct State {
    version: String,
    looks: BTreeMap<String, Look>,
    // The saved key is never sufficient authority to display a reply.
    line: Option<String>,
}

#[derive(Serialize)]
pub(super) enum Action {
    Paint(Vec<Edit>),
    Speak(String),
    Refuse,
}

impl State {
    pub(super) fn start(project: &Project, version: &str) -> Result<Self, String> {
        if project.actors.is_empty() {
            return Err("Empty scene: add a square or ball before playing".into());
        }
        let mut looks = BTreeMap::new();
        for actor in &project.actors {
            let Some(Visual::Rect { color, .. } | Visual::Circle { color, .. }) = actor.visual()
            else {
                return Err(INVALID.into());
            };
            looks.insert(
                actor.id.clone(),
                Look {
                    color: color.clone(),
                    visible: actor.visible(),
                },
            );
        }
        Ok(Self {
            version: version.into(),
            looks,
            line: None,
        })
    }

    pub(super) fn matches(&self, start: &Self, inputs: &BTreeMap<String, Binding>) -> bool {
        if self.version != start.version || !self.looks.keys().eq(start.looks.keys()) {
            return false;
        }
        if let Some(key) = &self.line
            && !matches!(
                inputs.get(key),
                Some(Binding::Scene(
                    Input::Reply { .. } | Input::Locked | Input::Say(_)
                ))
            )
        {
            return false;
        }
        self.looks.iter().all(|(id, look)| {
            let initial = &start.looks[id];
            let includes = |edit: Edit| {
                inputs.values().any(|input| {
                matches!(input, Binding::Scene(Input::Paint(edits)) if edits.contains(&edit))
            })
            };
            (look.visible == initial.visible
                || includes(Edit::Visible {
                    id: id.clone(),
                    visible: look.visible,
                }))
                && (look.color == initial.color
                    || includes(Edit::Color {
                        id: id.clone(),
                        color: look.color.clone(),
                    }))
        })
    }

    fn dialogue<'a>(&self, game: &'a Game<Self>) -> Option<&'a str> {
        if game.revoked || game.archive.is_some() {
            return None;
        }
        match game.bindings.get(self.line.as_ref()?)? {
            Binding::Scene(Input::Say(text)) => Some(text),
            Binding::Scene(Input::Reply {
                actor,
                visible,
                answer,
                ..
            }) if offered(game, actor, *visible) => Some(answer),
            _ => None,
        }
    }
}

impl Snapshot for State {
    const PROFILE: &'static str = "blockloom/authored/1";
    type Action = super::Action;

    fn validate(&self, _: Point, inherited: Option<&Self>) -> Result<(), String> {
        if self.version.len() != 64
            || !self.version.bytes().all(|b| b.is_ascii_hexdigit())
            || !(1..=64).contains(&self.looks.len())
            || self
                .looks
                .iter()
                .any(|(id, look)| id.is_empty() || !color(&look.color))
            || self
                .line
                .as_ref()
                .is_some_and(|key| key.len() != 1 || !key.as_bytes()[0].is_ascii_lowercase())
            || inherited.is_some_and(|parent| {
                self.version != parent.version || !self.looks.keys().eq(parent.looks.keys())
            })
        {
            return Err(INVALID.into());
        }
        Ok(())
    }

    fn follows(
        &self,
        prior: Option<&Self>,
        from: u64,
        to: u64,
        import: Option<u64>,
    ) -> Result<(), String> {
        if let Some(before) = prior
            && (before.version != self.version
                || !before.looks.keys().eq(self.looks.keys())
                || (to - from == u64::from(import.is_some()) && self != before))
        {
            return Err(INVALID.into());
        }
        Ok(())
    }

    fn observed(&self, id: &str) -> Result<bool, String> {
        self.looks
            .get(id)
            .map(|look| look.visible)
            .ok_or_else(|| INVALID.into())
    }

    fn advance(&mut self, input: super::Action, _: Accepted) -> Result<(), String> {
        match input {
            super::Action::Scene(Action::Speak(key)) => self.line = Some(key),
            super::Action::Scene(Action::Paint(edits)) => {
                for edit in edits {
                    match edit {
                        Edit::Color { id, color } => {
                            self.looks.get_mut(&id).ok_or(INVALID)?.color = color
                        }
                        Edit::Visible { id, visible } => {
                            self.looks.get_mut(&id).ok_or(INVALID)?.visible = visible
                        }
                    }
                }
                self.line = None;
            }
            super::Action::Scene(Action::Refuse) => return Err(LOCKED.into()),
            _ => return Err(INVALID.into()),
        }
        Ok(())
    }
}

fn offered<S: Stage>(game: &Game<S>, actor: &str, visible: bool) -> bool {
    !game.revoked
        && game.archive.is_none()
        && game
            .session
            .observation()
            .and_then(|note| game.session.inspect(note.source).ok())
            .and_then(|past| past.observed(actor).ok())
            == Some(visible)
}

fn choices(game: &Game<State>) -> BTreeMap<&str, &str> {
    game.bindings
        .iter()
        .filter_map(|(key, input)| match input {
            Binding::Scene(Input::Reply {
                actor,
                visible,
                choice,
                ..
            }) if offered(game, actor, *visible) => Some((key.as_str(), choice.as_str())),
            _ => None,
        })
        .collect()
}

impl Stage for State {
    const SCENE: bool = true;

    fn report(&self, game: &Game<Self>) -> serde_json::Value {
        serde_json::json!({
            "looks": self.looks, "dialogue": self.dialogue(game), "choices": choices(game)
        })
    }
}

pub(super) fn choose<S: Stage>(
    game: &Game<S>,
    key: &str,
    input: Input,
) -> Result<Change<super::Action>, String> {
    use super::Action::Scene;
    let speak = Scene(Action::Speak(key.into()));
    match input {
        Input::Paint(edits) => Ok(Change::Play(Scene(Action::Paint(edits)))),
        Input::Say(_) => Ok(Change::Play(speak)),
        Input::Reply { actor, visible, .. } if offered(game, &actor, visible) => {
            let refuse = Scene(Action::Refuse);
            let (yes, no) = if visible {
                (speak, refuse)
            } else {
                (refuse, speak)
            };
            Ok(Change::Decide {
                fact: actor,
                note: game.session.observation().ok_or(LOCKED)?,
                yes,
                no,
            })
        }
        _ => Err(LOCKED.into()),
    }
}
