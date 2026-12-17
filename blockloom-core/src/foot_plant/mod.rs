//! Foot contact for 3D models, host-independent: when each foot may plant,
//! where it stays, and when it lets go. Advanced once per simulation tick
//! from the animated pose and ground hits; the host's IK bends the legs to
//! the targets. Gameplay never reads these.

mod trace;

use blockloom_schema_derive::Schema;
/// The math types positions travel in, for hosts on another glam.
pub use glam::{Affine3A, Vec3};
use serde::{Deserialize, Serialize};

pub use trace::{ClipTrace, StanceBand, find_stance, stance_direction, stance_speed, trace_bone};

/// What a foot follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Schema)]
pub enum PlantMode {
    /// The ground under the animated foot, every tick (today's foot IK).
    #[default]
    Follow,
    /// The ground under the animated foot, only while the clip has it down.
    PhaseGated,
    /// The spot it touched down on, held in its support's frame until it lifts.
    Locked,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlantSettings {
    pub mode: PlantMode,
    /// The ankle's height above the sole, in metres.
    pub foot_height: f32,
    /// How far from the animated foot a plant may start, in metres.
    pub enter_reach: f32,
    /// How far the animated foot may stray from a held plant before it lets go.
    pub max_slip: f32,
    /// A body jump bigger than this in one tick is a teleport.
    pub teleport: f32,
    /// Seconds for a target to ease fully in or out.
    pub ease: f32,
}

impl Default for PlantSettings {
    fn default() -> Self {
        PlantSettings {
            mode: PlantMode::Locked,
            foot_height: 0.05,
            enter_reach: 0.1,
            max_slip: 0.12,
            teleport: 1.0,
            ease: 0.15,
        }
    }
}

/// What a foot stands on. `id` 0 is the static world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Support {
    pub id: u64,
    pub transform: Affine3A,
}

impl Support {
    pub const WORLD: Support = Support {
        id: 0,
        transform: Affine3A::IDENTITY,
    };
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroundHit {
    pub point: Vec3,
    pub normal: Vec3,
    pub support: Support,
}

/// One foot this tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FootInput {
    /// The animated ankle, in world space.
    pub animated: Vec3,
    /// Whether the clip has this foot down at its current phase.
    pub in_stance: bool,
    /// The ground found under the animated ankle.
    pub ground: Option<GroundHit>,
}

/// Where the host's IK should put a foot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FootOutput {
    pub target: Vec3,
    pub weight: f32,
    pub planted: bool,
}

/// Why a held plant let go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Release {
    Lifted,
    Airborne,
    LostSupport,
    Reach,
    Teleport,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Plant {
    support: u64,
    /// The ankle target in the support's frame.
    local: Vec3,
}

#[derive(Debug, Clone, Default)]
struct Foot {
    plant: Option<Plant>,
    weight: f32,
    goal: Option<Vec3>,
}

/// Per-actor contact state. Holds nothing a render frame changes.
#[derive(Debug, Clone, Default)]
pub struct FootPlanter {
    feet: Vec<Foot>,
    body: Option<Vec3>,
    releases: Vec<(usize, Release)>,
}

impl FootPlanter {
    pub fn new(feet: usize) -> Self {
        FootPlanter {
            feet: vec![Foot::default(); feet],
            ..Default::default()
        }
    }

    /// Lets every foot go, as after a ragdoll, a teleport or a new rig.
    pub fn reset(&mut self) {
        for foot in &mut self.feet {
            *foot = Foot::default();
        }
        self.body = None;
    }

    /// The support and local point a foot is held at.
    pub fn plant(&self, foot: usize) -> Option<(u64, Vec3)> {
        self.feet
            .get(foot)?
            .plant
            .map(|plant| (plant.support, plant.local))
    }

    /// Releases since the last call, by foot.
    pub fn take_releases(&mut self) -> Vec<(usize, Release)> {
        std::mem::take(&mut self.releases)
    }

    /// Advances one simulation tick. `supports` gives a support's transform
    /// now, so a held foot rides a moving one.
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        settings: &PlantSettings,
        dt: f32,
        body: Vec3,
        up: Vec3,
        grounded: bool,
        inputs: &[FootInput],
        supports: &dyn Fn(u64) -> Option<Affine3A>,
    ) -> Vec<FootOutput> {
        if self.feet.len() != inputs.len() {
            self.feet = vec![Foot::default(); inputs.len()];
        }
        let teleported = self
            .body
            .is_some_and(|last| last.distance(body) > settings.teleport);
        self.body = Some(body);
        let step = if settings.ease > 0.0 {
            dt / settings.ease
        } else {
            1.0
        };
        let mut out = Vec::with_capacity(inputs.len());
        for (i, (foot, input)) in self.feet.iter_mut().zip(inputs).enumerate() {
            let on_ground = |hit: &GroundHit| hit.point + up * settings.foot_height;
            let goal = match settings.mode {
                PlantMode::Follow => input.ground.as_ref().map(on_ground),
                PlantMode::PhaseGated => input
                    .ground
                    .as_ref()
                    .filter(|_| input.in_stance && grounded)
                    .map(on_ground),
                PlantMode::Locked => {
                    let release = if teleported {
                        Some(Release::Teleport)
                    } else if !grounded {
                        Some(Release::Airborne)
                    } else if !input.in_stance {
                        Some(Release::Lifted)
                    } else {
                        None
                    };
                    if let Some(plant) = foot.plant {
                        let held = supports(plant.support).map(|t| t.transform_point3(plant.local));
                        let why = release.or(match held {
                            None => Some(Release::LostSupport),
                            Some(at) if at.distance(input.animated) > settings.max_slip => {
                                Some(Release::Reach)
                            }
                            _ => None,
                        });
                        if let Some(why) = why {
                            foot.plant = None;
                            self.releases.push((i, why));
                        }
                    }
                    if foot.plant.is_none()
                        && release.is_none()
                        && let Some(hit) = input.ground.as_ref()
                        && on_ground(hit).distance(input.animated) <= settings.enter_reach
                    {
                        foot.plant = Some(Plant {
                            support: hit.support.id,
                            local: hit
                                .support
                                .transform
                                .inverse()
                                .transform_point3(on_ground(hit)),
                        });
                    }
                    foot.plant.and_then(|plant| {
                        supports(plant.support).map(|t| t.transform_point3(plant.local))
                    })
                }
            };
            foot.weight = (foot.weight + if goal.is_some() { step } else { -step }).clamp(0.0, 1.0);
            // A plant starts under the animated foot, so it takes hold at once.
            if foot.plant.is_some() {
                foot.weight = 1.0;
            }
            if goal.is_some() {
                foot.goal = goal;
            }
            // Easing out keeps heading for where it was, not the animated foot.
            let toward = goal.or(foot.goal.filter(|_| foot.weight > 0.0));
            if foot.weight <= 0.0 {
                foot.goal = None;
            }
            out.push(FootOutput {
                target: toward.map_or(input.animated, |g| input.animated.lerp(g, foot.weight)),
                weight: foot.weight,
                planted: foot.plant.is_some(),
            });
        }
        out
    }
}

impl FootPlanter {
    /// Where each foot goes between ticks, advancing nothing: a held foot
    /// follows its support as it is now, and the rest keep the weight and
    /// goal the last tick left them. Drawing the same tick twice leaves the
    /// next tick unchanged.
    pub fn pose(
        &self,
        inputs: &[FootInput],
        supports: &dyn Fn(u64) -> Option<Affine3A>,
    ) -> Vec<FootOutput> {
        inputs
            .iter()
            .enumerate()
            .map(|(i, input)| {
                let Some(foot) = self.feet.get(i) else {
                    return FootOutput {
                        target: input.animated,
                        weight: 0.0,
                        planted: false,
                    };
                };
                let held = foot.plant.and_then(|plant| {
                    supports(plant.support).map(|t| t.transform_point3(plant.local))
                });
                let goal = held.or(foot.goal);
                FootOutput {
                    target: goal.map_or(input.animated, |g| input.animated.lerp(g, foot.weight)),
                    weight: if goal.is_some() { foot.weight } else { 0.0 },
                    planted: held.is_some(),
                }
            })
            .collect()
    }
}

/// The share of blended clips that have a foot down, given each clip's
/// weight and stance band at the shared phase.
pub fn stance_vote(phase: f32, clips: &[(f32, StanceBand)]) -> f32 {
    clips
        .iter()
        .filter(|(_, band)| band.contains(phase))
        .map(|(w, _)| w)
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(y: f32) -> Option<GroundHit> {
        Some(GroundHit {
            point: Vec3::new(0.0, y, 0.0),
            normal: Vec3::Y,
            support: Support::WORLD,
        })
    }

    fn world(_: u64) -> Option<Affine3A> {
        Some(Affine3A::IDENTITY)
    }

    #[test]
    fn a_band_wraps_around_the_loop() {
        let band = StanceBand {
            start: 0.8,
            end: 0.2,
        };
        assert!(band.contains(0.9) && band.contains(0.1) && band.contains(1.05));
        assert!(!band.contains(0.5));
        assert!((band.length() - 0.4).abs() < 1e-6);
        assert!(StanceBand::ALWAYS.contains(0.37));
    }

    #[test]
    fn a_locked_foot_holds_its_spot_then_lets_go_when_it_lifts() {
        let settings = PlantSettings::default();
        let mut planter = FootPlanter::new(1);
        let dt = 1.0 / 60.0;
        let mut at = Vec3::new(0.0, 0.05, 0.0);
        let mut held = None;
        for tick in 0..30 {
            // The animated foot drifts half a centimetre a tick under a
            // planted foot, inside the slip it allows.
            at.z += 0.005;
            let input = FootInput {
                animated: at,
                in_stance: tick < 20,
                ground: Some(GroundHit {
                    point: Vec3::new(0.0, 0.0, at.z),
                    normal: Vec3::Y,
                    support: Support::WORLD,
                }),
            };
            let out = planter.tick(&settings, dt, Vec3::ZERO, Vec3::Y, true, &[input], &world);
            if tick < 20 {
                assert!(out[0].planted);
                let spot = planter.plant(0).unwrap().1;
                assert!(held.is_none_or(|h: Vec3| h == spot), "the spot moved");
                held = Some(spot);
            } else {
                assert!(!out[0].planted);
            }
        }
        assert_eq!(planter.take_releases(), vec![(0, Release::Lifted)]);
    }

    #[test]
    fn drawing_between_ticks_follows_the_support_and_changes_nothing() {
        let settings = PlantSettings::default();
        let mut planter = FootPlanter::new(1);
        let lift = std::cell::Cell::new(0.0f32);
        let supports =
            |id: u64| (id == 7).then(|| Affine3A::from_translation(Vec3::X * lift.get()));
        let input = FootInput {
            animated: Vec3::new(0.0, 0.05, 0.0),
            in_stance: true,
            ground: Some(GroundHit {
                point: Vec3::ZERO,
                normal: Vec3::Y,
                support: Support {
                    id: 7,
                    transform: Affine3A::IDENTITY,
                },
            }),
        };
        let mut twin = planter.clone();
        let first = planter.tick(
            &settings,
            0.016,
            Vec3::ZERO,
            Vec3::Y,
            true,
            &[input],
            &supports,
        );
        twin.tick(
            &settings,
            0.016,
            Vec3::ZERO,
            Vec3::Y,
            true,
            &[input],
            &supports,
        );
        // The support moves between ticks; drawn frames see it at once.
        lift.set(0.03);
        for _ in 0..3 {
            let drawn = planter.pose(&[input], &supports);
            assert!(drawn[0].planted);
            assert!((drawn[0].target - (first[0].target + Vec3::X * 0.03)).length() < 1e-6);
        }
        // However many frames were drawn, the next tick matches a planter
        // that drew none.
        let next = planter.tick(
            &settings,
            0.016,
            Vec3::ZERO,
            Vec3::Y,
            true,
            &[input],
            &supports,
        );
        let other = twin.tick(
            &settings,
            0.016,
            Vec3::ZERO,
            Vec3::Y,
            true,
            &[input],
            &supports,
        );
        assert_eq!(next, other);
        // A planter with no feet yet draws the animation.
        let fresh = FootPlanter::default().pose(&[input], &supports);
        assert_eq!(fresh[0].target, input.animated);
        assert_eq!(fresh[0].weight, 0.0);
    }

    #[test]
    fn a_held_foot_rides_its_support_and_lets_go_in_the_air() {
        let settings = PlantSettings::default();
        let mut planter = FootPlanter::new(1);
        let lift = std::cell::Cell::new(0.0f32);
        let supports =
            |id: u64| (id == 7).then(|| Affine3A::from_translation(Vec3::Y * lift.get()));
        let input = |y: f32| FootInput {
            animated: Vec3::new(0.0, y + 0.05, 0.0),
            in_stance: true,
            ground: Some(GroundHit {
                point: Vec3::new(0.0, y, 0.0),
                normal: Vec3::Y,
                support: Support {
                    id: 7,
                    transform: Affine3A::from_translation(Vec3::Y * y),
                },
            }),
        };
        for _ in 0..10 {
            lift.set(lift.get() + 0.02);
            let out = planter.tick(
                &settings,
                0.016,
                Vec3::Y * lift.get(),
                Vec3::Y,
                true,
                &[input(lift.get())],
                &supports,
            );
            assert!(out[0].planted);
            assert!(
                (planter.plant(0).unwrap().1.y - 0.05).abs() < 1e-5,
                "held in lift space"
            );
        }
        let out = planter.tick(
            &settings,
            0.016,
            Vec3::Y * lift.get(),
            Vec3::Y,
            false,
            &[input(lift.get())],
            &supports,
        );
        assert!(!out[0].planted);
        assert_eq!(planter.take_releases(), vec![(0, Release::Airborne)]);
    }

    #[test]
    fn a_teleport_or_a_long_slip_releases() {
        let settings = PlantSettings::default();
        let mut planter = FootPlanter::new(1);
        let foot = |z: f32| FootInput {
            animated: Vec3::new(0.0, 0.05, z),
            in_stance: true,
            ground: flat(0.0),
        };
        planter.tick(
            &settings,
            0.016,
            Vec3::ZERO,
            Vec3::Y,
            true,
            &[foot(0.0)],
            &world,
        );
        planter.tick(
            &settings,
            0.016,
            Vec3::ZERO,
            Vec3::Y,
            true,
            &[foot(0.3)],
            &world,
        );
        assert_eq!(planter.take_releases(), vec![(0, Release::Reach)]);
        planter.tick(
            &settings,
            0.016,
            Vec3::ZERO,
            Vec3::Y,
            true,
            &[foot(0.0)],
            &world,
        );
        planter.tick(
            &settings,
            0.016,
            Vec3::Z * 5.0,
            Vec3::Y,
            true,
            &[foot(0.0)],
            &world,
        );
        assert_eq!(planter.take_releases(), vec![(0, Release::Teleport)]);
    }

    #[test]
    fn phase_gating_leaves_a_swinging_foot_alone() {
        let settings = PlantSettings {
            mode: PlantMode::PhaseGated,
            ease: 0.0,
            ..Default::default()
        };
        let mut planter = FootPlanter::new(1);
        let swing = FootInput {
            animated: Vec3::new(0.0, 0.12, 0.0),
            in_stance: false,
            ground: flat(0.0),
        };
        let out = planter.tick(
            &settings,
            0.016,
            Vec3::ZERO,
            Vec3::Y,
            true,
            &[swing],
            &world,
        );
        assert_eq!(
            out[0].target, swing.animated,
            "no pull to the ground in swing"
        );
        let follow = PlantSettings {
            mode: PlantMode::Follow,
            ..settings
        };
        let out =
            FootPlanter::new(1).tick(&follow, 0.016, Vec3::ZERO, Vec3::Y, true, &[swing], &world);
        assert!(
            (out[0].target.y - 0.05).abs() < 1e-6,
            "today's IK pulls it down"
        );
    }
}
