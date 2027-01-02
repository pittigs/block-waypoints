//! The saved map in plain Rust, with no game types: a square of terrain, its file, its shading
//! and its picture.

/// Blocks along a region's side.
pub const SIDE: usize = 512;
const CELLS: usize = SIDE * SIDE;
const HEADER: &[u8; 4] = b"BWM1";
/// Water's map colour id, shaded by depth instead of slope.
pub const WATER: u8 = 12;
/// Lava's colour.
pub const LAVA: u8 = 4;
/// Black, for solid rock beside a cavern.
pub const ROCK: u8 = 29;
/// Blocks a layer of a roofed dimension is high.
pub const LAYER: i32 = 16;
/// How far past a layer's end a player may be before the next one takes over, so that a step up
/// and down at the border does not change it each time.
const SLACK: i32 = 3;

/// Stands for the surface among the layers: above every cave.
pub const SURFACE: i32 = i32::MAX;
/// Ticks a player has to be under the ground, or out of it, before the map changes: a doorway or a
/// shaft is passed through without it.
const SETTLED: u32 = 20;

/// Whether the player counts as under the ground.
#[derive(Default)]
pub struct Under {
    deep: bool,
    since: u32,
}
impl Under {
    /// Once a tick, with what is true right now.
    pub fn update(&mut self, now: bool) -> bool {
        self.since = if now == self.deep { 0 } else { self.since + 1 };
        if self.since >= SETTLED {
            self.deep = now;
            self.since = 0;
        }
        self.deep
    }
}

/// The layer for feet at `y`, coming from layer `now`.
pub fn layer_of(y: i32, now: Option<i32>) -> i32 {
    match now {
        Some(k) if y >= k * LAYER - SLACK && y < (k + 1) * LAYER + SLACK => k,
        _ => y.div_euclid(LAYER),
    }
}
/// What a column shows in a layer from `bottom` to `top`: the floor under its topmost open place,
/// however deep that lies, and None for solid rock. `open` tells whether there is no block at a y.
pub fn floor_below(open: impl Fn(i32) -> bool, bottom: i32, top: i32, lowest: i32) -> Option<i32> {
    let gap = (bottom..=top).rev().find(|y| open(*y))?;
    (lowest..gap).rev().find(|y| !open(*y))
}
/// The same place in the other dimension, where portals join them: the Nether is eight times smaller.
pub fn through_portal(from: &str, to: &str, at: [f64; 2]) -> Option<[f64; 2]> {
    match (from, to) {
        ("minecraft:overworld", "minecraft:the_nether") => Some(at.map(|v| v / 8.0)),
        ("minecraft:the_nether", "minecraft:overworld") => Some(at.map(|v| v * 8.0)),
        _ => None,
    }
}

/// The length of a way through `points`, in blocks.
pub fn length(points: &[[f64; 2]]) -> f64 {
    points.windows(2).map(|p| (p[0][0] - p[1][0]).hypot(p[0][1] - p[1][1])).sum()
}

pub fn region_of(x: i32, z: i32) -> [i32; 2] {
    [x.div_euclid(SIDE as i32), z.div_euclid(SIDE as i32)]
}
pub fn cell_of(x: i32, z: i32) -> usize {
    z.rem_euclid(SIDE as i32) as usize * SIDE + x.rem_euclid(SIDE as i32) as usize
}
pub fn file_name(at: [i32; 2]) -> String {
    format!("r.{}.{}.map", at[0], at[1])
}
pub fn parse_file_name(name: &str) -> Option<[i32; 2]> {
    let (x, z) = name.strip_prefix("r.")?.strip_suffix(".map")?.split_once('.')?;
    let at = [x.parse().ok()?, z.parse().ok()?];
    (file_name(at) == name).then_some(at)
}

/// The shade a map item gives a column: 0 dark, 1 normal, 2 bright. `north` is the height of the
/// column north of it, `depth` the water's depth.
pub fn shade(id: u8, x: i32, z: i32, height: i32, north: Option<i32>, depth: i32) -> u8 {
    let checker = ((x + z) & 1) as f32;
    if id == WATER {
        let d = depth as f32 * 0.1 + checker * 0.2;
        return if d < 0.5 { 2 } else if d > 0.9 { 0 } else { 1 };
    }
    let d = (height - north.unwrap_or(height)) as f32 * 0.8 + (checker - 0.5) * 0.4;
    if d > 0.6 { 2 } else if d < -0.6 { 0 } else { 1 }
}

/// What the map keeps of `SIDE` x `SIDE` columns.
#[derive(Clone, PartialEq, Debug)]
pub struct Region {
    /// Map colour id times four plus shade; 0 where nothing was seen.
    colors: Vec<u8>,
    /// The top block's y.
    heights: Vec<i16>,
}

impl Region {
    pub fn new() -> Self {
        Self { colors: vec![0; CELLS], heights: vec![0; CELLS] }
    }
    /// True when that changed the picture or the height.
    pub fn set(&mut self, cell: usize, color: u8, height: i16) -> bool {
        let changed = self.colors[cell] != color || self.heights[cell] != height;
        self.colors[cell] = color;
        self.heights[cell] = height;
        changed
    }
    /// Takes over what the other has seen and this one hasn't; true when that was something.
    pub fn fill(&mut self, other: &Region) -> bool {
        let mut changed = false;
        for i in 0..CELLS {
            if self.colors[i] == 0 && other.colors[i] != 0 {
                (self.colors[i], self.heights[i]) = (other.colors[i], other.heights[i]);
                changed = true;
            }
        }
        changed
    }
    /// The height of a floor, None for rock.
    pub fn floor(&self, cell: usize) -> Option<i32> {
        self.height(cell).filter(|_| self.colors[cell] >> 2 != ROCK)
    }
    pub fn height(&self, cell: usize) -> Option<i32> {
        (self.colors[cell] != 0).then(|| self.heights[cell] as i32)
    }

    /// The colours of a row's columns `xs`, every `step`th.
    pub fn row(&self, z: usize, xs: std::ops::Range<usize>, step: usize) -> impl Iterator<Item = u8> {
        self.colors[z * SIDE..][xs].iter().step_by(step).copied()
    }

    /// RGBA of the square of `size` blocks at `[x, z]`, every `step`th column.
    pub fn picture(&self, [x, z]: [usize; 2], size: usize, step: usize, palette: &[[u8; 4]; 256]) -> Vec<u8> {
        let mut out = Vec::with_capacity((size / step).pow(2) * 4);
        for row in (z..z + size).step_by(step) {
            for col in (x..x + size).step_by(step) {
                out.extend_from_slice(&palette[self.colors[row * SIDE + col] as usize]);
            }
        }
        out
    }

    /// The whole file at once.
    pub fn encode(&self) -> Vec<u8> {
        let mut encoder = Encoder::new(self);
        loop {
            if let Some(bytes) = encoder.step(CELLS) {
                return bytes;
            }
        }
    }
    /// None for a damaged file.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let body = bytes.get(8..)?;
        if bytes[..4] != HEADER[..] || bytes[4..8] != checksum(SUM_START, body).to_le_bytes() {
            return None;
        }
        let mut colors = Vec::with_capacity(CELLS);
        let mut at = 0;
        while colors.len() < CELLS {
            let n = *body.get(at)? as usize;
            at += 1;
            if n < 128 {
                colors.extend_from_slice(body.get(at..at + n + 1)?);
                at += n + 1;
            } else {
                colors.resize(colors.len() + n - 125, *body.get(at)?);
                at += 1;
            }
        }
        if colors.len() != CELLS {
            return None;
        }
        let mut heights = vec![0; CELLS];
        let (mut last, mut same) = (0i32, 0u32);
        for (h, _) in heights.iter_mut().zip(&colors).filter(|(_, c)| **c != 0) {
            if same > 0 {
                same -= 1;
            } else {
                match read_varint(body, &mut at)? {
                    0 => same = read_varint(body, &mut at)?,
                    v => last = last.checked_add((v >> 1) as i32 ^ -((v & 1) as i32))?,
                }
            }
            *h = i16::try_from(last).ok()?;
        }
        (at == body.len() && same == 0).then_some(Self { colors, heights })
    }
}

/// Writes a region's file in small steps, so that no tick of the game waits for all of it.
pub struct Encoder {
    region: Region,
    out: Vec<u8>,
    colors: usize,
    heights: usize,
    last: i32,
    same: u32,
    summed: usize,
    sum: u32,
}

impl Encoder {
    /// The region as it is now; what changes later is not in the file.
    pub fn new(region: &Region) -> Self {
        let mut out = HEADER.to_vec();
        out.extend([0; 4]);
        Self { region: region.clone(), out, colors: 0, heights: 0, last: 0, same: 0, summed: 8, sum: SUM_START }
    }
    /// Works on about `cells` columns; the file once it is done.
    pub fn step(&mut self, cells: usize) -> Option<Vec<u8>> {
        if self.colors < CELLS {
            self.pack_colors(self.colors.saturating_add(cells).min(CELLS));
        } else if self.heights < CELLS {
            self.pack_heights(self.heights.saturating_add(cells).min(CELLS));
        } else {
            let to = self.summed.saturating_add(cells).min(self.out.len());
            self.sum = checksum(self.sum, &self.out[self.summed..to]);
            self.summed = to;
            if to == self.out.len() {
                self.out[4..8].copy_from_slice(&self.sum.to_le_bytes());
                return Some(std::mem::take(&mut self.out));
            }
        }
        None
    }
    /// Colours: a count below 128 is that many plus one bytes as they are, above it one byte repeated.
    fn pack_colors(&mut self, to: usize) {
        let c = &self.region.colors;
        let run = |i: usize| c[i..].iter().take(130).take_while(|v| **v == c[i]).count();
        let mut i = self.colors;
        while i < to {
            let n = run(i);
            if n >= 3 {
                self.out.extend([(n + 125) as u8, c[i]]);
                i += n;
                continue;
            }
            let start = i;
            while i < CELLS && i - start < 128 && run(i) < 3 {
                i += 1;
            }
            self.out.push((i - start - 1) as u8);
            self.out.extend_from_slice(&c[start..i]);
        }
        self.colors = i;
    }
    /// Heights of the seen columns: the step from the one before; a 0 is followed by how many more follow.
    fn pack_heights(&mut self, to: usize) {
        for i in self.heights..to {
            if self.region.colors[i] == 0 {
                continue;
            }
            let h = self.region.heights[i] as i32;
            let by = h - self.last;
            self.last = h;
            if by == 0 {
                self.same += 1;
                continue;
            }
            flush(&mut self.out, &mut self.same);
            varint(&mut self.out, ((by << 1) ^ (by >> 31)) as u32);
        }
        self.heights = to;
        if to == CELLS {
            flush(&mut self.out, &mut self.same);
        }
    }
}

fn flush(out: &mut Vec<u8>, same: &mut u32) {
    if *same > 0 {
        out.push(0);
        varint(out, *same - 1);
        *same = 0;
    }
}
fn varint(out: &mut Vec<u8>, mut v: u32) {
    while v >= 128 {
        out.push(v as u8 | 128);
        v >>= 7;
    }
    out.push(v as u8);
}
fn read_varint(bytes: &[u8], at: &mut usize) -> Option<u32> {
    let mut v = 0u32;
    for shift in (0..35).step_by(7) {
        let b = *bytes.get(*at)?;
        *at += 1;
        v |= ((b & 127) as u32).checked_shl(shift)?;
        if b < 128 {
            return Some(v);
        }
    }
    None
}
const SUM_START: u32 = 0x811C_9DC5;
fn checksum(from: u32, bytes: &[u8]) -> u32 {
    bytes.iter().fold(from, |h, b| (h ^ *b as u32).wrapping_mul(0x0100_0193))
}

/// Where the map screen looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// World x and z in the middle.
    pub center: [f64; 2],
    /// GUI pixels a block.
    pub zoom: f64,
    pub size: [f32; 2],
}
pub const ZOOMS: [f64; 6] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0];

impl View {
    pub fn to_screen(self, at: [f64; 2]) -> [f32; 2] {
        std::array::from_fn(|a| ((at[a] - self.center[a]) * self.zoom) as f32 + self.size[a] / 2.0)
    }
    pub fn to_world(self, at: [f32; 2]) -> [f64; 2] {
        std::array::from_fn(|a| (at[a] - self.size[a] / 2.0) as f64 / self.zoom + self.center[a])
    }
    /// A point out of sight, brought to the edge on the straight way to the middle.
    pub fn to_edge(self, at: [f32; 2], margin: [f32; 2]) -> [f32; 2] {
        let mid = self.size.map(|v| v / 2.0);
        let over = (0..2).map(|a| (at[a] - mid[a]).abs() / (mid[a] - margin[a]).max(1.0)).fold(1.0, f32::max);
        std::array::from_fn(|a| mid[a] + (at[a] - mid[a]) / over)
    }
    /// One step in or out; the place under the cursor stays there.
    pub fn zoom_at(&mut self, at: [f32; 2], nearer: bool) {
        let now = ZOOMS.iter().position(|z| *z >= self.zoom).unwrap_or(0);
        let next = if nearer { (now + 1).min(ZOOMS.len() - 1) } else { now.saturating_sub(1) };
        let fixed = self.to_world(at);
        self.zoom = ZOOMS[next];
        let moved = self.to_world(at);
        for a in 0..2 {
            self.center[a] += fixed[a] - moved[a];
        }
    }
    /// The regions in sight, the middle one's neighbours first.
    pub fn regions(&self) -> Vec<[i32; 2]> {
        let block = |v: [f64; 2]| v.map(|v| v.floor().clamp(-3e7, 3e7) as i32);
        let (lo, hi) = (block(self.to_world([0.0; 2])), block(self.to_world(self.size)));
        let (lo, hi) = (region_of(lo[0], lo[1]), region_of(hi[0], hi[1]));
        let mut all: Vec<[i32; 2]> = (lo[1]..=hi[1]).flat_map(|z| (lo[0]..=hi[0]).map(move |x| [x, z])).collect();
        let mid = self.center.map(|v| v / SIDE as f64 - 0.5);
        let far = |r: &[i32; 2]| (r[0] as f64 - mid[0]).powi(2) + (r[1] as f64 - mid[1]).powi(2);
        all.sort_by(|a, b| far(a).total_cmp(&far(b)));
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_way_is_as_long_as_its_parts() {
        assert_eq!(length(&[[0.0, 0.0], [3.0, 4.0], [3.0, -6.0]]), 15.0);
        assert_eq!(length(&[[7.0, 7.0]]), 0.0);
    }

    fn terrain() -> Region {
        let mut r = Region::new();
        let mut seed = 7u32;
        for z in 0..400 {
            for x in 10..SIDE {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let h = ((x as f32 / 40.0).sin() * 30.0 + (z as f32 / 25.0).cos() * 20.0) as i32 + (seed >> 30) as i32;
                r.set(z * SIDE + x, ((x / 90 + 1) * 4) as u8 + (seed >> 28) as u8 % 3, h as i16 - 20);
            }
        }
        r
    }

    #[test]
    fn what_is_out_of_sight_goes_to_the_edge() {
        let view = View { center: [0.0; 2], zoom: 1.0, size: [200.0, 100.0] };
        assert_eq!(view.to_edge([120.0, 40.0], [10.0, 20.0]), [120.0, 40.0]);
        assert_eq!(view.to_edge([1000.0, 50.0], [10.0, 20.0]), [190.0, 50.0]);
        assert_eq!(view.to_edge([100.0, -250.0], [10.0, 20.0]), [100.0, 20.0]);
    }
    #[test]
    fn layers_follow_the_player_without_flicker() {
        assert_eq!(layer_of(33, None), 2);
        assert_eq!(layer_of(31, Some(2)), 2);
        assert_eq!(layer_of(28, Some(2)), 1);
        assert_eq!(layer_of(50, Some(2)), 2);
        assert_eq!(layer_of(51, Some(2)), 3);
        assert_eq!(layer_of(-1, None), -1);
    }
    #[test]
    fn a_short_way_under_a_roof_is_not_a_cave() {
        let mut under = Under::default();
        assert!(!(1..SETTLED).any(|_| under.update(true)));
        assert!(!under.update(false));
        assert!(!(1..SETTLED).any(|_| under.update(true)));
        assert!(under.update(true));
        assert!((1..SETTLED).all(|_| under.update(false)));
        assert!(!under.update(false));
    }
    #[test]
    fn a_column_shows_the_floor_of_its_cavern() {
        // Rock but for 20..=40 and 60..=70.
        let open = |y: i32| (20..=40).contains(&y) || (60..=70).contains(&y);
        assert_eq!(floor_below(open, 32, 47, 0), Some(19));
        assert_eq!(floor_below(open, 48, 63, 0), Some(59));
        assert_eq!(floor_below(open, 0, 15, 0), None);
        assert_eq!(floor_below(|_| true, 0, 15, 0), None);
    }
    #[test]
    fn portals_join_places() {
        let (o, n) = ("minecraft:overworld", "minecraft:the_nether");
        assert_eq!(through_portal(o, n, [80.0, -160.0]), Some([10.0, -20.0]));
        assert_eq!(through_portal(n, o, [10.0, -20.0]), Some([80.0, -160.0]));
        assert_eq!(through_portal(o, "minecraft:the_end", [1.0, 1.0]), None);
    }
    #[test]
    fn a_file_made_in_steps_is_the_same() {
        for r in [Region::new(), terrain()] {
            for cells in [1000, 32768] {
                let mut encoder = Encoder::new(&r);
                let bytes = (0..10_000).find_map(|_| encoder.step(cells));
                assert!(bytes == Some(r.encode()));
            }
        }
    }
    #[test]
    fn a_region_survives_its_file() {
        for r in [Region::new(), terrain()] {
            assert!(Region::decode(&r.encode()).as_ref() == Some(&r));
        }
        let mut edge = Region::new();
        edge.set(0, 5, i16::MIN);
        edge.set(1, 5, i16::MAX);
        edge.set(CELLS - 1, 255, -64);
        assert!(Region::decode(&edge.encode()).as_ref() == Some(&edge));
        assert!(Region::new().encode().len() < 8192);
        assert!(terrain().encode().len() < CELLS * 2);
    }

    #[test]
    fn a_damaged_file_is_refused() {
        let good = terrain().encode();
        assert!(Region::decode(&[]).is_none());
        assert!(Region::decode(&good[..good.len() / 2]).is_none());
        for at in [0, 5, 9, good.len() - 1] {
            let mut bad = good.clone();
            bad[at] ^= 0x41;
            assert!(Region::decode(&bad).is_none());
        }
        // A right checksum over nonsense must not panic either.
        for body in [vec![], vec![255; 40], [255, 4].repeat(3000), vec![127; 9000]] {
            let mut bad = HEADER.to_vec();
            bad.extend(checksum(SUM_START, &body).to_le_bytes());
            bad.extend(body);
            assert!(Region::decode(&bad).is_none());
        }
    }

    #[test]
    fn negative_places_land_in_their_region() {
        assert_eq!(region_of(-1, 511), [-1, 0]);
        assert_eq!(region_of(-512, -513), [-1, -2]);
        assert_eq!(cell_of(-1, -512), 511);
        assert_eq!(parse_file_name(&file_name([-3, 12])), Some([-3, 12]));
        for bad in ["r.1.map", "r.01.2.map", "r.a.b.map", "x"] {
            assert_eq!(parse_file_name(bad), None);
        }
    }

    #[test]
    fn slopes_and_water_shade() {
        assert_eq!(shade(1, 0, 0, 70, Some(70), 0), 1);
        assert_eq!(shade(1, 0, 0, 72, Some(70), 0), 2);
        assert_eq!(shade(1, 0, 0, 68, Some(70), 0), 0);
        assert_eq!(shade(1, 0, 0, 68, None, 0), 1);
        assert_eq!((shade(WATER, 0, 0, 62, None, 1), shade(WATER, 0, 0, 62, None, 20)), (2, 0));
    }

    #[test]
    fn the_picture_takes_every_step() {
        let mut palette = [[0; 4]; 256];
        palette[9] = [1, 2, 3, 255];
        let mut r = Region::new();
        r.set(2 * SIDE + 18, 9, 0);
        assert_eq!(r.picture([0, 0], SIDE, 2, &palette).len(), 256 * 256 * 4);
        let part = r.picture([16, 0], 16, 2, &palette);
        assert_eq!(part.len(), 8 * 8 * 4);
        assert_eq!(part[(8 + 1) * 4..][..4], [1, 2, 3, 255]);
    }

    #[test]
    fn zoom_keeps_the_place_under_the_cursor() {
        let mut v = View { center: [100.0, -40.0], zoom: 1.0, size: [400.0, 200.0] };
        let at = [30.0, 170.0];
        let before = v.to_world(at);
        v.zoom_at(at, true);
        assert_eq!(v.zoom, 2.0);
        let after = v.to_world(at);
        assert!((before[0] - after[0]).abs() < 1e-3 && (before[1] - after[1]).abs() < 1e-3);
        assert_eq!(v.to_screen(v.center), [200.0, 100.0]);
        for _ in 0..20 {
            v.zoom_at(at, false);
        }
        assert_eq!(v.zoom, ZOOMS[0]);
        let seen = v.regions();
        assert!(seen.len() >= 6 && seen.len() <= 20);
        assert!(seen.contains(&region_of(v.center[0] as i32, v.center[1] as i32)));
    }

    #[test]
    fn a_region_takes_only_what_it_has_not_seen() {
        let (mut a, mut b) = (Region::new(), Region::new());
        a.set(5, 9, 70);
        b.set(5, 13, 80);
        b.set(6, 17, -3);
        assert!(a.fill(&b));
        assert_eq!((a.height(5), a.height(6), a.height(7)), (Some(70), Some(-3), None));
        assert!(!a.fill(&b));
        assert_eq!(Region::decode(&a.encode()), Some(a));
    }
}
