//! What the picked thing's fields read and write.
use super::model::{Pick, retime};
use blockloom_core::cinematic::{Cutscene, PathKey};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Slot {
    /// A cutscene's name.
    Name,
    Length,
    At,
    Signal,
    Scale,
    Weight,
    Fov,
    Roll,
    /// Where the camera stands and the point it faces, by axis.
    Stand(usize),
    Look(usize),
}

impl Slot {
    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Cutscene name",
            Self::Length => "Length",
            Self::At => "Time",
            Self::Signal => "Signal name",
            Self::Scale => "Speed",
            Self::Weight => "Weight",
            Self::Fov => "Angle of view",
            Self::Roll => "Roll",
            Self::Stand(axis) => ["Position X", "Position Y", "Position Z"][axis],
            Self::Look(axis) => ["Looks at X", "Looks at Y", "Looks at Z"][axis],
        }
    }

    /// What an empty field stands for.
    pub fn placeholder(self) -> &'static str {
        if self == Self::Fov { "Unchanged" } else { "" }
    }
}

fn key(reel: &Cutscene, pick: Option<Pick>) -> Option<&PathKey> {
    let Some(Pick::Key { shot, key }) = pick else {
        return None;
    };
    reel.shots.get(shot)?.path.get(key)
}

/// A field's text for what is picked; None when it has no such field.
pub(super) fn text(reel: &Cutscene, pick: Option<Pick>, slot: Slot) -> Option<String> {
    let number = |n: f32| n.to_string();
    let optional = |n: Option<f32>| n.map(number).unwrap_or_default();
    Some(match (slot, pick) {
        (Slot::Name, None) => reel.name.clone(),
        (Slot::Length, None) => number(reel.length()),
        (Slot::Length, Some(Pick::Shot(i))) => number(reel.shots.get(i)?.dur),
        (Slot::Fov, Some(Pick::Shot(i))) => optional(reel.shots.get(i)?.fov),
        (Slot::At, Some(Pick::Key { .. })) => number(key(reel, pick)?.at),
        (Slot::At, Some(mark)) => number(mark.time(reel)?),
        (Slot::Signal, Some(Pick::Signal(i))) => reel.signals.get(i)?.name.clone(),
        (Slot::Scale, Some(Pick::Slow(i))) => number(reel.slowmo.get(i)?.scale),
        (Slot::Weight, Some(Pick::Volume(i))) => number(reel.volumes.get(i)?.weight),
        (Slot::Fov, _) => optional(key(reel, pick)?.fov),
        (Slot::Roll, _) => number(key(reel, pick)?.roll),
        (Slot::Stand(axis), _) => number(key(reel, pick)?.pos[axis]),
        (Slot::Look(axis), _) => number(key(reel, pick)?.look[axis]),
        _ => return None,
    })
}

/// Writes a field. Answers what is picked after it, which a new time can move.
pub(super) fn write(
    reel: &mut Cutscene,
    pick: Option<Pick>,
    slot: Slot,
    raw: &str,
) -> Result<Option<Pick>, String> {
    let raw = raw.trim();
    let number = || {
        raw.parse::<f32>()
            .ok()
            .filter(|n| n.is_finite())
            .ok_or_else(|| format!("{} takes a number", slot.label()))
    };
    let within = |low: f32, high: f32| {
        let n = number()?;
        if (low..=high).contains(&n) {
            Ok(n)
        } else {
            Err(format!(
                "{} runs from {low} to {high}: enter a number in between",
                slot.label()
            ))
        }
    };
    let angle = || match raw {
        "" => Ok(None),
        _ => within(30., 110.).map(Some),
    };
    let gone = || "That isn't on the timeline any more: pick it again".to_string();
    if text(reel, pick, slot).is_none() {
        return Err(gone());
    }
    match (slot, pick) {
        (Slot::Name, _) => {
            if raw.is_empty() {
                return Err("A cutscene needs a name: blocks play it by it".into());
            }
            reel.name = raw.into();
        }
        (Slot::Length, None) => {
            if !reel.shots.is_empty() {
                return Err("The shots set the length: trim one instead".into());
            }
            reel.duration = within(0.1, 3600.)?;
        }
        (Slot::Length, Some(Pick::Shot(i))) => reel.trim_end(i, within(0.1, 3600.)?)?,
        (Slot::Fov, Some(Pick::Shot(i))) => reel.shots[i].fov = angle()?,
        (Slot::At, Some(mark)) => {
            let at = within(-3600., 3600.)?;
            let start = match mark {
                Pick::Key { shot, .. } => reel.start_of(shot),
                _ => 0.,
            };
            return retime(reel, mark, start + at).map(Some);
        }
        (Slot::Signal, Some(Pick::Signal(i))) => reel.signals[i].name = raw.into(),
        (Slot::Scale, Some(Pick::Slow(i))) => reel.slowmo[i].scale = within(0., 2.)?,
        (Slot::Weight, Some(Pick::Volume(i))) => reel.volumes[i].weight = within(0., 1.)?,
        (_, Some(Pick::Key { shot, key })) => {
            let key = &mut reel.shots[shot].path[key];
            match slot {
                Slot::Fov => key.fov = angle()?,
                Slot::Roll => key.roll = within(-180., 180.)?,
                Slot::Stand(axis) => key.pos[axis] = number()?,
                Slot::Look(axis) => key.look[axis] = number()?,
                _ => return Err(gone()),
            }
        }
        _ => return Err(gone()),
    }
    Ok(pick)
}

/// The fields of what is picked, in order. A flat scene's camera only moves
/// across it.
pub(super) fn slots(reel: &Cutscene, pick: Option<Pick>, flat: bool) -> Vec<Slot> {
    match pick {
        None if reel.shots.is_empty() => vec![Slot::Name, Slot::Length],
        None => vec![Slot::Name],
        Some(Pick::Shot(_)) if flat => vec![Slot::Length],
        Some(Pick::Shot(_)) => vec![Slot::Length, Slot::Fov],
        Some(Pick::Signal(_)) => vec![Slot::At, Slot::Signal],
        Some(Pick::Slow(_)) => vec![Slot::At, Slot::Scale],
        Some(Pick::Volume(_)) => vec![Slot::At, Slot::Weight],
        Some(Pick::Key { .. }) if flat => vec![Slot::At, Slot::Stand(0), Slot::Stand(1)],
        Some(Pick::Key { .. }) => vec![
            Slot::At,
            Slot::Stand(0),
            Slot::Stand(1),
            Slot::Stand(2),
            Slot::Look(0),
            Slot::Look(1),
            Slot::Look(2),
            Slot::Roll,
            Slot::Fov,
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::cinematic::{Shot, SignalKey, SlowKey, VolumeKey};

    fn reel() -> Cutscene {
        Cutscene {
            shots: vec![
                Shot {
                    dur: 2.,
                    ..Shot::default()
                },
                Shot {
                    path: vec![
                        PathKey::default(),
                        PathKey {
                            at: 2.,
                            ..PathKey::default()
                        },
                    ],
                    ..Shot::default()
                },
            ],
            signals: vec![SignalKey {
                at: 1.,
                name: "beat".into(),
            }],
            slowmo: vec![SlowKey { at: 1., scale: 0.5 }],
            volumes: vec![VolumeKey {
                at: 1.,
                volume: "Cave".into(),
                weight: 1.,
            }],
            ..Cutscene::default()
        }
    }

    #[test]
    fn every_offered_field_reads_and_writes_back_the_same() {
        let picks = [
            None,
            Some(Pick::Shot(0)),
            Some(Pick::Key { shot: 1, key: 1 }),
            Some(Pick::Signal(0)),
            Some(Pick::Slow(0)),
            Some(Pick::Volume(0)),
        ];
        for (pick, flat) in picks.into_iter().flat_map(|p| [(p, false), (p, true)]) {
            for slot in slots(&reel(), pick, flat) {
                let mut same = reel();
                let value = text(&same, pick, slot).unwrap();
                assert_eq!(write(&mut same, pick, slot, &value), Ok(pick), "{slot:?}");
                assert_eq!(same, reel(), "{slot:?}");
            }
        }
    }

    #[test]
    fn fields_refuse_what_the_reel_would_change() {
        let mut reel = reel();
        let key = Some(Pick::Key { shot: 1, key: 0 });
        assert!(write(&mut reel, None, Slot::Name, "  ").is_err());
        assert!(write(&mut reel, None, Slot::Length, "4").is_err());
        assert!(write(&mut reel, key, Slot::Fov, "200").is_err());
        assert!(write(&mut reel, key, Slot::Look(1), "NaN").is_err());
        assert!(write(&mut reel, Some(Pick::Slow(0)), Slot::Scale, "3").is_err());
        assert!(write(&mut reel, Some(Pick::Slow(9)), Slot::Scale, "1").is_err());
        write(&mut reel, key, Slot::Fov, "40").unwrap();
        write(&mut reel, key, Slot::Fov, "").unwrap();
        assert_eq!(reel.shots[1].path[0].fov, None);
    }

    #[test]
    fn a_new_time_keeps_hold_of_the_key_it_moved() {
        let mut reel = reel();
        let first = Some(Pick::Key { shot: 1, key: 0 });
        let moved = write(&mut reel, first, Slot::At, "2.5").unwrap();
        assert_eq!(moved, Some(Pick::Key { shot: 1, key: 1 }));
        assert_eq!(text(&reel, moved, Slot::At).unwrap(), "2.5");
        write(&mut reel, Some(Pick::Shot(0)), Slot::Length, "4").unwrap();
        assert_eq!(reel.length(), 7.);
    }
}
