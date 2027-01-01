//! Other players on the maps: the ones this client is shown, and the ones the server puts on the
//! locator bar. Nothing is asked of the server; who it hides stays hidden.
use crate::{Session, player_at, tr};
use mod_api::*;
use std::collections::HashMap;

/// Positions change once a tick.
const EVERY_MS: u64 = 45;
/// Past every map's edge, for a player of whom only the direction is known.
const FAR: f64 = 100_000.0;
const HEAD: f32 = 10.0;
/// Room at the map's edge for a head, and for its name and the lines of text above and below.
const EDGE: [f32; 2] = [HEAD, 34.0];

/// How well the place of a player is known.
#[derive(Clone, Copy, PartialEq)]
pub enum Known {
    Exact,
    Chunk,
    Direction,
}

pub struct Other {
    pub uuid: u128,
    name: String,
    pub at: [f64; 2],
    pub y: Option<i32>,
    /// Where they look, in degrees; only known of a player in sight.
    yaw: Option<f32>,
    pub known: Known,
    rgb: u32,
    skin: String,
    hat: bool,
}

#[derive(Default)]
pub struct Players {
    others: Vec<Other>,
    read_at: u64,
}

/// The locator bar's colour of a player whose waypoint has none of its own.
fn color_of(uuid: u128) -> u32 {
    let mixed = (uuid >> 64) as u64 ^ uuid as u64;
    let hash = (mixed >> 32) as u32 ^ mixed as u32;
    let rgb = [(hash >> 16) & 255, (hash >> 8) & 255, hash & 255];
    let most = rgb.into_iter().max().unwrap_or(0);
    if most == 0 {
        return 0xE5E5E5;
    }
    rgb.into_iter().fold(0, |all, c| (all << 8) | (c * 229 / most))
}
/// The way a bearing of the locator bar points: an angle like a yaw, 0 south and a quarter west.
fn direction(angle: f32) -> [f64; 2] {
    [-(angle as f64).sin(), (angle as f64).cos()]
}

fn read(host: &dyn ClientHost) -> Option<Vec<Other>> {
    let session = host.client_session();
    let (_, me) = player_at(host)?;
    let own = host.local_player()?.entity().known_uuid(host);
    // Only listed players: a shop's figure is a player too, but not on the list.
    let skins = session.client_player_skins()?.entries;
    let mut listed: HashMap<u128, _> = skins.into_iter().filter(|s| Some(s.uuid) != own).map(|s| (s.uuid, s)).collect();
    if listed.is_empty() {
        return Some(Vec::new());
    }
    let mut names = HashMap::new();
    for e in session.client_tab_list().map(|l| l.entries).unwrap_or_default() {
        // The locator bar can still hold one who just became a spectator.
        if e.game_mode == GameMode::Spectator {
            listed.remove(&e.uuid);
        }
        names.insert(e.uuid, e.name);
    }
    let mut others = Vec::new();
    let everywhere = 3.2e7;
    let near = session.client_level().and_then(|l| l.entities_in(host, [-everywhere; 3], [everywhere; 3]));
    for entity in near.unwrap_or_default() {
        let Some(uuid) = entity.known_uuid(host).filter(|u| listed.contains_key(u)) else { continue };
        let Some(skin) = listed.remove(&uuid) else { continue };
        if host.client_entity_flags(entity).is_some_and(|f| f.invisible) {
            continue;
        }
        let Some(at) = entity.position(host).filter(|at| at.iter().all(|v| v.is_finite())) else { continue };
        others.push(Other {
            uuid,
            name: names.get(&uuid).cloned().or_else(|| entity.name(host)).unwrap_or_default(),
            at: [at[0], at[2]],
            yaw: entity.rotation(host).map(|r| r[0]).filter(|yaw| yaw.is_finite()),
            y: Some(at[1].floor() as i32),
            known: Known::Exact,
            rgb: color_of(uuid),
            skin: skin.skin,
            hat: skin.show_hat,
        });
    }
    for w in session.client_waypoints().map(|w| w.entries).unwrap_or_default() {
        let ClientWaypointId::Uuid(uuid) = w.id else { continue };
        if let (Some(o), Some(rgb)) = (others.iter_mut().find(|o| o.uuid == uuid), w.color) {
            o.rgb = rgb & 0xFFFFFF;
        }
        let (at, y, known) = match w.target {
            ClientWaypointTarget::Block(p) => ([p.x as f64 + 0.5, p.z as f64 + 0.5], Some(p.y), Known::Exact),
            ClientWaypointTarget::Chunk(c) => (c.map(|v| v as f64 * 16.0 + 8.0), None, Known::Chunk),
            ClientWaypointTarget::Azimuth(angle) if angle.is_finite() => {
                let to = direction(angle);
                ([me[0] + to[0] * FAR, me[2] + to[1] * FAR], None, Known::Direction)
            }
            _ => continue,
        };
        let Some(skin) = listed.remove(&uuid) else { continue };
        others.push(Other {
            uuid,
            name: names.get(&uuid).cloned().unwrap_or_default(),
            at,
            y,
            yaw: None,
            known,
            rgb: w.color.map_or_else(|| color_of(uuid), |c| c & 0xFFFFFF),
            skin: skin.skin,
            hat: skin.show_hat,
        });
    }
    // The nearest last, so they are drawn on top.
    let far = |o: &Other| (o.at[0] - me[0]).powi(2) + (o.at[1] - me[2]).powi(2);
    others.sort_by(|a, b| far(b).total_cmp(&far(a)));
    Some(others)
}

/// The players to show now, the nearest last.
fn now<'a>(s: &'a mut Session, host: &dyn ClientHost) -> &'a [Other] {
    let time = host.millis();
    if !host.setting_bool("players").unwrap_or(false) {
        s.players.others.clear();
    } else if time.abs_diff(s.players.read_at) >= EVERY_MS {
        s.players = Players { others: read(host).unwrap_or_default(), read_at: time };
    }
    &s.players.others
}
pub fn label(o: &Other) -> String {
    format!("{}{}", if o.known == Known::Exact { "" } else { "~" }, o.name)
}
/// The player, as last read for the maps.
pub fn find(s: &Session, uuid: u128) -> Option<&Other> {
    s.players.others.iter().find(|o| o.uuid == uuid)
}
/// The player whose head is under the cursor.
pub fn hovered(s: &Session, view: crate::map::View, mouse: [f32; 2]) -> Option<u128> {
    let over = |o: &&Other| {
        let at = view.to_edge(view.to_screen(o.at), EDGE);
        (0..2).all(|a| (at[a] - mouse[a]).abs() <= HEAD / 2.0 + 1.0)
    };
    // The nearest are drawn last, on top.
    s.players.others.iter().rev().find(over).map(|o| o.uuid)
}

/// A button of the card of a clicked player.
#[derive(Clone, Copy, PartialEq)]
pub enum Deed {
    Waypoint,
    Follow,
    Close,
}
pub struct Card {
    pub area: [f32; 4],
    pub lines: Vec<String>,
    pub buttons: Vec<(Deed, [f32; 4], String, bool)>,
}
/// The card of a clicked player, at the right edge of a map `width` wide.
pub fn card(s: &Session, host: &dyn ClientHost, uuid: u128, follows: bool, width: f32) -> Option<Card> {
    let o = find(s, uuid)?;
    let mut lines = vec![label(o)];
    match o.known {
        Known::Exact => lines.push([Some(o.at[0].floor() as i32), o.y, Some(o.at[1].floor() as i32)]
            .into_iter().flatten().map(|v| v.to_string()).collect::<Vec<_>>().join(" ")),
        Known::Chunk => lines.push(tr(host, "player_chunk")),
        Known::Direction => lines.push(tr(host, "player_direction")),
    }
    let (wide, left, top) = (172.0, width - 176.0, 25.0);
    let under = top + 6.0 + 11.0 * lines.len() as f32;
    // A direction is no place.
    let place = o.known != Known::Direction;
    let half = (wide - 8.0) / 2.0;
    let buttons = vec![
        (Deed::Waypoint, [left + 3.0, under, half, 18.0], tr(host, "player_waypoint"), place),
        (Deed::Follow, [left + 5.0 + half, under, half, 18.0], tr(host, if follows { "player_leave" } else { "player_follow" }), place),
        (Deed::Close, [left + wide - 15.0, top + 2.0, 13.0, 13.0], "x".to_string(), true),
    ];
    Some(Card { area: [left, top, wide, under - top + 21.0], lines, buttons })
}

pub fn corner_markers(s: &mut Session, host: &dyn ClientHost, markers: &mut Vec<MinimapMarker>, most: usize) {
    for o in now(s, host).iter().rev().take(most) {
        let mut marker = MinimapMarker::new(o.at);
        marker.rgb = o.rgb;
        marker.label = label(o);
        marker.clamp_to_edge = true;
        markers.push(marker);
    }
}

pub fn draw(s: &mut Session, host: &dyn ClientHost, draw: &mut dyn DrawContext, view: crate::map::View) {
    for o in now(s, host) {
        let [x, y] = view.to_edge(view.to_screen(o.at), EDGE);
        if let Some(yaw) = o.yaw {
            let to = direction(yaw.to_radians()).map(|v| v as f32);
            let vertex = |along: f32, side: f32| GuiVertex {
                pos: [x + to[0] * along - to[1] * side, y + to[1] * along + to[0] * side],
                argb: 0xFF000000 | o.rgb,
            };
            draw.triangles(&[[vertex(12.0, 0.0), vertex(4.0, 5.0), vertex(4.0, -5.0)]]);
        }
        let (left, top) = (x - HEAD / 2.0, y - HEAD / 2.0);
        draw.fill([left - 1.0, top - 1.0, HEAD + 2.0, HEAD + 2.0], 0xFF000000 | o.rgb);
        let face = [left, top, HEAD, HEAD];
        if draw.sprite(&o.skin, [8.0, 8.0, 8.0, 8.0], face, None) && o.hat {
            draw.sprite(&o.skin, [40.0, 8.0, 8.0, 8.0], face, None);
        }
        let name = label(o);
        let width = draw.text_width(&name);
        let from = (x - width / 2.0).clamp(2.0, (view.size[0] - width - 2.0).max(2.0));
        let under = top + HEAD + 3.0;
        draw.fill([from - 2.0, under - 1.0, width + 4.0, 10.0], 0xA0000000);
        draw.text(&name, [from, under], 0xFFFFFFFF, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bearing_points_like_a_yaw() {
        let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6;
        assert!(near(direction(0.0), [0.0, 1.0]));
        assert!(near(direction(std::f32::consts::FRAC_PI_2), [-1.0, 0.0]));
    }
    #[test]
    fn colours_are_bright_and_steady() {
        for uuid in [0, 1, 7 << 64, u128::MAX, 0x1234_5678_9abc_def0_1122_3344_5566_7788] {
            let c = color_of(uuid);
            assert_eq!([c >> 16, (c >> 8) & 255, c & 255].into_iter().max(), Some(229));
        }
    }
}
