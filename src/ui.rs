//! The mod's own screen: the waypoint list, the forms for a waypoint and a folder, and the map's
//! search, storage and server worlds.
use crate::rules::*;
use crate::{Item, Session, tr};
use mod_api::client::widgets::{Outcome, TextField, WidgetId, Widgets};
use mod_api::*;
use std::collections::HashSet;

type Rect = [f32; 4];
/// A row of text: its depth, its name, what stands at its right, whether it is the one that holds
/// now, and what a click on it does.
type Line = (usize, String, String, bool, Option<Action>);

const PANEL: u32 = 0xE0141A20;
const ROW: u32 = 0x60303C48;
const ROW_HOVER: u32 = 0xA0405468;
/// The waypoint the player is on the way to.
pub const TARGET: u32 = 0xFFFFD040;
const CHOSEN: u32 = 0xC04A9080;
const WHITE: u32 = 0xFFFFFFFF;
const MUTED: u32 = 0xFFA8B4C0;
/// The names of `Sort::ALL`.
pub const SORTS: [&str; 4] = ["sort_made", "sort_near", "sort_name", "sort_new"];
const ROW_H: f32 = 22.0;
const CELL: f32 = 20.0;
/// The longest a server's name can be, and a port.
const MAX_ADDRESS: usize = 260;

#[derive(Clone, Debug, PartialEq)]
enum Action {
    Close,
    NewHere,
    NewFolder,
    Undo,
    Toggle(Row),
    Edit(Row),
    OnMap(u32),
    Collapse(u32),
    Color(u32),
    Icon(String),
    /// Opens or closes the choice of a folder.
    Folders,
    Folder(Option<u32>),
    Sort,
    /// The waypoint to go to, or none when it is that one already.
    Target(u32),
    /// Only this one shows, or all again.
    Solo(Option<u32>),
    /// Starts and ends choosing several.
    Several,
    Choose(Row),
    SeveralColor,
    SeveralSight,
    SeveralDelete,
    Place([i32; 2]),
    /// Deletes a world's map; the first click only asks.
    Clear(String),
    World(String),
    /// Goes to the page that links addresses.
    Addresses,
    /// Links another address; the first click only asks.
    Link(String),
    Unlink,
    Save,
    Delete,
    /// To everyone in chat; the first click only asks.
    Share(u32),
    Back,
}

enum Page {
    List,
    /// A waypoint's form; id 0 is one that isn't in the store yet.
    Waypoint(Waypoint),
    Folder(Folder),
    /// The map's search.
    Find,
    Storage,
    /// The worlds behind the server's address.
    Worlds,
    /// The server's other addresses.
    Link,
}

/// What the chosen waypoints get next, over the list.
#[derive(Clone, Copy, PartialEq)]
enum Pick {
    Folder,
    Color,
}

pub struct Ui {
    page: Page,
    widgets: Widgets,
    search: WidgetId,
    /// Name, X, Y, Z, colour, icon search; what a page doesn't draw it doesn't have.
    fields: Vec<WidgetId>,
    hits: Vec<(Rect, Action)>,
    scroll: f32,
    max_scroll: f32,
    focus: Option<WidgetId>,
    error: Option<&'static str>,
    /// Share was clicked once.
    sure: bool,
    /// The map whose delete was clicked once, or the address to link.
    doomed: Option<String>,
    picking: Option<Pick>,
    /// The chosen waypoints, while several are being chosen.
    chosen: Option<HashSet<u32>>,
    /// A form opened on the map goes back to the map, not to the list.
    over_map: bool,
    pub close: bool,
}

fn inside(r: Rect, at: [f32; 2]) -> bool {
    at[0] >= r[0] && at[0] < r[0] + r[2] && at[1] >= r[1] && at[1] < r[1] + r[3]
}
fn cut(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a[0].max(b[0]), a[1].max(b[1]));
    [x, y, (a[0] + a[2]).min(b[0] + b[2]) - x, (a[1] + a[3]).min(b[1] + b[3]) - y]
}
pub fn fit(draw: &dyn DrawContext, text: &str, width: f32) -> String {
    if draw.text_width(text) <= width {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while chars.pop().is_some() {
        let short: String = chars.iter().collect::<String>() + "...";
        if draw.text_width(&short) <= width {
            return short;
        }
    }
    String::new()
}
/// The waypoint's icon, or a square of its colour when it has none the game knows.
pub fn icon(host: &dyn ClientHost, draw: &mut dyn DrawContext, id: &str, color: u32, at: [f32; 2], size: f32) {
    let key = Identifier::parse(id).ok().and_then(|id| host.item_key(&id));
    if !key.is_some_and(|key| draw.item(key, at, size)) {
        let e = size / 8.0;
        draw.fill([at[0] + e, at[1] + e, size - 2.0 * e, size - 2.0 * e], 0xFF000000);
        draw.fill([at[0] + 2.0 * e, at[1] + 2.0 * e, size - 4.0 * e, size - 4.0 * e], 0xFF000000 | color);
    }
}

impl Ui {
    pub fn list() -> Self {
        let mut widgets = Widgets::new();
        let search = widgets.add_text_field(TextField::new([0.0; 4], MAX_NAME));
        Self {
            page: Page::List, widgets, search, fields: Vec::new(), hits: Vec::new(),
            scroll: 0.0, max_scroll: 0.0, focus: None, error: None, sure: false, doomed: None,
            picking: None, chosen: None, over_map: false, close: false,
        }
    }
    fn form(page: Page, values: &[(&str, usize)]) -> Self {
        let mut ui = Self::list();
        ui.page = page;
        ui.widgets = Widgets::new();
        for (value, max) in values {
            let mut field = TextField::new([0.0; 4], *max);
            field.set_value(value);
            ui.fields.push(ui.widgets.add_text_field(field));
        }
        ui.focus = ui.fields.first().copied();
        ui
    }
    pub fn waypoint(w: Waypoint) -> Self {
        let b = w.blocks.first().copied().unwrap_or_default().map(|v| v.to_string());
        let color = format!("{:06X}", w.color);
        let name = w.name.clone();
        let values = [(&*name, MAX_NAME), (&*b[0], 9), (&*b[1], 9), (&*b[2], 9), (&*color, 7), ("", 32)];
        Self::form(Page::Waypoint(w), &values)
    }
    /// The form for a waypoint that isn't in the store yet.
    pub fn new_waypoint(s: &Session, name: &str, dim: String, pos: Pos) -> Self {
        Self::waypoint(Waypoint {
            id: 0, name: s.store.free_name(name), dim, blocks: vec![pos],
            color: s.store.next_color(), icon: "minecraft:compass".into(), sight: Sight::All,
            folder: None, death: false,
        })
    }
    pub fn find() -> Self {
        Self::form(Page::Find, &[("", MAX_NAME)]).over_map()
    }
    pub fn storage(s: &mut Session) -> Self {
        // Reading it is the tick's.
        s.stored = None;
        Self::form(Page::Storage, &[]).over_map()
    }
    pub fn is_storage(&self) -> bool {
        matches!(self.page, Page::Storage)
    }
    pub fn worlds() -> Self {
        Self::form(Page::Worlds, &[("", crate::worlds::MAX_WORLD_NAME)]).over_map()
    }
    pub fn link(s: &mut Session) -> Self {
        // Reading it is the tick's.
        s.known = None;
        Self::form(Page::Link, &[("", MAX_ADDRESS)]).over_map()
    }
    pub fn is_link(&self) -> bool {
        matches!(self.page, Page::Link)
    }
    pub fn fail(&mut self, error: &'static str) {
        self.error = Some(error);
    }
    pub fn over_map(mut self) -> Self {
        self.over_map = true;
        self
    }
    /// What a form gives way to.
    fn leave(s: &mut Session) {
        let map = s.ui.as_ref().is_some_and(|ui| ui.over_map);
        s.ui = (!map).then(Self::list);
    }
    fn folder(f: Folder) -> Self {
        let name = f.name.clone();
        Self::form(Page::Folder(f), &[(&name, MAX_NAME)])
    }
    fn value(&self, i: usize) -> &str {
        self.fields.get(i).and_then(|id| self.widgets.text_field(*id)).map_or("", |f| f.value())
    }

    pub fn wheel(&mut self, by: f32) {
        self.scroll = (self.scroll - by * ROW_H).clamp(0.0, self.max_scroll);
    }

    /// A key; true when the screen used it. Escape on a form goes back to the list.
    pub fn key(s: &mut Session, host: &dyn ClientHost, key: &str, modifiers: u32) -> bool {
        let Some(ui) = &mut s.ui else { return false };
        let list = matches!(ui.page, Page::List);
        if key == "key.keyboard.escape" {
            if ui.picking.take().is_some() {
                ui.scroll = 0.0;
                return true;
            }
            if ui.chosen.take().is_some() {
                return true;
            }
            if !list {
                Self::act(s, host, Action::Back);
            }
            return !list;
        }
        // GLFW's control bit; the search field has no undo of its own.
        if key == "key.keyboard.z" && modifiers & 2 != 0 && list {
            Self::act(s, host, Action::Undo);
            return true;
        }
        let outcome = ui.widgets.key_pressed(host, key, modifiers);
        if matches!(outcome, Outcome::Submitted(_)) && !list {
            Self::act(s, host, Action::Save);
        } else if matches!(outcome, Outcome::Changed(_)) {
            ui.scroll = 0.0;
        }
        true
    }
    pub fn typed(&mut self, host: &dyn ClientHost, c: char) {
        if matches!(self.widgets.char_typed(host, c), Outcome::Changed(_)) {
            self.scroll = 0.0;
        }
    }
    pub fn dragged(&mut self, host: &dyn ClientHost, at: [f32; 2], button: i32) {
        self.widgets.mouse_dragged(host, at, button);
    }
    pub fn released(&mut self, button: i32) {
        self.widgets.mouse_released(button);
    }
    pub fn click(s: &mut Session, host: &dyn ClientHost, at: [f32; 2], button: i32, modifiers: u32) {
        let Some(ui) = &mut s.ui else { return };
        if ui.widgets.mouse_pressed(host, at, button, modifiers).handled() || button != 0 {
            return;
        }
        let hit = ui.hits.iter().rev().find(|(r, _)| inside(*r, at)).map(|(_, a)| a.clone());
        if let Some(action) = hit {
            Self::act(s, host, action);
        }
    }

    fn act(s: &mut Session, host: &dyn ClientHost, action: Action) {
        let Some(ui) = &mut s.ui else { return };
        ui.error = None;
        let sure = std::mem::take(&mut ui.sure);
        let doomed = ui.doomed.take();
        let action = match action {
            Action::Save if ui.is_link() => Action::Link(ui.value(0).trim().to_lowercase()),
            action => action,
        };
        match action {
            Action::OnMap(id) => {
                if let Some(w) = s.store.waypoint(id).cloned() {
                    crate::atlas::show(s, &w);
                }
            }
            Action::Share(id) => {
                if sure {
                    // Sending needs the tick.
                    s.share = Some(id);
                    Self::leave(s);
                } else {
                    ui.sure = true;
                }
            }
            Action::Close => ui.close = true,
            Action::Back => Self::leave(s),
            Action::NewHere => {
                let Some((dim, pos)) = crate::player_block(host) else { return };
                s.ui = Some(Self::new_waypoint(s, &tr(host, "new_waypoint"), dim, pos));
            }
            Action::NewFolder => {
                let name = tr(host, "new_folder");
                s.ui = Some(Self::folder(Folder { id: 0, name, parent: None, sight: Sight::All, collapsed: false }));
            }
            Action::Undo => {
                if let Some(old) = s.undo.pop() {
                    s.store.restore(old);
                    s.dirty = true;
                }
            }
            Action::Toggle(row) => {
                s.remember();
                match row {
                    Row::Folder(id, _) => {
                        if let Some(f) = s.store.folder_mut(id) {
                            f.sight = f.sight.next();
                        }
                    }
                    Row::Waypoint(id, _) => {
                        if let Some(w) = s.store.waypoint_mut(id) {
                            w.sight = w.sight.next();
                        }
                    }
                }
            }
            Action::Collapse(id) => {
                if let Some(f) = s.store.folder_mut(id) {
                    f.collapsed = !f.collapsed;
                    s.dirty = true;
                }
            }
            Action::Edit(Row::Waypoint(id, _)) => {
                if let Some(w) = s.store.waypoint(id) {
                    s.ui = Some(Self::waypoint(w.clone()));
                }
            }
            Action::Edit(Row::Folder(id, _)) => {
                if let Some(f) = s.store.folder(id) {
                    s.ui = Some(Self::folder(f.clone()));
                }
            }
            Action::Color(c) => {
                // A form's folder list can be open above its own colours.
                if ui.picking == Some(Pick::Color) {
                    ui.picking = None;
                    return Self::change(s, |store, ids| store.color_all(ids, c));
                }
                if let Some(field) = ui.fields.get(4).and_then(|id| ui.widgets.text_field_mut(*id)) {
                    field.set_value(&format!("{c:06X}"));
                }
            }
            Action::Icon(id) => {
                if let Page::Waypoint(w) = &mut ui.page {
                    w.icon = id;
                }
            }
            Action::Folders => {
                ui.picking = if ui.picking == Some(Pick::Folder) { None } else { Some(Pick::Folder) };
                ui.scroll = 0.0;
            }
            Action::Folder(to) => {
                ui.picking = None;
                ui.scroll = 0.0;
                match &mut ui.page {
                    Page::Waypoint(w) => w.folder = to,
                    Page::Folder(f) => f.parent = to,
                    _ => Self::change(s, |store, ids| store.move_all(ids, to)),
                }
            }
            Action::Sort => s.next_sort = true,
            Action::Target(id) => {
                s.store.target = (s.store.target != Some(id)).then_some(id);
                s.dirty = true;
                Self::leave(s);
            }
            Action::Solo(id) => {
                s.store.solo = id;
                if !matches!(ui.page, Page::List) {
                    Self::leave(s);
                }
            }
            Action::Several => {
                ui.chosen = if ui.chosen.is_some() { None } else { Some(HashSet::new()) };
                ui.picking = None;
                ui.scroll = 0.0;
            }
            Action::Choose(row) => {
                let Some(chosen) = &mut ui.chosen else { return };
                let these = match row {
                    Row::Waypoint(id, _) => HashSet::from([id]),
                    Row::Folder(id, _) => s.store.inside(id),
                };
                if these.is_subset(chosen) {
                    chosen.retain(|id| !these.contains(id));
                } else {
                    chosen.extend(these);
                }
            }
            Action::SeveralColor => {
                ui.picking = if ui.picking == Some(Pick::Color) { None } else { Some(Pick::Color) };
                ui.scroll = 0.0;
            }
            Action::SeveralSight => Self::change(s, Store::next_sight_all),
            Action::SeveralDelete => {
                Self::change(s, Store::remove_all);
                if let Some(ui) = &mut s.ui {
                    ui.chosen = Some(HashSet::new());
                }
            }
            Action::Place(at) => crate::atlas::go(s, at),
            Action::Clear(folder) => {
                if doomed.as_ref() == Some(&folder) {
                    s.clear = Some(folder);
                } else {
                    ui.doomed = Some(folder);
                }
            }
            // Another world is another file, which the tick opens.
            Action::World(name) => s.world = Some(name),
            Action::Addresses => s.ui = Some(Self::link(s)),
            Action::Link(address) => {
                if s.joining.is_some() || crate::worlds::linked().is_some() {
                } else if address.is_empty() || doomed.as_ref() == Some(&address) {
                    s.link = Some(address);
                } else {
                    ui.doomed = Some(address);
                }
            }
            Action::Unlink => s.unlink = true,
            Action::Save => Self::save(s),
            Action::Delete => {
                let (waypoint, folder) = match &ui.page {
                    Page::Waypoint(w) => (w.id, 0),
                    Page::Folder(f) => (0, f.id),
                    _ => return,
                };
                s.remember();
                if folder != 0 {
                    s.store.remove_folder(folder);
                }
                s.store.waypoints.retain(|w| w.id != waypoint || waypoint == 0);
                Self::leave(s);
            }
        }
    }

    /// Does something to the chosen waypoints.
    fn change(s: &mut Session, act: impl FnOnce(&mut Store, &HashSet<u32>)) {
        let Some(ids) = s.ui.as_ref().and_then(|ui| ui.chosen.clone()).filter(|ids| !ids.is_empty()) else { return };
        s.remember();
        act(&mut s.store, &ids);
    }

    fn save(s: &mut Session) {
        let Some(ui) = &mut s.ui else { return };
        let name = clean_name(ui.value(0));
        if matches!(ui.page, Page::Find) {
            // Enter takes the first result.
            let first = ui.hits.iter().map(|(_, a)| a).find(|a| matches!(a, Action::Place(_) | Action::OnMap(_))).cloned();
            match first {
                Some(Action::Place(at)) => crate::atlas::go(s, at),
                Some(Action::OnMap(id)) => {
                    if let Some(w) = s.store.waypoint(id).cloned() {
                        crate::atlas::show(s, &w);
                    }
                }
                _ => {}
            }
            return;
        }
        if name.is_empty() {
            ui.error = Some("error_name");
            return;
        }
        match &ui.page {
            Page::List | Page::Find | Page::Storage | Page::Link => return,
            Page::Worlds => {
                s.world = Some(name);
                return;
            }
            Page::Folder(f) => {
                let mut f = Folder { name, ..f.clone() };
                s.remember();
                if f.id == 0 {
                    f.id = s.store.new_id();
                    s.store.folders.push(f);
                } else if let Some(old) = s.store.folder_mut(f.id) {
                    *old = f;
                }
            }
            Page::Waypoint(w) => {
                let mut w = Waypoint { name, ..w.clone() };
                if w.blocks.len() == 1 {
                    for a in 0..3 {
                        match ui.value(a + 1).trim().parse::<i32>() {
                            Ok(v) if in_world(v) => w.blocks[0][a] = v,
                            _ => {
                                ui.error = Some("error_position");
                                return;
                            }
                        }
                    }
                }
                let Some(color) = parse_color(ui.value(4)) else {
                    ui.error = Some("error_color");
                    return;
                };
                w.color = color;
                if w.id == 0 && s.store.waypoints.len() >= MAX_WAYPOINTS {
                    ui.error = Some("error_full");
                    return;
                }
                s.remember();
                if w.id == 0 {
                    s.store.add(w);
                } else if let Some(old) = s.store.waypoint_mut(w.id) {
                    *old = w;
                }
            }
        }
        Self::leave(s);
    }

    pub fn draw(s: &mut Session, host: &dyn ClientHost, draw: &mut dyn DrawContext, mouse: [f32; 2]) {
        let Some(mut ui) = s.ui.take() else { return };
        ui.hits.clear();
        if let Some(id) = ui.focus.take() {
            ui.widgets.set_focus(host, Some(id));
            // The whole name is selected, so typing replaces it.
            if let Some(field) = ui.widgets.text_field_mut(id) {
                let end = field.value().chars().count();
                field.edit.set_cursor(0, false);
                field.edit.set_cursor(end, true);
            }
        }
        let [w, h] = draw.size();
        draw.fill([0.0, 0.0, w, h], 0x70000000);
        let (pw, ph) = ((w - 16.0).min(400.0), (h - 16.0).min(260.0));
        let panel = [((w - pw) / 2.0).floor(), ((h - ph) / 2.0).floor(), pw, ph];
        draw.fill(panel, PANEL);
        let inner = [panel[0] + 8.0, panel[1] + 8.0, pw - 16.0, ph - 16.0];
        match &ui.page {
            Page::List => ui.draw_list(s, host, draw, mouse, inner),
            Page::Waypoint(w) => {
                let w = w.clone();
                ui.draw_waypoint(s, host, draw, mouse, inner, &w);
            }
            Page::Folder(f) => {
                let f = f.clone();
                ui.draw_folder(s, host, draw, mouse, inner, &f);
            }
            Page::Find => ui.draw_find(s, host, draw, mouse, inner),
            Page::Storage => ui.draw_storage(s, host, draw, mouse, inner),
            Page::Worlds => ui.draw_worlds(host, draw, mouse, inner),
            Page::Link => ui.draw_link(s, host, draw, mouse, inner),
        }
        let _ = ui.widgets.draw(draw, host, mouse);
        s.ui = Some(ui);
    }

    fn button(&mut self, draw: &mut dyn DrawContext, mouse: [f32; 2], r: Rect, label: &str, on: bool, action: Action) {
        let _ = draw.widget_button(r, &Text::literal(label), on, on && inside(r, mouse));
        if on {
            self.hits.push((r, action));
        }
    }
    fn buttons(&mut self, draw: &mut dyn DrawContext, mouse: [f32; 2], area: Rect, items: Vec<(String, bool, Action)>) {
        let width = (area[2] - 4.0 * (items.len() as f32 - 1.0)) / items.len() as f32;
        for (i, (label, on, action)) in items.into_iter().enumerate() {
            let r = [area[0] + i as f32 * (width + 4.0), area[1] + area[3] - 20.0, width, 20.0];
            let label = fit(draw, &label, width - 2.0);
            self.button(draw, mouse, r, &label, on, action);
        }
    }
    /// Keeps the scroll within `rows` rows and draws the bar beside them.
    fn scrolls(&mut self, draw: &mut dyn DrawContext, view: Rect, rows: usize) {
        self.max_scroll = (rows as f32 * ROW_H - view[3]).max(0.0);
        self.scroll = self.scroll.min(self.max_scroll);
        if self.max_scroll > 0.0 {
            let size = (view[3] * view[3] / (view[3] + self.max_scroll)).max(12.0);
            let at = view[1] + (view[3] - size) * self.scroll / self.max_scroll;
            draw.fill([view[0] + view[2] - 3.0, at, 3.0, size], 0xFF8090A0);
        }
    }
    /// Rows of text to click, in a part of the panel that scrolls.
    fn lines(&mut self, draw: &mut dyn DrawContext, mouse: [f32; 2], view: Rect, rows: Vec<Line>) {
        self.scrolls(draw, view, rows.len());
        let _ = draw.push_clip(view);
        draw.scroll_area(view, self.scroll, self.max_scroll);
        for (i, (depth, name, right, now, action)) in rows.into_iter().enumerate() {
            let top = view[1] + i as f32 * ROW_H - self.scroll;
            let left = view[0] + depth as f32 * 12.0;
            let bar = [left, top, view[0] + view[2] - left - 6.0, ROW_H - 2.0];
            if top + ROW_H < view[1] || top > view[1] + view[3] {
                continue;
            }
            let hover = action.is_some() && inside(cut(bar, view), mouse);
            draw.fill(bar, if now { CHOSEN } else if hover { ROW_HOVER } else { ROW });
            let end = bar[0] + bar[2] - 6.0 - draw.text_width(&right);
            draw.text(&right, [end, top + 6.0], MUTED, true);
            draw.text(&fit(draw, &name, end - left - 12.0), [left + 6.0, top + 6.0], WHITE, true);
            if let Some(action) = action {
                self.hits.push((cut(bar, view), action));
            }
        }
        let _ = draw.pop_clip();
    }
    fn title(&self, host: &dyn ClientHost, draw: &mut dyn DrawContext, area: Rect, title: &str) {
        match self.error {
            Some(e) => draw.text(&tr(host, e), [area[0], area[1]], 0xFFFF8080, true),
            None if self.sure => {
                let text = fit(draw, &tr(host, "share_sure"), area[2]);
                draw.text(&text, [area[0], area[1]], 0xFFFFD070, true);
            }
            None => draw.text(title, [area[0], area[1]], WHITE, true),
        }
    }
    fn place(&mut self, i: usize, r: Rect) {
        if let Some(f) = self.fields.get(i).and_then(|id| self.widgets.text_field_mut(*id)) {
            f.rect = r;
        }
    }

    fn draw_list(&mut self, s: &Session, host: &dyn ClientHost, draw: &mut dyn DrawContext, mouse: [f32; 2], area: Rect) {
        let [x, y, w, h] = area;
        let sort = host.setting_choice("sort").unwrap_or(0).min(3) as usize;
        let sort_at = [x + w - 118.0 - 96.0, y - 5.0, 92.0, 18.0];
        let room = sort_at[0] - x - 4.0;
        match (&self.chosen, s.store.solo()) {
            (Some(chosen), _) => {
                let text = tr(host, "chosen").replace("%s", &chosen.len().to_string());
                draw.text(&fit(draw, &text, room), [x, y], 0xFFFFD070, true);
            }
            (None, Some(_)) => {
                let text = fit(draw, &tr(host, "show_all"), room - 6.0);
                self.button(draw, mouse, [x, y - 5.0, room, 18.0], &text, true, Action::Solo(None));
            }
            _ => {
                let title = format!("{} ({})", tr(host, "title"), s.store.waypoints.len());
                draw.text(&fit(draw, &title, room), [x, y], WHITE, true);
            }
        }
        let text = fit(draw, &tr(host, SORTS[sort]), sort_at[2] - 6.0);
        self.button(draw, mouse, sort_at, &text, true, Action::Sort);
        let search = self.search_field(host, draw, self.search, [x + w - 118.0, y - 4.0, 118.0, 16.0]);
        let view = [x, y + 18.0, w, h - 18.0 - 26.0];
        if let Some(pick) = self.picking {
            self.draw_pick(s, host, draw, mouse, view, pick);
            return self.list_buttons(s, host, draw, mouse, area);
        }
        let here = crate::player_at(host);
        let rows = s.store.rows(&search, Sort::ALL[sort], here.as_ref());
        self.max_scroll = (rows.len() as f32 * ROW_H - view[3]).max(0.0);
        self.scroll = self.scroll.min(self.max_scroll);
        if rows.is_empty() {
            let text = tr(host, if search.is_empty() { "empty" } else { "no_match" });
            draw.text(&fit(draw, &text, w), [x, view[1] + 6.0], MUTED, true);
        }
        let mut tip = None;
        let _ = draw.push_clip(view);
        draw.scroll_area(view, self.scroll, self.max_scroll);
        let first = (self.scroll / ROW_H) as usize;
        for (i, row) in rows.iter().enumerate().skip(first).take((view[3] / ROW_H) as usize + 2) {
            let top = view[1] + i as f32 * ROW_H - self.scroll;
            let (depth, sight) = match *row {
                Row::Folder(id, d) => (d, s.store.folder(id).map(|f| f.sight).unwrap_or_default()),
                Row::Waypoint(id, d) => (d, s.store.waypoint(id).map(|w| w.sight).unwrap_or_default()),
            };
            let taken = self.chosen.as_ref().map(|chosen| match *row {
                Row::Waypoint(id, _) => chosen.contains(&id),
                Row::Folder(id, _) => {
                    let inside = s.store.inside(id);
                    !inside.is_empty() && inside.is_subset(chosen)
                }
            });
            let left = x + depth as f32 * 12.0;
            let bar = [left, top, x + w - left - 6.0, ROW_H - 2.0];
            let hover = inside(cut(bar, view), mouse);
            draw.fill(bar, if taken == Some(true) { CHOSEN } else if hover { ROW_HOVER } else { ROW });
            let color = match sight {
                Sight::All => WHITE,
                Sight::Map => 0xFFB0BCC8,
                Sight::Off => 0xFF77808A,
            };
            let main = match *row {
                _ if taken.is_some() => Action::Choose(*row),
                Row::Folder(id, _) => Action::Collapse(id),
                Row::Waypoint(..) => Action::Edit(*row),
            };
            self.hits.push((cut(bar, view), main));
            let right = bar[0] + bar[2];
            let toggle = [right - 40.0, top + 2.0, 38.0, 16.0];
            let edit = [right - 60.0, top + 2.0, 18.0, 16.0];
            let label = tr(host, match sight { Sight::All => "on", Sight::Map => "only_map", Sight::Off => "off" });
            let _ = draw.widget_button(toggle, &Text::literal(label), true, inside(cut(toggle, view), mouse));
            if taken.is_none() {
                self.hits.push((cut(toggle, view), Action::Toggle(*row)));
            }
            let name_left = left + 24.0;
            match *row {
                Row::Folder(id, _) => {
                    let Some(f) = s.store.folder(id) else { continue };
                    let _ = draw.widget_button(edit, &Text::literal("..."), true, inside(cut(edit, view), mouse));
                    if taken.is_none() {
                        self.hits.push((cut(edit, view), Action::Edit(*row)));
                    }
                    draw.text(if f.collapsed { "+" } else { "-" }, [left + 9.0, top + 6.0], color, true);
                    draw.text(&fit(draw, &f.name, edit[0] - name_left - 4.0), [name_left, top + 6.0], color, true);
                }
                Row::Waypoint(id, _) => {
                    let Some(p) = s.store.waypoint(id) else { continue };
                    icon(host, draw, &p.icon, p.color, [left + 3.0, top + 2.0], 16.0);
                    let far = fit(draw, &far_text(p, here.as_ref()), 70.0);
                    let over = inside(cut(edit, view), mouse);
                    let _ = draw.widget_button(edit, &Text::literal(""), true, over);
                    icon(host, draw, "minecraft:filled_map", p.color, [edit[0] + 3.0, edit[1] + 2.0], 12.0);
                    if taken.is_none() {
                        self.hits.push((cut(edit, view), Action::OnMap(id)));
                    }
                    if over {
                        tip = Some(tr(host, "on_map"));
                    }
                    let far_left = edit[0] - 4.0 - draw.text_width(&far);
                    draw.text(&far, [far_left, top + 6.0], MUTED, true);
                    draw.fill([name_left - 3.0, top + 3.0, 1.0, 14.0], 0xFF000000 | p.color);
                    let color = if s.store.target == Some(id) { TARGET } else { color };
                    draw.text(&fit(draw, &p.name, far_left - name_left - 4.0), [name_left + 1.0, top + 6.0], color, true);
                }
            }
        }
        let _ = draw.pop_clip();
        if self.max_scroll > 0.0 {
            let size = (view[3] * view[3] / (view[3] + self.max_scroll)).max(12.0);
            let at = view[1] + (view[3] - size) * self.scroll / self.max_scroll;
            draw.fill([x + w - 3.0, at, 3.0, size], 0xFF8090A0);
        }
        self.list_buttons(s, host, draw, mouse, area);
        if let Some(tip) = tip {
            let _ = draw.gui_tooltip(&[Text::literal(tip)], mouse);
        }
    }
    fn list_buttons(&mut self, s: &Session, host: &dyn ClientHost, draw: &mut dyn DrawContext, mouse: [f32; 2], area: Rect) {
        let items = match &self.chosen {
            Some(chosen) => {
                let any = !chosen.is_empty();
                vec![
                    (tr(host, "folder"), any, Action::Folders),
                    (tr(host, "color"), any, Action::SeveralColor),
                    (tr(host, "sight"), any, Action::SeveralSight),
                    (tr(host, "delete"), any, Action::SeveralDelete),
                    (tr(host, "undo"), !s.undo.is_empty(), Action::Undo),
                    (tr(host, "done"), true, Action::Several),
                ]
            }
            None => vec![
                (tr(host, "add_here"), true, Action::NewHere),
                (tr(host, "add_folder"), true, Action::NewFolder),
                (tr(host, "several"), !s.store.waypoints.is_empty(), Action::Several),
                (tr(host, "undo"), !s.undo.is_empty(), Action::Undo),
                (tr(host, "done"), true, Action::Close),
            ],
        };
        self.buttons(draw, mouse, area, items);
    }
    /// What the chosen waypoints can get.
    fn draw_pick(&mut self, s: &Session, host: &dyn ClientHost, draw: &mut dyn DrawContext, mouse: [f32; 2], view: Rect, pick: Pick) {
        if pick == Pick::Folder {
            return self.lines(draw, mouse, view, folder_lines(s, host, &s.store.folder_tree(), None));
        }
        self.max_scroll = 0.0;
        let (wide, high) = (view[2] / 4.0, 24.0);
        for (i, c) in PALETTE.iter().enumerate() {
            let r = [view[0] + (i % 4) as f32 * wide, view[1] + (i / 4) as f32 * high, wide - 4.0, high - 4.0];
            if inside(r, mouse) {
                draw.fill([r[0] - 1.0, r[1] - 1.0, r[2] + 2.0, r[3] + 2.0], WHITE);
            }
            draw.fill(r, 0xFF000000 | c);
            self.hits.push((r, Action::Color(*c)));
        }
    }
    /// Places a search field; what is typed in it.
    fn search_field(&mut self, host: &dyn ClientHost, draw: &dyn DrawContext, id: WidgetId, r: Rect) -> String {
        let Some(f) = self.widgets.text_field_mut(id) else { return String::new() };
        f.rect = r;
        f.message = tr(host, "search");
        f.suggestion = f.value().is_empty().then(|| fit(draw, &f.message, r[2] - 10.0));
        f.value().to_string()
    }

    fn draw_find(&mut self, s: &Session, host: &dyn ClientHost, draw: &mut dyn DrawContext, mouse: [f32; 2], area: Rect) {
        let [x, y, w, h] = area;
        self.title(host, draw, area, &tr(host, "find"));
        let search = self.fields.first().copied().map_or(String::new(), |id| self.search_field(host, draw, id, [x, y + 14.0, w, 18.0]));
        let here = crate::player_at(host);
        let mut rows = Vec::new();
        if let Some((px, _, pz)) = parse_place(&search) {
            rows.push((0, tr(host, "find_place").replace("%s", &format!("{px} {pz}")), String::new(), false, Some(Action::Place([px, pz]))));
        }
        // An empty search lists all, the nearest first. Folders are nothing to go to.
        for row in s.store.rows(&search, Sort::Near, here.as_ref()) {
            let Row::Waypoint(id, _) = row else { continue };
            let Some(p) = s.store.waypoint(id) else { continue };
            rows.push((0, p.name.clone(), far_text(p, here.as_ref()), false, Some(Action::OnMap(id))));
        }
        let view = [x, y + 38.0, w, h - 38.0 - 26.0];
        if rows.is_empty() {
            draw.text(&fit(draw, &tr(host, "find_hint"), w), [x, view[1] + 6.0], MUTED, true);
        }
        self.lines(draw, mouse, view, rows);
        self.buttons(draw, mouse, area, vec![(tr(host, "back"), true, Action::Back)]);
    }

    fn draw_storage(&mut self, s: &Session, host: &dyn ClientHost, draw: &mut dyn DrawContext, mouse: [f32; 2], area: Rect) {
        let [x, y, w, h] = area;
        let all = s.stored.iter().flatten();
        let (files, bytes) = all.clone().fold((0, 0), |(f, b), one| (f + one.files, b + one.bytes));
        let used = tr(host, "storage_used").replace("%a", &size_text(bytes)).replace("%b", &size_text(crate::atlas::MAX_BYTES))
            .replace("%c", &files.to_string()).replace("%d", &crate::atlas::MAX_FILES.to_string());
        let title = fit(draw, &format!("{}: {used}", tr(host, "storage")), w);
        self.title(host, draw, area, &title);
        let (text, color) = match &self.doomed {
            Some(_) => (tr(host, "storage_sure"), 0xFFFFD070),
            None => (tr(host, "storage_hint"), MUTED),
        };
        draw.text(&fit(draw, &text, w), [x, y + 14.0], color, true);
        let view = [x, y + 30.0, w, h - 30.0 - 26.0];
        if s.clearing.is_some() || s.stored.is_none() {
            draw.text(&tr(host, "storage_works"), [x, view[1] + 6.0], MUTED, true);
        } else {
            let own = crate::atlas::world_folder(&file_name(&s.identity));
            let rows = all.map(|one| {
                let mut name = world_name(&one.folder);
                if one.folder == own {
                    name = format!("{name} ({})", tr(host, "storage_here"));
                }
                (0, name, size_text(one.bytes), self.doomed.as_ref() == Some(&one.folder), Some(Action::Clear(one.folder.clone())))
            }).collect::<Vec<_>>();
            if rows.is_empty() {
                draw.text(&tr(host, "picture_empty"), [x, view[1] + 6.0], MUTED, true);
            }
            self.lines(draw, mouse, view, rows);
        }
        self.buttons(draw, mouse, area, vec![(tr(host, "back"), true, Action::Back)]);
    }

    fn draw_worlds(&mut self, host: &dyn ClientHost, draw: &mut dyn DrawContext, mouse: [f32; 2], area: Rect) {
        let [x, y, w, h] = area;
        self.title(host, draw, area, &tr(host, "worlds"));
        draw.text(&fit(draw, &tr(host, "worlds_hint"), w), [x, y + 14.0], MUTED, true);
        self.place(0, [x, y + 30.0, w - 96.0, 18.0]);
        let named = !clean_name(self.value(0)).is_empty();
        let label = fit(draw, &tr(host, "worlds_add"), 86.0);
        self.button(draw, mouse, [x + w - 92.0, y + 29.0, 92.0, 20.0], &label, named, Action::Save);
        let (now, names) = crate::worlds::behind_server();
        let rows = std::iter::once(String::new()).chain(names).map(|name| {
            let label = if name.is_empty() { tr(host, "worlds_first") } else { name.clone() };
            (0, label, String::new(), name == now, (name != now).then_some(Action::World(name)))
        }).collect();
        self.lines(draw, mouse, [x, y + 54.0, w, h - 54.0 - 26.0], rows);
        self.buttons(draw, mouse, area, vec![(tr(host, "link"), true, Action::Addresses), (tr(host, "back"), true, Action::Back)]);
    }

    fn draw_link(&mut self, s: &Session, host: &dyn ClientHost, draw: &mut dyn DrawContext, mouse: [f32; 2], area: Rect) {
        let [x, y, w, h] = area;
        self.title(host, draw, area, &tr(host, "link"));
        let back = (tr(host, "back"), true, Action::Back);
        if let Some((by, to)) = crate::worlds::linked() {
            self.place(0, [-1000.0, -1000.0, 1.0, 1.0]);
            let text = tr(host, "link_on").replace("%a", &by).replace("%b", &to);
            for (i, text) in [text, tr(host, "link_end_hint")].iter().enumerate() {
                draw.text(&fit(draw, text, w), [x, y + 18.0 + i as f32 * 12.0], MUTED, true);
            }
            return self.buttons(draw, mouse, area, vec![(tr(host, "link_end"), true, Action::Unlink), back]);
        }
        let (texts, color) = match &self.doomed {
            Some(address) => ([tr(host, "link_sure").replace("%s", address), tr(host, "link_sure_hint")], 0xFFFFD070),
            None => ([tr(host, "link_hint"), tr(host, "link_hint_2")], MUTED),
        };
        for (i, text) in texts.iter().enumerate() {
            draw.text(&fit(draw, text, w), [x, y + 13.0 + i as f32 * 10.0], color, true);
        }
        self.place(0, [x, y + 37.0, w - 96.0, 18.0]);
        let ready = s.joining.is_none() && !self.value(0).trim().is_empty();
        let label = fit(draw, &tr(host, "link_do"), 86.0);
        self.button(draw, mouse, [x + w - 92.0, y + 36.0, 92.0, 20.0], &label, ready, Action::Save);
        let view = [x, y + 61.0, w, h - 61.0 - 26.0];
        match &s.known {
            Some(known) if s.joining.is_none() => {
                let rows: Vec<Line> = known.iter().map(|one| {
                    let size = if one.bytes > 0 { size_text(one.bytes) } else { String::new() };
                    (0, one.address.clone(), size, self.doomed.as_ref() == Some(&one.address), Some(Action::Link(one.address.clone())))
                }).collect();
                if rows.is_empty() {
                    draw.text(&fit(draw, &tr(host, "link_none"), w), [x, view[1] + 6.0], MUTED, true);
                }
                self.lines(draw, mouse, view, rows);
            }
            _ => draw.text(&tr(host, "storage_works"), [x, view[1] + 6.0], MUTED, true),
        }
        self.buttons(draw, mouse, area, vec![back]);
    }

    fn folder_button(&mut self, s: &Session, host: &dyn ClientHost, draw: &mut dyn DrawContext, mouse: [f32; 2], r: Rect, at: Option<u32>) {
        let name = at.and_then(|id| s.store.folder(id)).map_or(tr(host, "no_folder"), |f| f.name.clone());
        let label = fit(draw, &format!("{}: {name}", tr(host, "folder")), r[2] - 8.0);
        self.button(draw, mouse, r, &label, !s.store.folders.is_empty(), Action::Folders);
    }

    fn draw_waypoint(&mut self, s: &Session, host: &dyn ClientHost, draw: &mut dyn DrawContext, mouse: [f32; 2], area: Rect, p: &Waypoint) {
        let [x, y, w, h] = area;
        self.title(host, draw, area, &tr(host, if p.id == 0 { "create" } else { "edit" }));
        let half = (w - 4.0) / 2.0;
        self.place(0, [x, y + 13.0, half, 18.0]);
        self.folder_button(s, host, draw, mouse, [x + half + 4.0, y + 12.0, half, 20.0], p.folder);
        let top = y + 36.0;
        if p.blocks.len() == 1 {
            let third = (half - 8.0) / 3.0;
            for a in 0..3 {
                self.place(a + 1, [x + a as f32 * (third + 4.0), top, third, 18.0]);
            }
        } else {
            // Off the panel: a group's position is its blocks.
            for a in 0..3 {
                self.place(a + 1, [-1000.0, -1000.0, 1.0, 1.0]);
            }
            let text = tr(host, "blocks").replace("%s", &p.blocks.len().to_string());
            draw.text(&fit(draw, &text, half), [x, top + 5.0], MUTED, true);
        }
        let color = parse_color(self.value(4));
        self.place(4, [x + half + 26.0, top, half - 22.0, 18.0]);
        draw.fill([x + half + 4.0, top, 18.0, 18.0], 0xFF000000 | color.unwrap_or(p.color));
        let step = w / PALETTE.len() as f32;
        for (i, c) in PALETTE.iter().enumerate() {
            let r = [x + i as f32 * step, top + 23.0, step - 3.0, 12.0];
            if color == Some(*c) || inside(r, mouse) {
                draw.fill([r[0] - 1.0, r[1] - 1.0, r[2] + 2.0, r[3] + 2.0], WHITE);
            }
            draw.fill(r, 0xFF000000 | c);
            self.hits.push((r, Action::Color(*c)));
        }
        let label = tr(host, "icon");
        let icon_top = top + 41.0;
        draw.text(&label, [x, icon_top + 4.0], WHITE, true);
        let icon_left = x + draw.text_width(&label) + 6.0;
        icon(host, draw, &p.icon, color.unwrap_or(p.color), [icon_left, icon_top], 16.0);
        self.place(5, [x + half + 4.0, icon_top, half, 16.0]);
        let mut view = [x, icon_top + 20.0, w, h - (icon_top + 20.0 - y) - 26.0];
        if p.id != 0 {
            let is = |one: Option<u32>| one == Some(p.id);
            let target = tr(host, if is(s.store.target) { "target_off" } else { "target" });
            let target = fit(draw, &target, half - 6.0);
            self.button(draw, mouse, [x, view[1], half, 18.0], &target, true, Action::Target(p.id));
            let alone = is(s.store.solo);
            let solo = tr(host, if alone { "show_all" } else { "solo" });
            let (solo, to) = (fit(draw, &solo, half - 6.0), (!alone).then_some(p.id));
            self.button(draw, mouse, [x + half + 4.0, view[1], half, 18.0], &solo, true, Action::Solo(to));
            (view[1], view[3]) = (view[1] + 21.0, view[3] - 21.0);
        }
        draw.fill(view, ROW);
        if self.picking.is_some() {
            self.lines(draw, mouse, view, folder_lines(s, host, &s.store.folder_tree(), Some(p.folder)));
            return self.form_buttons(host, draw, mouse, area, p.id);
        }
        let search = self.value(5).trim().to_lowercase();
        let id_search = search.replace(' ', "_");
        // The empty first cell is the plain coloured marker.
        let hit = |item: &&Item| item.id.contains(&id_search) || item.name.to_lowercase().contains(&search);
        let found: Vec<&Item> = s.items.iter().filter(hit).collect();
        let columns = ((w / CELL) as usize).max(1);
        let lines = (found.len() + 1).div_ceil(columns);
        self.max_scroll = (lines as f32 * CELL - view[3]).max(0.0);
        self.scroll = self.scroll.min(self.max_scroll);
        let _ = draw.push_clip(view);
        draw.scroll_area(view, self.scroll, self.max_scroll);
        let first = (self.scroll / CELL) as usize;
        let shown = (view[3] / CELL) as usize + 2;
        let mut tip = None;
        for i in first * columns..((first + shown) * columns).min(found.len() + 1) {
            let r = [
                view[0] + (i % columns) as f32 * CELL,
                view[1] + (i / columns) as f32 * CELL - self.scroll,
                CELL,
                CELL,
            ];
            let id = if i == 0 { "" } else { &found[i - 1].id };
            let hover = inside(cut(r, view), mouse);
            if id == p.icon || hover {
                draw.fill(r, if id == p.icon { 0xC04A9080 } else { ROW_HOVER });
            }
            let at = [r[0] + 2.0, r[1] + 2.0];
            if i == 0 {
                icon(host, draw, "", color.unwrap_or(p.color), at, 16.0);
            } else {
                draw.item(found[i - 1].key, at, 16.0);
            }
            if hover && i > 0 {
                tip = Some(found[i - 1].name.clone());
            }
            self.hits.push((cut(r, view), Action::Icon(id.to_string())));
        }
        let _ = draw.pop_clip();
        self.form_buttons(host, draw, mouse, area, p.id);
        if let Some(tip) = tip {
            let _ = draw.gui_tooltip(&[Text::literal(tip)], mouse);
        }
    }
    fn form_buttons(&mut self, host: &dyn ClientHost, draw: &mut dyn DrawContext, mouse: [f32; 2], area: Rect, waypoint: u32) {
        let mut items = vec![
            (tr(host, "save"), true, Action::Save),
            (tr(host, "cancel"), true, Action::Back),
        ];
        if waypoint != 0 {
            items.push((tr(host, if self.sure { "share_yes" } else { "share" }), true, Action::Share(waypoint)));
            items.push((tr(host, "delete"), true, Action::Delete));
        }
        self.buttons(draw, mouse, area, items);
    }

    fn draw_folder(&mut self, s: &Session, host: &dyn ClientHost, draw: &mut dyn DrawContext, mouse: [f32; 2], area: Rect, f: &Folder) {
        let [x, y, w, h] = area;
        self.title(host, draw, area, &tr(host, if f.id == 0 { "create_folder" } else { "edit_folder" }));
        self.place(0, [x, y + 14.0, w, 18.0]);
        self.folder_button(s, host, draw, mouse, [x, y + 38.0, w, 20.0], f.parent);
        let mut items = vec![
            (tr(host, "save"), true, Action::Save),
            (tr(host, "cancel"), true, Action::Back),
        ];
        if f.id != 0 {
            if self.picking.is_none() {
                draw.text(&fit(draw, &tr(host, "folder_delete_hint"), w), [x, y + 66.0], MUTED, true);
            }
            items.push((tr(host, "delete"), true, Action::Delete));
        }
        if self.picking.is_some() {
            let options: Vec<(u32, usize)> = s.store.parents_for((f.id != 0).then_some(f.id)).into_iter().map(|id| (id, 0)).collect();
            self.lines(draw, mouse, [x, y + 62.0, w, h - 62.0 - 26.0], folder_lines(s, host, &options, Some(f.parent)));
        }
        self.buttons(draw, mouse, area, items);
    }
}

/// The choice of a folder out of `options`, each with its depth; `now` is the one chosen.
fn folder_lines(s: &Session, host: &dyn ClientHost, options: &[(u32, usize)], now: Option<Option<u32>>) -> Vec<Line> {
    let none = (0, format!("({})", tr(host, "no_folder")), String::new(), now == Some(None), Some(Action::Folder(None)));
    let folders = options.iter().filter_map(|(id, depth)| {
        let name = s.store.folder(*id)?.name.clone();
        Some((*depth, name, String::new(), now == Some(Some(*id)), Some(Action::Folder(Some(*id)))))
    });
    std::iter::once(none).chain(folders).collect()
}
/// How far a waypoint is, or the dimension it is in when that is another.
fn far_text(p: &Waypoint, here: Option<&(String, [f64; 3])>) -> String {
    match here {
        Some((dim, at)) if *dim == p.dim => distance_text(distance(p.anchor(), *at)),
        _ => p.dim.rsplit(':').next().unwrap_or_default().replace('_', " "),
    }
}
fn size_text(bytes: u64) -> String {
    match bytes {
        0..=0xFFFFF => format!("{} KiB", bytes.div_ceil(1 << 10)),
        _ => format!("{:.1} MiB", bytes as f64 / (1 << 20) as f64),
    }
}
/// A map's folder as the player knows it: without the part that only keeps it apart from others.
fn world_name(folder: &str) -> String {
    let name = folder.rsplit('/').next().unwrap_or_default();
    let name = name.rsplit_once('_').map_or(name, |(name, _)| name);
    let (kind, name) = name.strip_prefix("w_").and_then(|n| n.split_once('_')).unwrap_or(("", name));
    if kind == "server" { name.replace('_', ".") } else { name.replace('_', " ") }
}
pub fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_read_as_worlds() {
        let name = |identity: &str| world_name(&format!("map/{}", file_name(identity).trim_end_matches(".txt")));
        assert_eq!(name("local:Neue Welt"), "Neue Welt");
        assert_eq!(name("server:play.example.com"), "play.example.com");
        assert_eq!((size_text(1), size_text(3 << 19)), ("1 KiB".into(), "1.5 MiB".into()));
    }
}
