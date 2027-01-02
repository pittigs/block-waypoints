//! Block Waypoints: waypoints made of one or many blocks, highlighted in the world, with labels,
//! icons and folders, and a map that remembers where the player was. Everything stays on the
//! client but a waypoint the player shares.
//! `rules.rs` holds the waypoints' rules, `ui.rs` their screen, `map.rs` the map's rules and
//! `atlas.rs` its recording and screen, `players.rs` the other players on it, `worlds.rs`
//! whose files are whose, `picture.rs` the map as a file, `labels.rs` where labels go in the
//! world, `share.rs` waypoints in chat; the hooks here only connect them to the game.
mod atlas;
mod join;
mod labels;
mod map;
mod picture;
mod players;
mod rules;
mod share;
mod ui;
mod worlds;

use mod_api::text::{TextClick, TextStyle};
use mod_api::*;
use rules::*;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use ui::{Ui, distance};

const ID: &str = "block_waypoints";
const LAYER: &str = "block_waypoints:labels";
/// Highlights past this many blocks are not drawn; the label still is.
const HIGHLIGHT_RANGE: f64 = 256.0;
/// Of the frame's 4096 lines and quads, which every mod shares.
const DRAW_BUDGET: usize = 1500;
const UNDO: usize = 20;
const TOAST_MS: u64 = 2500;
/// Within this many blocks a target is reached, once the player was farther away than `LEFT`.
const REACHED: f64 = 4.0;
const LEFT: f64 = 12.0;

struct Paint {
    id: u32,
    erase: bool,
    last: Pos,
}

/// An item the icon list offers.
pub struct Item {
    pub key: ItemKey,
    pub id: String,
    pub name: String,
}

pub struct Session {
    identity: String,
    store: Store,
    /// The file could not be read, so it must not be written over.
    locked: bool,
    dirty: bool,
    undo: Vec<Store>,
    ui: Option<Ui>,
    atlas: atlas::Atlas,
    players: players::Players,
    /// The map screen; `ui` lies over it when both are open.
    screen: Option<atlas::Screen>,
    flip_corner: bool,
    /// The list's next order was asked for.
    next_sort: bool,
    /// The waypoint at the crosshair in the last frame.
    focus: Cell<Option<u32>>,
    /// Waypoints the player was away from, so coming to them counts.
    left: HashSet<u32>,
    /// Another world behind the server was chosen.
    world: Option<String>,
    /// Another address of this server to link, the link being made, and whether to end one.
    link: Option<String>,
    joining: Option<join::Joining>,
    unlink: bool,
    /// The servers there is something saved of, for the screen that links them.
    known: Option<Vec<join::Known>>,
    /// The map to delete, and the one being deleted.
    clear: Option<String>,
    clearing: Option<atlas::Clearing>,
    /// What the maps take, for the storage screen.
    stored: Option<Vec<atlas::Stored>>,
    /// The picture that was asked for, and the one in the making.
    shot: Option<atlas::Shot>,
    shooting: Option<atlas::Shooting>,
    /// The waypoint to send to chat.
    share: Option<u32>,
    offers: share::Offers,
    /// An offer that was clicked in chat; its form opens next.
    taken: Option<share::Offer>,
    paint: Option<Paint>,
    held: bool,
    items: Vec<Item>,
    shapes: HashMap<u32, (Vec<Pos>, Shape)>,
    toast: Option<(String, u64)>,
}

impl Session {
    /// Keeps the store as it is for Undo; the caller changes it next.
    fn remember(&mut self) {
        if self.undo.len() >= UNDO {
            self.undo.remove(0);
        }
        self.undo.push(self.store.clone());
        self.dirty = true;
    }
}

static STATE: Mutex<Option<Session>> = Mutex::new(None);

/// The mod's text `key` in the player's language.
pub fn tr(host: &dyn ClientHost, key: &str) -> String {
    mod_api::prelude::ConfigClientHost::translate(host, &format!("{ID}.{key}")).unwrap_or_else(|| key.replace('_', " "))
}
/// The game's own name of an item or block, in the player's language.
fn game_name(host: &dyn ClientHost, kinds: &[&str], id: &str) -> String {
    let path = id.replace(':', ".");
    kinds
        .iter()
        .find_map(|kind| mod_api::prelude::ConfigClientHost::translate(host, &format!("{kind}.{path}")))
        .unwrap_or_else(|| id.rsplit(':').next().unwrap_or_default().replace('_', " "))
}
pub fn player_at(host: &dyn ClientHost) -> Option<(String, [f64; 3])> {
    let player = host.local_player()?;
    let at = player.entity().position(host)?;
    at.iter().all(|v| v.is_finite()).then_some(())?;
    Some((player.dimension(host)?.to_string(), at))
}
pub fn player_block(host: &dyn ClientHost) -> Option<(String, Pos)> {
    let (dim, at) = player_at(host)?;
    Some((dim, at.map(|v| v.floor() as i32)))
}
fn world_identity(host: &dyn ClientHost) -> Option<String> {
    let server = host.client_session().client_server()?;
    if server.integrated_local {
        Some(worlds::identity(host, &server.save_folder.or(server.name)?))
    } else {
        Some(worlds::server_identity(host, &server.address?.to_lowercase()))
    }
}
const SERVER: &str = "server:";
/// Whether that is someone else's world. A world opened to LAN is the host's own.
fn is_server(identity: &str) -> bool {
    identity.starts_with(SERVER)
}

fn open_session(host: &dyn ClientHost, identity: String) -> Session {
    let (mut store, mut locked, mut toast) = (Store::default(), false, None);
    if let Ok(path) = ConfigPath::new(&file_name(&identity)) {
        match host.data_files().read(&path) {
            Ok(bytes) => {
                let loaded = std::str::from_utf8(&bytes).ok().and_then(Store::load);
                let clean = matches!(loaded, Some((_, 0)));
                // The last good file is kept beside it, or the damaged one before it is replaced.
                let copy = format!("{}.{}", path.as_str(), if clean { "bak" } else { "damaged" });
                let copied = ConfigPath::new(&copy)
                    .is_ok_and(|copy| host.data_files().write(&copy, &bytes).is_ok());
                if !clean {
                    locked = !copied;
                    toast = Some((tr(host, "damaged"), host.millis() + 4 * TOAST_MS));
                }
                store = loaded.map(|(store, _)| store).unwrap_or_default();
            }
            Err(ConfigFileError::NotFound) => {}
            Err(_) => {
                locked = true;
                toast = Some((tr(host, "unreadable"), host.millis() + 4 * TOAST_MS));
            }
        }
    }
    if toast.is_none()
        && let Some((_, name)) = identity.split_once('#').filter(|_| is_server(&identity))
    {
        toast = Some((tr(host, "worlds_now").replace("%s", name), host.millis() + TOAST_MS));
    }
    if toast.is_none()
        && is_server(&identity)
        && let Some((_, to)) = worlds::linked()
    {
        toast = Some((tr(host, "link_now").replace("%s", &to), host.millis() + TOAST_MS));
    }
    let items = host
        .item_keys()
        .into_iter()
        .map(|key| (key, key.id(host).to_string()))
        .filter(|(_, id)| id != "minecraft:air")
        .map(|(key, id)| Item { key, name: game_name(host, &["item", "block"], &id), id })
        .collect();
    Session {
        identity, store, locked, dirty: false, undo: Vec::new(), ui: None, paint: None, held: false,
        atlas: atlas::Atlas::default(), players: players::Players::default(), screen: None, flip_corner: false,
        next_sort: false, focus: Cell::new(None), left: HashSet::new(), world: None, link: None, joining: None, unlink: false, known: None, clear: None, clearing: None, stored: None,
        shot: None, shooting: None, share: None, offers: share::Offers::default(), taken: None,
        items, shapes: HashMap::new(), toast,
    }
}

fn save(host: &dyn ClientHost, s: &mut Session) {
    if !std::mem::take(&mut s.dirty) || s.locked {
        return;
    }
    let done = ConfigPath::new(&file_name(&s.identity))
        .is_ok_and(|path| host.data_files().write(&path, s.store.save().as_bytes()).is_ok());
    if !done {
        s.toast = Some((tr(host, "not_saved"), host.millis() + 4 * TOAST_MS));
    }
}

fn save_everything(host: &dyn ClientHost) {
    if let Ok(mut state) = STATE.lock()
        && let Some(s) = state.as_mut()
    {
        save(host, s);
        s.atlas.save_all(host);
    }
}

/// The block looked at: its place, its item and its name.
fn target(host: &dyn ClientHost) -> Option<(Pos, String, String)> {
    let reach = host.setting_f64("reach").unwrap_or(64.0) as f32;
    let hit = host.raycast(reach)?;
    let id = hit.block.id(host).to_string();
    let item = host.block_item(hit.block).map(|key| key.id(host).to_string());
    let item = item.filter(|id| id != "minecraft:air").unwrap_or_default();
    let name = game_name(host, &["block"], &id);
    Some(([hit.block_x, hit.block_y, hit.block_z], item, name))
}

/// The create key went down: a new waypoint on the block looked at, or that block out of the
/// waypoint that has it, or with no block in reach a waypoint where the player stands.
fn press(host: &dyn ClientHost, s: &mut Session) {
    let Some((dim, feet)) = player_block(host) else { return };
    let found = target(host);
    if let Some((pos, ..)) = &found
        && let Some(id) = s.store.at(&dim, *pos)
    {
        s.remember();
        s.store.erase(id, *pos);
        s.paint = Some(Paint { id, erase: true, last: *pos });
        s.toast = Some((tr(host, "removed"), host.millis() + TOAST_MS));
        return;
    }
    let on_block = found.is_some();
    let (pos, icon, name) =
        found.unwrap_or_else(|| (feet, "minecraft:compass".into(), tr(host, "new_waypoint")));
    let name = s.store.free_name(&clean_name(&name));
    let before = s.store.clone();
    let added = s.store.add(Waypoint {
        id: 0, name: name.clone(), dim, blocks: vec![pos], color: before.next_color(), icon,
        sight: Sight::All, folder: None, death: false,
    });
    let text = match added {
        Some(id) => {
            let after = std::mem::replace(&mut s.store, before);
            s.remember();
            s.store = after;
            if on_block {
                s.paint = Some(Paint { id, erase: false, last: pos });
            }
            format!("+ {name}")
        }
        None => tr(host, "error_full"),
    };
    s.toast = Some((text, host.millis() + TOAST_MS));
}

/// The key is still held: the blocks the crosshair passes join the group, or leave it.
fn paint(host: &dyn ClientHost, s: &mut Session) {
    let Some(p) = &mut s.paint else { return };
    let Some((pos, ..)) = target(host) else { return };
    if pos == p.last {
        return;
    }
    p.last = pos;
    let Some((dim, _)) = player_block(host) else { return };
    let same_dim = s.store.waypoint(p.id).is_some_and(|w| w.dim == dim);
    let owner = s.store.at(&dim, pos);
    if same_dim && p.erase && owner == Some(p.id) {
        s.dirty |= s.store.erase(p.id, pos);
    } else if same_dim && !p.erase && owner.is_none() && s.store.paint(p.id, pos) {
        s.dirty = true;
        let blocks = s.store.waypoint(p.id).map_or(0, |w| w.blocks.len());
        let text = tr(host, "blocks").replace("%s", &blocks.to_string());
        s.toast = Some((text, host.millis() + TOAST_MS));
    }
}

/// The hide key: the waypoint at the crosshair, or the one whose block is looked at, goes out of sight.
fn hide(host: &dyn ClientHost, s: &mut Session) {
    let at_block = || {
        let (dim, _) = player_block(host)?;
        s.store.at(&dim, target(host)?.0)
    };
    let found = s.focus.get().or_else(at_block).and_then(|id| s.store.waypoint(id)).map(|w| (w.id, w.name.clone()));
    let text = match found {
        Some((id, name)) => {
            s.remember();
            s.store.hide(id);
            tr(host, "hidden_one").replace("%s", &name)
        }
        None => tr(host, "hidden_none"),
    };
    s.toast = Some((text, host.millis() + TOAST_MS));
}

/// The target ends where the player comes to it, and so does a death's waypoint when that is wanted.
fn arrive(host: &dyn ClientHost, s: &mut Session) {
    let Some((dim, at)) = player_at(host) else { return };
    let deaths = host.setting_bool("deaths_done").unwrap_or(false);
    let death = tr(host, "death");
    // A renamed one is the player's own.
    let ends = |w: &Waypoint| s.store.target == Some(w.id) || (deaths && w.death && w.name == death);
    let mut done = Vec::new();
    for w in s.store.waypoints.iter().filter(|w| ends(w)) {
        if w.dim != dim || !w.reached(at, LEFT) {
            s.left.insert(w.id);
        } else if w.reached(at, REACHED) && s.left.remove(&w.id) {
            done.push((w.id, w.name.clone(), deaths && w.death && w.name == death));
        }
    }
    for (id, name, remove) in done {
        if s.store.target == Some(id) {
            s.store.target = None;
            s.dirty = true;
        }
        if remove {
            s.remember();
            s.store.remove_all(&HashSet::from([id]));
        }
        s.toast = Some((tr(host, "reached").replace("%s", &name), host.millis() + TOAST_MS));
    }
}

/// Of the waypoint the player is on the way to, when it is not in sight: an arrow at the screen's
/// edge, with its icon and how far it is.
fn way_to(host: &dyn ClientHost, draw: &mut dyn DrawContext, w: &Waypoint, at: [f64; 3], text: &str) {
    let Some(camera) = host.camera() else { return };
    let eye = [camera.position[0], camera.position[1] + camera.eye_height as f64, camera.position[2]];
    let to = std::array::from_fn(|a| at[a] - eye[a]);
    // Room for the boss bars above and the hotbar below.
    let (place, [dx, dy]) = labels::edge(camera.yaw, camera.pitch, to, draw.size(), [26.0, 30.0, 70.0]);
    for (size, argb) in [(1.0, 0xFF000000), (0.7, 0xFF000000 | w.color)] {
        let point = |along: f32, side: f32| GuiVertex {
            pos: [place[0] + dx * (14.0 + along * size) - dy * side * size, place[1] + dy * (14.0 + along * size) + dx * side * size],
            argb,
        };
        draw.triangles(&[[point(7.0, 0.0), point(-4.0, 7.0), point(-4.0, -7.0)]]);
    }
    ui::icon(host, draw, &w.icon, w.color, place.map(|v| v - 7.0), 14.0);
    let width = draw.text_width(text);
    let x = (place[0] - width / 2.0).clamp(3.0, (draw.size()[0] - width - 3.0).max(3.0));
    // On the side of the icon where the arrow isn't.
    let y = if dy > 0.3 { place[1] - 19.0 } else { place[1] + if dy < -0.7 { 9.0 } else { 16.0 } };
    draw.fill([x - 2.0, y - 1.0, width + 4.0, 10.0], 0x60000000);
    draw.text(text, [x, y], 0xFFFFFFFF, true);
}

#[derive(Default)]
struct Mod;

#[mod_api::horizon_mod]
impl Hooks for Mod {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        for (id, key) in [("create", "key.keyboard.h"), ("list", "key.keyboard.j"), ("map", "key.keyboard.m"), ("hide", "key.keyboard.n"), ("toggle", "key.keyboard.unknown")] {
            r.register_key_mapping(
                KeyRegistration::new(id, key)
                    .label(&format!("{ID}.key.{id}"))
                    .context(KeyConflictContext::InGame),
            );
        }
        let label = |key: &str| format!("{ID}.setting.{key}");
        for (key, on) in [("show", true), ("walls", true), ("names", true), ("distance", true), ("deaths", true)] {
            let _ = r.register_setting(SettingSpec::toggle(key, label(key), on));
        }
        for (key, min, max, step, default) in [
            ("fill", 0.0, 100.0, 5.0, 25.0),
            ("outline", 0.0, 6.0, 0.5, 2.0),
            ("size", 0.5, 2.0, 0.1, 1.0),
            ("range", 0.0, 10000.0, 100.0, 0.0),
            ("reach", 5.0, 128.0, 1.0, 64.0),
        ] {
            let _ = r.register_setting(SettingSpec::range(key, label(key), min, max, step, default));
        }
        let _ = r.register_setting(SettingSpec::toggle("deaths_done", label("deaths_done"), false));
        let _ = r.register_setting(SettingSpec::choice("sort", label("sort"), ui::SORTS.map(|key| format!("{ID}.{key}")), 0));
        let _ = r.register_setting(SettingSpec::toggle("map_save", label("map_save"), true));
        // It shows caves nobody has been in, so the player has to choose it.
        let _ = r.register_setting(SettingSpec::toggle("caves", label("caves"), false));
        // The same goes for the Nether's layers, on servers.
        let _ = r.register_setting(SettingSpec::toggle("nether", label("nether"), false));
        for key in ["corner", "corner_round", "corner_turn", "corner_names"] {
            let _ = r.register_setting(SettingSpec::toggle(key, label(key), false));
        }
        let _ = r.register_setting(SettingSpec::toggle("players", label("players"), false));
        let corners = ["top_right", "top_left", "bottom_right", "bottom_left"].map(&label);
        let _ = r.register_setting(SettingSpec::choice("corner_at", label("corner_at"), corners, 0));
        let _ = r.register_setting(SettingSpec::range("corner_size", label("corner_size"), 48.0, 192.0, 8.0, 96.0));
        let _ = r.register_setting(SettingSpec::range("corner_zoom", label("corner_zoom"), 0.5, 4.0, 0.5, 1.0));
    }

    fn client_tick_post(&self, host: &mut dyn ClientHost, _: &mut ClientTickPostEvent) {
        let create = host.consume_click(ID, "create");
        let list = host.consume_click(ID, "list");
        let map = host.consume_click(ID, "map");
        let toggle = host.consume_click(ID, "toggle");
        let hide_one = host.consume_click(ID, "hide");
        while host.consume_click(ID, "create") {}
        let identity = host.local_player().and_then(|_| world_identity(host));
        let own_screen = host.mod_screen() == Some(ID);
        let (mut open, mut close, mut flip, mut shut) = (false, false, false, false);
        let (mut line, mut sort) = (None, false);
        if toggle {
            let on = host.setting_bool("show").unwrap_or(true);
            host.set_setting(ID, "show", if on { "false" } else { "true" });
        }
        if let Ok(mut state) = STATE.lock() {
            if state.as_ref().map(|s| &s.identity) != identity.as_ref() {
                if let Some(s) = state.as_mut() {
                    save(host, s);
                    atlas::close(s, host);
                }
                *state = identity.map(|identity| open_session(host, identity));
            }
            let Some(s) = state.as_mut() else { return };

            let dead_at = host.local_player().and_then(|p| p.last_death_location(host));
            if let Some(at) = dead_at {
                let (p, dim) = (at.pos(), at.dimension().to_string());
                let make = host.setting_bool("deaths").unwrap_or(true);
                let before = s.store.last_death.clone();
                s.store.record_death(&dim, [p.x, p.y, p.z], &tr(host, "death"), make);
                s.dirty |= s.store.last_death != before;
            }

            arrive(host, s);
            if hide_one {
                hide(host, s);
            }

            // A held key also clicks through its auto-repeat, so a press is the first of them.
            let down = host.is_down(ID, "create");
            if create && !s.held {
                press(host, s);
            } else if down {
                paint(host, s);
            }
            s.held = down;
            if !down {
                s.paint = None;
                save(host, s);
            }

            if own_screen {
                if s.ui.as_ref().is_some_and(|ui| ui.close) {
                    s.ui = None;
                }
                close = s.ui.is_none() && s.screen.is_none();
            } else {
                s.ui = None;
                atlas::leave_screen(s, host);
                if s.taken.is_some() && host.current_screen().is_some() {
                    // The chat it was clicked in goes first.
                    shut = true;
                } else if let Some(offer) = s.taken.take() {
                    s.ui = Some(Ui::new_waypoint(s, &offer.name, offer.dim, offer.pos));
                } else if list {
                    s.ui = Some(Ui::list());
                } else if map {
                    s.screen = player_at(host).map(|(_, at)| atlas::Screen::new(at));
                }
                open = s.ui.is_some() || s.screen.is_some();
            }
            // While two maps are joined, nothing is recorded: it would miss the one they become.
            if !join::tick(s, host) {
                atlas::tick(s, host);
            }
            flip = std::mem::take(&mut s.flip_corner);
            sort = std::mem::take(&mut s.next_sort);
            if let Some(name) = s.world.take()
                && !worlds::choose_behind(host, &name)
            {
                s.toast = Some((tr(host, "worlds_failed"), host.millis() + 2 * TOAST_MS));
            }
            if let Some(w) = s.share.take().and_then(|id| s.store.waypoint(id)) {
                line = Some(share::line(w));
            }
        }
        // Outside the lock: a screen change fires hooks.
        if flip {
            let on = host.setting_bool("corner").unwrap_or(false);
            host.set_setting(ID, "corner", if on { "false" } else { "true" });
        }
        if sort {
            let next = (host.setting_choice("sort").unwrap_or(0) + 1) % Sort::ALL.len() as u32;
            host.set_setting(ID, "sort", &next.to_string());
        }
        if let Some(line) = line
            && !line.is_some_and(|line| host.send_chat(&line).is_ok())
            && let Ok(mut state) = STATE.lock()
            && let Some(s) = state.as_mut()
        {
            s.toast = Some((tr(host, "share_failed"), host.millis() + 2 * TOAST_MS));
        }
        if shut {
            host.close_screen();
        }
        if close {
            host.mod_screen_close(ID);
        }
        if open {
            host.mod_screen_open(ID);
        }
    }

    /// A line that shares a waypoint gets a button; the line itself stays as it is.
    fn client_chat_received(&self, host: &mut dyn ClientHost, event: &mut ClientChatReceivedEvent<'_>) -> Flow {
        let own = host.local_player().and_then(|p| p.entity().known_uuid(host));
        if event.overlay || (event.sender != 0 && own == Some(event.sender)) {
            return Flow::Continue;
        }
        let text = match event.player_message {
            Some(m) if m.filter != ChatFilter::PassThrough => return Flow::Continue,
            Some(m) => m.unsigned_content.as_ref().map_or_else(|| m.body.clone(), Text::plain),
            None => event.message.plain(),
        };
        let Some(offer) = share::read(&text) else { return Flow::Continue };
        let Ok(mut state) = STATE.lock() else { return Flow::Continue };
        let Some(s) = state.as_mut() else { return Flow::Continue };
        let mut style = TextStyle::default();
        style.color = Some("aqua".into());
        style.click = Some(TextClick::RunCommand(s.offers.add(offer)));
        style.hover = Some(TextHover::Text(Box::new(Text::literal(tr(host, "share_take_hint")))));
        let button = Text::literal(format!(" [{}]", tr(host, "share_take"))).with_style(style);
        *event.message = Text::literal("").append(std::mem::take(event.message)).append(button);
        Flow::Continue
    }
    /// The button's click. The form that opens asks before anything is kept.
    fn command(&self, host: &mut dyn ClientHost, event: &mut CommandEvent<'_>) -> Flow {
        let Ok(mut state) = STATE.lock() else { return Flow::Continue };
        let Some(s) = state.as_mut() else { return Flow::Continue };
        let Some(found) = s.offers.find(event.command) else { return Flow::Continue };
        if found.is_none() {
            s.toast = Some((tr(host, "share_gone"), host.millis() + 2 * TOAST_MS));
        }
        s.taken = found;
        Flow::Cancel
    }

    /// Single player's server runs in the same game, so a client mod hears it.
    fn server_started(&self, host: &mut dyn ServerHost, _: &mut ServerStartedEvent) {
        worlds::opened(host);
    }

    /// The game leaves the world: what isn't written yet is written now.
    fn client_disconnecting(&self, host: &dyn ClientHost, _: &mut ClientDisconnectingEvent) {
        save_everything(host);
    }
    /// Closing the game's window may come without a disconnect.
    fn client_stopping(&self, host: &mut dyn ClientHost, _: &mut ClientStoppingEvent) {
        save_everything(host);
    }

    fn minimap(&self, host: &dyn ClientHost, _: &mut MinimapEvent) -> Option<Minimap> {
        atlas::corner(host)
    }
    fn minimap_markers(&self, host: &dyn ClientHost, event: &mut MinimapMarkersEvent<'_>) {
        if let Ok(mut state) = STATE.lock()
            && let Some(s) = state.as_mut()
        {
            // Players first: the game draws only so many.
            players::corner_markers(s, host, event.markers, atlas::CORNER_MARKERS / 2);
            if host.setting_bool("show").unwrap_or(true) {
                atlas::corner_markers(s, host, event.markers);
            }
        }
    }

    fn submit_custom_geometry(&self, host: &dyn ClientHost, event: &mut SubmitCustomGeometryEvent<'_>) {
        if !host.setting_bool("show").unwrap_or(true) {
            return;
        }
        let Ok(mut state) = STATE.lock() else { return };
        let Some(s) = state.as_mut() else { return };
        if s.store.waypoints.is_empty() {
            return;
        }
        let Some((dim, _)) = player_at(host) else { return };
        let alpha = (host.setting_f64("fill").unwrap_or(25.0).clamp(0.0, 100.0) * 2.55) as u32;
        let width = host.setting_f64("outline").unwrap_or(2.0) as f32;
        let depth = if host.setting_bool("walls").unwrap_or(true) {
            WorldDepth::ThroughWalls
        } else {
            WorldDepth::Tested
        };
        let camera = event.view.camera;
        // Drawn a hair nearer than the block itself, so the two surfaces don't flicker.
        let near = |p: Pos| std::array::from_fn(|a| camera[a] + (p[a] as f64 - camera[a]) * 0.998);
        let store = &s.store;
        let mut shown: Vec<(f64, &Waypoint)> = store
            .waypoints
            .iter()
            .filter(|w| w.dim == dim && store.visible(w))
            .map(|w| (distance(w.anchor(), camera), w))
            .filter(|(d, _)| *d < HIGHLIGHT_RANGE)
            .collect();
        shown.sort_by(|a, b| a.0.total_cmp(&b.0));
        s.shapes.retain(|id, _| store.waypoint(*id).is_some());
        let (mut lines, mut quads) = (Vec::new(), Vec::new());
        for (_, w) in shown {
            let entry = s.shapes.entry(w.id).or_default();
            if entry.0 != w.blocks {
                *entry = (w.blocks.clone(), shape(&w.blocks));
            }
            let shape = &entry.1;
            if lines.len() + shape.lines.len() > DRAW_BUDGET || quads.len() + shape.quads.len() > DRAW_BUDGET {
                break;
            }
            if width > 0.0 {
                let color = 0xFF000000 | w.color;
                lines.extend(shape.lines.iter().map(|[a, b]| WorldLine::new(near(*a), near(*b), color, width, depth)));
            }
            if alpha > 0 {
                let color = alpha << 24 | w.color;
                quads.extend(shape.quads.iter().map(|q| WorldQuad::new(q.map(near), color, depth)));
            }
        }
        // A frame other mods filled refuses the batch; the labels still show the way.
        let _ = event.draw.quads(&quads);
        let _ = event.draw.lines(&lines);
    }

    fn register_gui_layers(&self, _: &RegistrationContext, event: &mut RegisterGuiLayersEvent<'_>) {
        event.layers.push(GuiLayer { id: LAYER.into(), placement: GuiLayerPlacement::BelowAll });
    }

    fn gui_layer_draw(&self, host: &dyn ClientHost, event: &mut GuiLayerDrawEvent<'_>) {
        if event.layer != LAYER {
            return;
        }
        let Ok(state) = STATE.lock() else { return };
        let Some(s) = state.as_ref() else { return };
        let draw = &mut *event.draw;
        let [w, h] = draw.size();
        if let Some((text, until)) = &s.toast
            && host.millis() < *until
        {
            let width = draw.text_width(text);
            draw.text(text, [(w - width) / 2.0, h - 72.0], 0xFFFFFFFF, true);
        }
        s.focus.set(None);
        if !host.setting_bool("show").unwrap_or(true) || s.store.waypoints.is_empty() {
            return;
        }
        let Some((dim, at)) = player_at(host) else { return };
        // The target in the other dimension shows where a portal to it would be, at the player's height.
        if let Some((p, [x, z])) = atlas::across(s, &dim) {
            let place = [x, at[1] + 1.5, z];
            let text = format!("{} ({})", distance_text((x - at[0]).hypot(z - at[2])), tr(host, "portal"));
            match host.project(place).filter(|[x, y, _]| x.abs() <= 1.0 && y.abs() <= 1.0) {
                Some([nx, ny, _]) => {
                    let [x, y] = [(nx + 1.0) / 2.0 * w, (1.0 - ny) / 2.0 * h];
                    draw.fill([x - 9.0, y - 9.0, 18.0, 18.0], 0xFFC77DFF);
                    ui::icon(host, draw, &p.icon, p.color, [x - 7.0, y - 7.0], 14.0);
                    for (text, color, top) in [(&p.name, 0xFF000000 | p.color, 11.0), (&text, 0xFFFFFFFF, 21.0)] {
                        let wide = draw.text_width(text);
                        draw.fill([x - wide / 2.0 - 2.0, y + top - 1.0, wide + 4.0, 10.0], 0x60000000);
                        draw.text(text, [x - wide / 2.0, y + top], color, true);
                    }
                }
                None => way_to(host, draw, p, place, &text),
            }
        }
        let names = host.setting_bool("names").unwrap_or(true);
        let far = host.setting_bool("distance").unwrap_or(true);
        let range = host.setting_f64("range").unwrap_or(0.0);
        let size = host.setting_f64("size").unwrap_or(1.0).clamp(0.5, 2.0) as f32;
        let mut shown: Vec<(f64, &Waypoint)> = s
            .store
            .waypoints
            .iter()
            .filter(|w| w.dim == dim && s.store.visible(w))
            .map(|w| (distance(w.anchor(), at), w))
            .filter(|(d, p)| range <= 0.0 || *d <= range || s.store.target == Some(p.id))
            .collect();
        // After the one at the crosshair, the target is the first to get room for its text.
        let other = |p: &Waypoint| s.store.target != Some(p.id);
        shown.sort_by(|a, b| other(a.1).cmp(&other(b.1)).then(a.0.total_cmp(&b.0)));
        let side = 14.0 * size;
        // Text, colour and scale of each waypoint's lines, the nearest waypoint first.
        type Line = (String, u32, f32);
        let mut lines: Vec<(&Waypoint, Vec<Line>)> = Vec::new();
        let mut places = Vec::new();
        for (d, p) in shown {
            let most = if other(p) { 1.1 } else { 1.0 };
            let Some([nx, ny, _]) = host.project(p.anchor()).filter(|[x, y, _]| x.abs() <= most && y.abs() <= most) else {
                if !other(p) {
                    way_to(host, draw, p, p.anchor(), &distance_text(d));
                }
                continue;
            };
            let mut own = Vec::new();
            if names {
                own.push((p.name.clone(), 0xFF000000 | p.color, size));
            }
            if far {
                own.push((distance_text(d), 0xFFFFFFFF, size * 0.8));
            }
            // The last line may also get the number of labels hidden under it.
            let room = |i: usize| if i + 1 == own.len() { draw.text_width(" +99") } else { 0.0 };
            let wide = own.iter().enumerate()
                .map(|(i, (text, _, scale))| (draw.text_width(text) + room(i)) * scale + 4.0)
                .fold(0.0, f32::max);
            let high = own.iter().map(|(_, _, scale)| 9.0 * scale + 1.0).sum();
            places.push(labels::Label { at: [(nx + 1.0) / 2.0 * w, (1.0 - ny) / 2.0 * h], icon: side, text: [wide, high] });
            lines.push((p, own));
        }
        let layout = labels::place(&places, [w / 2.0, h / 2.0]);
        s.focus.set(layout.focus.map(|i| lines[i].0.id));
        let icon = |draw: &mut dyn DrawContext, i: usize| {
            let at = places[i].at.map(|v| v - side / 2.0);
            if !other(lines[i].0) {
                draw.fill([at[0] - 2.0, at[1] - 2.0, side + 4.0, side + 4.0], ui::TARGET);
            }
            ui::icon(host, draw, &lines[i].0.icon, lines[i].0.color, at, side);
        };
        let text = |draw: &mut dyn DrawContext, i: usize| {
            let Some([left, mut top]) = layout.texts[i] else { return };
            for (k, (text, color, scale)) in lines[i].1.iter().enumerate() {
                let more = if k + 1 == lines[i].1.len() && layout.more[i] > 0 { format!(" +{}", layout.more[i]) } else { String::new() };
                let own = draw.text_width(text) * scale;
                let width = own + draw.text_width(&more) * scale;
                let x = left + (places[i].text[0] - width) / 2.0;
                draw.fill([x - 2.0, top, width + 4.0, 9.0 * scale + 1.0], 0x60000000);
                draw.text_scaled(text, [x, top + 1.0], *color, true, *scale);
                draw.text_scaled(&more, [x + own, top + 1.0], 0xFFFFFF80, true, *scale);
                top += 9.0 * scale + 1.0;
            }
        };
        // The far ones first, all texts over all icons, and the one looked at over everything.
        let others = || (0..places.len()).rev().filter(|i| Some(*i) != layout.focus);
        others().for_each(|i| icon(draw, i));
        others().for_each(|i| text(draw, i));
        if let Some(i) = layout.focus {
            icon(draw, i);
            text(draw, i);
        }
    }

    fn screen_render_post(&self, host: &dyn ClientHost, event: &mut ScreenRenderPostEvent<'_>) {
        if host.mod_screen() != Some(ID) {
            return;
        }
        if let Ok(mut state) = STATE.lock()
            && let Some(s) = state.as_mut()
        {
            // Under a form the map stays in sight, but not under the cursor.
            let mouse = if s.ui.is_some() { [-1000.0; 2] } else { event.screen.mouse };
            atlas::draw(s, host, event.draw, mouse);
            Ui::draw(s, host, event.draw, event.screen.mouse);
        }
    }

    fn screen_mouse_button_pressed_pre(&self, host: &dyn ClientHost, event: &mut ScreenMouseButtonPressedPreEvent<'_>) -> Flow {
        on_screen(host, |s| match s.ui {
            Some(_) => Ui::click(s, host, event.screen.mouse, event.button, event.modifiers),
            None => atlas::pressed(s, host, event.screen.mouse, event.button),
        })
    }
    fn screen_mouse_button_released_pre(&self, host: &dyn ClientHost, event: &mut ScreenMouseButtonReleasedPreEvent<'_>) -> Flow {
        on_screen(host, |s| match &mut s.ui {
            Some(ui) => ui.released(event.button),
            None => atlas::released(s, event.screen.mouse, event.button),
        })
    }
    fn screen_mouse_dragged_pre(&self, host: &dyn ClientHost, event: &mut ScreenMouseDraggedPreEvent<'_>) -> Flow {
        on_screen(host, |s| match &mut s.ui {
            Some(ui) => ui.dragged(host, event.screen.mouse, event.button),
            None => atlas::dragged(s, event.screen.mouse),
        })
    }
    fn screen_mouse_scrolled_pre(&self, host: &dyn ClientHost, event: &mut ScreenMouseScrolledPreEvent<'_>) -> Flow {
        on_screen(host, |s| match &mut s.ui {
            Some(ui) => ui.wheel(event.scroll[1] as f32),
            None => atlas::wheel(s, event.screen.mouse, event.scroll[1] as f32),
        })
    }
    fn screen_char_typed_pre(&self, host: &dyn ClientHost, event: &mut ScreenCharTypedPreEvent<'_>) -> Flow {
        on_screen(host, |s| s.ui.iter_mut().for_each(|ui| ui.typed(host, event.c)))
    }
    fn screen_key_pressed_pre(&self, host: &dyn ClientHost, event: &mut ScreenKeyPressedPreEvent<'_>) -> Flow {
        let mut used = false;
        let flow = on_screen(host, |s| {
            used = Ui::key(s, host, event.key, event.modifiers);
            if !used && event.key == "key.keyboard.f" && event.modifiers & 2 != 0 {
                atlas::find(s);
                used = true;
            }
        });
        // Escape on the list is the game's own close.
        if used { flow } else { Flow::Continue }
    }
}

/// Runs `act` when the mod's own screen is open, and keeps the input from the game then.
fn on_screen(host: &dyn ClientHost, act: impl FnOnce(&mut Session)) -> Flow {
    if host.mod_screen() != Some(ID) {
        return Flow::Continue;
    }
    if let Ok(mut state) = STATE.lock()
        && let Some(s) = state.as_mut()
    {
        act(s);
    }
    Flow::Cancel
}
