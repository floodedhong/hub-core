# Notes: what is still broken, and what optimizing taught us

Everything below is written down so the next version — or the next person — does not spend another week rediscovering it. The short version: most of the open items are host-side limits, not bugs in this repository.

## Not fixed

### 1. Item titles always render italic

`set_custom_name` stores the text, but the style attached to it (colour, bold, italic) does not survive the trip through the host ABI to the client. Colour and bold can be smuggled inside the string as `&` codes; italic cannot, because it is a style flag, not a character.

| Attempt | Result |
| --- | --- |
| `TextComponent` with `italic: false` | Style dropped, name still italic |
| `§r` prefix inside the legacy string | Resets colour, leaves italic |
| JSON style on the custom name | Dropped with the rest of the style |
| `item-name` data component | Name disappears entirely |
| `name_mode = "lore"` | Upright, but the item falls back to its vanilla name |

`legacy_text` (default) keeps the coloured title and accepts the italic. `lore` is the upright compromise.

### 2. Left click on a block does nothing in adventure mode

The lobby runs in adventure mode, where there is no block damage and no block break. Four paths were tried:

- `PlayerInteractEvent` — the block variant never fires for a locked item;
- `BlockDamageEvent` — never fires in adventure mode;
- `BlockBreakEvent` — same;
- `PacketReceivedEvent` — the packet arrives, but empty.

The debug log proved the last one: `packet id=13 len=0` — the body is not decoded, so the variant is `unknown` and there is nothing to read.

Two attempts to work around that made things worse:

- Matching on `packet_id == 13` caught scheduled-timer packets too. The selector window reopened every tick and `ESC` could not keep it closed.
- Returning the undecoded packet to the host crashed the server: `generated_packets.rs:1114`, `TryFromIntError(NegOverflow)` — the unknown variant index is `-1`, and converting it to `u8` panics inside `tokio-rt-worker`.

The listener was removed in 1.19 and has not come back. Right click works in every mode; the vanilla swing animation still plays on left click even though the action never arrives.

### 3. Never force-close your own window

Broadcasting `c-close-container` for a plugin-made GUI desyncs the server's container state. The window disappears, but the items stop responding until the player relogs. `close_window` was reduced to window id 0 and is only used where the client is already closing.

### 4. Not every inventory action raises an event

Some drag and hotbar-swap paths reach no handler at all. The fix is not an event — it is the repeating `enforce_lobby_items` task, which re-asserts both icons every second and does a full-inventory sweep every fifth run. Treat that task as part of the item lock, not as a leftover.

### 5. The API is pinned on purpose

`pumpkin-plugin-api = "=0.2.1+26.3-26.51"` is deliberate. `0.3.0+26.4-26.70` moved the whole API to async; `on_load`, the event handlers and the scheduler callbacks would all have to be rewritten. The version metadata also does not mean what it looks like: the crate is `0.2.1`, its WIT ABI is `pumpkin:plugin@0.1.0`, and that is the number the Pumpkin Market shows. `0.3.0` ships ABI `0.2.0`.

### 6. Two registration rules that fail silently

- Permission nodes must start with the plugin's metadata name, `hub-core:`. A node written as `hubcore:` is accepted and then dropped, and the command answers "Unknown command".
- Two names on one `Command::new(&[...])` left the node out of the dispatcher entirely. Each alias needs its own `Command::new`.

### 7. `{total}` counts only what answered

The sidebar total is the lobby's own players plus the online count of every backend that replied to its ping. A backend that is down contributes zero, and a backend whose `host`/`port` is wrong looks identical to an empty one.

## Host bugs worked around

### "Wrong teleport id" on every first join (Pumpkin 0.2.2)

On Pumpkin 0.2.2 the host tracks a single pending teleport per player. A confirm that arrives with any id other than the newest pending one kicks the player with `Wrong teleport id`. The join flow sends a teleport to the world spawn *before* `PlayerJoinEvent`; the plugin's delayed hub teleport a few ticks later replaced that pending id, and a first-join client confirmed the spawn teleport only after loading terrain — too late, so it was kicked.

2.2.1 cancels the host's join teleport in a `PlayerTeleportEvent` handler (any teleport from a player that has not produced a `PlayerJoinEvent` yet) and lets the existing delayed task send the only position packet. Every player's confirm then matches. Upstream fixed the host side in PR #3466, which shipped after 0.2.2; removing this workaround requires moving to the async API / ABI 0.2.0.

## What optimizing taught us

The 2.0.0 rewrite took `lib.rs` from 1581 to 1280 lines and the wasm from 957 KB to 881 KB. 2.2.0 then made the plugin faster and slightly *bigger*: 1321 lines, 884.6 KB. That is the main lesson — bytes are not the metric, work per tick is.

**What paid off**

- **Key per-player state by UUID halves.** `HashMap<(u64, u64), _>` instead of `Vec<(String, u64)>` removes a `String` clone on every join, leave and click.
- **Skip the sidebar when nothing changed.** An FNV signature over the rendered lines, compared before touching the scoreboard, removes the packet storm on a quiet server. Scoreboard traffic costs far more than the render.
- **Clone the line list once per draw**, not once per line.
- **Back off the enforcement sweep.** Hotbar every 20 ticks, full inventory every fifth run. Correctness is kept by the events; the task is only the safety net.
- **Parse the status reply on `&[u8]`**, without building a `String` for every field.
- **One tick counter for both repeating tasks** instead of two schedulers.
- **Release profile**: `opt-level = "z"`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, `strip = true`. This is the single biggest size win and costs nothing at runtime.

**What did not pay off**

- `as_inventory()` — traps and kills the plugin.
- The `item-name` data component — silently discards the name.
- Matching packets by numeric id — collides with the scheduler's own traffic and, in the worst case, crashes the host.
- Chasing wasm bytes after the profile above: the remaining size is serde/toml plus the API surface, and cutting it further means cutting features.

**Rule of thumb**: profile in packets per second and allocations per tick first; look at the wasm size last. A plugin that is 5 KB larger but sends one scoreboard update instead of twenty is the better plugin.

## Checking a build

`scripts/wasm-report.ps1` prints the size, SHA-256 and the WIT ABI versions found inside a built wasm, so the number the Market shows can be confirmed locally before uploading.