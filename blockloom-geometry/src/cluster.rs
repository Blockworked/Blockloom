//! Cutting a surface into clusters, and putting neighbouring clusters in
//! groups.

use crate::simplify::Soup;
use glam::DVec3;
use std::collections::HashMap;

/// Interleaves the top bits of a place, so that near things are near in the
/// order.
pub fn near_order(p: [i32; 3]) -> u64 {
    let spread = |v: i32| {
        let mut x = ((v as i64 + (1 << 31)) as u64 >> 11) & 0x1f_ffff;
        x = (x | x << 32) & 0x001f_0000_0000_ffff;
        x = (x | x << 16) & 0x001f_0000_ff00_00ff;
        x = (x | x << 8) & 0x100f_00f0_0f00_f00f;
        x = (x | x << 4) & 0x10c3_0c30_c30c_30c3;
        (x | x << 2) & 0x1249_2492_4924_9249
    };
    spread(p[0]) | spread(p[1]) << 1 | spread(p[2]) << 2
}

/// The faces next to each face, across an edge.
fn beside(soup: &Soup) -> Vec<Vec<u32>> {
    let mut edges: Vec<(u32, u32, u32)> = Vec::with_capacity(soup.triangles.len() * 3);
    for (t, triangle) in soup.triangles.iter().enumerate() {
        let p = soup.places_of(*triangle);
        for k in 0..3 {
            let (a, b) = (p[k], p[(k + 1) % 3]);
            edges.push((a.min(b), a.max(b), t as u32));
        }
    }
    edges.sort_unstable();
    let mut out = vec![Vec::new(); soup.triangles.len()];
    for run in edges.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
        for (i, a) in run.iter().enumerate() {
            for b in &run[i + 1..] {
                out[a.2 as usize].push(b.2);
                out[b.2 as usize].push(a.2);
            }
        }
    }
    out
}

/// Cuts `soup` into pieces of one material with at most `most` faces each.
/// A piece grows over its neighbours and stays round.
pub fn cut(soup: &Soup, most: usize) -> Vec<Vec<u32>> {
    let beside = beside(soup);
    let centres: Vec<DVec3> = soup
        .triangles
        .iter()
        .map(|t| {
            soup.places_of(*t)
                .iter()
                .map(|&p| DVec3::from(soup.places[p as usize].map(|v| v as f64)))
                .sum::<DVec3>()
                / 3.0
        })
        .collect();
    let mut order: Vec<u32> = (0..soup.triangles.len() as u32).collect();
    order.sort_by_cached_key(|&t| {
        let centre = centres[t as usize].to_array().map(|v| v as i32);
        (soup.materials[t as usize], near_order(centre), t)
    });
    let area: f64 = soup
        .triangles
        .iter()
        .map(|t| soup.cross(*t).length())
        .sum::<f64>()
        * 0.5;
    let round = (area / soup.triangles.len().max(1) as f64 * most as f64 / 3.0)
        .sqrt()
        .max(1.0);

    let mut free: Vec<u32> = beside.iter().map(|list| list.len() as u32).collect();
    let mut taken = vec![false; soup.triangles.len()];
    let mut inside = vec![u32::MAX; soup.places.len()];
    let mut out: Vec<Vec<u32>> = Vec::new();
    let mut from = 0;
    let mut next_start: Option<u32> = None;
    loop {
        while from < order.len() && taken[order[from] as usize] {
            from += 1;
        }
        let start = match next_start.take() {
            Some(t) if !taken[t as usize] => t,
            _ if from < order.len() => order[from],
            _ => break,
        };
        let id = out.len() as u32;
        let material = soup.materials[start as usize];
        let mut piece: Vec<u32> = Vec::with_capacity(most);
        let mut rim: Vec<u32> = vec![start];
        let mut middle = DVec3::ZERO;
        let mut look = from;
        while piece.len() < most {
            let centre = if piece.is_empty() {
                centres[start as usize]
            } else {
                middle / piece.len() as f64
            };
            rim.retain(|&t| !taken[t as usize]);
            let pick = rim
                .iter()
                .map(|&t| {
                    let fresh = soup
                        .places_of(soup.triangles[t as usize])
                        .iter()
                        .filter(|&&p| inside[p as usize] != id)
                        .count();
                    let gap = (centres[t as usize] - centre).length() / round;
                    (gap + 0.5 * fresh as f64 + 0.3 * free[t as usize] as f64, t)
                })
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let t = match pick {
                Some((_, t)) => t,
                None => {
                    // Loose pieces close by share a cluster.
                    while look < order.len() && taken[order[look] as usize] {
                        look += 1;
                    }
                    let Some(&t) = order.get(look) else { break };
                    let far = (centres[t as usize] - centre).length() > round * 3.0;
                    if far || soup.materials[t as usize] != material {
                        break;
                    }
                    t
                }
            };
            taken[t as usize] = true;
            piece.push(t);
            middle += centres[t as usize];
            for p in soup.places_of(soup.triangles[t as usize]) {
                inside[p as usize] = id;
            }
            for &n in &beside[t as usize] {
                free[n as usize] -= 1;
                if !taken[n as usize] && soup.materials[n as usize] == material && !rim.contains(&n)
                {
                    rim.push(n);
                }
            }
        }
        // Carry on by the face with the fewest free neighbours, so that none
        // is left stranded.
        next_start = rim
            .iter()
            .copied()
            .filter(|&t| !taken[t as usize])
            .min_by_key(|&t| (free[t as usize], t));
        out.push(piece);
    }
    out
}

/// What grouping looks at in a cluster.
#[derive(Clone, Copy, Debug)]
pub struct Member {
    pub centre: [i32; 3],
    pub faces: usize,
    /// The group that made it: clusters from different groups are wanted
    /// together, since the line between them has been held still.
    pub from: u32,
}

/// Puts `members` in groups of about `most` faces. `joins` lists how many
/// edges two members share.
pub fn group(members: &[Member], joins: &HashMap<(u32, u32), u32>, most: usize) -> Vec<Vec<u32>> {
    let mut near: Vec<Vec<(u32, f64)>> = vec![Vec::new(); members.len()];
    for (&(a, b), &edges) in joins {
        let old = members[a as usize].from != members[b as usize].from;
        let weight = edges as f64 * if old { 1.5 } else { 1.0 };
        near[a as usize].push((b, weight));
        near[b as usize].push((a, weight));
    }
    for list in &mut near {
        list.sort_by_key(|(n, _)| *n);
    }
    let mut order: Vec<u32> = (0..members.len() as u32).collect();
    order.sort_by_key(|&m| (near_order(members[m as usize].centre), m));
    let mut owner = vec![u32::MAX; members.len()];
    let mut groups: Vec<Vec<u32>> = Vec::new();
    for (at, &start) in order.iter().enumerate() {
        if owner[start as usize] != u32::MAX {
            continue;
        }
        let id = groups.len() as u32;
        let mut list = vec![start];
        owner[start as usize] = id;
        let mut faces = members[start as usize].faces;
        let mut pull: HashMap<u32, f64> = HashMap::new();
        let mut last = start;
        let mut ahead = at;
        loop {
            for &(n, weight) in &near[last as usize] {
                if owner[n as usize] == u32::MAX {
                    *pull.entry(n).or_default() += weight;
                }
            }
            let room = |m: u32| faces + members[m as usize].faces <= most;
            let pick = pull
                .iter()
                .filter(|(m, _)| room(**m))
                .max_by(|a, b| a.1.total_cmp(b.1).then(b.0.cmp(a.0)))
                .map(|(&m, _)| m)
                .or_else(|| {
                    // Nothing touches: take the next one along.
                    (pull.is_empty())
                        .then(|| {
                            while ahead < order.len() && owner[order[ahead] as usize] != u32::MAX {
                                ahead += 1;
                            }
                            order.get(ahead).copied().filter(|&m| room(m))
                        })
                        .flatten()
                });
            let Some(next) = pick else { break };
            pull.remove(&next);
            owner[next as usize] = id;
            faces += members[next as usize].faces;
            list.push(next);
            last = next;
        }
        groups.push(list);
    }
    // A scrap left over joins whoever it shares the most edges with.
    for id in 0..groups.len() {
        let faces: usize = groups[id].iter().map(|&m| members[m as usize].faces).sum();
        if faces * 4 > most {
            continue;
        }
        let mut pull: HashMap<u32, f64> = HashMap::new();
        for &m in &groups[id] {
            for &(n, weight) in &near[m as usize] {
                if owner[n as usize] != id as u32 {
                    *pull.entry(owner[n as usize]).or_default() += weight;
                }
            }
        }
        let host = pull
            .into_iter()
            .filter(|(g, _)| {
                let has: usize = groups[*g as usize]
                    .iter()
                    .map(|&m| members[m as usize].faces)
                    .sum();
                has > 0 && has + faces <= most * 3 / 2
            })
            .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)));
        if let Some((host, _)) = host {
            let list = std::mem::take(&mut groups[id]);
            for &m in &list {
                owner[m as usize] = host;
            }
            groups[host as usize].extend(list);
        }
    }
    groups.retain(|list| !list.is_empty());
    for list in &mut groups {
        list.sort_unstable();
    }
    groups
}
