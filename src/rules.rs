//! The mod's rules in plain Rust, with no game types: what a waypoint is, how it is saved, and
//! which faces and edges a group of blocks shows.
use std::collections::HashSet;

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
    pub hidden: bool,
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
}

#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub id: u32,
    pub name: String,
    pub parent: Option<u32>,
    pub hidden: bool,
    pub collapsed: bool,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Store {
    pub next_id: u32,
    pub folders: Vec<Folder>,
    pub waypoints: Vec<Waypoint>,
    pub last_death: Option<(String, Pos)>,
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
    /// Shown in the world: neither it nor a folder around it is hidden.
    pub fn visible(&self, w: &Waypoint) -> bool {
        if w.hidden {
            return false;
        }
        let mut at = w.folder;
        for _ in 0..2 {
            let Some(folder) = at.and_then(|id| self.folder(id)) else { break };
            if folder.hidden {
                return false;
            }
            at = folder.parent;
        }
        true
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
    /// False when the store is full.
    pub fn add(&mut self, mut w: Waypoint) -> Option<u32> {
        if self.waypoints.len() >= MAX_WAYPOINTS || w.blocks.is_empty() {
            return None;
        }
        w.id = self.new_id();
        let id = w.id;
        self.waypoints.push(w);
        Some(id)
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
            hidden: false,
            folder: None,
            death: true,
        })
        .is_some()
    }
    /// The list as shown: folders first, then loose waypoints. A search lists every match flat.
    pub fn rows(&self, search: &str) -> Vec<Row> {
        let search = search.trim().to_lowercase();
        if !search.is_empty() {
            let hit = |w: &&Waypoint| w.name.to_lowercase().contains(&search);
            return self.waypoints.iter().filter(hit).map(|w| Row::Waypoint(w.id, 0)).collect();
        }
        let mut rows = Vec::new();
        self.push_level(None, 0, &mut rows);
        rows
    }
    fn push_level(&self, parent: Option<u32>, depth: usize, rows: &mut Vec<Row>) {
        if depth > 2 {
            return;
        }
        for f in self.folders.iter().filter(|f| f.parent == parent) {
            rows.push(Row::Folder(f.id, depth));
            if !f.collapsed {
                self.push_level(Some(f.id), depth + 1, rows);
            }
        }
        for w in self.waypoints.iter().filter(|w| w.folder == parent) {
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
                f.id, opt(f.parent), f.hidden as u8, f.collapsed as u8, escape(&f.name)
            );
        }
        for w in &self.waypoints {
            let blocks: Vec<String> =
                w.blocks.iter().map(|b| format!("{},{},{}", b[0], b[1], b[2])).collect();
            out += &format!(
                "waypoint\t{}\t{}\t{}\t{}\t{:06X}\t{}\t{}\t{}\t{}\n",
                w.id, opt(w.folder), w.hidden as u8, w.death as u8, w.color,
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
            ["folder", id, parent, hidden, collapsed, name] => self.folders.push(Folder {
                id: id.parse().ok()?,
                parent: opt(parent)?,
                hidden: hidden == "1",
                collapsed: collapsed == "1",
                name: clean_name(&unescape(name)),
            }),
            ["waypoint", id, folder, hidden, death, color, icon, dim, name, blocks] => {
                let mut list = Vec::new();
                for b in blocks.split(' ').take(MAX_BLOCKS) {
                    list.push(parse_pos(b)?);
                }
                if self.waypoints.len() >= MAX_WAYPOINTS {
                    return None;
                }
                self.waypoints.push(Waypoint {
                    id: id.parse().ok()?,
                    folder: opt(folder)?,
                    hidden: hidden == "1",
                    death: death == "1",
                    color: parse_color(color)?,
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
            color: 0x55FFFF, icon: "minecraft:chest".into(), hidden: false, folder: None, death: false,
        }
    }
    fn folder(id: u32, parent: Option<u32>) -> Folder {
        Folder { id, name: format!("f{id}"), parent, hidden: false, collapsed: false }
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
        s.folders[0].hidden = true;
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
        assert_eq!(s.rows(""), vec![Row::Folder(1, 0), Row::Waypoint(a, 1), Row::Waypoint(b, 0)]);
        s.folders[0].collapsed = true;
        assert_eq!(s.rows("").len(), 2);
        assert_eq!(s.rows("bas"), vec![Row::Waypoint(a, 0)]);
        assert_eq!(s.free_name("Base"), "Base 2");
    }
    #[test]
    fn worlds_get_their_own_portable_file() {
        assert_ne!(file_name("server:a.b"), file_name("server:a:b"));
        assert!(file_name("local:Meine Wält/..").bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b)));
        assert_eq!(parse_color("#55ffff"), Some(0x55FFFF));
        assert_eq!(parse_color("+5ffff"), None);
    }
}
