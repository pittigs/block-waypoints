//! The map as a PNG file: a small writer for pictures of at most 256 colours, and the work of
//! putting one together from the map's regions, in small steps.
use crate::map::{Region, SIDE, region_of};
use mod_api::*;
use std::collections::HashMap;

/// Keeps the file below the 64 MiB Horizon allows, even for noise.
const MAX_PIXELS: u64 = 32 << 20;
/// Pixels packed in one step.
const PACKED: usize = 1 << 15;

/// The length and distance codes of deflate: the first value of each, and its extra bits.
const LENGTHS: [(u16, u8); 29] = [
    (3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 0), (11, 1), (13, 1), (15, 1), (17, 1), (19, 2), (23, 2),
    (27, 2), (31, 2), (35, 3), (43, 3), (51, 3), (59, 3), (67, 4), (83, 4), (99, 4), (115, 4), (131, 5), (163, 5),
    (195, 5), (227, 5), (258, 0),
];
const DISTANCES: [(u16, u8); 30] = [
    (1, 0), (2, 0), (3, 0), (4, 0), (5, 1), (7, 1), (9, 2), (13, 2), (17, 3), (25, 3), (33, 4), (49, 4), (65, 5), (97, 5),
    (129, 6), (193, 6), (257, 7), (385, 7), (513, 8), (769, 8), (1025, 9), (1537, 9), (2049, 10), (3073, 10), (4097, 11),
    (6145, 11), (8193, 12), (12289, 12), (16385, 13), (24577, 13),
];
const WINDOW: usize = 32_768;

fn crc(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut i = 0;
        while i < 256 {
            let (mut c, mut k) = (i as u32, 0);
            while k < 8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
                k += 1;
            }
            table[i] = c;
            i += 1;
        }
        table
    };
    !bytes.iter().fold(!0, |c, b| TABLE[((c ^ *b as u32) & 255) as usize] ^ (c >> 8))
}
fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) {
    out.extend((body.len() as u32).to_be_bytes());
    let from = out.len();
    out.extend(kind);
    out.extend(body);
    let sum = crc(&out[from..]);
    out.extend(sum.to_be_bytes());
}

/// Packs a picture row by row, each pixel the number of its colour.
struct Png {
    out: Vec<u8>,
    width: usize,
    /// The last rows, which the next ones may point back to, and where the new ones start.
    raw: Vec<u8>,
    done: usize,
    /// Where in `raw` three bytes with this hash were last, plus one.
    seen: Vec<u32>,
    packed: Vec<u8>,
    bits: u64,
    count: u32,
    sum: [u32; 2],
}

impl Png {
    fn new(width: usize, height: usize, palette: &[[u8; 4]; 256]) -> Self {
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut head = Vec::new();
        head.extend((width as u32).to_be_bytes());
        head.extend((height as u32).to_be_bytes());
        head.extend([8, 3, 0, 0, 0]);
        chunk(&mut out, b"IHDR", &head);
        chunk(&mut out, b"PLTE", &palette.iter().flat_map(|c| [c[0], c[1], c[2]]).collect::<Vec<_>>());
        chunk(&mut out, b"tRNS", &palette.map(|c| c[3]));
        let mut png = Self {
            out, width, raw: Vec::new(), done: 0, seen: vec![0; 1 << 15], packed: vec![0x78, 0x01], bits: 0, count: 0,
            sum: [1, 0],
        };
        // One block for everything, with the codes deflate has ready.
        png.put(0b011, 3);
        png
    }
    fn put(&mut self, bits: u32, count: u32) {
        self.bits |= (bits as u64) << self.count;
        self.count += count;
        while self.count >= 8 {
            self.packed.push(self.bits as u8);
            self.bits >>= 8;
            self.count -= 8;
        }
    }
    fn code(&mut self, code: u32, count: u32) {
        self.put(code.reverse_bits() >> (32 - count), count);
    }
    fn symbol(&mut self, v: u32) {
        match v {
            0..=143 => self.code(0x30 + v, 8),
            144..=255 => self.code(0x190 + v - 144, 9),
            256..=279 => self.code(v - 256, 7),
            _ => self.code(0xC0 + v - 280, 8),
        }
    }
    fn back(&mut self, length: usize, distance: usize) {
        let find = |table: &[(u16, u8)], v: usize| table.iter().rposition(|(from, _)| *from as usize <= v).unwrap_or(0);
        let i = find(&LENGTHS, length);
        self.symbol(257 + i as u32);
        self.put((length - LENGTHS[i].0 as usize) as u32, LENGTHS[i].1 as u32);
        let i = find(&DISTANCES, distance);
        self.code(i as u32, 5);
        self.put((distance - DISTANCES[i].0 as usize) as u32, DISTANCES[i].1 as u32);
    }
    /// Adds whole rows.
    fn rows(&mut self, pixels: &[u8]) {
        for row in pixels.chunks(self.width) {
            self.raw.push(0);
            self.raw.extend_from_slice(row);
        }
        for part in self.raw[self.done..].chunks(5000) {
            for b in part {
                self.sum[0] += *b as u32;
                self.sum[1] += self.sum[0];
            }
            self.sum = self.sum.map(|v| v % 65521);
        }
        let end = self.raw.len();
        let mut at = self.done;
        while at < end {
            // The same bytes as last time these three came, or as in the row above.
            let (mut length, mut distance) = (0, 0);
            if at + 3 <= end {
                let hash = self.hash(at);
                let last = (self.seen[hash] as usize).checked_sub(1);
                for from in [last, at.checked_sub(self.width + 1)].into_iter().flatten() {
                    if at - from > WINDOW {
                        continue;
                    }
                    let same = (0..(end - at).min(258)).take_while(|i| self.raw[from + i] == self.raw[at + i]).count();
                    if same > length {
                        (length, distance) = (same, at - from);
                    }
                }
            }
            let used = if length >= 3 {
                self.back(length, distance);
                length
            } else {
                self.symbol(self.raw[at] as u32);
                1
            };
            for i in at..(at + used).min(end.saturating_sub(2)) {
                let hash = self.hash(i);
                self.seen[hash] = i as u32 + 1;
            }
            at += used;
        }
        // Only what can still be pointed at is kept.
        let keep = WINDOW.max(self.width + 1);
        let gone = end.saturating_sub(keep);
        if gone > 4 * WINDOW {
            self.raw.drain(..gone);
            for v in &mut self.seen {
                *v = v.saturating_sub(gone as u32);
            }
        }
        self.done = self.raw.len();
        if self.packed.len() >= 1 << 16 {
            chunk(&mut self.out, b"IDAT", &std::mem::take(&mut self.packed));
        }
    }
    fn hash(&self, at: usize) -> usize {
        let b = &self.raw[at..at + 3];
        (u32::from_le_bytes([b[0], b[1], b[2], 0]).wrapping_mul(0x9E37_79B1) >> 17) as usize
    }
    fn finish(mut self) -> Vec<u8> {
        self.symbol(256);
        self.put(0, (8 - self.count % 8) % 8);
        self.packed.extend((self.sum[1] << 16 | self.sum[0]).to_be_bytes());
        chunk(&mut self.out, b"IDAT", &self.packed);
        chunk(&mut self.out, b"IEND", &[]);
        self.out
    }
}

/// Where a region's terrain comes from.
pub enum Source {
    Memory(Region),
    File(ConfigPath),
}

/// The part of the map a picture shows, in blocks; the ends are not in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub from: [i32; 2],
    pub to: [i32; 2],
}
impl Area {
    /// Around whole regions. None without any.
    pub fn around(regions: impl Iterator<Item = [i32; 2]>) -> Option<Self> {
        let side = SIDE as i32;
        regions.map(|r| Self { from: r.map(|v| v * side), to: r.map(|v| (v + 1) * side) }).reduce(|a, b| Self {
            from: std::array::from_fn(|i| a.from[i].min(b.from[i])),
            to: std::array::from_fn(|i| a.to[i].max(b.to[i])),
        })
    }
    fn size(&self, step: u32) -> [u64; 2] {
        std::array::from_fn(|a| (self.to[a].abs_diff(self.from[a]) as u64).div_ceil(step as u64))
    }
    /// How many blocks become one pixel, so that the picture is not too large.
    fn step(&self) -> u32 {
        let fits = |step: &u32| self.size(*step).iter().product::<u64>() <= MAX_PIXELS;
        (0..10).map(|i| 1 << i).find(fits).unwrap_or(1 << 9)
    }
}

/// A picture on its way to its file.
pub struct Job {
    sources: HashMap<[i32; 2], Source>,
    from: [i32; 2],
    to: [i32; 2],
    step: i32,
    /// Pixels along a block's side, for a picture from near.
    large: usize,
    png: Option<Png>,
    /// The pixels of one row of regions, and how many of its rows are packed.
    strip: Vec<u8>,
    packed: usize,
    /// The next region.
    next: [i32; 2],
}

impl Job {
    /// None when there would be nothing in it, or it is too large even with few details.
    pub fn new(sources: HashMap<[i32; 2], Source>, area: Area, large: usize, palette: &[[u8; 4]; 256]) -> Option<Self> {
        let step = area.step() as i32;
        let large = if step > 1 { 1 } else { large.max(1) };
        // Every region's columns are taken from its edge on, so that the parts fit together.
        let from = area.from.map(|v| v.div_euclid(step) * step);
        let area = Area { from, to: area.to };
        let [w, h] = area.size(step as u32);
        let pixels = w * h * (large * large) as u64;
        if w == 0 || h == 0 || pixels > MAX_PIXELS * 2 {
            return None;
        }
        // What was never seen stays see-through.
        let mut palette = *palette;
        palette[0] = [0; 4];
        let png = Png::new(w as usize * large, h as usize * large, &palette);
        let next = region_of(from[0], from[1]);
        Some(Self { sources, from, to: area.to, step, large, png: Some(png), strip: Vec::new(), packed: 0, next })
    }
    /// Does a little; the file once it is done. `load` reads a region's file.
    pub fn step(&mut self, load: impl Fn(&ConfigPath) -> Option<Region>) -> Option<Vec<u8>> {
        let width = ((self.to[0] - self.from[0]) as usize).div_ceil(self.step as usize);
        let last = region_of(self.to[0] - 1, self.to[1] - 1);
        let first = region_of(self.from[0], self.from[1])[0];
        if self.next[0] <= last[0] {
            self.read(width, load);
            self.next[0] += 1;
            return None;
        }
        let rows = (PACKED / (width * self.large * self.large)).max(1);
        let part = &self.strip[(self.packed * width).min(self.strip.len())..];
        let part = &part[..(rows * width).min(part.len())];
        if let Some(png) = &mut self.png
            && !part.is_empty()
        {
            if self.large == 1 {
                png.rows(part);
            } else {
                for row in part.chunks(width) {
                    let wide: Vec<u8> = row.iter().flat_map(|c| std::iter::repeat_n(*c, self.large)).collect();
                    (0..self.large).for_each(|_| png.rows(&wide));
                }
            }
            self.packed += rows;
            return None;
        }
        self.strip.clear();
        self.packed = 0;
        self.next = [first, self.next[1] + 1];
        if self.next[1] > last[1] { self.png.take().map(Png::finish) } else { None }
    }
    /// Puts the next region's columns into the strip.
    fn read(&mut self, width: usize, load: impl Fn(&ConfigPath) -> Option<Region>) {
        let side = SIDE as i32;
        let corner = self.next.map(|v| v * side);
        // The part of the region that is in the picture, from its own corner.
        let lo: [i32; 2] = std::array::from_fn(|a| self.from[a].max(corner[a]) - corner[a]);
        let hi: [i32; 2] = std::array::from_fn(|a| self.to[a].min(corner[a] + side) - corner[a]);
        let step = self.step as usize;
        let rows = ((hi[1] - lo[1]) as usize).div_ceil(step);
        self.strip.resize(rows * width, 0);
        let region = match self.sources.remove(&self.next) {
            Some(Source::Memory(region)) => Some(region),
            Some(Source::File(path)) => load(&path),
            None => None,
        };
        let Some(region) = region else { return };
        let left = ((corner[0] + lo[0] - self.from[0]) / self.step) as usize;
        for (i, out) in self.strip.chunks_mut(width).enumerate() {
            let row = region.row(lo[1] as usize + i * step, lo[0] as usize..hi[0] as usize, step);
            out[left..].iter_mut().zip(row).for_each(|(to, c)| *to = c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads back what `Png` writes: its one kind of block, and every checksum.
    fn open(file: &[u8]) -> (usize, usize, Vec<u8>) {
        assert_eq!(&file[..8], b"\x89PNG\r\n\x1a\n");
        let (mut at, mut data, mut size) = (8, Vec::new(), (0, 0));
        while at < file.len() {
            let word = |i: usize| u32::from_be_bytes(file[i..i + 4].try_into().unwrap());
            let n = word(at) as usize;
            let body = &file[at + 8..at + 8 + n];
            assert_eq!(crc(&file[at + 4..at + 8 + n]), word(at + 8 + n));
            match &file[at + 4..at + 8] {
                b"IHDR" => size = (word(at + 8) as usize, word(at + 12) as usize),
                b"IDAT" => data.extend_from_slice(body),
                _ => {}
            }
            at += n + 12;
        }
        let mut bit = 16;
        let mut take = |n: u32| (0..n).fold(0u32, |v, i| {
            let b = data[bit / 8] >> (bit % 8) & 1;
            bit += 1;
            v | (b as u32) << i
        });
        assert_eq!(take(3), 0b011);
        let mut out: Vec<u8> = Vec::new();
        loop {
            let mut code = (0..7).fold(0, |c, _| c << 1 | take(1));
            let symbol = if code < 24 {
                256 + code
            } else {
                code = code << 1 | take(1);
                match code {
                    0x30..=0xBF => code - 0x30,
                    0xC0..=0xC7 => 280 + code - 0xC0,
                    _ => (code << 1 | take(1)) - 0x190 + 144,
                }
            };
            match symbol {
                256 => break,
                0..=255 => out.push(symbol as u8),
                _ => {
                    let (from, extra) = LENGTHS[symbol as usize - 257];
                    let length = from as usize + take(extra as u32) as usize;
                    let (from, extra) = DISTANCES[(0..5).fold(0, |c, _| c << 1 | take(1)) as usize];
                    let distance = from as usize + take(extra as u32) as usize;
                    (0..length).for_each(|_| out.push(out[out.len() - distance]));
                }
            }
        }
        let (a, b) = out.iter().fold((1u32, 0u32), |(a, b), v| ((a + *v as u32) % 65521, (a + *v as u32 + b) % 65521));
        assert_eq!(data[data.len() - 4..], (b << 16 | a).to_be_bytes());
        let pixels = out.chunks(size.0 + 1).flat_map(|row| row[1..].to_vec()).collect();
        (size.0, size.1, pixels)
    }
    fn noise(n: usize) -> Vec<u8> {
        let mut seed = 7u32;
        (0..n).map(|i| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            if i / 700 % 3 == 0 { (seed >> 24) as u8 } else { (i / 90) as u8 }
        }).collect()
    }
    fn run(mut job: Job) -> (usize, usize, Vec<u8>) {
        open(&(0..1_000_000).find_map(|_| job.step(|_| None)).unwrap())
    }
    /// Each column's colour tells its place.
    fn region(at: [i32; 2]) -> Region {
        let mut r = Region::new();
        for z in 0..SIDE {
            for x in 0..SIDE {
                r.set(z * SIDE + x, color(at[0] * SIDE as i32 + x as i32, at[1] * SIDE as i32 + z as i32), 0);
            }
        }
        r
    }
    fn color(x: i32, z: i32) -> u8 {
        (x * 7 + z * 13).rem_euclid(251) as u8 + 1
    }

    #[test]
    fn a_picture_comes_back_from_its_file() {
        for (w, h) in [(1, 1), (2, 3), (333, 900), (40_000, 9), (256, 4000)] {
            let pixels = noise(w * h);
            let mut png = Png::new(w, h, &[[9; 4]; 256]);
            for rows in pixels.chunks(w * 7) {
                png.rows(rows);
            }
            assert!(open(&png.finish()) == (w, h, pixels));
        }
    }
    #[test]
    fn regions_join_without_a_seam() {
        let sources = [[-1, -1], [0, -1], [-1, 0]].map(|at| (at, Source::Memory(region(at))));
        let area = Area { from: [-5, -3], to: [6, 4] };
        let (w, h, pixels) = run(Job::new(sources.into(), area, 2, &[[9; 4]; 256]).unwrap());
        assert_eq!((w, h), (22, 14));
        for (i, c) in pixels.iter().enumerate() {
            let (x, z) = ((i % w / 2) as i32 - 5, (i / w / 2) as i32 - 3);
            assert_eq!(*c, if x >= 0 && z >= 0 { 0 } else { color(x, z) });
        }
    }
    #[test]
    fn a_wide_map_gets_fewer_details() {
        let far = [[0, 0], [30, 12]];
        let area = Area::around(far.into_iter()).unwrap();
        assert_eq!((area.from, area.to), ([0, 0], [31 * 512, 13 * 512]));
        let step = area.step() as usize;
        assert_eq!(step, 2);
        let job = Job::new(far.map(|at| (at, Source::Memory(region(at)))).into(), area, 1, &[[9; 4]; 256]).unwrap();
        let (w, h, pixels) = run(job);
        assert_eq!((w, h), (31 * 256, 13 * 256));
        let at = |x: usize, z: usize| pixels[z / step * w + x / step];
        assert_eq!(at(100, 38), color(100, 38));
        assert_eq!(at(30 * 512 + 4, 12 * 512 + 510), color(30 * 512 + 4, 12 * 512 + 510));
        assert_eq!(at(5000, 3000), 0);
        assert!(Area::around(std::iter::empty()).is_none());
        // From one end of the world to the other.
        let all = Area { from: [-30_000_000; 2], to: [30_000_000; 2] };
        assert!(Job::new(HashMap::new(), all, 1, &[[9; 4]; 256]).is_none());
    }
}
