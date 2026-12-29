//! Which waypoints and map belong to the open single player world. The game names a world only by
//! its folder, and a new world can get the folder name of a deleted one; so an index beside the
//! files tells whose they are, by the world's seed.
use crate::rules::file_name;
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

#[cfg(test)]
mod tests {
    use super::*;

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
