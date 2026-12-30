//! Only simultaneous edges can describe one contact changing representation.
use super::*;
use crate::contacts::{MappedPairs, Seen, TriggerPairs};
use blockloom_core::physics::ContactPayload;

struct Boundary {
    next: usize,
    pairs: MappedPairs,
    local: MappedPairs,
    triggers: TriggerPairs,
}

#[derive(Default)]
pub(crate) struct Samples(Vec<Boundary>);

impl Doorways3 {
    pub(super) fn accept_contacts(
        &mut self,
        stream: &Messages<rp::CollisionEvent>,
        local: MappedPairs,
    ) {
        for (&(a, b), hit) in &mut self.contacts.current {
            *self.impulses.entry((a.min(b), a.max(b))).or_default() += hit.impulse;
        }
        self.intervals.0.push(Boundary {
            next: stream.oldest_message_count() + stream.len(),
            local,
            pairs: std::mem::take(&mut self.contacts.current),
            triggers: std::mem::take(&mut self.triggers),
        });
    }

    pub(super) fn finish_contacts(
        &mut self,
        previous: MappedPairs,
        previous_triggers: TriggerPairs,
    ) {
        let Some(last) = self.intervals.0.last_mut() else {
            // A denied first trial cannot end existing contacts.
            self.contacts.current = previous;
            self.triggers = previous_triggers;
            self.contacts.previous = self.contacts.current.clone();
            self.previous_triggers = self.triggers.clone();
            return;
        };
        self.contacts.previous = previous;
        self.previous_triggers = previous_triggers;
        self.contacts.current = std::mem::take(&mut last.pairs);
        self.triggers = std::mem::take(&mut last.triggers);
        for (&(a, b), hit) in &mut self.contacts.current {
            hit.impulse = self.impulses[&(a.min(b), a.max(b))];
        }
    }

    // Each Enter owns the witness of its accepted interval and the pair's whole tick impulse.
    pub(crate) fn impact(
        &self,
        interval: Option<usize>,
        a: Entity,
        b: Entity,
        source: impl Fn(Entity) -> Entity,
    ) -> Option<ContactPayload> {
        let Some(last) = self.intervals.0.len().checked_sub(1) else {
            return interval.and_then(|_| self.contacts.get(a, b));
        };
        let n = interval.unwrap_or(last);
        let batch = self.intervals.0.get(n)?;
        let lookup = |map: &MappedPairs| {
            map.get(&(a, b)).cloned().or_else(|| {
                let mut hit = map.get(&(b, a))?.clone();
                hit.reverse();
                Some(hit)
            })
        };
        let mut hit = lookup(&batch.local).or_else(|| {
            interval?;
            if n == last {
                self.contacts.get(a, b)
            } else {
                lookup(&batch.pairs)
            }
        })?;
        let (a, b) = (source(a), source(b));
        hit.impulse = self
            .impulses
            .get(&(a.min(b), a.max(b)))
            .copied()
            .unwrap_or_default();
        Some(hit)
    }
}

impl Samples {
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }
}

fn report(event: &rp::CollisionEvent) -> Seen {
    use bevy_rapier3d::rapier::geometry::CollisionEventFlags as Flags;
    let (a, b, started, flags) = match *event {
        rp::CollisionEvent::Started(a, b, flags) => (a, b, true, flags),
        rp::CollisionEvent::Stopped(a, b, flags) => (a, b, false, flags),
    };
    Seen {
        interval: 0,
        a,
        b,
        started,
        sensor: flags.contains(Flags::SENSOR),
        removed: !started && flags.contains(Flags::REMOVED),
    }
}

pub(crate) fn read(
    doors: Option<&Doorways3>,
    messages: &mut MessageReader<rp::CollisionEvent>,
    source: impl Fn(Entity) -> Entity,
    disabled: impl Fn(Entity) -> bool,
) -> Vec<Seen> {
    let Some(d) = doors else {
        return messages.read().map(report).collect();
    };
    let mut stream = messages.read_with_id().peekable();
    let mut previous = &d.contacts.previous;
    let mut prior_triggers = &d.previous_triggers;
    let mut result = Vec::new();
    let mut batch = Vec::new();
    for (interval, (end, pairs, triggers)) in d
        .intervals
        .0
        .iter()
        .take(d.intervals.0.len().saturating_sub(1))
        .map(|sample| (sample.next, &sample.pairs, &sample.triggers))
        .chain(std::iter::once((
            usize::MAX,
            &d.contacts.current,
            &d.triggers,
        )))
        .enumerate()
    {
        while let Some((event, _)) = stream.next_if(|(_, id)| id.id < end) {
            batch.push(report(event));
        }
        crate::contacts::merge_handovers(
            &mut batch,
            &source,
            Some((pairs, previous)),
            Some((triggers, prior_triggers)),
            &disabled,
        );
        for edge in &mut batch {
            edge.interval = interval;
        }
        if result.is_empty() {
            std::mem::swap(&mut result, &mut batch);
        } else {
            result.append(&mut batch);
        }
        previous = pairs;
        prior_triggers = triggers;
    }
    result
}
// Take points in the poses that produced the solver rows, before a later step
// replaces the manifold. Kinematic targets already know this leg's velocity.
pub(super) fn capture(
    world: &World,
    start: &rp::RapierRigidBodySet,
    end: &rp::RapierRigidBodySet,
    shapes: &rp::RapierContextColliders,
    simulation: &rp::RapierContextSimulation,
    hits: &mut MappedPairs,
) {
    use bevy_rapier3d::rapier::geometry::CollisionEventFlags as Flags;
    let events = world.resource::<Messages<rp::CollisionEvent>>();
    for &event in events.iter_current_update_messages() {
        let rp::CollisionEvent::Started(a, b, flags) = event else {
            continue;
        };
        if flags.contains(Flags::SENSOR) {
            continue;
        }
        let Some(pair) = simulation.contact_pair(shapes, start, a, b) else {
            continue;
        };
        if pair.is_soft() || !pair.raw.soft_contact_impulses().is_empty() {
            continue;
        }
        let Some((a, b)) = pair.collider1().zip(pair.collider2()) else {
            continue;
        };
        let mut hit = ContactPayload::default();
        for manifold in pair.manifolds() {
            for sample in manifold.solver_contacts() {
                let p = sample.point();
                if hit.points.is_empty() {
                    let velocity = |h: Option<bevy_rapier3d::rapier::dynamics::RigidBodyHandle>| {
                        let Some(h) = h else { return Vec3::ZERO };
                        let body = &start.bodies[h];
                        if body.is_kinematic() {
                            end.bodies[h].linvel()
                                + end.bodies[h].angvel().cross(p - body.center_of_mass())
                        } else {
                            body.velocity_at_point(p)
                        }
                    };
                    let row = &manifold.raw.data;
                    hit.relative_velocity =
                        (velocity(row.rigid_body2) - velocity(row.rigid_body1)).to_array();
                    hit.normal = manifold.normal().to_array();
                }
                hit.points.push(blockloom_core::physics::ContactPoint {
                    point: p.to_array(),
                    separation: sample.dist(),
                });
            }
        }
        if hit.points.is_empty() {
            continue;
        }
        let frame = |e| {
            world
                .get::<DoorProxy>(e)
                .map(|p| world.resource::<Doorways3>().source_frame(p))
        };
        if let Some(map) = frame(b) {
            hit.other_frame_3d = Some(Box::new(map));
        } else if let Some(map) = frame(a) {
            hit.reverse();
            hit.other_frame_3d = Some(Box::new(map));
            hit.reverse();
        }
        hits.insert((a, b), hit);
    }
}
