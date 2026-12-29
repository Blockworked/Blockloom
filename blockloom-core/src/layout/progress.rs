//! Check progression on the measured, bidirectional room crossings.
//! Each flower can be collected once. Open gates never close and play continues after a win.

use super::{Issue, Link, Spec, Visit};

#[derive(Debug)]
pub(super) struct Proof {
    pub route: Vec<String>,
    pub witness: Vec<Visit>,
    pub reachable: Vec<String>,
    pub states: usize,
}

struct Room<'a> {
    id: &'a str,
    flower: u8,
    optional: bool,
    exits: Vec<(usize, bool)>,
}

type State = (usize, u8);

struct Walk {
    parent: Vec<Vec<Option<State>>>,
    win: Option<State>,
    states: usize,
}

impl Walk {
    fn witness(&self, rooms: &[Room<'_>], mut state: State) -> Vec<Visit> {
        let mut route = Vec::new();
        while let Some(previous) = self.parent[state.0][usize::from(state.1)] {
            let room = &rooms[state.0];
            route.push(Visit {
                room: room.id.to_owned(),
                through_gate: room.exits.contains(&(previous.0, true)),
                collected: state.1 != previous.1,
                flowers: state.1.count_ones() as u8,
            });
            if previous == state {
                break;
            }
            state = previous;
        }
        route.reverse();
        route
    }
}

fn walk(rooms: &[Room<'_>], start: usize, exit: usize, spec: &Spec, skip_optional: bool) -> Walk {
    let mut parent = vec![vec![None; 1 << spec.pickups.len()]; rooms.len()];
    let mut queue = vec![(start, 0_u8)];
    let mut win = None;
    parent[start][0] = Some((start, 0));
    let mut cursor = 0;
    while cursor < queue.len() {
        let (here, mask) = queue[cursor];
        cursor += 1;
        let unlocked = mask.count_ones() >= u32::from(spec.required);
        if here == exit && unlocked && win.is_none() {
            win = Some((here, mask));
        }
        for &(next, gate) in &rooms[here].exits {
            if (gate && !unlocked) || (skip_optional && rooms[next].optional) {
                continue;
            }
            // Walking through a room need not touch the flower at its center.
            for held in [mask | rooms[next].flower, mask] {
                let from = &mut parent[next][usize::from(held)];
                if from.is_none() {
                    *from = Some((here, mask));
                    queue.push((next, held));
                }
            }
        }
    }
    Walk {
        parent,
        win,
        states: queue.len(),
    }
}

// Any reachable state can retrace its path and follow a winning route from the start.
// This relies on reversible crossings and permanent progress. It does not imply inevitable completion.
pub(super) fn check(spec: &Spec, edges: &[Link]) -> Result<Proof, Issue> {
    if spec.rooms.len() > 24 || spec.pickups.len() > 8 {
        return Err(Issue::unknown(
            "rooms",
            "This layout exceeds the progression check: use at most 24 rooms and 8 flowers",
        ));
    }
    let mut ids: Vec<_> = spec.rooms.iter().map(|s| s.id.as_str()).collect();
    ids.sort_unstable();
    let slot = |id: &str| {
        ids.binary_search(&id)
            .map_err(|_| Issue::invalid(id, "Unknown room: choose a room from this layout"))
    };
    let mut rooms: Vec<_> = ids
        .iter()
        .map(|&id| Room {
            id,
            flower: 0,
            optional: false,
            exits: Vec::new(),
        })
        .collect();
    let start = slot(&spec.start)?;
    let exit = slot(&spec.exit)?;
    for (bit, id) in spec.pickups.iter().enumerate() {
        rooms[slot(id)?].flower = 1 << bit;
    }
    for id in &spec.optional {
        let i = slot(id)?;
        if i == start || i == exit {
            return Err(Issue::impossible(
                id,
                "The start and bell must be visited: remove this room from the optional list",
            ));
        }
        rooms[i].optional = true;
    }
    for edge in edges {
        let a = slot(&edge.a)?;
        let b = slot(&edge.b)?;
        rooms[a].exits.push((b, edge.gate));
        rooms[b].exits.push((a, edge.gate));
    }
    for room in &mut rooms {
        room.exits.sort_unstable();
    }
    let all = walk(&rooms, start, exit, spec, false);
    // A path below the threshold can also be taken without collecting any flowers.
    let before = |i: usize| spec.required > 0 && all.parent[i][0].is_some();
    for id in &spec.protected {
        let i = slot(id)?;
        if i == start && spec.required > 0 {
            return Err(Issue::impossible(
                id,
                "The player starts in a protected room: move the start outside the gates",
            ));
        }
        if before(i) {
            let path = all
                .witness(&rooms, (i, 0))
                .into_iter()
                .map(|step| step.room)
                .collect::<Vec<_>>()
                .join(" -> ");
            return Err(Issue::impossible(
                id,
                format!(
                    "The route {path} bypasses the flower requirement: gate the shortcut to protect this room"
                ),
            ));
        }
    }
    let mut reachable = Vec::new();
    let mut available = 0;
    let mut blocked = Vec::new();
    for (i, room) in rooms.iter().enumerate() {
        if before(i) {
            reachable.push(room.id.to_owned());
            available += u8::from(room.flower != 0);
        } else if room.flower != 0 {
            blocked.push(room.id);
        }
    }
    if available < spec.required {
        return Err(Issue::impossible(
            "pickups",
            format!(
                "Only {available} of {} required flowers are reachable with gates closed: move flowers from {} to the start side or lower the requirement",
                spec.required,
                blocked.join(", ")
            ),
        ));
    }
    for (i, room) in rooms.iter().enumerate() {
        if all.parent[i].iter().all(Option::is_none) {
            return Err(Issue::impossible(
                room.id,
                format!(
                    "{} is unreachable from {} even with the gates open: connect the room to the layout",
                    room.id, spec.start
                ),
            ));
        }
    }
    let states = all.states;
    let mandatory = if spec.optional.is_empty() {
        all
    } else {
        walk(&rooms, start, exit, spec, true)
    };
    let win = mandatory.win.ok_or_else(|| {
        Issue::impossible(
            "optional",
            format!("Winning requires a visit to {}: add a route with enough flowers that skips all optional rooms", spec.optional.join(" or ")),
        )
    })?;
    let witness = mandatory.witness(&rooms, win);
    let route: Vec<_> = witness.iter().map(|step| step.room.clone()).collect();
    if let Some(intent) = &spec.intent {
        let steps = route.len() - 1;
        if steps > intent.max_steps as usize {
            return Err(Issue::impossible(
                "max_steps",
                format!(
                    "The shortest winning route needs {steps} crossings: raise the limit to {steps} or shorten the route"
                ),
            ));
        }
    }
    Ok(Proof {
        route,
        witness,
        reachable,
        states,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_enclave_is_checked_even_when_the_bell_is_secure() {
        let mut spec = Spec::default();
        let proof = check(&spec, &spec.links).unwrap();
        assert_eq!(proof.route, ["entry", "orchard", "entry", "bell"]);
        assert_eq!(proof.reachable, ["entry", "gallery", "orchard"]);

        spec.protected.push("gallery".into());
        let error = check(&spec, &spec.links).unwrap_err();
        assert_eq!(error.subject, "gallery");
        assert!(error.message.contains("entry -> gallery"));

        spec.protected.pop();
        let mut physical = spec.links.clone();
        physical.iter_mut().for_each(|link| link.gate = false);
        assert_eq!(check(&spec, &physical).unwrap_err().subject, "bell");
    }

    #[test]
    fn a_flower_in_the_corridor_cannot_stand_in_for_a_locked_gate() {
        let mut spec = Spec::default();
        spec.links.retain(|e| e.a != "bell" && e.b != "bell");
        spec.links.push(Link {
            a: "orchard".into(),
            b: "bell".into(),
            gate: false,
        });
        spec.rooms.iter_mut().find(|r| r.id == "bell").unwrap().cell = [0, 2];
        let error = check(&spec, &spec.links).unwrap_err();
        assert!(error.message.contains("entry -> orchard -> bell"));
        spec.protected.clear();
        assert_eq!(
            check(&spec, &spec.links).unwrap().route,
            ["entry", "orchard", "bell"]
        );
    }

    #[test]
    fn every_room_must_be_reachable_even_if_its_optional() {
        let mut spec = Spec::default();
        spec.links.retain(|e| e.a != "gallery" && e.b != "gallery");
        assert_eq!(check(&spec, &spec.links).unwrap_err().subject, "gallery");
    }

    #[test]
    fn optional_flowers_cannot_be_required_or_gathered_twice() {
        let mut spec = Spec::default();
        spec.pickups.push("gallery".into());
        spec.required = 2;
        assert_eq!(check(&spec, &spec.links).unwrap_err().subject, "optional");

        spec.optional.clear();
        let proof = check(&spec, &spec.links).unwrap();
        assert_eq!(
            proof.route,
            ["entry", "gallery", "entry", "orchard", "entry", "bell"]
        );
        assert_eq!(proof.states, 13);
        spec.links.reverse();
        spec.rooms.reverse();
        spec.pickups.reverse();
        assert_eq!(check(&spec, &spec.links).unwrap().route, proof.route);

        for e in &mut spec.links {
            if e.a == "gallery" || e.b == "gallery" {
                e.gate = true;
            }
        }
        let error = check(&spec, &spec.links).unwrap_err();
        assert_eq!(error.subject, "pickups");
        assert!(error.message.contains("1 of 2"));
        assert!(error.message.contains("gallery"));
    }

    #[test]
    fn optional_rooms_must_be_skippable_together() {
        let mut spec = Spec::default();
        spec.pickups.push("gallery".into());
        spec.optional.push("orchard".into());
        assert_eq!(check(&spec, &spec.links).unwrap_err().subject, "optional");
        for room in spec.optional.clone() {
            spec.optional = vec![room];
            assert!(check(&spec, &spec.links).is_ok());
        }
    }

    #[test]
    fn free_walk_has_no_pre_unlock_restriction() {
        let mut spec = Spec::default();
        spec.pickups.clear();
        spec.required = 0;
        spec.protected.clear();
        spec.links.iter_mut().for_each(|e| e.gate = false);
        let proof = check(&spec, &spec.links).unwrap();
        assert_eq!(proof.route, ["entry", "bell"]);
        assert!(proof.reachable.is_empty());
        assert_eq!(proof.states, 4);
    }

    #[test]
    fn maximum_crossings_counts_a_return_trip_but_not_the_pickup() {
        let mut spec = Spec::default();
        spec.intent.as_mut().unwrap().max_steps = 2;
        let err = check(&spec, &spec.links).unwrap_err();
        assert_eq!(err.subject, "max_steps");
        assert!(err.message.contains("3 crossings"));
        spec.intent.as_mut().unwrap().max_steps = 3;
        assert!(check(&spec, &spec.links).is_ok());
    }

    #[test]
    fn full_size_chain_retains_the_eighth_bit_and_all_reachable_states() {
        let mut spec = Spec {
            intent: None,
            ..Spec::default()
        };
        spec.rooms = (0..24)
            .map(|i| {
                let mut room = spec.rooms[0].clone();
                room.id = i.to_string();
                room.cell = [i, 0];
                room
            })
            .collect();
        spec.links = (1..24)
            .map(|i| Link {
                a: (i - 1).to_string(),
                b: i.to_string(),
                gate: i == 23,
            })
            .collect();
        spec.start = "0".into();
        spec.exit = "23".into();
        spec.protected = vec![spec.exit.clone()];
        spec.optional.clear();
        spec.pickups = (1..=8).map(|i| i.to_string()).collect();
        spec.required = 8;
        let proof = check(&spec, &spec.links).unwrap();
        assert_eq!(proof.reachable.len(), 23);
        assert_eq!(proof.route.len(), 24);
        assert_eq!(proof.states, 23 * 256 + 1);
        spec.pickups.push("9".into());
        let err = check(&spec, &spec.links).unwrap_err();
        assert_eq!(err.status, super::super::Status::Unknown);
    }

    const PAIRS: [(usize, usize); 7] = [(0, 1), (1, 2), (3, 4), (4, 5), (0, 3), (1, 4), (2, 5)];
    const FAR: usize = 1000;

    // Independent all-pairs distances on an unlabelled six-slot floor.
    fn distances(mask: u8) -> [[usize; 6]; 6] {
        let mut d = [[FAR; 6]; 6];
        for (i, row) in d.iter_mut().enumerate() {
            row[i] = 0;
        }
        for (i, (a, b)) in PAIRS.into_iter().enumerate() {
            if mask & (1 << i) != 0 {
                d[a][b] = 1;
                d[b][a] = 1;
            }
        }
        for k in 0..6 {
            for a in 0..6 {
                for b in 0..6 {
                    d[a][b] = d[a][b].min(d[a][k] + d[k][b]);
                }
            }
        }
        d
    }

    #[test]
    fn every_locally_compatible_six_room_contract_matches_the_two_stage_oracle() {
        let mut spec = Spec {
            start: "0".into(),
            exit: "2".into(),
            protected: vec!["2".into()],
            optional: Vec::new(),
            intent: None,
            ..Spec::default()
        };
        spec.rooms = (0..6)
            .map(|i| {
                let mut room = spec.rooms[0].clone();
                room.id = i.to_string();
                room.cell = [i % 3, i / 3];
                room
            })
            .collect();
        let mut checked = 0;
        let mut accepted = 0;
        let mut pairs = 0;
        let mut accepted_pairs = 0;
        for mask in 0_u8..128 {
            let after = distances(mask);
            if after.iter().any(|row| !row.contains(&1)) {
                continue;
            }
            for gate in 0..7 {
                if mask & (1 << gate) == 0 {
                    continue;
                }
                let before = distances(mask ^ (1 << gate));
                let edges: Vec<_> = PAIRS
                    .into_iter()
                    .enumerate()
                    .filter(|&(i, _)| mask & (1 << i) != 0)
                    .map(|(i, (a, b))| Link {
                        a: a.to_string(),
                        b: b.to_string(),
                        gate: i == gate,
                    })
                    .collect();
                spec.optional.clear();
                spec.required = 1;
                for key in [1, 3, 4, 5] {
                    spec.pickups = vec![key.to_string()];
                    let expected =
                        !after[0].contains(&FAR) && before[0][key] != FAR && before[0][2] == FAR;
                    let result = check(&spec, &edges);
                    assert_eq!(
                        result.is_ok(),
                        expected,
                        "mask {mask}, gate {gate}, key {key}"
                    );
                    checked += 1;
                    if let Ok(proof) = result {
                        assert_eq!(proof.route.len() - 1, before[0][key] + after[key][2]);
                        accepted += 1;
                    }
                }
                // Two distinct flowers must be gathered in one order or the other.
                spec.required = 2;
                for skip in [&[][..], &[3], &[4], &[5], &[3, 4]] {
                    spec.optional = skip.iter().map(|i| i.to_string()).collect();
                    let mut reduced = mask;
                    for (i, (a, b)) in PAIRS.into_iter().enumerate() {
                        if skip.contains(&a) || skip.contains(&b) {
                            reduced &= !(1 << i);
                        }
                    }
                    let pre = distances(reduced & !(1 << gate));
                    let post = distances(reduced);
                    for [a, b] in [[1, 3], [1, 4], [1, 5], [3, 4], [3, 5], [4, 5]] {
                        spec.pickups = vec![a.to_string(), b.to_string()];
                        let shortest =
                            pre[a][b] + (pre[0][a] + post[b][2]).min(pre[0][b] + post[a][2]);
                        let expected =
                            !after[0].contains(&FAR) && before[0][2] == FAR && shortest < FAR;
                        let result = check(&spec, &edges);
                        assert_eq!(
                            result.is_ok(),
                            expected,
                            "mask {mask}, gate {gate}, flowers {a} and {b}, skip {skip:?}"
                        );
                        pairs += 1;
                        if let Ok(proof) = result {
                            assert_eq!(proof.route.len() - 1, shortest);
                            accepted_pairs += 1;
                        }
                    }
                }
            }
        }
        assert_eq!((checked, accepted), (812, 104));
        assert_eq!((pairs, accepted_pairs), (6090, 171));
    }
}
