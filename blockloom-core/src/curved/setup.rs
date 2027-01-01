//! Turning an ordinary scene into one whose whole space curves, and putting
//! rooms, halls and travellers in it.

use super::free::{MoverSpec, Moves, PropSpec};
use super::kernel::volume::{Pose, Volume};
use super::rooms::{Piece, Room};
use super::space::{place_for, placed};
use super::{Fills, Geometry};
use crate::components::ActorComponent;
use crate::material::SurfaceMaterial;
use crate::physics::spec::BodyType;
use crate::physics::{ColliderSpec, MaterialLibrary};
use crate::project::{Actor, Project, Scene};
use crate::scene::{Placement, Visual};

/// What moved on flat ground, and what a SpaceMover does instead of it.
const WALKS: [&str; 4] = [
    "CharacterMotor",
    "CharacterController",
    "PlayerCamera",
    "Camera",
];

/// How a room's walls look.
#[derive(Debug, Clone, Default)]
pub struct Finish {
    pub color: String,
    pub material: Option<SurfaceMaterial>,
}

/// Who somebody is who can look around in a new space.
pub fn traveller(name: &str, spec: MoverSpec, at: &Pose, space: &Volume) -> Actor {
    let mut actor = Actor::new(
        name,
        Visual::Capsule {
            color: "#7FB2FF".into(),
            radius: spec.radius,
            height: (spec.height - 2.0 * spec.radius).max(0.01),
        },
    );
    actor.components.remove("Body");
    let like = actor.placement();
    *actor.components.placement_mut() = place_for(space, at, &like);
    actor
        .components
        .insert(ActorComponent::SpaceMover { mover: spec });
    actor
}

impl Scene {
    /// Puts a traveller where there is none yet. Returns its id.
    pub fn add_traveller(&mut self, name: &str, spec: MoverSpec, at: &Pose) -> String {
        let space = self.world.geometry.volume();
        self.add_actor(traveller(name, spec, at, &space))
    }

    /// The walls of a room or a hall, as boxes that are solid. Returns their
    /// ids, or why it can't be built here and nothing else.
    pub fn add_room(
        &mut self,
        name: &str,
        room: &Room,
        finish: &Finish,
        library: &MaterialLibrary,
    ) -> Result<Vec<String>, String> {
        let space = self.world.geometry.volume();
        let edge = f64::from(self.world.geometry.edge);
        let pieces = room.pieces(&space)?;
        if let Some(out) = (pieces.iter())
            .map(|p| space.log(p.pose.at()).distance)
            .find(|far| *far > edge)
        {
            return Err(format!(
                "A wall of {name} would be {out:.1} m from the middle, past the edge at {edge} m: move the room in or widen the scene's edge"
            ));
        }
        (pieces.iter())
            .map(|piece| self.add_piece(name, piece, finish, library))
            .collect()
    }

    fn add_piece(
        &mut self,
        name: &str,
        piece: &Piece,
        finish: &Finish,
        library: &MaterialLibrary,
    ) -> Result<String, String> {
        let space = self.world.geometry.volume();
        let color = if finish.color.is_empty() {
            "#9AA7B2".to_string()
        } else {
            finish.color.clone()
        };
        let mut actor = Actor::new(
            format!("{name} {}", piece.name),
            Visual::Cuboid {
                color,
                size: piece.size.map(|v| v as f32),
            },
        );
        actor.components.remove("Body");
        *actor.components.placement_mut() = place_for(&space, &piece.pose, &Placement::default());
        if let Some(material) = &finish.material {
            actor.components.insert(ActorComponent::Material {
                material: material.clone(),
                source: None,
            });
        }
        let id = self.add_actor(actor);
        self.add_collider(&id, ColliderSpec::from_look(), library)?;
        Ok(id)
    }
}

impl Project {
    /// Makes one scene fill curved space: its settings, its player, and what
    /// falls in it. What has no counterpart stays, for Problems to name.
    /// Returns what it changed, in words.
    pub fn open_space(
        &mut self,
        scene: &str,
        geometry: Geometry,
        moves: Moves,
    ) -> Result<Vec<String>, String> {
        let mut said = Vec::new();
        let mut library = self.physics.materials.clone();
        let at = (self.scenes.iter_mut())
            .find(|s| s.id == scene)
            .ok_or("There is no such scene")?;
        if !at.world.mode.is_3d() {
            return Err("Curved space needs a 3D scene: make one, then choose its space".into());
        }
        let mut geometry = geometry;
        geometry.fills = Fills::Space;
        geometry.normalize();
        at.world.geometry = geometry;
        at.migrate_physics(&mut library);
        let space = geometry.volume();
        let has = |a: &Actor, part: &str| a.components.contains(part);
        let there = at
            .actors
            .iter()
            .any(|a| a.components.space_mover().is_some());
        let who = (WALKS.iter())
            .find_map(|part| at.actors.iter().position(|a| has(a, part)))
            .or_else(|| at.actors.iter().position(|a| a.name == "Player"))
            .filter(|_| !there);
        let spec = match moves {
            Moves::Fly => MoverSpec::default(),
            Moves::Walk => MoverSpec::walker(),
        };
        for (i, actor) in at.actors.iter_mut().enumerate() {
            for part in WALKS {
                if actor.components.remove(part) {
                    said.push(format!("{}: took off its {part}", actor.name));
                }
            }
            if Some(i) == who {
                actor.components.remove("Rigidbody");
                let all: Vec<_> = (actor.components.iter())
                    .filter_map(|c| c.collider_id().cloned())
                    .collect();
                for id in all {
                    actor.components.remove_collider(&id);
                }
                actor
                    .components
                    .insert(ActorComponent::SpaceMover { mover: spec });
                said.push(format!("{}: goes as a SpaceMover", actor.name));
            } else if (actor.components.rigidbody())
                .is_some_and(|b| b.body_type == BodyType::Dynamic)
            {
                actor.components.remove("Rigidbody");
                actor.components.insert(ActorComponent::SpaceProp {
                    prop: PropSpec {
                        falls: true,
                        drag: 0.05,
                        ..PropSpec::default()
                    },
                });
                said.push(format!("{}: falls as a SpaceProp", actor.name));
            }
        }
        if who.is_none() && !there {
            at.actors.push(traveller(
                "Traveller",
                spec,
                &space.go([0.0, 1.0, 4.0]),
                &space,
            ));
            said.push("Traveller: added, to look around with".into());
        }
        self.physics.materials = library;
        self.physics.stamp();
        let mut added = self.settings.input.add_player_actions();
        added.extend(self.settings.input.add_roll_action());
        if !added.is_empty() {
            said.push(format!("Input: added {}", added.join(", ")));
        }
        Ok(said)
    }
}

/// Where an actor of the scene is in its space.
pub fn stands(scene: &Scene, actor: &Actor) -> Pose {
    placed(&scene.world.geometry.volume(), &actor.placement())
}
