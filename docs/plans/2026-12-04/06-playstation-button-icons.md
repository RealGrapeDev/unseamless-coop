# 06 - PlayStation (DualShock 4 / DualSense) button icons, chosen in the game's own "Device for On-Screen Prompts" setting

Date: 2026-12-04. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root. All addresses
are 2.7.2.0 virtual addresses (image base 0x140000000); code always uses `base + offset`.
Nothing in this spec was built or run. Evidence is labelled **live** (a session log), **static**
(read in the repo code, in the 2.7.2.0 listing, or as bytes of the 2.7.2.0 image, read only),
**web** (public copies of game text and layout files) or **inferred**.

## Goal

- A player with a PlayStation pad sees PlayStation button pictures (cross, circle, L1, R2, the
  touchpad for Back, ...) in the button prompts the game builds, instead of Xbox ones.
- The choice is made where players expect it: the game's own options row "Device for On-Screen
  Prompts" gets two more entries, "DualShock 4" and "DualSense", next to "Game Pad" and "Keyboard
  and Mouse". The choice is remembered per PC.
- No artwork and no game file is shipped: the pictures are the game's own, already in every PC
  install. Nothing is written to the game folder; the game's saved setting stays one of its own
  two values.
- If the options-row hooks cannot be installed, a key in the mod's config file chooses the style.
- The same build answers, in one run and from the log alone, whether the PC menus also contain
  the PS4/PS5 controller pictures (the second stage, which is not built now).

## What is true today

How a prompt becomes a picture
- static: a prompt's button is turned into a picture NAME by one small function, `0x140D13DF0`
  `(text repository, id) -> wide string` (message categories 0xD1, 0x179, 0x1DD). It has one
  caller, the call at `0x1407641A3` inside `0x140764130`, and that function has two callers
  (the calls at `0x1407527D9`, inside `0x140752790`, and `0x1407FC8D4`). A third "reference" at
  `0x140763CB8` in the study notes is a scanner false hit (it is a stack-slot `lea`).
- static: the returned pointer is stored as-is (`0x140676BC6`) in a temporary and the text is
  copied into an `<img src='img://NAME' ...>` tag; nothing keeps or frees the pointer. Both callers
  then ask the layout repository (`[0x143D895A0]`, name map at `+0x98`) for the picture's size, on
  the same thread, within the same function: `0x140752790` through `0x140D675A0`, the other path
  through `0x140D677A0`.
- static: `0x140D675A0(repository, out: *mut [i32; 4], name: *const u16)` zeroes `out`, builds a
  temporary string with the game's own allocator, does one map find and writes
  `{0, 0, width, height}` when the name exists. A missing name leaves zeros, and both callers then
  fall back to a tag without sizes. The game's own "found" test is `out[2] - out[0] > 0`.
- web (public dump of the PC name table; public copies of the PC key-guide layout from 2022 to
  March 2024): pad buttons are ids 2001..2021 with names `KG_R_R` ... `KG_Start`; the layout lists
  21 `KG_PS4_*` and 21 `KG_PS5_*` names beside them, in the same texture; the PlayStation sets have
  `TP` (touchpad) and no `Back`. Whether the installed 2.7.2.0 layout still lists all 42 is not
  known until the first run (see "One-run proof").
- static: the layout file path is built around `0x140D7A72A`: the `Hi/` folder is added when a
  byte of the resource-group entry is set. There is no display-mode or resolution test there (the
  value returned by the call just before is discarded).
- static: the mod already hooks four sibling text getters of the same shape (`session_items.rs`,
  `hook_closure_retn`, returning its own static wide strings). No existing hook touches any site
  used here.

The options row
- static: the row is built once per opening of the options page by `0x14095D9F0`: the list
  builder `0x140955E60` makes a two-item list (value 0 "Game Pad", value 1 "Keyboard and Mouse"),
  the row adder `0x140949C30` allocates a controller (0x978 bytes, vtable `0x142B175E8`,
  constructor `0x14094CDE0`) and hands its own last argument on as the constructor's last
  argument; the page builder passes `false` there (`0x14095E3A9`). Nothing writes another
  vtable over the controller's after its constructor (the row adder only stores the pointer).
- static: controller fields: `+0x8B8` pointer to the setting byte (`CSPcKeyConfig+4`), `+0x8C0`
  default byte, `+0x8C8` embedded list (vtable `0x142B16B88`), `+0xF0` the view, `+0xE8` the
  on-change function object (null, or an object whose vtable slot `+0x10` is the call).
- static: the list is: vtable, two inline items of 0x48 bytes at `+0x08` and `+0x50`, item count
  at `+0xA0`. Its vtable has exactly six slots: destructor `0x1409536C0`, count `0x140967390`,
  and four identical "item at index" functions (`0x14094ED60`, `0x14094ED80`, `0x140953CD0`,
  `0x140953CB0`). In the base class, slot `+0x10` forwards to `+0x28` and slot `+0x18` forwards to
  `+0x20`. An item is: `+0` vtable `0x142B16B30`, `+8` value byte, `+0x10` text pointer (used
  directly when not null), `+0x18` an owned string (its capacity word is at item `+0x38`: 7
  when empty, and an empty one is never freed).
- static: everything that touches the controller's list after it is built, in full:
  - the constructor: copies the items (not virtual), then calls "find by value" `0x140963E90`
    (at `0x14094D182`), and only then hands the list to the view (`0x14094D1AF`, function
    `0x14094B6C0`), which asks the count through the vtable ONCE, there, tells the grid that
    number and selects the index find returned. The view keeps the count; it is not asked again;
  - `0x140963E90(controller, *value) -> index`: loops over count and slot `+0x20`; the first item
    whose value byte equals `*value`, else 0;
  - the view's two drawing callbacks (`0x140962AA0`, `0x140951B40`): count and slot `+0x18`, then
    the item's own draw (`0x140959140`, which reads the text pointer);
  - the selection callback `0x140962A20(object, _, *index)`: slot `+0x28`, writes the item's
    value to the setting byte when it differs, and only then runs the on-change function;
  - the per-frame update `0x140959300`: slot `+0x28` for the shown index; when that item's value
    differs from the setting byte it calls find and re-selects;
  - "restore default" `0x140959000`: writes the default byte, calls find, selects;
  - the controller's destructor `0x14094E520`: calls the list's destructor body `0x14094E050`
    directly (not through the vtable); that body first writes the base vtable back, then destroys
    the inline items by the stored count at `+0xA0`.
- static: the setting byte is saved with the game's key configuration; a value other than 0 or 1
  gives empty bindings. It must stay 0 or 1.

Config and delivery
- static: `Config::from_toml_str` fails the whole file on any type error; `config::load` then
  returns `Config::default()`, whose co-op password is empty, and `app.rs` closes the game with
  the "password is too short" box.
- static: `release pack` copies the owner's `run\unseamless-coop\unseamless_coop.toml` into every
  first install (`release.rs`), and the launcher merges `[settings.set]` into a friend's TOML.
  Launcher updates never replace other files under `unseamless-coop\`.
- static: both shipped configs set `[debug] overlay = false`: `notify` toasts are not drawn. Only
  `coop_messages::show` reaches a player, and only when `gameplay.solo_rules` installed it.
- static: live switches are read from their file only by `solo_rules::tick` (when
  `gameplay.solo_rules` is on); without it every switch stays at its default.
- static: `solo_rules.rs` in the working tree: `enum Live` ends with `GuestWorldDrawing`;
  `LIVE_NAMES` and `LIVE_ON` have 90 entries; `LIVE_FILE_STAMP` is `"[defaults 2026-12-04c]"`;
  `live(which)` is one relaxed atomic load.
- static: `coop_messages::show(text: &str)` returns nothing today (specs 01 and 05 of this batch
  make it return whether the game's queue took the text). live: the longest text ever logged as
  shown on the message line is 60 ASCII characters; nothing longer was ever tried.
- static: `scripts/port/check-source.cjs` keeps ONE map of constant names for all source files
  (the file read last wins). `FIND_OFFSET` (`session_items.rs`), `COUNT_OFFSET`
  (`flag_sync/handins.rs`) and `SHOW_OFFSET` (`coop_messages.rs`) exist with other addresses: a
  second constant of the same name makes one of the two byte guards be compared with the
  other's address. The tool reads a `*_RVAS` list as offsets from the image base, one plain hex
  literal per entry.

The controller pictures (stage 2, not built)
- static: `CS::KeyConfigDialog` (constructor `0x14093E8E0`, mode byte = third argument) and
  `CS::PadSettingDialog` (constructor `0x1409692E0`) look up per-platform picture nodes by name
  (`SelectKey/PS4`, `SelectKey/PS5`, `Help/PS4`, `Help/PS5`; `PS4`, `PS5`, `XboxOne`,
  `Scarlette`) and hide them through `0x140734640(node, false)` on every opening, without testing
  that the node exists.
- static: `0x140734640` asks the node for its value and jumps to `0x140D87970` only when the
  value's type field (`[value+0x20] & 0x8F`) is 2 or more; a node that does not exist has type 0
  and nothing happens. `0x140D87970` is reached from nowhere else. Because it is reached by a
  jump, the return address on its stack is the dialog constructor's. Type 10 is a display object.

## Decisions

Critic problems
1. **A wrong `pad_glyphs` value closes the game: accepted.** Checked in `config.rs` (both crates)
   and `app.rs`: real. The key is now text, read by a deserializer that accepts ANY TOML value
   (string, number, bool, list, table) and can never fail the file. Unknown text means Xbox, a
   config warning, and one message on the game's message line. Test
   `a_bad_pad_glyphs_value_keeps_the_rest_of_the_config`.
2. **Sidecar against config key: accepted, and widened.** The stale-sidecar case is real. The
   style is resolved after the hooks are installed: the sidecar counts only while the menu
   entries are active, otherwise the config key alone decides, and one log line names the source.
   The critic's fix missed one path: the entries can also go inactive later through a live
   switch. The style is resolved again whenever that state changes.
3. **Two layout sets / permanent "found" cache: the cache part accepted, the second run
   rejected.** The cache is gone: every substitution is checked against the live layout at the
   moment it is used, on the thread that is about to do the same lookup, so a reloaded or
   different layout can never produce a blank picture. A null repository pointer skips the
   lookup. The "run it under each menu set" remedy is rejected: the listing shows no display-mode
   switch at the path builder, and a missing name is now harmless and reports itself on every PC
   (a `layout check` line in that PC's own log, the Xbox picture for that button, one line on the
   player's screen).
4. **The owner's `pad_glyphs` travels to friends: accepted.** `release pack` removes
   `input.pad_glyphs` from the copied config and from `[settings.set]`, and says so.

The menu-entry report (checked here against the listing and the image; it had no critic)
5. **Its "shadow items" for find are dropped.** The report made slot `+0x20` return fake items
   with altered value bytes so that the game's own find loop lands on the saved style. Slot
   `+0x18` (drawing) is the same family as `+0x20` in the base class, and a fake value byte is one
   wrong reader away from being written to the saved setting. Instead all four item slots return
   real items whose value is 0 or 1, and the find hook answers the one ambiguous question itself
   (value 0 -> the index of the current style). The saved byte can only ever be 0 or 1.
6. **The selection hook could act on a vanilla row.** Without the list swap, picking "Game Pad"
   would have reset a style chosen in the config file. Both hooks now act only on a controller
   whose list carries our table.
7. **Half an install.** The selection hook is placed first and is inert without the find hook;
   the find hook is placed only when everything else succeeded.
8. **Destructor path: holds.** The embedded list is destroyed by a direct call that rewrites the
   vtable first and frees only the two inline items by the stored count. Our table, our two items
   and our strings are never freed, copied or written by the game. Slot 0 of our table is still
   the game's destructor.
9. **Built more than once, re-entrancy, threads: holds by construction.** One immutable table and
   two immutable items serve every controller; the table's functions read nothing but their
   arguments; hook bodies use atomics only and take no lock.
10. **The on-change call.** The report called whatever function the object held. The call is now
    made only when that function is the one read in the image (`0x140962F40`), from the same place
    and thread where the game makes the same call.
11. **A constructor path without find exists** (last argument true): such a row is never swapped
    and stays vanilla. The page builder passes false; pinned by bytes.
12. **Restore default** keeps the player's pad style (find(0) answers the style's index); only
    the game's own byte goes back to its default.

The design's own claims
13. **"One line per style: 21 of 21 names found" could not be true** with a lazy cache (only
    names already asked for would be counted). A census of all 21 standard and 21 style names
    runs inside the glyph hook on first use, so the line is complete in one run and also checks
    our own name table against the installed layout.
14. **Install place.** The design said "beside the other `install(base)` calls"; those run only
    when `gameplay.solo_rules` is on. This feature installs from `app.rs` directly and has its own
    tick outside the co-op module gate.
15. **Sidecar written by a worker thread: changed** to the game-thread tick (ten bytes, once per
    pick), with a read-back so persistence is proven in the same run.
16. **Stage 2 probe.** The design's probe would have looked the nodes up itself, which means
    building and destroying the game's node handles. Replaced by a probe that only reads: it
    watches the game's own hide calls arrive at `0x140D87970` and recognises them by return
    address. A node that exists arrives; a node that does not exist never does.
17. Re-verified and unchanged: every guard pattern below was read from the 2.7.2.0 image; the
    glyph hook's moved bytes are five register/stack instructions with no relative code; the size
    lookup's signature; the single caller.

Checked against the working tree before implementation (2026-12-04)
18. **Three constant names collided with existing ones** (`FIND_*`, `COUNT_*`, `SHOW_*`; see
    "What is true today"): `check-source.cjs` would have failed, or passed a guard against the
    wrong address. Renamed to `ROW_FIND_*`, `LIST_COUNT_*`, `NODE_SHOW_*` (with
    `NODE_SHOW_INNER_*` and `NODE_SHOW_TAIL_*`). Every raw number in the first draft's tables and
    object layout now has a named constant, and the `*_RVAS` lists are written as offsets.
19. **The list is swapped only inside the constructor's find call.** The first draft swapped on
    any find call. The view is told the count once, in the constructor (static, `0x14094B6C0`);
    a list swapped later (a switch turned on while the page is open) would answer index 2 or 3
    to a grid that holds two rows. H1 now swaps only when its return address is the
    constructor's call site, which is before the view exists for that row.
20. **Two caller addresses were one byte off** (`0x1407527DA`, `0x1407FC8D5`): corrected to the
    call instructions `0x1407527D9` and `0x1407FC8D4`. Not used by any guard.
21. **The three on-screen messages were up to 104 characters; the longest ever shown on the
    message line is 60** (live). They are now 60 or fewer, built by one pure function with a
    test; the log lines carry the detail.
22. **H2 could have run the game's function twice** if its own code panicked after the original
    had run (one `catch_unwind` around everything, with "on failure call the original"). The
    callback is now three parts: before (contained), the original exactly once, after
    (contained).
23. **State the first draft used but never declared** (the census key and masks, the message
    state, the probe counters, how our table reaches `list_item`) is declared in C1 to C5.
24. **A KeyConfigDialog mode other than 0 or 1** (the constructor then runs none of the probed
    calls) had no log line; added.
25. **The census could run on every call.** While a layout held no key pictures (not loaded
    yet, or another layout) the first draft looked up all 42 names each time a pad name was
    asked for. It now looks up the one name the game asked for first and stops there.
26. **`cmd_pack` details**: `friend_settings` is not `mut` today; the friend's copied config is
    rewritten only when the key was really there. Specs 03 and 05 also edit `cmd_pack`, at other
    places (the gate after the binaries are read; the stamp and label); no overlap.
27. **Evidence of this pass** (static, the listing and the repo only; the image was not read
    again): every code guard below agrees with the listing's instructions, their addresses and,
    for the call and jump guards, their relative targets; the node names and `KG_` agree with
    the string dump. Not checked again: the data words (the vtable and callback-table slots,
    the type record before the list vtable, whether the three `VTABLE` constants are named
    classes). They are install checks that fail safe, and `check-source.cjs` reports each one.

Owner defaults used: entries named "DualShock 4" and "DualSense"; Back shows the touchpad
picture; the config key is the fallback.

## Changes

### A. New file `crates/unseamless-core/src/pad_glyphs.rs` (pure, host-tested), and `pub mod pad_glyphs;` in `lib.rs`

The `pub mod` line goes between `pub mod pad;` and `pub mod palette;` (the list is alphabetical).
The file uses `std` only.

```rust
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PadStyle { #[default] Xbox = 0, DualShock4 = 1, DualSense = 2 }
```
- `PadStyle::from_u8(u8) -> PadStyle` (anything but 1 or 2 is Xbox), `as_u8`.
- `key()`: `"xbox" | "dualshock4" | "dualsense"` (config file, sidecar, logs).
- `label()`: `"Game Pad" | "DualShock 4" | "DualSense"` (log and message text).
- `parse(text) -> Option<PadStyle>`: trim, ASCII lower-case, drop spaces, `-` and `_`; then
  `"" | "xbox" | "gamepad" | "xinput"` -> Xbox; `"dualshock4" | "dualshock" | "ds4" | "ps4"` ->
  DualShock4; `"dualsense" | "ds5" | "ps5"` -> DualSense; anything else `None`.
- `menu_index()`: Xbox 0, DualShock4 2, DualSense 3. `from_menu_index(i32) -> Option<PadStyle>`:
  0, 2, 3 as above; 1 (Keyboard and Mouse) and everything else `None`.
- `pub const MENU_COUNT: i32 = 4;`
- `menu_label(index: i32) -> &'static str`: 0 `"Game Pad"`, 1 `"Keyboard and Mouse"`,
  2 `"DualShock 4"`, 3 `"DualSense"`, anything else `"?"` (log text only).
- `pub const PAD_SUFFIXES: [&str; 21] = ["R_R","R_D","R_U","R_L","L_U","L_D","L_L","L_R","L_UD",
  "L_LR","L_UDLR","L1","R1","L2","R2","L3","R3","LS","RS","Back","Start"];`
- `pad_index(name: &str) -> Option<usize>`: `Some(i)` exactly when `name == "KG_" + PAD_SUFFIXES[i]`
  (case-sensitive). `KG_Key_*`, `KG_Mouse_*`, `KG_PS5_R_R`, `KG_R_R ` give `None`.
- `generic_name(i) -> String` = `"KG_" + suffix`.
- `ps_name(style, i) -> Option<String>`: Xbox `None`; else `"KG_PS4_"` or `"KG_PS5_"` + suffix,
  with index 19 (Back) using `"TP"`.
- `find_answer(value: u8, style: PadStyle) -> Option<i32>`: `Some(style.menu_index())` when
  `value == 0`, else `None` (the game's own loop finds value 1 at index 1).
- `struct Pick { pub style: Option<PadStyle>, pub game_value: u8, pub game_changes: bool }` and
  `pick(index: i32, before: u8, current: PadStyle) -> Pick`: `style` = `from_menu_index(index)`
  when it differs from `current`, else `None`; `game_value` = 1 for index 1, else 0;
  `game_changes` = `before != game_value`.
- `enum Source { Menu, Config }` and
  `resolve(menu_active: bool, sidecar: Option<&str>, config_text: &str) -> (PadStyle, Source, bool)`
  (the bool: the config text was unknown): menu active and `sidecar.and_then(parse)` is `Some(s)`
  -> `(s, Menu, false)`; otherwise
  `(parse(config_text).unwrap_or(Xbox), Config, parse(config_text).is_none())`.
- `census_line(style, standard: u32, styled: u32) -> String` (bit i = name i found):
  `layout check (dualsense): standard 21 of 21, dualsense 21 of 21`; followed, when a styled name
  is missing whose standard name was found, by `; missing: KG_PS5_TP, KG_PS5_L_UDLR`; and, when a
  standard name is missing, by `; not in the layout: KG_L_UDLR`.
- `missing_message(style: PadStyle, all: bool) -> String`: `all` ->
  `"<Label> button pictures not found. Standard ones shown."`, else
  `"Some <Label> button pictures not found."` (`<Label>` = `style.label()`).
- `pub const BAD_CONFIG_MESSAGE: &str = "pad_glyphs in unseamless_coop.toml is not a known pad style.";`
- `pub const MESSAGE_MAX: usize = 60;` (the longest text proven on the game's message line;
  the three texts above are 59, 43 and 60 characters at most).

### B. `crates/unseamless-core/src/config.rs`

- New section, added to `Config` as `pub input: Input` (after `nameplates`):
  ```rust
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  #[serde(default)]
  pub struct Input {
      /// Button pictures for a pad: "xbox", "dualshock4" or "dualsense". Used when the game's own
      /// options row cannot offer the PlayStation entries, and before the first pick there.
      /// Machine-local: never part of SharedSettings, never pushed by a release.
      #[serde(deserialize_with = "any_as_text")]
      pub pad_glyphs: String,
  }
  impl Default for Input { fn default() -> Self { Self { pad_glyphs: "xbox".into() } } }
  ```
- `fn any_as_text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error>`: a visitor
  driven by `deserialize_any` that never fails for a value: string -> itself; bool, integer, float
  -> its `to_string()`; unit/none -> `""`; a sequence or a map is drained with
  `serde::de::IgnoredAny` and gives `"(list)"` / `"(table)"`.
- `validate()` (new block at the end, before `warnings` is returned; `use
  crate::pad_glyphs::PadStyle;` at the top of the file): when
  `PadStyle::parse(&self.input.pad_glyphs)` is `None`, push
  `ConfigWarning { field: "input.pad_glyphs".into(), message: format!("{shown:?} is not xbox,
  dualshock4 or dualsense; using xbox") }`, where `shown` is the first 32 characters of the text
  (a pasted paragraph must not fill the log). The field itself is left as written (the DLL
  needs to know it was wrong, to tell the player); every reader goes through
  `PadStyle::parse(..).unwrap_or_default()`.
- Not in `SharedSettings` (its `From<&Config>` lists fields one by one; nothing to change), not
  in the settings registry (`settings.rs`; its size test stays at 24).
- Limit, accepted: a file in which `input` itself is not a table (`input = 5`) still fails the
  whole file, as any other mistyped section name does today. The key a player is told to edit
  cannot.

### C. New file `crates/unseamless-coop/src/pad_glyphs.rs`, and `mod pad_glyphs;` in `lib.rs`

`mod pad_glyphs;` goes next to `mod session_items;` in `lib.rs`. Imports as in
`session_items.rs` (`ilhook::x64::{CallbackOption, HookFlags, Registers, hook_closure_jmp_back,
hook_closure_retn}`, `catch_unwind`, atomics, `OnceLock`), plus
`unseamless_core::pad_glyphs as core`.

Source conventions that `scripts/port/check-source.cjs` relies on:
- every address is `const X_OFFSET: usize = 0x1_4xxx_xxxx - 0x1_4000_0000;` (exactly this form);
- every byte guard is `const X_PROLOGUE: [u8; N] = [..];` with the same stem as its `X_OFFSET`
  (also for guards that are not at a function start, and for the one in a data section);
- a constant with `VTABLE` in its name must be the vtable of a named (RTTI) class. If the tool
  reports one of the three below as "not an RTTI vtable", rename that one to `.._TABLE_OFFSET`;
  nothing else changes;
- a list of sites is `const X_RVAS: [usize; N] = [0x93_EBA3, ..];`: offsets from the image base
  (address minus `0x1_4000_0000`), plain hex literals, no comment and no `]` between the
  brackets. The tables below print full addresses; the code holds the offsets;
- constant names are global to the tool. The names below were checked against the working tree
  (none exists in `crates/`); search again before adding another.

Guards are read with `crate::patch::code_matches(site, &X_PROLOGUE)`; single words of the image
or of a game object with a local `peek` (as `session_items.rs` has) or `crate::patch::field`.

#### C1. State

```rust
static STYLE: AtomicU8;            // PadStyle as u8
static GLYPHS_ARMED: AtomicBool;   // the glyph hook is in place
static MENU_ARMED: AtomicBool;     // both row hooks are in place
static PROBE_ARMED: AtomicBool;
static BASE: AtomicUsize;
static CONFIG_TEXT: OnceLock<String>;   // config.input.pad_glyphs as written
static DIRTY: AtomicBool;          // the style changed in the menu: write the sidecar
static MENU_WAS_ACTIVE: AtomicU8;  // 0 unknown, 1 no, 2 yes (edge detection in tick)
static TICKS: AtomicU32;
// the census (C2)
static CENSUS_REPO: AtomicUsize;   // the repository pointer the masks belong to; 0 = no census
static CENSUS_STYLE: AtomicU8;     // the style the masks belong to
static CENSUS_STD: AtomicU32;      // bit i: standard name i is in the layout
static CENSUS_PS: AtomicU32;       // bit i: the style's name i is in the layout
static CENSUS_LINES: AtomicU32;    // `layout check` lines written (at most 8)
static FIRST_USE: [AtomicU32; 2];  // [DualShock 4, DualSense]; bit i: the first-use line was written
static OTHERS: [AtomicU64; 48];    // hashes of other `KG_` names already noted (0 = free slot)
// messages for the player (C5): index 0 bad config text, 1 DualShock 4, 2 DualSense
static MSG: [AtomicU8; 3];         // 0 nothing, 1 pending, 2 pending ("all missing"), 3 done for this run
static MSG_TRIES: [AtomicU8; 3];
// log caps
static FIND_LINES: AtomicU32;      // `menu: find value` lines (at most 40)
static ROW_ODD_LOGGED: AtomicBool; // "not as charted" was written
static ONCHANGE_ODD_LOGGED: AtomicBool;
```
"Forget the census" below means `CENSUS_REPO.store(0)`. All orderings are `Relaxed` (single
words; nothing else is published through them), as in the other modules.
- `pub fn style() -> PadStyle`.
- `fn menu_active() -> bool` =
  `GLYPHS_ARMED && MENU_ARMED && live_pad_glyphs() && live_pad_menu_entries()`.
- `fn sidecar() -> Option<PathBuf>` =
  `crate::logger::active_log_dir()?.parent()?.join("pad-glyphs.txt")` (the folder that already
  holds `live-switches.txt`: the mod's own folder, never the game folder).
- `fn resolve_now(why: &str)`: read the sidecar (no folder or a missing file is `None`; a file
  longer than 64 bytes or whose trimmed text does not parse is `None` plus the "not a style"
  log line, which shows at most 32 characters of it, anything that is not printable ASCII
  replaced by `?`); call `core::resolve(menu_active(), .., CONFIG_TEXT)`; store `STYLE`; forget
  the census (C2); log the style line. When the menu is not active and a sidecar file exists,
  log the "ignored" line. When the source is `Config`, the text was unknown and `GLYPHS_ARMED`:
  `MSG[0].compare_exchange(0, 1)`.

#### C2. G1, the glyph name hook (stage 1)

Constants and install checks. All must hold; otherwise one warn line and nothing of G1, H1 or H2
is installed.

| constant | address | guard bytes |
|---|---|---|
| `NAME_OFFSET` / `NAME_PROLOGUE` | 0x140D13DF0 | `48 89 5C 24 08 57 48 83 EC 20 8B DA 44 8B CA 33 D2 41 B8 D1 00 00 00` |
| `NAME_CALL_OFFSET` / `NAME_CALL_PROLOGUE` | 0x1407641A3 | `E8 48 FC 5A 00` (the only caller) |
| `NAME_STORE_OFFSET` / `NAME_STORE_PROLOGUE` | 0x140676BC6 | `48 89 11` (the pointer is stored as-is) |
| `SIZE_OFFSET` / `SIZE_PROLOGUE` | 0x140D675A0 | `40 55 56 57 41 56 41 57 48 8B EC 48 81 EC 80 00 00 00` |
| `SIZE_USE_OFFSET` / `SIZE_USE_PROLOGUE` | 0x140752827 | `48 8B 0D 72 6D 63 03` (the game loads the repository pointer for its own size lookup; this pins `LAYOUT_REPO_OFFSET`) |
| `KG_TEXT_OFFSET` / `KG_TEXT_PROLOGUE` | 0x142A9A468 | `4B 00 47 00 5F 00 00 00` (UTF-16 "KG_") |
| `LAYOUT_REPO_OFFSET` | 0x143D895A0 | (data; pinned by `SIZE_USE`) |

Hook: ilhook `hook_closure_retn` at `base + NAME_OFFSET`, handle `mem::forget`-ed, exactly the
shape of `session_items.rs` `text_hook`.

Own strings, built once before the hook is placed (`OnceLock`, never freed): NUL-terminated
UTF-16 for the 21 standard names, the 21 `KG_PS4_*` and the 21 `KG_PS5_*` names
(`core::generic_name`, `core::ps_name`).

`fn has(repository: usize, name: *const u16) -> bool`: `let mut out = [0i32; 4];` call
`base + SIZE_OFFSET` as `extern "win64" fn(usize, *mut [i32; 4], *const u16) -> usize`; the answer
is `out[2] - out[0] > 0` (the game's own test).

The callback, in this order:
1. `p = original(rcx, rdx, r8, r9)`. Always first. Everything below is inside `catch_unwind`, and
   any failure returns `p`.
2. Return `p` unless `live_pad_glyphs()`, the style is DualShock4 or DualSense, and
   `p >= 0x10000`. The style is read once, here, and that value is used in every step below.
3. Read the text at `p`: at most 23 UTF-16 units up to the NUL, ASCII only. Longer, not ASCII or
   empty: return `p`.
4. `i = core::pad_index(text)`. `None`: when the text starts with `KG_`, note it once (`OTHERS`,
   below); return `p`.
5. `repository = [base + LAYOUT_REPO_OFFSET]`; below 0x10000: return `p` (no layout yet).
6. Census, only when it is not current (`CENSUS_REPO != repository` or `CENSUS_STYLE != style`):
   - first `has(repository, standard[i])`, the very name the game asked for. False: return `p`
     (the layout is not loaded yet, or is not one that holds key pictures; one lookup, nothing
     stored, nothing logged; this is what keeps the cost at one lookup per call for as long as
     that lasts);
   - then `has()` for the 21 standard names and the 21 names of the style, giving two bit
     masks; store `CENSUS_STD`, `CENSUS_PS`, `CENSUS_STYLE` and, last, `CENSUS_REPO`; log the
     `layout check` line while `CENSUS_LINES` is below 8 (afterwards the census still runs,
     silently); and, when a styled name is missing whose standard name exists,
     `MSG[k].compare_exchange(0, 1)`, or `(0, 2)` when the styled mask is 0 (`k` = 1 for
     DualShock 4, 2 for DualSense).
   Two threads in here at once both count and both store the same values; the worst case is
   the line twice.
7. `ok = has(repository, candidate[style][i])`. When `ok` differs from bit `i` of `CENSUS_PS`
   (the census is current here): forget the census (the layout changed under us; the next call
   counts again).
8. `ok`: log `KG_x -> KG_PSn_x (first use)` once per style and name (`FIRST_USE[k - 1]`,
   `fetch_or` of bit `i`; log when the bit was clear) and return the candidate's pointer. Not
   `ok`: return `p`.

Cost: with a current census, one map lookup of ours per pad prompt name (step 7), next to the
one the game makes for the same prompt (static). inferred: prompt text is built when a prompt
appears or changes, not every frame.

`OTHERS`: 48 `AtomicU64` slots holding 64-bit FNV-1a hashes (of the name's UTF-16 units; a hash
of 0 is stored as 1) of names already noted. Walk the slots: equal hash -> done; slot 0 ->
`compare_exchange(0, hash)`, and on success log `other glyph name left alone: <name>` (so one
run shows that our table missed no pad name). A full table logs nothing more.

Why this cannot hurt: the hook returns either the game's own pointer or a pointer to an immortal
string of ours naming a picture the live layout has just confirmed; the confirming call is the
lookup the game itself makes a few instructions later on the same thread; the returned pointer is
copied into the tag and dropped.

#### C3. H1 and H2, the two extra entries in the options row

Constants and install checks. Installed only when G1 is in place. All must hold; otherwise one
warn line and the row stays as the game made it.

| constant | address | guard bytes or expected value |
|---|---|---|
| `ROW_FIND_OFFSET` / `ROW_FIND_PROLOGUE` | 0x140963E90 | `48 89 5C 24 08 48 89 6C 24 10 48 89 74 24 18 57 48 83 EC 20 48 8D B9 C8 08 00 00` |
| `SELECT_OFFSET` / `SELECT_PROLOGUE` | 0x140962A20 | `40 53 48 83 EC 20 41 8B 10 48 8B D9 48 8B 49 08 48 81 C1 C8 08 00 00 48 8B 01 FF 50 28` |
| `SELECT_WRITE_OFFSET` / `SELECT_WRITE_PROLOGUE` | 0x140962A3D | `0F B6 48 08 48 8B 43 08 48 8B 90 B8 08 00 00 38 0A 74 28 88 0A` (value at item+8; setting pointer at controller+0x8B8; written only when different) |
| `SELECT_CHANGED_OFFSET` / `SELECT_CHANGED_PROLOGUE` | 0x140962A60 | `48 8B 89 E8 00 00 00 48 85 C9 74 12 48 8B 01 48 83 C4 20 5B 48 FF 60 10` (on-change: object at controller+0xE8, called through its slot +0x10) |
| `ONCHANGE_OFFSET` / `ONCHANGE_PROLOGUE` | 0x140962F40 | `48 81 EC 98 00 00 00 48 C7 44 24 20 FE FF FF FF 48 8B 49 08 48 81 C1 20 01 00 00` |
| `UPDATE_USE_OFFSET` / `UPDATE_USE_PROLOGUE` | 0x14095932A | `48 8D 8B C8 08 00 00 8B D0 4C 8B 09 41 FF 51 28 48 8B 8B B8 08 00 00 0F B6 11 38 50 08` (the per-frame update compares the shown item's value with the setting byte) |
| `LIST_COUNT_OFFSET` / `LIST_COUNT_PROLOGUE` | 0x140967390 | `8B 81 A0 00 00 00 C3` |
| `ITEM_AT_OFFSET` / `ITEM_AT_PROLOGUE` | 0x140953CB0 | `4C 8D 41 08 48 63 C2 48 8D 0C C0 49 8B C0 48 F7 D8 83 E0 07 49 03 C0 48 8D 04 C8 C3` |
| `ITEM_TEXT_OFFSET` / `ITEM_TEXT_PROLOGUE` | 0x140959175 | `48 8B 53 10 48 85 D2 75 0E 48 8D 53 20` (a non-null text pointer at item+0x10 is used directly) |
| `CTOR_FIND_OFFSET` / `CTOR_FIND_PROLOGUE` | 0x14094D182 | `E8 09 6D 01 00` (the constructor calls find ...) |
| `CTOR_VIEW_OFFSET` / `CTOR_VIEW_PROLOGUE` | 0x14094D1AF | `E8 0C E5 FF FF` (... before the view first sees the list) |
| `DTOR_LIST_OFFSET` / `DTOR_LIST_PROLOGUE` | 0x14094E551 | `E8 FA FA FF FF` (the list is destroyed by a direct call) |
| `DTOR_COUNT_OFFSET` / `DTOR_COUNT_PROLOGUE` | 0x14094E087 | `49 8B 80 98 00 00 00` (it frees inline items by the stored count) |
| `ROW_FLAG_OFFSET` / `ROW_FLAG_PROLOGUE` | 0x14095E3A9 | `C6 44 24 38 00` (the page passes false: the constructor path with find) |
| `CTRL_VTABLE_OFFSET` | 0x142B175E8 | slots `+0x10` and `+0x18` hold 0x140959300 (the per-frame update) and 0x140959000 (restore default): `CTRL_SLOT_RVAS: [usize; 2]` |
| `LIST_VTABLE_OFFSET` | 0x142B16B88 | the qword before it is `base + LIST_LOCATOR_OFFSET`; six slots 0x1409536C0, 0x140967390, 0x14094ED60, 0x14094ED80, 0x140953CD0, 0x140953CB0: `LIST_SLOT_RVAS: [usize; 6]` |
| `LIST_LOCATOR_OFFSET` | 0x143321C28 | (data: the list class's type record, which the game keeps in the word before the vtable; pinned by the row above) |
| `ITEM_VTABLE_OFFSET` | 0x142B16B30 | three slots 0x1409535F0, 0x140959140, 0x140245CE0: `ITEM_SLOT_RVAS: [usize; 3]` |
| `SELECT_IMPL_TABLE_OFFSET` | 0x142B18498 | slot `+0x10` holds `base + SELECT_OFFSET` (the function we hook is this callback's call slot) |
| `ONCHANGE_IMPL_TABLE_OFFSET` | 0x142B17628 | slot `+0x10` holds `base + ONCHANGE_OFFSET` |

Each "holds" in the table is an install check on the live image (`peek::<usize>(base + table +
slot) == base + rva`), with the same failure path as a byte guard.

Our own objects: `struct Objects { table: [usize; 7], items: [[u64; 9]; 2], labels: [Vec<u16>; 2] }`,
made by `fn build_objects(base: usize) -> &'static Objects` (`Box::leak`; the labels first, then
the items that point at them, then the table) and published in
`static OBJECTS: OnceLock<&'static Objects>` BEFORE either hook is placed. Never freed, never
written again.
- `table` = `[base + LIST_LOCATOR_OFFSET, base + LIST_SLOT_RVAS[0], list_count, list_item,
  list_item, list_item, list_item]` (the function items as `usize`). "Our table" below means
  the address of element 1: `fn our_table() -> usize` (0 while `OBJECTS` is empty).
- `items` (0x48 bytes each): word 0 = `base + ITEM_VTABLE_OFFSET`; word 1 = 0 (value byte 0, the
  game's "pad" value); word 2 = pointer to the UTF-16 label; word 7 = 7 (an empty short string's
  capacity); the rest 0. Labels: `"DualShock 4"` and `"DualSense"`, NUL-terminated.
- `unsafe extern "win64" fn list_count(_list: usize) -> i32 { 4 }` (`core::MENU_COUNT`)
- `unsafe extern "win64" fn list_item(list: usize, index: i32) -> usize`: 1 -> `list + 0x50`
  (the game's "Keyboard and Mouse"); 2 -> the address of `items[0]`; 3 -> the address of
  `items[1]`; anything else, and 2 or 3 while `OBJECTS` is empty -> `list + 0x08` (the game's
  "Game Pad"; never null, also for an index out of range). It reads `OBJECTS` and its two
  arguments, nothing else; no log, no lock, no allocation.

The row then reads: Game Pad, Keyboard and Mouse, DualShock 4, DualSense.

Hooks, in this order: H2 first, then H1. H2 fails: stop, nothing else is placed. H1 fails after
H2 is in: `MENU_ARMED` stays false and H2 never acts (it needs a swapped list, which only H1
makes). Both in: `MENU_ARMED = true`.

**H1**, `hook_closure_retn` at `base + ROW_FIND_OFFSET` (`rcx` controller, `rdx` pointer to a
value byte; the moved bytes are three `mov [rsp+..],reg`). Find has three callers: the
constructor (`CTOR_FIND`), the per-frame update and restore default. Callback (steps 1 to 3
inside `catch_unwind`, giving `Option<i32>`; `None` or a panic: the original, called once, at
the end):
1. `rcx` below 0x10000, or not `[rcx] == base + CTRL_VTABLE_OFFSET`: original (other rows share
   nothing with us).
2. `list = rcx + 0x8C8`. The swap happens only in the constructor's call, which is before the
   view is told the count. When the return address `[regs.rsp]` (read as `coop_messages.rs`
   reads its caller; live: its `caller rva 0x812331` lines name the instruction after the game's
   own call, so in a `hook_closure_retn` callback this word is the return address) is
   `base + CTOR_FIND_OFFSET + 5`, and `[list] == base + LIST_VTABLE_OFFSET`,
   and `menu_active()`: check that the dword at `list + 0xA0` is 2, the qwords at `list + 0x08`
   and `list + 0x50` are `base + ITEM_VTABLE_OFFSET`, and the bytes at `list + 0x10` and
   `list + 0x58` are 0 and 1. All true: write `our_table()` to `[list]` (one word of the
   controller the game is building, on the thread that builds it) and log the `row built`
   line. Any false: log once (`ROW_ODD_LOGGED`)
   `menu: the row's list is not as charted; left as it is`. Either way go on with step 3.
3. When `[list]` is our table (just swapped, or from the constructor earlier, whatever the
   switches say now): `core::find_answer(*rdx, style())`. `Some(i)`: log the `find value` line
   (while `FIND_LINES` is below 40) and return `i` without the original. `None`: original (it
   loops over our four real items and finds value 1 at index 1).
4. Otherwise original.

A row built while the entries were not active (a switch off) keeps the game's list for as long
as that page is open; opening the page again builds a new controller.

**H2**, `hook_closure_retn` at `base + SELECT_OFFSET` (`rcx` callback object, `r8` pointer to the
new index; the moved bytes are five push/sub/mov instructions). The callback has three parts,
so that the game's function runs exactly once whatever happens in ours.

Part A, inside `catch_unwind`, giving `Option<(ctrl, prop, pick, old_style)>` (`None` = not our
row, or a panic):
1. `ctrl = [rcx + 8]`. `rcx` or `ctrl` below 0x10000, `[ctrl] != base + CTRL_VTABLE_OFFSET`,
   `our_table()` is 0, or `[ctrl + 0x8C8] != our_table()`: `None`.
2. `r8` or `prop = [ctrl + 0x8B8]` below 0x10000: `None`. `index = *(r8 as *const i32)`,
   `before = *(prop as *const u8)`, `old_style = style()`,
   `pick = core::pick(index, before, old_style)`.
3. `pick.style` is `Some(s)`: store `STYLE`, set `DIRTY`, forget the census.

Part B, always, once: `ret = original(rcx, rdx, r8, r9)` (the game writes its byte and runs
on-change when the byte changed).

Part C, only when part A gave `Some`, inside `catch_unwind`:
5. Log the `picked` line with `after = *prop` (`<label>` = `core::menu_label(index)`).
6. When step 3 changed the style and `!pick.game_changes` (the game saw no change, e.g. Game Pad
   -> DualSense): `f = [ctrl + 0xE8]`. Null: log `on-change not called (none set)`. Else
   `fnp = [[f] + 0x10]`; when `fnp == base + ONCHANGE_OFFSET`, call it as
   `extern "win64" fn(usize)` with `f` and log `on-change called`; otherwise log once
   (`ONCHANGE_ODD_LOGGED`) `on-change not called (another function)`.

Then return `ret`.

What the game then does with our table in place (static, from "What is true today"): the view
shows four rows drawn from four real items; a pick writes 0 or 1; the per-frame update finds the
shown item's value equal to the byte for all three pad entries, so it never jumps; on destruction
the game rewrites the vtable itself and frees only its own two items.

#### C4. P0, P1, P2: the pad picture probe (log only; stage 2 is not built)

Constants and install checks, independent of G1/H1/H2. Any failure: one warn line, no probe.

| constant | address | guard bytes |
|---|---|---|
| `NODE_SHOW_INNER_OFFSET` / `NODE_SHOW_INNER_PROLOGUE` | 0x140D87970 | `48 89 5C 24 10 48 89 7C 24 18 55 48 8D 6C 24 F0` |
| `NODE_SHOW_OFFSET` / `NODE_SHOW_PROLOGUE` | 0x140734640 | `40 53 48 83 EC 20 48 8B 01 0F B6 DA FF 50 08` |
| `NODE_SHOW_TAIL_OFFSET` / `NODE_SHOW_TAIL_PROLOGUE` | 0x14073464F | `8B 48 20 81 E1 8F 00 00 00 83 F9 02 72 10 0F B6 D3 48 8B C8 48 83 C4 20 5B E9 03 33 65 00` (the type test, then the jump to `NODE_SHOW_INNER`) |
| `KEY_DIALOG_OFFSET` / `KEY_DIALOG_PROLOGUE` | 0x14093E8E0 | `40 55 53 56 57 41 54 41 56 41 57 48 8D AC 24 40 FE FF FF` |
| `PAD_DIALOG_OFFSET` / `PAD_DIALOG_PROLOGUE` | 0x1409692E0 | `48 8B C4 48 89 48 08 57 48 81 EC B0 00 00 00` |

`PROBE_CALL_RVAS: [usize; 12]`: the game's own hide calls, each with the node name it was just
looked up by. In the code the entries are offsets (`0x93_EBA3`, ... `0x96_93DF`), in this order,
with the names in a parallel `const PROBE_NAMES: [&str; 12]`.

| i | call site | node name | role |
|---|---|---|---|
| 0 | 0x14093EBA3 | `SelectKey` | KeyConfigDialog, keyboard mode: control |
| 1 | 0x14093EBE8 | `Help` | KeyConfigDialog, keyboard mode: control |
| 2 | 0x14093EDFA | `SelectKey/Win64` | KeyConfigDialog, pad mode: control |
| 3 | 0x14093EE3F | `SelectKey/PS4` | KeyConfigDialog, pad mode |
| 4 | 0x14093EE84 | `SelectKey/PS5` | KeyConfigDialog, pad mode |
| 5 | 0x14093EF61 | `Help/Win64` | KeyConfigDialog, pad mode: control |
| 6 | 0x14093EFA6 | `Help/PS4` | KeyConfigDialog, pad mode |
| 7 | 0x14093EFEB | `Help/PS5` | KeyConfigDialog, pad mode |
| 8 | 0x140969361 | `PS4` | PadSettingDialog |
| 9 | 0x14096938B | `PS5` | PadSettingDialog |
| 10 | 0x1409693B5 | `XboxOne` | PadSettingDialog |
| 11 | 0x1409693DF | `Scarlette` | PadSettingDialog |

Install check per site (computed; no stored bytes): the byte at the site is `E8` and its target
(`site + 5 + rel32`) is `base + NODE_SHOW_OFFSET`; the 7 bytes at `site - 0x19` (sites 0..7) or
`site - 0x1A` (sites 8..11) are `4C 8D 05 rel32`, and the ASCII text at that target
(`that address + 7 + rel32`), NUL included, equals the node name in the table. This ties each
return address to its node by the image itself.

Probe state:
```rust
static SEEN: AtomicU32;      // bit i: the hide call of site i reached a real node
static OBJECT: AtomicU32;    // bit i: that node was a display object (type 10)
static KEY_BUILT: AtomicU32; static PAD_BUILT: AtomicU32;   // constructor entries so far
static KEY_MODE: AtomicU8;   // the last KeyConfigDialog's mode byte
// tick only
static KEY_SEEN: AtomicU32; static KEY_REPORTED: AtomicU32; static KEY_LINES: AtomicU32;
static PAD_SEEN: AtomicU32; static PAD_REPORTED: AtomicU32; static PAD_LINES: AtomicU32;
```
`KEY_BITS = 0x0FF` (sites 0..7), `PAD_BITS = 0xF00` (sites 8..11).

Hooks, all `hook_closure_jmp_back` (as `session_items.rs` `on_use`). The callbacks read registers
and one stack word and write only our atomics; they never log.
- **P1** at `base + PAD_DIALOG_OFFSET` and **P2** at `base + KEY_DIALOG_OFFSET` (cold: once per
  opening; the moved bytes are mov/push/sub and one `lea` from `rsp`): clear that dialog's bits in
  `SEEN` and `OBJECT` (`fetch_and(!KEY_BITS)` / `fetch_and(!PAD_BITS)`), add 1 to `PAD_BUILT` /
  `KEY_BUILT`; P2 also stores the mode in `KEY_MODE` (low byte of `r8`; 0 = pad, 1 = keyboard;
  with any other value the constructor runs none of the probed calls).
- **P0** at `base + NODE_SHOW_INNER_OFFSET` (moved bytes: two `mov [rsp+..],reg`, `push rbp`,
  `lea rbp,[rsp-10h]`). Placed last, and only when P1 and P2 are in. This function runs for
  every menu node the game shows or hides, so the callback's common path is three steps:
  `live_pad_picture_probe()` off: return. `rva = [regs.rsp] - base` (the return address, read the
  way `coop_messages.rs` reads its caller). Outside both
  `PROBE_CALL_RVAS[0] + 5 ..= PROBE_CALL_RVAS[7] + 5` and
  `PROBE_CALL_RVAS[8] + 5 ..= PROBE_CALL_RVAS[11] + 5`: return. Not `site + 5` of one of the 12
  sites: return. Else
  `ty = [regs.rcx + 0x20] as u32 & 0x8F` (through `patch::field`; the game reads the same field
  in its next instruction), `SEEN |= 1 << i`, and `OBJECT |= 1 << i` when `ty == 10`.

Meaning: a bit in `SEEN` says the game's hide call for that name reached a real node. No bit
after the dialog was built says the node does not exist in the PC menu file. The controls prove
the mechanism in the same run.

#### C5. `pub fn install(config: &Config)` and `pub fn tick()`

`install` (init thread, called once from `app.rs`):
1. `base` from `GetModuleHandleA(NULL)` (as `solo_rules.rs`); failure: one error line, return.
   Store `BASE`; `CONFIG_TEXT` = `config.input.pad_glyphs`.
2. G1: checks, our 63 strings, hook -> `GLYPHS_ARMED`.
3. If `GLYPHS_ARMED`: H1/H2 checks, `build_objects(base)` into `OBJECTS`, H2, H1 ->
   `MENU_ARMED`.
4. Probe: checks, P1, P2, P0 -> `PROBE_ARMED`.
5. `resolve_now("start")`; remember `menu_active()` in `MENU_WAS_ACTIVE` (1 or 2).

Between a hook being placed and step 5 the style is Xbox (the static's zero): G1 passes every
name through and find answers index 0, which is what the game does without us.

`tick` (game thread, every frame, from `SessionActionsTick::on_frame`; the whole body in
`catch_unwind(AssertUnwindSafe(..))`; returns at once while neither `GLYPHS_ARMED` nor
`PROBE_ARMED` is set):
1. `DIRTY` (swapped to false): write `style().key()` plus a newline to the sidecar, read the file
   back and compare; log `saved ... (read back ok)` or one warn line (`sidecar()` is `None`:
   `could not save pad-glyphs.txt: no log folder`). A failed write is not retried until the
   next pick.
2. Every 30th frame (`TICKS`, as the other modules count):
   - When `GLYPHS_ARMED`: `menu_active()` differs from `MENU_WAS_ACTIVE`: store it and
     `resolve_now("menu entries on" | "menu entries off")`.
   - Probe report, when `PROBE_ARMED`, for each dialog (KeyConfigDialog shown): `b = KEY_BUILT`;
     when `b != KEY_REPORTED`: if `KEY_SEEN == b` (the same number on two passes, so the
     constructor has finished), log that dialog's probe line from `SEEN`, `OBJECT` and
     `KEY_MODE` while `KEY_LINES` is below 6, and set `KEY_REPORTED = b`; otherwise
     `KEY_SEEN = b`. The same with the `PAD_` statics.
   - Messages, only while `crate::playstate::in_gameplay()`: the first `k` in 0..3 whose
     `MSG[k]` is 1 or 2, one per pass. Text: `k` = 0 `core::BAD_CONFIG_MESSAGE`; `k` = 1 or 2
     `core::missing_message(style_k, MSG[k] == 2)`. `show_line(text)` true: `MSG[k] = 3`. False:
     add 1 to `MSG_TRIES[k]`, and at 10 set `MSG[k] = 3`. Each message is therefore shown at
     most once per run.
   - `fn show_line(text: &str) -> bool`: the one place that calls `crate::coop_messages::show`.
     If `show` returns `bool` when this is implemented (spec 01 or 05 landed first), the body is
     that call. While it returns nothing, the body is `crate::coop_messages::show(text); true`
     (`show` itself logs `shown:` or `(not shown on screen)`).

### D. `crates/unseamless-coop/src/solo_rules.rs`

Append at the END of all three, after whatever is last when this lands (today
`GuestWorldDrawing` / `guest_world_drawing`, 90 entries; the other specs of this batch append
too), in this order, and raise both array sizes by 3:
- `enum Live`: `PadGlyphs`, `PadMenuEntries`, `PadPictureProbe`.
- `LIVE_NAMES`: the three entries of "Live switches" below, in the same order.
- `LIVE_ON`: three more `const { AtomicBool::new(true) }`.
- `LIVE_FILE_STAMP`: a value not used before (today `"[defaults 2026-12-04c]"`; one bump covers
  every switch added in the build).
- Next to the other getters:
  `pub fn live_pad_glyphs() -> bool { live(Live::PadGlyphs) }`,
  `pub fn live_pad_menu_entries() -> bool { live(Live::PadMenuEntries) }`,
  `pub fn live_pad_picture_probe() -> bool { live(Live::PadPictureProbe) }`.

Nothing else in `solo_rules.rs` changes: the three switches gate hook bodies, not byte patches,
so `live_patch` and `LIVE_PATCHES` are not involved.

None of the descriptions contains the upper-case word that `live_default_tests` reads as "starts
off".

### E. Wiring

- `crates/unseamless-coop/src/app.rs` `pre_task_startup`: `crate::pad_glyphs::install(config);`
  directly after `crate::solo_rules::install(config);` (not inside it: this feature does not
  depend on `gameplay.solo_rules`).
- `crates/unseamless-coop/src/features/session_actions.rs` `on_frame`:
  `crate::pad_glyphs::tick();` directly after the `if crate::solo_rules::modules_installed()`
  block (outside it).
- `crates/unseamless-coop/src/lib.rs`: `mod pad_glyphs;` next to `mod session_items;`.

Neither call is gated by a config key. With `gameplay.solo_rules` off the hooks are still
placed, the three switches read their default (on), and a message for the player is only logged
(`coop_messages` is not installed then).

### F. `crates/launcher/src/release.rs`

- New `fn strip_pad_glyphs(table: &mut toml::Table) -> bool`: removes `input.pad_glyphs`; removes
  `input` when that leaves it empty; true when something was removed.
  The same function serves both tables below: `[set.input]` in `dist/friend-settings.toml`
  deserializes to the same shape as `[input]` in a config.
- `cmd_pack`, three edits, each anchored to a line that exists today:
  1. `let friend_settings: FriendSettings = match ..` becomes `let mut friend_settings`, and
     directly after that statement:
     `let stripped_set = strip_pad_glyphs(&mut friend_settings.set);`. This is before
     `settings` is built, so the key never enters the signed release description either.
  2. Directly after `std::fs::copy(&config, friend.join("unseamless-coop").join("unseamless_coop.toml"))`:
     read the copy, parse it as `toml::Table` (an error returns `the config does not parse: {e}`,
     the text `apply_settings` uses), `strip_pad_glyphs`; only when it answered true, write the
     table back with `toml::to_string`. (`update::apply_settings` rewrites the same file the
     same way a few lines later, so the copy's own formatting is not kept today either.) The
     owner's file under `run\` is never written.
  3. With the closing `println!` lines: when either strip answered true, print
     `Left pad_glyphs out of the friend's files (each player picks it in the game's options).`
  A copied config that does not parse is already an error in `group_password`, earlier in the
  same function. The owner's `pad-glyphs.txt` is not copied by anything.

### G. Docs (by the implementer, in the same change)

- `docs/PORT-2.7.2.0.md`: one new item with the addresses of C2, C3 and C4.
- `docs/USAGE.md`: the options row, the `[input] pad_glyphs` key, `pad-glyphs.txt`, and the note
  that a friend binds touchpad press to Back/Select in Steam Input to match the picture.

### What does not change

The session path that works today (open, join, leave, the session items, saves, shared
progress) is not touched. No existing hook, patch, switch default or message changes. The only
edits to existing code are: three switches appended in `solo_rules.rs`, one call line in
`app.rs`, one in `session_actions.rs`, two `mod` lines, the new `[input]` section in the config
(absent in a friend's existing file: it reads as `xbox`), and the three `cmd_pack` edits.

### Order of things

- Start: config loaded -> logger -> ... -> `solo_rules::install` -> `pad_glyphs::install` (G1;
  then H2, H1; then P1, P2, P0; then the style) -> task system.
- Options page opened: page builder -> row adder -> controller constructor -> find (H1: swap,
  then answer) -> the view reads count 4, once -> rows drawn through `list_item`.
- Threads: `install` runs on the init thread before the game's task system exists (inferred: no
  menu or prompt code runs that early; it is the window every other hook of the mod is placed
  in). After that, G1, H1, H2 and the probe callbacks run on whatever thread the game
  runs that code on; they share only atomics and data that never changes after install. Files
  are read and written only in `install` and in `tick`.
- A pick: view -> selection callback (H2: style, original, log, on-change if the game saw no
  change) -> next frame, `tick` writes the sidecar.
- A prompt built: caller -> G1 (original, census on first use, live check, name) -> the game's
  own size lookup -> the tag.

### Failure paths

| what fails | result | what is logged |
|---|---|---|
| any G1 check or hook | no glyph swap and no row entries; the game is vanilla here | one warn/error line naming the check |
| any H1/H2 check or hook | the row is vanilla; the style comes from `[input] pad_glyphs` only; the sidecar is ignored | one warn/error line; the style line says "from the config file" |
| the row's list is not as charted at swap time | that row stays vanilla | one line, once |
| the entries become active while the options page is open | that open row stays the game's (the swap happens only in the constructor); the next opening has four entries | nothing then; `menu: row built` at the next opening |
| the on-change object is not the charted function, or none is set | the style still changes and is saved; prompts already on screen change when the game next builds them | `menu: on-change not called (...)` |
| the layout repository is not there yet, or the layout does not hold the standard name the game asked for | the game's own name | nothing |
| a PlayStation name is not in the layout | that button shows the Xbox picture | the `layout check` line lists it; one message on the player's screen |
| the layout is reloaded or replaced | the next lookup is checked against the new one | a new `layout check` line (at most 8) |
| `pad_glyphs` switched off | G1 passes everything through; new rows are vanilla; rows already built keep their four entries until closed | the switch line of `solo_rules`; the style line with "menu entries off" |
| `pad_menu_entries` switched off | new rows are vanilla; the style is resolved again from the config key | the style line with "menu entries off" |
| unknown text in `[input] pad_glyphs` | Xbox; the rest of the config is kept | config warning; one message on screen when the key is the source |
| the sidecar cannot be written, or there is no log folder | the style holds for this run only | one warn line per pick |
| `coop_messages` is not installed, or the game's queue refuses the text 10 times | the message is not on screen | `coop_messages: (not shown on screen) ...`; the `layout check` line or the config warning still says what is wrong |
| a panic in a callback | G1 and H1: the original's answer. H2: the original has run exactly once and its answer is returned. Probe: nothing happens | nothing (as in the other hooks) |
| any probe check or hook | no probe; nothing else is affected | one warn line |
| KeyConfigDialog built in a mode other than 0 or 1 | nothing to report for it | the `(mode <n>)` probe line |

## Live switches

All default ON, appended at the end, in this order. The second text holds double quotes: in
the Rust tuple they are written `\"`.

| name | description text |
|---|---|
| `pad_glyphs` | `button prompts show the PlayStation pictures the game already carries when the pad style is DualShock 4 or DualSense (the glyph name getter 0x140D13DF0, checked against the live layout each time; pad_glyphs.rs)` |
| `pad_menu_entries` | `the game's own "Device for On-Screen Prompts" row also lists DualShock 4 and DualSense (the row's list answers through our table; find 0x140963E90, pick 0x140962A20); without it the row is the game's and [input] pad_glyphs decides (pad_glyphs.rs)` |
| `pad_picture_probe` | `log only: which per-platform controller picture nodes the PC menus contain, seen when the Key Bindings and Controller Settings dialogs are built (0x140D87970; pad_glyphs.rs)` |

## Log lines

All start with `pad_glyphs: `. `<style>` is `xbox`, `dualshock4` or `dualsense`.

```
glyph names hooked at 0x...
<what> at 0x... does not read as expected; PlayStation glyphs and the row entries are off      (warn)
hooking <what> failed: <error>                                                                 (error)
menu entries ready on the prompt-device row (DualShock 4, DualSense)
<what> at 0x... does not read as expected; the options row stays the game's ([input] pad_glyphs decides)   (warn)
pad picture probe armed (12 sites)
<what> at 0x... does not read as expected; pad picture probe off                               (warn)
style <style> (from the game menu; <why>)          <why> = start | menu entries on | menu entries off
style <style> (from the config file; <why>)
pad-glyphs.txt ignored (the menu entries are off); the config file decides
pad-glyphs.txt holds "<text>", not a style; ignored                    (<text>: at most 32 printable characters)
layout check (<style>): standard <a> of 21, <style> <b> of 21[; missing: <names>][; not in the layout: <names>]
<KG_name> -> <KG_PSn_name> (first use)
other glyph name left alone: <name>
menu: row built with 4 entries (controller 0x...)
menu: the row's list is not as charted; left as it is
menu: find value <v> -> index <i> (<label>)                                                    (at most 40)
menu: picked index <i> (<label>); style <old> -> <new>; game value <before> -> <after>
        <label> = core::menu_label: Game Pad | Keyboard and Mouse | DualShock 4 | DualSense
menu: on-change called (the game's value did not change)
menu: on-change not called (none set | another function)
saved <style> to pad-glyphs.txt (read back ok)
could not save pad-glyphs.txt: <error>                                                         (warn)
could not save pad-glyphs.txt: no log folder                                                   (warn)
could not save pad-glyphs.txt: the file reads back differently                                 (warn)
pad picture probe: KeyConfigDialog built (pad mode): SelectKey/Win64 <r>, SelectKey/PS4 <r>, SelectKey/PS5 <r>, Help/Win64 <r>, Help/PS4 <r>, Help/PS5 <r>
pad picture probe: KeyConfigDialog built (keyboard mode): SelectKey <r>, Help <r> (the platform pictures are not touched in this mode)
pad picture probe: KeyConfigDialog built (mode <n>): none of the probed calls runs in this mode
pad picture probe: PadSettingDialog built: PS4 <r>, PS5 <r>, XboxOne <r>, Scarlette <r>
```
`<r>` is `yes` (a display object), `other` (a node that is not a display object) or `no`.

On the player's screen (`coop_messages::show`, which also logs its own `shown:` line), each 60
characters or fewer:
```
<Label> button pictures not found. Standard ones shown.          (no picture of the style is in the layout)
Some <Label> button pictures not found.                          (some are; those buttons keep the standard picture)
pad_glyphs in unseamless_coop.toml is not a known pad style.
```
Config (existing channel, written by `app.rs` when it replays the load notes):
`config: input.pad_glyphs: "<text>" is not xbox, dualshock4 or dualsense; using xbox` (`<text>`: the first 32 characters).
Release tool: `Left pad_glyphs out of the friend's files (each player picks it in the game's options).`

No log line carries a path, a Steam id or a name.

## Tests

`crates/unseamless-core/src/pad_glyphs.rs`
- `every_pad_name_maps_to_both_playstation_sets` (21 names, both styles, exact text).
- `back_becomes_the_touchpad_and_nothing_else_changes_its_suffix`.
- `keyboard_mouse_and_already_swapped_names_are_left_alone` (`KG_Key_A`, `KG_Mouse_L`,
  `KG_TEX_x`, `KG_PS5_R_R`, `KG_r_r`, `KG_R_R ` with a trailing space, empty).
- `xbox_style_never_swaps`.
- `style_text_is_read_leniently` (`PS5`, ` DualSense `, `dual-shock 4`, `ds4`, `XBOX`, empty;
  `ps`, `playstation`, `5` give `None`).
- `menu_index_and_style_round_trip` (0, 2, 3; index 1, 4 and -1 give `None`).
- `find_answers_value_zero_with_the_style_and_leaves_value_one_to_the_game`.
- `a_pick_between_pad_entries_changes_the_style_but_not_the_game_value`.
- `a_pick_of_keyboard_and_mouse_keeps_the_style`.
- `a_pick_from_keyboard_to_a_pad_entry_changes_both`.
- `the_sidecar_decides_only_while_the_menu_entries_are_active`.
- `a_stale_sidecar_is_ignored_when_the_menu_entries_are_off` (critic problem 2).
- `an_unreadable_sidecar_falls_back_to_the_config_key`.
- `the_census_line_names_what_is_missing`.
- `menu_labels_name_the_four_rows` (0..3 exact text; -1 and 4 give `?`).
- `no_player_message_is_longer_than_sixty_characters` (`missing_message` for both styles, `all`
  true and false, and `BAD_CONFIG_MESSAGE`, against `MESSAGE_MAX`; exact text for one of each).

`crates/unseamless-core/src/config.rs`
- `a_bad_pad_glyphs_value_keeps_the_rest_of_the_config`: a config with a valid `[session]
  password` and `[input] pad_glyphs` = `"ps5x"`, `5`, `true`, `["a"]`, `{ a = 1 }` parses each
  time; the password is kept; exactly one warning for `input.pad_glyphs`; the style reads Xbox.
- `pad_glyphs_defaults_to_xbox_and_round_trips` (the default TOML has `[input] pad_glyphs =
  "xbox"` and no warning; a config without `[input]` parses).
- `pad_glyphs_is_not_a_shared_setting` (two configs that differ only there give equal
  `SharedSettings`).

`crates/unseamless-coop/src/pad_glyphs.rs` (host tests, no game; each test that needs our
objects publishes them with `OBJECTS.get_or_init(|| build_objects(0x1_4000_0000))`)
- `our_list_answers_four_real_items`: `list_count` is 4; `list_item` on a fake 0xA8-byte list
  returns `list + 8`, `list + 0x50`, our two items, and `list + 8` for -1 and 4.
- `our_items_read_as_the_game_reads_an_item`: size 0x48; word 0 is `base + ITEM_VTABLE_OFFSET`;
  value byte 0 at `+8`; a non-null text pointer at `+0x10` that reads `DualShock 4` /
  `DualSense` with a NUL; capacity 7 at `+0x38`.
- `our_table_keeps_the_games_two_leading_words`: `table[0]` is `base + LIST_LOCATOR_OFFSET`,
  `table[1]` is `base + LIST_SLOT_RVAS[0]`, `table[2]` is `list_count`, `table[3..7]` are all
  `list_item`; `our_table()` is the address of `table[1]`.
- `probe_sites_are_twelve_distinct_return_addresses` (`PROBE_CALL_RVAS` strictly rising, sites
  0..7 below sites 8..11, `PROBE_NAMES` has no duplicate).

`crates/unseamless-coop/src/solo_rules.rs` (`live_default_tests`)
- `the_pad_switches_sit_at_their_own_names`: `LIVE_NAMES[Live::PadGlyphs as usize].0` is
  `"pad_glyphs"`, and the same for `PadMenuEntries` / `"pad_menu_entries"` and
  `PadPictureProbe` / `"pad_picture_probe"`; all three read on. (The existing test there keeps
  passing unchanged: no new switch starts off.)

`crates/launcher/src/release.rs`
- `pad_glyphs_never_travels_to_a_friend`: `strip_pad_glyphs` removes the key and an emptied
  `[input]`, keeps other `[input]` keys and every other section, and answers false when there
  was nothing to remove.

`scripts/port/check-source.cjs` must pass on the 2.7.2.0 image with the new constants (every
`*_PROLOGUE` "matches"; the three `VTABLE` constants as named class vtables, or renamed as C
says; every `*_RVAS` entry a "code: ..." kind; no "OUTSIDE THE IMAGE"). It is the owner's usual
step after a change that adds addresses.

## One-run proof

One session on the rig, solo, a pad connected, the mod loaded as usual. The owner:
1. Starts the game and loads a character.
2. Opens the options page that holds "Device for On-Screen Prompts" and looks at the row's
   choices.
3. Picks DualSense, closes the menu, looks at a prompt in the world, the menu footer and the map.
4. Picks DualShock 4, then Keyboard and Mouse, then Game Pad, then DualSense again.
5. Opens every screen under Controller Settings and Key Bindings once.
6. Quits from the menu.

| unproven point | settled by |
|---|---|
| the hooks install on this build and survive the game's code protection | `glyph names hooked`, `menu entries ready`, `pad picture probe armed`; later lines from each callback (`find value`, `picked`, `layout check`, a probe line) show the hooks still run |
| the installed layout has the PlayStation names, and our 21 standard names are the real ones | `layout check (dualsense): standard 21 of 21, dualsense 21 of 21`, and the same for `dualshock4`. Fewer: the line names them; those buttons stay Xbox |
| every pad prompt goes through the one name function | `(first use)` lines for the buttons that were on screen; `other glyph name left alone` lists only keyboard, mouse or texture names. A pad picture on screen that stayed Xbox with no `missing` entry is a prompt that bypasses the function (see "still unknown") |
| the row takes four entries | `menu: row built with 4 entries`, and `menu: find value 0 -> index 3 (DualSense)` when step 4 opens the page again; on screen: four choices, the right one shown. Disproved by a fault, a hang or a broken row right after a `row built` line: the grid cannot take four entries, and the build then ships with `pad_menu_entries` starting off (its `LIVE_ON` entry false, its description saying so, the name added to the list in `live_default_tests`); the row is the game's again and `[input] pad_glyphs` decides |
| picks work and the game's value stays 0 or 1 | the `picked` lines; `game value` only ever shows 0 or 1; Game Pad -> DualSense shows `0 -> 0` followed by `on-change called` |
| the choice is remembered | `saved dualsense to pad-glyphs.txt (read back ok)` in this run; the next ordinary start prints `style dualsense (from the game menu; start)` |
| prompts already on screen refresh after a pick | seen in step 4 (no log can show it). If the footer changes only after the menu is reopened, that is recorded, not a failure |
| the PC menus contain the PS4/PS5 controller pictures (stage 2) | `pad picture probe: KeyConfigDialog built (pad mode): SelectKey/Win64 yes, SelectKey/PS4 yes, ...` and `PadSettingDialog built: PS4 yes, PS5 yes, ...`. `yes`: stage 2 is possible for that picture. `no` on a PlayStation name while a control in the same run reads `yes`: that picture is not in the PC menu, and stage 2 is dropped for it. A control reading `no`: the probe itself is wrong, stage 2 stays undecided. No line for a dialog: it was not opened |

A friend's PC needs no proof run: its first session log carries the same `style`, `layout check`
and `menu:` lines.

## Not doing / still unknown

Not doing in this build
- Stage 2 (showing the PS4/PS5 controller pictures in Key Bindings and Controller Settings).
  Only the probe ships. If it reads `yes`, stage 2 gets its own spec.
- Shipping artwork, a layout file or any game-derived file; overlay drawing; the dormant
  `Menu.EnableKeyGuidePS4` switch (the public PC name table has no rows for it).
- Automatic detection of the pad type (the game sees every pad as XInput through Steam Input).
- The mod's own overlay hints (`RB+L3+R3` as text) stay as they are.
- Translating the two entry labels (they are product names).
- A second place for the choice: the overlay's Settings tab stays read-only.

Still unknown until the run
- Whether the installed 2.7.2.0 layout lists all 42 PlayStation names (the web copies end in
  March 2024). Settled by the `layout check` lines; a miss is harmless.
- Whether some prompt is baked into a menu file instead of being built from a name (inferred
  none: PC has to switch between pad and keyboard pictures at run time). Seen in step 3.
- Whether the row's widget shows four choices without trouble. static: the view is a general
  grid that is told the count through the list (`0x14094B6C0`), and other rows of the same
  widget have more than two entries; inferred fine. "One-run proof" names what disproves it and
  what ships then.
- Whether prompts already on screen refresh on a pick.
- Whether the game's code protection restores or checks any of these sites. They are ordinary
  compiled functions like the dozens the mod already hooks; these exact ones never ran hooked.
- Which thread builds menus and prompt text. Nothing here depends on it: hook bodies use atomics
  and immutable data, the layout check runs where the game does the same lookup, and files are
  written only in the game-thread tick.
- For stage 2 only: whether the PS4/PS5 picture nodes have the same child names as the Win64
  ones. The probe does not look inside them.
- Which physical button a friend's Steam Input layout sends as Back. The touchpad picture is
  shown; the friend binds touchpad press to Back/Select to match.
- Whether the options page can be left in a way that puts the game's byte back without a pick
  (a cancel). The style would then stay as last picked; the game's byte is never written by us.

## Implementation notes

Built 2026-12-04, NOT run in game (`docs/PORT-2.7.2.0.md` item 95). Where the code differs from the text above:

- **Checked against the image before use.** Every guard of C2, C3 and C4 was compared with the 2.7.2.0
  image (all 25 match, no byte on a relocated address), every table slot holds the function listed for
  it, and all twelve probe sites are a call to `NODE_SHOW` preceded by the load of exactly their node
  name. Also read there: the controller's and the list's vtables are both loaded inside the
  constructor before its find call and not after it, which H1's two vtable tests rely on. The three
  `VTABLE` constants and the two `..IMPL_TABLE` ones are named classes; nothing was renamed.
- **Live switches (D).** The tree had 101 switches and the stamp `2026-12-04h` when this landed: the
  arrays are 104 now and the stamp is `2026-12-04i`.
- **`coop_messages::show` returns `bool`** (specs 01 / 05 landed first), and `can_show()` exists:
  `show_line` is that call, and a message whose line cannot be reached at all (`can_show()` false: the
  co-op modules are not installed) is marked done after its first try instead of the tenth, so the
  "not shown" line is written once.
- **An empty or blank `pad-glyphs.txt` is "not a style"** (the config key decides), not the standard
  pictures from the menu: core `parse("")` is Xbox, and a write that failed after the file was made
  would otherwise read as a pick. The "not a style" line shows the file's trimmed text.
- **P1 and P2 also read the `pad_picture_probe` switch.** With only P0 gated, a dialog opened while the
  switch is off would have been reported with every node `no`.
- **The probe's site check also bounds the name's address** by the image's own size (read from its
  header) before the name is compared.
- **`PROBE_CALL_RVAS` has no comma after its last entry**: `check-source.cjs` reads every piece between
  the brackets as an address. A comment in the code says so.
- **`build_objects`** leaks the structure with its labels first and then fills the items and the table
  in place (the same order; a field that is only pointed at would otherwise be "never read").
- **`could not save pad-glyphs.txt: <error>`** prints the error's kind (for example `permission denied`),
  not the system's full text.
- **`census_line`** lists missing names in button order.
- Tests beyond the listed ones in `unseamless-coop/src/pad_glyphs.rs`: the probe line's three results,
  the name reader's limits, our 63 names against the core names, the sidecar reader, the name hash.
- Second look (2026-12-05): `pad-glyphs.txt` is read 65 bytes far at most (`sidecar_bytes`, `SIDECAR_MAX`
  64), not whole before its length is looked at: a wrong, huge file on that name stalled the start and
  the game thread at every switch flip. The verdict and the log lines are the same ("not a style" with
  the first 32 characters). Test `a_sidecar_is_read_only_as_far_as_a_style_file_goes`.
