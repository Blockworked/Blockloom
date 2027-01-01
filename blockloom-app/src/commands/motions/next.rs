//! When quite different settings match alike: what they do once something new
//! happens to the prop, and the least somebody has to record to tell them
//! apart.

use super::{Case, Follows, Load, Origin, Player, Recipe, Set, Stage, Start, fields, play, round};
use blockloom_core::physics::watch::{Push, Start as Go, Test};
use blockloom_motion::report::Match;
use blockloom_motion::suggest;

/// Works both out for a match that is open.
pub(super) fn apart(
    set: &Set,
    player: &mut Player,
    mass: f64,
    out: &mut Match,
) -> Result<(), String> {
    let found = &out.found;
    let all = found.candidates.iter().enumerate();
    let (ids, recipes): (Vec<String>, Vec<Recipe>) = all
        .filter(|(n, c)| *n == found.pick || c.from == Origin::Other)
        .filter(|(_, c)| c.bears() && c.check.iter().all(|h| h.bears()))
        .map(|(_, c)| (c.id.clone(), c.recipe.clone()))
        .unzip();
    let Some(first) = set.learn.first() else {
        return Ok(());
    };
    let follows = set.motion.follows;
    let asks = proposals(set, mass);
    let mut game = set.game(player, &[]);
    game.tests = asks.iter().map(|ask| test(ask, first)).collect();
    out.ask = suggest::best(
        &asks,
        &recipes,
        follows,
        (first.near, first.rate),
        &mut game,
    )?;

    if recipes.len() > 1 {
        let (what, by) = push(set, mass);
        game.tests = vec![Test {
            start: Some(Go {
                push: Some(by),
                // A fall that was pushed still begins where falls begin.
                height: (follows == Follows::Height).then_some(first.start as f32),
                ..Go::default()
            }),
            ticks: (2.0 * first.rate) as u32,
            ..Test::default()
        }];
        let runs = game.play(&recipes)?;
        let runs: Vec<_> = runs.into_iter().filter_map(|mut r| r.pop()).collect();
        if runs.iter().all(|r| r.trouble.is_none()) {
            out.probe = Some(suggest::probe(&what, &ids, &runs, follows, first.rate));
        }
    }
    Ok(())
}

fn test(ask: &suggest::Ask, like: &Case) -> Test {
    play::test(&Case {
        start: ask.start.at.unwrap_or_default(),
        speed: ask.start.speed,
        load: ask.load,
        last: (ask.seconds * like.rate).round() as u32,
        ..like.clone()
    })
}

/// Where on the prop something can hang: past its middle from what holds it.
fn below(set: &Set) -> [f64; 3] {
    let own = fields::actor(&set.project, &set.motion.prop).ok();
    let anchor = own.and_then(|a| {
        let mut all = a.components.constraints();
        all.find(|c| c.enabled).map(|c| c.anchor)
    });
    anchor
        .unwrap_or_default()
        .map(|v| round(f64::from(-v) * 0.75) + 0.0)
}

/// Something round that is near a number.
fn handy(near: f64) -> f64 {
    let all = [0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0];
    let least = |a: &f64, b: &f64| (a / near).ln().abs().total_cmp(&(b / near).ln().abs());
    all.into_iter().min_by(least).unwrap_or(1.0)
}

/// A push like one a player could give it.
fn push(set: &Set, mass: f64) -> (String, Push) {
    let (at, by) = match set.motion.follows {
        Follows::Turn => (below(set), handy(mass)),
        Follows::Spring => ([0.0; 3], handy(mass)),
        Follows::Height | Follows::Slide => ([0.0; 3], handy(3.0 * mass)),
    };
    let what = format!("A push of {by} newton seconds");
    let at = at.map(|v| v as f32);
    (what, Push { by: by as f32, at })
}

/// Trials somebody could do that may tell recipes apart.
fn proposals(set: &Set, mass: f64) -> Vec<suggest::Ask> {
    let learn = &set.learn;
    let far = learn.iter().map(|c| c.start.abs()).fold(0.0, f64::max);
    let fast = learn.iter().map(|c| c.speed.abs()).fold(0.0, f64::max);
    let seconds = learn.iter().map(|c| f64::from(c.last) / c.rate);
    let seconds = (seconds.fold(1.0, f64::max) * 10.0).round() / 10.0;
    let flat = super::where_to(&set.project, &set.motion.prop).flat;
    let follows = set.motion.follows;
    let unit = follows.unit(flat);
    let ask = |what: String, at: f64, speed: f64, load, seconds| suggest::Ask {
        what,
        start: Start {
            at: Some(at),
            speed,
        },
        load,
        seconds,
        gap: 0.0,
    };
    let weight = handy(mass);
    match follows {
        Follows::Turn => {
            let spot = below(set);
            let turn = far.clamp(10.0, 60.0).round();
            let wide = (turn * 1.5).min(80.0).round();
            vec![
                ask(
                    format!("Let it go from {wide} degrees"),
                    wide,
                    0.0,
                    None,
                    seconds,
                ),
                ask(
                    format!(
                        "Hang {weight} kg on it at {}, {}, {} from its middle and let it go from {turn} degrees",
                        spot[0], spot[1], spot[2]
                    ),
                    turn,
                    0.0,
                    Some(Load {
                        mass: weight,
                        at: spot,
                    }),
                    seconds,
                ),
            ]
        }
        Follows::Spring => {
            let out = round(far.max(super::usual_near(follows, flat) * 3.0));
            vec![
                ask(
                    format!("Pull it out {} {unit} and let it go", round(out * 1.5)),
                    out * 1.5,
                    0.0,
                    None,
                    seconds,
                ),
                ask(
                    format!("Put {weight} kg on it, pull it out {out} {unit} and let it go"),
                    out,
                    0.0,
                    Some(Load {
                        mass: weight,
                        at: [0.0; 3],
                    }),
                    seconds,
                ),
            ]
        }
        Follows::Slide => {
            let fast = round(fast.max(super::usual_near(follows, flat) * 30.0));
            let long = seconds.max(2.0) * 2.0;
            vec![
                ask(
                    format!("Push it off at {fast} {unit} a second again, until it lies still"),
                    0.0,
                    fast,
                    None,
                    long,
                ),
                ask(
                    format!(
                        "Push it off twice as fast, at {} {unit} a second",
                        round(fast * 2.0)
                    ),
                    0.0,
                    fast * 2.0,
                    None,
                    long,
                ),
            ]
        }
        Follows::Height => {
            let high = round(far * 1.5);
            let long = seconds.max(2.0) * 2.0;
            vec![
                ask(
                    format!("Drop it from {} {unit} again, for longer", round(far)),
                    far,
                    0.0,
                    None,
                    long,
                ),
                ask(format!("Drop it from {high} {unit}"), high, 0.0, None, long),
            ]
        }
    }
}
