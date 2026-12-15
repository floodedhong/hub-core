# Hub-Core

A lobby plugin for [Pumpkin](https://pumpkinmc.org), the Rust Minecraft server. Lobby spawn, two locked hotbar items, a server selector and a live network sidebar — all of it configured from one `config.toml`.

![Pumpkin](https://img.shields.io/badge/Pumpkin-0.2.2%2B26.3-2f6f4e)
![Minecraft](https://img.shields.io/badge/Minecraft-26.3-3b8526)
![WASM](https://img.shields.io/badge/plugin-wasm32--wasip2-654ff0)
![License](https://img.shields.io/badge/license-GPL--3.0-blue)

| Server selector                                | Live sidebar                   |
| ---------------------------------------------- | ------------------------------ |
| ![Server selector](assets/server-selector.png) | ![Sidebar](assets/sidebar.png) |

## Features

- **Hub spawn** — `/sethub` stores your position; every player is teleported there a few ticks after joining, and respawns in that world land there too.
- **Two locked hotbar items** — a *Server Selector* compass and an *About Me* paper. Slots, materials, names and lore all come from the config. The items cannot be dropped, dragged, moved or duplicated: every click on them outside their function is refused, and a 1-second task re-asserts them.
- **Server selector** — a 9x3 window with one icon per backend. Clicking a server sends a BungeeCord `Connect` plugin message through Velocity (or a direct client transfer, `switch_mode = "transfer"`).
- **Live sidebar** — one line per backend, redrawn every second from a real server-list ping: `Survival 3/20`, `Creative Offline`. The `{total}` placeholder adds the lobby's own player count to every backend's online count.
- **Welcome message** — sent to the joining player only, a few ticks after join (chat pushed inside the join event is dropped by the client while the world is still loading).
- **Hot reload** — `/hubreload` re-reads `config.toml`; nothing needs a restart, not even the server list.

## Requirements

- Pumpkin `0.2.2+26.3-26.60` (Minecraft 26.3).
- Built against `pumpkin-plugin-api 0.2.1+26.3-26.51` — pinned with `=`, because `0.3.0+26.4-26.70` switched the API to async and will not compile against this source.
- No Java, no proxy plugin, no extra process. The plugin itself talks to Velocity over the BungeeCord plugin channel.

## Install

1. Build the plugin (see [Build from source](#build-from-source)) or take `hub-core-v<version>.wasm` from a release, and copy it into the server's `plugins/` folder.
2. Start the server. Pumpkin asks to approve the plugin's permissions — it requests `fs.read.data`, `fs.write.data`, `network.tcp` and `network.dns`. Answer `y`.
3. On first load the plugin writes `config.toml` into its data folder (`plugins/data/hub-core/config.toml` on a default install). Set `[network] proxy_address`, the `[[servers]]` entries and the hub position, then run `/hubreload` — or stand where players should appear and run `/sethub`.
4. If selector clicks should switch players, each `[[servers]]` entry needs the backend's `proxy_name`, i.e. the name registered in `velocity.toml`, and Velocity needs `bungee-plugin-message-channel = true` (on by default).

## Commands

| Command      | Permission node           | Default    | Does                                             |
| ------------ | ------------------------- | ---------- | ------------------------------------------------ |
| `/sethub`    | `hub-core:command.sethub` | op level 2 | Stores your current position as the lobby spawn. |
| `/hubreload` | `hub-core:command.reload` | op level 2 | Re-reads `config.toml` and re-applies it.        |

Permission nodes are registered under the plugin name, `hub-core:...`; a node written as `hubcore:...` is silently dropped by the server.

## Configuration

The full default file lives at [`assets/config.example.toml`](assets/config.example.toml); the plugin writes the same content on first run. Every string accepts `&` colour codes.

| Section            | Keys                                                                                                       |
| ------------------ | ---------------------------------------------------------------------------------------------------------- |
| `[hub]`            | `world`, `x`, `y`, `z`, `yaw`, `pitch`, `clear_inventory`, `teleport_delay_ticks`, `name_mode`             |
| `[messages]`       | `no_permission`, `spawn_set`, `config_reloaded`, `player_only`, `selector_opened`, `connecting`, `welcome` |
| `[gui]`            | `title`, `server_slots`, `filler`, `filler_name`                                                           |
| `[sidebar]`        | `enabled`, `title`, `refresh_ticks`, `header`, `footer`, `line`, `offline_line`                            |
| `[network]`        | `proxy_address`, `ping_timeout_ms`, `refresh_seconds`, `switch_mode`                                       |
| `[about]`          | `title`, `lines`                                                                                           |
| `[items.selector]` | `slot`, `material`, `name`, `lore`                                                                         |
| `[items.info]`     | `slot`, `material`, `name`, `lore`                                                                         |
| `[[servers]]`      | `name`, `host`, `port`, `proxy_name`, `material`, `lore`                                                   |

Placeholders: `{player}` in `welcome`; `{x}` `{y}` `{z}` `{world}` in `spawn_set`; `{server}` in `connecting`; `{name}` `{players}` `{max}` `{host}` `{port}` `{online}` `{total}` in the sidebar lines.

Two values are worth calling out:

- `[hub] name_mode` — `legacy_text` puts the coloured title in the item name (correct colour, but the client still renders it italic, because the server drops the style that would turn italic off); `lore` moves the title into the first lore line, which is upright, at the cost of the item keeping its vanilla name.
- `[network] switch_mode` — `proxy` sends the BungeeCord `Connect` message; `transfer` sends the client straight to `host:port` and needs no proxy.

## How it works

```
players ──> Velocity :25565 ──> lobby (Pumpkin + hub-core)   :25564
                                    │  Connect("survival")
                                    └──────────────> survival (Pumpkin) :25566
```

The sidebar does not trust the proxy: every `refresh_seconds` the plugin runs a real server-list ping against each `[[servers]]` `host:port` and caches the answer. One backend is polled per run, so a dead backend can never stall the tick. The result is written into each player's own scoreboard objective (`hubcore_status`), so removing the plugin removes the sidebar with it — no leftover state.

The lobby items are enforced from both sides: the inventory events refuse any click that would move them, and a repeating task puts them back if anything slips through.

## Build from source

Requires Rust (stable) and the `wasm32-wasip2` target; `rust-toolchain.toml` and `.cargo/config.toml` take care of the rest.

```powershell
.\build.ps1              # Windows
```

```bash
./build.sh               # Linux / macOS
```

Both scripts run `cargo build --release` and copy the artifact to `publish/hub-core-v<version>.wasm`. To build by hand:

```bash
rustup target add wasm32-wasip2
cargo build --release
# target/wasm32-wasip2/release/hub_core.wasm
```

The output is a WebAssembly *component*, not a jar.

## Repository layout

```
.cargo/config.toml          default build target: wasm32-wasip2
.github/workflows/build.yml CI: builds the wasm on every push and uploads it
assets/                     screenshots for this README
assets/config.example.toml  default config.toml, rewritten on first run
src/lib.rs                  plugin entry: metadata, commands, events, GUI, sidebar
src/config.rs               config.toml layout, defaults, load/save
src/status.rs               server-list ping and the status cache
build.ps1 / build.sh        build and copy the wasm to publish/
scripts/wasm-report.ps1     size, SHA-256 and WIT ABI version of a built wasm
rust-toolchain.toml         toolchain and target for reproducible builds
Cargo.toml                  release profile: opt-level "z", fat LTO, panic abort, strip
NOTES.md                    open limitations and optimization notes
```

## Limitations

A longer write-up of every open item — what was tried, what the host does instead, and what the 2.0/2.2 rewrites taught — is in [NOTES.md](NOTES.md).

- **Item titles are italic.** Pumpkin 0.2.2 stores a custom item name but drops its style on the way to the client, so `italic = false` never arrives. Colour and bold do work when written as `&` codes inside the text. Use `name_mode = "lore"` for an upright title.
- **Left-clicking a block with a lobby item is unreliable in adventure mode.** The block-interact, block-damage and block-break events do not fire for a locked item in adventure mode, and the packet-level fallback (`s-player-action`) arrives without its body decoded. Right-click works everywhere; the vanilla use animation plays on left click even when the action is not delivered.
- The plugin never force-closes its own window from the server side; doing so desyncs the container state and the items stop responding until relog.

## License

GPL-3.0. See [LICENSE](LICENSE).
