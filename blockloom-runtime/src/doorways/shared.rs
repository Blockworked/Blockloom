//! Both Rapier dimensions keep the same per-manifold joint and shape cache.
//! The backend types differ between crates, including the manifold and joint handles.

macro_rules! mapped_contacts {
    () => {
        type Pair = (Entity, Entity);

        #[derive(Default)]
        pub struct Contacts {
            pub current: crate::contacts::MappedPairs,
            pub previous: crate::contacts::MappedPairs,
            slots: HashMap<(Pair, usize), Slot>,
            points: Vec<Vec<ContactPoint>>,
        }

        impl Contacts {
            fn advance(&mut self) {
                std::mem::swap(&mut self.current, &mut self.previous);
                self.points.truncate(self.previous.len());
                for (_, mut old) in self.current.drain() {
                    old.points.clear();
                    self.points.push(old.points);
                }
                for slot in self.slots.values_mut() {
                    slot.used = false;
                }
            }

            pub fn get(&self, a: Entity, b: Entity) -> Option<ContactPayload> {
                self.current.get(&(a, b)).cloned().or_else(|| {
                    let mut hit = self.current.get(&(b, a))?.clone();
                    hit.reverse();
                    Some(hit)
                })
            }
        }

        struct Slot {
            handle: ImpulseJointHandle,
            used: bool,
        }

        impl Contacts {
            // Keep the island edge alive while the same two shapes touch.
            fn attach(
                &mut self,
                joints: &mut ImpulseJointSet,
                key: (Pair, usize),
                [a, b]: [RigidBodyHandle; 2],
                data: GenericJoint,
            ) {
                if let Some(slot) = self.slots.get_mut(&key)
                    && let Some(old) = joints.get(slot.handle)
                    && old.data.mapped_contact.is_some()
                {
                    if old.body1() == a && old.body2() == b {
                        if old.data != data {
                            joints.get_mut(slot.handle, false).unwrap().data = data;
                        }
                        slot.used = true;
                        return;
                    }
                    joints.remove(slot.handle, false);
                }
                self.slots.insert(
                    key,
                    Slot {
                        handle: joints.insert(a, b, data, true),
                        used: true,
                    },
                );
            }

            fn retire(&mut self, joints: &mut ImpulseJointSet) {
                self.slots.retain(|_, slot| {
                    if !slot.used
                        && joints
                            .get(slot.handle)
                            .is_some_and(|j| j.data.mapped_contact.is_some())
                    {
                        joints.remove(slot.handle, true);
                    }
                    slot.used
                });
            }

            pub(super) fn readback(&mut self, joints: &ImpulseJointSet, bodies: &RigidBodySet) {
                for (&(pair, _), slot) in &self.slots {
                    if let Some(joint) = joints.get(slot.handle)
                        && !(bodies[joint.body1()].is_sleeping()
                            && bodies[joint.body2()].is_sleeping())
                        && let Some(hit) = self.current.get_mut(&pair)
                    {
                        if let Some(contact) = &joint.data.mapped_contact {
                            for i in 0..normal_count(contact) {
                                hit.impulse -= joint.impulses[i];
                            }
                        }
                    }
                }
            }
        }

        // Reuse Parry geometry only. Live filters, materials, velocities and jambs still apply.
        struct Geometry {
            shapes: [SharedShape; 2],
            relative: Pose,
            prediction: f32,
            manifolds: Vec<ContactManifold<(), ()>>,
        }

        #[derive(Default)]
        pub struct Scratch {
            geometry: Vec<Geometry>,
        }

        impl Scratch {
            fn manifold(
                &mut self,
                index: usize,
                a: &SharedShape,
                b: &SharedShape,
                relative: Pose,
                prediction: f32,
            ) -> &[ContactManifold<(), ()>] {
                if index == self.geometry.len() {
                    self.geometry.push(Geometry {
                        shapes: [a.clone(), b.clone()],
                        relative,
                        prediction: -1.,
                        manifolds: Vec::new(),
                    });
                }
                let slot = &mut self.geometry[index];
                let same =
                    Arc::ptr_eq(&slot.shapes[0].0, &a.0) && Arc::ptr_eq(&slot.shapes[1].0, &b.0);
                if !same || slot.prediction != prediction || slot.relative != relative {
                    if !same {
                        slot.shapes = [a.clone(), b.clone()];
                    }
                    slot.relative = relative;
                    slot.prediction = prediction;
                    slot.manifolds.clear();
                    if DefaultQueryDispatcher
                        .contact_manifolds(
                            &relative,
                            a.as_ref(),
                            b.as_ref(),
                            prediction,
                            &mut slot.manifolds,
                            &mut None,
                        )
                        .is_err()
                    {
                        slot.manifolds.clear();
                    }
                }
                &slot.manifolds
            }
        }
    };
}
pub(crate) use mapped_contacts;
