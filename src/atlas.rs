//! The saved map in the game: it records the terrain the client holds, keeps it in files, and
//! draws the map screen and the markers of the corner map.
use crate::map::{self, Encoder, Region, SIDE, SURFACE, View};
use crate::picture::{Area, Job, Source};
use crate::players::{self, Deed};
use crate::rules::*;
use crate::ui::{Ui, icon};
use crate::{ID, Session, TOAST_MS, player_at, tr};
use mod_api::client::extras::Corner;
use mod_api::*;
use std::collections::{HashMap, HashSet};

/// Of the 4096 files and 1 GiB Horizon gives a mod for everything it keeps: the rest stays free
/// for the waypoints.
pub const MAX_FILES: usize = 3500;
pub const MAX_BYTES: u64 = 900 << 20;
/// Regions kept in memory; what is in sight or changed may go past it for a moment.
const KEPT: usize = 32;
const CHUNKS_A_TICK: usize = 4;
/// Of a layer; all of a chunk's blocks are read for it.
const LAYERS_A_TICK: usize = 2;
/// Of a cave layer, whose chunks are higher, and recorded besides the surface.
const CAVES_A_TICK: usize = 1;
const PICTURES_A_TICK: usize = 2;
/// A chunk that keeps changing is read again this many ticks later.
const AGAIN: u64 = 40;
const SAVE_EVERY: u64 = 1200;
/// Horizon waits for the disk on every write, which can cost a frame. So a file waits this long for
/// a screen to be open, where that goes unseen. Leaving the world writes too: only a crash loses it.
const PATIENCE: u64 = 4800;
/// Columns of a region prepared for its file in one tick.
const COLUMNS_A_TICK: usize = 16_384;
/// Markers the game draws on the corner map.
pub const CORNER_MARKERS: usize = 64;

/// Pictures of the map, for the player to take. They share Horizon's limits with everything else,
/// so there is room for only so many.
const PICTURES: &str = "pictures";
const MAX_PICTURES: usize = 200;
const MAX_PICTURE_BYTES: u64 = 64 << 20;
/// What a picture may take of a tick.
const PICTURE_MS: u64 = 6;
/// What deleting a map may take of a tick.
const CLEAR_MS: u64 = 6;
/// Points of a measured way.
const MAX_POINTS: usize = 200;

/// A region's x and z, and its layer.
type Place = [i32; 3];
const NETHER: &str = "minecraft:the_nether";
const OVERWORLD: &str = "minecraft:overworld";
const END: &str = "minecraft:the_end";
/// Names the dimension in its folder, whose own name has it only as a hash.
const NAME_FILE: &str = "dimension";

/// The chunks to read for one kind of map.
#[derive(Default)]
struct Queue {
    /// When each waiting chunk may be read.
    due: HashMap<[i32; 2], u64>,
    read: HashMap<[i32; 2], u64>,
}
impl Queue {
    fn changed(&mut self, chunk: [i32; 2], tick: u64) {
        let at = self.read.get(&chunk).map_or(tick, |t| (t + AGAIN).max(tick));
        self.due.entry(chunk).or_insert(at);
    }
    fn gone(&mut self, chunk: [i32; 2]) {
        self.due.remove(&chunk);
        self.read.remove(&chunk);
    }
    /// The next chunks to read, the nearest first.
    fn take(&mut self, here: [i64; 2], tick: u64, most: usize) -> Vec<[i32; 2]> {
        let far = |c: &[i32; 2]| (c[0] as i64 - here[0]).pow(2) + (c[1] as i64 - here[1]).pow(2);
        let mut ready: Vec<[i32; 2]> = self.due.iter().filter(|(_, t)| **t <= tick).map(|(c, _)| *c).collect();
        ready.sort_unstable_by_key(far);
        ready.truncate(most);
        for chunk in &ready {
            self.due.remove(chunk);
            self.read.insert(*chunk, tick);
        }
        ready
    }
}

#[derive(Default)]
struct Loaded {
    region: Option<Region>,
    unsaved: bool,
    /// Its file is there but could not be read, so it must not be written over.
    locked: bool,
    /// Chunks of the region whose picture is out of date.
    changed: HashSet<[u8; 2]>,
}

/// A region on its way to its file.
struct Writing {
    at: Place,
    encoder: Encoder,
    /// The file, once it is prepared.
    bytes: Option<Vec<u8>>,
}

/// One dimension's map.
#[derive(Default)]
pub struct Atlas {
    pub dim: String,
    folder: String,
    named: bool,
    /// The layer the player is in: in the Nether and in a cave; `SURFACE` elsewhere.
    layer: i32,
    followed: bool,
    under: map::Under,
    /// Layers are recorded and shown here; see `layers_on`.
    below: bool,
    files: HashSet<Place>,
    loaded: HashMap<Place, Loaded>,
    pictures: HashSet<Place>,
    step: usize,
    palette: Option<Box<[[u8; 4]; 256]>>,
    colors: HashMap<BlockState, u8>,
    /// The same by the state's name, as a chunk's sections have it.
    names: HashMap<String, u8>,
    cursor: Option<ChunkDeltaCursor>,
    resident: HashSet<[i32; 2]>,
    surface: Queue,
    deep: Queue,
    saving: Vec<Place>,
    saving_since: u64,
    writing: Option<Writing>,
    tick: u64,
    count: usize,
    bytes: u64,
    /// The files are full or can't be written: what is there is still shown.
    stopped: bool,
}

/// The map screen.
pub struct Screen {
    pub view: View,
    /// The map of a dimension the player is not in.
    other: Option<Atlas>,
    /// The dimension to change to; that reads files, so the tick does it.
    wanted: Option<String>,
    /// The place to go to, in that dimension.
    goal: Option<[f64; 3]>,
    /// The waypoint the map was opened for; it shows even when it is hidden.
    marked: Option<u32>,
    /// The player clicked on, and whether the map goes with them.
    player: Option<u128>,
    follow: bool,
    /// The dimensions there is something to see of.
    dims: Vec<String>,
    /// The chosen layer; None follows the player.
    layer: Option<i32>,
    /// The points of the way being measured.
    way: Option<Vec<[f64; 2]>>,
    /// The place that was searched for, and its dimension.
    pin: Option<(String, [i32; 2])>,
    pressed: Option<[f32; 2]>,
    last: [f32; 2],
    moved: bool,
}
impl Screen {
    pub fn new(at: [f64; 3]) -> Self {
        let view = View { center: [at[0], at[2]], zoom: 1.0, size: [0.0; 2] };
        Self {
            view, other: None, wanted: None, goal: None, marked: None, player: None, follow: false, dims: Vec::new(), layer: None,
            way: None, pin: None, pressed: None, last: [0.0; 2], moved: false,
        }
    }
}

fn picture_id(at: Place) -> String {
    format!("{ID}:map/{}_{}_{}", at[0], at[1], at[2])
}
/// Seen from above, the Nether is only its roof: it is mapped in layers.
fn layered(dim: &str) -> bool {
    dim == NETHER
}
/// Whether a dimension is mapped in layers. They show caves nobody has been in, and some servers
/// forbid that: on a server the player has to choose the Nether's, and everywhere those of caves.
fn layers_on(dim: &str, server: bool, nether: bool, caves: bool) -> bool {
    if layered(dim) { !server || nether } else { caves }
}
fn layers_wanted(host: &dyn ClientHost, identity: &str, dim: &str) -> bool {
    let on = |key| host.setting_bool(key).unwrap_or(false);
    layers_on(dim, crate::is_server(identity), on("nether"), on("caves"))
}
pub fn world_folder(world: &str) -> String {
    format!("map/{}", world.trim_end_matches(".txt"))
}
fn dim_folder(world: &str, dim: &str) -> String {
    // The world's file name is portable and its own already; the same rule names the dimension.
    format!("{}/{}", world_folder(world), file_name(dim).trim_end_matches(".txt"))
}
/// The dimensions with a map or waypoints, the player's among them.
fn dimensions(s: &Session, host: &dyn ClientHost) -> Vec<String> {
    let world = file_name(&s.identity);
    let folders = entries(host, &world_folder(&world));
    let mut all = vec![OVERWORLD.to_string(), NETHER.to_string(), END.to_string()];
    all.retain(|dim| folders.iter().any(|(name, _)| dim_folder(&world, dim).ends_with(&format!("/{name}"))));
    for (name, _) in &folders {
        let named = ConfigPath::new(&format!("{}/{name}/{NAME_FILE}", world_folder(&world))).ok();
        let named = named.and_then(|path| host.data_files().read(&path).ok()).and_then(|b| String::from_utf8(b).ok());
        all.extend(named);
    }
    all.extend(s.store.waypoints.iter().map(|w| w.dim.clone()));
    all.push(s.atlas.dim.clone());
    let mut seen = HashSet::new();
    all.retain(|dim| seen.insert(dim.clone()));
    all
}
/// Every map file's count and size, over all worlds.
pub fn usage(host: &dyn ClientHost) -> (usize, u64) {
    let (mut count, mut bytes) = (0, 0);
    let mut folders = vec!["map".to_string()];
    while let Some(folder) = folders.pop() {
        for (name, stat) in entries(host, &folder) {
            count += 1;
            bytes += stat.len;
            if stat.kind == ConfigEntryKind::Folder {
                folders.push(format!("{folder}/{name}"));
            }
        }
    }
    (count, bytes)
}
/// What one world's map takes.
#[derive(Clone)]
pub struct Stored {
    pub folder: String,
    pub files: usize,
    pub bytes: u64,
}
/// Every file in a folder and those in it, with its size.
pub fn files_in(host: &dyn ClientHost, folder: &str) -> Vec<(String, u64)> {
    let (mut files, mut folders) = (Vec::new(), vec![folder.to_string()]);
    while let Some(folder) = folders.pop() {
        for (name, stat) in entries(host, &folder) {
            let path = format!("{folder}/{name}");
            if stat.kind == ConfigEntryKind::Folder { folders.push(path) } else { files.push((path, stat.len)) }
        }
    }
    files
}
/// The maps of all worlds, the largest first.
pub fn stored(host: &dyn ClientHost) -> Vec<Stored> {
    let mut all: Vec<Stored> = entries(host, "map").into_iter().map(|(name, _)| {
        let folder = format!("map/{name}");
        let files = files_in(host, &folder);
        Stored { folder, files: files.len(), bytes: files.iter().map(|(_, len)| len).sum() }
    }).filter(|one| one.files > 0).collect();
    all.sort_by_key(|one| std::cmp::Reverse(one.bytes));
    all
}
/// A map being deleted, a few files a tick.
pub struct Clearing {
    files: Vec<(String, u64)>,
    /// The map of the world that is open: nothing is recorded until it is gone.
    own: bool,
}
/// Starts deleting a map that was asked for, or goes on with it, and keeps the list of maps. True
/// while the open world's map is on its way out.
fn clear(s: &mut Session, host: &mut dyn ClientHost, at: [f64; 3]) -> bool {
    if let Some(folder) = s.clear.take()
        && s.clearing.is_none()
    {
        let own = folder == world_folder(&file_name(&s.identity));
        if own {
            s.shooting = None;
            s.atlas.forget_pictures(host);
            leave_screen(s, host);
            s.atlas = Atlas::default();
            s.screen = Some(Screen::new(at));
        }
        s.clearing = Some(Clearing { files: files_in(host, &folder), own });
    }
    if let Some(clearing) = &mut s.clearing {
        let until = host.millis() + CLEAR_MS;
        let mut failed = false;
        while let Some((file, _)) = clearing.files.pop() {
            failed = !ConfigPath::new(&file).is_ok_and(|path| host.data_files().delete(&path).is_ok());
            if failed || host.millis() >= until {
                break;
            }
        }
        if !failed && !clearing.files.is_empty() {
            return clearing.own;
        }
        s.toast = Some((tr(host, if failed { "storage_failed" } else { "storage_done" }), host.millis() + 2 * TOAST_MS));
        s.clearing = None;
        s.stored = None;
        (s.atlas.count, s.atlas.bytes) = usage(host);
        s.atlas.stopped = false;
    }
    if s.stored.is_none() && s.ui.as_ref().is_some_and(Ui::is_storage) {
        s.stored = Some(stored(host));
    }
    false
}
fn entries(host: &dyn ClientHost, folder: &str) -> Vec<(String, ConfigStat)> {
    ConfigPath::new(folder).map_or_else(|_| Vec::new(), |path| entries_at(host, &path))
}
pub fn entries_at(host: &dyn ClientHost, path: &ConfigPath) -> Vec<(String, ConfigStat)> {
    let mut all: Vec<(String, ConfigStat)> = Vec::new();
    loop {
        let after = all.last().map(|(name, _)| name.clone());
        match host.data_files().list(path, after.as_deref(), 1024) {
            Ok(page) if !page.is_empty() => all.extend(page.into_iter().map(|e| (e.name, e.stat))),
            _ => return all,
        }
    }
}

impl Atlas {
    fn open(host: &dyn ClientHost, world: &str, dim: &str) -> Self {
        let folder = dim_folder(world, dim);
        let inside = entries(host, &folder);
        let regions = |inside: &[(String, ConfigStat)], layer: i32| -> Vec<Place> {
            inside.iter().filter_map(|(name, _)| map::parse_file_name(name)).map(|[x, z]| [x, z, layer]).collect()
        };
        let layers = inside.iter().filter_map(|(name, _)| name.strip_prefix('y')?.parse::<i32>().ok());
        let mut files: HashSet<Place> = layers.flat_map(|k| regions(&entries(host, &format!("{folder}/y{k}")), k)).collect();
        if !layered(dim) {
            files.extend(regions(&inside, SURFACE));
        }
        let named = inside.iter().any(|(name, _)| name == NAME_FILE);
        let (count, bytes) = usage(host);
        let palette = std::array::from_fn(|i| host.block_states().map_color_rgba(i as u8).unwrap_or_default());
        Self {
            dim: dim.to_string(), layer: if layered(dim) { 0 } else { SURFACE }, folder, named, files, count, bytes, step: 1, palette: Some(Box::new(palette)),
            ..Self::default()
        }
    }
    fn path(&self, [x, z, layer]: Place) -> Option<ConfigPath> {
        let below = if layer == SURFACE { String::new() } else { format!("/y{layer}") };
        ConfigPath::new(&format!("{}{below}/{}", self.folder, map::file_name([x, z]))).ok()
    }
    /// The layers there is a map of, the lowest first.
    fn layers(&self) -> Vec<i32> {
        if !self.below {
            return vec![SURFACE];
        }
        let mut all: Vec<i32> = self.files.iter().chain(self.loaded.keys()).map(|at| at[2]).collect();
        if !layered(&self.dim) {
            all.push(SURFACE);
        }
        all.sort_unstable();
        all.dedup();
        all
    }
    /// The region, from memory or its file. A damaged file counts as unseen terrain.
    fn load(&mut self, host: &dyn ClientHost, at: Place) -> &mut Loaded {
        if !self.loaded.contains_key(&at) {
            let mut entry = Loaded::default();
            if self.files.contains(&at)
                && let Some(path) = self.path(at)
            {
                match host.data_files().read(&path) {
                    Ok(bytes) => entry.region = Region::decode(&bytes),
                    Err(e) => entry.locked = e != ConfigFileError::NotFound,
                }
            }
            self.loaded.insert(at, entry);
        }
        self.loaded.entry(at).or_default()
    }
    /// The top block's y where the map knows it and has it in memory.
    fn height(&self, x: i32, z: i32, layer: i32) -> Option<i32> {
        let [rx, rz] = map::region_of(x, z);
        self.loaded.get(&[rx, rz, layer])?.region.as_ref()?.height(map::cell_of(x, z))
    }

    /// Which chunks came, changed or went since the last tick.
    fn watch(&mut self, host: &dyn ClientHost) {
        let Some(level) = host.client_session().client_level() else { return };
        let Some(news) = host.level_chunk_deltas(level, self.cursor) else { return };
        self.cursor = Some(news.cursor);
        if news.full {
            self.resident.clear();
            self.surface.due.clear();
            self.deep.due.clear();
        }
        let queues = [(&mut self.surface, !layered(&self.dim)), (&mut self.deep, self.layer != SURFACE)];
        let mut queues: Vec<&mut Queue> = queues.into_iter().filter(|(_, used)| *used).map(|(q, _)| q).collect();
        for chunk in &news.changes {
            if !chunk.loaded {
                self.resident.remove(&chunk.pos);
                queues.iter_mut().for_each(|q| q.gone(chunk.pos));
                continue;
            }
            // The first row of the chunk to the south is shaded by this one.
            let south = [chunk.pos[0], chunk.pos[1] + 1];
            if self.resident.insert(chunk.pos) && self.resident.contains(&south) {
                for q in &mut queues {
                    q.due.entry(south).or_insert(self.tick);
                }
            }
            queues.iter_mut().for_each(|q| q.changed(chunk.pos, self.tick));
        }
    }

    fn record(&mut self, host: &dyn ClientHost, near: [f64; 3]) {
        let here = [near[0], near[2]].map(|v| (v / 16.0).floor() as i64);
        for chunk in self.surface.take(here, self.tick, CHUNKS_A_TICK) {
            self.read_chunk(host, chunk);
        }
        let most = if layered(&self.dim) { LAYERS_A_TICK } else { CAVES_A_TICK };
        for chunk in self.deep.take(here, self.tick, most) {
            self.read_layer(host, chunk);
        }
    }
    /// The layer the player's feet are in, or the surface; a new one is recorded from what is loaded.
    fn follow(&mut self, host: &dyn ClientHost, at: [f64; 3], records: bool) {
        let y = at[1].floor() as i32;
        let layer = if !self.below {
            SURFACE
        } else if layered(&self.dim) {
            map::layer_of(y, (self.followed && self.layer != SURFACE).then_some(self.layer))
        } else if records {
            let now = under_ground(host, &self.dim, at);
            match self.under.update(now) {
                true if now => map::layer_of(y, (self.layer != SURFACE).then_some(self.layer)),
                // Just out of the cave: its map stays until it is sure.
                true => self.layer,
                false => SURFACE,
            }
        } else {
            SURFACE
        };
        self.followed = true;
        if layer != self.layer {
            self.layer = layer;
            self.deep = Queue::default();
            if layer != SURFACE {
                self.deep.due = self.resident.iter().map(|chunk| (*chunk, self.tick)).collect();
            }
        }
    }
    /// The region to record into, unless the files are full.
    fn region(&mut self, host: &dyn ClientHost, at: Place) -> Option<&mut Loaded> {
        let known = self.files.contains(&at) || self.loaded.get(&at).is_some_and(|l| l.region.is_some());
        if !known && (self.count >= MAX_FILES || self.bytes >= MAX_BYTES) {
            self.stopped = true;
            return None;
        }
        let entry = self.load(host, at);
        entry.region.get_or_insert_with(Region::new);
        Some(entry)
    }

    /// Records the player's layer of a chunk.
    fn read_layer(&mut self, host: &dyn ClientHost, chunk: [i32; 2]) {
        let Some(level) = host.client_session().client_level() else { return };
        let Some(sections) = host.chunk(level, chunk).and_then(|c| c.sections(host)) else { return };
        let [x0, z0] = chunk.map(|v| v * 16);
        let layer = self.layer;
        let Some(lowest) = sections.iter().map(|s| s.y).min() else { return };
        // The colour of every block up to the layer's top, 0 for air and what has none.
        let mut blocks = vec![0u8; ((layer - lowest + 1).max(0) as usize) << 12];
        for section in sections.iter().filter(|s| s.y <= layer && s.non_empty_blocks > 0) {
            let mut first = vec![None; section.block_palette.len()];
            for (i, p) in section.blocks.iter().enumerate() {
                if let Some(at) = first.get_mut(*p as usize)
                    && at.is_none()
                {
                    *at = Some(i as i32);
                }
            }
            // The game names the palette's states; the colour is asked for by a place that has one.
            let colors: Vec<u8> = section.block_palette.iter().zip(&first).map(|(name, at)| {
                if let Some(id) = self.names.get(name) {
                    return *id;
                }
                let Some(i) = *at else { return 0 };
                let place = [x0 + (i & 15), section.y * 16 + (i >> 8), z0 + (i >> 4 & 15)];
                let Some(state) = level.block_state(host, place) else { return 0 };
                let id = host.block_states().map_color(state).unwrap_or(0);
                self.names.insert(name.clone(), id);
                id
            }).collect();
            let from = ((section.y - lowest) as usize) << 12;
            for (to, p) in blocks[from..from + 4096].iter_mut().zip(&section.blocks) {
                *to = colors.get(*p as usize).copied().unwrap_or(0);
            }
        }
        let low = lowest * 16;
        let block = |x: usize, y: i32, z: usize| {
            let i = ((y - low) as usize) << 8 | z << 4 | x;
            blocks.get(i).copied().unwrap_or(0)
        };
        let (bottom, top) = (layer * map::LAYER, layer * map::LAYER + map::LAYER - 1);
        let [rx, rz] = map::region_of(x0, z0);
        let Some(entry) = self.region(host, [rx, rz, layer]) else { return };
        let Some(region) = &mut entry.region else { return };
        let mut changed = false;
        for z in 0..16 {
            for x in 0..16 {
                let (wx, wz) = (x0 + x as i32, z0 + z as i32);
                let floor = map::floor_below(|y| block(x, y, z) == 0, bottom.max(low), top, low);
                let (color, y) = match floor {
                    Some(y) => {
                        let id = block(x, y, z);
                        // Beside rock there is no slope to shade.
                        let north = (map::region_of(wx, wz - 1) == [rx, rz])
                            .then(|| region.floor(map::cell_of(wx, wz - 1)))
                            .flatten();
                        (id << 2 | map::shade(id, wx, wz, y, north, 0), y)
                    }
                    // Under the lava sea and in flooded caves there is no open place; the liquid is
                    // what is to be seen.
                    None if matches!(block(x, top, z), map::LAVA | map::WATER) => (block(x, top, z) << 2, top),
                    None => (map::ROCK << 2, top),
                };
                changed |= region.set(map::cell_of(wx, wz), color, y as i16);
            }
        }
        if changed {
            entry.unsaved = true;
            entry.changed.insert(chunk.map(|v| v.rem_euclid(SIDE as i32 / 16) as u8));
        }
    }

    fn color(&mut self, host: &dyn ClientHost, state: BlockState) -> u8 {
        *self.colors.entry(state).or_insert_with(|| host.block_states().map_color(state).unwrap_or(0))
    }

    fn read_chunk(&mut self, host: &dyn ClientHost, chunk: [i32; 2]) {
        let [x0, z0] = chunk.map(|v| v * 16);
        // One more row in the north, for the shade.
        let places: Vec<(i32, i32)> = (-1..16).flat_map(|z| (0..16).map(move |x| (x0 + x, z0 + z))).collect();
        let Ok(tops) = host.client_surface_columns(&places, Heightmap::WorldSurface) else { return };
        let level = host.client_session().client_level();
        let mut columns: Vec<Option<(u8, i32)>> = Vec::with_capacity(places.len());
        for (top, (x, z)) in tops.iter().zip(&places) {
            let Some(top) = top else {
                columns.push(None);
                continue;
            };
            let (mut id, mut y) = (self.color(host, top.block), top.height - 1);
            // Glass and the like have no colour of their own: what is below shows.
            for _ in 0..64 {
                if id != 0 {
                    break;
                }
                y -= 1;
                let Some(state) = level.and_then(|l| l.block_state(host, [*x, y, *z])) else { break };
                id = self.color(host, state);
            }
            columns.push((id != 0).then_some((id, y)));
        }
        let floor = if columns.iter().flatten().any(|c| c.0 == map::WATER) {
            host.client_surface_heights(&places, Heightmap::OceanFloor).unwrap_or_default()
        } else {
            Vec::new()
        };
        let [rx, rz] = map::region_of(x0, z0);
        let Some(entry) = self.region(host, [rx, rz, SURFACE]) else { return };
        let Some(region) = &mut entry.region else { return };
        let mut changed = false;
        for i in 16..places.len() {
            let ((x, z), Some(top)) = (places[i], &tops[i]) else { continue };
            let (color, y) = match columns[i] {
                Some((id, y)) => {
                    let depth = floor.get(i).copied().flatten().map_or(0, |f| y + 1 - f);
                    let north = columns[i - 16].map(|c| c.1);
                    (id << 2 | map::shade(id, x, z, y, north, depth), y)
                }
                None => (0, top.height - 1),
            };
            changed |= region.set(map::cell_of(x, z), color, y.clamp(-32768, 32767) as i16);
        }
        if changed {
            entry.unsaved = true;
            entry.changed.insert(chunk.map(|v| v.rem_euclid(SIDE as i32 / 16) as u8));
        }
    }

    /// Writes one region; false when that failed.
    fn save(&mut self, host: &dyn ClientHost, at: Place) -> bool {
        let Some(path) = self.path(at) else { return false };
        let Some(entry) = self.loaded.get_mut(&at).filter(|l| l.unsaved && !l.locked) else { return true };
        let Some(region) = &entry.region else { return true };
        let bytes = region.encode();
        if host.data_files().write(&path, &bytes).is_err() {
            return false;
        }
        entry.unsaved = false;
        self.written(host, at, bytes.len());
        true
    }
    fn written(&mut self, host: &dyn ClientHost, at: Place, bytes: usize) {
        if !self.named
            && let Ok(path) = ConfigPath::new(&format!("{}/{NAME_FILE}", self.folder))
        {
            let _ = host.data_files().write(&path, self.dim.as_bytes());
            self.named = true;
        }
        if self.files.insert(at) {
            self.count += 1;
            self.bytes += bytes as u64;
        }
    }
    /// Saves the waiting regions bit by bit, one after the other; false when one could not be written.
    fn save_some(&mut self, host: &dyn ClientHost) -> bool {
        let Some(writing) = &mut self.writing else {
            let Some(at) = self.saving.pop() else { return true };
            if let Some(entry) = self.loaded.get_mut(&at).filter(|l| l.unsaved && !l.locked)
                && let Some(region) = &entry.region
            {
                self.writing = Some(Writing { at, encoder: Encoder::new(region), bytes: None });
                // What changes from here on is saved the next time.
                entry.unsaved = false;
            }
            return true;
        };
        if writing.bytes.is_none() {
            writing.bytes = writing.encoder.step(COLUMNS_A_TICK);
            return true;
        }
        if self.tick - self.saving_since < PATIENCE && host.current_screen().is_none() {
            return true;
        }
        let Some(Writing { at, bytes: Some(bytes), .. }) = self.writing.take() else { return true };
        if self.path(at).is_some_and(|path| host.data_files().write(&path, &bytes).is_ok()) {
            self.written(host, at, bytes.len());
            return true;
        }
        if let Some(entry) = self.loaded.get_mut(&at) {
            entry.unsaved = true;
        }
        false
    }
    /// Writes everything; before the world or the dimension is left.
    pub fn save_all(&mut self, host: &dyn ClientHost) {
        if let Some(Writing { at, .. }) = self.writing.take()
            && let Some(entry) = self.loaded.get_mut(&at)
        {
            entry.unsaved = true;
        }
        let all: Vec<Place> = self.loaded.keys().copied().collect();
        for at in all {
            self.save(host, at);
        }
    }

    fn forget_pictures(&mut self, host: &mut dyn ClientHost) {
        for at in self.pictures.drain() {
            if let Ok(id) = Identifier::parse(&picture_id(at)) {
                let _ = host.free_dynamic_texture(&id);
            }
        }
    }
    /// Makes the pictures the screen looks at, a few a tick, and refreshes changed ones.
    fn paint(&mut self, host: &mut dyn ClientHost, view: &View, layer: i32) {
        let step = if view.zoom < 0.5 { 2 } else { 1 };
        if step != self.step || self.pictures.iter().next().is_some_and(|at| at[2] != layer) {
            self.forget_pictures(host);
            self.step = step;
        }
        let Some(palette) = self.palette.clone() else { return };
        let mut left = PICTURES_A_TICK;
        for [x, z] in view.regions() {
            let at = [x, z, layer];
            let Ok(id) = Identifier::parse(&picture_id(at)) else { continue };
            if self.pictures.contains(&at) {
                let Some(entry) = self.loaded.get_mut(&at) else { continue };
                let Some(region) = &entry.region else { continue };
                for c in entry.changed.drain() {
                    let from = c.map(|v| v as usize * 16);
                    let pixels = region.picture(from, 16, step, &palette);
                    let _ = host.update_dynamic_texture_region(&id, from.map(|v| (v / step) as u32), [(16 / step) as u32; 2], &pixels);
                }
                continue;
            }
            if left == 0 || !(self.files.contains(&at) || self.loaded.contains_key(&at)) {
                continue;
            }
            left -= 1;
            let entry = self.load(host, at);
            let Some(region) = &entry.region else { continue };
            let side = (SIDE / step) as u32;
            let pixels = region.picture([0, 0], SIDE, step, &palette);
            entry.changed.clear();
            if host.create_dynamic_texture(&id, side, side, &pixels).is_ok() {
                self.pictures.insert(at);
            }
        }
    }
    /// Lets go of saved regions far from `near`.
    fn trim(&mut self, near: [f64; 2]) {
        if self.loaded.len() <= KEPT {
            return;
        }
        let mid = near.map(|v| v / SIDE as f64 - 0.5);
        let far = |r: &Place| (r[0] as f64 - mid[0]).powi(2) + (r[1] as f64 - mid[1]).powi(2);
        let writing = self.writing.as_ref().map(|w| w.at);
        let spare = self.loaded.iter().filter(|(at, l)| !l.unsaved && writing != Some(**at)).map(|(at, _)| *at);
        if let Some(at) = spare.max_by(|a, b| far(a).total_cmp(&far(b))) {
            self.loaded.remove(&at);
        }
    }
}

/// Whether the player is in the dark with solid ground overhead. Deep water is dark too, but has
/// no ground above it; the End is dark everywhere.
fn under_ground(host: &dyn ClientHost, dim: &str, at: [f64; 3]) -> bool {
    let [x, y, z] = at.map(|v| v.floor() as i32);
    let Some(level) = host.client_session().client_level().filter(|_| dim != END) else { return false };
    let ground = host.client_surface_heights(&[(x, z)], Heightmap::OceanFloor);
    let ground = ground.ok().and_then(|all| all.first().copied().flatten());
    ground.is_some_and(|top| y + 1 < top) && level.brightness(host, LightLayer::Sky, [x, y + 1, z]) == Some(0)
}

/// Once a tick: the map follows the player's dimension, records, saves and keeps the screen's pictures.
pub fn tick(s: &mut Session, host: &mut dyn ClientHost) {
    let Some((dim, at)) = player_at(host) else { return };
    if clear(s, host, at) {
        return;
    }
    if s.atlas.dim != dim {
        close(s, host);
        s.atlas = Atlas::open(host, &file_name(&s.identity), &dim);
        if let Some(screen) = &mut s.screen {
            *screen = Screen::new(at);
        }
    }
    if s.screen.as_ref().is_some_and(|screen| screen.dims.is_empty()) {
        let dims = dimensions(s, host);
        if let Some(screen) = &mut s.screen {
            screen.dims = dims;
        }
    }
    s.atlas.below = layers_wanted(host, &s.identity, &dim);
    change_dimension(s, host, at);
    follow_player(s);
    make_picture(s, host);
    let atlas = &mut s.atlas;
    atlas.tick += 1;
    let records = !atlas.stopped && host.setting_bool("map_save").unwrap_or(true);
    atlas.follow(host, at, records);
    if records {
        atlas.watch(host);
        atlas.record(host, at);
        if atlas.stopped {
            s.toast = Some((tr(host, "map_full"), host.millis() + 4 * TOAST_MS));
        }
    }
    if atlas.tick.is_multiple_of(SAVE_EVERY) && atlas.saving.is_empty() && atlas.writing.is_none() {
        atlas.saving_since = atlas.tick;
        atlas.saving = atlas.loaded.iter().filter(|(_, l)| l.unsaved).map(|(at, _)| *at).collect();
    }
    if !atlas.save_some(host) && !atlas.stopped {
        atlas.stopped = true;
        s.toast = Some((tr(host, "not_saved"), host.millis() + 4 * TOAST_MS));
    }
    match &mut s.screen {
        Some(screen) if screen.view.size[0] > 0.0 => {
            let view = screen.view;
            if let Some(other) = &mut screen.other {
                atlas.forget_pictures(host);
                atlas.trim([at[0], at[2]]);
                other.paint(host, &view, screen.layer.unwrap_or(other.layer));
                other.trim(view.center);
            } else {
                atlas.paint(host, &view, screen.layer.unwrap_or(atlas.layer));
                atlas.trim(view.center);
            }
        }
        _ => {
            atlas.forget_pictures(host);
            atlas.trim([at[0], at[2]]);
        }
    }
}
/// Shows the dimension that was asked for, at the place that belongs to the one in the middle now.
fn change_dimension(s: &mut Session, host: &mut dyn ClientHost, me: [f64; 3]) {
    let Some(screen) = &mut s.screen else { return };
    if let Some(to) = screen.wanted.take() {
        show_dimension(screen, &mut s.atlas, host, &s.identity, to, me);
    }
    if let Some([x, y, z]) = screen.goal.take() {
        screen.view.center = [x, z];
        let atlas = screen.other.as_ref().unwrap_or(&s.atlas);
        let layer = if layered(&atlas.dim) { map::layer_of(y.floor() as i32, None) } else { SURFACE };
        screen.layer = (layer != atlas.layer && atlas.layers().contains(&layer)).then_some(layer);
    }
}
fn show_dimension(screen: &mut Screen, own: &mut Atlas, host: &mut dyn ClientHost, identity: &str, to: String, me: [f64; 3]) {
    let from = screen.other.as_ref().map_or(&own.dim, |o| &o.dim).clone();
    let home = (to == own.dim).then_some([me[0], me[2]]);
    screen.view.center = map::through_portal(&from, &to, screen.view.center).or(home).unwrap_or_default();
    screen.layer = None;
    screen.way = screen.way.take().map(|_| Vec::new());
    if let Some(mut other) = screen.other.take() {
        other.forget_pictures(host);
    }
    screen.player = None;
    screen.follow = false;
    if to != own.dim {
        let mut other = Atlas::open(host, &file_name(identity), &to);
        other.below = layers_wanted(host, identity, &to);
        // The layer most is known of.
        let count = |k: &i32| other.files.iter().filter(|at| at[2] == *k).count();
        if layered(&to) {
            other.layer = other.layers().into_iter().max_by_key(count).unwrap_or(0);
        }
        own.forget_pictures(host);
        screen.other = Some(other);
    }
}
/// Opens the map at a waypoint.
pub fn show(s: &mut Session, w: &Waypoint) {
    let mut at = w.anchor();
    at[1] -= 1.5;
    let now = looked_at(s).0.dim.clone();
    let screen = s.screen.get_or_insert_with(|| Screen::new(at));
    screen.wanted = (now != w.dim).then(|| w.dim.clone());
    screen.goal = Some(at);
    screen.marked = Some(w.id);
    screen.player = None;
    screen.follow = false;
    s.ui = None;
}
/// Goes to a place in the dimension the map shows.
pub fn go(s: &mut Session, [x, z]: [i32; 2]) {
    let dim = looked_at(s).0.dim.clone();
    if let Some(screen) = &mut s.screen {
        screen.view.center = [x as f64 + 0.5, z as f64 + 0.5];
        screen.pin = Some((dim, [x, z]));
        screen.player = None;
        screen.follow = false;
        s.ui = None;
    }
}
/// Keeps a followed player in the middle.
fn follow_player(s: &mut Session) {
    let Some(uuid) = s.screen.as_ref().filter(|screen| screen.follow).and_then(|screen| screen.player) else { return };
    let at = players::find(s, uuid).filter(|o| o.known != players::Known::Direction).map(|o| o.at);
    if let Some(screen) = &mut s.screen {
        match at {
            Some(at) => screen.view.center = at,
            None => screen.follow = false,
        }
    }
}

/// Which part of the map a picture shows.
#[derive(Clone, Copy, PartialEq)]
pub enum Shot {
    Seen,
    Whole,
}
pub struct Shooting {
    job: Job,
    path: ConfigPath,
    /// What the pictures already there take.
    used: u64,
}
/// Starts a picture that was asked for, or goes on with one. It goes on when the screen closes.
fn make_picture(s: &mut Session, host: &mut dyn ClientHost) {
    if let Some(shot) = s.shot.take()
        && s.shooting.is_none()
    {
        match start_picture(s, host, shot) {
            Ok(shooting) => {
                s.shooting = Some(shooting);
                s.toast = Some((tr(host, "picture_works"), host.millis() + 4 * TOAST_MS));
            }
            Err(why) => s.toast = Some((tr(host, why), host.millis() + 2 * TOAST_MS)),
        }
    }
    let Some(shooting) = &mut s.shooting else { return };
    let load = |path: &ConfigPath| host.data_files().read(path).ok().and_then(|bytes| Region::decode(&bytes));
    let until = host.millis() + PICTURE_MS;
    let file = loop {
        if let Some(file) = shooting.job.step(load) {
            break file;
        }
        if host.millis() >= until {
            return;
        }
    };
    let fits = shooting.used + file.len() as u64 <= MAX_PICTURE_BYTES;
    let text = if !fits {
        tr(host, "picture_full")
    } else if host.data_files().write(&shooting.path, &file).is_err() {
        tr(host, "picture_failed")
    } else {
        host.open_folder(ClientFolder::Data);
        tr(host, "picture_done").replace("%s", shooting.path.as_str())
    };
    s.toast = Some((text, host.millis() + 4 * TOAST_MS));
    s.shooting = None;
}
fn start_picture(s: &Session, host: &dyn ClientHost, shot: Shot) -> Result<Shooting, &'static str> {
    let screen = s.screen.as_ref().ok_or("picture_failed")?;
    let (atlas, layer) = looked_at(s);
    let there = entries(host, PICTURES);
    let used = there.iter().map(|(_, stat)| stat.len).sum();
    if there.len() >= MAX_PICTURES || used >= MAX_PICTURE_BYTES {
        return Err("picture_full");
    }
    let known: HashSet<[i32; 2]> =
        atlas.files.iter().chain(atlas.loaded.keys()).filter(|at| at[2] == layer).map(|at| [at[0], at[1]]).collect();
    let (area, large) = match shot {
        Shot::Whole => (Area::around(known.iter().copied()), 1),
        Shot::Seen => {
            let corner = |at| screen.view.to_world(at).map(|v| v.floor().clamp(-3e7, 3e7) as i32);
            let to = corner(screen.view.size).map(|v| v + 1);
            (Some(Area { from: corner([0.0; 2]), to }), screen.view.zoom.max(1.0) as usize)
        }
    };
    let area = area.ok_or("picture_empty")?;
    let inside = |at: &[i32; 2]| {
        let corner = at.map(|v| v * SIDE as i32);
        (0..2).all(|a| corner[a] < area.to[a] && corner[a] + SIDE as i32 > area.from[a])
    };
    let sources: HashMap<[i32; 2], Source> = known.into_iter().filter(inside).filter_map(|[x, z]| {
        // What is in memory can be newer than its file.
        let at = [x, z, layer];
        let source = match atlas.loaded.get(&at).and_then(|l| l.region.as_ref()) {
            Some(region) => Source::Memory(region.clone()),
            None => Source::File(atlas.path(at)?),
        };
        Some(([x, z], source))
    }).collect();
    if sources.is_empty() {
        return Err("picture_empty");
    }
    let palette = atlas.palette.as_ref().ok_or("picture_failed")?;
    let job = Job::new(sources, area, large, palette).ok_or("picture_large")?;
    let dim: String = atlas.dim.rsplit(':').next().unwrap_or_default().chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).take(40).collect();
    let free = (1..).map(|n| format!("{dim}_{n}.png")).find(|name| !there.iter().any(|(n, _)| n == name));
    let path = ConfigPath::new(&format!("{PICTURES}/{}", free.unwrap_or_default())).map_err(|_| "picture_failed")?;
    Ok(Shooting { job, path, used })
}

/// Lets go of the other dimension's pictures, when the map screen closes.
pub fn leave_screen(s: &mut Session, host: &mut dyn ClientHost) {
    if let Some(other) = s.screen.as_mut().and_then(|screen| screen.other.as_mut()) {
        other.forget_pictures(host);
    }
    s.screen = None;
}
/// The map on the screen, and its layer.
fn looked_at(s: &Session) -> (&Atlas, i32) {
    let screen = s.screen.as_ref();
    let atlas = screen.and_then(|screen| screen.other.as_ref()).unwrap_or(&s.atlas);
    (atlas, screen.and_then(|screen| screen.layer).unwrap_or(atlas.layer))
}

/// Saves and lets go of everything the game holds for the map.
pub fn close(s: &mut Session, host: &mut dyn ClientHost) {
    if let Some(other) = s.screen.as_mut().and_then(|screen| screen.other.as_mut()) {
        other.forget_pictures(host);
    }
    s.atlas.save_all(host);
    s.atlas.forget_pictures(host);
}

/// The corner map's settings, when it is on.
pub fn corner(host: &dyn ClientHost) -> Option<Minimap> {
    if !host.setting_bool("corner").unwrap_or(false) {
        return None;
    }
    let number = |key: &str, or: f64| host.setting_f64(key).unwrap_or(or) as f32;
    let corners = [Corner::TopRight, Corner::TopLeft, Corner::BottomRight, Corner::BottomLeft];
    Some(Minimap {
        corner: corners[host.setting_choice("corner_at").unwrap_or(0).min(3) as usize],
        size: number("corner_size", 96.0).clamp(48.0, 192.0),
        blocks_per_pixel: number("corner_zoom", 1.0).clamp(0.5, 4.0),
        rotate: host.setting_bool("corner_turn").unwrap_or(false),
        round: host.setting_bool("corner_round").unwrap_or(false),
    })
}
/// The nearest waypoints, for whichever mod's corner map the game draws.
pub fn corner_markers(s: &Session, host: &dyn ClientHost, markers: &mut Vec<MinimapMarker>) {
    let Some((dim, at)) = player_at(host) else { return };
    let names = host.setting_bool("corner_names").unwrap_or(false);
    // The way to a target in the other dimension leads to where the portal would be.
    if let Some((w, [x, z])) = across(s, &dim) {
        let mut marker = MinimapMarker::new([x, z]);
        marker.dimension = Some(dim.clone());
        marker.rgb = w.color;
        marker.clamp_to_edge = true;
        if names {
            marker.label = w.name.chars().take(12).collect();
        }
        markers.push(marker);
    }
    let mut near: Vec<(f64, &Waypoint)> = shown(s, &dim)
        .map(|w| (w, w.anchor()))
        .map(|(w, a)| ((a[0] - at[0]).powi(2) + (a[2] - at[2]).powi(2), w))
        .collect();
    // The target comes first, so it is never the one too many.
    near.sort_by(|a, b| (s.store.target != Some(a.1.id)).cmp(&(s.store.target != Some(b.1.id))).then(a.0.total_cmp(&b.0)));
    for (_, w) in near.into_iter().take(CORNER_MARKERS) {
        let a = w.anchor();
        let mut marker = MinimapMarker::new([a[0], a[2]]);
        marker.dimension = Some(w.dim.clone());
        marker.rgb = w.color;
        marker.clamp_to_edge = true;
        if names {
            marker.label = w.name.chars().take(12).collect();
        }
        markers.push(marker);
    }
}
fn shown<'a>(s: &'a Session, dim: &'a str) -> impl Iterator<Item = &'a Waypoint> {
    s.store.waypoints.iter().filter(move |w| w.dim == dim && s.store.on_map(w))
}
/// The target when it is on the other side of a portal, and the place that belongs to it in `dim`.
pub fn across<'a>(s: &'a Session, dim: &str) -> Option<(&'a Waypoint, [f64; 2])> {
    let w = s.store.target()?;
    let a = w.anchor();
    Some((w, map::through_portal(&w.dim, dim, [a[0], a[2]])?))
}

/// The buttons at the left of the map.
#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Find,
    Measure,
    Storage,
    Worlds,
}
/// Each with its place, its icon and the text that tells what it does.
fn tools(s: &Session) -> Vec<(Tool, [f32; 4], &'static str, &'static str)> {
    let mut all = vec![
        (Tool::Find, "minecraft:spyglass", "find_tool"),
        (Tool::Measure, "minecraft:lead", "measure_tool"),
        (Tool::Storage, "minecraft:chest", "storage_tool"),
    ];
    if crate::is_server(&s.identity) {
        all.push((Tool::Worlds, "minecraft:grass_block", "worlds_tool"));
    }
    all.into_iter().enumerate().map(|(i, (tool, icon, text))| (tool, [3.0, 46.0 + 22.0 * i as f32, 20.0, 20.0], icon, text)).collect()
}
/// Opens the search over the map.
pub fn find(s: &mut Session) {
    if s.screen.is_some() && s.ui.is_none() {
        s.ui = Some(Ui::find());
    }
}
fn press_tool(s: &mut Session, tool: Tool) {
    match tool {
        Tool::Find => find(s),
        Tool::Measure => {
            if let Some(screen) = &mut s.screen {
                screen.way = if screen.way.is_some() { None } else { Some(Vec::new()) };
                screen.player = None;
            }
        }
        Tool::Storage => s.ui = Some(Ui::storage(s)),
        Tool::Worlds => s.ui = Some(Ui::worlds()),
    }
}
/// The way being measured, on to the cursor; its length goes with the lines at the top left.
fn draw_way(s: &Session, host: &dyn ClientHost, draw: &mut dyn DrawContext, view: &View, mouse: Option<[f32; 2]>) -> Option<String> {
    let mut way = s.screen.as_ref()?.way.clone()?;
    way.extend(mouse.map(|at| view.to_world(at)));
    let at: Vec<[f32; 2]> = way.iter().map(|p| view.to_screen(*p)).collect();
    for (wide, color) in [(2.0, 0xFF000000), (1.0, crate::ui::TARGET)] {
        for p in at.windows(2) {
            let (dx, dy) = (p[1][0] - p[0][0], p[1][1] - p[0][1]);
            let long = dx.hypot(dy);
            if long > 0.0 {
                let (nx, ny) = (-dy / long * wide, dx / long * wide);
                draw.quad([[p[0][0] + nx, p[0][1] + ny], [p[1][0] + nx, p[1][1] + ny], [p[1][0] - nx, p[1][1] - ny], [p[0][0] - nx, p[0][1] - ny]], color);
            }
        }
        for [x, y] in &at {
            let r = wide + 1.0;
            draw.fill([x - r, y - r, 2.0 * r, 2.0 * r], color);
        }
    }
    let dim = &looked_at(s).0.dim;
    let mut text = format!("{}: {:.0}", tr(host, "measure"), map::length(&way));
    let other = if dim == NETHER { OVERWORLD } else { NETHER };
    let there: Option<Vec<[f64; 2]>> = way.iter().map(|p| map::through_portal(dim, other, *p)).collect();
    if let Some(there) = there {
        text += &format!("  {}: {:.0}", dimension_name(host, other), map::length(&there));
    }
    Some(text)
}

const BAR: f32 = 26.0;
const ICON: f32 = 12.0;

/// Which of the buttons under the map makes a picture.
const PICTURE: usize = 3;

/// The buttons under the map: their place and label.
fn buttons(host: &dyn ClientHost, size: [f32; 2]) -> [([f32; 4], String); 5] {
    let on = tr(host, if host.setting_bool("corner").unwrap_or(false) { "corner_on" } else { "corner_off" });
    let labels = [tr(host, "map_here"), tr(host, "title"), format!("{}: {on}", tr(host, "map_corner")), tr(host, "map_picture"), tr(host, "done")];
    let width = ((size[0] - 8.0) / 5.0).min(110.0);
    let left = (size[0] - 5.0 * width) / 2.0;
    let mut i = -1.0;
    labels.map(|label| {
        i += 1.0;
        ([left + i * width + 2.0, size[1] - 23.0, width - 4.0, 20.0], label)
    })
}
#[derive(Clone, Copy, PartialEq)]
enum Top {
    Dimension,
    Lower,
    Layer,
    Higher,
}
/// The buttons above the map: the dimension, and the layer where it has some.
fn top_buttons(s: &Session, host: &dyn ClientHost, width: f32) -> Vec<(Top, [f32; 4], String, bool)> {
    let (atlas, layer) = looked_at(s);
    let mut all = Vec::new();
    let mut right = width - 4.0;
    let mut add = |what, wide: f32, label: String, on| {
        right -= wide;
        all.push((what, [right, 3.0, wide - 2.0, 18.0], label, on));
    };
    let more = s.screen.as_ref().is_some_and(|screen| screen.dims.len() > 1);
    add(Top::Dimension, 92.0, dimension_name(host, &atlas.dim), more);
    let layers = atlas.layers();
    if (layered(&atlas.dim) && atlas.below) || layers.len() > 1 || layer != SURFACE {
        let follows = s.screen.as_ref().is_some_and(|screen| screen.layer.is_none() && screen.other.is_none());
        let auto = if follows { format!(" ({})", tr(host, "map_auto")) } else { String::new() };
        add(Top::Higher, 20.0, "+".to_string(), layers.iter().any(|k| *k > layer));
        let name = if layer == SURFACE {
            tr(host, "map_surface")
        } else {
            format!("Y {}..{}", layer * map::LAYER, layer * map::LAYER + map::LAYER - 1)
        };
        add(Top::Layer, 112.0, format!("{name}{auto}"), !follows);
        add(Top::Lower, 20.0, "-".to_string(), layers.iter().any(|k| *k < layer));
    }
    all
}
fn dimension_name(host: &dyn ClientHost, dim: &str) -> String {
    match dim {
        OVERWORLD => tr(host, "dim_overworld"),
        NETHER => tr(host, "dim_nether"),
        END => tr(host, "dim_end"),
        _ => dim.rsplit(':').next().unwrap_or_default().replace('_', " "),
    }
}
fn press_top(s: &mut Session, what: Top, button: i32) {
    let (atlas, layer) = looked_at(s);
    let (dim, layers) = (atlas.dim.clone(), atlas.layers());
    let Some(screen) = &mut s.screen else { return };
    match what {
        Top::Dimension => {
            let n = screen.dims.len();
            let now = screen.dims.iter().position(|d| *d == dim).unwrap_or(0);
            let next = if button == 0 { now + 1 } else { now + n.max(1) - 1 };
            screen.wanted = screen.dims.get(next % n.max(1)).filter(|d| **d != dim).cloned();
        }
        Top::Lower => screen.layer = layers.into_iter().rev().find(|k| *k < layer).or(screen.layer),
        Top::Higher => screen.layer = layers.into_iter().find(|k| *k > layer).or(screen.layer),
        Top::Layer => screen.layer = None,
    }
}
fn inside(r: [f32; 4], at: [f32; 2]) -> bool {
    at[0] >= r[0] && at[0] < r[0] + r[2] && at[1] >= r[1] && at[1] < r[1] + r[3]
}
/// The waypoint under the cursor.
fn hovered(s: &Session, view: &View, mouse: [f32; 2]) -> Option<u32> {
    let reach = ICON / 2.0 + 1.0;
    shown(s, &looked_at(s).0.dim)
        .filter_map(|w| {
            let a = w.anchor();
            let p = view.to_screen([a[0], a[2]]);
            let (dx, dy) = ((p[0] - mouse[0]).abs(), (p[1] - mouse[1]).abs());
            (dx <= reach && dy <= reach).then_some((dx + dy, w.id))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id)| id)
}

pub fn draw(s: &mut Session, host: &dyn ClientHost, draw: &mut dyn DrawContext, mouse: [f32; 2]) {
    let [w, h] = draw.size();
    let Some(screen) = &mut s.screen else { return };
    screen.view.size = [w, h - BAR];
    let view = screen.view;
    draw.fill([0.0, 0.0, w, h], 0xFF10151A);
    let _ = draw.push_clip([0.0, 0.0, w, h - BAR]);
    let side = (SIDE as f64 * view.zoom) as f32;
    let (atlas, layer) = looked_at(s);
    let texels = (SIDE / atlas.step.max(1)) as f32;
    for [rx, rz] in view.regions() {
        let at = [rx, rz, layer];
        if atlas.pictures.contains(&at) {
            let [x, y] = view.to_screen([rx, rz].map(|v| v as f64 * SIDE as f64));
            draw.sprite(&picture_id(at), [0.0, 0.0, texels, texels], [x, y, side, side], None);
        }
    }
    let hover = (mouse[1] < h - BAR).then(|| hovered(s, &view, mouse)).flatten();
    let names = host.setting_bool("names").unwrap_or(true) && view.zoom >= 2.0;
    let on_view = |p: [f32; 2]| p[0] > -60.0 && p[1] > -20.0 && p[0] < w + 60.0 && p[1] < h + 20.0;
    for p in shown(s, &looked_at(s).0.dim) {
        // From near, the blocks themselves show.
        if view.zoom >= 2.0 {
            let places: HashSet<[i32; 2]> = p.blocks.iter().map(|b| [b[0], b[2]]).collect();
            for at in places {
                let [x, y] = view.to_screen(at.map(f64::from));
                if on_view([x, y]) {
                    draw.fill([x, y, view.zoom as f32, view.zoom as f32], 0xB0000000 | p.color);
                }
            }
        }
    }
    let mut last = None;
    let frame = |draw: &mut dyn DrawContext, at: [f32; 2], color: u32| {
        let side = ICON + 6.0;
        draw.fill([at[0] - side / 2.0, at[1] - side / 2.0, side, side], color);
    };
    for p in shown(s, &looked_at(s).0.dim) {
        let a = p.anchor();
        let at = view.to_screen([a[0], a[2]]);
        if s.store.target == Some(p.id) {
            frame(draw, at, crate::ui::TARGET);
        }
        if hover == Some(p.id) {
            last = Some((p, at));
        } else if on_view(at) {
            marker(host, draw, p, at, names);
        }
    }
    let dim = looked_at(s).0.dim.clone();
    // The waypoint the map was opened for, in a white frame.
    let marked = s.screen.as_ref().and_then(|screen| screen.marked).and_then(|id| s.store.waypoint(id));
    if let Some(p) = marked.filter(|p| p.dim == dim) {
        let a = p.anchor();
        let at = view.to_screen([a[0], a[2]]);
        frame(draw, at, 0xFFFFFFFF);
        marker(host, draw, p, at, true);
    }
    if let Some((p, at)) = last {
        marker(host, draw, p, at, true);
    }
    if let Some((p, place)) = across(s, &dim) {
        let at = view.to_screen(place);
        frame(draw, at, 0xFFC77DFF);
        marker(host, draw, p, at, true);
    }
    if let Some((_, [x, z])) = s.screen.as_ref().and_then(|screen| screen.pin.as_ref()).filter(|(of, _)| *of == dim) {
        let [px, py] = view.to_screen([*x as f64 + 0.5, *z as f64 + 0.5]);
        for (r, color) in [(1.5, 0xFF000000), (0.5, 0xFFFFFFFF)] {
            draw.fill([px - 8.0 - r, py - r, 16.0 + 2.0 * r, 2.0 * r], color);
            draw.fill([px - r, py - 8.0 - r, 2.0 * r, 16.0 + 2.0 * r], color);
        }
    }
    let over_tool = tools(s).into_iter().find(|(_, r, _, _)| inside(*r, mouse));
    let free = mouse[0] >= 0.0 && mouse[1] < h - BAR && over_tool.is_none();
    let way = draw_way(s, host, draw, &view, free.then_some(mouse));
    if dim == s.atlas.dim {
        players::draw(s, host, draw, view);
    }
    if let (Some((here, at)), Some([yaw, _])) = (player_at(host), host.local_rotation()) {
        let at = [at[0], at[2]];
        // In the other dimension: where a portal from here comes out.
        let (place, color) = if here == dim { (Some(at), 0xFFFFFFFF) } else { (map::through_portal(&here, &dim, at), 0xFFC77DFF) };
        if let Some(place) = place {
            arrow(draw, view.to_screen(place), yaw.to_radians(), color);
        }
    }
    let atlas = looked_at(s).0;
    if layered(&atlas.dim) && !atlas.below {
        let text = crate::ui::fit(draw, &tr(host, "nether_off"), w - 16.0);
        let width = draw.text_width(&text);
        draw.fill([(w - width) / 2.0 - 4.0, 30.0, width + 8.0, 13.0], 0xE0141A20);
        draw.text(&text, [(w - width) / 2.0, 33.0], 0xFFFFFFFF, true);
    }
    let _ = draw.pop_clip();

    draw.fill([0.0, h - BAR, w, BAR], 0xE0141A20);
    for (r, label) in buttons(host, [w, h]) {
        let label = crate::ui::fit(draw, &label, r[2] - 6.0);
        let _ = draw.widget_button(r, &Text::literal(label), true, inside(r, mouse));
    }
    for (_, r, label, on) in top_buttons(s, host, w) {
        let label = crate::ui::fit(draw, &label, r[2] - 6.0);
        let _ = draw.widget_button(r, &Text::literal(label), on, on && inside(r, mouse));
    }
    for (tool, r, item, _) in tools(s) {
        if tool == Tool::Measure && way.is_some() {
            draw.fill([r[0] - 1.0, r[1] - 1.0, r[2] + 2.0, r[3] + 2.0], crate::ui::TARGET);
        }
        let _ = draw.widget_button(r, &Text::literal(""), true, inside(r, mouse));
        icon(host, draw, item, 0xFFFFFF, [r[0] + 3.0, r[1] + 3.0], 14.0);
    }
    let mut line = |text: &str, y: f32| {
        let width = draw.text_width(text);
        draw.fill([2.0, y, width + 6.0, 12.0], 0x90000000);
        draw.text(text, [5.0, y + 2.0], 0xFFFFFFFF, true);
    };
    if inside([0.0, 0.0, w, h - BAR], mouse) {
        let [x, z] = view.to_world(mouse).map(|v| v.floor() as i32);
        let (atlas, layer) = looked_at(s);
        match atlas.height(x, z, layer) {
            Some(y) => line(&format!("{x} {y} {z}"), 2.0),
            None => line(&format!("{x} {z}"), 2.0),
        }
        let across = if dim == NETHER { OVERWORLD } else { NETHER };
        if let Some(at) = map::through_portal(&dim, across, [x, z].map(f64::from)) {
            let [x, z] = at.map(|v| v.floor() as i32);
            line(&format!("{}: {x} {z}", dimension_name(host, across)), 15.0);
        }
    }
    let over_picture = inside(buttons(host, [w, h])[PICTURE].0, mouse);
    if let Some(way) = &way {
        line(way, 28.0);
    }
    let hint = match over_tool {
        Some((.., text)) => text,
        None if over_picture => "map_picture_hint",
        None if way.is_some() => "measure_hint",
        None => "map_hint",
    };
    line(&tr(host, hint), h - BAR - 14.0);
    if let Some(card) = player_card(s, host) {
        let [x, y, wide, _] = card.area;
        draw.fill(card.area, 0xE0141A20);
        for (i, text) in card.lines.iter().enumerate() {
            let room = wide - if i == 0 { 22.0 } else { 8.0 };
            let text = crate::ui::fit(draw, text, room);
            draw.text(&text, [x + 4.0, y + 4.0 + 11.0 * i as f32], if i == 0 { 0xFFFFFFFF } else { 0xFFA8B4C0 }, true);
        }
        for (_, r, label, on) in card.buttons {
            let label = crate::ui::fit(draw, &label, r[2] - 4.0);
            let _ = draw.widget_button(r, &Text::literal(label), on, on && inside(r, mouse));
        }
    }
    // The game draws its own layers, where messages show otherwise, under the map.
    if let Some((text, until)) = &s.toast
        && host.millis() < *until
    {
        let text = crate::ui::fit(draw, text, w - 16.0);
        let width = draw.text_width(&text);
        draw.fill([(w - width) / 2.0 - 4.0, h - BAR - 32.0, width + 8.0, 13.0], 0xE0141A20);
        draw.text(&text, [(w - width) / 2.0, h - BAR - 29.0], 0xFFFFFFFF, true);
    }
}
fn player_card(s: &Session, host: &dyn ClientHost) -> Option<players::Card> {
    let screen = s.screen.as_ref()?;
    players::card(s, host, screen.player?, screen.follow, screen.view.size[0])
}
/// A click on the card of a player; false beside it.
fn press_card(s: &mut Session, host: &dyn ClientHost, mouse: [f32; 2], button: i32) -> bool {
    let Some(card) = player_card(s, host).filter(|card| inside(card.area, mouse)) else { return false };
    let hit = card.buttons.into_iter().find(|(_, r, _, on)| *on && button == 0 && inside(*r, mouse));
    let Some((deed, ..)) = hit else { return true };
    match deed {
        Deed::Waypoint => {
            let (atlas, layer) = looked_at(s);
            let found = s.screen.as_ref().and_then(|screen| screen.player).and_then(|uuid| players::find(s, uuid));
            let (Some(o), Some((dim, me))) = (found, player_at(host)) else { return true };
            let [x, z] = o.at.map(|v| v.floor() as i32);
            let y = o.y.or_else(|| atlas.height(x, z, layer)).unwrap_or(me[1].floor() as i32);
            // The `~` stays in the name of a place that is not exact.
            let name = clean_name(&players::label(o));
            s.ui = Some(Ui::new_waypoint(s, &name, dim, [x, y, z]).over_map());
        }
        Deed::Follow => {
            if let Some(screen) = &mut s.screen {
                screen.follow = !screen.follow;
            }
        }
        Deed::Close => {
            if let Some(screen) = &mut s.screen {
                (screen.player, screen.follow) = (None, false);
            }
        }
    }
    true
}
fn marker(host: &dyn ClientHost, draw: &mut dyn DrawContext, p: &Waypoint, at: [f32; 2], name: bool) {
    let [x, y] = [at[0] - ICON / 2.0, at[1] - ICON / 2.0];
    draw.fill([x - 1.0, y - 1.0, ICON + 2.0, ICON + 2.0], 0xFF000000 | p.color);
    draw.fill([x, y, ICON, ICON], 0xFF20262C);
    icon(host, draw, &p.icon, p.color, [x, y], ICON);
    if name {
        let width = draw.text_width(&p.name);
        draw.fill([at[0] - width / 2.0 - 2.0, y + ICON + 2.0, width + 4.0, 10.0], 0xA0000000);
        draw.text(&p.name, [at[0] - width / 2.0, y + ICON + 3.0], 0xFF000000 | p.color, true);
    }
}
/// The player, pointing where they look; yaw 0 is south, down on the map.
fn arrow(draw: &mut dyn DrawContext, at: [f32; 2], yaw: f32, color: u32) {
    let (dx, dy) = (-yaw.sin(), yaw.cos());
    for (size, argb) in [(1.0, 0xFF000000), (0.68, color)] {
        let to = |along: f32, side: f32| GuiVertex {
            pos: [at[0] + (dx * along - dy * side) * size, at[1] + (dy * along + dx * side) * size],
            argb,
        };
        let (tip, back) = (to(8.0, 0.0), to(-3.0, 0.0));
        draw.triangles(&[[tip, to(-6.5, 5.5), back], [tip, back, to(-6.5, -5.5)]]);
    }
}

pub fn pressed(s: &mut Session, host: &dyn ClientHost, mouse: [f32; 2], button: i32) {
    let Some(width) = s.screen.as_ref().map(|screen| screen.view.size[0]) else { return };
    let top = top_buttons(s, host, width).into_iter().find(|(_, r, _, _)| inside(*r, mouse));
    if let Some((what, _, _, on)) = top {
        if on && button <= 1 {
            press_top(s, what, button);
        }
        return;
    }
    if let Some((tool, ..)) = tools(s).into_iter().find(|(_, r, _, _)| inside(*r, mouse)) {
        if button == 0 {
            press_tool(s, tool);
        }
        return;
    }
    if press_card(s, host, mouse, button) {
        return;
    }
    let (dim, layer) = (looked_at(s).0.dim.clone(), looked_at(s).1);
    let own = s.atlas.dim.clone();
    let Some(screen) = &mut s.screen else { return };
    let view = screen.view;
    if mouse[1] >= view.size[1] {
        let hit = buttons(host, [view.size[0], view.size[1] + BAR]).iter().position(|(r, _)| inside(*r, mouse));
        if hit == Some(PICTURE) && button <= 1 {
            s.shot = Some(if button == 0 { Shot::Seen } else { Shot::Whole });
            return;
        }
        match hit.filter(|_| button == 0) {
            Some(0) => {
                if let Some((_, at)) = player_at(host) {
                    // The change of dimension converts the middle, so it starts from what belongs to here.
                    let here = [at[0], at[2]];
                    screen.view.center = map::through_portal(&own, &dim, here).filter(|_| dim != own).unwrap_or(here);
                    screen.layer = None;
                    screen.follow = false;
                    if dim != own {
                        screen.wanted = Some(own);
                    }
                }
            }
            Some(1) => s.ui = Some(Ui::list()),
            // Settings change on the tick, which may write them.
            Some(2) => s.flip_corner = true,
            Some(4) => s.screen = None,
            _ => {}
        }
        return;
    }
    if button == 0 {
        screen.pressed = Some(mouse);
        screen.last = mouse;
        screen.moved = false;
    } else if button == 1 && screen.way.is_some() {
        // The last point goes; without one, the measuring ends.
        if screen.way.as_mut().and_then(Vec::pop).is_none() {
            screen.way = None;
        }
    } else if button == 1 {
        let [x, z] = view.to_world(mouse).map(|v| v.floor() as i32);
        let Some((_, at)) = player_at(host) else { return };
        let known = looked_at(s).0.height(x, z, layer);
        let y = known.unwrap_or(if dim == own { at[1].floor() as i32 } else { 64 });
        if in_world(x) && in_world(z) {
            s.ui = Some(Ui::new_waypoint(s, &tr(host, "new_waypoint"), dim, [x, y, z]).over_map());
        }
    }
}
pub fn dragged(s: &mut Session, mouse: [f32; 2]) {
    let Some(screen) = &mut s.screen else { return };
    let Some(from) = screen.pressed else { return };
    screen.moved |= (0..2).any(|a| (mouse[a] - from[a]).abs() > 2.0);
    if screen.moved {
        screen.follow = false;
        let zoom = screen.view.zoom;
        for (center, (to, from)) in screen.view.center.iter_mut().zip(mouse.iter().zip(screen.last)) {
            *center = (*center - (to - from) as f64 / zoom).clamp(-3e7, 3e7);
        }
        screen.last = mouse;
    }
}
/// A click that did not drag opens the card of the player or the waypoint under it.
pub fn released(s: &mut Session, mouse: [f32; 2], button: i32) {
    let Some(screen) = &mut s.screen else { return };
    if button != 0 || screen.pressed.take().is_none() || screen.moved {
        return;
    }
    let view = screen.view;
    if let Some(way) = &mut screen.way {
        if way.len() < MAX_POINTS {
            way.push(view.to_world(mouse));
        }
        return;
    }
    (screen.player, screen.follow) = (None, false);
    if looked_at(s).0.dim == s.atlas.dim
        && let Some(uuid) = players::hovered(s, view, mouse)
    {
        if let Some(screen) = &mut s.screen {
            screen.player = Some(uuid);
        }
        return;
    }
    let hit = hovered(s, &view, mouse).and_then(|id| s.store.waypoint(id)).cloned();
    if let Some(w) = hit {
        s.ui = Some(Ui::waypoint(w).over_map());
    }
}
pub fn wheel(s: &mut Session, mouse: [f32; 2], by: f32) {
    if let Some(screen) = &mut s.screen
        && by != 0.0
    {
        screen.view.zoom_at(mouse, by > 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layers_are_chosen_where_a_server_may_forbid_them() {
        // The Nether: always in the player's own worlds, on a server only when it is turned on.
        assert!(layers_on(NETHER, false, false, false));
        assert!(!layers_on(NETHER, true, false, false));
        assert!(!layers_on(NETHER, true, false, true));
        assert!(layers_on(NETHER, true, true, false));
        // Caves: only when they are turned on.
        for server in [false, true] {
            for dim in [OVERWORLD, END, "a:b"] {
                assert!(!layers_on(dim, server, true, false));
                assert!(layers_on(dim, server, false, true));
            }
        }
    }
}
