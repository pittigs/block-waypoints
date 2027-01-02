//! Two addresses of one server: the map and the waypoints of the one the player is on are added to
//! those of the other, which both use from then on. The files of the first stay as they are, so
//! ending the link brings them back.
use crate::atlas::{self, MAX_BYTES, MAX_FILES};
use crate::map::{self, Region};
use crate::rules::{Store, file_name};
use crate::worlds::{self, Behind};
use crate::{Session, TOAST_MS, tr};
use mod_api::*;

/// What joining two maps may take of a tick.
const JOIN_MS: u64 = 6;

/// Maps being added to each other, a few files a tick.
pub struct Joining {
    from: Behind,
    to: Behind,
    /// Each world of the first address, and where it goes.
    worlds: Vec<(String, String)>,
    files: Vec<(String, String)>,
}

/// A server there is something saved of, and what its map takes.
pub struct Known {
    pub address: String,
    pub bytes: u64,
}

/// The address in a file's name. It has signs replaced, so what comes out is checked against the
/// hash; an unusual address is not found and has to be typed.
fn address_of(file: &str) -> Option<String> {
    let stem = file.trim_end_matches(".txt");
    let (name, _) = stem.strip_prefix("w_server_")?.rsplit_once('_')?;
    let dots = name.replace('_', ".");
    let port = dots.rsplit_once('.').map(|(host, port)| format!("{host}:{port}"));
    let right = |address: &String| file_name(&worlds::first_identity(address)).trim_end_matches(".txt") == stem;
    [Some(dots), port].into_iter().flatten().find(right)
}

/// The other servers, those with the largest map first.
fn known(host: &dyn ClientHost) -> Vec<Known> {
    let here = worlds::addresses();
    let mut all: Vec<Known> = Vec::new();
    let maps = atlas::stored(host).into_iter().map(|one| (one.folder.trim_start_matches("map/").to_string(), one.bytes));
    let waypoints = atlas::entries_at(host, &ConfigPath::root()).into_iter().map(|(name, _)| name);
    for (file, bytes) in maps.chain(waypoints.filter(|name| name.ends_with(".txt")).map(|name| (name, 0))) {
        let Some(address) = address_of(&file) else { continue };
        if !here.contains(&address) && !all.iter().any(|one| one.address == address) {
            all.push(Known { address, bytes });
        }
    }
    all
}

fn read(host: &dyn ClientHost, path: &str) -> Result<Option<Vec<u8>>, ()> {
    match host.data_files().read(&ConfigPath::new(path).map_err(drop)?) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(ConfigFileError::NotFound) => Ok(None),
        Err(_) => Err(()),
    }
}
fn write(host: &dyn ClientHost, path: &str, bytes: &[u8]) -> Result<(), ()> {
    host.data_files().write(&ConfigPath::new(path).map_err(drop)?, bytes).map_err(drop)
}
/// A world's waypoints; an error when they can't be read in full.
fn store(host: &dyn ClientHost, identity: &str) -> Result<Store, ()> {
    let Some(bytes) = read(host, &file_name(identity))? else { return Ok(Store::default()) };
    match std::str::from_utf8(&bytes).ok().and_then(Store::load) {
        Some((store, 0)) => Ok(store),
        _ => Err(()),
    }
}

/// Looks at everything first: nothing is written when it can't be done.
fn start(s: &mut Session, host: &dyn ClientHost, address: &str) -> Result<Joining, &'static str> {
    const FAILED: &str = "link_failed";
    let address = address.trim().to_lowercase();
    if address.is_empty() {
        return Err("link_unknown");
    }
    let from = worlds::current().filter(|_| worlds::linked().is_none()).filter(|from| !from.locked && !s.locked).ok_or(FAILED)?;
    let mut to = worlds::resolve(host, &address).ok_or(FAILED)?;
    if to.address == from.address {
        return Err("link_same");
    }
    let file = file_name(&to.first());
    let there = |path: &str| ConfigPath::new(path).is_ok_and(|p| !matches!(host.data_files().stat(&p), Ok(None)));
    if !there(&file) && !there(&atlas::world_folder(&file)) && to.names.is_empty() {
        return Err("link_unknown");
    }
    if !to.take_worlds(&from) {
        return Err("link_full");
    }
    let worlds: Vec<(String, String)> = std::iter::once("").chain(from.names.iter().map(|n| &**n))
        .map(|name| (from.world(name), to.world(name))).collect();
    s.atlas.save_all(host);
    let (mut files, mut count, mut bytes) = (Vec::new(), 0, 0);
    for (a, b) in &worlds {
        // The open world's are in memory and newer than their file.
        let own = if *a == s.identity { s.store.clone() } else { store(host, a).map_err(|()| FAILED)? };
        if !store(host, b).map_err(|()| FAILED)?.join(&own) {
            return Err("link_full");
        }
        let [old, new] = [a, b].map(|name| atlas::world_folder(&file_name(name)));
        for (path, len) in atlas::files_in(host, &old) {
            let to = path.replacen(&old, &new, 1);
            if !there(&to) {
                count += 1;
                bytes += len;
            }
            files.push((path, to));
        }
    }
    let used = atlas::usage(host);
    if used.0 + count > MAX_FILES || used.1 + bytes > MAX_BYTES {
        return Err("link_full");
    }
    Ok(Joining { from, to, worlds, files })
}

/// Adds one file of a map: as it is where there is none, else what the other has not seen.
fn add(host: &dyn ClientHost, from: &str, to: &str) -> Result<(), ()> {
    let Some(bytes) = read(host, from)? else { return Ok(()) };
    let Some(there) = read(host, to)? else { return write(host, to, &bytes) };
    if from.rsplit('/').next().and_then(map::parse_file_name).is_none() {
        return Ok(());
    }
    // A damaged file adds nothing, and is not written over.
    if let (Some(more), Some(mut region)) = (Region::decode(&bytes), Region::decode(&there))
        && region.fill(&more)
    {
        return write(host, to, &region.encode());
    }
    Ok(())
}

/// The link itself comes last: until then the other address only has some more of the same map.
fn finish(s: &Session, host: &dyn ClientHost, all: Joining) -> Result<(), ()> {
    for (a, b) in &all.worlds {
        let own = if *a == s.identity { s.store.clone() } else { store(host, a)? };
        let before = store(host, b)?;
        let mut after = before.clone();
        if !after.join(&own) {
            return Err(());
        }
        if after != before {
            write(host, &file_name(b), after.save().as_bytes())?;
        }
    }
    worlds::link(host, all.from, all.to).then_some(()).ok_or(())
}

/// Starts or goes on with a link that was asked for; true while the map has to wait for it.
pub fn tick(s: &mut Session, host: &dyn ClientHost) -> bool {
    if s.unlink {
        s.unlink = false;
        if !worlds::unlink(host) {
            fail(s, host, "link_failed");
        }
    }
    if s.clearing.is_none()
        && let Some(address) = s.link.take()
    {
        match start(s, host, &address) {
            Ok(joining) => s.joining = Some(joining),
            Err(why) => fail(s, host, why),
        }
    }
    let Some(mut all) = s.joining.take() else {
        if s.known.is_none() && s.ui.as_ref().is_some_and(crate::ui::Ui::is_link) {
            s.known = Some(known(host));
        }
        return false;
    };
    // Another world would be another file to open.
    s.world = None;
    let until = host.millis() + JOIN_MS;
    while let Some((from, to)) = all.files.pop() {
        if add(host, &from, &to).is_err() {
            fail(s, host, "link_failed");
            return false;
        }
        if host.millis() >= until {
            s.joining = Some(all);
            return true;
        }
    }
    if finish(s, host, all).is_err() {
        fail(s, host, "link_failed");
    }
    false
}
fn fail(s: &mut Session, host: &dyn ClientHost, why: &'static str) {
    match s.ui.as_mut().filter(|ui| ui.is_link()) {
        Some(ui) => ui.fail(why),
        None => s.toast = Some((tr(host, why), host.millis() + 2 * TOAST_MS)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_read_from_file_names() {
        let back = |address: &str| address_of(&file_name(&format!("server:{address}")));
        for address in ["mc.example.com", "203.0.113.7", "my-server.de:25570", "localhost"] {
            assert_eq!(back(address).as_deref(), Some(address));
        }
        // Not to be told from its name, so it isn't guessed.
        assert_eq!(back("a_b.de"), None);
        assert_eq!(address_of(&file_name("server:a.b#Lobby")), None);
        assert_eq!(address_of(&file_name("local:server_a.b")), None);
        assert_eq!(address_of("options.txt"), None);
    }
}
