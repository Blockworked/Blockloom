//! The file a bake is kept in.
//!
//! The head is read whole and stays in memory: materials, groups and
//! clusters, without a single triangle. After it come pages, one for the
//! coarsest clusters and one for the fine side of each group. A page is read
//! by itself, checked against the head before anything is unpacked, and can't
//! unpack to more than the head says.

use crate::cut::{ClusterRow, Graph, GroupRow, NONE};
use crate::lattice::Lattice;
use crate::mesh::{Cluster, Corner, Has, gpu_bytes};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;

pub const MAGIC: [u8; 8] = *b"BLKDENSE";
/// Bump when the layout changes.
pub const FORMAT: u32 = 1;
/// Magic, format, and the head's three numbers and digest.
pub const START: usize = 8 + 4 + 8 + 8 + 32;
/// A head this long isn't one of ours.
const MOST_HEAD: u64 = 1 << 30;
/// A page this long isn't either.
pub(crate) const MOST_PAGE: u32 = 1 << 28;

/// The page with the coarsest clusters. Group `g`'s fine side is page `g + 1`.
pub const COARSEST: u32 = 0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Look {
    pub name: String,
    pub has: Has,
    pub double_sided: bool,
    /// Which material of the look file it is.
    pub index: u32,
}

/// What the head says in words.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct About {
    pub baker: u32,
    pub lattice: Lattice,
    pub materials: Vec<Look>,
    /// Anything the baker wants kept: settings, receipts, its report.
    #[serde(default)]
    pub notes: serde_json::Value,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PageRow {
    /// Where in the file it starts.
    pub at: u64,
    /// Bytes in the file, and after unpacking.
    pub stored: u32,
    pub raw: u32,
    /// Names the page by what is in it: the same page in two packs is the
    /// same page.
    pub digest: [u8; 16],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SectionRow {
    pub key: [u8; 16],
    pub name: String,
    pub groups: (u32, u32),
    pub low: [f32; 3],
    pub high: [f32; 3],
    /// Simpler shapes turned down because they crossed themselves, and groups
    /// that could not be made simpler at all.
    pub turned_down: [u32; 2],
}

/// Clusters of a page that are drawn together.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    /// The group whose fine side takes its place, or [`NONE`].
    pub maker: u32,
    pub material: u16,
    pub clusters: Vec<u32>,
    pub corners: u32,
}

/// Everything about a pack but its triangles.
#[derive(Clone, Debug, PartialEq)]
pub struct Head {
    pub about: About,
    pub graph: Graph,
    pub pages: Vec<PageRow>,
    pub sections: Vec<SectionRow>,
    /// Names this bake.
    pub digest: [u8; 32],
}

impl Head {
    /// Bytes `page` takes on the GPU.
    pub fn gpu_bytes(&self, page: u32) -> u64 {
        self.graph.clusters[self.clusters_of(page)]
            .iter()
            .map(|c| self.cluster_bytes(c))
            .sum()
    }

    pub fn cluster_bytes(&self, row: &ClusterRow) -> u64 {
        let has = self.about.materials[row.material as usize].has;
        gpu_bytes(row.corners as usize, row.indices as usize, has)
    }

    pub fn clusters_of(&self, page: u32) -> std::ops::Range<usize> {
        match page {
            COARSEST => 0..self.graph.coarsest as usize,
            page => {
                let (from, to) = self.graph.groups[page as usize - 1].fine;
                from as usize..to as usize
            }
        }
    }

    /// The parts of a page that are always shown or hidden as one: clusters
    /// of one material that the same group makes way for.
    pub fn pieces(&self, page: u32) -> Vec<Piece> {
        let mut out: Vec<Piece> = Vec::new();
        for cluster in self.clusters_of(page) {
            let row = &self.graph.clusters[cluster];
            let corners = row.corners as u32;
            let fits = out.iter_mut().find(|piece| {
                piece.maker == row.maker
                    && piece.material == row.material
                    && piece.corners + corners <= u16::MAX as u32
            });
            match fits {
                Some(piece) => {
                    piece.clusters.push(cluster as u32);
                    piece.corners += corners;
                }
                None => out.push(Piece {
                    maker: row.maker,
                    material: row.material,
                    clusters: vec![cluster as u32],
                    corners,
                }),
            }
        }
        out
    }

    /// The page a cluster is in.
    pub fn page_of(&self, cluster: u32) -> u32 {
        match self.graph.clusters[cluster as usize].user {
            NONE => COARSEST,
            user => user + 1,
        }
    }

    /// What the head itself takes in memory.
    pub fn memory(&self) -> u64 {
        (self.graph.groups.len() * size_of::<GroupRow>()
            + self.graph.clusters.len() * size_of::<ClusterRow>()
            + (self.graph.coarse.len() + self.graph.above.len()) * 4
            + self.pages.len() * size_of::<PageRow>()
            + self.sections.len() * size_of::<SectionRow>()) as u64
    }

    pub fn triangles(&self, clusters: impl Iterator<Item = u32>) -> u64 {
        clusters
            .map(|c| self.graph.clusters[c as usize].indices as u64 / 3)
            .sum()
    }
}

// --- Numbers to bytes and back -------------------------------------------

#[derive(Default)]
struct Out(Vec<u8>);

impl Out {
    fn bytes(&mut self, bytes: &[u8]) {
        self.0.extend(bytes);
    }

    fn u32(&mut self, v: u32) {
        self.bytes(&v.to_le_bytes());
    }

    fn u64(&mut self, v: u64) {
        self.bytes(&v.to_le_bytes());
    }

    fn f64(&mut self, v: f64) {
        self.bytes(&v.to_le_bytes());
    }

    fn f32s(&mut self, v: [f32; 3]) {
        for v in v {
            self.bytes(&v.to_le_bytes());
        }
    }

    /// Small numbers of either sign, seven bits a byte.
    fn small(&mut self, v: i64) {
        let mut v = (v << 1 ^ v >> 63) as u64;
        while v >= 0x80 {
            self.0.push(v as u8 | 0x80);
            v >>= 7;
        }
        self.0.push(v as u8);
    }
}

struct In<'a>(&'a [u8]);

fn short() -> String {
    "it is cut short".into()
}

impl<'a> In<'a> {
    fn bytes(&mut self, n: usize) -> Result<&'a [u8], String> {
        let (head, rest) = self.0.split_at_checked(n).ok_or_else(short)?;
        self.0 = rest;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], String> {
        Ok(self.bytes(N)?.try_into().unwrap())
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    fn f64(&mut self) -> Result<f64, String> {
        let v = f64::from_le_bytes(self.array()?);
        if v.is_finite() {
            Ok(v)
        } else {
            Err("a number in it isn't one".into())
        }
    }

    fn f32s(&mut self) -> Result<[f32; 3], String> {
        let mut out = [0.0; 3];
        for v in &mut out {
            *v = f32::from_le_bytes(self.array()?);
            if !v.is_finite() {
                return Err("a number in it isn't one".into());
            }
        }
        Ok(out)
    }

    fn small(&mut self) -> Result<i64, String> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = self.array::<1>()?[0];
            v |= ((byte & 0x7f) as u64) << shift;
            if byte & 0x80 == 0 {
                return Ok((v >> 1) as i64 ^ -((v & 1) as i64));
            }
        }
        Err("a number in it is too long".into())
    }

    /// How many rows of `size` bytes follow, never more than there is room
    /// for.
    fn count(&mut self, size: usize) -> Result<usize, String> {
        let count = self.u32()? as usize;
        if count.checked_mul(size).is_none_or(|n| n > self.0.len()) {
            return Err(short());
        }
        Ok(count)
    }
}

fn squeeze(bytes: &[u8]) -> Vec<u8> {
    use flate2::{Compression, write::DeflateEncoder};
    use std::io::Write;
    let mut out = DeflateEncoder::new(Vec::new(), Compression::new(6));
    out.write_all(bytes).expect("writing to memory");
    out.finish().expect("writing to memory")
}

fn unsqueeze(bytes: &[u8], raw: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(raw);
    flate2::read::DeflateDecoder::new(bytes)
        .take(raw as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|_| "it doesn't unpack".to_string())?;
    if out.len() != raw {
        return Err("it unpacks to the wrong length".into());
    }
    Ok(out)
}

pub fn digest16(bytes: &[u8]) -> [u8; 16] {
    let all = Sha256::digest(bytes);
    std::array::from_fn(|i| all[i])
}

// --- Pages ------------------------------------------------------------------

/// Packs clusters into the bytes of a page, and answers them with the length
/// they unpack to.
pub fn write_page(clusters: &[&Cluster], looks: &[Look]) -> (Vec<u8>, u32) {
    let mut out = Out::default();
    for cluster in clusters {
        let has = looks[cluster.material as usize].has;
        // One kind of number at a time, each as the change from the last.
        let mut column = |of: &dyn Fn(&Corner) -> i64| {
            let mut last = 0;
            for corner in &cluster.corners {
                let v = of(corner);
                out.small(v - last);
                last = v;
            }
        };
        for axis in 0..3 {
            column(&|c| c.at[axis] as i64);
        }
        for axis in 0..2 {
            column(&|c| c.normal[axis] as i64);
        }
        if has.tangent {
            for axis in 0..3 {
                column(&|c| c.tangent[axis] as i64);
            }
        }
        for axis in 0..2 * has.uv as usize {
            column(&|c| c.uv[axis] as i64);
        }
        for axis in 0..2 * has.uv1 as usize {
            column(&|c| c.uv1[axis] as i64);
        }
        for axis in 0..4 * has.color as usize {
            column(&|c| c.color[axis] as i64);
        }
        // Corners are listed as triangles first use them, so an index is
        // near the newest one.
        let mut next = 0i64;
        for &i in &cluster.indices {
            out.small(next - i as i64);
            next = next.max(i as i64 + 1);
        }
    }
    let raw = out.0.len() as u32;
    let squeezed = squeeze(&out.0);
    if squeezed.len() < out.0.len() {
        (squeezed, raw)
    } else {
        (out.0, raw)
    }
}

/// Unpacks `page` from its bytes, checking them against the head first.
pub fn read_page(head: &Head, page: u32, bytes: &[u8]) -> Result<Vec<Cluster>, String> {
    let row = head
        .pages
        .get(page as usize)
        .ok_or("there is no such page")?;
    if bytes.len() != row.stored as usize {
        return Err("the page is cut short".into());
    }
    if digest16(bytes) != row.digest {
        return Err("the page isn't the one that was baked".into());
    }
    let unpacked;
    let raw = if row.stored < row.raw {
        unpacked = unsqueeze(bytes, row.raw as usize)?;
        &unpacked[..]
    } else {
        bytes
    };
    let mut input = In(raw);
    let mut out = Vec::new();
    for row in &head.graph.clusters[head.clusters_of(page)] {
        out.push(read_cluster(&mut input, row, head)?);
    }
    if !input.0.is_empty() {
        return Err("the page has something left over".into());
    }
    Ok(out)
}

fn read_cluster(input: &mut In, row: &ClusterRow, head: &Head) -> Result<Cluster, String> {
    let has = head.about.materials[row.material as usize].has;
    let mut corners = vec![
        Corner {
            color: [255; 4],
            ..Corner::default()
        };
        row.corners as usize
    ];
    let mut column = |put: &dyn Fn(&mut Corner, i64) -> bool| {
        let mut last = 0i64;
        for corner in &mut corners {
            last = last.wrapping_add(input.small()?);
            if !put(corner, last) {
                return Err("a number in the page is out of range".to_string());
            }
        }
        Ok(())
    };
    fn set<T: TryFrom<i64>>(slot: &mut T, v: i64) -> bool {
        T::try_from(v).map(|v| *slot = v).is_ok()
    }
    for axis in 0..3 {
        column(&|c, v| set(&mut c.at[axis], v))?;
    }
    for axis in 0..2 {
        column(&|c, v| set(&mut c.normal[axis], v))?;
    }
    for axis in 0..3 * has.tangent as usize {
        column(&|c, v| set(&mut c.tangent[axis], v))?;
    }
    for axis in 0..2 * has.uv as usize {
        column(&|c, v| set(&mut c.uv[axis], v))?;
    }
    for axis in 0..2 * has.uv1 as usize {
        column(&|c, v| set(&mut c.uv1[axis], v))?;
    }
    for axis in 0..4 * has.color as usize {
        column(&|c, v| set(&mut c.color[axis], v))?;
    }
    let mut indices = Vec::with_capacity(row.indices as usize);
    let mut next = 0i64;
    for _ in 0..row.indices {
        let i = next - input.small()?;
        if !(0..row.corners as i64).contains(&i) {
            return Err("a triangle in the page names a corner that isn't there".into());
        }
        next = next.max(i + 1);
        indices.push(i as u16);
    }
    let cluster = Cluster {
        material: row.material,
        corners,
        indices,
    };
    let (low, high) = cluster.bounds();
    let lattice = &head.about.lattice;
    if lattice.point(low).to_array() != row.low || lattice.point(high).to_array() != row.high {
        return Err("a cluster in the page isn't where the head says".into());
    }
    Ok(cluster)
}

// --- The head -----------------------------------------------------------------

/// A pack in pieces, ready to be written one after another.
pub struct Written {
    /// The start of the file, head and all.
    pub head: Vec<u8>,
    pub pages: Vec<Vec<u8>>,
}

impl Written {
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = self.head.clone();
        for page in &self.pages {
            out.extend(page);
        }
        out
    }

    pub fn len(&self) -> u64 {
        self.head.len() as u64 + self.pages.iter().map(|p| p.len() as u64).sum::<u64>()
    }

    pub fn is_empty(&self) -> bool {
        false
    }
}

/// Puts a head in front of pages that are packed already. Their places in the
/// file are filled in here.
pub fn write_head(
    about: &About,
    graph: &Graph,
    sections: &[SectionRow],
    pages: Vec<(Vec<u8>, u32)>,
) -> Written {
    let mut out = Out::default();
    let words = serde_json::to_vec(about).expect("plain data");
    out.u32(words.len() as u32);
    out.bytes(&words);
    out.u32(graph.coarsest);
    out.u32(graph.groups.len() as u32);
    for group in &graph.groups {
        out.u32(group.fine.0);
        out.u32(group.fine.1);
        for v in [group.error, group.slide, group.turn, group.radius] {
            out.f64(v);
        }
        group.centre.iter().for_each(|v| out.f64(*v));
    }
    out.u32(graph.clusters.len() as u32);
    for cluster in &graph.clusters {
        out.u32(cluster.maker);
        out.u32(cluster.section);
        out.u32(cluster.material as u32);
        out.u32(cluster.corners as u32);
        out.u32(cluster.indices);
        out.f32s(cluster.low);
        out.f32s(cluster.high);
    }
    out.u32(sections.len() as u32);
    for section in sections {
        out.bytes(&section.key);
        out.u32(section.groups.0);
        out.u32(section.groups.1);
        out.f32s(section.low);
        out.f32s(section.high);
        out.u32(section.turned_down[0]);
        out.u32(section.turned_down[1]);
        out.u32(section.name.len() as u32);
        out.bytes(section.name.as_bytes());
    }
    // Pages are placed from the end of the head, whose length isn't known yet.
    out.u32(pages.len() as u32);
    let mut at = 0u64;
    let mut stored = Vec::with_capacity(pages.len());
    for (bytes, raw) in pages {
        out.u64(at);
        out.u32(bytes.len() as u32);
        out.u32(raw);
        out.bytes(&digest16(&bytes));
        at += bytes.len() as u64;
        stored.push(bytes);
    }
    let squeezed = squeeze(&out.0);
    let mut head = Vec::with_capacity(START + squeezed.len());
    head.extend(MAGIC);
    head.extend(FORMAT.to_le_bytes());
    head.extend((squeezed.len() as u64).to_le_bytes());
    head.extend((out.0.len() as u64).to_le_bytes());
    head.extend(Sha256::digest(&squeezed));
    head.extend(squeezed);
    Written {
        head,
        pages: stored,
    }
}

/// Reads the first [`START`] bytes of a file: how long its head is.
pub fn read_start(start: &[u8]) -> Result<u64, String> {
    if start.len() < START || start[..8] != MAGIC {
        return Err("it isn't a detail pack".into());
    }
    let word = |at: usize| u64::from_le_bytes(start[at..at + 8].try_into().unwrap());
    let format = u32::from_le_bytes(start[8..12].try_into().unwrap());
    if format != FORMAT {
        return Err(format!(
            "it was made by another version (format {format}, this one reads {FORMAT})"
        ));
    }
    if word(12) > MOST_HEAD || word(20) > MOST_HEAD {
        return Err("its head is too long".into());
    }
    Ok(START as u64 + word(12))
}

/// Reads and checks a whole head. `bytes` is as long as [`read_start`] said.
/// `file` is the length of the file.
pub fn read_head(bytes: &[u8], file: u64) -> Result<Head, String> {
    if read_start(bytes)? != bytes.len() as u64 {
        return Err(short());
    }
    let squeezed = &bytes[START..];
    let digest: [u8; 32] = Sha256::digest(squeezed).into();
    if digest[..] != bytes[28..60] {
        return Err("its head is damaged".into());
    }
    let raw = u64::from_le_bytes(bytes[20..28].try_into().unwrap());
    let raw = unsqueeze(squeezed, raw as usize)?;
    let mut input = In(&raw);
    let words = input.count(1)?;
    let about: About = serde_json::from_slice(input.bytes(words)?)
        .map_err(|_| "its head can't be read".to_string())?;
    if !about.lattice.is_valid() || about.materials.len() > u16::MAX as usize {
        return Err("its head can't be right".into());
    }
    let mut graph = Graph {
        coarsest: input.u32()?,
        ..Graph::default()
    };
    for _ in 0..input.count(64)? {
        let fine = (input.u32()?, input.u32()?);
        graph.groups.push(GroupRow {
            fine,
            error: input.f64()?,
            slide: input.f64()?,
            turn: input.f64()?,
            radius: input.f64()?,
            centre: [input.f64()?, input.f64()?, input.f64()?],
            ..GroupRow::default()
        });
    }
    for _ in 0..input.count(44)? {
        let (maker, section, material) = (input.u32()?, input.u32()?, input.u32()?);
        let (corners, indices) = (input.u32()?, input.u32()?);
        graph.clusters.push(ClusterRow {
            maker,
            user: NONE,
            section,
            material: u16::try_from(material).map_err(|_| "it names no such material")?,
            corners: u16::try_from(corners).map_err(|_| "a cluster is too big")?,
            indices,
            low: input.f32s()?,
            high: input.f32s()?,
        });
    }
    let mut sections = Vec::new();
    for _ in 0..input.count(60)? {
        let key = input.array()?;
        let groups = (input.u32()?, input.u32()?);
        let (low, high) = (input.f32s()?, input.f32s()?);
        let turned_down = [input.u32()?, input.u32()?];
        let length = input.count(1)?;
        let name = String::from_utf8_lossy(input.bytes(length)?).into_owned();
        sections.push(SectionRow {
            key,
            name,
            groups,
            low,
            high,
            turned_down,
        });
    }
    let mut pages = Vec::new();
    for _ in 0..input.count(32)? {
        pages.push(PageRow {
            at: bytes.len() as u64 + input.u64()?.min(u64::MAX / 2),
            stored: input.u32()?,
            raw: input.u32()?,
            digest: input.array()?,
        });
    }
    if !input.0.is_empty() {
        return Err("its head has something left over".into());
    }
    check(
        &about,
        &mut graph,
        &sections,
        &pages,
        bytes.len() as u64,
        file,
    )?;
    Ok(Head {
        about,
        graph,
        pages,
        sections,
        digest,
    })
}

/// Everything that has to hold for a cut to be safe, whoever wrote the file.
fn check(
    about: &About,
    graph: &mut Graph,
    sections: &[SectionRow],
    pages: &[PageRow],
    start: u64,
    file: u64,
) -> Result<(), String> {
    let clusters = graph.clusters.len() as u32;
    let groups = graph.groups.len() as u32;
    if pages.len() != graph.groups.len() + 1 {
        return Err("it has the wrong number of pages".into());
    }
    if graph.coarsest == 0 || graph.coarsest > clusters {
        return Err("it has no coarsest level".into());
    }
    // Fine sides follow each other and use every cluster once.
    let mut next = graph.coarsest;
    for (g, group) in graph.groups.iter().enumerate() {
        if group.fine.0 != next || group.fine.1 <= next || group.fine.1 > clusters {
            return Err(format!("group {g} lists the wrong clusters"));
        }
        next = group.fine.1;
        if group.error < 0.0 || group.slide < 0.0 || group.turn < 0.0 || group.radius < 0.0 {
            return Err(format!("group {g} has an error below nought"));
        }
        for c in group.fine.0..group.fine.1 {
            graph.clusters[c as usize].user = g as u32;
        }
    }
    if next != clusters {
        return Err("some clusters belong to no group".into());
    }
    for (c, cluster) in graph.clusters.iter().enumerate() {
        if cluster.material as usize >= about.materials.len()
            || cluster.corners < 3
            || cluster.indices < 3
            || !cluster.indices.is_multiple_of(3)
            || (0..3).any(|k| cluster.low[k] > cluster.high[k])
            || (cluster.section != NONE && cluster.section as usize >= sections.len())
        {
            return Err(format!("cluster {c} can't be right"));
        }
        // Finer groups come first, so no group can end up over itself.
        if cluster.maker != NONE && (cluster.maker >= groups || cluster.maker >= cluster.user) {
            return Err(format!("cluster {c} is made by a group that isn't finer"));
        }
    }
    graph.link();
    for g in 0..groups {
        if graph.coarse_of(g).is_empty() {
            return Err(format!("group {g} has nothing to stand for it"));
        }
        let group = &graph.groups[g as usize];
        for &above in graph.above_of(g) {
            let over = &graph.groups[above as usize];
            let gap = (0..3)
                .map(|k| (over.centre[k] - group.centre[k]).powi(2))
                .sum::<f64>()
                .sqrt();
            if over.error < group.error
                || over.slide < group.slide
                || gap + group.radius > over.radius * (1.0 + 1e-9) + 1e-6
            {
                return Err(format!("group {above} claims less error than {g} under it"));
            }
        }
    }
    for section in sections {
        if section.groups.0 > section.groups.1 || section.groups.1 > groups {
            return Err("a section lists the wrong groups".into());
        }
    }
    let mut at = start;
    for (n, page) in pages.iter().enumerate() {
        if page.at != at || page.stored == 0 || page.stored > page.raw || page.raw > MOST_PAGE {
            return Err(format!("page {n} can't be right"));
        }
        at += page.stored as u64;
    }
    if at != file {
        return Err("the file has the wrong length".into());
    }
    Ok(())
}
