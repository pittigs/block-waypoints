# Block Waypoints

Waypoints made of blocks, and a map that remembers where you were, for [Horizon](https://github.com/horizon-rust/horizon). A client-side wasm mod.

![Waypoints in the world, with the corner map](docs/world.png)

| World map | Waypoint list |
| --- | --- |
| ![World map](docs/map.png) | ![Waypoint list](docs/list.png) |

## Install

1. Download `block_waypoints.hmod` from the [latest release](https://github.com/pittigs/block-waypoints/releases/latest).
2. Put it into the `horizon-mods` folder of your game folder (on Linux `~/.local/share/horizon/horizon-mods`).
3. If the mod is not on after a restart, add the line `mod.block_waypoints:true` to `horizon-mods.txt` beside that folder.

## Use

- **H**: make a waypoint of the block you look at. Hold and sweep to paint several blocks into one waypoint. Press it on a waypoint's block to take that block out again. With no block in reach, the waypoint is made at your feet.
- **J**: the list, with search, folders, colours, icons, hide, delete and undo.
- **M**: the world map. Drag to move, wheel to zoom, right click for a new waypoint, click a waypoint to edit it.
- Corner map: off at first. Turn it on with the button on the world map; corner, size, zoom, shape, turning and names are in the settings.
- Other players show on both maps: with their head on the world map, as a named dot on the corner map. Players near you are exact; farther ones come from the server's locator bar, and `~` marks those of whom it tells only the chunk or the direction. Can be turned off in the settings.
- Show/hide everything: a key without a default; set it in the mod's settings.
- After you respawn, a waypoint marks where you died.

Waypoints and the map are kept per world or server in `horizon-mod-data/block_waypoints/`; the map is its `map` folder.

## Compared with wWaypoints

Modelled on the features wWaypoints describes publicly. It is a separate mod: it shares no code, assets or file format with it.

Not included: online sharing, importing wWaypoints files.

## Known limits

- The world map holds what the game had loaded near you, as it was then. The Nether is not recorded yet, and caves are not shown.
- The corner map is drawn by Horizon and shows loaded chunks only. Beside another minimap mod, put them in different corners.
- The map stops growing at 3500 files or 900 MiB over all worlds, so waypoints can always be saved. Delete a world's folder in `map` to make room.
- A new world with the same folder name as a deleted one starts with the old one's map and waypoints.
- A sneaking player near you still shows; the game does not tell a mod that they sneak.
- Players a server does not send do not show: invisible ones, spectators, and far ones when its `locator_bar` rule is off. Some servers forbid maps that show players; turn the setting off there.
- Labels of waypoints that lie behind each other overlap.
- Built for Horizon `0342a42` (nightly 2026-12-25, Minecraft 26.4.1). After a Horizon update it may need a rebuild.

## Build

    cargo horizon-mod build --wasm
    cargo test

The result is `target/horizon-mod/block_waypoints.hmod`.

## License

MIT, see [LICENSE](LICENSE).
