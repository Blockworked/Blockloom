//! Preview uses the shared hearing rules after gameplay has used its queries.

use blockloom_core::{
    hearing::{CaptionBoard, Ear, HearingFrame, HearingPlan},
    project::Project,
    sense,
    vm::{Effect, Vm},
};
use rapier3d::glamx::{EulerRot, Quat, Vec3};
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Hearing {
    plan: HearingPlan,
    frame: HearingFrame,
    board: CaptionBoard,
}

impl Hearing {
    pub fn new(project: &Project) -> Self {
        let mut hearing = Self::default();
        hearing.enter(project);
        hearing
    }

    pub fn enter(&mut self, project: &Project) {
        let world = &project.world;
        self.plan = HearingPlan::new(&world.soundscape, world.mode.is_3d());
        self.board.clear();
    }

    pub fn listen(&mut self, effects: &[Effect], vm: &mut Vm, dt: f32) {
        let mut active = !vm.is_paused();
        let mut deleted = HashSet::new();
        if !self.plan.is_empty() {
            for effect in effects {
                match effect {
                    Effect::DeleteActor { actor } => {
                        deleted.insert(actor.as_str());
                    }
                    Effect::SetPaused { paused } => active = !paused,
                    Effect::Stopped => {
                        self.board.clear();
                        active = false;
                        break;
                    }
                    _ => {}
                }
            }
        }
        if active {
            self.board.advance(dt);
        }
        self.frame.listen(
            &self.plan,
            effects,
            active,
            |name| {
                sense::read(|s| {
                    let id = s.find_id(name)?;
                    if deleted.contains(id) {
                        return None;
                    }
                    let actor = s.actors.get(id)?;
                    let [x, y, z] = actor.rotation.map(f32::to_radians);
                    let turn = Quat::from_euler(EulerRot::XYZ, x, y, z);
                    Some(Ear {
                        actor: id.to_owned(),
                        position: actor.position,
                        right: (turn * Vec3::X).to_array(),
                    })
                })
            },
            // Loom exports literal strings only.
            str::to_owned,
            |_, _, _, _| {},
        );
        let room = 128usize.saturating_sub(vm.pending_events().len());
        for event in self.frame.messages.drain(..).take(room) {
            vm.fire(event);
        }
        for caption in self.frame.captions.drain(..) {
            self.board.push(caption);
        }
    }

    pub fn rejected(&self, index: usize) -> bool {
        self.frame.rejected(index)
    }

    pub fn snapshot(&mut self) -> Option<String> {
        serde_json::to_string(&self.board.take_update()?).ok()
    }
}
