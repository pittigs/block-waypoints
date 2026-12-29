//! The saved map in the game: it records the terrain the client holds, keeps it in files, and
//! draws the map screen and the markers of the corner map.
use crate::map::{self, Encoder, Region, SIDE, View};
use crate::rules::*;
use crate::ui::{Ui, icon};
use crate::{ID, Session, TOAST_MS, player_at, tr};
use mod_api::client::extras::Corner;
use mod_api::*;
use std::collections::{HashMap, HashSet};

/// Of the 4096 files and 1 GiB Horizon gives a mod for everything it keeps: the rest stays free
/// for the waypoints.
const MAX_FILES: usize = 3500;
const MAX_BYTES: u64 = 900 << 20;
/// Regions kept in memory; what is in sight or changed may go past it for a moment.
const KEPT: usize = 32;
const CHUNKS_A_TICK: usize = 4;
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
    at: [i32; 2],
    encoder: Encoder,
    /// The file, once it is prepared.
    bytes: Option<Vec<u8>>,
}

/// One dimension's map.
#[derive(Default)]
pub struct Atlas {
    dim: String,
    folder: String,
    files: HashSet<[i32; 2]>,
    loaded: HashMap<[i32; 2], Loaded>,
    pictures: HashSet<[i32; 2]>,
    step: usize,
    palette: Option<Box<[[u8; 4]; 256]>>,
    colors: HashMap<BlockState, u8>,
    cursor: Option<ChunkDeltaCursor>,
    resident: HashSet<[i32; 2]>,
    /// When each waiting chunk may be read.
    due: HashMap<[i32; 2], u64>,
    read: HashMap<[i32; 2], u64>,
    saving: Vec<[i32; 2]>,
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
    pressed: Option<[f32; 2]>,
    last: [f32; 2],
    moved: bool,
}
impl Screen {
    pub fn new(at: [f64; 3]) -> Self {
        let view = View { center: [at[0], at[2]], zoom: 1.0, size: [0.0; 2] };
        Self { view, pressed: None, last: [0.0; 2], moved: false }
    }
}

fn picture_id(at: [i32; 2]) -> String {
    format!("{ID}:map/{}_{}", at[0], at[1])
}
/// Seen from above, the Nether is only its roof.
fn mapped(dim: &str) -> bool {
    dim != "minecraft:the_nether"
}
/// Every map file's count and size, over all worlds.
fn usage(host: &dyn ClientHost) -> (usize, u64) {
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
fn entries(host: &dyn ClientHost, folder: &str) -> Vec<(String, ConfigStat)> {
    let Ok(path) = ConfigPath::new(folder) else { return Vec::new() };
    let mut all: Vec<(String, ConfigStat)> = Vec::new();
    loop {
        let after = all.last().map(|(name, _)| name.clone());
        match host.data_files().list(&path, after.as_deref(), 1024) {
            Ok(page) if !page.is_empty() => all.extend(page.into_iter().map(|e| (e.name, e.stat))),
            _ => return all,
        }
    }
}

impl Atlas {
    fn open(host: &dyn ClientHost, world: &str, dim: &str) -> Self {
        // The world's file name is portable and its own already; the same rule names the dimension.
        let folder = format!("map/{}/{}", world.trim_end_matches(".txt"), file_name(dim).trim_end_matches(".txt"));
        let files = entries(host, &folder).iter().filter_map(|(name, _)| map::parse_file_name(name)).collect();
        let (count, bytes) = usage(host);
        let palette = std::array::from_fn(|i| host.block_states().map_color_rgba(i as u8).unwrap_or_default());
        Self {
            dim: dim.to_string(), folder, files, count, bytes, step: 1, palette: Some(Box::new(palette)),
            ..Self::default()
        }
    }
    fn path(&self, at: [i32; 2]) -> Option<ConfigPath> {
        ConfigPath::new(&format!("{}/{}", self.folder, map::file_name(at))).ok()
    }
    /// The region, from memory or its file. A damaged file counts as unseen terrain.
    fn load(&mut self, host: &dyn ClientHost, at: [i32; 2]) -> &mut Loaded {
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
    fn height(&self, x: i32, z: i32) -> Option<i32> {
        self.loaded.get(&map::region_of(x, z))?.region.as_ref()?.height(map::cell_of(x, z))
    }

    /// Which chunks came, changed or went since the last tick.
    fn watch(&mut self, host: &dyn ClientHost) {
        let Some(level) = host.client_session().client_level() else { return };
        let Some(news) = host.level_chunk_deltas(level, self.cursor) else { return };
        self.cursor = Some(news.cursor);
        if news.full {
            self.resident.clear();
            self.due.clear();
        }
        for chunk in &news.changes {
            if !chunk.loaded {
                self.resident.remove(&chunk.pos);
                self.due.remove(&chunk.pos);
                self.read.remove(&chunk.pos);
                continue;
            }
            // The first row of the chunk to the south is shaded by this one.
            let south = [chunk.pos[0], chunk.pos[1] + 1];
            if self.resident.insert(chunk.pos) && self.resident.contains(&south) {
                self.due.entry(south).or_insert(self.tick);
            }
            let at = self.read.get(&chunk.pos).map_or(self.tick, |t| (t + AGAIN).max(self.tick));
            self.due.entry(chunk.pos).or_insert(at);
        }
    }

    fn record(&mut self, host: &dyn ClientHost, near: [f64; 3]) {
        let here = [near[0], near[2]].map(|v| (v / 16.0).floor() as i64);
        let far = |c: &[i32; 2]| (c[0] as i64 - here[0]).pow(2) + (c[1] as i64 - here[1]).pow(2);
        let mut ready: Vec<[i32; 2]> = self.due.iter().filter(|(_, t)| **t <= self.tick).map(|(c, _)| *c).collect();
        ready.sort_unstable_by_key(far);
        for chunk in ready.into_iter().take(CHUNKS_A_TICK) {
            self.due.remove(&chunk);
            self.read.insert(chunk, self.tick);
            self.read_chunk(host, chunk);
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
        let at = map::region_of(x0, z0);
        let known = self.files.contains(&at) || self.loaded.get(&at).is_some_and(|l| l.region.is_some());
        if !known && (self.count >= MAX_FILES || self.bytes >= MAX_BYTES) {
            self.stopped = true;
            return;
        }
        let entry = self.load(host, at);
        let region = entry.region.get_or_insert_with(Region::new);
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
    fn save(&mut self, host: &dyn ClientHost, at: [i32; 2]) -> bool {
        let Some(path) = self.path(at) else { return false };
        let Some(entry) = self.loaded.get_mut(&at).filter(|l| l.unsaved && !l.locked) else { return true };
        let Some(region) = &entry.region else { return true };
        let bytes = region.encode();
        if host.data_files().write(&path, &bytes).is_err() {
            return false;
        }
        entry.unsaved = false;
        self.written(at, bytes.len());
        true
    }
    fn written(&mut self, at: [i32; 2], bytes: usize) {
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
            self.written(at, bytes.len());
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
        let all: Vec<[i32; 2]> = self.loaded.keys().copied().collect();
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
    fn paint(&mut self, host: &mut dyn ClientHost, view: &View) {
        let step = if view.zoom < 0.5 { 2 } else { 1 };
        if step != self.step {
            self.forget_pictures(host);
            self.step = step;
        }
        let Some(palette) = self.palette.clone() else { return };
        let mut left = PICTURES_A_TICK;
        for at in view.regions() {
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
        let far = |r: &[i32; 2]| (r[0] as f64 - mid[0]).powi(2) + (r[1] as f64 - mid[1]).powi(2);
        let writing = self.writing.as_ref().map(|w| w.at);
        let spare = self.loaded.iter().filter(|(at, l)| !l.unsaved && writing != Some(**at)).map(|(at, _)| *at);
        if let Some(at) = spare.max_by(|a, b| far(a).total_cmp(&far(b))) {
            self.loaded.remove(&at);
        }
    }
}

/// Once a tick: the map follows the player's dimension, records, saves and keeps the screen's pictures.
pub fn tick(s: &mut Session, host: &mut dyn ClientHost) {
    let Some((dim, at)) = player_at(host) else { return };
    if s.atlas.dim != dim {
        close(s, host);
        s.atlas = Atlas::open(host, &file_name(&s.identity), &dim);
        if let Some(screen) = &mut s.screen {
            *screen = Screen::new(at);
        }
    }
    let atlas = &mut s.atlas;
    atlas.tick += 1;
    if mapped(&dim) && !atlas.stopped && host.setting_bool("map_save").unwrap_or(true) {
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
    match &s.screen {
        Some(screen) if screen.view.size[0] > 0.0 => {
            let view = screen.view;
            atlas.paint(host, &view);
            atlas.trim(view.center);
        }
        _ => {
            atlas.forget_pictures(host);
            atlas.trim([at[0], at[2]]);
        }
    }
}
/// Saves and lets go of everything the game holds for the map.
pub fn close(s: &mut Session, host: &mut dyn ClientHost) {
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
    let mut near: Vec<(f64, &Waypoint)> = shown(s, &dim)
        .map(|w| (w, w.anchor()))
        .map(|(w, a)| ((a[0] - at[0]).powi(2) + (a[2] - at[2]).powi(2), w))
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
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
    s.store.waypoints.iter().filter(move |w| w.dim == dim && s.store.visible(w))
}

const BAR: f32 = 26.0;
const ICON: f32 = 12.0;

/// The buttons under the map: their place and label.
fn buttons(host: &dyn ClientHost, size: [f32; 2]) -> [([f32; 4], String); 4] {
    let on = tr(host, if host.setting_bool("corner").unwrap_or(false) { "on" } else { "off" });
    let labels = [tr(host, "map_here"), tr(host, "title"), format!("{}: {on}", tr(host, "map_corner")), tr(host, "done")];
    let width = ((size[0] - 8.0) / 4.0).min(110.0);
    let left = (size[0] - 4.0 * width) / 2.0;
    let mut i = -1.0;
    labels.map(|label| {
        i += 1.0;
        ([left + i * width + 2.0, size[1] - 23.0, width - 4.0, 20.0], label)
    })
}
fn inside(r: [f32; 4], at: [f32; 2]) -> bool {
    at[0] >= r[0] && at[0] < r[0] + r[2] && at[1] >= r[1] && at[1] < r[1] + r[3]
}
/// The waypoint under the cursor.
fn hovered(s: &Session, view: &View, mouse: [f32; 2]) -> Option<u32> {
    let reach = ICON / 2.0 + 1.0;
    shown(s, &s.atlas.dim)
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
    let texels = (SIDE / s.atlas.step.max(1)) as f32;
    for at in view.regions() {
        if s.atlas.pictures.contains(&at) {
            let [x, y] = view.to_screen(at.map(|v| v as f64 * SIDE as f64));
            draw.sprite(&picture_id(at), [0.0, 0.0, texels, texels], [x, y, side, side], None);
        }
    }
    let hover = (mouse[1] < h - BAR).then(|| hovered(s, &view, mouse)).flatten();
    let names = host.setting_bool("names").unwrap_or(true) && view.zoom >= 2.0;
    let on_view = |p: [f32; 2]| p[0] > -60.0 && p[1] > -20.0 && p[0] < w + 60.0 && p[1] < h + 20.0;
    for p in shown(s, &s.atlas.dim) {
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
    for p in shown(s, &s.atlas.dim) {
        let a = p.anchor();
        let at = view.to_screen([a[0], a[2]]);
        if hover == Some(p.id) {
            last = Some((p, at));
        } else if on_view(at) {
            marker(host, draw, p, at, names);
        }
    }
    if let Some((p, at)) = last {
        marker(host, draw, p, at, true);
    }
    crate::players::draw(s, host, draw, view);
    if let (Some((_, at)), Some([yaw, _])) = (player_at(host), host.local_rotation()) {
        arrow(draw, view.to_screen([at[0], at[2]]), yaw.to_radians());
    }
    let _ = draw.pop_clip();

    draw.fill([0.0, h - BAR, w, BAR], 0xE0141A20);
    for (r, label) in buttons(host, [w, h]) {
        let label = crate::ui::fit(draw, &label, r[2] - 6.0);
        let _ = draw.widget_button(r, &Text::literal(label), true, inside(r, mouse));
    }
    let mut line = |text: &str, y: f32| {
        let width = draw.text_width(text);
        draw.fill([2.0, y, width + 6.0, 12.0], 0x90000000);
        draw.text(text, [5.0, y + 2.0], 0xFFFFFFFF, true);
    };
    if inside([0.0, 0.0, w, h - BAR], mouse) {
        let [x, z] = view.to_world(mouse).map(|v| v.floor() as i32);
        match s.atlas.height(x, z) {
            Some(y) => line(&format!("{x} {y} {z}"), 2.0),
            None => line(&format!("{x} {z}"), 2.0),
        }
    }
    line(&tr(host, if mapped(&s.atlas.dim) { "map_hint" } else { "map_nether" }), h - BAR - 14.0);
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
fn arrow(draw: &mut dyn DrawContext, at: [f32; 2], yaw: f32) {
    let (dx, dy) = (-yaw.sin(), yaw.cos());
    for (size, argb) in [(1.0, 0xFF000000), (0.68, 0xFFFFFFFF)] {
        let to = |along: f32, side: f32| GuiVertex {
            pos: [at[0] + (dx * along - dy * side) * size, at[1] + (dy * along + dx * side) * size],
            argb,
        };
        let (tip, back) = (to(8.0, 0.0), to(-3.0, 0.0));
        draw.triangles(&[[tip, to(-6.5, 5.5), back], [tip, back, to(-6.5, -5.5)]]);
    }
}

pub fn pressed(s: &mut Session, host: &dyn ClientHost, mouse: [f32; 2], button: i32) {
    let Some(screen) = &mut s.screen else { return };
    let view = screen.view;
    if mouse[1] >= view.size[1] {
        let hit = buttons(host, [view.size[0], view.size[1] + BAR]).iter().position(|(r, _)| inside(*r, mouse));
        match hit.filter(|_| button == 0) {
            Some(0) => {
                if let Some((_, at)) = player_at(host) {
                    screen.view.center = [at[0], at[2]];
                }
            }
            Some(1) => s.ui = Some(Ui::list()),
            // Settings change on the tick, which may write them.
            Some(2) => s.flip_corner = true,
            Some(3) => s.screen = None,
            _ => {}
        }
        return;
    }
    if button == 0 {
        screen.pressed = Some(mouse);
        screen.last = mouse;
        screen.moved = false;
    } else if button == 1 {
        let [x, z] = view.to_world(mouse).map(|v| v.floor() as i32);
        let Some((dim, at)) = player_at(host) else { return };
        let y = s.atlas.height(x, z).unwrap_or(at[1].floor() as i32);
        if in_world(x) && in_world(z) {
            s.ui = Some(Ui::new_waypoint(s, host, dim, [x, y, z]).over_map());
        }
    }
}
pub fn dragged(s: &mut Session, mouse: [f32; 2]) {
    let Some(screen) = &mut s.screen else { return };
    let Some(from) = screen.pressed else { return };
    screen.moved |= (0..2).any(|a| (mouse[a] - from[a]).abs() > 2.0);
    if screen.moved {
        let zoom = screen.view.zoom;
        for (center, (to, from)) in screen.view.center.iter_mut().zip(mouse.iter().zip(screen.last)) {
            *center = (*center - (to - from) as f64 / zoom).clamp(-3e7, 3e7);
        }
        screen.last = mouse;
    }
}
/// A click that did not drag opens the waypoint under it.
pub fn released(s: &mut Session, mouse: [f32; 2], button: i32) {
    let Some(screen) = &mut s.screen else { return };
    if button != 0 || screen.pressed.take().is_none() || screen.moved {
        return;
    }
    let view = screen.view;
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
