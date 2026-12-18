//! Hub-Core — lobby plugin for the Pumpkin server.
//!
//! * `/sethub` stores the lobby spawn; joined players are teleported there.
//! * Two locked hotbar items: a compass (server selector) and paper (about page).
//! * The selector is a 9x3 window; the sidebar shows live counts from real
//!   server-list pings against every backend.

mod config;
mod status;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use config::{Config, ItemEntry, ServerEntry};
use status::Status;

use pumpkin_plugin_api::command::{Command, CommandError, CommandSender, ConsumedArgs};
use pumpkin_plugin_api::events::block::{BlockBreakEvent, BlockDamageEvent};
use pumpkin_plugin_api::events::inventory::InventoryDragEvent;
use pumpkin_plugin_api::events::player::{
    InventoryClickEvent, InventoryCloseEvent, PlayerDropItemEvent, PlayerInteractEntityEvent,
    PlayerInteractEvent, PlayerJoinEvent, PlayerLeaveEvent, PlayerRespawnEvent,
    PlayerTeleportEvent,
};
use pumpkin_plugin_api::events_wit::EventPriority;
use pumpkin_plugin_api::gui::Gui;
use pumpkin_plugin_api::permission::{Permission, PermissionDefault, PermissionLevel};
use pumpkin_plugin_api::permissions;
use pumpkin_plugin_api::scheduler;
use pumpkin_plugin_api::text::TextComponent;
use pumpkin_plugin_api::wit::pumpkin::plugin::common::NamedColor;
use pumpkin_plugin_api::wit::pumpkin::plugin::data_components::DataComponent;
use pumpkin_plugin_api::wit::pumpkin::plugin::java_packets;
use pumpkin_plugin_api::wit::pumpkin::plugin::scoreboard::{DisplaySlot, NumberFormat, RenderType};
use pumpkin_plugin_api::{
    Context, EventHandler, ItemStack, Player, Plugin, PluginMetadata, Screen, Server,
    register_plugin,
};

const GUI_SCREEN: Screen = Screen::Generic9x3;
const GUI_SIZE: u32 = 27;
/// One right-click arrives as two events (air + block); ignore anything closer.
const USE_COOLDOWN_TICKS: u64 = 6;
const SIDEBAR_OBJECTIVE: &str = "hubcore_status";

/// A player, keyed by the two halves of their UUID: no string is built per click.
type Key = (u64, u64);

fn key_of(player: &Player) -> Key {
    let id = player.get_id();
    (id.high, id.low)
}

static CONFIG: Mutex<Option<Arc<Config>>> = Mutex::new(None);
static DATA_FOLDER: Mutex<String> = Mutex::new(String::new());
static STATUS_CACHE: Mutex<Vec<Status>> = Mutex::new(Vec::new());
/// Players whose window is one of ours.
static OPEN_GUI: LazyLock<Mutex<HashSet<Key>>> = LazyLock::new(Default::default);
/// Tick each window was opened, so the close that opening triggers is ignored.
static OPEN_AT: LazyLock<Mutex<HashMap<Key, u64>>> = LazyLock::new(Default::default);
/// Last tick a lobby item was used, per player.
static LAST_USE: LazyLock<Mutex<HashMap<Key, u64>>> = LazyLock::new(Default::default);
/// Players whose scoreboard already carries our objective this session.
static SIDEBAR_INIT: LazyLock<Mutex<HashSet<Key>>> = LazyLock::new(Default::default);
/// Players that have already produced a join event. A teleport before that is the
/// host's own spawn teleport, which we replace (see `TeleportHandler`).
static JOINED: LazyLock<Mutex<HashSet<Key>>> = LazyLock::new(Default::default);
/// Lines currently on the sidebar, needed to remove exactly those again.
static SIDEBAR_LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());
static TICKS: AtomicU64 = AtomicU64::new(0);
/// Index of the backend whose status the next poll refreshes.
static NEXT_PING: AtomicU64 = AtomicU64::new(0);
/// How many times the icon sweep has run; every fifth pass is a deep one.
static ENFORCE_RUNS: AtomicU64 = AtomicU64::new(0);
/// What the sidebar was last built from, so an unchanged network costs nothing.
static SIDEBAR_SIG: AtomicU64 = AtomicU64::new(0);
/// `hub.name_mode = "lore"`: put the title in the lore instead of the name.
static NAME_AS_LORE: AtomicBool = AtomicBool::new(false);

/// Shared, so a click does not deep-copy the whole config.
fn config() -> Arc<Config> {
    CONFIG
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
        .unwrap_or_else(|| Arc::new(Config::default()))
}

fn store_config(cfg: &Config) {
    NAME_AS_LORE.store(
        cfg.hub.name_mode.trim().eq_ignore_ascii_case("lore"),
        Ordering::Relaxed,
    );
    if let Ok(mut guard) = CONFIG.lock() {
        *guard = Some(Arc::new(cfg.clone()));
    }
}

fn data_folder() -> String {
    DATA_FOLDER
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Text
// ---------------------------------------------------------------------------

/// One coloured run of text.
struct Run {
    text: String,
    color: NamedColor,
    bold: bool,
}

/// Splits `&`/`§` coded text into runs. Colour codes reset bold, `&l` sets it;
/// italic, obfuscated, strike-through and underline are dropped on purpose -
/// lobby text is always upright.
fn parse_codes(input: &str) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut text = String::new();
    let mut color = NamedColor::White;
    let mut bold = false;

    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if !matches!(ch, '&' | '§') {
            text.push(ch);
            continue;
        }
        let Some(code) = chars.peek().copied() else {
            text.push(ch);
            break;
        };
        chars.next();
        let code = code.to_ascii_lowercase();

        if let Some(named) = named_color(code) {
            push_run(&mut runs, &mut text, color, bold);
            color = named;
            bold = false;
        } else if code == 'l' {
            push_run(&mut runs, &mut text, color, bold);
            bold = true;
        } else if code == 'r' {
            push_run(&mut runs, &mut text, color, bold);
            color = NamedColor::White;
            bold = false;
        } else if !matches!(code, 'o' | 'k' | 'm' | 'n') {
            // Not a code after all: keep both characters.
            text.push(ch);
            text.push(code);
        }
    }
    push_run(&mut runs, &mut text, color, bold);
    runs
}

fn push_run(runs: &mut Vec<Run>, text: &mut String, color: NamedColor, bold: bool) {
    if text.is_empty() {
        return;
    }
    runs.push(Run {
        text: std::mem::take(text),
        color,
        bold,
    });
}

/// Builds a component with every run explicitly coloured and non-italic.
fn styled(input: &str) -> TextComponent {
    let mut root = TextComponent::text("").italic(false);
    for run in parse_codes(input) {
        let part = TextComponent::text(run.text.as_str())
            .italic(false)
            .bold(run.bold)
            .color_named(run.color);
        root = root.add_child(part);
    }
    root
}

/// Drops the codes. A backend's display name carries its own colour for the
/// selector icon, and that colour must not leak into the sidebar template.
fn plain(input: &str) -> String {
    parse_codes(input).into_iter().map(|run| run.text).collect()
}

fn named_color(code: char) -> Option<NamedColor> {
    Some(match code {
        '0' => NamedColor::Black,
        '1' => NamedColor::DarkBlue,
        '2' => NamedColor::DarkGreen,
        '3' => NamedColor::DarkAqua,
        '4' => NamedColor::DarkRed,
        '5' => NamedColor::DarkPurple,
        '6' => NamedColor::Gold,
        '7' => NamedColor::Gray,
        '8' => NamedColor::DarkGray,
        '9' => NamedColor::Blue,
        'a' => NamedColor::Green,
        'b' => NamedColor::Aqua,
        'c' => NamedColor::Red,
        'd' => NamedColor::LightPurple,
        'e' => NamedColor::Yellow,
        'f' => NamedColor::White,
        _ => return None,
    })
}

/// `&a` -> `§a`, the form the scoreboard renders with colour.
fn section(input: &str) -> String {
    input.replace('&', "§")
}

// ---------------------------------------------------------------------------
// Per-player state
// ---------------------------------------------------------------------------

fn mark_open(player: &Player) {
    let key = key_of(player);
    if let Ok(mut guard) = OPEN_GUI.lock() {
        guard.insert(key);
    }
    // Opening a window closes the previous one, which fires a close event right
    // after this call; the timestamp keeps that event from clearing the marker.
    if let Ok(mut guard) = OPEN_AT.lock() {
        guard.insert(key, TICKS.load(Ordering::Relaxed));
    }
}

fn just_opened(player: &Player) -> bool {
    let key = key_of(player);
    let now = TICKS.load(Ordering::Relaxed);
    OPEN_AT
        .lock()
        .ok()
        .and_then(|guard| guard.get(&key).copied())
        .is_some_and(|at| now.saturating_sub(at) < 5)
}

fn is_window_open(player: &Player) -> bool {
    let key = key_of(player);
    OPEN_GUI
        .lock()
        .map(|guard| guard.contains(&key))
        .unwrap_or(false)
}

fn unmark_open(player: &Player) {
    let key = key_of(player);
    if let Ok(mut guard) = OPEN_GUI.lock() {
        guard.remove(&key);
    }
    if let Ok(mut guard) = OPEN_AT.lock() {
        guard.remove(&key);
    }
}

/// True when the same click already fired within the cooldown.
fn is_repeat(player: &Player) -> bool {
    let key = key_of(player);
    let now = TICKS.load(Ordering::Relaxed);
    let Ok(mut guard) = LAST_USE.lock() else {
        return false;
    };

    match guard.get_mut(&key) {
        Some(last) => {
            if now.saturating_sub(*last) < USE_COOLDOWN_TICKS {
                return true;
            }
            *last = now;
        }
        None => {
            guard.insert(key, now);
            // A long session would otherwise keep an entry per visitor forever.
            if guard.len() > 512 {
                guard.retain(|_, at| now.saturating_sub(*at) < 60 * 60 * 20);
            }
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Items
// ---------------------------------------------------------------------------

fn stack_from(material: &str, name: &str, lore: &[String]) -> ItemStack {
    let stack = ItemStack::new(material, 1);
    let as_lore = NAME_AS_LORE.load(Ordering::Relaxed);

    let mut lines = Vec::with_capacity(lore.len() + 1);
    if as_lore && !name.trim().is_empty() {
        lines.push(styled(name));
    }
    lines.extend(lore.iter().map(|line| styled(line)));
    // Lore first: setting it rebuilds the component map on this build.
    stack.set_lore(lines);

    if as_lore {
        // The server drops the style of a custom name, so the title only
        // survives as a lore line.
        return stack;
    }

    // Colour codes stay inside the text: the client renders them even when the
    // server drops every style field, and the leading reset clears the implicit
    // italic that a custom name otherwise carries.
    let coded = format!("§r{}", name.replace('&', "§"));
    let component = TextComponent::text(coded.as_str()).italic(false);
    let json = component.to_json();
    stack.set_custom_name(Some(component));
    stack.set_component(DataComponent::CustomName, json.as_bytes());
    stack
}

fn stack_for(entry: &ItemEntry, extra_lore: &[String]) -> ItemStack {
    let mut lore = entry.lore.clone();
    lore.extend(extra_lore.iter().cloned());
    stack_from(&entry.material, &entry.name, &lore)
}

fn give_lobby_items(player: &Player, cfg: &Config) {
    for entry in [&cfg.items.selector, &cfg.items.info] {
        player.set_inventory_item(entry.slot, Some(stack_for(entry, &[])));
    }
}

fn holds(player: &Player, slot: u8, material: &str) -> bool {
    player
        .get_inventory_item(slot)
        .map(|stack| stack.get_registry_key() == material)
        .unwrap_or(false)
}

/// Safety net: put the icons back, and delete copies a missed event let slip.
///
/// The hotbar is checked every time, the rest of the inventory only on a `deep`
/// pass: each slot read crosses into the server, so 36 reads per player per
/// second is a lot of noise for something that almost never happens.
fn enforce_lobby_items(server: &Server, cfg: &Config, deep: bool) {
    let selector = cfg.items.selector.slot;
    let info = cfg.items.info.slot;
    let selector_mat = &cfg.items.selector.material;
    let info_mat = &cfg.items.info.material;
    let last_slot = if deep { 36 } else { 9 };

    for player in server.get_all_players() {
        for slot in 0..last_slot {
            if slot == selector || slot == info {
                continue;
            }
            let stray = player
                .get_inventory_item(slot)
                .map(|stack| {
                    let key = stack.get_registry_key();
                    key == *selector_mat || key == *info_mat
                })
                .unwrap_or(false);
            if stray {
                player.set_inventory_item(slot, None);
            }
        }

        for entry in [&cfg.items.selector, &cfg.items.info] {
            if !holds(&player, entry.slot, &entry.material) {
                player.set_inventory_item(entry.slot, Some(stack_for(entry, &[])));
            }
        }
    }
}

fn is_lobby_item(stack: &ItemStack, cfg: &Config) -> bool {
    let key = stack.get_registry_key();
    key == cfg.items.selector.material || key == cfg.items.info.material
}

// ---------------------------------------------------------------------------
// Status polling
// ---------------------------------------------------------------------------

/// Pings one backend per call, round-robin, so no single tick waits for the
/// whole list.
fn poll_one(cfg: &Config) {
    let Some(index) = (!cfg.servers.is_empty())
        .then(|| NEXT_PING.fetch_add(1, Ordering::Relaxed) as usize % cfg.servers.len())
    else {
        return;
    };
    let server = &cfg.servers[index];
    let fresh = status::ping(&server.host, server.port, cfg.network.ping_timeout_ms);

    if let Ok(mut guard) = STATUS_CACHE.lock() {
        if guard.len() != cfg.servers.len() {
            guard.resize(cfg.servers.len(), Status::Offline);
        }
        guard[index] = fresh;
    }
}

fn statuses() -> Vec<Status> {
    STATUS_CACHE
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Windows
// ---------------------------------------------------------------------------

/// Closes the player's own inventory. Window 0 is that window; the API has no
/// dedicated close call, so the packet is sent directly.
fn close_own_inventory(player: &Player) {
    let Some(java) = player.as_java() else {
        return;
    };
    java.send_packet(&java_packets::ClientboundPacket::CCloseContainer(
        java_packets::CCloseContainer { sync_id: 0 },
    ));
}

fn open_selector(player: &Player, cfg: &Config) {
    let gui = Gui::new(GUI_SCREEN, styled(&cfg.gui.title));
    for slot in 0..GUI_SIZE {
        gui.set_item(slot, stack_from(&cfg.gui.filler, &cfg.gui.filler_name, &[]));
    }

    let statuses = statuses();
    for (index, server) in cfg.servers.iter().enumerate() {
        let Some(slot) = cfg
            .gui
            .server_slots
            .get(index)
            .filter(|slot| **slot < GUI_SIZE)
        else {
            continue;
        };

        let status = statuses.get(index).cloned().unwrap_or(Status::Offline);
        let mut lore = server.lore.clone();
        lore.push(String::new());
        if status.is_online() {
            lore.push(format!(
                "&7Players: &f{}/{}",
                status.players(),
                status.max()
            ));
        } else {
            lore.push("&cOffline".to_string());
        }

        gui.set_item(
            *slot,
            stack_from(&server.material, &format!("&b&l{}", server.name), &lore),
        );
    }

    mark_open(player);
    player.open_gui(gui);
    player.send_system_message(styled(&cfg.messages.selector_opened), true);
}

fn send_about(player: &Player, cfg: &Config) {
    player.send_system_message(styled(&format!("&6&l{}", cfg.about.title)), false);
    for line in &cfg.about.lines {
        player.send_system_message(styled(line), false);
    }
}

/// Runs whichever lobby item is held. False when the held slot is not one.
fn activate(player: &Player, cfg: &Config) -> bool {
    let selected = player.get_inventory().get_selected_slot();
    if selected == cfg.items.selector.slot {
        open_selector(player, cfg);
        true
    } else if selected == cfg.items.info.slot {
        send_about(player, cfg);
        true
    } else {
        false
    }
}

// ---------------------------------------------------------------------------
// Sidebar
// ---------------------------------------------------------------------------

/// Builds the rows. `local` is the population of this lobby, which `[[servers]]`
/// does not contain: without it `{total}` would be 0 while players are standing here.
fn sidebar_lines(cfg: &Config, statuses: &[Status], local: u32) -> Vec<String> {
    let total: u32 = local
        + cfg
            .servers
            .iter()
            .enumerate()
            .map(|(index, _)| {
                statuses
                    .get(index)
                    .cloned()
                    .unwrap_or(Status::Offline)
                    .players()
            })
            .sum::<u32>();
    let online = cfg
        .servers
        .iter()
        .enumerate()
        .filter(|(index, _)| {
            statuses
                .get(*index)
                .cloned()
                .unwrap_or(Status::Offline)
                .is_online()
        })
        .count();

    let mut lines = Vec::with_capacity(cfg.servers.len() + 2);
    let mut push = |text: &str| {
        // `\n` inside a template starts a new row, which is how a blank spacer
        // is written.
        for part in text.replace("\\n", "\n").split('\n') {
            lines.push(section(part));
        }
    };
    let totals = |text: &str| {
        text.replace("{total}", &total.to_string())
            .replace("{online}", &online.to_string())
    };

    if !cfg.sidebar.header.trim().is_empty() {
        push(&totals(&cfg.sidebar.header));
    }

    for (index, server) in cfg.servers.iter().enumerate() {
        let status = statuses.get(index).cloned().unwrap_or(Status::Offline);
        let template = if status.is_online() {
            &cfg.sidebar.line
        } else {
            &cfg.sidebar.offline_line
        };

        let name = plain(&server.name);
        let text = template
            .replace("{name}", &name)
            .replace("{server}", &name)
            .replace("{players}", &status.players().to_string())
            .replace("{max}", &status.max().to_string())
            .replace("{host}", &server.host)
            .replace("{port}", &server.port.to_string())
            .replace("{total}", &total.to_string())
            .replace("{online}", &online.to_string());
        push(&text);
    }

    if !cfg.sidebar.footer.trim().is_empty() {
        push(&totals(&cfg.sidebar.footer));
    }

    sidebar_entries(&lines)
}

/// Scoreboard entries are keyed by their text, so identical lines - blank
/// spacers in particular - would collapse into one row. Trailing reset codes are
/// invisible and make each holder unique.
fn sidebar_entries(lines: &[String]) -> Vec<String> {
    let mut entries: Vec<String> = Vec::with_capacity(lines.len());

    for line in lines {
        let mut entry = if line.trim().is_empty() {
            String::new()
        } else {
            line.clone()
        };
        while entries.iter().any(|existing| existing == &entry) {
            entry.push_str("§r");
        }
        entries.push(entry);
    }

    entries
}

fn sidebar_cache() -> Vec<String> {
    SIDEBAR_LINES
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default()
}

fn store_sidebar_lines(lines: Vec<String>) {
    if let Ok(mut guard) = SIDEBAR_LINES.lock() {
        *guard = lines;
    }
}

fn sidebar_forget(player: &Player) {
    let key = key_of(player);
    if let Ok(mut guard) = SIDEBAR_INIT.lock() {
        guard.remove(&key);
    }
}

/// Creates the objective once per session, then draws the current lines.
fn init_sidebar(player: &Player, cfg: &Config, local: u32) {
    if !cfg.sidebar.enabled {
        return;
    }
    let Some(java) = player.as_java() else {
        return;
    };

    let key = key_of(player);
    let known = SIDEBAR_INIT
        .lock()
        .map(|guard| guard.contains(&key))
        .unwrap_or(true);

    if !known {
        let board = java.get_scoreboard();
        board.add_objective(
            SIDEBAR_OBJECTIVE,
            styled(&cfg.sidebar.title),
            RenderType::Integer,
            Some(NumberFormat::Blank),
        );
        board.set_display_slot(DisplaySlot::Sidebar, SIDEBAR_OBJECTIVE);
        if let Ok(mut guard) = SIDEBAR_INIT.lock() {
            guard.insert(key);
        }
    }

    let statuses = statuses();
    let lines = sidebar_lines(cfg, &statuses, local);
    let old = sidebar_cache();
    draw_sidebar(player, &lines, &old);
    store_sidebar_lines(lines);
}

/// Draws `lines`, removing `old` first: a row whose text changed (a count went
/// up) is a different score holder and would otherwise stay behind.
fn draw_sidebar(player: &Player, lines: &[String], old: &[String]) {
    let Some(java) = player.as_java() else {
        return;
    };
    let board = java.get_scoreboard();

    for entry in old {
        board.remove_score(entry, SIDEBAR_OBJECTIVE);
    }
    let total = lines.len() as i32;
    for (index, line) in lines.iter().enumerate() {
        board.update_score(line, SIDEBAR_OBJECTIVE, total - index as i32, None);
    }
}

/// FNV over everything the rows are built from. Unchanged input means the
/// templates do not need to be rendered at all.
fn signature(local: u32, statuses: &[Status], cfg: &Config) -> u64 {
    fn mix(hash: &mut u64, value: u64) {
        *hash ^= value;
        *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }

    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    mix(&mut hash, local as u64);
    mix(&mut hash, cfg.servers.len() as u64);
    for status in statuses {
        match status {
            Status::Online { players, max } => {
                mix(&mut hash, 1);
                mix(&mut hash, *players as u64);
                mix(&mut hash, *max as u64);
            }
            Status::Offline => mix(&mut hash, 0),
        }
    }
    hash
}

/// Redraws for everyone, but only when something actually changed.
fn refresh_sidebar(server: &Server, cfg: &Config, force: bool) {
    if !cfg.sidebar.enabled {
        return;
    }
    let players = server.get_all_players();
    let local = players.len() as u32;
    let statuses = statuses();
    let sig = signature(local, &statuses, cfg);

    if !force && sig == SIDEBAR_SIG.load(Ordering::Relaxed) {
        return;
    }

    let lines = sidebar_lines(cfg, &statuses, local);
    let old = sidebar_cache();
    for player in players {
        draw_sidebar(&player, &lines, &old);
    }
    store_sidebar_lines(lines);
    SIDEBAR_SIG.store(sig, Ordering::Relaxed);
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

fn mark_joined(player: &Player) {
    if let Ok(mut guard) = JOINED.lock() {
        guard.insert(key_of(player));
    }
}

fn unmark_joined(player: &Player) {
    if let Ok(mut guard) = JOINED.lock() {
        guard.remove(&key_of(player));
    }
}

fn is_joined(player: &Player) -> bool {
    JOINED
        .lock()
        .map(|guard| guard.contains(&key_of(player)))
        .unwrap_or(true)
}

/// Pumpkin 0.2.2 (the latest build for MC 26.3) kicks a player with "Wrong teleport
/// id" when a teleport confirm arrives for any id other than the newest pending one.
/// On join the host sends its own teleport to the world spawn; our hub teleport a few
/// ticks later replaces the pending id, and a first-join client confirms the spawn
/// teleport only after its terrain finished loading, so the mismatch kicks it.
/// Cancel the host's join teleport instead: the delayed task in `JoinHandler` then
/// sends the only position packet, and the client's confirm always matches.
/// Upstream fixed the host side in PR #3466, which shipped after 0.2.2.
struct TeleportHandler;

impl EventHandler<PlayerTeleportEvent> for TeleportHandler {
    fn handle(
        &self,
        _server: Server,
        mut event: pumpkin_plugin_api::events_wit::PlayerTeleportEventData,
    ) -> pumpkin_plugin_api::events_wit::PlayerTeleportEventData {
        if !is_joined(&event.player) {
            event.cancelled = true;
        }
        event
    }
}

struct JoinHandler;

impl EventHandler<PlayerJoinEvent> for JoinHandler {
    fn handle(
        &self,
        _server: Server,
        event: pumpkin_plugin_api::events_wit::PlayerJoinEventData,
    ) -> pumpkin_plugin_api::events_wit::PlayerJoinEventData {
        let cfg = config();
        let player = &event.player;

        // A player kicked with a window open leaves a stale marker behind.
        unmark_open(player);
        sidebar_forget(player);
        mark_joined(player);

        if cfg.hub.clear_inventory {
            player.get_inventory().clear_main();
        }
        give_lobby_items(player, &cfg);

        let id = player.get_id();
        let delay = cfg.hub.teleport_delay_ticks.max(1);
        scheduler::schedule_delayed_task(delay, move |server| {
            let cfg = config();
            let Some(player) = server.get_player_by_uuid(id) else {
                return;
            };

            teleport_to_hub(&player, &server, &cfg);

            // Sent here rather than in the join event: chat pushed while the
            // client is still loading is dropped.
            if !cfg.messages.welcome.is_empty() {
                let welcome = cfg.messages.welcome.replace("{player}", &player.get_name());
                player.send_system_message(styled(&welcome), false);
            }

            // The scoreboard handle only exists once the player is in a world.
            let local = server.get_all_players().len() as u32;
            init_sidebar(&player, &cfg, local);
            // Everyone else's `{total}` just changed too.
            refresh_sidebar(&server, &cfg, true);
        });

        event
    }
}

struct LeaveHandler;

impl EventHandler<PlayerLeaveEvent> for LeaveHandler {
    fn handle(
        &self,
        server: Server,
        event: pumpkin_plugin_api::events_wit::PlayerLeaveEventData,
    ) -> pumpkin_plugin_api::events_wit::PlayerLeaveEventData {
        sidebar_forget(&event.player);
        unmark_joined(&event.player);
        // `{total}` includes this lobby, so everyone else's row must drop.
        refresh_sidebar(&server, &config(), true);
        event
    }
}

struct InteractHandler;

impl EventHandler<PlayerInteractEvent> for InteractHandler {
    fn handle(
        &self,
        _server: Server,
        mut event: pumpkin_plugin_api::events_wit::PlayerInteractEventData,
    ) -> pumpkin_plugin_api::events_wit::PlayerInteractEventData {
        let cfg = config();
        let player = &event.player;

        // Every action counts: this build does not raise the block variants
        // reliably, so whatever reaches us is treated as a click.
        let selected = player.get_inventory().get_selected_slot();
        if selected != cfg.items.selector.slot && selected != cfg.items.info.slot {
            return event;
        }

        event.cancelled = true;
        if is_repeat(player) {
            return event;
        }
        activate(player, &cfg);
        event
    }
}

struct BlockDamageHandler;

impl EventHandler<BlockDamageEvent> for BlockDamageHandler {
    fn handle(
        &self,
        _server: Server,
        mut event: pumpkin_plugin_api::events_wit::BlockDamageEventData,
    ) -> pumpkin_plugin_api::events_wit::BlockDamageEventData {
        let cfg = config();
        let player = &event.player;

        if activate_on_click(player, &cfg) {
            event.cancelled = true;
        }
        event
    }
}

/// Creative and instant-break players skip the damage phase and go straight to a
/// break, so the break event is the only click they report.
struct BlockBreakHandler;

impl EventHandler<BlockBreakEvent> for BlockBreakHandler {
    fn handle(
        &self,
        _server: Server,
        mut event: pumpkin_plugin_api::events_wit::BlockBreakEventData,
    ) -> pumpkin_plugin_api::events_wit::BlockBreakEventData {
        let cfg = config();

        if let Some(player) = event.player.as_ref() {
            if activate_on_click(player, &cfg) {
                event.cancelled = true;
            }
        }
        event
    }
}

/// Shared by the two block events: throttle, then run the held icon.
fn activate_on_click(player: &Player, cfg: &Config) -> bool {
    let selected = player.get_inventory().get_selected_slot();
    if selected != cfg.items.selector.slot && selected != cfg.items.info.slot {
        return false;
    }
    if !is_repeat(player) {
        activate(player, cfg);
    }
    true
}

struct EntityInteractHandler;

impl EventHandler<PlayerInteractEntityEvent> for EntityInteractHandler {
    fn handle(
        &self,
        _server: Server,
        mut event: pumpkin_plugin_api::events_wit::PlayerInteractEntityEventData,
    ) -> pumpkin_plugin_api::events_wit::PlayerInteractEntityEventData {
        let cfg = config();
        if activate_on_click(&event.player, &cfg) {
            event.cancelled = true;
        }
        event
    }
}

struct InventoryClickHandler;

impl EventHandler<InventoryClickEvent> for InventoryClickHandler {
    fn handle(
        &self,
        _server: Server,
        mut event: pumpkin_plugin_api::events_wit::InventoryClickEventData,
    ) -> pumpkin_plugin_api::events_wit::InventoryClickEventData {
        let cfg = config();
        let player = &event.player;

        // A clicked slot maps to a hotbar index by its number alone: 36-44 is the
        // hotbar of the player's own inventory, 54-62 the one of a 9x3 window.
        // Slot ranges keep working even when server and client disagree about
        // which window is open.
        let hotbar = match event.slot {
            36..=44 => Some((event.slot - 36) as u8),
            54..=62 => Some((event.slot - 54) as u8),
            _ => None,
        };

        if let Some(index) = hotbar
            .filter(|index| *index == cfg.items.selector.slot || *index == cfg.items.info.slot)
        {
            event.cancelled = true;
            if is_repeat(player) {
                return event;
            }

            if index == cfg.items.selector.slot {
                open_selector(player, &cfg);
            } else {
                send_about(player, &cfg);
                // Only close the player's own inventory. Forcing one of our own
                // windows shut leaves the server thinking the container is still
                // open, and every later click is dropped.
                if event.window_type.is_none() {
                    close_own_inventory(player);
                    unmark_open(player);
                }
            }
            return event;
        }

        // Freeze the player's own inventory: every way of moving an icon starts
        // with a click here.
        if event.window_type.is_none() {
            event.cancelled = true;
            return event;
        }

        let carries_lobby_item = event
            .clicked_item
            .as_ref()
            .map(|stack| is_lobby_item(stack, &cfg))
            .unwrap_or(false)
            || event
                .cursor
                .as_ref()
                .map(|stack| is_lobby_item(stack, &cfg))
                .unwrap_or(false);
        if carries_lobby_item {
            event.cancelled = true;
            return event;
        }

        if !is_window_open(player) {
            return event;
        }

        // Swallow every click in the selector so icons cannot be taken out.
        event.cancelled = true;

        let Some(slot) = u32::try_from(event.slot)
            .ok()
            .filter(|slot| *slot < GUI_SIZE)
        else {
            return event;
        };
        let Some(index) = cfg.gui.server_slots.iter().position(|entry| *entry == slot) else {
            return event;
        };
        if let Some(target) = cfg.servers.get(index) {
            player.send_system_message(
                styled(&cfg.messages.connecting.replace("{server}", &target.name)),
                false,
            );
            switch_server(player, &cfg, target);
        }
        event
    }
}

struct InventoryDropHandler;

impl EventHandler<PlayerDropItemEvent> for InventoryDropHandler {
    fn handle(
        &self,
        _server: Server,
        mut event: pumpkin_plugin_api::events_wit::PlayerDropItemEventData,
    ) -> pumpkin_plugin_api::events_wit::PlayerDropItemEventData {
        // A lobby has nothing worth dropping.
        event.cancelled = true;
        event
    }
}

struct InventoryDragHandler;

impl EventHandler<InventoryDragEvent> for InventoryDragHandler {
    fn handle(
        &self,
        _server: Server,
        mut event: pumpkin_plugin_api::events_wit::InventoryDragEventData,
    ) -> pumpkin_plugin_api::events_wit::InventoryDragEventData {
        // The event does not say which slots, so every drag is refused.
        event.cancelled = true;
        event
    }
}

struct InventoryCloseHandler;

impl EventHandler<InventoryCloseEvent> for InventoryCloseHandler {
    fn handle(
        &self,
        _server: Server,
        event: pumpkin_plugin_api::events_wit::InventoryCloseEventData,
    ) -> pumpkin_plugin_api::events_wit::InventoryCloseEventData {
        if !just_opened(&event.player) {
            unmark_open(&event.player);
        }
        event
    }
}

struct RespawnHandler;

impl EventHandler<PlayerRespawnEvent> for RespawnHandler {
    fn handle(
        &self,
        _server: Server,
        mut event: pumpkin_plugin_api::events_wit::PlayerRespawnEventData,
    ) -> pumpkin_plugin_api::events_wit::PlayerRespawnEventData {
        let cfg = config();
        let world_name = event.respawned_world.get_name();
        let in_hub_world = world_name == cfg.hub.world
            || (cfg.hub.world == "world" && world_name == "minecraft:overworld");

        if in_hub_world {
            event.position = (cfg.hub.x, cfg.hub.y, cfg.hub.z);
            event.yaw = cfg.hub.yaw;
            event.pitch = cfg.hub.pitch;
        }

        give_lobby_items(&event.player, &cfg);
        event
    }
}

// ---------------------------------------------------------------------------
// Server switching
// ---------------------------------------------------------------------------

fn bungee_connect_payload(server_name: &str) -> Vec<u8> {
    let mut data = Vec::with_capacity(2 * (2 + server_name.len()));
    for part in ["Connect", server_name] {
        data.extend_from_slice(&(part.len() as u16).to_be_bytes());
        data.extend_from_slice(part.as_bytes());
    }
    data
}

fn switch_server(player: &Player, cfg: &Config, target: &ServerEntry) {
    if cfg.network.switch_mode.eq_ignore_ascii_case("transfer") {
        player.transfer(&target.host, target.port);
        return;
    }

    let proxy_name = if target.proxy_name.is_empty() {
        &target.name
    } else {
        &target.proxy_name
    };

    match player.as_java() {
        Some(java) => {
            java.send_custom_payload("bungeecord:main", &bungee_connect_payload(proxy_name))
        }
        None => player.transfer(&target.host, target.port),
    }
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

fn teleport_to_hub(player: &Player, server: &Server, cfg: &Config) {
    let Some(world) = server
        .get_world_by_name(&cfg.hub.world)
        .or_else(|| server.get_world_by_name("minecraft:overworld"))
        .or_else(|| server.get_all_worlds().into_iter().next())
    else {
        return;
    };

    let position = (cfg.hub.x, cfg.hub.y, cfg.hub.z);
    player.teleport(position, Some(cfg.hub.yaw), Some(cfg.hub.pitch), world);
}

/// Permission nodes can be unreliable on early builds, so op level also passes.
fn is_staff(sender: &CommandSender, server: &Server, node: &str) -> bool {
    sender.has_permission(server, node)
        || matches!(
            sender.permission_level(),
            pumpkin_plugin_api::command_wit::PermissionLevel::Two
                | pumpkin_plugin_api::command_wit::PermissionLevel::Three
                | pumpkin_plugin_api::command_wit::PermissionLevel::Four
        )
}

struct SetHubCommand;

impl pumpkin_plugin_api::commands::CommandHandler for SetHubCommand {
    fn handle(
        &self,
        sender: CommandSender,
        server: Server,
        _args: ConsumedArgs,
    ) -> Result<i32, CommandError> {
        let mut cfg = (*config()).clone();

        if !is_staff(&sender, &server, "hub-core:command.sethub") {
            sender.send_message(styled(&cfg.messages.no_permission));
            return Ok(0);
        }
        let Some(player) = sender.as_player() else {
            sender.send_message(styled(&cfg.messages.player_only));
            return Ok(0);
        };

        let (x, y, z) = player.get_position();
        let world_name = player.get_world().get_name();
        cfg.hub.world.clone_from(&world_name);
        cfg.hub.x = x;
        cfg.hub.y = y;
        cfg.hub.z = z;
        cfg.hub.yaw = player.get_yaw();
        cfg.hub.pitch = player.get_pitch();

        if let Err(err) = cfg.save(&data_folder()) {
            sender.send_message(styled(&format!("&cCould not save config: {err}")));
            return Ok(0);
        }
        store_config(&cfg);

        let message = cfg
            .messages
            .spawn_set
            .replace("{x}", &format!("{x:.2}"))
            .replace("{y}", &format!("{y:.2}"))
            .replace("{z}", &format!("{z:.2}"))
            .replace("{world}", &world_name);
        sender.send_message(styled(&message));
        Ok(1)
    }
}

struct ReloadCommand;

impl pumpkin_plugin_api::commands::CommandHandler for ReloadCommand {
    fn handle(
        &self,
        sender: CommandSender,
        server: Server,
        _args: ConsumedArgs,
    ) -> Result<i32, CommandError> {
        if !is_staff(&sender, &server, "hub-core:command.reload") {
            sender.send_message(styled(&config().messages.no_permission));
            return Ok(0);
        }

        match Config::load_or_create(&data_folder()) {
            Ok(cfg) => {
                store_config(&cfg);
                if let Ok(mut guard) = STATUS_CACHE.lock() {
                    guard.clear();
                    guard.resize(cfg.servers.len(), Status::Offline);
                }
                refresh_sidebar(&server, &cfg, true);
                sender.send_message(styled(&cfg.messages.config_reloaded));
                Ok(1)
            }
            Err(err) => {
                sender.send_message(styled(&format!("&cReload failed: {err}")));
                Ok(0)
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Plugin
// ---------------------------------------------------------------------------

struct HubCore;

impl Plugin for HubCore {
    fn new() -> Self {
        HubCore
    }

    fn metadata(&self) -> PluginMetadata {
        PluginMetadata {
            name: "hub-core".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            authors: vec!["hong".into()],
            description: "Lobby spawn, locked lobby items, server selector and live server info."
                .into(),
            dependencies: Vec::new(),
            permissions: vec![
                permissions::FS_READ_DATA.into(),
                permissions::FS_WRITE_DATA.into(),
                permissions::NETWORK_TCP.into(),
                permissions::NETWORK_DNS.into(),
            ],
        }
    }

    fn on_load(&self, context: Context) -> Result<(), String> {
        let folder = context.get_data_folder();
        if let Ok(mut guard) = DATA_FOLDER.lock() {
            *guard = folder.clone();
        }

        let cfg = Config::load_or_create(&folder)?;
        store_config(&cfg);
        if let Ok(mut guard) = STATUS_CACHE.lock() {
            guard.resize(cfg.servers.len(), Status::Offline);
        }

        for (node, description, default) in [
            (
                "hub-core:command.sethub",
                "Set the hub spawn to your position",
                PermissionDefault::Op(PermissionLevel::Two),
            ),
            (
                "hub-core:command.reload",
                "Reload the Hub-Core config",
                PermissionDefault::Op(PermissionLevel::Two),
            ),
        ] {
            let _ = context.register_permission(&Permission {
                node: node.to_string(),
                description: description.to_string(),
                default,
                children: Vec::new(),
            });
        }

        context
            .register_event_handler(JoinHandler, EventPriority::Normal, true)
            .map_err(|err| format!("join handler: {err}"))?;
        context
            .register_event_handler(LeaveHandler, EventPriority::Normal, true)
            .map_err(|err| format!("leave handler: {err}"))?;
        context
            .register_event_handler(TeleportHandler, EventPriority::Normal, true)
            .map_err(|err| format!("teleport handler: {err}"))?;
        context
            .register_event_handler(InteractHandler, EventPriority::Normal, true)
            .map_err(|err| format!("interact handler: {err}"))?;
        context
            .register_event_handler(BlockDamageHandler, EventPriority::Normal, true)
            .map_err(|err| format!("block damage handler: {err}"))?;
        context
            .register_event_handler(BlockBreakHandler, EventPriority::Normal, true)
            .map_err(|err| format!("block break handler: {err}"))?;
        context
            .register_event_handler(EntityInteractHandler, EventPriority::Normal, true)
            .map_err(|err| format!("entity handler: {err}"))?;
        context
            .register_event_handler(InventoryClickHandler, EventPriority::Normal, true)
            .map_err(|err| format!("click handler: {err}"))?;
        context
            .register_event_handler(InventoryDropHandler, EventPriority::Normal, true)
            .map_err(|err| format!("drop handler: {err}"))?;
        context
            .register_event_handler(InventoryDragHandler, EventPriority::Normal, true)
            .map_err(|err| format!("drag handler: {err}"))?;
        context
            .register_event_handler(InventoryCloseHandler, EventPriority::Normal, true)
            .map_err(|err| format!("close handler: {err}"))?;
        context
            .register_event_handler(RespawnHandler, EventPriority::Normal, true)
            .map_err(|err| format!("respawn handler: {err}"))?;

        // Each name is registered as its own command: two names on one command
        // left the whole node out of the dispatcher.
        let sethub = Command::new(
            &["sethub".to_string()],
            "Set the lobby spawn to your position",
        )
        .execute(SetHubCommand);
        context.register_command(sethub, "hub-core:command.sethub");

        let reload = Command::new(&["hubreload".to_string()], "Reload the Hub-Core config")
            .execute(ReloadCommand);
        context.register_command(reload, "hub-core:command.reload");

        // Tick counter for click de-duplication.
        scheduler::schedule_repeating_task(1, 1, |_server| {
            TICKS.fetch_add(1, Ordering::Relaxed);
        });

        // One backend per run, so no tick ever waits for the whole list.
        poll_one(&cfg);
        let servers = cfg.servers.len().max(1) as u64;
        let period = (cfg.network.refresh_seconds.max(5) * 20 / servers).clamp(5, 400);
        scheduler::schedule_repeating_task(period, period, |server| {
            let cfg = config();
            poll_one(&cfg);
            refresh_sidebar(&server, &cfg, false);
        });

        // Re-assert the icons: some inventory actions reach no event at all. The
        // hotbar every second, the whole inventory every fifth run.
        scheduler::schedule_repeating_task(20, 20, |server| {
            let cfg = config();
            let deep = ENFORCE_RUNS.fetch_add(1, Ordering::Relaxed) % 5 == 0;
            enforce_lobby_items(&server, &cfg, deep);
        });

        // Players already online when the plugin loads (/hubreload).
        let players = context.get_server().get_all_players();
        let local = players.len() as u32;
        for player in players {
            mark_joined(&player);
            init_sidebar(&player, &cfg, local);
        }

        tracing::info!(
            "Hub-Core loaded: {} servers, selector slot {}, info slot {}",
            cfg.servers.len(),
            cfg.items.selector.slot,
            cfg.items.info.slot
        );
        Ok(())
    }

    fn on_unload(&self, _context: Context) -> Result<(), String> {
        Ok(())
    }

    fn handle_ipc_message(&self, _channel: String, _data: Vec<u8>) -> Result<Vec<u8>, String> {
        Ok(Vec::new())
    }
}

register_plugin!(HubCore);
