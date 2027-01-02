//! Waypoints in chat: the line that is sent, and what is taken from a line that came in. Such a
//! line is anyone's text, so one that is not exactly as this mod writes it is left alone.
use crate::rules::*;

const MARK: &str = "[Waypoint] ";
/// The command behind the button on a chat line; only this client ever sees it.
pub const COMMAND: &str = "block_waypoints_take";
/// The line still fits the 256 characters a chat message may have.
const MAX_DIM: usize = 64;
/// Far past every world's height.
const MAX_Y: i32 = 4096;
/// Lines whose button still works.
const KEPT: usize = 20;

#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub name: String,
    pub dim: String,
    pub pos: Pos,
}

/// The offers in chat, each with the number its button has.
#[derive(Default)]
pub struct Offers {
    last: u32,
    all: Vec<(u32, Offer)>,
}
impl Offers {
    /// Keeps an offer; the command that takes it.
    pub fn add(&mut self, offer: Offer) -> String {
        self.last = self.last.wrapping_add(1);
        if self.all.len() >= KEPT {
            self.all.remove(0);
        }
        self.all.push((self.last, offer));
        format!("/{COMMAND} {}", self.last)
    }
    /// The offer of a command without its slash. The outer None is for other commands, the inner
    /// one for an offer that is gone.
    pub fn find(&self, command: &str) -> Option<Option<Offer>> {
        let rest = command.strip_prefix(COMMAND)?;
        if !rest.is_empty() && !rest.starts_with(' ') {
            return None;
        }
        let n = rest.trim().parse::<u32>().ok();
        Some(self.all.iter().find(|(id, _)| Some(*id) == n).map(|(_, offer)| offer.clone()))
    }
}

/// Characters that are not seen or turn the text around; they could make a name look like another.
fn unseen(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}
fn is_dimension(s: &str) -> bool {
    let part = |s: &str, more: &[u8]| {
        !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-.".contains(&b) || more.contains(&b))
    };
    s.len() <= MAX_DIM && s.split_once(':').is_some_and(|(space, path)| part(space, b"") && part(path, b"/"))
}

/// The chat line for a waypoint, readable without the mod too. A group is shared as its middle.
pub fn line(w: &Waypoint) -> Option<String> {
    let [x, y, z] = w.anchor();
    let [x, y, z] = [x, y - 1.5, z].map(|v| v.floor() as i32);
    let name: String = w.name.chars().filter(|c| !unseen(*c)).collect();
    let text = format!("{MARK}{}: {x} {y} {z} ({})", clean_name(&name), w.dim);
    // What the others could not read is not sent.
    read(&text).map(|_| text)
}
/// The waypoint a chat line offers. `text` may have the sender before it, but nothing after it.
pub fn read(text: &str) -> Option<Offer> {
    let (_, rest) = text.split_once(MARK)?;
    let (rest, dim) = rest.strip_suffix(')')?.rsplit_once(" (")?;
    let (name, place) = rest.rsplit_once(": ")?;
    let mut numbers = place.split(' ').map(|v| {
        let n = v.parse::<i32>().ok()?;
        // One way to write a number: no plus, no zeros before it.
        (n.to_string() == v).then_some(n)
    });
    let pos = [numbers.next()??, numbers.next()??, numbers.next()??];
    let good = numbers.next().is_none()
        && in_world(pos[0]) && in_world(pos[2]) && (-MAX_Y..=MAX_Y).contains(&pos[1])
        && is_dimension(dim)
        && !name.is_empty() && clean_name(name) == name && !name.chars().any(unseen);
    good.then(|| Offer { name: name.to_string(), dim: dim.to_string(), pos })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn waypoint(name: &str, blocks: &[Pos]) -> Waypoint {
        Waypoint {
            id: 1, name: name.into(), dim: "minecraft:the_nether".into(), blocks: blocks.to_vec(), color: 0,
            icon: String::new(), sight: Sight::All, folder: None, death: false,
        }
    }

    #[test]
    fn a_shared_waypoint_comes_back() {
        for name in ["Base", "Farm: 1 2 3 (x)", "Über [Waypoint) ünter", "a: b"] {
            let text = line(&waypoint(name, &[[-5, -60, 7]])).unwrap();
            let offer = Offer { name: name.into(), dim: "minecraft:the_nether".into(), pos: [-5, -60, 7] };
            assert_eq!(read(&text), Some(offer.clone()));
            assert_eq!(read(&format!("<Steve> {text}")), Some(offer));
        }
        let group = line(&waypoint("G", &[[0, 0, 0], [4, 2, 4]])).unwrap();
        assert_eq!(group, "[Waypoint] G: 2 2 2 (minecraft:the_nether)");
    }
    #[test]
    fn the_longest_line_fits_a_message() {
        let mut w = waypoint(&"\u{1F600}".repeat(MAX_NAME), &[[-30_000_000, -4096, -30_000_000]]);
        w.dim = format!("a:{}", "b".repeat(MAX_DIM - 2));
        assert!(line(&w).unwrap().encode_utf16().count() <= 256);
        w.dim += "b";
        assert_eq!(line(&w), None);
    }
    #[test]
    fn lines_that_are_not_exactly_right_are_left_alone() {
        let good = "[Waypoint] A: 1 2 3 (minecraft:overworld)";
        assert!(read(good).is_some());
        for bad in [
            "", "A: 1 2 3 (minecraft:overworld)", "[Waypoint] A: 1 2 (minecraft:overworld)",
            "[Waypoint] A: 1 2 3 4 (minecraft:overworld)", "[Waypoint] A: 1 2 3 (minecraft:overworld) x",
            "[Waypoint] : 1 2 3 (minecraft:overworld)", "[Waypoint] A: 1 2 3 (overworld)", "[Waypoint] A: 1 2 3 (a:b c)",
            "[Waypoint] A: 1 2 3 (A:b)", "[Waypoint] A: 1 2 3 (a:)", "[Waypoint] A: 30000001 2 3 (a:b)",
            "[Waypoint] A: 1 99999 3 (a:b)", "[Waypoint] A: 1 2 99999999999 (a:b)", "[Waypoint] A: +1 2 3 (a:b)",
            "[Waypoint] A: 01 2 3 (a:b)", "[Waypoint] A: 1.5 2 3 (a:b)", "[Waypoint] A§c: 1 2 3 (a:b)",
            "[Waypoint] A\u{202e}B: 1 2 3 (a:b)", "[Waypoint]  A: 1 2 3 (a:b)", "[Waypoint] A\nB: 1 2 3 (a:b)",
        ] {
            assert_eq!(read(bad), None, "{bad}");
        }
        assert_eq!(read(&format!("[Waypoint] {}: 1 2 3 (a:b)", "x".repeat(MAX_NAME + 1))), None);
    }
    #[test]
    fn a_button_finds_its_own_offer() {
        let mut offers = Offers::default();
        let offer = |x| Offer { name: "A".into(), dim: "a:b".into(), pos: [x, 0, 0] };
        let commands: Vec<String> = (0..KEPT as i32 + 1).map(|x| offers.add(offer(x))).collect();
        assert_eq!(offers.find(&commands[0][1..]), Some(None));
        assert_eq!(offers.find(&commands[1][1..]), Some(Some(offer(1))));
        assert_eq!(offers.find(COMMAND), Some(None));
        assert_eq!(offers.find("block_waypoints_takes 1"), None);
        assert_eq!(offers.find("home"), None);
    }
}
