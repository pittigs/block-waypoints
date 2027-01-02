//! Which waypoints and map belong to the open single player world. The game names a world only by
//! its folder, and a new world can get the folder name of a deleted one; so an index beside the
//! files tells whose they are, by the world's seed.
use crate::rules::{clean_name, file_name};
use mod_api::*;
use std::sync::Mutex;

/// The single player world opened last. It stays when its server stops: the window may still show it.
struct Open {
    seed: i64,
    /// It never ran before.
    new: bool,
    /// Its folder and the name its files go by, once that is known.
    named: Option<(String, String)>,
}
static OPEN: Mutex<Option<Open>> = Mutex::new(None);

pub fn opened(host: &dyn ServerHost) {
    let level = host.level("minecraft:overworld");
    let seed = level.and_then(|l| l.seed(host));
    let time = level.and_then(|l| l.game_time(host));
    if let Ok(mut open) = OPEN.lock() {
        *open = seed.map(|seed| Open { seed, new: time == Some(0), named: None });
    }
}

/// The name the files of the world in `folder` go by.
pub fn identity(host: &dyn ClientHost, folder: &str) -> String {
    let first = format!("local:{folder}");
    let Ok(mut open) = OPEN.lock() else { return first };
    let Some(open) = open.as_mut() else { return first };
    if let Some((of, name)) = &open.named
        && of == folder
    {
        return name.clone();
    }
    let name = find(host, &first, open.seed, open.new);
    open.named = Some((folder.to_string(), name.clone()));
    name
}
fn find(host: &dyn ClientHost, first: &str, seed: i64, new: bool) -> String {
    let file = file_name(first);
    let Ok(path) = ConfigPath::new(&format!("{}.worlds", file.trim_end_matches(".txt"))) else { return first.to_string() };
    let files = host.data_files();
    let index = match files.read(&path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(ConfigFileError::NotFound) => String::new(),
        // Whose files these are can't be told: they are neither shown nor written over.
        Err(_) => return format!("{first}@{seed}"),
    };
    let there = |path: &str| ConfigPath::new(path).is_ok_and(|p| !matches!(files.stat(&p), Ok(None)));
    let old = there(&file) || there(&format!("map/{}", file.trim_end_matches(".txt")));
    let (name, known) = choose(first, &index, seed, new, old);
    if !known {
        let _ = files.write(&path, format!("{index}{seed}\t{name}\n").as_bytes());
    }
    name
}

/// The world's name, and whether the index has it. `old` are files from before there was an index.
fn choose(first: &str, index: &str, seed: i64, new: bool, old: bool) -> (String, bool) {
    let known: Vec<(&str, &str)> = index.lines().filter_map(|l| l.split_once('\t')).collect();
    let mine = known.iter().rev().find(|(of, _)| of.parse() == Ok(seed));
    if let Some((_, name)) = mine
        && !new
    {
        return (name.to_string(), true);
    }
    // Files without an owner are a played world's; it may be this one, unless this one is new.
    if known.is_empty() && !(new && old) {
        return (first.to_string(), false);
    }
    let taken = |name: &str| known.iter().any(|(_, n)| *n == name);
    let base = format!("{first}@{seed}");
    let name = std::iter::once(base.clone()).chain((2..).map(|n| format!("{base}.{n}"))).find(|n| !taken(n));
    (name.unwrap_or(base), false)
}

pub const MAX_WORLD_NAME: usize = 24;
const MAX_WORLDS: usize = 50;

/// The worlds behind one server address. A client is not told which of a server's worlds it is in,
/// so the player names them; the first has no name and keeps the files of the address itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Behind {
    pub address: String,
    now: String,
    pub names: Vec<String>,
    /// Another address of the same server, whose files are used instead; empty for none.
    same: String,
    /// Its file could not be read, so it must not be written over: it may hold a link.
    pub locked: bool,
}
/// The address the player came by, and what it leads to.
static BEHIND: Mutex<Option<(String, Behind)>> = Mutex::new(None);

/// The name the files of an address's first world go by.
pub fn first_identity(address: &str) -> String {
    format!("{}{address}", crate::SERVER)
}

impl Behind {
    fn parse(address: &str, text: &str) -> Self {
        let mut all = Self { address: address.to_string(), ..Self::default() };
        for line in text.lines() {
            match line.split_once('\t') {
                Some(("now", name)) => all.now = name.to_string(),
                Some(("same", address)) => all.same = address.to_string(),
                Some(("world", name)) if all.names.len() < MAX_WORLDS => all.names.push(name.to_string()),
                _ => {}
            }
        }
        if !all.names.contains(&all.now) {
            all.now.clear();
        }
        all
    }
    fn text(&self) -> String {
        let names: String = self.names.iter().map(|name| format!("world\t{name}\n")).collect();
        let same = if self.same.is_empty() { String::new() } else { format!("same\t{}\n", self.same) };
        format!("now\t{}\n{names}{same}", self.now)
    }
    /// Goes to a world, a new one when none has that name; false when there is no room for one.
    fn choose(&mut self, name: &str) -> bool {
        let name: String = clean_name(name).chars().take(MAX_WORLD_NAME).collect::<String>().trim().into();
        if !name.is_empty() && !self.names.contains(&name) {
            if self.names.len() >= MAX_WORLDS {
                return false;
            }
            self.names.push(name.clone());
        }
        self.now = name;
        true
    }
    /// Gets another address's worlds too, and goes to the one the player is in; false when there
    /// is no room for them.
    pub fn take_worlds(&mut self, other: &Behind) -> bool {
        let new: Vec<String> = other.names.iter().filter(|name| !self.names.contains(name)).cloned().collect();
        self.names.extend(new);
        self.now = other.now.clone();
        self.names.len() <= MAX_WORLDS
    }
    pub fn first(&self) -> String {
        first_identity(&self.address)
    }
    /// The name the files of one of its worlds go by.
    pub fn world(&self, name: &str) -> String {
        let world = if name.is_empty() { String::new() } else { format!("#{name}") };
        format!("{}{world}", self.first())
    }
    fn identity(&self) -> String {
        self.world(&self.now)
    }
    fn path(&self) -> Option<ConfigPath> {
        ConfigPath::new(&format!("{}.behind", file_name(&self.first()).trim_end_matches(".txt"))).ok()
    }
    /// What is kept of an address; None when that can't be read.
    fn read(host: &dyn ClientHost, address: &str) -> Option<Self> {
        let fresh = Self { address: address.to_string(), ..Self::default() };
        match host.data_files().read(&fresh.path()?) {
            Ok(bytes) => Some(Self::parse(address, &String::from_utf8_lossy(&bytes))),
            Err(ConfigFileError::NotFound) => Some(fresh),
            Err(_) => None,
        }
    }
    fn write(&self, host: &dyn ClientHost) -> bool {
        !self.locked && self.path().is_some_and(|path| host.data_files().write(&path, self.text().as_bytes()).is_ok())
    }
}
/// Goes from address to address until one has files of its own.
fn lead(address: &str, read: impl Fn(&str) -> Option<Behind>) -> Option<Behind> {
    let mut seen = vec![address.to_string()];
    let mut all = read(address)?;
    while !all.same.is_empty() && !seen.contains(&all.same) {
        seen.push(all.same.clone());
        all = read(&all.same)?;
    }
    Some(all)
}
pub fn resolve(host: &dyn ClientHost, address: &str) -> Option<Behind> {
    lead(address, |address| Behind::read(host, address))
}
/// The address whose files are open, with its worlds.
pub fn current() -> Option<Behind> {
    BEHIND.lock().ok()?.as_ref().map(|(_, b)| b.clone())
}
/// The address the player came by, and the other one it is linked to.
pub fn linked() -> Option<(String, String)> {
    let behind = BEHIND.lock().ok()?;
    behind.as_ref().filter(|(by, b)| *by != b.address).map(|(by, b)| (by.clone(), b.address.clone()))
}
/// The address the player came by, and the one whose files are open.
pub fn addresses() -> Vec<String> {
    let behind = BEHIND.lock().ok();
    behind.as_ref().and_then(|b| b.as_ref()).map_or_else(Vec::new, |(by, b)| vec![by.clone(), b.address.clone()])
}
/// From now on `from` uses the files of `to`; false when that can't be kept.
pub fn link(host: &dyn ClientHost, from: Behind, to: Behind) -> bool {
    let Ok(mut behind) = BEHIND.lock() else { return false };
    let from = Behind { same: to.address.clone(), ..from };
    let Some(before) = Behind::read(host, &to.address) else { return false };
    if !to.write(host) {
        return false;
    }
    let kept = from.write(host);
    if kept {
        *behind = Some((from.address, to));
    } else {
        // Without the link, the other address stays in the world it was in.
        before.write(host);
    }
    kept
}
/// The address the player came by gets its own files again.
pub fn unlink(host: &dyn ClientHost) -> bool {
    let Ok(mut behind) = BEHIND.lock() else { return false };
    let Some(by) = behind.as_ref().map(|(by, _)| by.clone()) else { return false };
    let Some(own) = Behind::read(host, &by).map(|own| Behind { same: String::new(), ..own }) else { return false };
    let kept = own.write(host);
    if kept {
        *behind = Some((by, own));
    }
    kept
}
/// The name the files of the chosen world behind `address` go by.
pub fn server_identity(host: &dyn ClientHost, address: &str) -> String {
    let Ok(mut behind) = BEHIND.lock() else { return first_identity(address) };
    match &*behind {
        Some((by, known)) if by == address => known.identity(),
        _ => {
            let fresh = || Behind { address: address.to_string(), locked: true, ..Behind::default() };
            let found = resolve(host, address).unwrap_or_else(fresh);
            behind.insert((address.to_string(), found)).1.identity()
        }
    }
}
/// The chosen world and the names of all; empty for the first.
pub fn behind_server() -> (String, Vec<String>) {
    BEHIND.lock().ok().and_then(|b| b.as_ref().map(|(_, b)| (b.now.clone(), b.names.clone()))).unwrap_or_default()
}
/// Goes to another world of the server; false when that can't be kept.
pub fn choose_behind(host: &dyn ClientHost, name: &str) -> bool {
    let Ok(mut behind) = BEHIND.lock() else { return false };
    let Some((_, known)) = behind.as_mut() else { return false };
    let mut next = known.clone();
    let kept = next.choose(name) && next.write(host);
    if kept {
        *known = next;
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worlds_behind_a_server_are_kept_apart() {
        let mut all = Behind::parse("a.b", "");
        // What was there before keeps its files.
        assert_eq!(all.identity(), "server:a.b");
        assert!(all.choose(" Survival\t"));
        assert_eq!(all.identity(), "server:a.b#Survival");
        assert_eq!(Behind::parse("a.b", &all.text()), all);
        assert!(all.choose("Lobby") && all.choose("Survival") && all.choose(""));
        assert_eq!((all.identity().as_str(), all.names.len()), ("server:a.b", 2));
        assert_eq!(Behind::parse("a.b", "now\tgone\nrubbish").now, "");
        (0..60).for_each(|i| { all.choose(&format!("w{i}")); });
        assert_eq!(all.names.len(), MAX_WORLDS);
    }

    #[test]
    fn linked_addresses_lead_to_one() {
        let files = [("ip", "now\t\nworld\tOld\nsame\tname\n"), ("name", "now\tLobby\nworld\tLobby\n"), ("far", "same\tip"), ("a", "same\tb"), ("b", "same\ta")];
        let read = |address: &str| {
            let text = files.iter().find(|(of, _)| *of == address).map_or("", |(_, text)| text);
            Some(Behind::parse(address, text))
        };
        let to = |address: &str| lead(address, read).unwrap().identity();
        assert_eq!([to("name"), to("ip"), to("far")], ["server:name#Lobby", "server:name#Lobby", "server:name#Lobby"]);
        assert_eq!(to("new"), "server:new");
        // A ring, which only a hand can make, ends somewhere.
        assert_eq!(to("a"), "server:b");
        // What the address had itself is still there for when the link ends.
        let own = read("ip").unwrap();
        assert_eq!((own.names.clone(), Behind::parse("ip", &own.text())), (vec!["Old".to_string()], own));
        let with = |now: &str, names: Vec<String>| Behind { now: now.into(), names, ..Behind::default() };
        let mut all = with("a", vec!["a".into(), "b".into()]);
        assert!(all.take_worlds(&with("c", vec!["b".into(), "c".into()])));
        assert_eq!((&*all.now, all.names.join(" ")), ("c", "a b c".to_string()));
        assert!(!all.take_worlds(&with("", (0..MAX_WORLDS).map(|i| i.to_string()).collect())));
    }

    /// Opens a world and keeps what the index would hold.
    fn open(index: &mut String, seed: i64, new: bool, old: bool) -> String {
        let (name, known) = choose("local:W", index, seed, new, old);
        if !known {
            *index += &format!("{seed}\t{name}\n");
        }
        name
    }

    #[test]
    fn files_from_before_the_index_stay_with_their_world() {
        let mut index = String::new();
        assert_eq!(open(&mut index, 5, false, true), "local:W");
        assert_eq!(open(&mut index, 5, false, true), "local:W");
        assert_eq!(open(&mut index, -6, true, true), "local:W@-6");
        assert_eq!(open(&mut index, -6, false, true), "local:W@-6");
        // The first world put back in its folder finds its own again.
        assert_eq!(open(&mut index, 5, false, true), "local:W");
    }
    #[test]
    fn a_new_world_never_takes_old_files() {
        let mut index = String::new();
        assert_eq!(open(&mut index, 5, true, true), "local:W@5");
        assert_eq!(open(&mut index, 5, true, true), "local:W@5.2");
        assert_eq!(open(&mut index, 5, false, true), "local:W@5.2");
        assert_eq!(open(&mut String::new(), 5, true, false), "local:W");
    }
    #[test]
    fn another_seed_is_another_world() {
        let mut index = String::new();
        assert_eq!(open(&mut index, 5, true, false), "local:W");
        assert_eq!(open(&mut index, 7, false, true), "local:W@7");
    }
}
