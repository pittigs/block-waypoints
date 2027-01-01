//! The mod's own screen: the waypoint list, and the forms for a waypoint and a folder.
use crate::rules::*;
use crate::{Item, Session, tr};
use mod_api::client::widgets::{Outcome, TextField, WidgetId, Widgets};
use mod_api::*;

type Rect = [f32; 4];

const PANEL: u32 = 0xE0141A20;
const ROW: u32 = 0x60303C48;
const ROW_HOVER: u32 = 0xA0405468;
const WHITE: u32 = 0xFFFFFFFF;
const MUTED: u32 = 0xFFA8B4C0;
const ROW_H: f32 = 22.0;
const CELL: f32 = 20.0;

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
    NextFolder,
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
            scroll: 0.0, max_scroll: 0.0, focus: None, error: None, sure: false, over_map: false, close: false,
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
            color: s.store.next_color(), icon: "minecraft:compass".into(), hidden: false,
            folder: None, death: false,
        })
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
                s.ui = Some(Self::folder(Folder { id: 0, name, parent: None, hidden: false, collapsed: false }));
            }
            Action::Undo => {
                if let Some(old) = s.undo.pop() {
                    // A death that came after the change stays remembered, so it isn't added again.
                    let died = s.store.last_death.take();
                    s.store = old;
                    s.store.last_death = died;
                    s.dirty = true;
                }
            }
            Action::Toggle(row) => {
                s.remember();
                match row {
                    Row::Folder(id, _) => {
                        if let Some(f) = s.store.folder_mut(id) {
                            f.hidden = !f.hidden;
                        }
                    }
                    Row::Waypoint(id, _) => {
                        if let Some(w) = s.store.waypoint_mut(id) {
                            w.hidden = !w.hidden;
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
                if let Some(field) = ui.fields.get(4).and_then(|id| ui.widgets.text_field_mut(*id)) {
                    field.set_value(&format!("{c:06X}"));
                }
            }
            Action::Icon(id) => {
                if let Page::Waypoint(w) = &mut ui.page {
                    w.icon = id;
                }
            }
            Action::NextFolder => {
                let (at, options) = match &ui.page {
                    Page::Waypoint(w) => (w.folder, s.store.folders.iter().map(|f| f.id).collect()),
                    Page::Folder(f) => (f.parent, s.store.parents_for((f.id != 0).then_some(f.id))),
                    Page::List => return,
                };
                let next = match at {
                    None => options.first().copied(),
                    Some(id) => {
                        options.iter().position(|o| *o == id).and_then(|i| options.get(i + 1)).copied()
                    }
                };
                match &mut ui.page {
                    Page::Waypoint(w) => w.folder = next,
                    Page::Folder(f) => f.parent = next,
                    Page::List => {}
                }
            }
            Action::Save => Self::save(s),
            Action::Delete => {
                let (waypoint, folder) = match &ui.page {
                    Page::Waypoint(w) => (w.id, 0),
                    Page::Folder(f) => (0, f.id),
                    Page::List => return,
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

    fn save(s: &mut Session) {
        let Some(ui) = &mut s.ui else { return };
        let name = clean_name(ui.value(0));
        if name.is_empty() {
            ui.error = Some("error_name");
            return;
        }
        match &ui.page {
            Page::List => return,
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
        let (pw, ph) = ((w - 16.0).min(340.0), (h - 16.0).min(260.0));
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
            self.button(draw, mouse, r, &label, on, action);
        }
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
        let title = format!("{} ({})", tr(host, "title"), s.store.waypoints.len());
        self.title(host, draw, area, &title);
        let label = tr(host, "search");
        let hint = draw.text_width(&label);
        draw.text(&label, [x + w - 124.0 - hint, y], MUTED, true);
        let mut search = String::new();
        if let Some(f) = self.widgets.text_field_mut(self.search) {
            f.rect = [x + w - 118.0, y - 4.0, 118.0, 16.0];
            f.message = label;
            search = f.value().to_string();
        }
        let view = [x, y + 18.0, w, h - 18.0 - 26.0];
        let rows = s.store.rows(&search);
        self.max_scroll = (rows.len() as f32 * ROW_H - view[3]).max(0.0);
        self.scroll = self.scroll.min(self.max_scroll);
        if rows.is_empty() {
            let text = tr(host, if search.is_empty() { "empty" } else { "no_match" });
            draw.text(&fit(draw, &text, w), [x, view[1] + 6.0], MUTED, true);
        }
        let here = crate::player_at(host);
        let mut tip = None;
        let _ = draw.push_clip(view);
        draw.scroll_area(view, self.scroll, self.max_scroll);
        let first = (self.scroll / ROW_H) as usize;
        for (i, row) in rows.iter().enumerate().skip(first).take((view[3] / ROW_H) as usize + 2) {
            let top = view[1] + i as f32 * ROW_H - self.scroll;
            let (depth, hidden) = match *row {
                Row::Folder(id, d) => (d, s.store.folder(id).is_some_and(|f| f.hidden)),
                Row::Waypoint(id, d) => (d, s.store.waypoint(id).is_some_and(|w| w.hidden)),
            };
            let left = x + depth as f32 * 12.0;
            let bar = [left, top, x + w - left - 6.0, ROW_H - 2.0];
            let hover = inside(cut(bar, view), mouse);
            draw.fill(bar, if hover { ROW_HOVER } else { ROW });
            let color = if hidden { 0xFF77808A } else { WHITE };
            let main = match *row {
                Row::Folder(id, _) => Action::Collapse(id),
                Row::Waypoint(..) => Action::Edit(*row),
            };
            self.hits.push((cut(bar, view), main));
            let right = bar[0] + bar[2];
            let toggle = [right - 40.0, top + 2.0, 38.0, 16.0];
            let edit = [right - 60.0, top + 2.0, 18.0, 16.0];
            let label = tr(host, if hidden { "off" } else { "on" });
            let _ = draw.widget_button(toggle, &Text::literal(label), true, inside(cut(toggle, view), mouse));
            self.hits.push((cut(toggle, view), Action::Toggle(*row)));
            let name_left = left + 24.0;
            match *row {
                Row::Folder(id, _) => {
                    let Some(f) = s.store.folder(id) else { continue };
                    let _ = draw.widget_button(edit, &Text::literal("..."), true, inside(cut(edit, view), mouse));
                    self.hits.push((cut(edit, view), Action::Edit(*row)));
                    draw.text(if f.collapsed { "+" } else { "-" }, [left + 9.0, top + 6.0], color, true);
                    draw.text(&fit(draw, &f.name, edit[0] - name_left - 4.0), [name_left, top + 6.0], color, true);
                }
                Row::Waypoint(id, _) => {
                    let Some(p) = s.store.waypoint(id) else { continue };
                    icon(host, draw, &p.icon, p.color, [left + 3.0, top + 2.0], 16.0);
                    let far = match &here {
                        Some((dim, at)) if *dim == p.dim => distance_text(distance(p.anchor(), *at)),
                        _ => p.dim.rsplit(':').next().unwrap_or_default().replace('_', " "),
                    };
                    let far = fit(draw, &far, 70.0);
                    let over = inside(cut(edit, view), mouse);
                    let _ = draw.widget_button(edit, &Text::literal(""), true, over);
                    icon(host, draw, "minecraft:filled_map", p.color, [edit[0] + 3.0, edit[1] + 2.0], 12.0);
                    self.hits.push((cut(edit, view), Action::OnMap(id)));
                    if over {
                        tip = Some(tr(host, "on_map"));
                    }
                    let far_left = edit[0] - 4.0 - draw.text_width(&far);
                    draw.text(&far, [far_left, top + 6.0], MUTED, true);
                    draw.fill([name_left - 3.0, top + 3.0, 1.0, 14.0], 0xFF000000 | p.color);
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
        let items = vec![
            (tr(host, "add_here"), true, Action::NewHere),
            (tr(host, "add_folder"), true, Action::NewFolder),
            (tr(host, "undo"), !s.undo.is_empty(), Action::Undo),
            (tr(host, "done"), true, Action::Close),
        ];
        self.buttons(draw, mouse, area, items);
        if let Some(tip) = tip {
            let _ = draw.gui_tooltip(&[Text::literal(tip)], mouse);
        }
    }

    fn folder_button(&mut self, s: &Session, host: &dyn ClientHost, draw: &mut dyn DrawContext, mouse: [f32; 2], r: Rect, at: Option<u32>) {
        let name = at.and_then(|id| s.store.folder(id)).map_or(tr(host, "no_folder"), |f| f.name.clone());
        let label = fit(draw, &format!("{}: {name}", tr(host, "folder")), r[2] - 8.0);
        self.button(draw, mouse, r, &label, !s.store.folders.is_empty(), Action::NextFolder);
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
        let view = [x, icon_top + 20.0, w, h - (icon_top + 20.0 - y) - 26.0];
        draw.fill(view, ROW);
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
        let mut items = vec![
            (tr(host, "save"), true, Action::Save),
            (tr(host, "cancel"), true, Action::Back),
        ];
        if p.id != 0 {
            items.push((tr(host, if self.sure { "share_yes" } else { "share" }), true, Action::Share(p.id)));
            items.push((tr(host, "delete"), true, Action::Delete));
        }
        self.buttons(draw, mouse, area, items);
        if let Some(tip) = tip {
            let _ = draw.gui_tooltip(&[Text::literal(tip)], mouse);
        }
    }

    fn draw_folder(&mut self, s: &Session, host: &dyn ClientHost, draw: &mut dyn DrawContext, mouse: [f32; 2], area: Rect, f: &Folder) {
        let [x, y, w, _] = area;
        self.title(host, draw, area, &tr(host, if f.id == 0 { "create_folder" } else { "edit_folder" }));
        self.place(0, [x, y + 14.0, w, 18.0]);
        self.folder_button(s, host, draw, mouse, [x, y + 38.0, w, 20.0], f.parent);
        let mut items = vec![
            (tr(host, "save"), true, Action::Save),
            (tr(host, "cancel"), true, Action::Back),
        ];
        if f.id != 0 {
            draw.text(&fit(draw, &tr(host, "folder_delete_hint"), w), [x, y + 66.0], MUTED, true);
            items.push((tr(host, "delete"), true, Action::Delete));
        }
        self.buttons(draw, mouse, area, items);
    }
}

pub fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}
