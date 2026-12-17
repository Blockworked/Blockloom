//! Clones, made actors and deletes in the browser player, as desktop Play has
//! them: the VM registers the actor and runs its strands, and the player adds
//! it to the scene or takes it out.
//!
//! The player's physics, joints, controllers and maps know actors by their
//! place in the scene, so a delete leaves an empty slot in place and the next
//! clone takes it. The page never sees an empty slot.

use super::{Effect, Motion, Preview, flipbook::Player};
use blockloom_core::project::Actor;

/// The most actors a Loom game may have at once, clones and empty slots
/// included. Loom's page draws no more than this.
pub(super) const MAX_ACTORS: usize = 128;

impl Preview {
    /// Adds or takes out an actor for a clone, create or delete effect.
    /// False for any other effect.
    pub(super) fn apply_lifetime(&mut self, effect: &Effect) -> bool {
        match effect {
            Effect::CreateClone { actor, clone, of } => {
                let Some(template) = self.project.actor(of) else {
                    return true;
                };
                let mut copy = template.clone();
                copy.id = clone.clone();
                copy.refresh_physics_ids();
                // It hangs where its template hangs, from where it stands now.
                copy.components.set_parent_offset(None);
                let root = self.clone_of.get(of).cloned().unwrap_or_else(|| of.clone());
                if self.place(copy) {
                    self.clone_of.insert(clone.clone(), root);
                    self.last_created.insert(actor.clone(), clone.clone());
                    self.parents.adopt(&mut self.project, clone);
                } else {
                    self.vm.delete_actor(clone, "");
                }
            }
            Effect::CreateActor {
                actor,
                id,
                name,
                position,
            } => {
                let mut made = Actor::blank(name.clone(), self.project.world.mode);
                made.id = id.clone();
                made.components.placement_mut().position = *position;
                if self.place(made) {
                    self.last_created.insert(actor.clone(), id.clone());
                } else {
                    self.vm.delete_actor(id, "");
                }
            }
            Effect::DeleteActor { actor } => self.remove(actor),
            _ => return false,
        }
        true
    }

    /// Puts a new actor in the first empty slot, or at the end. False when
    /// the game already has as many actors as Loom draws.
    fn place(&mut self, actor: Actor) -> bool {
        let id = actor.id.clone();
        let free = self
            .project
            .actors
            .iter()
            .position(|a| self.gone.contains(&a.id));
        let index = match free {
            Some(index) => {
                let old = std::mem::replace(&mut self.project.actors[index], actor);
                self.gone.remove(&old.id);
                self.motion.remove(&old.id);
                index
            }
            None if self.project.actors.len() < MAX_ACTORS => {
                self.project.actors.push(actor);
                self.project.actors.len() - 1
            }
            None => {
                self.hosted.log.push(format!(
                    "Loom games can have up to {MAX_ACTORS} actors at once, so a new one wasn't made."
                ));
                return false;
            }
        };
        let actor = &self.project.actors[index];
        self.motion.insert(
            id.clone(),
            Motion {
                player: Player::boot(actor, &self.rigs),
                start: actor.placement().position,
                ..Default::default()
            },
        );
        self.slot_changed(index, true);
        self.scripts.add(&self.project, &id, &self.files);
        true
    }

    /// Takes an actor out, leaving an empty slot in its place.
    fn remove(&mut self, id: &str) {
        self.sprite_fx.forget(id);
        self.trails.forget(id);
        let Some(index) = self.project.actors.iter().position(|a| a.id == id) else {
            return;
        };
        if self.gone.contains(id) {
            return;
        }
        // A limp actor's ragdoll bodies go with it.
        self.toggle_doll(id, false);
        let mut destroyed = Vec::new();
        self.scripts.remove(&self.vm, id, &mut destroyed);
        for effect in destroyed {
            if let Effect::Say { actor, text } = effect
                && let Some(state) = self.motion.get_mut(&actor)
            {
                state.say = text.chars().take(512).collect();
            }
        }
        self.removed += 1;
        let mut empty = Actor::blank(String::new(), self.project.world.mode);
        empty.id = format!("removed-{}", self.removed);
        empty.components.set_visible(false);
        self.gone.insert(empty.id.clone());
        self.motion.insert(empty.id.clone(), Motion::default());
        self.project.actors[index] = empty;
        self.motion.remove(id);
        self.clone_of.remove(id);
        // Nobody is left pointing at it as the actor they just made.
        self.last_created.retain(|_, made| made != id);
        self.parents.forget(id);
        self.slot_changed(index, false);
    }

    /// Everything that knows actors by their slot starts that slot over.
    fn slot_changed(&mut self, index: usize, alive: bool) {
        let actor = &self.project.actors[index];
        if let Some(physics) = &mut self.physics {
            physics.replace(index, actor);
        }
        if let Some(world) = &mut self.flat {
            world.replace(index, actor);
        }
        self.maps.replace(&self.project.actors, index, alive);
        self.emitters.attach(&self.project);
    }
}
