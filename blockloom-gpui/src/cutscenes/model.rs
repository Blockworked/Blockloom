//! What the timeline does with a pointer or a key, apart from drawing it.
use blockloom_core::cinematic::{
    Cutscene, MAX_KEYS, PathKey, Shot, SignalKey, SlowKey, VolumeKey, edit::tidy,
};
use blockloom_protocol::SceneCamera;

/// How near the pointer has to be to a mark, an edge or a snap, in pixels.
pub(super) const GRAB: f32 = 7.;
/// Times within this are the same moment.
const SAME: f32 = 0.0005;

/// The timeline's rows, top to bottom under the ruler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Row {
    Shots,
    Keys,
    Signals,
    Slow,
    Volumes,
}

impl Row {
    pub const ALL: [Self; 5] = [
        Self::Shots,
        Self::Keys,
        Self::Signals,
        Self::Slow,
        Self::Volumes,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Shots => "Shots",
            Self::Keys => "Camera",
            Self::Signals => "Signals",
            Self::Slow => "Slow motion",
            Self::Volumes => "Volumes",
        }
    }

    pub fn add_tip(self) -> &'static str {
        match self {
            Self::Shots => "Add a shot of what the scene view shows",
            Self::Keys => "Key the camera where the scene view stands",
            Self::Signals => "Add a signal at the playhead",
            Self::Slow => "Add a slow motion key at the playhead",
            Self::Volumes => "Add a volume weight at the playhead",
        }
    }

    pub fn height(self) -> f32 {
        if self == Self::Shots { 38. } else { 22. }
    }

    /// The row at `y` below the ruler.
    pub fn at(mut y: f32) -> Option<Self> {
        Self::ALL.into_iter().find(|row| {
            let inside = y >= 0. && y < row.height();
            y -= row.height();
            inside
        })
    }
}

/// One thing on the timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Pick {
    Shot(usize),
    Key { shot: usize, key: usize },
    Signal(usize),
    Slow(usize),
    Volume(usize),
}

impl Pick {
    pub fn shot(self) -> Option<usize> {
        match self {
            Self::Shot(shot) | Self::Key { shot, .. } => Some(shot),
            _ => None,
        }
    }

    pub fn exists(self, reel: &Cutscene) -> bool {
        self.time(reel).is_some()
    }

    /// When it is in the reel; a shot, when it cuts in.
    pub fn time(self, reel: &Cutscene) -> Option<f32> {
        match self {
            Self::Shot(i) => reel.shots.get(i).map(|_| reel.start_of(i)),
            Self::Key { shot, key } => {
                let at = reel.shots.get(shot)?.path.get(key)?.at;
                Some(tidy(reel.start_of(shot) + at))
            }
            Self::Signal(i) => reel.signals.get(i).map(|k| k.at),
            Self::Slow(i) => reel.slowmo.get(i).map(|k| k.at),
            Self::Volume(i) => reel.volumes.get(i).map(|k| k.at),
        }
    }

    /// What there is on a row, in order. Keys outside their shot are left
    /// out: they only shape the move.
    pub fn on(row: Row, reel: &Cutscene) -> Vec<Self> {
        match row {
            Row::Shots => (0..reel.shots.len()).map(Self::Shot).collect(),
            Row::Keys => reel
                .shots
                .iter()
                .enumerate()
                .flat_map(|(shot, s)| {
                    s.path
                        .iter()
                        .enumerate()
                        .filter(|(_, k)| shown(s, k))
                        .map(move |(key, _)| Self::Key { shot, key })
                })
                .collect(),
            Row::Signals => (0..reel.signals.len()).map(Self::Signal).collect(),
            Row::Slow => (0..reel.slowmo.len()).map(Self::Slow).collect(),
            Row::Volumes => (0..reel.volumes.len()).map(Self::Volume).collect(),
        }
    }
}

pub(super) fn shown(shot: &Shot, key: &PathKey) -> bool {
    key.at >= -SAME && key.at <= shot.dur + SAME
}

/// The stretch of the reel the timeline shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Span {
    pub start: f32,
    pub seconds: f32,
}

impl Span {
    /// All of a reel, with room past the end to pull it longer.
    pub fn fit(reel: &Cutscene) -> Self {
        Self {
            start: 0.,
            seconds: reel.length().max(0.5) * 1.12,
        }
    }

    /// Where a time is across the lanes, 0 the left edge and 1 the right.
    pub fn across(&self, t: f32) -> f32 {
        (t - self.start) / self.seconds
    }

    pub fn time(&self, across: f32) -> f32 {
        self.start + across * self.seconds
    }

    /// Zooms about a point `across` the lanes.
    pub fn zoom(&mut self, across: f32, by: f32) {
        let held = self.time(across);
        self.seconds = (self.seconds * by).clamp(0.5, 4000.);
        self.start = (held - across * self.seconds).max(0.);
    }

    pub fn pan(&mut self, across: f32, reel: &Cutscene) {
        let end = reel.length().max(0.5);
        self.start = (self.start + across * self.seconds).clamp(0., end);
    }

    /// Keeps a moving playhead in sight.
    pub fn reveal(&mut self, t: f32) {
        if t < self.start || t > self.start + self.seconds {
            self.start = (t - self.seconds * 0.1).max(0.);
        }
    }

    /// Ruler marks about 70 pixels apart, on round numbers.
    pub fn ticks(&self, width: f32) -> Vec<f32> {
        let least = self.seconds * 70. / width.max(70.);
        const STEPS: [f32; 13] = [
            0.05, 0.1, 0.25, 0.5, 1., 2., 5., 10., 15., 30., 60., 300., 600.,
        ];
        let step = STEPS.into_iter().find(|s| *s >= least).unwrap_or(1800.);
        let first = (self.start / step).ceil() as usize;
        (first..)
            .map(|i| i as f32 * step)
            .take_while(|t| *t <= self.start + self.seconds)
            .collect()
    }
}

/// `1.50`, or `1:02.50` from a minute up.
pub(super) fn clock(t: f32) -> String {
    let hundredths = (t.max(0.) * 100.).round() as u32;
    let (minutes, rest) = (hundredths / 6000, hundredths % 6000);
    if minutes == 0 {
        format!("{}.{:02}", rest / 100, rest % 100)
    } else {
        format!("{minutes}:{:02}.{:02}", rest / 100, rest % 100)
    }
}

/// What a press lands on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Grab {
    /// The ruler, or an empty stretch of a lane.
    Playhead,
    CutIn(usize),
    CutOut(usize),
    Mark(Pick),
}

/// Finds what is at `t` on a row, `near` seconds being as close as counts.
pub(super) fn grab(reel: &Cutscene, row: Option<Row>, t: f32, near: f32) -> Grab {
    let Some(row) = row else {
        return Grab::Playhead;
    };
    if row != Row::Shots {
        return Pick::on(row, reel)
            .into_iter()
            .filter_map(|pick| Some(((pick.time(reel)? - t).abs(), pick)))
            .filter(|(distance, _)| *distance <= near)
            // The later of two on one spot is drawn on top.
            .min_by(|a, b| a.0.total_cmp(&b.0).then(std::cmp::Ordering::Greater))
            .map_or(Grab::Playhead, |(_, pick)| Grab::Mark(pick));
    }
    // Past the end, the last cut out can still be caught.
    let length = reel.length();
    if reel.shots.is_empty() || t < 0. || t > length + near {
        return Grab::Playhead;
    }
    let (shot, into) = reel.shot_at(t);
    let dur = reel.shots[shot].dur;
    // A short shot keeps a middle to pick it up by.
    let near = near.min(dur / 4.);
    if dur - into <= near {
        Grab::CutOut(shot)
    } else if into <= near {
        Grab::CutIn(shot)
    } else {
        Grab::Mark(Pick::Shot(shot))
    }
}

/// The nearest cut, mark or playhead to `t` if one is `near`, or else `t` to
/// the hundredth. What is being moved doesn't catch on itself, so the playhead
/// is left out while it is the one moving.
pub(super) fn snap(
    reel: &Cutscene,
    t: f32,
    near: f32,
    playhead: Option<f32>,
    moving: Option<Pick>,
) -> f32 {
    let mut marks: Vec<f32> = (0..=reel.shots.len()).map(|i| reel.start_of(i)).collect();
    marks.extend(playhead);
    for row in [Row::Keys, Row::Signals, Row::Slow, Row::Volumes] {
        let others = Pick::on(row, reel).into_iter();
        let others = others.filter(|pick| Some(*pick) != moving);
        marks.extend(others.filter_map(|pick| pick.time(reel)));
    }
    marks
        .into_iter()
        .map(|mark| ((mark - t).abs(), mark))
        .filter(|(distance, _)| *distance <= near)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map_or((t * 100.).round() / 100., |(_, mark)| mark)
}

/// A drag of something on the timeline, always worked out from the reel as
/// it was at the press, so nothing is lost on the way.
pub(super) struct Drag {
    pub grab: Grab,
    pub reel: Cutscene,
    /// Where the press was, and where the thing itself was.
    pub from: f32,
    pub held: f32,
    /// The stretch in view at the press, held so the scale can't shift
    /// under the pointer.
    pub view: Span,
}

impl Drag {
    pub fn new(grab: Grab, reel: &Cutscene, from: f32, view: Span) -> Self {
        let held = match grab {
            Grab::Playhead => from,
            Grab::CutIn(shot) => reel.start_of(shot),
            Grab::CutOut(shot) => reel.start_of(shot + 1),
            Grab::Mark(pick) => pick.time(reel).unwrap_or(from),
        };
        Self {
            grab,
            reel: reel.clone(),
            from,
            held,
            view,
        }
    }

    pub fn moving(&self) -> Option<Pick> {
        match self.grab {
            Grab::Mark(pick) => Some(pick),
            _ => None,
        }
    }

    /// Where the thing dragged goes with the pointer at `t`.
    pub fn target(&self, t: f32) -> f32 {
        self.held + t - self.from
    }

    /// The reel with the drag this far, and what is picked in it.
    pub fn apply(&self, to: f32) -> Result<(Cutscene, Option<Pick>), String> {
        let mut reel = self.reel.clone();
        let pick = match self.grab {
            Grab::Playhead => return Ok((reel, None)),
            Grab::CutOut(shot) => {
                reel.trim_end(shot, to - reel.start_of(shot))?;
                Pick::Shot(shot)
            }
            Grab::CutIn(shot) => {
                reel.trim_start(shot, to - self.held)?;
                Pick::Shot(shot)
            }
            Grab::Mark(Pick::Shot(from)) => {
                // Lands where its middle is, among the shots as they stood.
                let middle = to + reel.shots[from].dur / 2.;
                let to = if middle <= 0. {
                    0
                } else {
                    reel.shot_at(middle).0
                };
                reel.move_shot(from, to)?;
                Pick::Shot(to)
            }
            Grab::Mark(pick) => retime(&mut reel, pick, to)?,
        };
        Ok((reel, Some(pick)))
    }
}

/// Moves a mark to `t` in the reel; a camera key stays inside its shot.
/// Answers what it is called there.
pub(super) fn retime(reel: &mut Cutscene, pick: Pick, t: f32) -> Result<Pick, String> {
    let end = reel.length();
    let gone = || "That mark isn't there any more: pick it again".to_string();
    if !pick.exists(reel) {
        return Err(gone());
    }
    let t = tidy(t.clamp(0., end));
    Ok(match pick {
        Pick::Shot(_) => return Err("Drag a shot by its middle to reorder it".into()),
        Pick::Key { shot, key } => {
            let start = reel.start_of(shot);
            let shot_ref = &mut reel.shots[shot];
            let mut moved = shot_ref.path.remove(key);
            moved.at = free_time(shot_ref, tidy((t - start).clamp(0., shot_ref.dur)));
            Pick::Key {
                shot,
                key: shot_ref.put_key(moved)?,
            }
        }
        Pick::Signal(i) => {
            let key = reel.signals.remove(i);
            Pick::Signal(place(&mut reel.signals, SignalKey { at: t, ..key }, |k| {
                k.at
            }))
        }
        Pick::Slow(i) => {
            let key = reel.slowmo.remove(i);
            Pick::Slow(place(&mut reel.slowmo, SlowKey { at: t, ..key }, |k| k.at))
        }
        Pick::Volume(i) => {
            let key = reel.volumes.remove(i);
            Pick::Volume(place(&mut reel.volumes, VolumeKey { at: t, ..key }, |k| {
                k.at
            }))
        }
    })
}

/// The nearest moment to `at` with no key on it, so one key dragged over
/// another doesn't rub it out.
fn free_time(shot: &Shot, at: f32) -> f32 {
    let taken = |t: f32| shot.path.iter().any(|k| (k.at - t).abs() < 0.005);
    (0..)
        .flat_map(|i| [at + i as f32 * 0.01, at - i as f32 * 0.01])
        .map(tidy)
        .find(|t| (0. ..=shot.dur).contains(t) && !taken(*t))
        .unwrap_or(at)
}

fn place<K>(keys: &mut Vec<K>, key: K, at: impl Fn(&K) -> f32) -> usize {
    let index = keys.partition_point(|k| at(k) <= at(&key));
    keys.insert(index, key);
    index
}

/// Takes something off the timeline.
pub(super) fn remove(reel: &mut Cutscene, pick: Pick) -> Result<(), String> {
    if !pick.exists(reel) {
        return Ok(());
    }
    match pick {
        Pick::Shot(i) => {
            reel.remove_shot(i)?;
        }
        Pick::Key { shot, key } => {
            reel.shots[shot].path.remove(key);
        }
        Pick::Signal(i) => {
            reel.signals.remove(i);
        }
        Pick::Slow(i) => {
            reel.slowmo.remove(i);
        }
        Pick::Volume(i) => {
            reel.volumes.remove(i);
        }
    }
    Ok(())
}

/// A camera key of what the scene view shows.
pub(super) fn key_of(view: &SceneCamera, at: f32) -> PathKey {
    PathKey {
        at,
        pos: view.position.map(tidy),
        look: view.look.map(tidy),
        roll: tidy(view.roll),
        fov: Some((view.fov * 10.).round() / 10.),
    }
}

/// Adds to a row at the playhead. A shot goes in after the one there, and a
/// camera key already there takes the view instead.
pub(super) fn add(
    reel: &mut Cutscene,
    row: Row,
    t: f32,
    view: &SceneCamera,
    volume: &str,
) -> Result<Pick, String> {
    let t = tidy(t.clamp(0., reel.length()));
    let full = |count: usize| {
        if count >= MAX_KEYS {
            Err(format!("A row holds {MAX_KEYS} marks: remove one first"))
        } else {
            Ok(())
        }
    };
    Ok(match row {
        Row::Shots => {
            let index = if reel.shots.is_empty() {
                0
            } else {
                reel.shot_at(t).0 + 1
            };
            let shot = Shot {
                path: vec![key_of(view, 0.)],
                ..Shot::default()
            };
            reel.insert_shot(index, shot)?;
            Pick::Shot(index)
        }
        Row::Keys => {
            if reel.shots.is_empty() {
                return Err("Add a shot first: a camera key belongs to one".into());
            }
            let (shot, into) = reel.shot_at(t);
            let into = tidy(into.min(reel.shots[shot].dur));
            let key = reel.shots[shot].put_key(key_of(view, into))?;
            Pick::Key { shot, key }
        }
        Row::Signals => {
            full(reel.signals.len())?;
            let name = free_name("signal", |name| {
                reel.signals
                    .iter()
                    .any(|k| k.name.eq_ignore_ascii_case(name))
            });
            Pick::Signal(place(&mut reel.signals, SignalKey { at: t, name }, |k| {
                k.at
            }))
        }
        Row::Slow => {
            full(reel.slowmo.len())?;
            // The second key usually ends what the first began.
            let slowed = reel.scale_at(t).is_some_and(|scale| scale != 1.);
            let scale = if slowed { 1. } else { 0.5 };
            Pick::Slow(place(&mut reel.slowmo, SlowKey { at: t, scale }, |k| k.at))
        }
        Row::Volumes => {
            full(reel.volumes.len())?;
            if volume.is_empty() {
                return Err(
                    "This scene has no volume: add the Volume component to an actor".into(),
                );
            }
            let key = VolumeKey {
                at: t,
                volume: volume.into(),
                weight: 1.,
            };
            Pick::Volume(place(&mut reel.volumes, key, |k| k.at))
        }
    })
}

/// `base`, or `base 2` and up when it is taken.
pub(super) fn free_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.into();
    }
    (2..)
        .map(|n| format!("{base} {n}"))
        .find(|name| !taken(name))
        .expect("an unused name always exists")
}

/// The signal just fired, for the moment it is worth showing.
pub(super) fn fired(reel: &Cutscene, t: f32) -> Option<&str> {
    let key = reel.signals.iter().rfind(|key| key.at <= t)?;
    (t - key.at < 0.8).then_some(key.name.as_str())
}

/// How a shot reads on the timeline.
pub(super) fn shot_label(shot: &Shot) -> String {
    // Keys past a trimmed end still steer the shot toward them.
    let at = |key: Option<&PathKey>| key.map_or(0., |key| key.at);
    let moves =
        shot.path.len() > 1 && at(shot.path.first()) < shot.dur && at(shot.path.last()) > 0.;
    match (shot.camera.as_str(), shot.path.is_empty()) {
        ("", true) => "No camera".into(),
        (camera, true) => camera.into(),
        (_, false) if moves => "Camera move".into(),
        _ => "Fixed camera".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot(camera: &str, dur: f32) -> Shot {
        Shot {
            camera: camera.into(),
            dur,
            ..Shot::default()
        }
    }

    fn signal(at: f32, name: &str) -> SignalKey {
        SignalKey {
            at,
            name: name.into(),
        }
    }

    /// A 0-2, B 2-5, C 5-9 with signals at 1 and 3.
    fn reel() -> Cutscene {
        let mut b = shot("B", 3.);
        b.path = vec![key_of(&view(1.), 0.), key_of(&view(5.), 3.)];
        Cutscene {
            shots: vec![shot("A", 2.), b, shot("C", 4.)],
            signals: vec![signal(1., "one"), signal(3., "two")],
            ..Cutscene::default()
        }
    }

    fn view(x: f32) -> SceneCamera {
        SceneCamera {
            position: [x, 2.00049, 8.],
            look: [x, 2., 0.],
            fov: 41.96,
            ..SceneCamera::default()
        }
    }

    fn order(reel: &Cutscene) -> String {
        reel.shots.iter().map(|s| s.camera.as_str()).collect()
    }

    #[test]
    fn presses_find_edges_marks_and_the_empty_lane() {
        let reel = reel();
        let on = |row, t| grab(&reel, Some(row), t, 0.2);
        assert_eq!(grab(&reel, None, 3., 0.2), Grab::Playhead);
        assert_eq!(on(Row::Shots, 1.), Grab::Mark(Pick::Shot(0)));
        // Each side of a cut is its own shot's edge.
        assert_eq!(on(Row::Shots, 1.9), Grab::CutOut(0));
        assert_eq!(on(Row::Shots, 2.1), Grab::CutIn(1));
        assert_eq!(on(Row::Shots, 9.1), Grab::CutOut(2));
        assert_eq!(on(Row::Shots, 9.5), Grab::Playhead);
        assert_eq!(on(Row::Signals, 3.1), Grab::Mark(Pick::Signal(1)));
        assert_eq!(on(Row::Signals, 4.), Grab::Playhead);
        assert_eq!(
            on(Row::Keys, 4.9),
            Grab::Mark(Pick::Key { shot: 1, key: 1 })
        );
        // However far out, a short shot still has a middle.
        assert_eq!(
            grab(&reel, Some(Row::Shots), 1., 5.),
            Grab::Mark(Pick::Shot(0))
        );
        assert_eq!(Row::at(-1.), None);
        assert_eq!(Row::at(37.), Some(Row::Shots));
        assert_eq!(Row::at(39.), Some(Row::Keys));
        assert_eq!(Row::at(999.), None);
    }

    #[test]
    fn dragging_reorders_and_trims_from_where_it_started() {
        let reel = reel();
        let drag = |grab, from, to| {
            let drag = Drag::new(grab, &reel, from, Span::fit(&reel));
            drag.apply(drag.target(to)).unwrap()
        };
        let (moved, pick) = drag(Grab::Mark(Pick::Shot(0)), 1., 7.5);
        assert_eq!((order(&moved).as_str(), pick), ("BCA", Some(Pick::Shot(2))));
        let (moved, _) = drag(Grab::Mark(Pick::Shot(2)), 6., 0.);
        assert_eq!(order(&moved), "CAB");
        let (moved, _) = drag(Grab::Mark(Pick::Shot(1)), 3., 3.4);
        assert_eq!(moved, reel);
        let (trimmed, pick) = drag(Grab::CutOut(0), 1.95, 2.95);
        assert_eq!(pick, Some(Pick::Shot(0)));
        assert_eq!(trimmed.start_of(1), 3.);
        assert_eq!(trimmed.signals[1].at, 4.);
        let (trimmed, _) = drag(Grab::CutIn(1), 2., 3.);
        assert_eq!(trimmed.shots[1].dur, 2.);
        assert_eq!(trimmed.shots[1].path[0].at, -1.);
        assert_eq!(Pick::on(Row::Keys, &trimmed).len(), 1);
    }

    #[test]
    fn moving_marks_keeps_them_in_order_and_apart() {
        let mut reel = reel();
        assert_eq!(
            retime(&mut reel, Pick::Signal(0), 6.).unwrap(),
            Pick::Signal(1)
        );
        assert_eq!(reel.signals[0].name, "two");
        // Past the end stops at it, and a key stays in its shot.
        retime(&mut reel, Pick::Signal(1), 40.).unwrap();
        assert_eq!(reel.signals[1].at, 9.);
        let key = retime(&mut reel, Pick::Key { shot: 1, key: 0 }, 20.).unwrap();
        assert_eq!(key, Pick::Key { shot: 1, key: 0 });
        assert_eq!(reel.shots[1].path[0].at, 2.99);
        assert_eq!(reel.shots[1].path.len(), 2);
        assert!(retime(&mut reel, Pick::Slow(0), 1.).is_err());
    }

    #[test]
    fn snapping_catches_cuts_and_marks_but_not_itself() {
        let reel = reel();
        let snap = |t, moving| snap(&reel, t, 0.1, Some(7.3), moving);
        assert_eq!(snap(2.06, None), 2.);
        assert_eq!(snap(7.25, None), 7.3);
        assert_eq!(snap(0.95, None), 1.);
        assert_eq!(snap(0.95, Some(Pick::Signal(0))), 0.95);
        assert_eq!(snap(6.1234, None), 6.12);
        // The playhead alone: it catches on cuts and lands on hundredths.
        let scrub = |t| super::snap(&reel, t, 0.1, None, None);
        assert_eq!(scrub(2.06), 2.);
        assert_eq!(scrub(7.2512), 7.25);
    }

    #[test]
    fn adding_goes_in_at_the_playhead() {
        let mut reel = Cutscene::default();
        assert!(add(&mut reel, Row::Keys, 0., &view(0.), "").is_err());
        assert_eq!(
            add(&mut reel, Row::Shots, 0., &view(1.), "").unwrap(),
            Pick::Shot(0)
        );
        assert_eq!(reel.shots[0].path[0].pos, [1., 2., 8.]);
        assert_eq!(reel.shots[0].path[0].fov, Some(42.));
        assert_eq!(
            add(&mut reel, Row::Shots, 0., &view(2.), "").unwrap(),
            Pick::Shot(1)
        );
        // Keying the same moment again reframes it.
        for x in [3., 4.] {
            assert_eq!(
                add(&mut reel, Row::Keys, 2., &view(x), "").unwrap(),
                Pick::Key { shot: 0, key: 1 }
            );
        }
        assert_eq!(reel.shots[0].path.len(), 2);
        assert_eq!(reel.shots[0].path[1].pos[0], 4.);
        for _ in 0..2 {
            add(&mut reel, Row::Signals, 1., &view(0.), "").unwrap();
        }
        assert_eq!(reel.signals[1].name, "signal 2");
        add(&mut reel, Row::Slow, 1., &view(0.), "").unwrap();
        add(&mut reel, Row::Slow, 2., &view(0.), "").unwrap();
        assert_eq!([reel.slowmo[0].scale, reel.slowmo[1].scale], [0.5, 1.]);
        assert!(add(&mut reel, Row::Volumes, 1., &view(0.), "").is_err());
        assert_eq!(
            add(&mut reel, Row::Volumes, 99., &view(0.), "Cave").unwrap(),
            Pick::Volume(0)
        );
        assert_eq!(reel.volumes[0].at, reel.length());
        // Nothing here is changed again when it is saved.
        let kept = reel.clone();
        reel.normalize();
        assert_eq!(reel, kept);
    }

    #[test]
    fn the_span_zooms_about_the_pointer_and_follows_the_playhead() {
        let mut span = Span {
            start: 0.,
            seconds: 10.,
        };
        let held = span.time(0.4);
        span.zoom(0.4, 0.5);
        assert!((span.time(0.4) - held).abs() < 1e-4);
        assert_eq!(span.seconds, 5.);
        span.reveal(3.);
        assert_eq!(span.start, 2.);
        span.reveal(8.);
        assert_eq!(span.start, 7.5);
        assert_eq!(span.ticks(350.), [8., 9., 10., 11., 12.]);
        assert_eq!(clock(1.5), "1.50");
        assert_eq!(clock(62.499), "1:02.50");
    }

    #[test]
    fn labels_say_how_a_shot_frames() {
        let reel = reel();
        assert_eq!(shot_label(&reel.shots[0]), "A");
        assert_eq!(shot_label(&reel.shots[1]), "Camera move");
        assert_eq!(shot_label(&shot("", 1.)), "No camera");
        assert_eq!(fired(&reel, 3.5), Some("two"));
        assert_eq!(fired(&reel, 4.5), None);
    }
}
