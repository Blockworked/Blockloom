//! Which clusters are drawn.
//!
//! Every group has a fine side and a coarse side. Opening a group swaps its
//! coarse clusters for its fine ones, all at once. The coarse clusters must
//! be on show for that, so every group above has to be open first. A set of
//! open groups that keeps this rule covers the model once: starting from the
//! coarsest clusters, each step takes some away and puts the same piece of
//! surface back.

pub const NONE: u32 = u32::MAX;

/// What is kept in memory about one cluster.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ClusterRow {
    /// The group this is the coarse side of, or [`NONE`] at the finest.
    pub maker: u32,
    /// The group this is the fine side of, or [`NONE`] at the coarsest.
    pub user: u32,
    /// The section it came from, or [`NONE`] above them.
    pub section: u32,
    pub material: u16,
    pub corners: u16,
    /// Indices, three a triangle.
    pub indices: u32,
    /// The box around it, in the model's units.
    pub low: [f32; 3],
    pub high: [f32; 3],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GroupRow {
    /// Clusters `fine.0..fine.1` are its fine side, and its page.
    pub fine: (u32, u32),
    /// Where in [`Graph::coarse`] its coarse side is listed.
    pub coarse: (u32, u32),
    /// Where in [`Graph::above`] the groups over it are listed.
    pub above: (u32, u32),
    /// As baked, in steps of the grid.
    pub error: f64,
    pub slide: f64,
    pub turn: f64,
    pub centre: [f64; 3],
    pub radius: f64,
}

/// Every group and cluster of a pack. Groups are listed finest first, so a
/// group only ever has later ones above it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Graph {
    pub groups: Vec<GroupRow>,
    pub clusters: Vec<ClusterRow>,
    pub coarse: Vec<u32>,
    pub above: Vec<u32>,
    /// Clusters `0..coarsest` have no group over them.
    pub coarsest: u32,
}

impl Graph {
    pub fn coarse_of(&self, group: u32) -> &[u32] {
        let (from, to) = self.groups[group as usize].coarse;
        &self.coarse[from as usize..to as usize]
    }

    pub fn fine_of(&self, group: u32) -> std::ops::Range<u32> {
        let (from, to) = self.groups[group as usize].fine;
        from..to
    }

    /// The groups whose fine side `group`'s coarse clusters are on.
    pub fn above_of(&self, group: u32) -> &[u32] {
        let (from, to) = self.groups[group as usize].above;
        &self.above[from as usize..to as usize]
    }

    /// The groups that made `group`'s fine clusters, some more than once.
    pub fn below_of(&self, group: u32) -> impl Iterator<Item = u32> + '_ {
        self.clusters[range(self.fine_of(group))]
            .iter()
            .map(|c| c.maker)
            .filter(|&maker| maker != NONE)
    }

    /// Fills in `coarse` and `above` from the clusters' makers and users.
    pub(crate) fn link(&mut self) {
        let mut lists = vec![Vec::new(); self.groups.len()];
        for (id, cluster) in self.clusters.iter().enumerate() {
            if cluster.maker != NONE {
                lists[cluster.maker as usize].push(id as u32);
            }
        }
        self.coarse.clear();
        self.above.clear();
        for (group, list) in self.groups.iter_mut().zip(lists) {
            let mut above: Vec<u32> = list
                .iter()
                .map(|&c| self.clusters[c as usize].user)
                .filter(|&user| user != NONE)
                .collect();
            above.sort_unstable();
            above.dedup();
            let (c, a) = (self.coarse.len() as u32, self.above.len() as u32);
            group.coarse = (c, c + list.len() as u32);
            group.above = (a, a + above.len() as u32);
            self.coarse.extend(list);
            self.above.extend(above);
        }
    }
}

fn range(ids: std::ops::Range<u32>) -> std::ops::Range<usize> {
    ids.start as usize..ids.end as usize
}

/// The open groups of one model.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cut {
    open: Vec<bool>,
    count: usize,
}

impl Cut {
    /// Nothing open: the coarsest there is.
    pub fn coarsest(graph: &Graph) -> Self {
        Self {
            open: vec![false; graph.groups.len()],
            count: 0,
        }
    }

    pub fn is_open(&self, group: u32) -> bool {
        self.open[group as usize]
    }

    pub fn open_count(&self) -> usize {
        self.count
    }

    pub fn opened(&self) -> impl Iterator<Item = u32> + '_ {
        (0..self.open.len() as u32).filter(|&g| self.open[g as usize])
    }

    pub fn can_open(&self, graph: &Graph, group: u32) -> bool {
        !self.is_open(group) && graph.above_of(group).iter().all(|&g| self.is_open(g))
    }

    pub fn can_close(&self, graph: &Graph, group: u32) -> bool {
        self.is_open(group) && graph.below_of(group).all(|g| !self.is_open(g))
    }

    /// Opens `group` if the ones above it are open.
    pub fn open(&mut self, graph: &Graph, group: u32) -> bool {
        let may = self.can_open(graph, group);
        if may {
            self.open[group as usize] = true;
            self.count += 1;
        }
        may
    }

    /// Closes `group` if nothing below it is open.
    pub fn close(&mut self, graph: &Graph, group: u32) -> bool {
        let may = self.can_close(graph, group);
        if may {
            self.open[group as usize] = false;
            self.count -= 1;
        }
        may
    }

    pub fn draws(&self, graph: &Graph, cluster: u32) -> bool {
        let row = &graph.clusters[cluster as usize];
        (row.user == NONE || self.is_open(row.user))
            && (row.maker == NONE || !self.is_open(row.maker))
    }

    pub fn drawn(&self, graph: &Graph) -> Vec<u32> {
        let fine = self.opened().flat_map(|g| graph.fine_of(g));
        (0..graph.coarsest)
            .chain(fine)
            .filter(|&c| self.draws(graph, c))
            .collect()
    }
}

/// Checks that `drawn` covers the model exactly once, by taking the steps one
/// at a time from the coarsest. Works from the clusters alone, so it catches
/// a cut that [`Cut`] should never have made.
pub fn covers(graph: &Graph, open: &[u32], drawn: &[u32]) -> Result<(), String> {
    let mut on = vec![false; graph.clusters.len()];
    on[..graph.coarsest as usize].fill(true);
    let mut open = open.to_vec();
    open.sort_unstable();
    for &group in open.iter().rev() {
        for &c in graph.coarse_of(group) {
            if !std::mem::replace(&mut on[c as usize], false) {
                return Err(format!(
                    "group {group} is open but its cluster {c} was not on show"
                ));
            }
        }
        for c in graph.fine_of(group) {
            if std::mem::replace(&mut on[c as usize], true) {
                return Err(format!("cluster {c} is on show twice"));
            }
        }
    }
    let mut seen = vec![false; graph.clusters.len()];
    for &c in drawn {
        if std::mem::replace(&mut seen[c as usize], true) {
            return Err(format!("cluster {c} is drawn twice"));
        }
    }
    for c in 0..on.len() {
        match (on[c], seen[c]) {
            (true, false) => return Err(format!("cluster {c} is missing: there is a hole")),
            (false, true) => return Err(format!("cluster {c} covers what is already covered")),
            _ => {}
        }
    }
    Ok(())
}
