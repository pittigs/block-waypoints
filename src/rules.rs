//! The mod's rules in plain Rust, with no game types: what a waypoint is, how it is saved, and
//! which faces and edges a group of blocks shows.
use std::collections::{HashMap, HashSet};

pub type Pos = [i32; 3];

pub const MAX_WAYPOINTS: usize = 1000;
pub const MAX_BLOCKS: usize = 512;
pub const MAX_NAME: usize = 48;
pub const KEPT_DEATHS: usize = 5;
const HEADER: &str = "block_waypoints 1";

pub const PALETTE: [u32; 12] = [
    0x55FFFF, 0xFFAA00, 0x55FF55, 0xAA55FF, 0xFF77C8, 0xFFFF55, 0x5555FF, 0xFF5555, 0x00AA88,
    0xB97A4B, 0xFFFFFF, 0x888888,
];

/// Where a waypoint, or what a folder holds, shows; the later ones show less.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sight {
    #[default]
    All,
    /// On the maps, not in the world.
    Map,
    Off,
}
impl Sight {
    pub fn next(self) -> Self {
        match self {
            Self::All => Self::Map,
            Self::Map => Self::Off,
            Self::Off => Self::All,
        }
    }
    /// 0 and 1 are what files had before there was `Map`; an older version shows what it doesn't know.
    fn code(self) -> char {
        match self {
            Self::All => '0',
            Self::Off => '1',
            Self::Map => '2',
        }
    }
    fn parse(s: &str) -> Self {
        match s.trim_end_matches(TARGET) {
            "1" => Self::Off,
            "2" => Self::Map,
            _ => Self::All,
        }
    }
}
/// Follows the sight of the waypoint that is the target, where an older version reads over it.
const TARGET: char = 't';

/// The order of the waypoints within the list and its folders.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sort {
    Made,
    Near,
    Name,
    New,
}
impl Sort {
    pub const ALL: [Self; 4] = [Self::Made, Self::Near, Self::Name, Self::New];
}

#[derive(Clone, Debug, PartialEq)]
pub struct Waypoint {
    pub id: u32,
    pub name: String,
    pub dim: String,
    /// One block, or several for a group; never empty in a store.
    pub blocks: Vec<Pos>,
    /// 0xRRGGBB.
    pub color: u32,
    /// An item id, or empty for a plain coloured marker.
    pub icon: String,
    pub sight: Sight,
    pub folder: Option<u32>,
    pub death: bool,
}

impl Waypoint {
    /// Where the label floats: over the middle of the group, above its highest block.
    pub fn anchor(&self) -> [f64; 3] {
        let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
        for b in &self.blocks {
            for a in 0..3 {
                lo[a] = lo[a].min(b[a]);
                hi[a] = hi[a].max(b[a]);
            }
        }
        if self.blocks.is_empty() {
            return [0.0; 3];
        }
        [
            (lo[0] as f64 + hi[0] as f64 + 1.0) / 2.0,
            hi[1] as f64 + 1.5,
            (lo[2] as f64 + hi[2] as f64 + 1.0) / 2.0,
        ]
    }
    /// Whether feet at `at` are within `reach` blocks of it, with more room above and below.
    pub fn reached(&self, at: [f64; 3], reach: f64) -> bool {
        self.blocks.iter().any(|b| {
            let [x, y, z] = std::array::from_fn(|a| b[a] as f64 + 0.5 - at[a]);
            x.hypot(z) <= reach && y.abs() <= reach * 2.0
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub id: u32,
    pub name: String,
    pub parent: Option<u32>,
    pub sight: Sight,
    pub collapsed: bool,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Store {
    pub next_id: u32,
    pub folders: Vec<Folder>,
    pub waypoints: Vec<Waypoint>,
    pub last_death: Option<(String, Pos)>,
    /// The waypoint the player is on the way to: it always shows.
    pub target: Option<u32>,
    /// Only this one shows, until the world is left; not saved.
    pub solo: Option<u32>,
}

/// One line of the waypoint list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Row {
    Folder(u32, usize),
    Waypoint(u32, usize),
}

impl Store {
    pub fn new_id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }
    pub fn folder(&self, id: u32) -> Option<&Folder> {
        self.folders.iter().find(|f| f.id == id)
    }
    pub fn folder_mut(&mut self, id: u32) -> Option<&mut Folder> {
        self.folders.iter_mut().find(|f| f.id == id)
    }
    pub fn waypoint(&self, id: u32) -> Option<&Waypoint> {
        self.waypoints.iter().find(|w| w.id == id)
    }
    pub fn waypoint_mut(&mut self, id: u32) -> Option<&mut Waypoint> {
        self.waypoints.iter_mut().find(|w| w.id == id)
    }
    pub fn target(&self) -> Option<&Waypoint> {
        self.target.and_then(|id| self.waypoint(id))
    }
    pub fn solo(&self) -> Option<&Waypoint> {
        self.solo.and_then(|id| self.waypoint(id))
    }
    /// Its own sight, or that of a folder around it when that shows less.
    fn sight(&self, w: &Waypoint) -> Sight {
        let (mut sight, mut at) = (w.sight, w.folder);
        for _ in 0..2 {
            let Some(folder) = at.and_then(|id| self.folder(id)) else { break };
            sight = sight.max(folder.sight);
            at = folder.parent;
        }
        sight
    }
    fn shows(&self, w: &Waypoint, most: Sight) -> bool {
        self.target == Some(w.id) || self.solo().map_or_else(|| self.sight(w) <= most, |one| one.id == w.id)
    }
    /// Shown in the world.
    pub fn visible(&self, w: &Waypoint) -> bool {
        self.shows(w, Sight::All)
    }
    pub fn on_map(&self, w: &Waypoint) -> bool {
        self.shows(w, Sight::Map)
    }
    /// Takes a waypoint out of sight, whatever kept it there.
    pub fn hide(&mut self, id: u32) {
        self.target = self.target.filter(|t| *t != id);
        self.solo = self.solo.filter(|t| *t != id);
        if let Some(w) = self.waypoint_mut(id) {
            w.sight = Sight::Off;
        }
    }
    /// Goes back to `old`. What is no change to the waypoints stays: a death that came later, so
    /// it isn't added again, the target and the only one shown.
    pub fn restore(&mut self, old: Store) {
        let now = std::mem::replace(self, old);
        self.last_death = now.last_death;
        self.target = now.target;
        self.solo = now.solo;
    }

    /// These do one thing to several waypoints.
    pub fn move_all(&mut self, ids: &HashSet<u32>, folder: Option<u32>) {
        self.waypoints.iter_mut().filter(|w| ids.contains(&w.id)).for_each(|w| w.folder = folder);
    }
    pub fn color_all(&mut self, ids: &HashSet<u32>, color: u32) {
        self.waypoints.iter_mut().filter(|w| ids.contains(&w.id)).for_each(|w| w.color = color);
    }
    pub fn remove_all(&mut self, ids: &HashSet<u32>) {
        self.waypoints.retain(|w| !ids.contains(&w.id));
    }
    /// They go on to the next sight together; from different ones, all of them show.
    pub fn next_sight_all(&mut self, ids: &HashSet<u32>) {
        let mut all: Vec<&mut Waypoint> = self.waypoints.iter_mut().filter(|w| ids.contains(&w.id)).collect();
        let Some(first) = all.first().map(|w| w.sight) else { return };
        let to = if all.iter().all(|w| w.sight == first) { first.next() } else { Sight::All };
        all.iter_mut().for_each(|w| w.sight = to);
    }
    /// The waypoints in a folder and the folders in it.
    pub fn inside(&self, folder: u32) -> HashSet<u32> {
        let in_it = |id: u32| id == folder || self.folder(id).is_some_and(|f| f.parent == Some(folder));
        self.waypoints.iter().filter(|w| w.folder.is_some_and(in_it)).map(|w| w.id).collect()
    }
    /// Every folder with its depth, as the list has them.
    pub fn folder_tree(&self) -> Vec<(u32, usize)> {
        let under = |parent: Option<u32>| self.folders.iter().filter(move |f| f.parent == parent);
        under(None).flat_map(|f| std::iter::once((f.id, 0)).chain(under(Some(f.id)).map(|f| (f.id, 1)))).collect()
    }
    /// The visible waypoint that holds this block.
    pub fn at(&self, dim: &str, pos: Pos) -> Option<u32> {
        self.waypoints
            .iter()
            .find(|w| w.dim == dim && w.blocks.contains(&pos) && self.visible(w))
            .map(|w| w.id)
    }
    pub fn next_color(&self) -> u32 {
        PALETTE[self.waypoints.iter().filter(|w| !w.death).count() % 10]
    }
    /// `name`, numbered when a waypoint already has it.
    pub fn free_name(&self, name: &str) -> String {
        let taken = |n: &str| self.waypoints.iter().any(|w| w.name == n);
        if !taken(name) {
            return name.to_string();
        }
        (2..).map(|i| format!("{name} {i}")).find(|n| !taken(n)).unwrap_or_default()
    }
    /// None when the store is full. What is new is seen, also when only one was shown.
    pub fn add(&mut self, mut w: Waypoint) -> Option<u32> {
        if self.waypoints.len() >= MAX_WAYPOINTS || w.blocks.is_empty() {
            return None;
        }
        w.id = self.new_id();
        let id = w.id;
        self.solo = None;
        self.waypoints.push(w);
        Some(id)
    }
    /// Takes over what `other` has and this one doesn't. False when there is no room for all of it;
    /// then nothing is taken.
    pub fn join(&mut self, other: &Store) -> bool {
        let mut next = self.clone();
        let mut folders = HashMap::new();
        for f in other.folder_tree().into_iter().filter_map(|(id, _)| other.folder(id)) {
            let parent = f.parent.and_then(|id| folders.get(&id).copied());
            let same = next.folders.iter().find(|n| n.name == f.name && n.parent == parent).map(|n| n.id);
            let id = same.unwrap_or_else(|| {
                let id = next.new_id();
                next.folders.push(Folder { id, parent, ..f.clone() });
                id
            });
            folders.insert(f.id, id);
        }
        for w in &other.waypoints {
            let same = next.waypoints.iter().find(|n| n.name == w.name && n.dim == w.dim && n.blocks == w.blocks).map(|n| n.id);
            let folder = w.folder.and_then(|id| folders.get(&id).copied());
            let Some(id) = same.or_else(|| next.add(Waypoint { folder, ..w.clone() })) else { return false };
            if other.target == Some(w.id) && self.target.is_none() {
                next.target = Some(id);
            }
        }
        // The one joined is the one being played: its death is known already and gets no new waypoint.
        next.last_death = other.last_death.clone().or(next.last_death);
        *self = next;
        true
    }
    /// Adds a block to a group; false when it is there already or the group is full.
    pub fn paint(&mut self, id: u32, pos: Pos) -> bool {
        match self.waypoint_mut(id) {
            Some(w) if w.blocks.len() < MAX_BLOCKS && !w.blocks.contains(&pos) => {
                w.blocks.push(pos);
                true
            }
            _ => false,
        }
    }
    /// Takes a block out of a group, and the waypoint with its last block.
    pub fn erase(&mut self, id: u32, pos: Pos) -> bool {
        let Some(w) = self.waypoint_mut(id) else { return false };
        let before = w.blocks.len();
        w.blocks.retain(|b| *b != pos);
        let changed = w.blocks.len() != before;
        if w.blocks.is_empty() {
            self.waypoints.retain(|w| w.id != id);
        }
        changed
    }
    /// Removes a folder; what it held moves to the folder around it.
    pub fn remove_folder(&mut self, id: u32) {
        let parent = self.folder(id).and_then(|f| f.parent);
        self.folders.retain(|f| f.id != id);
        for f in self.folders.iter_mut().filter(|f| f.parent == Some(id)) {
            f.parent = parent;
        }
        for w in self.waypoints.iter_mut().filter(|w| w.folder == Some(id)) {
            w.folder = parent;
        }
    }
    /// The folders `id` may be put in: top-level ones, and only when it holds no folder itself.
    pub fn parents_for(&self, id: Option<u32>) -> Vec<u32> {
        if id.is_some() && self.folders.iter().any(|f| f.parent == id) {
            return Vec::new();
        }
        self.folders.iter().filter(|f| f.parent.is_none() && Some(f.id) != id).map(|f| f.id).collect()
    }
    /// Remembers a death; true when it was new and got a waypoint. Only the newest unrenamed
    /// ones named `name` stay.
    pub fn record_death(&mut self, dim: &str, pos: Pos, name: &str, make: bool) -> bool {
        let death = Some((dim.to_string(), pos));
        if self.last_death == death {
            return false;
        }
        self.last_death = death;
        if !make {
            return false;
        }
        while self.waypoints.iter().filter(|w| w.death && w.name == name).count() >= KEPT_DEATHS {
            let Some(i) = self.waypoints.iter().position(|w| w.death && w.name == name) else { break };
            self.waypoints.remove(i);
        }
        self.add(Waypoint {
            id: 0,
            name: name.to_string(),
            dim: dim.to_string(),
            blocks: vec![pos],
            color: 0xFF5555,
            icon: "minecraft:skeleton_skull".into(),
            sight: Sight::All,
            folder: None,
            death: true,
        })
        .is_some()
    }
    /// The list as shown: folders first, then loose waypoints. A search lists every match flat.
    pub fn rows(&self, search: &str, sort: Sort, here: Option<&(String, [f64; 3])>) -> Vec<Row> {
        let search = search.trim().to_lowercase();
        if !search.is_empty() {
            let hit = |w: &&Waypoint| w.name.to_lowercase().contains(&search);
            return self.sorted(sort, here).into_iter().filter(hit).map(|w| Row::Waypoint(w.id, 0)).collect();
        }
        let mut rows = Vec::new();
        self.push_level(&self.sorted(sort, here), None, 0, &mut rows);
        rows
    }
    fn sorted(&self, sort: Sort, here: Option<&(String, [f64; 3])>) -> Vec<&Waypoint> {
        let mut all: Vec<&Waypoint> = self.waypoints.iter().collect();
        match (sort, here) {
            (Sort::Made, _) | (Sort::Near, None) => {}
            (Sort::New, _) => all.reverse(),
            (Sort::Name, _) => all.sort_by_cached_key(|w| w.name.to_lowercase()),
            (Sort::Near, Some((dim, at))) => {
                // Whole blocks are enough; other dimensions come last.
                let far = |w: &Waypoint| w.anchor().iter().zip(at).map(|(a, b)| (a - b).powi(2)).sum::<f64>().sqrt() as u64;
                all.sort_by_cached_key(|w| if w.dim == *dim { far(w) } else { u64::MAX });
            }
        }
        all
    }
    fn push_level(&self, all: &[&Waypoint], parent: Option<u32>, depth: usize, rows: &mut Vec<Row>) {
        if depth > 2 {
            return;
        }
        for f in self.folders.iter().filter(|f| f.parent == parent) {
            rows.push(Row::Folder(f.id, depth));
            if !f.collapsed {
                self.push_level(all, Some(f.id), depth + 1, rows);
            }
        }
        for w in all.iter().filter(|w| w.folder == parent) {
            rows.push(Row::Waypoint(w.id, depth));
        }
    }

    pub fn save(&self) -> String {
        let opt = |v: Option<u32>| v.map_or("-".to_string(), |v| v.to_string());
        let mut out = format!("{HEADER}\nnext\t{}\n", self.next_id);
        if let Some((dim, p)) = &self.last_death {
            out += &format!("died\t{}\t{}\t{}\t{}\n", escape(dim), p[0], p[1], p[2]);
        }
        for f in &self.folders {
            out += &format!(
                "folder\t{}\t{}\t{}\t{}\t{}\n",
                f.id, opt(f.parent), f.sight.code(), f.collapsed as u8, escape(&f.name)
            );
        }
        for w in &self.waypoints {
            let blocks: Vec<String> =
                w.blocks.iter().map(|b| format!("{},{},{}", b[0], b[1], b[2])).collect();
            let target = if self.target == Some(w.id) { TARGET.to_string() } else { String::new() };
            out += &format!(
                "waypoint\t{}\t{}\t{}{target}\t{}\t{:06X}\t{}\t{}\t{}\t{}\n",
                w.id, opt(w.folder), w.sight.code(), w.death as u8, w.color,
                escape(&w.icon), escape(&w.dim), escape(&w.name), blocks.join(" ")
            );
        }
        out
    }
    /// The saved store and how many lines could not be read. None for something else's file.
    pub fn load(text: &str) -> Option<(Self, usize)> {
        let mut lines = text.lines();
        if lines.next()? != HEADER {
            return None;
        }
        let (mut store, mut bad) = (Store::default(), 0);
        for line in lines.filter(|l| !l.is_empty()) {
            let fields: Vec<&str> = line.split('\t').collect();
            if store.load_line(&fields).is_none() {
                bad += 1;
            }
        }
        store.repair();
        Some((store, bad))
    }
    fn load_line(&mut self, f: &[&str]) -> Option<()> {
        let opt = |s: &str| if s == "-" { Some(None) } else { s.parse().ok().map(Some) };
        match *f {
            ["next", n] => self.next_id = n.parse().ok()?,
            ["died", dim, x, y, z] => {
                self.last_death =
                    Some((unescape(dim), [x.parse().ok()?, y.parse().ok()?, z.parse().ok()?]));
            }
            ["folder", id, parent, sight, collapsed, name] => self.folders.push(Folder {
                id: id.parse().ok()?,
                parent: opt(parent)?,
                sight: Sight::parse(sight),
                collapsed: collapsed == "1",
                name: clean_name(&unescape(name)),
            }),
            ["waypoint", id, folder, sight, death, color, icon, dim, name, blocks] => {
                let mut list = Vec::new();
                for b in blocks.split(' ').take(MAX_BLOCKS) {
                    list.push(parse_pos(b)?);
                }
                if self.waypoints.len() >= MAX_WAYPOINTS {
                    return None;
                }
                let id = id.parse().ok()?;
                let color = parse_color(color)?;
                let folder = opt(folder)?;
                if sight.ends_with(TARGET) {
                    self.target = Some(id);
                }
                self.waypoints.push(Waypoint {
                    id,
                    folder,
                    sight: Sight::parse(sight),
                    death: death == "1",
                    color,
                    icon: unescape(icon),
                    dim: unescape(dim),
                    name: clean_name(&unescape(name)),
                    blocks: list,
                });
            }
            _ => return None,
        }
        Some(())
    }
    /// A hand-edited file may name folders that aren't there, nest them in a ring, or reuse ids.
    fn repair(&mut self) {
        let mut seen = HashSet::new();
        self.folders.retain(|f| seen.insert(f.id));
        self.waypoints.retain(|w| seen.insert(w.id));
        self.next_id = self.next_id.max(seen.iter().copied().max().unwrap_or(0));
        let top: HashSet<u32> =
            self.folders.iter().filter(|f| f.parent.is_none()).map(|f| f.id).collect();
        for f in &mut self.folders {
            f.parent = f.parent.filter(|p| top.contains(p));
        }
        let all: HashSet<u32> = self.folders.iter().map(|f| f.id).collect();
        for w in &mut self.waypoints {
            w.folder = w.folder.filter(|p| all.contains(p));
        }
    }
}

/// A place typed as `x z` or `x y z`, with spaces or commas between: its x, its y when it has one, its z.
pub fn parse_place(s: &str) -> Option<(i32, Option<i32>, i32)> {
    let parts = s.split(|c: char| c == ',' || c.is_whitespace()).filter(|p| !p.is_empty());
    let numbers: Option<Vec<i32>> = parts.map(|p| p.parse().ok().filter(|v| in_world(*v))).collect();
    match numbers?[..] {
        [x, z] => Some((x, None, z)),
        [x, y, z] => Some((x, Some(y), z)),
        _ => None,
    }
}
fn parse_pos(s: &str) -> Option<Pos> {
    let mut it = s.split(',').map(|v| v.parse::<i32>().ok());
    let pos = [it.next()??, it.next()??, it.next()??];
    (it.next().is_none() && pos.iter().all(|&v| in_world(v))).then_some(pos)
}
pub fn in_world(v: i32) -> bool {
    (-30_000_000..=30_000_000).contains(&v)
}
/// `55FFFF` or `#55ffff`.
pub fn parse_color(s: &str) -> Option<u32> {
    let s = s.trim().trim_start_matches('#');
    (s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(s, 16).ok())
        .flatten()
}
pub fn clean_name(s: &str) -> String {
    s.chars().filter(|c| !c.is_control() && *c != '§').take(MAX_NAME).collect::<String>().trim().into()
}
fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n").replace('\r', "\\r")
}
fn unescape(s: &str) -> String {
    let (mut out, mut it) = (String::new(), s.chars());
    while let Some(c) = it.next() {
        out.push(match c {
            '\\' => match it.next() {
                Some('t') => '\t',
                Some('n') => '\n',
                Some('r') => '\r',
                Some(c) => c,
                None => break,
            },
            c => c,
        });
    }
    out
}
/// A file name for a world: readable, and unique through the hash.
pub fn file_name(identity: &str) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for b in identity.bytes() {
        hash = (hash ^ b as u64).wrapping_mul(0x100000001b3);
    }
    let safe: String = identity
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' })
        .take(40)
        .collect();
    format!("w_{safe}_{hash:016x}.txt")
}
pub fn distance_text(blocks: f64) -> String {
    if blocks < 1000.0 { format!("{blocks:.0} m") } else { format!("{:.1} km", blocks / 1000.0) }
}

/// What a group of blocks shows: its outer faces and the edges between them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shape {
    pub quads: Vec<[Pos; 4]>,
    pub lines: Vec<[Pos; 2]>,
}

pub fn shape(blocks: &[Pos]) -> Shape {
    let set: HashSet<Pos> = blocks.iter().copied().collect();
    let mut out = Shape::default();
    for axis in 0..3 {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        for side in 0..2 {
            // Outer faces on this side, as (plane, u, v), joined into rectangles.
            let mut faces: Vec<[i32; 3]> = set
                .iter()
                .filter(|b| {
                    let mut n = **b;
                    n[axis] += side * 2 - 1;
                    !set.contains(&n)
                })
                .map(|b| [b[axis] + side, b[u], b[v]])
                .collect();
            faces.sort_unstable();
            let mut left: HashSet<[i32; 3]> = faces.iter().copied().collect();
            for [plane, u0, v0] in faces {
                if !left.contains(&[plane, u0, v0]) {
                    continue;
                }
                let mut v1 = v0 + 1;
                while left.contains(&[plane, u0, v1]) {
                    v1 += 1;
                }
                let mut u1 = u0 + 1;
                while (v0..v1).all(|v| left.contains(&[plane, u1, v])) {
                    u1 += 1;
                }
                for a in u0..u1 {
                    for b in v0..v1 {
                        left.remove(&[plane, a, b]);
                    }
                }
                out.quads.push([(u0, v0), (u0, v1), (u1, v1), (u1, v0)].map(|(a, b)| {
                    let mut p = [0; 3];
                    (p[axis], p[u], p[v]) = (plane, a, b);
                    p
                }));
            }
        }
        // Edges along this axis, by the four blocks around each: a flat surface has none.
        let mut candidates: Vec<[i32; 3]> = set
            .iter()
            .flat_map(|b| [(0, 0), (0, 1), (1, 0), (1, 1)].map(|(a, c)| [b[u] + a, b[v] + c, b[axis]]))
            .collect();
        candidates.sort_unstable();
        candidates.dedup();
        let mut run: Option<[i32; 4]> = None;
        let point = |a: i32, b: i32, along: i32| {
            let mut p = [0; 3];
            (p[u], p[v], p[axis]) = (a, b, along);
            p
        };
        for [a, b, along] in candidates {
            let has = |da: i32, db: i32| set.contains(&point(a + da, b + db, along));
            let around = [has(-1, -1), has(-1, 0), has(0, 0), has(0, -1)];
            let edge = match around.iter().filter(|x| **x).count() {
                1 | 3 => true,
                2 => around[0] == around[2],
                _ => false,
            };
            if !edge {
                continue;
            }
            match &mut run {
                Some(r) if r[0] == a && r[1] == b && r[3] == along => r[3] += 1,
                _ => {
                    if let Some(r) = run.replace([a, b, along, along + 1]) {
                        out.lines.push([point(r[0], r[1], r[2]), point(r[0], r[1], r[3])]);
                    }
                }
            }
        }
        if let Some(r) = run {
            out.lines.push([point(r[0], r[1], r[2]), point(r[0], r[1], r[3])]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wp(name: &str, blocks: &[Pos]) -> Waypoint {
        Waypoint {
            id: 0, name: name.into(), dim: "minecraft:overworld".into(), blocks: blocks.to_vec(),
            color: 0x55FFFF, icon: "minecraft:chest".into(), sight: Sight::All, folder: None, death: false,
        }
    }
    fn folder(id: u32, parent: Option<u32>) -> Folder {
        Folder { id, name: format!("f{id}"), parent, sight: Sight::All, collapsed: false }
    }

    #[test]
    fn one_block_is_a_cube() {
        let s = shape(&[[-1, 64, 3]]);
        assert_eq!((s.quads.len(), s.lines.len()), (6, 12));
    }
    #[test]
    fn a_row_of_blocks_is_one_box_without_inner_lines() {
        let s = shape(&[[0, 0, 0], [1, 0, 0], [2, 0, 0]]);
        assert_eq!((s.quads.len(), s.lines.len()), (6, 12));
        assert!(s.lines.contains(&[[0, 0, 0], [3, 0, 0]]));
    }
    #[test]
    fn an_l_of_blocks_has_the_outline_of_a_prism() {
        // An L prism has 6 corners at each end: 18 edges, and one of them is the inner corner.
        let s = shape(&[[0, 0, 0], [1, 0, 0], [0, 0, 1]]);
        assert_eq!(s.lines.len(), 18);
        let area: i32 = s.quads.iter().map(|q| {
            (0..3).map(|a| (q[2][a] - q[0][a]).abs()).filter(|d| *d > 0).product::<i32>()
        }).sum();
        assert_eq!(area, 14);
    }
    #[test]
    fn a_hole_keeps_its_faces() {
        let ring: Vec<Pos> = (0..9).filter(|i| *i != 4).map(|i| [i % 3, 0, i / 3]).collect();
        let area: i32 = shape(&ring).quads.iter().map(|q| {
            (0..3).map(|a| (q[2][a] - q[0][a]).abs()).filter(|d| *d > 0).product::<i32>()
        }).sum();
        assert_eq!(area, 8 + 8 + 12 + 4);
    }
    #[test]
    fn saves_and_loads_everything() {
        let mut s = Store::default();
        s.folders.push(folder(1, None));
        s.folders.push(folder(2, Some(1)));
        s.next_id = 2;
        let mut w = wp("Tab\there \\ über", &[[1, -64, -3], [2, -64, -3]]);
        w.folder = Some(2);
        s.add(w).unwrap();
        s.record_death("minecraft:the_nether", [5, 6, 7], "Death", true);
        s.waypoints[0].sight = Sight::Map;
        s.folders[1].sight = Sight::Off;
        s.target = Some(s.waypoints[1].id);
        let (mut back, bad) = Store::load(&s.save()).unwrap();
        assert_eq!(bad, 0);
        // Control characters are cleaned from names on the way in.
        assert_eq!(back.waypoints[0].name, "Tabhere \\ über");
        back.waypoints[0].name = s.waypoints[0].name.clone();
        assert_eq!(back, s);
    }
    #[test]
    fn a_damaged_file_keeps_its_good_lines() {
        let mut s = Store::default();
        s.add(wp("A", &[[0, 0, 0]])).unwrap();
        let text = s.save() + "waypoint\t9\t-\t0\t0\tnotacolor\t\tx\ty\t0,0,0\nfolder\t4\t4\t0\t0\tring\n";
        let (back, bad) = Store::load(&text).unwrap();
        assert_eq!((back.waypoints.len(), bad), (1, 1));
        assert_eq!(back.folders[0].parent, None);
        assert!(back.next_id >= 4);
        assert!(Store::load("something else").is_none());
        assert!(Store::load("").is_none());
    }
    #[test]
    fn hidden_folders_hide_what_they_hold() {
        let mut s = Store { folders: vec![folder(1, None), folder(2, Some(1))], next_id: 2, ..Store::default() };
        let mut w = wp("A", &[[0, 0, 0]]);
        w.folder = Some(2);
        let id = s.add(w).unwrap();
        assert!(s.visible(s.waypoint(id).unwrap()));
        s.folders[0].sight = Sight::Off;
        assert!(!s.visible(s.waypoint(id).unwrap()));
        assert_eq!(s.at("minecraft:overworld", [0, 0, 0]), None);
    }
    #[test]
    fn folders_nest_two_deep_and_keep_their_contents_when_removed() {
        let mut s = Store { folders: vec![folder(1, None), folder(2, Some(1)), folder(3, None)], next_id: 3, ..Store::default() };
        assert_eq!(s.parents_for(Some(1)), Vec::<u32>::new());
        assert_eq!(s.parents_for(Some(3)), vec![1]);
        let mut w = wp("A", &[[0, 0, 0]]);
        w.folder = Some(2);
        let id = s.add(w).unwrap();
        s.remove_folder(2);
        assert_eq!(s.waypoint(id).unwrap().folder, Some(1));
    }
    #[test]
    fn painting_adds_once_and_erasing_the_last_block_removes() {
        let mut s = Store::default();
        let id = s.add(wp("A", &[[0, 0, 0]])).unwrap();
        assert!(s.paint(id, [1, 0, 0]));
        assert!(!s.paint(id, [1, 0, 0]));
        assert!(s.erase(id, [0, 0, 0]));
        assert!(s.erase(id, [1, 0, 0]));
        assert!(s.waypoints.is_empty());
        let full: Vec<Pos> = (0..MAX_BLOCKS as i32).map(|x| [x, 0, 0]).collect();
        let id = s.add(wp("B", &full)).unwrap();
        assert!(!s.paint(id, [0, 9, 0]));
    }
    #[test]
    fn keeps_the_newest_five_deaths_but_never_a_renamed_one() {
        let mut s = Store::default();
        assert!(s.record_death("d", [0, 0, 0], "Death", true));
        assert!(!s.record_death("d", [0, 0, 0], "Death", true));
        s.waypoints[0].name = "Lava".into();
        for x in 1..=7 {
            assert!(s.record_death("d", [x, 0, 0], "Death", true));
        }
        assert_eq!(s.waypoints.len(), 6);
        assert_eq!(s.waypoints[0].name, "Lava");
        assert_eq!(s.waypoints[1].blocks[0][0], 3);
    }
    #[test]
    fn lists_folders_and_searches() {
        let mut s = Store { folders: vec![folder(1, None)], next_id: 1, ..Store::default() };
        let mut a = wp("Base", &[[0, 0, 0]]);
        a.folder = Some(1);
        let a = s.add(a).unwrap();
        let b = s.add(wp("Mine", &[[0, 0, 0]])).unwrap();
        assert_eq!(s.rows("", Sort::Made, None), vec![Row::Folder(1, 0), Row::Waypoint(a, 1), Row::Waypoint(b, 0)]);
        s.folders[0].collapsed = true;
        assert_eq!(s.rows("", Sort::Made, None).len(), 2);
        assert_eq!(s.rows("bas", Sort::Made, None), vec![Row::Waypoint(a, 0)]);
        assert_eq!(s.free_name("Base"), "Base 2");
    }
    #[test]
    fn sorts_within_folders() {
        let mut s = Store { folders: vec![folder(1, None)], next_id: 1, ..Store::default() };
        let mut add = |name: &str, x: i32, dim: &str, folder: Option<u32>| {
            s.add(Waypoint { dim: dim.into(), folder, ..wp(name, &[[x, 0, 0]]) }).unwrap()
        };
        let (b, c, a, nether) = (add("b", 9, "o", None), add("C", 1, "o", None), add("a", 50, "o", Some(1)), add("d", 0, "n", None));
        let here = Some(("o".to_string(), [0.0; 3]));
        let ids = |sort| -> Vec<u32> {
            s.rows("", sort, here.as_ref()).iter().map(|r| match r { Row::Folder(id, _) | Row::Waypoint(id, _) => *id }).collect()
        };
        assert_eq!(ids(Sort::Made), [1, a, b, c, nether]);
        assert_eq!(ids(Sort::Name), [1, a, b, c, nether]);
        assert_eq!(ids(Sort::Near), [1, a, c, b, nether]);
        assert_eq!(ids(Sort::New), [1, a, nether, c, b]);
    }
    #[test]
    fn map_only_target_and_solo_decide_what_shows() {
        let mut s = Store::default();
        let a = s.add(wp("A", &[[0, 0, 0]])).unwrap();
        let b = s.add(wp("B", &[[1, 0, 0]])).unwrap();
        let sees = |s: &Store, id| s.waypoint(id).map(|w| (s.visible(w), s.on_map(w))).unwrap();
        s.waypoint_mut(a).unwrap().sight = Sight::Map;
        assert_eq!((sees(&s, a), sees(&s, b)), ((false, true), (true, true)));
        s.solo = Some(a);
        assert_eq!((sees(&s, a), sees(&s, b)), ((true, true), (false, false)));
        s.target = Some(b);
        assert_eq!(sees(&s, b), (true, true));
        s.hide(b);
        assert_eq!((s.target, sees(&s, b)), (None, (false, false)));
        // One that is gone hides nothing, and a new one is seen.
        s.erase(a, [0, 0, 0]);
        s.hide(99);
        let c = s.add(wp("C", &[[2, 0, 0]])).unwrap();
        assert_eq!((s.solo, sees(&s, c)), (None, (true, true)));
    }
    #[test]
    fn undo_keeps_the_target_and_the_last_death() {
        let mut s = Store::default();
        let a = s.add(wp("A", &[[0, 0, 0]])).unwrap();
        let old = s.clone();
        s.target = Some(a);
        s.record_death("d", [0, 0, 0], "Death", false);
        s.waypoints.clear();
        s.restore(old);
        assert_eq!((s.target().map(|w| w.id), s.waypoints.len()), (Some(a), 1));
        assert!(!s.record_death("d", [0, 0, 0], "Death", true));
    }
    #[test]
    fn several_change_together() {
        let mut s = Store { folders: vec![folder(1, None), folder(2, Some(1)), folder(3, None)], next_id: 3, ..Store::default() };
        let ids: Vec<u32> = (0..3).map(|x| s.add(wp("A", &[[x, 0, 0]])).unwrap()).collect();
        let two: HashSet<u32> = ids[..2].iter().copied().collect();
        s.move_all(&two, Some(2));
        assert_eq!((s.inside(1), s.inside(3).len()), (two.clone(), 0));
        assert_eq!(s.folder_tree(), [(1, 0), (2, 1), (3, 0)]);
        s.waypoint_mut(ids[0]).unwrap().sight = Sight::Off;
        s.next_sight_all(&two);
        assert!(s.waypoints.iter().all(|w| w.sight == Sight::All));
        s.next_sight_all(&two);
        assert_eq!(s.waypoints.iter().map(|w| w.sight).collect::<Vec<_>>(), [Sight::Map, Sight::Map, Sight::All]);
        s.color_all(&two, 1);
        s.remove_all(&two);
        assert_eq!(s.waypoints.iter().map(|w| (w.id, w.color)).collect::<Vec<_>>(), [(ids[2], 0x55FFFF)]);
    }
    #[test]
    fn a_waypoint_is_reached_at_any_of_its_blocks() {
        let w = wp("A", &[[0, 64, 0], [20, 64, 0]]);
        assert!(w.reached([22.0, 60.0, 1.0], 4.0));
        assert!(!w.reached([10.0, 64.0, 0.0], 4.0));
        assert!(!w.reached([0.0, 90.0, 0.0], 4.0));
    }
    #[test]
    fn reads_typed_places() {
        assert_eq!(parse_place(" 10, -20 "), Some((10, None, -20)));
        assert_eq!(parse_place("1 64 3"), Some((1, Some(64), 3)));
        for bad in ["", "1", "1 2 3 4", "a 2", "1 30000001"] {
            assert_eq!(parse_place(bad), None, "{bad}");
        }
    }
    #[test]
    fn worlds_get_their_own_portable_file() {
        assert_ne!(file_name("server:a.b"), file_name("server:a:b"));
        assert!(file_name("local:Meine Wält/..").bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b)));
        assert_eq!(parse_color("#55ffff"), Some(0x55FFFF));
        assert_eq!(parse_color("+5ffff"), None);
    }

    #[test]
    fn stores_are_joined_without_doubles() {
        let point = |name: &str, x: i32, folder| Waypoint {
            id: 0, name: name.into(), dim: "d".into(), blocks: vec![[x, 0, 0]], color: 1, icon: String::new(),
            sight: Sight::Map, folder, death: false,
        };
        let folder = |id, name: &str, parent| Folder { id, name: name.into(), parent, sight: Sight::All, collapsed: false };
        let (mut a, mut b) = (Store::default(), Store::default());
        a.folders = vec![folder(1, "Farms", None)];
        a.next_id = 1;
        a.add(point("Home", 1, None));
        a.last_death = Some(("d".into(), [1; 3]));
        b.folders = vec![folder(1, "Trips", None), folder(2, "Farms", None), folder(3, "Far", Some(2))];
        b.next_id = 3;
        b.add(point("Home", 1, None));
        b.add(point("Home", 2, Some(1)));
        b.target = b.add(point("Cows", 3, Some(3)));
        b.last_death = Some(("d".into(), [2; 3]));
        assert!(a.join(&b));
        let names = |s: &Store| s.folders.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&a), ["Farms", "Trips", "Far"]);
        assert_eq!(a.waypoints.iter().map(|w| w.blocks[0][0]).collect::<Vec<_>>(), [1, 2, 3]);
        let cows = a.target().unwrap();
        let far = a.folder(cows.folder.unwrap()).unwrap();
        assert_eq!((&*cows.name, cows.sight, &*far.name, far.parent), ("Cows", Sight::Map, "Far", Some(1)));
        assert_eq!(a.last_death, b.last_death);
        // What was joined reads back, and joining it again changes nothing.
        assert_eq!(Store::load(&a.save()), Some((a.clone(), 0)));
        let before = a.clone();
        assert!(a.join(&b) && a == before);
        let mut full = Store::default();
        (0..MAX_WAYPOINTS as i32).for_each(|i| { full.add(point("x", i, None)); });
        let before = full.clone();
        assert!(!full.join(&b) && full == before);
    }
}
