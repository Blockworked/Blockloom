//! Planets in a running world (`blockloom_core::planet`).
//!
//! One planet is asked for its ground, its pull and its place here, and
//! every other part of this module asks [`Planets`]: collision ([`solid`]),
//! weight ([`weight`]), the picture ([`draw`]) and the blocks ([`verbs`]).
//! None of them looks at a camera but the picture, and the picture changes
//! nothing but itself.
//!
//! The scene stands still on its first planet. When that planet turns or
//! goes round its star, the sky moves and the ground doesn't, so nobody on
//! it is thrown about by numbers.

use crate::engine::Engine;
use bevy::math::{DQuat, DVec3};
use bevy::prelude::*;
use blockloom_core::celestial::sense::{Crossing, Heard, Now, adrift};
use blockloom_core::celestial::view::Report;
use blockloom_core::planet::kernel::gravity::{self, Fall, Source};
use blockloom_core::planet::kernel::motion::{
    Epoch, Motion, Mover, Samples, Sky, Turning, star_from,
};
use blockloom_core::planet::kernel::pick::Hit;
use blockloom_core::planet::kernel::place::{Frame, Place};
use blockloom_core::planet::kernel::{Ground, mesh};
use blockloom_core::planet::{Edit, Edits, Planet, PlanetSpec, Stands, lay};
use std::collections::BTreeMap;
use std::sync::Arc;

pub mod air;
pub mod cross;
pub mod draw;
#[cfg(test)]
mod far;
pub mod outlook;
#[cfg(all(feature = "multiplayer", not(target_arch = "wasm32")))]
pub(crate) mod share;
pub mod solid;
pub mod starlight;
pub mod system;
pub mod tool;
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
pub mod trial;
pub mod verbs;
pub mod weight;

/// Every planet of the open scene, as it stands in this world.
#[derive(Resource, Default)]
pub struct Planets {
    pub all: Vec<Live>,
    /// Where they are at the last time that was taken. Both the picture and
    /// the blocks read this one.
    pub sky: Sky,
    mover: Turning,
    /// Decides where bodies are in place of what their authors wrote.
    guide: Option<Arc<dyn Mover + Send + Sync>>,
    /// The document and run this was made from.
    made: Option<(u64, bool)>,
    /// Goes up whenever `all` changes in any way.
    pub revision: u64,
    /// What the blocks or the tools did, for the next tick sent out.
    pub news: Vec<News>,
    /// News of planets this world hasn't made yet.
    early: Vec<News>,
    /// Fixed steps since the first change that isn't saved.
    unsaved: Option<u32>,
    /// The time the game's own world last told, in a world that follows it.
    pub(crate) told: Option<Epoch>,
    /// It tells where the bodies are, too.
    sent: bool,
    /// The last time the sky was asked for, had or not.
    asked: Option<Epoch>,
    /// The guide's own clock, when it has one.
    clock: Option<Epoch>,
    /// What there is to know of the bodies of a star system beside where
    /// they are, as last told, and both put together.
    heard: Option<Heard>,
    pub system: Option<Arc<Now>>,
    /// A star system should lead them and can't, for this reason. They are
    /// never sent round as written instead.
    pub(crate) lost: Option<String>,
    /// For the editor's Star system panel.
    pub(crate) report: Option<Box<Report>>,
}

/// Changes to one planet, from the `from`th on.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct News {
    pub body: String,
    pub from: usize,
    pub edits: Vec<Edit>,
}

/// What the game's own world tells those that follow it, each tick.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Told {
    /// The time all of them show the bodies at.
    pub epoch: Epoch,
    /// Where they are then, or why nobody knows. Left out while they go as
    /// their authors wrote, which every world can work out for itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sky: Option<Result<Samples, String>>,
    /// The masses, lights and pace of the star system that moves them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<Heard>,
    /// For the editor, now and then while it looks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<Box<Report>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub news: Vec<News>,
}

/// One planet in the scene.
#[derive(Clone)]
pub struct Live {
    /// The actor that stands it there.
    pub actor: String,
    pub body: String,
    pub stands: Stands,
    /// Whether its changes go into the run's save.
    pub saves: bool,
    /// As its author made it, and as it is with what was done since.
    pub authored: Arc<Planet>,
    pub edits: Edits,
    pub ground: Arc<Ground>,
    /// Its middle and its axes in the scene.
    pub frame: Frame,
}

impl Live {
    /// A point of the scene, from the planet's middle and in its axes.
    pub fn local(&self, point: Vec3) -> DVec3 {
        self.frame.local(point.as_dvec3())
    }

    /// And back. The scene counts in single precision.
    pub fn scene(&self, local: DVec3) -> Vec3 {
        self.frame.point(local).as_vec3()
    }

    /// Metres over the ground as grown, straight up from the middle.
    pub fn over(&self, local: DVec3) -> f64 {
        let far = local.length();
        if far < 1e-6 {
            return -self.ground.radius();
        }
        far - self.ground.radius() - self.ground.height(local / far)
    }
}

impl Planets {
    pub fn here(&self) -> impl Iterator<Item = &Live> {
        self.all.iter().filter(|p| p.stands == Stands::Here)
    }

    /// The planet the scene stands on.
    pub fn home(&self) -> Option<&Live> {
        self.here().next()
    }

    pub fn of_actor(&self, actor: &str) -> Option<&Live> {
        self.all.iter().find(|p| p.actor == actor)
    }

    /// The planet whose ground is nearest to a point, and how far down that
    /// is.
    pub fn nearest(&self, point: Vec3) -> Option<(&Live, f64)> {
        self.here()
            .map(|p| (p, p.over(p.local(point))))
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// Whether a planet of this scene says which way is down, in place of
    /// the scene's own gravity.
    pub fn rules(&self) -> bool {
        use blockloom_core::planet::kernel::doc::Pull;
        if self.led() {
            return self.here().next().is_some();
        }
        self.here().any(|p| p.authored.gravity.pull != Pull::None)
    }

    /// Whether a star system moves the bodies, or should.
    pub fn led(&self) -> bool {
        self.system.is_some() || self.lost.is_some()
    }

    /// What a planet pulls with: its mass in a star system, and what its
    /// author wrote without one.
    fn source(&self, live: &Live) -> Source {
        let body = (self.system.as_ref()).and_then(|s| Some(&s.bodies[s.index(&live.body)?]));
        Source {
            body: live.body.clone(),
            middle: live.frame.at,
            radius: live.ground.radius(),
            law: match body {
                Some(body) => blockloom_core::celestial::law(body.about.mass, body.about.radius),
                None => live.authored.gravity.clone(),
            },
            known: true,
        }
    }

    /// What a loose thing feels beside the pull of the ground's own body:
    /// the other bodies and the turning of the ground. Only while the sky
    /// goes at the same pace as people do.
    pub fn adrift(&self, point: Vec3, speed: Vec3) -> Vec3 {
        let found = || {
            let (now, home) = (self.system.as_ref()?, self.home()?);
            let pace = &now.pace;
            if pace.speed != 1 || pace.paused || !pace.stopped.is_empty() {
                return None;
            }
            let (point, speed) = (point.as_dvec3(), speed.as_dvec3());
            adrift(now, &home.body, &home.frame, point, speed)
        };
        found().map_or(Vec3::ZERO, |g| g.as_vec3())
    }

    /// What pulls at a point. None when the scene's own gravity holds.
    pub fn fall(&self, point: Vec3) -> Option<Fall> {
        if !self.rules() {
            return None;
        }
        // A planet that should be moving and has no place is no place to
        // fall to.
        if !self.sky.trouble().is_empty() {
            return Some(Fall::Unknown);
        }
        let sources: Vec<Source> = self.here().map(|p| self.source(p)).collect();
        Some(gravity::fall(&sources, point.as_dvec3()))
    }

    /// Up at a point: against the pull, or away from the nearest planet
    /// where nothing pulls.
    pub fn up(&self, point: Vec3) -> Option<Vec3> {
        if let Some(up) = self.fall(point)?.up() {
            return Some(up.as_vec3());
        }
        let (live, _) = self.nearest(point)?;
        (point.as_dvec3() - live.frame.at)
            .try_normalize()
            .map(|v| v.as_vec3())
    }

    /// The first ground along a ray of the scene.
    pub fn cast(&self, from: Vec3, way: Vec3, most: f64) -> Option<(&Live, Hit)> {
        let way = way.as_dvec3().try_normalize()?;
        self.here()
            .filter_map(|p| {
                let turned = p.frame.turn.inverse() * way;
                let hit = p.ground.cast(p.local(from), turned, most)?;
                Some((p, hit))
            })
            .min_by(|a, b| a.1.far.total_cmp(&b.1.far))
    }

    /// Which way the star is from the planet the scene stands on, in the
    /// scene. None when its author left the sun to the scene.
    pub fn star(&self) -> Option<Vec3> {
        let home = self.home()?;
        if let Some(now) = &self.system {
            let sample = self.sky.last(&home.body)?;
            let (_, _, way) = now.brightest(&sample.at)?;
            let way = home.frame.turn * (sample.turn.inverse() * way.try_normalize()?);
            return Some(way.as_vec3());
        }
        let motion = &home.authored.motion;
        if motion.day <= 0.0 && motion.year <= 0.0 {
            return None;
        }
        let way = star_from(self.sky.last(&home.body)?)?;
        Some((home.frame.turn * way).as_vec3())
    }

    /// Where a body is in the scene, as the sky was last taken.
    pub fn seen(&self, body: &str) -> Option<Frame> {
        let live = self.all.iter().find(|p| p.body == body)?;
        if live.stands == Stands::Here {
            return Some(live.frame);
        }
        self.seen_body(body)
    }

    /// The same for any body of the sky, in the scene's list or not.
    pub fn seen_body(&self, body: &str) -> Option<Frame> {
        let home = self.home()?;
        let way = self.sky.seen_from(&home.body, body, 1e15)?;
        Some(Frame {
            at: home.frame.point(way.at),
            turn: home.frame.turn * way.turn,
        })
    }

    /// Forgets where a body is, as when whatever moves it stops answering.
    #[cfg(test)]
    pub(crate) fn lose(&mut self, body: &str) {
        self.mover.bodies.insert(
            body.into(),
            Motion {
                year: 900.0,
                distance: f64::NAN,
                ..Motion::default()
            },
        );
        self.mover.generation += 1;
    }

    /// Lays changes over a planet. Ones it has are skipped, and one that
    /// leaves a gap is refused: the sender has to start from the beginning.
    pub fn take(&mut self, news: &News) -> Result<(), String> {
        let Some(live) = self.all.iter_mut().find(|p| p.body == news.body) else {
            return Err(format!("no planet {} in this scene", news.body));
        };
        let have = live.edits.all.len();
        if news.from > have {
            return Err(format!(
                "{} changes of {} are missing",
                news.from - have,
                news.body
            ));
        }
        let fresh = news.edits.get(have - news.from..).unwrap_or_default();
        if fresh.is_empty() {
            return Ok(());
        }
        let mut planet = (*live.ground.planet).clone();
        for edit in fresh {
            lay(&mut planet, edit);
            live.edits.all.push(edit.clone());
        }
        live.ground = Arc::new(live.ground.edited(Arc::new(planet)));
        self.revision += 1;
        Ok(())
    }

    /// Takes news from the game's own world, or keeps it for when its planet
    /// is made here.
    pub fn hear(&mut self, news: Vec<News>) {
        for news in news {
            if !self.all.iter().any(|p| p.body == news.body) {
                self.early.push(news);
            } else if let Err(why) = self.take(&news) {
                warn!("a change to a planet was left out: {why}");
            }
        }
    }

    /// What goes out with this tick.
    pub(crate) fn tell(&mut self) -> Option<Box<Told>> {
        let mut told = self.tell_sky()?;
        told.news = std::mem::take(&mut self.news);
        told.report = self.report.take();
        Some(Box::new(told))
    }

    /// The bodies' time, and where they are when only this world knows.
    pub(crate) fn tell_sky(&self) -> Option<Told> {
        let epoch = self.asked.filter(|_| !self.all.is_empty())?;
        let sky = match (&self.guide, self.sky.trouble()) {
            (None, why) if self.lost.is_some() => Some(Err(why.to_string())),
            (None, _) => None,
            (Some(_), "") => self.sky.samples().map(Ok),
            (Some(_), why) => Some(Err(why.to_string())),
        };
        Some(Told {
            epoch,
            sky,
            system: self.heard.clone(),
            report: None,
            news: Vec::new(),
        })
    }

    /// Has something else say where bodies are, or the authors again. Only
    /// the world with the authority asks it: the others are sent what it
    /// said.
    pub fn guided_by(&mut self, guide: Option<Arc<dyn Mover + Send + Sync>>) {
        self.guide = guide;
        self.sky = Sky::default();
        (self.clock, self.heard, self.system, self.lost) = Default::default();
    }

    /// Has a star system say where bodies are, by its own clock. The sky is
    /// taken at once.
    pub(crate) fn led_by(
        &mut self,
        system: Option<(Arc<dyn Mover + Send + Sync>, Epoch)>,
        heard: Option<Heard>,
    ) {
        if system.is_none() && self.guide.is_none() && self.lost.is_none() {
            return;
        }
        let Some((guide, epoch)) = system else {
            self.guided_by(None);
            return;
        };
        self.guided_by(Some(guide));
        self.goes_on(epoch, heard);
        self.at(epoch);
    }

    /// The system's clock went on.
    pub(crate) fn goes_on(&mut self, epoch: Epoch, heard: Option<Heard>) {
        (self.clock, self.heard) = (Some(epoch), heard);
    }

    /// Puts what was told of the bodies together with where they are, when
    /// both are of one run.
    fn join(&mut self) {
        let now = || {
            let (heard, samples) = (self.heard.as_ref()?, self.sky.samples()?);
            if !self.sky.trouble().is_empty() {
                return None;
            }
            Now::of(heard, samples.generation, &samples.bodies)
        };
        let now = now().map(Arc::new);
        // What was there last is still drawn, and pulls nobody.
        if now.is_some() || self.heard.is_none() {
            self.system = now;
        }
    }

    /// Takes whoever flies from this scene's ground to another's, as both
    /// bodies are now.
    pub(crate) fn crossing(&self, to: &str, there: Frame) -> Option<Crossing> {
        let home = self.home()?;
        let (a, b) = (self.sky.body(&home.body)?, self.sky.body(to)?);
        Crossing::new((a, home.frame), (b, there))
    }

    /// Takes a tick of the game's own world.
    pub(crate) fn follow(&mut self, told: Told) {
        self.told = Some(told.epoch);
        self.hear(told.news);
        if told.report.is_some() {
            self.report = told.report;
        }
        if let Some(sky) = told.sky {
            self.sent = true;
            (self.heard, self.lost) = (told.system, None);
            let taken = sky.map(|all| self.sky.receive(all));
            match taken {
                Ok(Ok(())) => {}
                // One that came late is left out; the newer one holds.
                Ok(Err(why)) => debug!("the planets' places stay as they were: {why}"),
                Err(why) => {
                    self.lost = (self.heard.is_none()).then(|| why.clone());
                    self.sky.lose(why);
                }
            }
            self.join();
        }
    }

    /// Everything that was done, for a world that comes in late.
    pub fn whole(&self) -> Vec<News> {
        (self.all.iter())
            .filter(|p| !p.edits.all.is_empty())
            .map(|p| News {
                body: p.body.clone(),
                from: 0,
                edits: p.edits.all.clone(),
            })
            .collect()
    }

    /// Takes the sky at a time. All of it or none.
    pub fn at(&mut self, epoch: Epoch) {
        if self.mover.bodies.is_empty() && self.guide.is_none() || self.sent {
            return;
        }
        self.asked = Some(epoch);
        if let Some(why) = &self.lost {
            self.sky.lose(why.clone());
            return;
        }
        let fine = self.sky.trouble().is_empty();
        let taken = match &self.guide {
            Some(guide) => self.sky.accept(&**guide, epoch),
            None => self.sky.accept(&self.mover, epoch),
        };
        if let Err(why) = taken
            && fine
        {
            warn!("the planets' places can't be told: {why}");
        }
        self.join();
    }
}

pub(crate) fn register_simulation(app: &mut App) {
    app.init_resource::<Planets>()
        .init_resource::<solid::Solid>()
        .init_resource::<outlook::Outlook>()
        .add_systems(Update, stand.after(crate::world::rebuild_world));
    solid::register(app);
    verbs::register(app);
    weight::register(app);
    system::register(app);
    cross::register(app);
    // A run's first step, and the first in another scene, knows where
    // everybody is before any block asks.
    app.add_systems(
        FixedUpdate,
        (system::ready, stand, tell_first)
            .chain()
            .after(crate::simulation::SimStep::Timestep)
            .before(crate::simulation::SimStep::Sample)
            .run_if(|engine: NonSend<Engine>| engine.authority)
            .in_set(crate::world::SimulationSet),
    );
    app.add_systems(
        FixedUpdate,
        tell.in_set(crate::simulation::SimStep::ClearEffects)
            .run_if(|engine: NonSend<Engine>| engine.authority),
    );
}

fn tell_first(
    planets: Res<Planets>,
    engine: NonSend<Engine>,
    mut told: Local<Option<(u64, bool)>>,
) {
    if *told != planets.made {
        *told = planets.made;
        tell(planets, engine);
    }
}

/// Leaves what blocks ask about planets where they look.
fn tell(planets: Res<Planets>, engine: NonSend<Engine>) {
    use blockloom_core::planet::sense::{Near, PlanetSense};
    use blockloom_core::sense;
    if !engine.running || planets.all.is_empty() {
        if sense::read(|s| !s.planets.here.is_empty()) {
            sense::publish_planets(Arc::default());
            sense::publish_system(Arc::default());
        }
        return;
    }
    let sun = planets.star().unwrap_or_else(|| {
        let world = &engine.project.world;
        Vec3::from(world.sky.sun_direction(world.lighting.light_direction)).normalize_or(Vec3::Y)
    });
    let seen = PlanetSense {
        here: (planets.here())
            .map(|p| Near {
                ground: p.ground.clone(),
                frame: p.frame,
                source: planets.source(p),
            })
            .collect(),
        rules: planets.rules(),
        known: planets.sky.trouble().is_empty(),
        sun: sun.as_dvec3().to_array(),
    };
    sense::publish_planets(Arc::new(seen));
    if planets.led() || sense::read(|s| s.system.now.is_some()) {
        let known = planets.sky.trouble().is_empty();
        sense::publish_system(Arc::new(blockloom_core::celestial::sense::SystemSense {
            now: planets.system.clone().filter(|_| known),
            trouble: planets.sky.trouble().to_string(),
            home: planets.home().map(|h| (h.body.clone(), h.frame)),
        }));
    }
}

pub(crate) fn register_drawing(app: &mut App) {
    air::register(app);
    draw::register(app);
    tool::register(app);
}

/// Where a planet's actor puts it. On the grid its corners are on, so they
/// land whole on single precision.
fn frame_of(at: &blockloom_core::project::Actor, radius: f64) -> Frame {
    let pose = at.placement();
    let turn = crate::world::transform_for(at).rotation;
    Frame {
        at: mesh::snap(Vec3::from(pose.position).as_dvec3(), mesh::grid(radius)),
        turn: DQuat::from_array(turn.to_array().map(f64::from)).normalize(),
    }
}

/// Makes the scene's planets from the document when that changed or a run
/// began or ended. A run keeps what was done while its author goes on.
pub fn stand(
    mut engine: NonSendMut<Engine>,
    following: Option<Res<crate::server::Following>>,
    mut planets: ResMut<Planets>,
) {
    let made = Some((engine.document, engine.running));
    if planets.made == made {
        return;
    }
    let ran = planets.made.is_some_and(|(_, running)| running);
    planets.made = made;
    if ran && engine.authority {
        verbs::save(&mut planets, &mut engine);
    }
    let engine = &*engine;
    if ran && !engine.running {
        planets.early.clear();
        (planets.told, planets.sent) = (None, false);
        planets.report = None;
    }
    let wanted: Vec<(&blockloom_core::project::Actor, &PlanetSpec)> =
        if engine.project.world.mode.is_3d() {
            blockloom_core::planet::in_scene(engine.project.active_scene()).collect()
        } else {
            Vec::new()
        };
    if wanted.is_empty() && planets.all.is_empty() {
        return;
    }
    let mut was: BTreeMap<String, Live> = (std::mem::take(&mut planets.all).into_iter())
        .map(|p| (p.body.clone(), p))
        .collect();
    let mut all = Vec::new();
    for (actor, spec) in wanted {
        let Some(planet) = blockloom_core::planet::find(&engine.project, &spec.body) else {
            continue;
        };
        if let Some(why) = blockloom_core::planet::kernel::check::stops(planet) {
            warn!("{} can't be shown: {why}", planet.name);
            continue;
        }
        let old = was.remove(&spec.body);
        // The game's own world may have said what was changed while this one
        // was still loading.
        let goes_on = ran == engine.running || (following.is_some() && engine.running);
        let edits = match &old {
            Some(old) if goes_on => old.edits.clone(),
            // A client gets them from its server, in order.
            _ if engine.running && following.is_none() && spec.saves => {
                let saved = engine.save_data.planets.get(&spec.body);
                saved.cloned().unwrap_or_default()
            }
            _ => Edits::default(),
        };
        let (shaped, lost) = edits.over(planet);
        if lost > 0 {
            warn!(
                "{lost} changes to {} were in a dig site that is gone",
                planet.name
            );
        }
        let ground = match &old {
            Some(old) if *old.ground.planet == shaped => old.ground.clone(),
            Some(old) => Arc::new(old.ground.edited(Arc::new(shaped))),
            None => Arc::new(Ground::new(Arc::new(shaped))),
        };
        all.push(Live {
            actor: actor.id.clone(),
            body: spec.body.clone(),
            stands: spec.stands,
            saves: spec.saves,
            frame: frame_of(actor, planet.radius),
            authored: Arc::new(planet.clone()),
            edits,
            ground,
        });
    }
    // Each body the scene shows moves as its author wrote.
    let moving: BTreeMap<String, Motion> = (all.iter())
        .map(|p| (p.body.clone(), p.authored.motion.clone()))
        .collect();
    if planets.mover.bodies != moving || !ran || !engine.running {
        planets.mover = Turning {
            generation: planets.mover.generation + 1,
            bodies: moving,
        };
        planets.sky = Sky::default();
        let start = planets.clock.unwrap_or(Epoch::new(0, rate(engine)));
        let epoch = planets.told.unwrap_or(start);
        planets.at(epoch);
    }
    planets.all = all;
    // Whoever follows this world starts with all that was done before.
    planets.news = if engine.running && engine.authority {
        planets.whole()
    } else {
        Vec::new()
    };
    planets.revision += 1;
    let early = std::mem::take(&mut planets.early);
    planets.hear(early);
}

fn rate(engine: &Engine) -> u32 {
    (engine.project.world.fixed_rate.round() as u32).max(1)
}

/// The next fixed tick's sky, once for everything that step reads it.
pub(crate) fn turn(engine: NonSend<Engine>, mut planets: ResMut<Planets>) {
    if !engine.running || engine.paused || planets.all.is_empty() {
        return;
    }
    // A world that follows another has that one's time, never its own.
    let ticks = Epoch::new(engine.contact_ticks as i64, rate(&engine));
    let own = planets.clock.unwrap_or(ticks);
    let epoch = if engine.authority {
        own
    } else {
        planets.told.unwrap_or(own)
    };
    if planets.sky.epoch() != Some(epoch) {
        planets.at(epoch);
    }
}

/// Puts a place in the scene as the system counts it, for whoever works in
/// the system's own axes.
pub fn place_in_system(planets: &Planets, point: Vec3) -> Option<Place> {
    let home = planets.home()?;
    let sample = planets.sky.body(&home.body)?;
    sample.at.offset(sample.turn * home.local(point))
}
