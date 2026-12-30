//! What a creator puts on actors for routes over real ground: who walks them
//! ([`PathfinderSpec`]), the ways across that aren't walked
//! ([`CrossingSpec`]) and moving floors with their stops
//! ([`MovingDeckSpec`], [`DeckStopSpec`]).

use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};

fn sane(value: f32, usual: f32, most: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, most)
    } else {
        usual
    }
}

/// Walks routes that its own body fits, over the floors that are really
/// there. Without one an actor walks the scene's flat map, as ever.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct PathfinderSpec {
    /// How far down it steps off a ledge. It can't always get back up.
    #[schema(label = "Drops down", min = 0)]
    pub drop: f32,
    /// Room it keeps from walls besides its own width.
    #[schema(label = "Extra room", min = 0)]
    pub room: f32,
    /// What it can do, with commas between, such as `climb, swim`. A
    /// Crossing that needs something else is not for it.
    #[schema(label = "Can do")]
    pub abilities: String,
    /// Seconds it waits for a deck or a crossing before it looks for another
    /// way. With no other way it goes on waiting.
    #[schema(unit = "s", min = 0)]
    pub patience: f32,
}

impl Default for PathfinderSpec {
    fn default() -> Self {
        Self {
            drop: 1.0,
            room: 0.0,
            abilities: String::new(),
            patience: 20.0,
        }
    }
}

impl PathfinderSpec {
    pub fn normalize(&mut self) {
        let usual = Self::default();
        self.drop = sane(self.drop, usual.drop, 1e5);
        self.room = sane(self.room, usual.room, 1e4);
        self.patience = sane(self.patience, usual.patience, 1e6);
        self.abilities = list(&self.abilities).collect::<Vec<_>>().join(", ");
    }

    /// Whether it has what a crossing `needs`: every ability named there.
    pub fn can(&self, needs: &str) -> bool {
        list(needs).all(|need| list(&self.abilities).any(|has| has.eq_ignore_ascii_case(need)))
    }
}

fn list(names: &str) -> impl Iterator<Item = &str> {
    names
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

/// How a [`CrossingSpec`] is got across.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Schema)]
pub enum CrossingKind {
    /// Walks straight at the far end, off whatever ledge is between.
    #[default]
    Drop,
    /// Jumps at the far end.
    Jump,
    /// Is there at once.
    Teleport,
    /// The game takes it across: the crossing hears its message, moves the
    /// walker its own way, and says `finish my crossing`.
    Action,
}

/// A way from this actor to another that isn't walked: a jump, a ladder, a
/// drop too far to take unasked. It goes one way unless told otherwise.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct CrossingSpec {
    /// The actor at the far end, by name.
    pub to: String,
    #[schema(label = "Crossed by")]
    pub kind: CrossingKind,
    pub both_ways: bool,
    /// What a Pathfinder must be able to do, with commas between. Empty lets
    /// everyone across.
    pub needs: String,
    /// How long it takes, for weighing it against walking round.
    #[schema(unit = "s", min = 0)]
    pub seconds: f32,
    /// Sent to this actor each time someone sets out across.
    #[schema(show_if = "kind = Action")]
    pub message: String,
    /// How many may be on it at once. 0 is any number.
    #[schema(min = 0, max = 64)]
    pub at_once: u32,
    /// Nobody new sets out while on.
    pub closed: bool,
}

impl Default for CrossingSpec {
    fn default() -> Self {
        Self {
            to: String::new(),
            kind: CrossingKind::Drop,
            both_ways: false,
            needs: String::new(),
            seconds: 1.0,
            message: String::new(),
            at_once: 1,
            closed: false,
        }
    }
}

impl CrossingSpec {
    pub fn normalize(&mut self) {
        self.to = self.to.trim().to_owned();
        self.message = self.message.trim().to_owned();
        self.needs = list(&self.needs).collect::<Vec<_>>().join(", ");
        self.seconds = sane(self.seconds, 1.0, 1e5);
        self.at_once = self.at_once.min(64);
    }
}

/// A floor that moves and carries characters between its stops: a lift, a
/// ferry, a cart. The game moves it; characters wait, get on and get off.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct MovingDeckSpec {
    /// How many ride at once. Fewer get on when no more fit.
    #[schema(min = 1, max = 64)]
    pub riders: u32,
    /// How long a ride takes with the wait for it, for weighing it against
    /// walking round.
    #[schema(unit = "s", min = 0)]
    pub seconds: f32,
}

impl Default for MovingDeckSpec {
    fn default() -> Self {
        Self {
            riders: 2,
            seconds: 10.0,
        }
    }
}

impl MovingDeckSpec {
    pub fn normalize(&mut self) {
        self.riders = self.riders.clamp(1, 64);
        self.seconds = sane(self.seconds, 10.0, 1e5);
    }
}

/// Where characters get on and off a moving deck. The actor stands on the
/// still floor beside where the deck comes to rest.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct DeckStopSpec {
    /// The moving deck, by name. A plugin's moving body goes by its full
    /// name, `plugin:com.blockworked.voxel/assembly/1`.
    pub deck: String,
    /// Nobody gets on or off here while on.
    pub closed: bool,
}

impl DeckStopSpec {
    pub fn normalize(&mut self) {
        self.deck = self.deck.trim().to_owned();
    }
}

/// How a Pathfinder's way there stands, as the last physics step left it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Progress {
    /// It has nowhere to go.
    #[default]
    Resting,
    /// Still looking for a way.
    Planning,
    Walking,
    /// For a deck to come, its turn to get on, or something to stop moving.
    Waiting,
    Boarding,
    Riding,
    Leaving,
    Crossing,
    Arrived,
    /// Every way out was seen and none leads there. Only this says there is
    /// none.
    NoWay,
    /// Ground that isn't loaded, or is moving now, may hold a way.
    Unknown,
    /// It gave up looking.
    TooFar,
    /// It stands on nothing it knows: falling, or thrown off its feet.
    OffGround,
    /// It has no CharacterController standing upright to walk with.
    NoBody,
}

impl Progress {
    /// The word blocks and scripts read.
    pub fn name(self) -> &'static str {
        match self {
            Progress::Resting => "resting",
            Progress::Planning => "planning",
            Progress::Walking => "walking",
            Progress::Waiting => "waiting",
            Progress::Boarding => "boarding",
            Progress::Riding => "riding",
            Progress::Leaving => "leaving",
            Progress::Crossing => "crossing",
            Progress::Arrived => "arrived",
            Progress::NoWay => "no way",
            Progress::Unknown => "unknown",
            Progress::TooFar => "too far",
            Progress::OffGround => "off the ground",
            Progress::NoBody => "no body",
        }
    }
}

/// A Pathfinder's way as blocks read it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RouteSense {
    pub state: Progress,
    /// The number of its latest arrival, which no other arrival has. 0 before
    /// its first.
    pub arrival: u64,
    /// The deck or crossing it is at, by id; empty for none.
    pub at: String,
}

/// A moving deck as blocks read it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeckSense {
    /// Someone is getting on or off.
    pub busy: bool,
    /// Everyone on it or let on, by id.
    pub riders: Vec<String>,
    /// Every stop it has, by id.
    pub stops: Vec<String>,
    /// The stops where someone waits, or that someone aboard wants.
    pub wanted: Vec<String>,
}

/// What keeps the ways of one scene from working, in words for whoever is
/// building it.
pub fn problems(actors: &[crate::project::Actor]) -> Vec<String> {
    use crate::components::ActorComponent as C;
    let find = |name: &str| actors.iter().find(|a| a.name == name || a.id == name);
    let decks = actors.iter().any(|a| a.components.contains("MovingDeck"));
    let mut out = Vec::new();
    for actor in actors {
        let name = &actor.name;
        for component in actor.components.iter() {
            let wrong = match component {
                C::Pathfinder { .. } if !actor.components.contains("CharacterController") => {
                    "has a Pathfinder but no body to walk with: add a Character controller"
                }
                C::Pathfinder { .. } if decks && !actor.components.contains("CharacterMotor") => {
                    "can't ride the moving decks here: add a Character motor"
                }
                C::Crossing { crossing } if find(&crossing.to).is_none() => {
                    "has a Crossing that leads nowhere: name the actor at its far end"
                }
                C::DeckStop { deck_stop }
                    if !deck_stop.deck.starts_with("plugin:")
                        && find(&deck_stop.deck)
                            .is_none_or(|a| !a.components.contains("MovingDeck")) =>
                {
                    "is a Deck stop of no deck: name an actor with a Moving deck"
                }
                C::MovingDeck { .. } => {
                    let stops = actors.iter().filter_map(|a| a.components.deck_stop());
                    let mine = |deck: &str| deck == *name || deck == actor.id;
                    if stops.filter(|stop| mine(&stop.deck)).count() > 1 {
                        continue;
                    }
                    "is a Moving deck that nobody can use: give it two Deck stops or more"
                }
                _ => continue,
            };
            out.push(format!("{name} {wrong}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::ActorComponent;
    use crate::project::Actor;
    use crate::scene::Mode;

    #[test]
    fn a_crossing_asks_for_every_ability_it_names() {
        let mut goat = PathfinderSpec {
            abilities: " climb ,, Swim".to_string(),
            ..Default::default()
        };
        goat.normalize();
        assert_eq!(goat.abilities, "climb, Swim");
        assert!(goat.can(""));
        assert!(goat.can("swim"));
        assert!(goat.can("swim, climb"));
        assert!(!goat.can("swim, fly"));
        assert!(!PathfinderSpec::default().can("climb"));
    }

    #[test]
    fn numbers_out_of_range_are_brought_back() {
        let mut spec = PathfinderSpec {
            drop: f32::NAN,
            room: -3.0,
            patience: f32::INFINITY,
            ..Default::default()
        };
        spec.normalize();
        assert_eq!((spec.drop, spec.room, spec.patience), (1.0, 0.0, 20.0));
        let mut deck = MovingDeckSpec {
            riders: 0,
            seconds: -1.0,
        };
        deck.normalize();
        assert_eq!((deck.riders, deck.seconds), (1, 0.0));
    }

    #[test]
    fn what_is_missing_is_named_with_its_fix() {
        let actor = |name: &str, component| {
            let mut actor = Actor::blank(name, Mode::ThreeD);
            actor.name = name.into();
            actor.components.insert(component);
            actor
        };
        let stop = |name: &str, deck: &str| {
            let deck_stop = DeckStopSpec {
                deck: deck.into(),
                closed: false,
            };
            actor(name, ActorComponent::DeckStop { deck_stop })
        };
        let deck = actor(
            "Lift",
            ActorComponent::MovingDeck {
                moving_deck: MovingDeckSpec::default(),
            },
        );
        let whole = [deck.clone(), stop("Up", "Lift"), stop("Down", "Lift")];
        assert_eq!(problems(&whole), Vec::<String>::new());
        let broken = [
            deck,
            stop("Up", "Lift"),
            stop("Quay", "Ferry"),
            actor(
                "Ledge",
                ActorComponent::Crossing {
                    crossing: CrossingSpec::default(),
                },
            ),
            actor(
                "Ana",
                ActorComponent::Pathfinder {
                    pathfinder: PathfinderSpec::default(),
                },
            ),
        ];
        let said = problems(&broken);
        for (line, (who, fix)) in said.iter().zip([
            ("Lift", "two Deck stops"),
            ("Quay", "Moving deck"),
            ("Ledge", "far end"),
            ("Ana", "Character controller"),
        ]) {
            assert!(line.starts_with(who) && line.contains(fix), "{line}");
        }
        assert_eq!(said.len(), 4, "{said:?}");
    }
}
