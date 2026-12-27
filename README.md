# Block Waypoints

Waypoints made of blocks, for [Horizon](https://github.com/horizon-rust/horizon). A client-side wasm mod.

- **H**: make a waypoint of the block you look at. Hold and sweep to paint several blocks into one waypoint. Press it on a waypoint's block to take that block out again. With no block in reach, the waypoint is made at your feet.
- **J**: the list, with search, folders, colours, icons, hide, delete and undo.
- Show/hide everything: a key without a default; set it in the mod's settings.
- After you respawn, a waypoint marks where you died.

Waypoints are kept per world or server in `horizon-mod-data/block_waypoints/`.

## Compared with wWaypoints

Modelled on the features wWaypoints describes publicly. It is a separate mod: it shares no code, assets or file format with it.

Not included: online sharing, importing wWaypoints files.

## Known limits

- Labels of waypoints that lie behind each other overlap.
- Built for Horizon `0342a42` (nightly 2026-12-25, Minecraft 26.4.1). After a Horizon update it may need a rebuild.

## Build

    cargo horizon-mod build --wasm
    cargo test

The result is `target/horizon-mod/block_waypoints.hmod`.

## License

MIT, see [LICENSE](LICENSE).
