//! Reel edits, as the timeline makes them. Shots stay back to back, so a
//! change to one moves everything after it, and a marker rides with the shot
//! it sits in. Cutting and trimming never lose a camera move: keys outside
//! the shot keep easing it from there.

use super::{Cutscene, MAX_KEYS, MAX_SECONDS, MAX_SHOTS, MIN_SHOT, PathKey, Shot};

/// Times are kept to the millisecond, so sums of shots stay readable
/// and no -0 shows.
pub fn tidy(seconds: f32) -> f32 {
    (seconds * 1000.0).round() / 1000.0 + 0.0
}

/// Two times this close are the same moment.
const SAME: f32 = 0.0005;

impl Shot {
    /// Adds a key, over the one already at that moment. Answers its index.
    pub fn put_key(&mut self, mut key: PathKey) -> Result<usize, String> {
        key.at = tidy(key.at);
        self.path.retain(|k| (k.at - key.at).abs() >= SAME);
        if self.path.len() >= MAX_KEYS {
            return Err(format!(
                "A shot holds {MAX_KEYS} camera keys: remove one first"
            ));
        }
        let index = self.path.partition_point(|k| k.at < key.at);
        self.path.insert(index, key);
        Ok(index)
    }

    /// The camera's places from the cut in to the cut out.
    pub fn trail(&self, steps: usize) -> Vec<[f32; 3]> {
        if self.path.is_empty() {
            return Vec::new();
        }
        let steps = steps.max(1);
        (0..=steps)
            .map(|i| {
                let t = self.dur * i as f32 / steps as f32;
                super::sample_path(self, t, [0.0; 3], [0.0, 0.0, 0.0, 1.0]).position
            })
            .collect()
    }
}

impl Cutscene {
    /// When a shot cuts in; past the last one, when the reel ends.
    pub fn start_of(&self, shot: usize) -> f32 {
        tidy(self.shots.iter().take(shot).map(|s| s.dur).sum())
    }

    /// The slow-motion scale the keys have set by `t`.
    pub fn scale_at(&self, t: f32) -> Option<f32> {
        self.slowmo
            .iter()
            .rfind(|key| key.at <= t)
            .map(|key| key.scale)
    }

    /// Each volume the keys have weighed by `t`, at its latest weight.
    pub fn volumes_at(&self, t: f32) -> Vec<(&str, f32)> {
        let mut weights: Vec<(&str, f32)> = Vec::new();
        for key in self.volumes.iter().filter(|key| key.at <= t) {
            match weights
                .iter_mut()
                .find(|(name, _)| name.eq_ignore_ascii_case(&key.volume))
            {
                Some((_, weight)) => *weight = key.weight,
                None => weights.push((&key.volume, key.weight)),
            }
        }
        weights
    }

    /// Puts a shot in before `index`. The first one fills the empty reel.
    pub fn insert_shot(&mut self, index: usize, mut shot: Shot) -> Result<(), String> {
        self.room_for_a_shot()?;
        if self.shots.is_empty() {
            shot.dur = self.duration;
            self.shots.push(shot);
            return Ok(());
        }
        let index = index.min(self.shots.len());
        self.fits(self.length() + shot.dur)?;
        self.edit_shots(
            |shots| shots.insert(index, shot),
            |i, local| Some((i + usize::from(i >= index), local)),
        );
        Ok(())
    }

    /// Takes a shot out with its markers. The last one leaves its length.
    pub fn remove_shot(&mut self, index: usize) -> Result<Shot, String> {
        let shot = self.shot(index)?.clone();
        if self.shots.len() == 1 {
            self.duration = shot.dur;
            self.shots.clear();
            return Ok(shot);
        }
        self.edit_shots(
            |shots| {
                shots.remove(index);
            },
            |i, local| (i != index).then_some((i - usize::from(i > index), local)),
        );
        Ok(shot)
    }

    /// Moves a shot, markers and all, to stand at `to` in the new order.
    pub fn move_shot(&mut self, from: usize, to: usize) -> Result<(), String> {
        self.shot(from)?;
        let to = to.min(self.shots.len() - 1);
        self.edit_shots(
            |shots| {
                let shot = shots.remove(from);
                shots.insert(to, shot);
            },
            |i, local| {
                let without = i - usize::from(i > from);
                let index = if i == from {
                    to
                } else {
                    without + usize::from(without >= to)
                };
                Some((index, local))
            },
        );
        Ok(())
    }

    /// Moves a shot's cut out, so it lasts `dur` seconds.
    pub fn trim_end(&mut self, index: usize, dur: f32) -> Result<(), String> {
        let old = self.shot(index)?.dur;
        let dur = tidy(dur).max(MIN_SHOT);
        self.fits(self.length() - old + dur)?;
        self.edit_shots(|shots| shots[index].dur = dur, |i, local| Some((i, local)));
        Ok(())
    }

    /// Moves a shot's cut in `by` seconds later into its camera move, or
    /// earlier for a negative one.
    pub fn trim_start(&mut self, index: usize, by: f32) -> Result<(), String> {
        let old = self.shot(index)?.dur;
        let by = tidy(by).min(old - MIN_SHOT);
        self.fits(self.length() - by)?;
        self.edit_shots(
            |shots| {
                let shot = &mut shots[index];
                shot.dur = tidy(shot.dur - by);
                shift(&mut shot.path, -by);
            },
            |i, local| Some((i, if i == index { local - by } else { local })),
        );
        Ok(())
    }

    /// Cuts the shot under `t` in two there. Answers the second one's index.
    pub fn split(&mut self, t: f32) -> Result<usize, String> {
        self.room_for_a_shot()?;
        let (index, cut) = self.shot_at(t);
        let cut = tidy(cut);
        let shot = self.shot(index)?;
        if cut < MIN_SHOT || shot.dur - cut < MIN_SHOT {
            return Err(format!(
                "Too close to a cut: move the playhead {MIN_SHOT} seconds into a shot"
            ));
        }
        let mut second = shot.clone();
        second.dur = tidy(shot.dur - cut);
        let first_needed = second.path.iter().rposition(|k| k.at <= cut).unwrap_or(0);
        second.path.drain(..first_needed);
        shift(&mut second.path, -cut);
        self.edit_shots(
            |shots| {
                let first = &mut shots[index];
                first.dur = cut;
                if let Some(last_needed) = first.path.iter().position(|k| k.at >= cut) {
                    first.path.truncate(last_needed + 1);
                }
                shots.insert(index + 1, second);
            },
            |i, local| {
                Some(if i > index || (i == index && local > cut - SAME) {
                    (i + 1, if i == index { local - cut } else { local })
                } else {
                    (i, local)
                })
            },
        );
        Ok(index + 1)
    }

    fn shot(&self, index: usize) -> Result<&Shot, String> {
        self.shots
            .get(index)
            .ok_or_else(|| "That shot isn't in this cutscene: pick one on the timeline".to_string())
    }

    fn room_for_a_shot(&self) -> Result<(), String> {
        if self.shots.len() >= MAX_SHOTS {
            return Err(format!(
                "A cutscene holds {MAX_SHOTS} shots: remove one first"
            ));
        }
        Ok(())
    }

    fn fits(&self, length: f32) -> Result<(), String> {
        if length > MAX_SECONDS {
            return Err("A cutscene lasts up to an hour: shorten a shot first".to_string());
        }
        Ok(())
    }

    /// Edits the shots, then puts every marker back where `ride` says: its
    /// new shot and the seconds into it, or nowhere.
    fn edit_shots(
        &mut self,
        edit: impl FnOnce(&mut Vec<Shot>),
        ride: impl Fn(usize, f32) -> Option<(usize, f32)>,
    ) {
        // A marker on a cut belongs to the shot that cuts in, whatever the
        // sums round to.
        let owners = |times: Vec<f32>| -> Vec<(usize, f32)> {
            let shots = times.into_iter().map(|t| self.shot_at(t + SAME));
            shots.map(|(i, local)| (i, local - SAME)).collect()
        };
        let signals = owners(self.signals.iter().map(|k| k.at).collect());
        let slowmo = owners(self.slowmo.iter().map(|k| k.at).collect());
        let volumes = owners(self.volumes.iter().map(|k| k.at).collect());
        edit(&mut self.shots);
        let mut starts = Vec::with_capacity(self.shots.len());
        let mut end = 0.0;
        for shot in &self.shots {
            starts.push((end, shot.dur));
            end += shot.dur;
        }
        let place = |(shot, local): (usize, f32)| {
            let (shot, local) = ride(shot, local)?;
            let (start, dur) = starts[shot];
            Some(tidy(start + local.clamp(0.0, dur)))
        };
        settle(&mut self.signals, signals, &place, |k| &mut k.at);
        settle(&mut self.slowmo, slowmo, &place, |k| &mut k.at);
        settle(&mut self.volumes, volumes, &place, |k| &mut k.at);
    }
}

fn shift(path: &mut [PathKey], by: f32) {
    for key in path {
        key.at = tidy(key.at + by);
    }
}

fn settle<K>(
    keys: &mut Vec<K>,
    owners: Vec<(usize, f32)>,
    place: &impl Fn((usize, f32)) -> Option<f32>,
    at: impl Fn(&mut K) -> &mut f32,
) {
    let mut placed: Vec<(f32, K)> = std::mem::take(keys)
        .into_iter()
        .zip(owners)
        .filter_map(|(mut key, owner)| {
            let time = place(owner)?;
            *at(&mut key) = time;
            Some((time, key))
        })
        .collect();
    placed.sort_by(|a, b| a.0.total_cmp(&b.0));
    keys.extend(placed.into_iter().map(|(_, key)| key));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tidy_times_have_no_negative_zero() {
        assert_eq!(tidy(-0.0001).to_string(), "0");
        assert_eq!(tidy(1.23456), 1.235);
    }
    use crate::cinematic::{SignalKey, SlowKey, VolumeKey, sample_path};

    fn shot(camera: &str, dur: f32) -> Shot {
        Shot {
            camera: camera.into(),
            dur,
            ..Shot::default()
        }
    }

    fn key(at: f32, x: f32) -> PathKey {
        PathKey {
            at,
            pos: [x, 0.0, 0.0],
            look: [x, 0.0, -10.0],
            ..PathKey::default()
        }
    }

    fn signal(at: f32, name: &str) -> SignalKey {
        SignalKey {
            at,
            name: name.into(),
        }
    }

    /// A 0-2, B 2-5, C 5-9, one signal a second into each.
    fn reel() -> Cutscene {
        Cutscene {
            shots: vec![shot("A", 2.0), shot("B", 3.0), shot("C", 4.0)],
            signals: vec![signal(1.0, "a"), signal(3.0, "b"), signal(6.0, "c")],
            ..Cutscene::default()
        }
    }

    fn order(reel: &Cutscene) -> String {
        reel.shots.iter().map(|s| s.camera.as_str()).collect()
    }

    fn signals(reel: &Cutscene) -> Vec<(f32, &str)> {
        reel.signals
            .iter()
            .map(|k| (k.at, k.name.as_str()))
            .collect()
    }

    fn x_at(shot: &Shot, t: f32) -> f32 {
        sample_path(shot, t, [0.0; 3], [0.0, 0.0, 0.0, 1.0]).position[0]
    }

    #[test]
    fn trimming_a_shot_carries_everything_after_it() {
        let mut reel = reel();
        reel.trim_end(0, 3.5).unwrap();
        assert_eq!(signals(&reel), [(1.0, "a"), (4.5, "b"), (7.5, "c")]);
        assert_eq!(reel.start_of(2), 6.5);
        // Cut short, a marker holds on at the end of its shot.
        reel.trim_end(0, 0.5).unwrap();
        assert_eq!(signals(&reel), [(0.5, "a"), (1.5, "b"), (4.5, "c")]);
        reel.trim_end(0, -4.0).unwrap();
        assert_eq!(reel.shots[0].dur, MIN_SHOT);
        assert!(reel.trim_end(0, 4000.0).is_err());
        assert!(reel.trim_end(9, 1.0).is_err());
    }

    #[test]
    fn trimming_the_front_starts_later_into_the_same_move() {
        let mut reel = reel();
        reel.shots[1].path = vec![key(0.0, 0.0), key(3.0, 9.0)];
        let before = x_at(&reel.shots[1], 1.5);
        reel.trim_start(1, 0.5).unwrap();
        assert_eq!(reel.shots[1].dur, 2.5);
        assert!((x_at(&reel.shots[1], 1.0) - before).abs() < 1e-4);
        assert_eq!(signals(&reel), [(1.0, "a"), (2.5, "b"), (5.5, "c")]);
        // And back out again, to exactly what it was.
        reel.trim_start(1, -0.5).unwrap();
        assert_eq!(reel.shots[1].path[0].at, 0.0);
        assert_eq!(signals(&reel), [(1.0, "a"), (3.0, "b"), (6.0, "c")]);
    }

    #[test]
    fn shots_reorder_with_their_markers() {
        let mut forward = reel();
        forward.move_shot(0, 2).unwrap();
        assert_eq!(order(&forward), "BCA");
        assert_eq!(signals(&forward), [(1.0, "b"), (4.0, "c"), (8.0, "a")]);
        let mut back = reel();
        back.move_shot(2, 0).unwrap();
        assert_eq!(order(&back), "CAB");
        assert_eq!(signals(&back), [(1.0, "c"), (5.0, "a"), (7.0, "b")]);
        let mut still = reel();
        still.move_shot(1, 1).unwrap();
        assert_eq!(still, reel());
    }

    #[test]
    fn adding_and_removing_shots_keeps_the_other_markers_in_place() {
        let mut reel = reel();
        reel.insert_shot(1, shot("N", 1.0)).unwrap();
        assert_eq!(order(&reel), "ANBC");
        assert_eq!(signals(&reel), [(1.0, "a"), (4.0, "b"), (7.0, "c")]);
        reel.remove_shot(2).unwrap();
        assert_eq!(order(&reel), "ANC");
        assert_eq!(signals(&reel), [(1.0, "a"), (4.0, "c")]);
    }

    #[test]
    fn an_empty_reel_lends_its_length_and_gets_it_back() {
        let mut reel = Cutscene {
            duration: 6.0,
            signals: vec![signal(5.0, "late")],
            ..Cutscene::default()
        };
        reel.insert_shot(0, shot("A", 1.0)).unwrap();
        assert_eq!(reel.length(), 6.0);
        reel.trim_end(0, 7.0).unwrap();
        reel.remove_shot(0).unwrap();
        assert_eq!(reel.length(), 7.0);
        assert_eq!(signals(&reel), [(5.0, "late")]);
        assert!(reel.remove_shot(0).is_err());
        assert!(reel.split(2.0).is_err());
    }

    #[test]
    fn splitting_a_move_plays_the_same() {
        let mut reel = Cutscene {
            shots: vec![Shot {
                path: vec![key(0.0, 0.0), key(1.0, 2.0), key(4.0, 8.0), key(5.0, 3.0)],
                ..shot("A", 5.0)
            }],
            signals: vec![signal(1.0, "early"), signal(3.0, "late")],
            ..Cutscene::default()
        };
        let whole = reel.shots[0].clone();
        assert_eq!(reel.split(2.5).unwrap(), 1);
        assert_eq!(reel.shots[0].path.len(), 3);
        assert_eq!(reel.shots[1].path.len(), 3);
        for i in 0..=50 {
            let t = i as f32 * 0.1;
            let (index, local) = reel.shot_at(t);
            let split = x_at(&reel.shots[index], local);
            assert!((split - x_at(&whole, t)).abs() < 1e-3, "at {t}");
        }
        assert_eq!(signals(&reel), [(1.0, "early"), (3.0, "late")]);
        assert!(reel.split(2.55).is_err());
        // Normalizing keeps the keys before the cut in.
        let kept = reel.clone();
        reel.normalize();
        assert_eq!(reel, kept);
    }

    #[test]
    fn keys_replace_the_one_at_their_moment() {
        let mut shot = shot("A", 3.0);
        assert_eq!(shot.put_key(key(2.0, 1.0)).unwrap(), 0);
        assert_eq!(shot.put_key(key(1.0, 2.0)).unwrap(), 0);
        assert_eq!(shot.put_key(key(2.0001, 3.0)).unwrap(), 1);
        assert_eq!(shot.path.len(), 2);
        assert_eq!(shot.path[1].pos[0], 3.0);
        assert_eq!(shot.trail(4).len(), 5);
        for i in 0..MAX_KEYS - 2 {
            shot.put_key(key(10.0 + i as f32, 0.0)).unwrap();
        }
        assert!(shot.put_key(key(5.0, 0.0)).is_err());
        assert_eq!(shot.path.len(), MAX_KEYS);
    }

    #[test]
    fn slow_motion_and_volumes_hold_their_latest_key() {
        let volume = |at, volume: &str, weight| VolumeKey {
            at,
            volume: volume.into(),
            weight,
        };
        let reel = Cutscene {
            slowmo: vec![
                SlowKey {
                    at: 1.0,
                    scale: 0.4,
                },
                SlowKey {
                    at: 2.0,
                    scale: 1.0,
                },
            ],
            volumes: vec![
                volume(0.0, "Cave", 0.2),
                volume(1.0, "Fog", 0.5),
                volume(2.0, "cave", 0.9),
            ],
            ..Cutscene::default()
        };
        assert_eq!(reel.scale_at(0.5), None);
        assert_eq!(reel.scale_at(1.5), Some(0.4));
        assert_eq!(reel.scale_at(9.0), Some(1.0));
        assert_eq!(reel.volumes_at(1.0), [("Cave", 0.2), ("Fog", 0.5)]);
        assert_eq!(reel.volumes_at(3.0), [("Cave", 0.9), ("Fog", 0.5)]);
    }
}
