//! Changes to what an author wrote down. Each makes a new system and leaves
//! the old one as it was, so an editor can turn one down or take it back.

use crate::doc::{Body, Orbit, Phase, Post, Region, Row, Start, System};
use crate::{check, orbit};
use glam::DVec3;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Most phases a life has, and rows a phase has.
const MOST: usize = 64;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", deny_unknown_fields)]
pub enum Edit {
    /// Writes one thing. `at` names it with dots, as in
    /// `bodies.star-1.star.power`; something in a list goes by its id, or
    /// its place counted from 0. Nothing takes away what may be missing.
    Set {
        at: String,
        to: Value,
    },
    /// Puts a body in. An id of its own is for a body with a planet's
    /// ground; without one it gets a new one.
    Body {
        body: Box<Body>,
    },
    Post {
        post: Post,
    },
    Region {
        region: Region,
    },
    /// Writes where an orbit puts a body and how fast, in place of the
    /// orbit, or the other way round an orbit `around` another body.
    Free {
        body: String,
    },
    Bind {
        body: String,
        around: String,
    },
    /// Puts another phase after the last one of a star's life.
    Phase {
        body: String,
    },
    Remove {
        at: String,
    },
}

fn id_of(value: &Value) -> Option<&str> {
    value["id"].as_str().or_else(|| value["region"].as_str())
}

/// What `at` names, and the last word of it.
fn reach<'a, 'b>(root: &'a mut Value, at: &'b str) -> Result<(&'a mut Value, &'b str), String> {
    let missing = || format!("There is no {at} in this star system: look at it again");
    let (way, last) = at.rsplit_once('.').unwrap_or(("", at));
    let mut here = root;
    for word in way.split('.').filter(|w| !w.is_empty()) {
        here = match here {
            Value::Array(all) => {
                let k = place(all, word).ok_or_else(missing)?;
                &mut all[k]
            }
            Value::Object(all) => all.get_mut(word).ok_or_else(missing)?,
            _ => return Err(missing()),
        };
    }
    Ok((here, last))
}

fn place(all: &[Value], word: &str) -> Option<usize> {
    let named = all.iter().position(|v| id_of(v) == Some(word));
    named.or_else(|| word.parse().ok().filter(|k| *k < all.len()))
}

/// A name none of the others has.
fn name_for<'a>(wish: &str, taken: impl Iterator<Item = &'a str> + Clone) -> String {
    let wish = if wish.trim().is_empty() {
        "Body"
    } else {
        wish.trim()
    };
    let free = |name: &str| !taken.clone().any(|t| t.eq_ignore_ascii_case(name));
    if free(wish) {
        return wish.into();
    }
    (2..)
        .map(|k| format!("{wish} {k}"))
        .find(|n| free(n))
        .expect("numbers don't run out")
}

/// The system after one change, and the id of what came in.
pub fn edit(system: &System, edit: &Edit) -> Result<(System, String), String> {
    let mut next = system.clone();
    let mut made = String::new();
    match edit {
        Edit::Set { at, to } => {
            if at.ends_with(".id") || matches!(at.as_str(), "format" | "made") {
                return Err(format!("{at} can't be changed: it says which one this is"));
            }
            let mut whole = serde_json::to_value(system).map_err(|e| e.to_string())?;
            let (here, last) = reach(&mut whole, at)?;
            match here {
                Value::Object(all) => {
                    if to.is_null() {
                        all.remove(last);
                    } else {
                        all.insert(last.into(), to.clone());
                    }
                }
                Value::Array(all) => {
                    let k = place(all, last)
                        .ok_or_else(|| format!("There is no {at} in this star system"))?;
                    all[k] = to.clone();
                }
                _ => return Err(format!("There is no {at} in this star system")),
            }
            next = serde_json::from_value(whole).map_err(|e| format!("{at}: {e}"))?;
        }
        Edit::Body { body } => {
            let mut body = (**body).clone();
            if body.id.is_empty() {
                body.id = next.new_id(if body.star.is_some() { "star" } else { "body" });
            } else if next.body(&body.id).is_some() {
                return Err(format!("{} is in the star system already", body.name));
            }
            body.name = name_for(&body.name, system.bodies.iter().map(|b| b.name.as_str()));
            made = body.id.clone();
            next.bodies.push(body);
        }
        Edit::Post { post } => {
            let mut post = post.clone();
            post.id = next.new_id("post");
            post.name = name_for(&post.name, system.posts.iter().map(|p| p.name.as_str()));
            made = post.id.clone();
            next.posts.push(post);
        }
        Edit::Region { region } => {
            if next.regions.iter().any(|r| r.region == region.region) {
                return Err("That living region gets its light from here already".into());
            }
            made = region.region.clone();
            next.regions.push(region.clone());
        }
        Edit::Free { body } => {
            let k = which(system, body)?;
            let Start::Orbit(orbit) = &system.bodies[k].start else {
                return Err(format!("{} goes round nothing", system.bodies[k].name));
            };
            let other = which(system, &orbit.around)?;
            let speed = |front: &crate::path::Front, k: usize| {
                DVec3::from_slice(&front.speed[k * 3..k * 3 + 3])
            };
            // The rest keeps its orbits, without this one's weight in them.
            // So it is the way from what it went round that stays.
            let was = orbit::begin(system)?;
            let way = was.places[k].rounded() - was.places[other].rounded();
            let going = speed(&was, k) - speed(&was, other);
            let placed = |at: DVec3, velocity: DVec3| Start::Placed {
                at: at.to_array(),
                velocity: velocity.to_array(),
            };
            next.bodies[k].start = placed(way, going);
            next.centered = false;
            let now = orbit::begin(&next)?;
            next.centered = system.centered;
            next.bodies[k].start = placed(
                now.places[other].rounded() + way,
                speed(&now, other) + going,
            );
        }
        Edit::Bind { body, around } => {
            let k = which(system, body)?;
            if body == around {
                return Err("A body can't go round itself: pick another".into());
            }
            which(system, around)?;
            let front = orbit::begin(system)?;
            let other = which(system, around)?;
            let far = (front.places[k].rounded() - front.places[other].rounded()).length();
            let old = match &system.bodies[k].start {
                Start::Orbit(orbit) => orbit.clone(),
                Start::Placed { .. } => Orbit {
                    size: far.max(1.0),
                    ..Orbit::default()
                },
            };
            next.bodies[k].start = Start::Orbit(Orbit {
                around: around.clone(),
                ..old
            });
        }
        Edit::Phase { body } => {
            let k = which(system, body)?;
            let radius = system.bodies[k].radius;
            let star = (next.bodies[k].star.as_mut()).ok_or("Only a star has phases")?;
            let (power, heat) = (star.power, star.heat);
            let life = star.life.get_or_insert_with(|| crate::doc::Life {
                stays: true,
                ..crate::doc::Life::default()
            });
            if life.phases.len() >= MOST {
                return Err(format!("A star has up to {MOST} phases: take one out"));
            }
            let last = (life.phases.last()).and_then(|p| p.rows.last()).copied();
            let from = last.unwrap_or(Row {
                age: 0.0,
                power,
                radius,
                heat,
            });
            life.phases.push(Phase {
                name: format!("Phase {}", life.phases.len() + 1),
                rows: vec![
                    from,
                    Row {
                        age: from.age + 1000.0,
                        ..from
                    },
                ],
            });
        }
        Edit::Remove { at } => {
            if let Some(id) = at.strip_prefix("bodies.")
                && !id.contains('.')
            {
                let moons = (system.bodies.iter())
                    .filter(|b| matches!(&b.start, Start::Orbit(o) if o.around == id))
                    .map(|b| b.name.as_str());
                let posts = (system.posts.iter())
                    .filter(|p| p.body == id)
                    .map(|p| p.name.as_str());
                let mut first = Vec::new();
                for (names, what) in [
                    (moons.collect::<Vec<_>>(), "have something else to go round"),
                    (posts.collect(), "be taken out"),
                ] {
                    if !names.is_empty() {
                        first.push(format!("{} has to {what}", names.join(" and ")));
                    }
                }
                if !first.is_empty() {
                    return Err(format!("It can't go yet: first {}", first.join(", and ")));
                }
            }
            if let Some(id) = at.strip_prefix("posts.") {
                let count = system.regions.iter().filter(|r| r.post == id).count();
                if count > 0 {
                    return Err(format!(
                        "It can't go yet: {count} living {} light from it. Give them another post, or take them out",
                        if count == 1 {
                            "region gets its"
                        } else {
                            "regions get their"
                        }
                    ));
                }
            }
            let mut whole = serde_json::to_value(system).map_err(|e| e.to_string())?;
            let (here, last) = reach(&mut whole, at)?;
            let gone = match here {
                Value::Array(all) => place(all, last).map(|k| all.remove(k)),
                Value::Object(all) => all.remove(last),
                _ => None,
            };
            gone.ok_or_else(|| format!("There is no {at} in this star system"))?;
            next = serde_json::from_value(whole).map_err(|e| format!("{at}: {e}"))?;
        }
    }
    // A number that can't be read back is caught here and not in a file.
    for trouble in check::check(&next) {
        if trouble.stops && !check::check(system).contains(&trouble) {
            return Err(trouble.say);
        }
    }
    Ok((next, made))
}

fn which(system: &System, body: &str) -> Result<usize, String> {
    (system.bodies.iter())
        .position(|b| b.id == body)
        .ok_or_else(|| format!("There is no body {body} in this star system: pick another"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::starter::{Ground, around};
    use serde_json::json;

    fn system() -> System {
        around(&[
            Ground {
                body: "home".into(),
                name: "Home".into(),
                radius: 2000.0,
                surface: 9.81,
                day: 1200.0,
                lean: 10.0,
            },
            Ground {
                body: "moon".into(),
                name: "Moon".into(),
                radius: 600.0,
                surface: 4.0,
                day: 0.0,
                lean: 0.0,
            },
        ])
    }

    fn set(system: &System, at: &str, to: Value) -> Result<System, String> {
        let change = Edit::Set { at: at.into(), to };
        edit(system, &change).map(|(s, _)| s)
    }

    #[test]
    fn one_thing_is_written_and_everything_else_stays() {
        let old = system();
        let new = set(&old, "bodies.moon.start.orbit.size", json!(12_000.0)).unwrap();
        let Start::Orbit(orbit) = &new.body("moon").unwrap().start else {
            panic!()
        };
        assert_eq!(orbit.size, 12_000.0);
        let back = set(&new, "bodies.moon.start.orbit.size", json!(10_920.0)).unwrap();
        assert_eq!(back, old);
        // What may be missing comes with its usual numbers and goes again.
        let tides = set(&old, "bodies.moon.tide", json!({})).unwrap();
        assert!(tides.body("moon").unwrap().tide.is_some());
        assert_eq!(set(&tides, "bodies.moon.tide", Value::Null).unwrap(), old);
    }

    #[test]
    fn nonsense_is_turned_down() {
        let old = system();
        for (at, to) in [
            ("bodies.moon.mass", json!(-4.0)),
            ("bodies.moon.mass", json!("heavy")),
            ("bodies.moon.start.orbit.stretch", json!(1.0)),
            ("bodies.moon.start.orbit.around", json!("moon")),
            ("bodies.moon.size", json!(1.0)),
            ("bodies.nobody.mass", json!(1.0)),
            ("bodies.moon.id", json!("other")),
            ("format", json!(2)),
            ("beat", json!(0.0)),
        ] {
            assert!(set(&old, at, to.clone()).is_err(), "{at} {to}");
        }
    }

    #[test]
    fn a_body_let_go_of_its_orbit_starts_at_the_same_place() {
        let old = system();
        let (free, _) = edit(
            &old,
            &Edit::Free {
                body: "moon".into(),
            },
        )
        .unwrap();
        // From its planet, whose own orbit has lost the moon's weight.
        let from = |system: &System| {
            let front = orbit::begin(system).unwrap();
            let speed = |k: usize| DVec3::from_slice(&front.speed[k * 3..k * 3 + 3]);
            let way = front.places[2].rounded() - front.places[1].rounded();
            (way, speed(2) - speed(1))
        };
        let (a, b) = (from(&old), from(&free));
        assert!((a.0 - b.0).length() < 1e-3, "{}", (a.0 - b.0).length());
        assert!((a.1 - b.1).length() < 1e-9, "{}", (a.1 - b.1).length());
        assert!(
            edit(
                &free,
                &Edit::Free {
                    body: "moon".into()
                }
            )
            .is_err()
        );
        let bind = Edit::Bind {
            body: "moon".into(),
            around: "home".into(),
        };
        let (bound, _) = edit(&free, &bind).unwrap();
        let Start::Orbit(orbit) = &bound.body("moon").unwrap().start else {
            panic!()
        };
        assert!((orbit.size - 10_920.0).abs() < 1.0, "{}", orbit.size);
    }

    #[test]
    fn what_others_lean_on_stays() {
        let old = system();
        let remove = |at: &str| edit(&old, &Edit::Remove { at: at.into() });
        // Everything that is in the way is said at once.
        let why = remove("bodies.home").unwrap_err();
        assert!(
            why.contains("Moon has to") && why.contains("be taken out"),
            "{why}"
        );
        // And who goes round in a ring, by name.
        let why = set(&old, "bodies.home.start.orbit.around", json!("moon")).unwrap_err();
        assert!(
            why.contains("Home, Moon") || why.contains("Moon, Home"),
            "{why}"
        );
        assert!(remove("posts.post-2").is_ok());
        let (gone, _) = remove("bodies.moon").unwrap();
        assert_eq!(gone.bodies.len(), 2);
        // An id is never given out again.
        let post = Edit::Post {
            post: Post {
                body: "home".into(),
                ..Post::default()
            },
        };
        let (more, id) = edit(&remove("posts.post-2").unwrap().0, &post).unwrap();
        assert_eq!((id.as_str(), more.posts.len()), ("post-3", 1));
    }
}
