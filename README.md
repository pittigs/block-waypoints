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
- **J**: the list, with search, folders, colours, icons, delete and undo. The button beside the search changes the order: oldest, nearest, name, newest. The map button in a row opens the world map at that waypoint.
- **Hide**: the button at the end of a row goes from shown to only on the map to off, for a waypoint or a whole folder. **N** hides the waypoint you look at; the list brings it back. **Only show this**, in a waypoint's form, hides all others until you show them again or leave the world.
- **Select**, in the list, moves, colours, hides or deletes several waypoints at once.
- **Set as target**, in a waypoint's form: an arrow at the edge of the screen points to it while it is out of sight, until you get there. In the other one of Overworld and Nether it leads to where the portal would be (1:8).
- Labels that would cover each other move aside. Where there is no room, `+3` tells how many more are behind. The waypoint at the crosshair can always be read.
- **Share**, in a waypoint's form, sends its name and coordinates to everyone in chat, after asking. Players with the mod get a button on the line; it opens the waypoint, and nothing is kept until they save it.
- **M**: the world map. Drag to move, wheel to zoom, right click for a new waypoint, click a waypoint to edit it.
- On the world map, the button at the top right shows another dimension you have a map or waypoints of. Between Overworld and Nether the view stays at the matching place (1:8), the violet arrow is where a portal from here would lead, and the second line at the top left converts the cursor's place.
- The Nether is mapped in layers 16 blocks high, each when you are in it. The map follows your height; `-` and `+` show other layers, a click on the height follows you again. Black is solid rock. On servers this is off at first, because it also shows caves you have not been in; turn it on in the settings where the server allows it.
- Caves: off at first, turn them on in the settings. Under the ground the map then shows and records the layer you are in, as in the Nether, and the surface again when you come out. `-` and `+` change between the surface and the layers.
- **Picture** saves what the map shows as a PNG, a right click the whole map of that dimension and layer, without waypoints and players. It opens the folder; the files are in `pictures`. Maps of more than 32 million blocks get fewer details.
- The buttons at the left of the world map: **search** for a waypoint or coordinates like `100 -200` (also Ctrl+F), **measure** a way, which also tells its length in the Nether, and **map storage**, which shows what each world's map takes and deletes it. Waypoints stay.
- On servers a fourth button names the **worlds behind the address**, like a lobby and a survival world. Each has its own map and waypoints. The server does not tell which one you are in, so switch yourself; what you had before is in the main world.
- Came to the same server by **another address** and the map is empty? There, open that fourth button, then **Link addresses**, and choose the address that has your map, or type it. Both then share one map and its waypoints; what you had under the other address is added. Nothing is deleted: end the link there and the address has its own again.
- Corner map: off at first. Turn it on with the button on the world map; corner, size, zoom, shape, turning and names are in the settings.
- Other players can show on both maps (off at first, turn it on in the settings): with their head on the world map, as a named dot on the corner map. Players near you are exact; farther ones come from the server's locator bar, and `~` marks those of whom it tells only the chunk or the direction. Click a player on the world map to set a waypoint there or to let the map follow them.
- Show/hide everything: a key without a default; set it in the mod's settings.
- After you respawn, a waypoint marks where you died. A setting removes it when you get there.

Waypoints and the map are kept per world or server address in `horizon-mod-data/block_waypoints/`; the map is its `map` folder.

## Compared with wWaypoints

Modelled on the features wWaypoints describes publicly. It is a separate mod: it shares no code, assets or file format with it.

Not included: online sharing, importing wWaypoints files.

## Known limits

- The world map holds what the game had loaded near you, as it was then. A layer shows every cave in it that was loaded, also ones you have not been in.
- The corner map is drawn by Horizon and shows loaded chunks only. Beside another minimap mod, put them in different corners.
- There is room for 200 pictures or 64 MiB of them; remove old ones from `pictures` to make more.
- The map stops growing at 3500 files or 900 MiB over all worlds, so waypoints can always be saved. Delete maps in the map storage to make room.
- A new world in the folder of a deleted one starts empty; the old one's files stay and count towards the limit above. Worlds are told apart by their seed.
- A sneaking player near you still shows; the game does not tell a mod that they sneak.
- Players a server does not send do not show: invisible ones, spectators, and far ones when its `locator_bar` rule is off. **Multiplayer:** some servers forbid maps, cave maps, waypoints or showing players. Check the rules of a server first.
- Built for Horizon `0342a42` (nightly 2026-12-25, Minecraft 26.4.1). After a Horizon update it may need a rebuild; a daily build against the newest nightly opens an issue when that fails.

## Build

    cargo horizon-mod build --wasm
    cargo test

The result is `target/horizon-mod/block_waypoints.hmod`.

## License

MIT, see [LICENSE](LICENSE).
