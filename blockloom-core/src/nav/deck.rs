//! Who is getting on, riding and getting off one moving deck. The [`Board`]
//! only keeps order: a place is taken when someone is let on and given up
//! when physics shows them clear of the deck, never because time passed or
//! because they meant to go.

use std::collections::{BTreeMap, BTreeSet};

/// Where someone's ride stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ride {
    /// In line at its stop, this many before it.
    Waiting(usize),
    /// Let on: it walks to its place.
    Boarding,
    Aboard,
    Leaving,
    /// Over: it stands clear of the deck.
    Off,
}

/// Someone with a ride to make, as physics left them this tick.
#[derive(Debug, Clone, PartialEq)]
pub struct Rider<'a> {
    pub id: &'a str,
    /// The stop it gets on at. `None` for one already aboard.
    pub from: Option<&'a str>,
    pub to: &'a str,
    /// The deck holds it up.
    pub on: bool,
    /// It has reached its place on the deck.
    pub settled: bool,
    /// No part of it is over the deck.
    pub clear: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct Place {
    ride: Ride,
    from: Option<String>,
    to: String,
    ticket: u64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Board {
    places: BTreeMap<String, Place>,
    tickets: u64,
}

impl Board {
    pub fn is_empty(&self) -> bool {
        self.places.is_empty()
    }

    pub fn ride(&self, id: &str) -> Option<Ride> {
        self.places.get(id).map(|p| p.ride)
    }

    /// `id` was let on and found nowhere to stand: it waits again.
    pub fn refuse(&mut self, id: &str) {
        if let Some(place) = self.places.get_mut(id)
            && place.ride == Ride::Boarding
        {
            place.ride = Ride::Waiting(0);
        }
    }

    /// Someone is getting on or off, so the deck should stay.
    pub fn busy(&self) -> bool {
        self.places
            .values()
            .any(|p| matches!(p.ride, Ride::Boarding | Ride::Leaving))
    }

    /// Someone waits at `stop`, or rides towards it.
    pub fn wanted(&self, stop: &str) -> bool {
        self.places.values().any(|p| match p.ride {
            Ride::Waiting(_) => p.from.as_deref() == Some(stop),
            Ride::Aboard => p.to == stop,
            _ => false,
        })
    }

    /// Everyone still waiting, by id.
    pub fn line(&self) -> impl Iterator<Item = &str> {
        self.places
            .iter()
            .filter(|(_, p)| matches!(p.ride, Ride::Waiting(_)))
            .map(|(id, _)| id.as_str())
    }

    /// Everyone on it, or let on.
    pub fn riding(&self) -> impl Iterator<Item = &str> {
        self.places
            .iter()
            .filter(|(_, p)| !matches!(p.ride, Ride::Waiting(_) | Ride::Off))
            .map(|(id, _)| id.as_str())
    }

    /// Settles one tick. `docked` is the stops the deck rests at now, `seats`
    /// how many it takes, and `standing` everyone it holds up, riders or not.
    pub fn step(
        &mut self,
        docked: &BTreeSet<&str>,
        seats: usize,
        standing: &BTreeSet<&str>,
        riders: &[Rider],
    ) {
        // Whoever stopped asking gives up its place. If it is still standing
        // there it goes on counting, as `standing`.
        self.places
            .retain(|id, place| place.ride != Ride::Off && riders.iter().any(|r| r.id == id));
        for rider in riders {
            let place = self.places.entry(rider.id.to_string()).or_insert_with(|| {
                self.tickets += 1;
                Place {
                    ride: if rider.on {
                        Ride::Aboard
                    } else {
                        Ride::Waiting(0)
                    },
                    from: None,
                    to: String::new(),
                    ticket: self.tickets,
                }
            });
            if place.from.as_deref() != rider.from {
                place.from = rider.from.map(str::to_owned);
            }
            if place.to != rider.to {
                rider.to.clone_into(&mut place.to);
            }
            let here = |stop: Option<&str>| stop.is_some_and(|s| docked.contains(s));
            place.ride = match place.ride {
                Ride::Waiting(n) => {
                    if rider.on {
                        Ride::Aboard
                    } else {
                        Ride::Waiting(n)
                    }
                }
                Ride::Boarding if rider.on && rider.settled => Ride::Aboard,
                // It left without waiting: whoever it carries off is aboard,
                // whoever it doesn't keeps their turn.
                Ride::Boarding if !here(rider.from) => {
                    if rider.on {
                        Ride::Aboard
                    } else {
                        Ride::Waiting(0)
                    }
                }
                Ride::Boarding => Ride::Boarding,
                Ride::Aboard | Ride::Leaving if rider.clear && !rider.on => Ride::Off,
                Ride::Aboard | Ride::Leaving => {
                    if here(Some(rider.to)) {
                        Ride::Leaving
                    } else {
                        Ride::Aboard
                    }
                }
                Ride::Off => Ride::Off,
            };
        }
        // Everyone off first, then whoever has waited longest at this stop.
        let leaving = self.places.values().any(|p| p.ride == Ride::Leaving);
        let mut line: Vec<(u64, String)> = self
            .places
            .iter()
            .filter(|(_, p)| matches!(p.ride, Ride::Waiting(_)))
            .map(|(id, p)| (p.ticket, id.clone()))
            .collect();
        line.sort();
        let mut taken = self
            .riding()
            .chain(standing.iter().copied())
            .collect::<BTreeSet<_>>()
            .len();
        let mut before: BTreeMap<String, usize> = BTreeMap::new();
        for (_, id) in line {
            let place = self.places.get_mut(&id).expect("just listed");
            let stop = place.from.clone().unwrap_or_default();
            let n = before.entry(stop.clone()).or_default();
            if *n == 0 && !leaving && taken < seats && docked.contains(stop.as_str()) {
                place.ride = Ride::Boarding;
                taken += 1;
                continue;
            }
            place.ride = Ride::Waiting(*n);
            *n += 1;
        }
    }
}

/// Turns on a crossing only so many may be on at once, oldest first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Turns {
    on: BTreeSet<String>,
    line: Vec<String>,
}

impl Turns {
    pub fn is_empty(&self) -> bool {
        self.on.is_empty() && self.line.is_empty()
    }

    pub fn on(&self) -> impl Iterator<Item = &str> {
        self.on.iter().map(String::as_str)
    }

    /// `who` asks to go across. Answers how many go before it: 0 when it may.
    pub fn ask(&mut self, who: &str, at_once: u32, closed: bool) -> usize {
        if self.on.contains(who) {
            return 0;
        }
        let at = match self.line.iter().position(|w| w == who) {
            Some(at) => at,
            None => {
                self.line.push(who.to_string());
                self.line.len() - 1
            }
        };
        if at == 0 && !closed && (at_once == 0 || self.on.len() < at_once as usize) {
            self.line.remove(0);
            self.on.insert(who.to_string());
            return 0;
        }
        at + 1
    }

    /// Forgets everyone `here` doesn't hold for: across, called off or gone.
    pub fn keep(&mut self, here: impl Fn(&str) -> bool) {
        self.on.retain(|who| here(who));
        self.line.retain(|who| here(who));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rider<'a>(id: &'a str, from: &'a str, to: &'a str) -> Rider<'a> {
        Rider {
            id,
            from: Some(from),
            to,
            on: false,
            settled: false,
            clear: true,
        }
    }

    fn aboard<'a>(id: &'a str, to: &'a str) -> Rider<'a> {
        Rider {
            on: true,
            settled: true,
            clear: false,
            ..rider(id, "", to)
        }
    }

    fn at(stops: &[&'static str]) -> BTreeSet<&'static str> {
        stops.iter().copied().collect()
    }

    #[test]
    fn one_ride_from_the_line_to_the_far_side() {
        let mut board = Board::default();
        let none = BTreeSet::new();
        let cat = rider("cat", "low", "high");
        board.step(&none, 1, &none, std::slice::from_ref(&cat));
        assert_eq!(board.ride("cat"), Some(Ride::Waiting(0)));
        assert!(board.wanted("low") && !board.wanted("high") && !board.busy());
        // It rests at the other end: not yet.
        board.step(&at(&["high"]), 1, &none, std::slice::from_ref(&cat));
        assert_eq!(board.ride("cat"), Some(Ride::Waiting(0)));
        board.step(&at(&["low"]), 1, &none, std::slice::from_ref(&cat));
        assert_eq!(board.ride("cat"), Some(Ride::Boarding));
        assert!(board.busy());
        // One foot on it is not aboard.
        let step = Rider {
            from: Some("low"),
            settled: false,
            ..aboard("cat", "high")
        };
        board.step(&at(&["low"]), 1, &at(&["cat"]), &[step]);
        assert!(board.busy());
        board.step(&at(&["low"]), 1, &at(&["cat"]), &[aboard("cat", "high")]);
        assert_eq!(board.ride("cat"), Some(Ride::Aboard));
        assert!(!board.busy() && board.wanted("high"));
        board.step(&none, 1, &at(&["cat"]), &[aboard("cat", "high")]);
        assert_eq!(board.ride("cat"), Some(Ride::Aboard));
        board.step(&at(&["high"]), 1, &at(&["cat"]), &[aboard("cat", "high")]);
        assert_eq!(board.ride("cat"), Some(Ride::Leaving));
        // On the landing with its back still over the deck: the place is kept.
        let edge = Rider {
            on: false,
            clear: false,
            ..aboard("cat", "high")
        };
        board.step(&at(&["high"]), 1, &none, std::slice::from_ref(&edge));
        assert!(board.busy());
        board.step(
            &at(&["high"]),
            1,
            &none,
            &[Rider {
                clear: true,
                ..edge
            }],
        );
        assert_eq!(board.ride("cat"), Some(Ride::Off));
        assert!(!board.busy());
    }

    #[test]
    fn those_getting_off_go_first_and_then_the_longest_wait() {
        let mut board = Board::default();
        let none = BTreeSet::new();
        // `ant` came last though its name sorts first.
        board.step(&none, 2, &none, &[rider("cat", "low", "high")]);
        let line = [rider("ant", "low", "high"), rider("cat", "low", "high")];
        board.step(&none, 2, &none, &line);
        let mut all = vec![aboard("bee", "low")];
        all.extend(line.clone());
        board.step(&none, 2, &at(&["bee"]), &all);
        board.step(&at(&["low"]), 2, &at(&["bee"]), &all);
        assert_eq!(board.ride("bee"), Some(Ride::Leaving));
        assert_eq!(board.ride("cat"), Some(Ride::Waiting(0)));
        assert_eq!(board.ride("ant"), Some(Ride::Waiting(1)));
        all[0] = Rider {
            on: false,
            clear: true,
            ..aboard("bee", "low")
        };
        board.step(&at(&["low"]), 1, &none, &all);
        assert_eq!(board.ride("cat"), Some(Ride::Boarding));
        assert_eq!(board.ride("ant"), Some(Ride::Waiting(0)), "it is full");
    }

    #[test]
    fn a_place_is_held_by_whoever_stands_in_it() {
        let mut board = Board::default();
        let none = BTreeSet::new();
        // A box, or the player, takes up a place too.
        let cat = [rider("cat", "low", "high")];
        board.step(&at(&["low"]), 1, &at(&["player"]), &cat);
        assert_eq!(board.ride("cat"), Some(Ride::Waiting(0)));
        // A rider called elsewhere still stands there.
        board.step(&at(&["low"]), 1, &none, &cat);
        board.step(&at(&["low"]), 1, &at(&["cat"]), &[aboard("cat", "high")]);
        let dog = [rider("dog", "low", "high")];
        board.step(&at(&["low"]), 1, &at(&["cat"]), &dog);
        assert_eq!(board.ride("dog"), Some(Ride::Waiting(0)));
        board.step(&at(&["low"]), 1, &none, &dog);
        assert_eq!(board.ride("dog"), Some(Ride::Boarding));
    }

    #[test]
    fn a_deck_that_leaves_early_keeps_the_line_in_order() {
        let mut board = Board::default();
        let none = BTreeSet::new();
        let both = [rider("cat", "low", "high"), rider("dog", "low", "high")];
        board.step(&at(&["low"]), 2, &none, &both);
        assert_eq!(board.ride("cat"), Some(Ride::Boarding));
        assert_eq!(board.ride("dog"), Some(Ride::Boarding));
        // Off it goes with the dog half on and the cat still on the floor.
        let off = [
            rider("cat", "low", "high"),
            Rider {
                settled: false,
                ..aboard("dog", "high")
            },
        ];
        board.step(&none, 2, &at(&["dog"]), &off);
        assert_eq!(board.ride("cat"), Some(Ride::Waiting(0)));
        assert_eq!(board.ride("dog"), Some(Ride::Aboard));
        // And away from the far stop before the dog was down.
        board.step(&at(&["high"]), 2, &at(&["dog"]), &[aboard("dog", "high")]);
        assert_eq!(board.ride("dog"), Some(Ride::Leaving));
        board.step(&none, 2, &at(&["dog"]), &[aboard("dog", "high")]);
        assert_eq!(board.ride("dog"), Some(Ride::Aboard));
    }

    #[test]
    fn a_crossing_takes_turns() {
        let mut turns = Turns::default();
        assert_eq!(turns.ask("a", 1, false), 0);
        assert_eq!(turns.ask("a", 1, false), 0);
        assert_eq!(turns.ask("b", 1, false), 1);
        assert_eq!(turns.ask("c", 1, false), 2);
        turns.keep(|who| who != "a");
        assert_eq!(turns.ask("c", 1, false), 2, "not its turn yet");
        assert_eq!(turns.ask("b", 1, true), 1, "closed");
        assert_eq!(turns.ask("b", 1, false), 0);
        assert_eq!(turns.ask("c", 0, false), 0, "any number");
        assert_eq!(turns.on().collect::<Vec<_>>(), ["b", "c"]);
    }
}
