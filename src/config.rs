//! Lay-out of `config.toml`, plus loading, saving and first-run defaults.

use serde::{Deserialize, Serialize};
use std::path::Path;

pub const FILE_NAME: &str = "config.toml";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub hub: Hub,
    pub messages: Messages,
    pub gui: Gui,
    pub sidebar: Sidebar,
    pub network: Network,
    pub about: About,
    pub items: Items,
    pub servers: Vec<ServerEntry>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            hub: Hub::default(),
            messages: Messages::default(),
            gui: Gui::default(),
            sidebar: Sidebar::default(),
            network: Network::default(),
            about: About::default(),
            items: Items::default(),
            servers: vec![
                ServerEntry {
                    name: "Survival".into(),
                    host: "127.0.0.1".into(),
                    port: 25566,
                    proxy_name: "survival".into(),
                    material: "minecraft:grass_block".into(),
                    lore: vec!["&7Click to join".into()],
                },
                ServerEntry {
                    name: "Creative".into(),
                    host: "127.0.0.1".into(),
                    port: 25567,
                    proxy_name: "creative".into(),
                    material: "minecraft:birch_planks".into(),
                    lore: vec!["&7Click to join".into()],
                },
            ],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Hub {
    /// World name or dimension key, e.g. "world" or "minecraft:overworld".
    pub world: String,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    /// Wipe the inventory before handing out the lobby items.
    pub clear_inventory: bool,
    /// Ticks to wait after join before teleporting. Teleporting inside the join
    /// event races with the server's own position sync, so keep this above 0.
    pub teleport_delay_ticks: u64,
    /// How the item title is written. This build stores `set-custom-name` but
    /// drops its style on the way to the client, so the colour codes ride inside
    /// the text instead:
    ///
    /// * `legacy_text` (default) - the title is the item name, coloured, still
    ///   italic (the server drops `italic: false`)
    /// * `lore` - the title becomes the first lore line, upright, but the item
    ///   keeps its vanilla name
    #[serde(default = "default_name_mode")]
    pub name_mode: String,
}

fn default_name_mode() -> String {
    "legacy_text".to_string()
}

impl Default for Hub {
    fn default() -> Self {
        Self {
            world: "world".into(),
            x: 0.5,
            y: 65.0,
            z: 0.5,
            yaw: 0.0,
            pitch: 0.0,
            clear_inventory: false,
            teleport_delay_ticks: 5,
            name_mode: "legacy_text".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Messages {
    pub no_permission: String,
    pub spawn_set: String,
    pub config_reloaded: String,
    pub player_only: String,
    pub selector_opened: String,
    pub connecting: String,
    /// Sent only to the player who just joined. `{player}` is replaced.
    pub welcome: String,
}

impl Default for Messages {
    fn default() -> Self {
        Self {
            no_permission: "&cYou don't have permission to do that.".into(),
            spawn_set: "&aHub spawn set to &f{x} {y} {z} &ain &f{world}&a.".into(),
            config_reloaded: "&aHub-Core config reloaded.".into(),
            player_only: "&cThis command can only be used in game.".into(),
            selector_opened: "&7Pick a server.".into(),
            connecting: "&aSending you to &f{server}&a...".into(),
            welcome: "&aWelcome to the lobby, &f{player}&a! &7Use the compass to pick a game mode."
                .into(),
        }
    }
}

/// The server selector (compass) window.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Gui {
    pub title: String,
    /// Slots used for the first, second, ... server entry.
    pub server_slots: Vec<u32>,
    pub filler: String,
    pub filler_name: String,
}

impl Default for Gui {
    fn default() -> Self {
        Self {
            title: "&8Server Selector".into(),
            server_slots: vec![10, 11, 12, 13, 14, 15, 16, 19, 20, 21, 22, 23, 24, 25],
            filler: "minecraft:black_stained_glass_pane".into(),
            filler_name: "&r".into(),
        }
    }
}

/// Live server status shown in the sidebar.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Sidebar {
    pub enabled: bool,
    /// Shown above the lines.
    pub title: String,
    /// Ticks between sidebar redraws (20 = one second).
    pub refresh_ticks: u64,
    /// Optional fixed line above the server list ("" = none).
    pub header: String,
    /// Optional fixed line below the server list ("" = none).
    pub footer: String,
    /// One sidebar line per server.
    /// Placeholders: {name} {players} {max} {host} {port} {total} {online}
    pub line: String,
    /// Used instead of `line` when the backend does not answer.
    pub offline_line: String,
}

impl Default for Sidebar {
    fn default() -> Self {
        Self {
            enabled: true,
            title: "&6&lNetwork".into(),
            refresh_ticks: 20,
            header: "&7Players online: &f{total}".into(),
            footer: String::new(),
            line: "&a{name} &f{players}/{max}".into(),
            offline_line: "&8{name} &cOffline".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Network {
    /// Address players see, e.g. "play.example.com".
    pub proxy_address: String,
    /// TCP timeout for the server list ping, in milliseconds.
    pub ping_timeout_ms: u64,
    /// How often cached server statuses are refreshed.
    pub refresh_seconds: u64,
    /// How a selector click moves the player:
    /// - `"proxy"`: send a BungeeCord `Connect` plugin message, the Velocity proxy
    ///   switches the player.
    /// - `"transfer"`: send the client straight to `host:port`.
    pub switch_mode: String,
}

impl Default for Network {
    fn default() -> Self {
        Self {
            proxy_address: "play.example.com".into(),
            ping_timeout_ms: 500,
            refresh_seconds: 10,
            switch_mode: "proxy".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct About {
    /// Shown as the header above the about text.
    pub title: String,
    /// One entry per line of the about page.
    pub lines: Vec<String>,
}

impl Default for About {
    fn default() -> Self {
        Self {
            title: "About the server".into(),
            lines: vec![
                "&6&lWelcome!".into(),
                "".into(),
                "&7This is the lobby of our network.".into(),
                "&7Use the &bcompass &7to pick a game mode.".into(),
                "&7Check the &epaper &7for live server info.".into(),
            ],
        }
    }
}

/// Hotbar items. `slot` is the raw inventory index: 0-8 map to hotbar 1-9,
/// so slot 2 is the third hotbar key and slot 4 is the fifth.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Items {
    pub selector: ItemEntry,
    pub info: ItemEntry,
}

impl Default for Items {
    fn default() -> Self {
        Self {
            selector: ItemEntry {
                slot: 3,
                material: "minecraft:compass".into(),
                name: "&b&lServer Selector".into(),
                lore: vec!["&7Right-click to open".into()],
            },
            info: ItemEntry {
                slot: 5,
                material: "minecraft:paper".into(),
                name: "&e&lAbout Me".into(),
                lore: vec!["&7Right-click to read about the server".into()],
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemEntry {
    pub slot: u8,
    pub material: String,
    pub name: String,
    pub lore: Vec<String>,
}

impl Default for ItemEntry {
    fn default() -> Self {
        Self {
            slot: 0,
            material: "minecraft:stone".into(),
            name: "&fItem".into(),
            lore: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerEntry {
    pub name: String,
    pub host: String,
    pub port: u16,
    /// Name of this server as configured in Velocity (used in `"proxy"` switch mode).
    /// Falls back to `name` when empty.
    pub proxy_name: String,
    pub material: String,
    pub lore: Vec<String>,
}

impl Default for ServerEntry {
    fn default() -> Self {
        Self {
            name: "Server".into(),
            host: "127.0.0.1".into(),
            port: 25565,
            proxy_name: String::new(),
            material: "minecraft:stone".into(),
            lore: Vec::new(),
        }
    }
}

impl Config {
    /// Loads `config.toml` from the plugin data folder, writing defaults on first run.
    pub fn load_or_create(folder: &str) -> Result<Self, String> {
        let path = Path::new(folder).join(FILE_NAME);

        if !path.exists() {
            let config = Config::default();
            let serialized = toml::to_string_pretty(&config)
                .map_err(|err| format!("could not serialize default config: {err}"))?;
            std::fs::write(&path, serialized)
                .map_err(|err| format!("could not write {}: {err}", path.display()))?;
            return Ok(config);
        }

        let raw = std::fs::read_to_string(&path)
            .map_err(|err| format!("could not read {}: {err}", path.display()))?;
        toml::from_str(&raw).map_err(|err| format!("could not parse {}: {err}", path.display()))
    }

    pub fn save(&self, folder: &str) -> Result<(), String> {
        let path = Path::new(folder).join(FILE_NAME);
        let serialized =
            toml::to_string_pretty(self).map_err(|err| format!("could not serialize: {err}"))?;
        std::fs::write(&path, serialized)
            .map_err(|err| format!("could not write {}: {err}", path.display()))
    }
}
