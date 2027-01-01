//! Changes to a planet: in Studio, where they go into its file, and while
//! playing, where they are kept beside it.

use crate::doc::{Act, Dig, Feature, Planet, Site, Stroke};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One change an author makes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Change {
    /// A field by its name in the file, `land.mountainHeight`. Features and
    /// sites go by id: `features.f3.height`.
    Set {
        at: String,
        to: Value,
    },
    Feature {
        feature: Feature,
    },
    Site {
        site: Site,
    },
    /// A feature, site or stroke, by id.
    Remove {
        id: String,
    },
    Stroke {
        act: Act,
        size: f64,
        amount: f64,
        along: Vec<[f64; 3]>,
    },
    Dig {
        site: String,
        #[serde(default)]
        fill: bool,
        from: [f64; 3],
        to: [f64; 3],
        size: f64,
    },
}

/// The planet with `change` made, and the id of what it made. The planet is
/// left alone when it can't be.
pub fn change(planet: &Planet, change: Change) -> Result<(Planet, String), String> {
    let mut next = planet.clone();
    let mut made = String::new();
    match change {
        Change::Set { at, to } => next = set(planet, &at, to)?,
        Change::Feature { mut feature } => {
            feature.id = format!("f{}", number(&mut next));
            made.clone_from(&feature.id);
            next.features.push(feature);
        }
        Change::Site { mut site } => {
            site.id = format!("s{}", number(&mut next));
            made.clone_from(&site.id);
            next.sites.push(site);
        }
        Change::Remove { id } => {
            let before = (next.features.len(), next.sites.len(), next.strokes.len());
            next.features.retain(|f| f.id != id);
            next.sites.retain(|s| s.id != id);
            next.strokes.retain(|s| s.id.to_string() != id);
            if before == (next.features.len(), next.sites.len(), next.strokes.len()) {
                return Err(format!("There is nothing called {id} on this planet"));
            }
        }
        Change::Stroke {
            act,
            size,
            amount,
            along,
        } => {
            let id = number(&mut next);
            made = id.to_string();
            next.strokes.push(Stroke {
                id,
                act,
                size,
                amount,
                along,
            });
        }
        Change::Dig {
            site,
            fill,
            from,
            to,
            size,
        } => {
            let id = number(&mut next);
            made = id.to_string();
            let site = (next.sites.iter_mut().find(|s| s.id == site))
                .ok_or_else(|| format!("There is no dig site called {site}"))?;
            site.digs.push(Dig {
                id,
                fill,
                from,
                to,
                size,
            });
        }
    }
    match crate::check::stops(&next) {
        // One that was broken before may be mended a step at a time.
        Some(why) if crate::check::stops(planet).is_none() => Err(why),
        _ => Ok((next, made)),
    }
}

fn number(planet: &mut Planet) -> u64 {
    planet.made += 1;
    planet.made
}

fn set(planet: &Planet, at: &str, to: Value) -> Result<Planet, String> {
    let wrong = || format!("A planet has no {at}");
    if matches!(at, "format" | "body" | "made") {
        return Err(format!("{at} can't be changed"));
    }
    let mut all = serde_json::to_value(planet).map_err(|e| e.to_string())?;
    let mut here = &mut all;
    let names: Vec<&str> = at.split('.').collect();
    let (last, way) = names.split_last().ok_or_else(wrong)?;
    for name in way {
        here = match here {
            Value::Array(list) => list
                .iter_mut()
                .find(|v| v.get("id").and_then(Value::as_str) == Some(name))
                .ok_or_else(wrong)?,
            Value::Object(map) => map.get_mut(*name).ok_or_else(wrong)?,
            _ => return Err(wrong()),
        };
    }
    let Value::Object(map) = here else {
        return Err(wrong());
    };
    if *last == "id" {
        return Err("An id stays as it is".into());
    }
    let here = map.get(*last);
    // Left out of the file while there is none: a sea can be given back.
    let whole = way.is_empty() && matches!(*last, "sea" | "air" | "clouds");
    if here.is_none() && !whole {
        return Err(wrong());
    }
    map.insert((*last).to_string(), to);
    serde_json::from_value(all).map_err(|e| format!("{at} can't be that: {e}"))
}

/// One change made while playing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "camelCase")]
pub enum Edit {
    Stroke(Stroke),
    Dig { site: String, dig: Dig },
}

/// What was changed on one planet while playing, oldest first. It is laid
/// over the author's planet, which stays as it is.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Edits {
    pub all: Vec<Edit>,
}

/// Most changes kept for one planet.
pub const MOST_EDITS: usize = 4096;

impl Edits {
    /// The number the next change gets: over all the author's and all before.
    pub fn next(&self, planet: &Planet) -> u64 {
        planet.made + 1 + self.all.len() as u64
    }

    /// The author's planet with all of it. Changes in a site that is gone
    /// are left out, and how many is told.
    pub fn over(&self, planet: &Planet) -> (Planet, usize) {
        let mut next = planet.clone();
        let mut lost = 0;
        for edit in &self.all {
            lost += usize::from(!lay(&mut next, edit));
        }
        (next, lost)
    }
}

/// Lays one change over a planet. False when its site is gone.
pub fn lay(planet: &mut Planet, edit: &Edit) -> bool {
    // Its own numbers go on from the author's, which may have moved on since.
    planet.made += 1;
    let id = planet.made;
    match edit {
        Edit::Stroke(stroke) => planet.strokes.push(Stroke {
            id,
            ..stroke.clone()
        }),
        Edit::Dig { site, dig } => {
            let Some(site) = planet.sites.iter_mut().find(|s| s.id == *site) else {
                return false;
            };
            site.digs.push(Dig { id, ..*dig });
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Kind;
    use serde_json::json;

    fn planet() -> Planet {
        let mut planet = Planet {
            body: "b".into(),
            ..Planet::default()
        };
        planet.land.mountain_height = 0.0;
        planet
    }

    fn set_to(planet: &Planet, at: &str, to: Value) -> Result<Planet, String> {
        change(planet, Change::Set { at: at.into(), to }).map(|p| p.0)
    }

    #[test]
    fn a_field_is_set_by_name_and_nonsense_is_refused() {
        let planet = planet();
        let next = set_to(&planet, "land.hillHeight", json!(30)).unwrap();
        assert_eq!(next.land.hill_height, 30.0);
        let dry = set_to(&planet, "sea", Value::Null).unwrap();
        assert!(dry.sea.is_none());
        let wet = set_to(&dry, "sea", json!({})).unwrap();
        assert!(wet.sea.is_some());
        for (at, to) in [
            ("land.nothing", json!(1)),
            ("nothing.at.all", json!(1)),
            ("radius", json!("big")),
            ("radius", json!(-5)),
            ("body", json!("other")),
            ("format", json!(9)),
            ("", json!(1)),
        ] {
            assert!(set_to(&planet, at, to).is_err(), "{at}");
        }
    }

    #[test]
    fn a_feature_keeps_its_id_and_no_id_comes_twice() {
        let add = |p: &Planet, name: &str| {
            let feature = Feature {
                name: name.into(),
                kind: Kind::Island,
                ..Feature::default()
            };
            change(p, Change::Feature { feature }).unwrap()
        };
        let (one, a) = add(&planet(), "One");
        let (two, b) = add(&one, "Two");
        let gone = change(&two, Change::Remove { id: b.clone() }).unwrap().0;
        let (three, c) = add(&gone, "Three");
        assert!(a != b && b != c && a != c);
        let next = set_to(&three, &format!("features.{a}.height"), json!(44)).unwrap();
        assert_eq!(next.features[0].height, 44.0);
        assert_eq!(next.features[0].id, a);
        assert!(set_to(&next, &format!("features.{a}.id"), json!("x")).is_err());
        assert!(change(&next, Change::Remove { id: b }).is_err());
    }

    #[test]
    fn a_planet_can_be_mended_a_step_at_a_time() {
        let mut broken = planet();
        broken.radius = 1.0;
        broken.cell = 900.0;
        let half = set_to(&broken, "radius", json!(2000)).unwrap();
        let whole = set_to(&half, "cell", json!(1)).unwrap();
        assert!(crate::check::stops(&whole).is_none());
    }

    #[test]
    fn what_was_done_in_play_goes_over_an_author_who_went_on() {
        let site = Site {
            at: [10.0, 10.0],
            ..Site::default()
        };
        let (planet, id) = change(&planet(), Change::Site { site }).unwrap();
        let dig = Dig {
            id: 0,
            fill: false,
            from: [0.0; 3],
            to: [0.0; 3],
            size: 3.0,
        };
        let edits = Edits {
            all: vec![
                Edit::Dig {
                    site: id.clone(),
                    dig,
                },
                Edit::Stroke(Stroke {
                    id: 0,
                    act: Act::Raise,
                    size: 20.0,
                    amount: 2.0,
                    along: vec![[0.0, 1.0, 0.0]],
                }),
            ],
        };
        let text = serde_json::to_string(&edits).unwrap();
        assert_eq!(serde_json::from_str::<Edits>(&text).unwrap(), edits);
        let (over, lost) = edits.over(&planet);
        assert_eq!(
            (over.strokes.len(), over.sites[0].digs.len(), lost),
            (1, 1, 0)
        );
        assert!(crate::check::stops(&over).is_none());
        // The author digs there too, then takes the site away.
        let (later, _) = change(
            &planet,
            Change::Dig {
                site: id.clone(),
                fill: false,
                from: [4.0, 0.0, 0.0],
                to: [4.0, 0.0, 0.0],
                size: 2.0,
            },
        )
        .unwrap();
        let (over, _) = edits.over(&later);
        assert_eq!(over.sites[0].digs.len(), 2);
        assert!(crate::check::stops(&over).is_none());
        let gone = change(&later, Change::Remove { id }).unwrap().0;
        assert_eq!(edits.over(&gone).1, 1);
    }
}
