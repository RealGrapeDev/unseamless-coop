//! Fork (2026-12-03, test 2 note 4, owner: "the guest could also not see the items the host had in the hotbars in the
//! bottom left, it only showed the guests items"; "Yes build both"): while spectating, the HUD's four bottom-left slots
//! (right and left weapon, spell, quick item) show the watched player's items. Live switch `spectate_items` (on).
//!
//! Static analysis of 2.7.2.0 (research notes, not in the repo; docs/TEST-2-FIX-PLAN.md "4c research result"):
//! - the HUD step `0x140773DB0` (spectate_hud's hook) runs every frame with no "changed?" check (its only early exits
//!   are a missing player). It builds each slot's item descriptor (about 0x80 bytes: +0x4C item id, -1 = none; +0x50
//!   gaitem handle; +0x54 count; +0x68 strings) from this player's own equipment and inventory, and formats it into
//!   the HUD with `0x140775E40(slot, select byte, usable, desc, FP, PlayerGameData)`;
//! - that formatter has 8 callers, all in the HUD step (each slot with an item, or empty), keeps no state (it rewrites
//!   the slot and returns), and only reads the descriptor (its helpers take it as input and write elsewhere);
//! - slots (HUD offset): right weapon +0x4B0, left weapon +0x600, spell +0xD0, quick item +0x2C0; +0x141 of a slot is
//!   "not in the inventory" (cleared here); the "next" icons of the quick items (+0x408, stride 0x50) and spells
//!   (+0x218, stride 0x50) are shown by their first byte (hidden here while spectating);
//! - `0x140848B70(desc, &item id, count, &gaitem handle)` builds a descriptor from an item id with no inventory lookup
//!   (the spell slot's own path); `0x14076F470(desc)` builds the empty one; `0x140245AB0` destroys one;
//! - another player's spells, quick items and pouch never reach this game (no packet writes them), so each game sends
//!   its own four (item id, count) pairs (progress kind 28).
//!
//! Only on change (owner 2026-12-03: "why not once when they die, and whenever the host switches the item it should
//! update. That way we don't spam calls or updates"):
//! - **The watched player's game** reads its four items from its own HUD step: the formatter's entry hook sees the
//!   game's own descriptor for each slot (item id and count, two integer reads). It sends them once when a watch
//!   begins and again only when one of them changes. Our side channel is reliable and ordered, so nothing is re-sent
//!   while they stay the same. If its HUD step has not run for 2 s (no capture), it reads its equipment instead, once
//!   a second.
//! - **The spectator's game** builds the four descriptors once per change (another item, another watched player) and
//!   keeps them. The game redraws the slots every frame from the player's own items, so each frame the same hook hands
//!   the game's own call the kept descriptor for that slot (a pointer swap: each slot is formatted once per frame, by
//!   the game). They are destroyed when they change or spectating ends.
//! - No flicker (owner: "Look into the flicker case and make sure can't happen"): what is shown is kept per watched
//!   character: the game picked for a character stays picked, a missing message keeps the last items. boss_rules'
//!   `spectating()` keeps its last answer when its lock is busy. The +0x141 and "next" bytes are written after the
//!   step; the HUD reads them later in the same frame on the same thread (`0x14076FAF0`: `0x140772F00`, then its
//!   readers).
//!
//! The pouch shows only while its button is held; it keeps this player's own items.
//!
//! The skill (Ash of War) box (docs/plans/2026-12-06/11-spectate-skill-box.md, PORT item 117; owner, build 21: "the Ash
//! of War / Skill still shows at their own, and not the player they are spectating"). Live switch `spectate_skill` (on).
//! Static analysis of 2.7.2.0 (read-only; listings not in the repo):
//! - the HUD step fills the box in its own block (`0x1407749CD`..`0x140774D8B`) from the main player only (r12 =
//!   WorldChrMan +0x1E508, read once): it picks a SwordArtsParam {id, row} pair at the step's rsp+0x60 / +0x68 from
//!   this player's weapons (two-handed, one-handed left, or the "use right" row bit: three paths, the third copies a
//!   pair into place), and every path reaches `0x140774BC5` with the chosen pair there, right after a call of the
//!   pair's release `0x140D54190` (a bare `ret 0`). From `0x140774BC5` on the box is built from the row alone: +0xF20 =
//!   1, +0xF28 = row present, the icon (+0xF30..) from the row's +0x1A, the name (+0x1030) from its +0xC; then +0x1068 =
//!   greyed and +0x106A = "not enough FP" (FP below half the cost), both judged by this player's own state;
//! - `0x140D541A0(&pair, id)` stores the id and looks the row up in SoloParamRepository (`[0x143D88F78]`, param 0x52);
//!   an id with no row stores a null row (the game's own empty box);
//! - no branch from anywhere in the image lands inside the hooked bytes (a whole-image scan for direct calls, jumps,
//!   short and conditional branches, 32-bit image offsets and absolute addresses into `0x140774BC6`..`0x140774BD2`).
//!
//! The watched player's game reads its own box at that site and after the step (id, grey, short) and sends it when a
//! watch begins and on a change, at most 4 a second ([`KIND_SKILL`]); the spectator hands that id to the game's own
//! lookup on the same pair at the same site (or leaves a null row: no message yet, or a message with no row), so the
//! game builds the icon and name itself, and writes the two bytes after the step. Nothing else in the step changes.
//!
//! The ammo element (docs/plans/2026-12-09/12-spectating-shows-ammo-and-swaps.md, PORT item 169, live switch
//! `spectate_ammo`). Static analysis of 2.7.2.0 (read-only): the HUD step builds two ammo descriptors with
//! `0x14076FE70` (the equipped weapons' ammo), sets the element's shown byte +0x748 to 1 when it found some (else 0, and
//! the slots are not formatted), and formats the two slots (+0x750, stride 0x148) with the same slot formatter, select
//! byte 0, its sixth argument the PlayerGameData it passes every slot. The watched player's game captures the shown byte
//! and the two (id, count) pairs from its own step and sends them in version 2 of the items message; the spectator hands
//! the formatter descriptors built from them (or formats the two slots itself after the step, with the PlayerGameData
//! the step passed, when its own player shows no ammo), sets the shown byte, and hides the element for a watched player
//! with none or a version 1 sender. The swap highlight (decision 2, `spectate_swap_highlight`) is reserved: no change
//! animation start was found in the step or the formatter; each watched slot change is logged, and on the watched
//! player's own game the bytes of a changed slot that move in the next second are logged (the probe for the trigger).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use ilhook::x64::{CallbackOption, HookFlags, Registers};
use unseamless_core::spectate::{Ammo, AmmoShow, ItemsMsg, ShownSkill, Skill, ammo_show, shown_skill, slot_changed};

/// Progress kind: this player's bottom-left items (four "id count" pairs: right, left, spell, quick item).
pub const KIND_ITEMS: u8 = 28;

const BUILD_OFFSET: usize = 0x1_4084_8b70 - 0x1_4000_0000;
const BUILD_PROLOGUE: [u8; 12] = [0x4C, 0x8B, 0xDC, 0x49, 0x89, 0x4B, 0x08, 0x53, 0x48, 0x83, 0xEC, 0x40];
const EMPTY_OFFSET: usize = 0x1_4076_f470 - 0x1_4000_0000;
const EMPTY_PROLOGUE: [u8; 10] = [0x48, 0x89, 0x4C, 0x24, 0x08, 0x53, 0x48, 0x83, 0xEC, 0x30];
const FORMAT_OFFSET: usize = 0x1_4077_5e40 - 0x1_4000_0000;
/// push rbp, rsi, rdi, r12-r15; sub rsp,0x80 (the hook's stolen bytes: no relative instructions).
const FORMAT_PROLOGUE: [u8; 19] =
    [0x40, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x81, 0xEC, 0x80, 0x00, 0x00, 0x00];
const DESTROY_OFFSET: usize = 0x1_4024_5ab0 - 0x1_4000_0000;
const DESTROY_PROLOGUE: [u8; 10] = [0x48, 0x89, 0x4C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x30];
const VIEW_OFFSET: usize = 0x1_407c_6f70 - 0x1_4000_0000;
const VIEW_PROLOGUE: [u8; 13] = [0x48, 0x83, 0xEC, 0x38, 0x48, 0xC7, 0x44, 0x24, 0x20, 0xFE, 0xFF, 0xFF, 0xFF];
const SLOT_ITEM_OFFSET: usize = 0x1_407c_6530 - 0x1_4000_0000;
const SLOT_ITEM_PROLOGUE: [u8; 11] = [0x48, 0x89, 0x54, 0x24, 0x10, 0x55, 0x56, 0x57, 0x48, 0x8B, 0xEC];

/// Progress kind: this player's skill box, "id grey short" (docs/plans/2026-12-06/11-spectate-skill-box.md). A build 21
/// game sends neither this nor reads it: it logs `unknown progress kind 34` (uncapped, its own flag_sync) once per
/// message, that is once when a watch begins and once per change of this player's skill box (a swap, two-handing, the
/// grey or "not enough FP" mark), at most 4 a second, only while a player is dead or spectating; its game is unchanged.
pub const KIND_SKILL: u8 = 34;

/// The HUD step's skill block, where the chosen {id, row} pair is in place and the box is not built yet (see the module
/// doc). The 14 stolen bytes are four whole instructions (`mov rax,[r12+0x190]`, `mov rcx,[rax]`, `mov eax,edi`,
/// `cdq`): no relative instruction, no call; the site follows a call, so no volatile register is live there.
const SKILL_SITE_OFFSET: usize = 0x1_4077_4bc5 - 0x1_4000_0000;
const SKILL_SITE_PROLOGUE: [u8; 16] = [0x49, 0x8B, 0x84, 0x24, 0x90, 0x01, 0x00, 0x00, 0x48, 0x8B, 0x08, 0x8B, 0xC7, 0x99, 0x2B, 0xC2];
/// The game's pair lookup `(&pair, id)`; the bytes run up to its read of the param repository global
/// ([`SKILL_PARAMS_OFFSET`], so the guard also pins which global that is).
const SKILL_LOOKUP_OFFSET: usize = 0x1_40d5_41a0 - 0x1_4000_0000;
const SKILL_LOOKUP_PROLOGUE: [u8; 42] = [
    0x40, 0x57, 0x48, 0x83, 0xEC, 0x40, 0x48, 0xC7, 0x44, 0x24, 0x20, 0xFE, 0xFF, 0xFF, 0xFF, 0x48, 0x89, 0x5C, 0x24, 0x50,
    0x48, 0x89, 0x6C, 0x24, 0x58, 0x48, 0x89, 0x74, 0x24, 0x60, 0x48, 0x8B, 0xF1, 0x89, 0x11, 0x48, 0x8B, 0x0D, 0xAE, 0x4D,
    0x03, 0x03,
];
/// The pair's release, called by the step after the site and at the block's end: `ret 0` (it owns nothing, so a row
/// the lookup stored for us needs no release of its own).
const SKILL_RELEASE_OFFSET: usize = 0x1_40d5_4190 - 0x1_4000_0000;
const SKILL_RELEASE_PROLOGUE: [u8; 3] = [0xC2, 0x00, 0x00];
/// The game's own "empty pair" (`xor eax,eax`; stores eax at [pair] and rax at [pair+8]; returns the pair): id 0 and a
/// null row, which the swap stores before the lookup ([`SKILL_EMPTY_ID`]). Read-only guard: not hooked, not called.
const SKILL_EMPTY_OFFSET: usize = 0x1_40d5_4180 - 0x1_4000_0000;
const SKILL_EMPTY_PROLOGUE: [u8; 12] = [0x33, 0xC0, 0x89, 0x01, 0x48, 0x89, 0x41, 0x08, 0x48, 0x8B, 0xC1, 0xC3];
/// The id the game's empty pair holds (see [`SKILL_EMPTY_PROLOGUE`]).
const SKILL_EMPTY_ID: i32 = 0;
/// SoloParamRepository's global; null: the lookup is not called (it would stop in the game's own error path).
const SKILL_PARAMS_OFFSET: usize = 0x1_43d8_8f78 - 0x1_4000_0000;
/// The pair on the step's stack at the site: i32 id at rsp+0x60, row pointer at rsp+0x68.
const SKILL_PAIR: usize = 0x60;
/// The box's greyed and "not enough FP" bytes in the HUD.
const SKILL_GREY: usize = 0x1068;
const SKILL_SHORT: usize = 0x106A;
/// The watched game sends its skill at most this often (only on a change, and once when a watch begins).
const SKILL_SEND_EVERY: Duration = Duration::from_millis(250);
/// The skill lines of a session (one cap line after them).
const SKILL_LINES: u32 = 50;

/// The four HUD slots (offset in the HUD, name), in the order of [`Items::slots`].
const SLOTS: [(usize, &str); 4] = [(0x4B0, "right weapon"), (0x600, "left weapon"), (0xD0, "spell"), (0x2C0, "quick item")];
/// A slot's "not in the inventory" byte.
const MISSING: usize = 0x141;
/// The HUD's ammo element (spec 2026-12-09/12): its shown byte and its two slots.
const AMMO_SHOWN: usize = 0x748;
const AMMO_SLOTS: [usize; 2] = [0x750, 0x750 + 0x148];
/// The formatter's sixth argument (the PlayerGameData the step passes every slot), at its entry rsp+0x30.
const FORMAT_PGD_ARG: usize = 0x30;
/// The ammo and highlight lines of a session.
const AMMO_LINES: u32 = 60;
static AMMO_LOGS: AtomicU32 = AtomicU32::new(0);
const HIGHLIGHT_LINES: u32 = 40;
static HIGHLIGHT_LOGS: AtomicU32 = AtomicU32::new(0);
/// The own-slot byte probe: a changed slot's bytes are watched this long, at most this many probe lines a session.
const SLOT_PROBE_FOR: Duration = Duration::from_secs(1);
const SLOT_PROBE_LINES: u32 = 20;
static SLOT_PROBE_LOGS: AtomicU32 = AtomicU32::new(0);
/// The bytes of a slot the probe compares (two weapon slots are 0x150 apart).
const SLOT_BYTES: usize = 0x150;
/// The "next" icons' shown bytes.
const NEXT_ICONS: [usize; 4] = [0x408, 0x408 + 0x50, 0x218, 0x218 + 0x50];

/// This player's items count as read from its HUD while the HUD step ran this recently.
const CAPTURE_FRESH: Duration = Duration::from_secs(2);
/// Without a HUD capture (on the sender), or without a message (on the spectator), the equipment is read this often.
const POLL_EVERY: Duration = Duration::from_secs(1);
/// One descriptor's room (the game's descriptor is about 0x80 bytes).
const DESC_SIZE: usize = 0x100;
/// [`WATCHED_FP`] with no value.
const NO_FP: i64 = i64::MIN;

static BASE: AtomicUsize = AtomicUsize::new(0);
static READY: AtomicU32 = AtomicU32::new(0);
static FORMAT_HOOKED: AtomicU32 = AtomicU32::new(0);
static SEQ: AtomicU32 = AtomicU32::new(0);
static LOGS: AtomicU32 = AtomicU32::new(0);
static START: OnceLock<Instant> = OnceLock::new();
type Received = HashMap<u64, Items>;
static RECEIVED: Mutex<Option<Received>> = Mutex::new(None);
/// Bumped on every message received: the spectator looks at the messages again only then.
static RECEIVED_GEN: AtomicU32 = AtomicU32::new(0);
/// This player's items as its HUD step last formatted them (changed only when they change).
static OWN: Mutex<Option<Items>> = Mutex::new(None);
/// When the HUD step last ran with all four slots seen (ms since [`START`], 0 = never).
static OWN_AT_MS: AtomicU64 = AtomicU64::new(0);
static POLLED: Mutex<Option<(Instant, Items)>> = Mutex::new(None);
static LAST_SENT: Mutex<Option<Items>> = Mutex::new(None);
/// The watched character's FP (spectate_hud, each frame), and whose.
static WATCHED_FP: AtomicI64 = AtomicI64::new(NO_FP);
static WATCHED_FP_CHR: AtomicUsize = AtomicUsize::new(0);
static CAPTURE_LOGGED: AtomicU32 = AtomicU32::new(0);
/// The skill box site is hooked (its own checks; independent of the item functions').
static SKILL_HOOKED: AtomicU32 = AtomicU32::new(0);
static SKILL_LOGS: AtomicU32 = AtomicU32::new(0);
static SKILL_CAPTURE_LOGGED: AtomicU32 = AtomicU32::new(0);
/// Each other game's latest skill box, by sender, and when it arrived (ms since [`START`]).
static SKILL_RECEIVED: Mutex<Option<HashMap<u64, (Skill, u64)>>> = Mutex::new(None);
/// When a HUD step last ran with this player alive (ms since [`START`], 0 = never): a skill message from before it is
/// not this watch's (build 22 review).
static ALIVE_AT_MS: AtomicU64 = AtomicU64::new(0);
/// A skill shown for a character: the skill and the game it came from.
type ShownFrom = (Skill, u64);
/// This player's skill box as its HUD step last filled it (changed only when it changes).
static OWN_SKILL: Mutex<Option<Skill>> = Mutex::new(None);
/// The skill last sent (forgotten when a watch begins) and when a skill was last sent.
static SKILL_SENT: Mutex<(Option<Skill>, Option<Instant>)> = Mutex::new((None, None));

thread_local! {
    /// What the skill site does inside the current HUD step (set for the length of one step only).
    static SKILL_STEP: Cell<Option<SkillStep>> = const { Cell::new(None) };
    /// Capture: the id this step chose (-1 = no row); None = the step did not reach the box.
    static SKILL_SEEN: Cell<Option<i32>> = const { Cell::new(None) };
    /// Swap: whether the game's lookup found a row; None = the step did not reach the box.
    static SKILL_FOUND: Cell<Option<bool>> = const { Cell::new(None) };
    /// The watched character and the skill shown for it so far, with the game it came from (kept through a missing
    /// message).
    static SKILL_SHOWN: Cell<Option<(usize, Option<ShownFrom>)>> = const { Cell::new(None) };
    /// The box last logged while spectating (a line per change).
    static SKILL_LOGGED: Cell<Option<(ShownSkill, bool)>> = const { Cell::new(None) };
    /// Set on the game thread for the length of one HUD step only.
    static STEP: Cell<Option<Step>> = const { Cell::new(None) };
    /// The four slots' (id, count) as the HUD step formats them this frame (not spectating).
    static CAPTURE: Cell<[Option<(i32, i32)>; 4]> = const { Cell::new([None; 4]) };
    /// The two ammo slots' (id, count) as the HUD step formats them this frame (not spectating).
    static AMMO_CAPTURE: Cell<[Option<(i32, i32)>; 2]> = const { Cell::new([None; 2]) };
    /// Swap: the PlayerGameData the step passed the formatter, and the ammo slots it handed our descriptors (bits).
    static STEP_PGD: Cell<usize> = const { Cell::new(0) };
    static AMMO_SWAPPED: Cell<u8> = const { Cell::new(0) };
    /// The own-slot byte probe running (game thread).
    static SLOT_PROBE: RefCell<Option<SlotProbe>> = const { RefCell::new(None) };
    static LAST_CAPTURE: Cell<Option<Items>> = const { Cell::new(None) };
    /// The spectator's built descriptors (game thread only).
    static CACHE: RefCell<Option<Cache>> = const { RefCell::new(None) };
}

/// What the formatter hook does inside the current HUD step.
#[derive(Clone, Copy)]
enum Step {
    /// Not spectating: read this player's own four items.
    Capture { hud: usize },
    /// Spectating: hand each slot the kept descriptor (`ammo`: what the ammo element shows).
    Swap { hud: usize, room: usize, fp: i32, ammo: AmmoShow },
}

/// The own-slot byte probe (spec 2026-12-09/12 decision 2's research): a slot whose item changed, its bytes last frame,
/// and the offsets that moved since (with how often).
struct SlotProbe {
    slot: usize,
    name: &'static str,
    change: ((i32, i32), (i32, i32)),
    until: Instant,
    last: Vec<u8>,
    moved: Vec<(u16, u32)>,
}

/// What the skill site does inside the current HUD step.
#[derive(Clone, Copy)]
enum SkillStep {
    /// Not spectating: read this player's own skill.
    Capture,
    /// Spectating: hand the game's lookup the watched player's skill (or leave a null row).
    Swap(ShownSkill),
}

/// A player's four bottom-left items, in [`SLOTS`] order: (item id as the HUD's descriptor holds it, count); id -1 = none;
/// and its HUD's ammo element (`None`: not read, or a version 1 message).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Items {
    slots: [(i32, i32); 4],
    ammo: Option<Ammo>,
}

impl Items {
    fn weapons(&self) -> (i32, i32) {
        (self.slots[0].0, self.slots[1].0)
    }
}

/// One item descriptor's room.
#[repr(C, align(16))]
struct Desc([u8; DESC_SIZE]);

/// The spectator's four descriptors for one watched character's items (destroyed by [`release`], on the game thread).
struct Cache {
    chr: usize,
    hud: usize,
    generation: u32,
    sender: Option<u64>,
    items: Items,
    /// No message yet: the items came from this game's copy of the character's weapons (looked at again each
    /// [`POLL_EVERY`]).
    from_here: bool,
    checked: Instant,
    room: Box<[Desc; 6]>,
    built: usize,
}

impl Cache {
    fn room(&self) -> usize {
        self.room.as_ptr() as usize
    }
}

fn now_ms() -> u64 {
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

/// The items message: version 2 with the ammo element when it was read, else version 1 ([`ItemsMsg`]).
fn encode(i: &Items) -> String {
    ItemsMsg { slots: i.slots, ammo: i.ammo }.encode()
}

fn decode(text: &str) -> Option<Items> {
    ItemsMsg::decode(text).map(|m| Items { slots: m.slots, ammo: m.ammo })
}

/// The ammo part of a line: `shown (a x n, b x m)` or `hidden (why)`.
fn ammo_text(ammo: Option<Ammo>) -> String {
    match ammo {
        None => "hidden (its game sends version 1 or none read)".to_string(),
        Some(a) if !a.shown => "hidden (none)".to_string(),
        Some(a) => format!("shown ({:#x} x{}, {:#x} x{})", a.slots[0].0, a.slots[0].1, a.slots[1].0, a.slots[1].1),
    }
}

fn code_reads(site: usize, expected: &[u8]) -> bool {
    // The game's bytes, read through every hook and patch this mod placed (spec 07, PORT item 149).
    crate::patch::code_matches(site, expected)
}

/// Byte checks of the game functions used here, and the formatter's entry hook (done once at install).
pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let _ = now_ms();
    install_skill(base);
    let checks: [(usize, &[u8]); 6] = [
        (BUILD_OFFSET, &BUILD_PROLOGUE),
        (EMPTY_OFFSET, &EMPTY_PROLOGUE),
        (FORMAT_OFFSET, &FORMAT_PROLOGUE),
        (DESTROY_OFFSET, &DESTROY_PROLOGUE),
        (VIEW_OFFSET, &VIEW_PROLOGUE),
        (SLOT_ITEM_OFFSET, &SLOT_ITEM_PROLOGUE),
    ];
    if let Some((off, _)) = checks.iter().find(|(off, bytes)| !code_reads(base + off, bytes)) {
        log::warn!("spectate_items: the HUD item function at {:#x} does not read as expected; items stay this player's own", base + off);
        return;
    }
    READY.store(1, Ordering::Relaxed);
    let site = base + FORMAT_OFFSET;
    // SAFETY: a byte-checked function entry with no relative instructions in the stolen bytes; the callback reads or
    // changes only the formatter's own arguments, and only inside a HUD step on the same thread.
    match unsafe { crate::hook::place_jmp_back("spectate_items: FORMAT_OFFSET", site, on_format, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            FORMAT_HOOKED.store(1, Ordering::Relaxed);
            log::info!("spectate_items: the HUD slot formatter hooked at {site:#x}");
        }
        Err(e) => log::warn!("spectate_items: hooking the HUD slot formatter failed: {e:?}; items stay this player's own"),
    }
}

fn ready() -> usize {
    let base = BASE.load(Ordering::Relaxed);
    if READY.load(Ordering::Relaxed) == 1 && base != 0 { base } else { 0 }
}

/// Weapons (by the arm style, as the SDK's `active_weapon_slot`) and the selected spell of a PlayerGameData. Raw reads:
/// enum fields are read as integers.
fn equipment(pgd: usize) -> Option<(i32, i32, i32)> {
    if pgd < 0x10000 {
        return None;
    }
    // SAFETY: a live PlayerGameData (checked non-null) read through raw field addresses; the magic data pointer is
    // checked before use and its selected slot bounds-checked.
    unsafe {
        let data = pgd as *const eldenring::cs::PlayerGameData;
        let eq = std::ptr::addr_of!((*data).equipment);
        let ids: [i32; 22] = std::ptr::read(std::ptr::addr_of!((*eq).chr_asm.equipment_param_ids));
        let e = std::ptr::addr_of!((*eq).chr_asm.equipment);
        let style = std::ptr::read(std::ptr::addr_of!((*e).arm_style).cast::<u32>());
        let pick = |slot: u32, first: usize| first + 2 * (slot.min(2) as usize);
        let left = pick(std::ptr::read(std::ptr::addr_of!((*e).selected_slots.left_weapon_slot)), 0);
        let right = pick(std::ptr::read(std::ptr::addr_of!((*e).selected_slots.right_weapon_slot)), 1);
        let (r, l) = match style {
            2 => (left, left),
            3 => (right, right),
            _ => (right, left),
        };
        let magic = std::ptr::read(std::ptr::addr_of!((*eq).equip_magic_data).cast::<usize>());
        let spell = if magic >= 0x10000 {
            let m = magic as *const eldenring::cs::EquipMagicData;
            let sel = std::ptr::read(std::ptr::addr_of!((*m).selected_slot));
            if (0..14).contains(&sel) { std::ptr::read(std::ptr::addr_of!((*m).entries[sel as usize].param_id)) } else { -1 }
        } else {
            -1
        };
        Some((ids[r], ids[l], spell))
    }
}

/// This player's quick item through the HUD's own descriptor builder: (item id, count).
fn own_quick(base: usize, pgd: usize) -> (i32, i32) {
    // SAFETY: a live PlayerGameData; EquipItemData's selected quick slot read through its raw field address.
    let idx = unsafe {
        let data = pgd as *const eldenring::cs::PlayerGameData;
        std::ptr::read(std::ptr::addr_of!((*data).equipment.equip_item_data.selected_quick_slot))
    };
    if !(0..10).contains(&idx) {
        return (-1, 0);
    }
    let mut desc = Desc([0; DESC_SIZE]);
    let d = desc.0.as_mut_ptr() as usize;
    // SAFETY: byte-checked game functions with the HUD step's own arguments (view, descriptor room, slot), on the game
    // thread; the descriptor is destroyed with the game's destructor after reading two integers.
    unsafe {
        let view = std::mem::transmute::<usize, extern "win64" fn() -> usize>(base + VIEW_OFFSET)();
        std::mem::transmute::<usize, extern "win64" fn(usize, usize, i32) -> usize>(base + SLOT_ITEM_OFFSET)(view, d, idx + 0x16);
        let id = ((d + 0x4c) as *const i32).read();
        let count = ((d + 0x54) as *const i32).read();
        std::mem::transmute::<usize, extern "win64" fn(usize)>(base + DESTROY_OFFSET)(d);
        (id, count)
    }
}

/// A weapon by its param id (the weapon category is 0, so it is also its item id).
fn weapon(id: i32) -> (i32, i32) {
    if id >= 0 { (id, 1) } else { (-1, 0) }
}

/// This player's items the slow way (no HUD capture): equipment, spell (as the HUD's spell slot builds it: the goods
/// category bit), quick item.
fn polled(base: usize) -> Option<Items> {
    let pgd = crate::sdk::with_active_main_player(|p| p.player_game_data.as_ptr() as usize).unwrap_or(0);
    let (right, left, spell) = equipment(pgd)?;
    let spell = if spell >= 0 { ((spell & 0x0FFF_FFFF) | 0x4000_0000, 1) } else { (-1, 0) };
    Some(Items { slots: [weapon(right), weapon(left), spell, own_quick(base, pgd)], ammo: None })
}

/// This player's items now: as its HUD step last formatted them, else read once a second.
fn own_items(base: usize) -> Option<Items> {
    let at = OWN_AT_MS.load(Ordering::Relaxed);
    if at != 0 && now_ms().saturating_sub(at) <= CAPTURE_FRESH.as_millis() as u64 {
        return OWN.lock().ok().and_then(|o| *o);
    }
    let mut p = POLLED.lock().ok()?;
    if let Some((t, items)) = *p
        && t.elapsed() < POLL_EVERY
    {
        return Some(items);
    }
    let items = polled(base)?;
    *p = Some((Instant::now(), items));
    Some(items)
}

/// spectate_hud's tick, while another player watches this one (it asks, or is dead): this player's items, once when
/// the watch begins (`started`) and then only when they change. Our side channel is reliable and ordered, so nothing
/// is re-sent while they stay the same.
pub fn send_due(started: bool) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let base = ready();
        if base == 0 || !crate::solo_rules::live_spectate_items() {
            return;
        }
        // A new watch forgets what the last one was sent, so the first items this player has (now or on a later frame,
        // when none could be read now) always go out (review 2026-12-03).
        if started && let Ok(mut last) = LAST_SENT.lock() {
            *last = None;
        }
        let Some(items) = own_items(base) else { return };
        let Ok(mut last) = LAST_SENT.lock() else { return };
        if !started && *last == Some(items) {
            return;
        }
        if (started || last.map(|l| l.ammo) != Some(items.ammo)) && crate::door_watch::take_line(&AMMO_LOGS, AMMO_LINES, "spectate_items: ammo lines") {
            log::info!("spectate_items: ammo sent to the watching player: {} (items message version {})", ammo_text(items.ammo), if items.ammo.is_some() { 2 } else { 1 });
        }
        *last = Some(items);
        drop(last);
        crate::progress::report(KIND_ITEMS, SEQ.fetch_add(1, Ordering::Relaxed), encode(&items));
    }));
}

/// Another game's items (flag_sync's progress dispatch).
pub fn on_items(from: u64, text: &str) {
    let Some(items) = decode(text) else {
        log::warn!("spectate_items: unreadable items from another game: {text:?}");
        return;
    };
    if let Ok(mut r) = RECEIVED.lock() {
        r.get_or_insert_with(HashMap::new).insert(from, items);
    }
    RECEIVED_GEN.fetch_add(1, Ordering::Relaxed);
}

/// The skill box site's hook (its own byte checks: a mismatch leaves the box this player's own, as in build 21).
fn install_skill(base: usize) {
    let checks: [(usize, &[u8]); 4] = [
        (SKILL_SITE_OFFSET, &SKILL_SITE_PROLOGUE),
        (SKILL_LOOKUP_OFFSET, &SKILL_LOOKUP_PROLOGUE),
        (SKILL_RELEASE_OFFSET, &SKILL_RELEASE_PROLOGUE),
        (SKILL_EMPTY_OFFSET, &SKILL_EMPTY_PROLOGUE),
    ];
    if let Some((off, _)) = checks.iter().find(|(off, bytes)| !code_reads(base + off, bytes)) {
        log::warn!("spectate_items: the skill box reads differently at {off:#x} — not hooked (the box stays this player's own)");
        return;
    }
    let site = base + SKILL_SITE_OFFSET;
    // SAFETY: a byte-checked site inside the HUD step whose 14 stolen bytes are four whole, position-independent
    // instructions with no call and no branch into them from anywhere in the image; the callback acts only inside a HUD
    // step on the same thread (thread-local state), reads or changes only the step's own skill pair, and calls only the
    // game's own lookup on it.
    match unsafe { crate::hook::place_jmp_back("spectate_items: SKILL_SITE_OFFSET", site, on_skill_site, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            SKILL_HOOKED.store(1, Ordering::Relaxed);
            log::info!("spectate_items: skill box hooked at {site:#x}");
        }
        Err(e) => log::warn!("spectate_items: hooking the skill box failed: {e:?}; the box stays this player's own"),
    }
}

/// What the watched game sends now: its skill when it differs from the last one sent (a new watch forgets that one, so
/// the first skill always goes out) and the last skill message is [`SKILL_SEND_EVERY`] old; None without a skill read
/// yet. Our side channel is reliable and ordered, so an unchanged skill is never re-sent.
fn skill_to_send(started: bool, own: Option<Skill>, last: Option<Skill>, since: Option<Duration>) -> Option<Skill> {
    let own = own?;
    let last = if started { None } else { last };
    (last != Some(own) && since.is_none_or(|e| e >= SKILL_SEND_EVERY)).then_some(own)
}

/// spectate_hud's tick, while another player watches this one (next to [`send_due`]): this player's skill box, once when
/// the watch begins and then only on a change. Sent whatever `spectate_skill` says (the switch is the spectator's).
pub fn send_skill_due(started: bool) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if SKILL_HOOKED.load(Ordering::Relaxed) == 0 {
            return;
        }
        let own = OWN_SKILL.try_lock().ok().and_then(|o| *o);
        let Ok(mut sent) = SKILL_SENT.try_lock() else { return };
        if started {
            sent.0 = None;
        }
        let Some(skill) = skill_to_send(started, own, sent.0, sent.1.map(|t| t.elapsed())) else { return };
        *sent = (Some(skill), Some(Instant::now()));
        drop(sent);
        crate::progress::report(KIND_SKILL, SEQ.fetch_add(1, Ordering::Relaxed), skill.encode());
    }));
}

/// Another game's skill box (flag_sync's progress dispatch).
pub fn on_skill(from: u64, text: &str) {
    let Some(skill) = Skill::decode(text) else {
        if crate::door_watch::take_line(&SKILL_LOGS, SKILL_LINES, "spectate_items: skill box") {
            log::warn!("spectate_items: unreadable skill from another game: {text:?}");
        }
        return;
    };
    if let Ok(mut r) = SKILL_RECEIVED.lock() {
        r.get_or_insert_with(HashMap::new).insert(from, (skill, now_ms()));
    }
}

/// The skill messages the pick may use (pure). With an items pick (it names the watched game): every game's latest.
/// Without one (the first step of a watch, or the items off): only those that arrived after this player was last seen
/// alive (`alive_at_ms`, 0 = never), so the only-sender rule never picks an older message: a third player watched
/// earlier, a player who left, or another session's partner (build 22 review). The watched game sends its skill when it
/// learns of this death.
fn skill_candidates(received: &[(u64, Skill, u64)], alive_at_ms: u64, items_pick: Option<u64>) -> Vec<(u64, Skill)> {
    received
        .iter()
        .filter(|(_, _, at)| items_pick.is_some() || *at > alive_at_ms)
        .map(|(s, k, _)| (*s, *k))
        .collect()
}

/// The skill shown so far, kept only while it is the picked game's (pure): an items pick naming another game drops it
/// (build 22 review: never keep another game's skill for this character).
fn kept_skill(last: Option<ShownFrom>, items_pick: Option<u64>) -> Option<Skill> {
    last.filter(|(_, from)| items_pick.is_none_or(|p| p == *from)).map(|(k, _)| k)
}

/// The game whose skill the box shows: the one the items picked for the watched character, when it sent a skill (else
/// none: that game's skill is not known yet); with no items pick, the only game that sent one; else none (an empty box,
/// never a guess between two games).
fn pick_skill_sender(senders: &[u64], items_pick: Option<u64>) -> Option<u64> {
    if let Some(p) = items_pick {
        return senders.contains(&p).then_some(p);
    }
    match senders {
        [only] => Some(*only),
        _ => None,
    }
}

/// What the skill site does in a step, decided by the spectate target and `spectate_skill` alone (not `spectate_hud`,
/// whose items and gauges are their own feature): Some(None) = capture this player's own box (not spectating),
/// Some(Some(chr)) = show the skill of the player `chr` is (spectating, switch on), None = leave the step alone
/// (spectating, switch off: the box is this player's own, as in build 21).
fn skill_mode(spectating: Option<usize>, skill_on: bool) -> Option<Option<usize>> {
    match spectating {
        None => Some(None),
        Some(chr) => skill_on.then_some(Some(chr)),
    }
}

/// Before a HUD step: what the skill site does in it. Spectating with `spectate_skill` on: the watched game's skill
/// (the items' pick of the previous step names its game), else the one shown so far, else the empty box. Not
/// spectating: read this player's own. Spectating with the switch off: nothing (the box is this player's own).
fn skill_begin(spectating: Option<usize>) -> Option<SkillStep> {
    if SKILL_HOOKED.load(Ordering::Relaxed) == 0 {
        return None;
    }
    let step = match skill_mode(spectating, crate::solo_rules::live_spectate_skill())? {
        None => {
            SKILL_SHOWN.with(|s| s.set(None));
            SKILL_LOGGED.with(|s| s.set(None));
            if crate::solo_rules::player_alive() == Some(true) {
                ALIVE_AT_MS.store(now_ms(), Ordering::Relaxed);
            }
            SkillStep::Capture
        }
        Some(chr) => {
            let items_pick = CACHE.with(|c| c.try_borrow().ok().and_then(|c| c.as_ref().filter(|c| c.chr == chr).and_then(|c| c.sender)));
            let last_shown = SKILL_SHOWN.with(Cell::get).filter(|(c, _)| *c == chr).and_then(|(_, s)| s);
            let last = kept_skill(last_shown, items_pick);
            // A busy lock: no message this step (the skill shown so far stays).
            let all: Vec<(u64, Skill, u64)> = SKILL_RECEIVED
                .try_lock()
                .ok()
                .and_then(|r| r.as_ref().map(|m| m.iter().map(|(s, (k, at))| (*s, *k, *at)).collect()))
                .unwrap_or_default();
            let received = skill_candidates(&all, ALIVE_AT_MS.load(Ordering::Relaxed), items_pick);
            let senders: Vec<u64> = received.iter().map(|(s, _)| *s).collect();
            let picked = pick_skill_sender(&senders, items_pick).and_then(|p| received.iter().find(|(s, _)| *s == p)).copied();
            let shown = shown_skill(picked.map(|(_, k)| k), last);
            let kept = match shown {
                ShownSkill::Id(id, grey, short) => {
                    let from = picked.map(|(s, _)| s).or(last_shown.map(|(_, s)| s)).unwrap_or(0);
                    Some((Skill { id, grey, short }, from))
                }
                ShownSkill::Empty => None,
            };
            SKILL_SHOWN.with(|s| s.set(Some((chr, kept))));
            SkillStep::Swap(shown)
        }
    };
    SKILL_SEEN.with(|s| s.set(None));
    SKILL_FOUND.with(|s| s.set(None));
    SKILL_STEP.with(|s| s.set(Some(step)));
    Some(step)
}

/// After a HUD step: a capture keeps this player's skill (id from the site, the two bytes as the step wrote them); a
/// swap writes the watched game's two bytes (0 and 0 for the empty box) over the ones the step judged by this player's
/// own state. Nothing when the step did not reach the box.
fn skill_end(hud: usize, step: SkillStep) {
    SKILL_STEP.with(|s| s.set(None));
    match step {
        SkillStep::Capture => {
            let Some(id) = SKILL_SEEN.with(Cell::get) else { return };
            let flag = |off: usize| u8::from(crate::patch::field::<u8>(hud, off) != 0);
            let skill = Skill { id, grey: flag(SKILL_GREY), short: flag(SKILL_SHORT) };
            let Ok(mut own) = OWN_SKILL.try_lock() else { return };
            if *own == Some(skill) {
                return;
            }
            *own = Some(skill);
            drop(own);
            if SKILL_CAPTURE_LOGGED.fetch_add(1, Ordering::Relaxed) == 0
                && crate::door_watch::take_line(&SKILL_LOGS, SKILL_LINES, "spectate_items: skill box")
            {
                log::info!("spectate_items: skill read from its own HUD step (id {id})");
            }
        }
        SkillStep::Swap(shown) => {
            let Some(found) = SKILL_FOUND.with(Cell::get) else { return };
            let (grey, short) = match shown {
                ShownSkill::Id(_, grey, short) => (grey, short),
                ShownSkill::Empty => (0, 0),
            };
            // SAFETY: the HUD's own skill box bytes, right after the HUD step wrote them, on the game thread; the HUD
            // reads them later in the same frame.
            unsafe {
                ((hud + SKILL_GREY) as *mut u8).write_volatile(u8::from(grey != 0));
                ((hud + SKILL_SHORT) as *mut u8).write_volatile(u8::from(short != 0));
            }
            if SKILL_LOGGED.with(Cell::get) == Some((shown, found)) {
                return;
            }
            SKILL_LOGGED.with(|s| s.set(Some((shown, found))));
            if crate::door_watch::take_line(&SKILL_LOGS, SKILL_LINES, "spectate_items: skill box") {
                match shown {
                    ShownSkill::Id(id, grey, short) => log::info!(
                        "spectate_items: sword art {id} (row found {}), grey {grey}, FP mark {short}",
                        if found { "yes" } else { "no" }
                    ),
                    ShownSkill::Empty => log::info!("spectate_items: no skill message yet - shown empty"),
                }
            }
        }
    }
}

/// The skill site, inside a HUD step on this thread (`Registers.rsp` is the site's rsp: ilhook's trampoline starts with
/// push rsp). A capture reads the chosen pair; a swap first stores the game's empty pair (0, null row: what
/// `0x140D54180` stores, [`SKILL_EMPTY_PROLOGUE`]), then, for a skill with an id, calls the game's lookup on the same pair (it stores the id and
/// the row it finds, or a null row). Every other call of the site (no HUD step of ours running) is left as it is.
fn on_skill_site(regs: *mut Registers) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(step) = SKILL_STEP.with(Cell::get) else { return };
        // SAFETY: ilhook's registers at the site, read only.
        let rsp = unsafe { (*regs).rsp } as usize;
        if rsp < 0x10000 {
            return;
        }
        let pair = rsp + SKILL_PAIR;
        match step {
            SkillStep::Capture => {
                // SAFETY: the HUD step's own pair in its live stack frame (the step is running: it called us).
                let (id, row) = unsafe { ((pair as *const i32).read_volatile(), ((pair + 8) as *const usize).read_volatile()) };
                SKILL_SEEN.with(|s| s.set(Some(if row == 0 { -1 } else { id })));
            }
            SkillStep::Swap(shown) => {
                // SAFETY: as above; the game's own empty pair, which the step's empty-box path already handles.
                unsafe {
                    (pair as *mut i32).write_volatile(SKILL_EMPTY_ID);
                    ((pair + 8) as *mut usize).write_volatile(0);
                }
                let base = BASE.load(Ordering::Relaxed);
                let mut found = false;
                if let ShownSkill::Id(id, _, _) = shown
                    && id >= 0
                    && base != 0
                    && crate::patch::field::<usize>(base + SKILL_PARAMS_OFFSET, 0) != 0
                {
                    // SAFETY: the byte-checked lookup with the shape the step itself uses on this same pair (pair
                    // address, id), on the game thread inside the step; the parameter repository it reads is set.
                    unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, i32)>(base + SKILL_LOOKUP_OFFSET)(pair, id) };
                    // SAFETY: as above.
                    found = unsafe { ((pair + 8) as *const usize).read_volatile() } != 0;
                }
                SKILL_FOUND.with(|s| s.set(Some(found)));
            }
        }
    }));
}

/// spectate_hud, each frame it shows a watched player's gauges: that player's FP (the spell slot's "not enough FP"
/// look), used from the next frame on.
pub fn set_watched_fp(chr: usize, fp: i32) {
    WATCHED_FP.store(i64::from(fp), Ordering::Relaxed);
    WATCHED_FP_CHR.store(chr, Ordering::Relaxed);
}

fn watched_fp(chr: usize) -> Option<i32> {
    let fp = WATCHED_FP.load(Ordering::Relaxed);
    (fp != NO_FP && WATCHED_FP_CHR.load(Ordering::Relaxed) == chr).then_some(fp as i32)
}

/// Which game's message belongs to the watched character: the only game that sent any; else the one already picked
/// for this character, while it is still known (a weapon switch reaches the two sources at different times, so a
/// mismatch must never swap the pick); else one whose weapons match the character's here.
fn pick_sender(senders: &[(u64, Items)], kept: Option<u64>, here: Option<(i32, i32)>) -> Option<u64> {
    if let [(only, _)] = senders {
        return Some(*only);
    }
    if let Some(k) = kept.filter(|k| senders.iter().any(|(s, _)| s == k)) {
        return Some(k);
    }
    let here = here?;
    senders.iter().find(|(_, i)| i.weapons() == here).map(|(s, _)| *s)
}

/// What the slots show: that game's latest message, else the last items shown for this character (a missing message
/// never empties a slot), else its weapons as this game holds them with no spell and no quick item (until its game's
/// first message arrives).
fn resolve(message: Option<Items>, last: Option<Items>, here: Option<(i32, i32)>) -> Option<Items> {
    message.or(last).or_else(|| here.map(|(right, left)| Items { slots: [weapon(right), weapon(left), (-1, 0), (-1, 0)], ammo: None }))
}

/// The watched character's weapons as this game holds them (packet 0x0C keeps them current).
fn here(chr: usize) -> Option<(i32, i32)> {
    let pgd = crate::patch::field::<usize>(chr, std::mem::offset_of!(eldenring::cs::PlayerIns, player_game_data));
    equipment(pgd).map(|(r, l, _)| (r, l))
}

/// Destroys the kept descriptors (game thread).
fn release(cache: Cache) {
    let base = ready();
    if base == 0 {
        return;
    }
    for i in 0..cache.built {
        // SAFETY: a descriptor the game's builder made in our room, destroyed once by the game's destructor, outside
        // any HUD step.
        unsafe { std::mem::transmute::<usize, extern "win64" fn(usize)>(base + DESTROY_OFFSET)(cache.room() + i * DESC_SIZE) };
    }
}

fn release_cache() {
    if let Some(c) = CACHE.with(|c| c.borrow_mut().take()) {
        release(c);
    }
}

/// Builds the four descriptors for `items` into `room`, then the two ammo slots' when the watched HUD shows ammo; returns
/// how many were built.
fn build(base: usize, items: &Items, room: usize) -> usize {
    let handle = 0u32;
    let ammo = items.ammo.filter(|a| a.shown).map(|a| a.slots);
    let all: Vec<(i32, i32)> = items.slots.iter().copied().chain(ammo.into_iter().flatten()).collect();
    for (i, &(id, count)) in all.iter().enumerate() {
        let d = room + i * DESC_SIZE;
        // SAFETY: byte-checked game builders, with the shapes the HUD step uses (descriptor room, item id, count,
        // gaitem handle 0 = no inventory lookup), on the game thread outside any HUD step.
        unsafe {
            if id != -1 {
                std::mem::transmute::<usize, extern "win64" fn(usize, *const i32, i32, *const u32) -> usize>(base + BUILD_OFFSET)(
                    d,
                    &id,
                    count.max(0),
                    &handle,
                );
            } else {
                std::mem::transmute::<usize, extern "win64" fn(usize) -> usize>(base + EMPTY_OFFSET)(d);
            }
        }
    }
    all.len()
}

/// The kept descriptors for the watched character (rebuilt only when its items or the character change) and the FP
/// the spell slot is judged by.
fn prepare(base: usize, hud: usize, chr: usize) -> Option<(usize, i32, AmmoShow)> {
    let ammo_on = crate::solo_rules::live_spectate_ammo();
    let show = |items: &Items| ammo_show(ammo_on, items.ammo);
    let fp = match watched_fp(chr) {
        Some(fp) => fp,
        None => crate::sdk::with_active_main_player(|p| {
            let data = crate::patch::field::<usize>(crate::patch::field::<usize>(p as *mut eldenring::cs::PlayerIns as usize, 0x190), 0);
            crate::patch::field::<i32>(data, 0x148)
        })?,
    };
    let generation = RECEIVED_GEN.load(Ordering::Relaxed);
    let mut slot = CACHE.with(|c| c.borrow_mut().take());
    let same = slot.as_ref().filter(|c| c.chr == chr && c.hud == hud);
    if let Some(c) = same
        && c.generation == generation
        && !(c.from_here && c.checked.elapsed() >= POLL_EVERY)
    {
        let (room, ammo) = (c.room(), show(&c.items));
        CACHE.with(|cell| *cell.borrow_mut() = slot);
        return Some((room, fp, ammo));
    }
    let (kept, last) = (same.and_then(|c| c.sender), same.map(|c| c.items));
    let senders: Vec<(u64, Items)> =
        RECEIVED.lock().ok().and_then(|r| r.as_ref().map(|m| m.iter().map(|(s, i)| (*s, *i)).collect())).unwrap_or_default();
    let here_now = here(chr);
    let sender = pick_sender(&senders, kept, here_now);
    let message = sender.and_then(|s| senders.iter().find(|(id, _)| *id == s)).map(|(_, i)| *i);
    // The last items from a message are kept; items from this game's copy are looked at again.
    let last_kept = same.filter(|c| !c.from_here).map(|c| c.items);
    let from_here = message.is_none() && last_kept.is_none();
    let Some(items) = resolve(message, last_kept, here_now).or(last) else {
        if let Some(old) = slot.take() {
            release(old);
        }
        return None;
    };
    if let Some(c) = slot.as_mut().filter(|c| c.chr == chr && c.hud == hud && c.items == items) {
        c.generation = generation;
        c.sender = sender;
        c.from_here = from_here;
        c.checked = Instant::now();
        let (room, ammo) = (c.room(), show(&c.items));
        CACHE.with(|cell| *cell.borrow_mut() = slot);
        return Some((room, fp, ammo));
    }
    // Spec 2026-12-09/12 decision 2 (reserved): each watched slot that changed its item is logged.
    if let Some(old) = last {
        highlight_lines(&old, &items);
    }
    if let Some(old) = slot.take() {
        release(old);
    }
    let room: Box<[Desc; 6]> = Box::new(std::array::from_fn(|_| Desc([0; DESC_SIZE])));
    let mut cache = Cache { chr, hud, generation, sender, items, from_here, checked: Instant::now(), room, built: 0 };
    cache.built = build(base, &items, cache.room());
    if LOGS.fetch_add(1, Ordering::Relaxed) < 100 {
        let list = SLOTS.iter().zip(items.slots).map(|((_, name), (id, n))| format!("{name} {id:#x} x{n}")).collect::<Vec<_>>();
        log::info!(
            "spectate_items: the HUD shows the watched player's items ({}): {}; ammo of the watched player {}",
            if from_here { "weapons as this game holds them; no message yet" } else { "its game's message" },
            list.join(", "),
            if ammo_on { ammo_text(items.ammo) } else { "not shown (spectate_ammo off: this player's own)".to_string() }
        );
    }
    let (room, ammo) = (cache.room(), show(&cache.items));
    CACHE.with(|cell| *cell.borrow_mut() = Some(cache));
    Some((room, fp, ammo))
}

/// The watched slots whose item changed (spec 2026-12-09/12 decision 2, reserved: no highlight is started).
fn highlight_lines(old: &Items, new: &Items) {
    let ammo = |i: &Items| i.ammo.filter(|a| a.shown).map(|a| a.slots);
    let names = SLOTS.iter().map(|(_, n)| *n).chain(["ammo 1", "ammo 2"]);
    let olds = old.slots.iter().map(|s| Some(*s)).chain(ammo(old).map_or([None, None], |a| [Some(a[0]), Some(a[1])]));
    let news = new.slots.iter().map(|s| Some(*s)).chain(ammo(new).map_or([None, None], |a| [Some(a[0]), Some(a[1])]));
    for ((name, o), n) in names.zip(olds).zip(news) {
        let Some(n) = n else { continue };
        if slot_changed(o, n) && crate::door_watch::take_line(&HIGHLIGHT_LOGS, HIGHLIGHT_LINES, "spectate_items: slot change lines") {
            log::info!(
                "spectate_items: watched slot {name} changed ({:#x} -> {:#x}) - no change highlight (spectate_swap_highlight is reserved, PORT item 169)",
                o.map_or(-1, |o| o.0),
                n.0
            );
        }
    }
}

/// spectate_hud's HUD step hook. Spectating: the step runs with the kept descriptors handed to its four slot calls,
/// then the bytes with no counterpart for the watched player are cleared. Otherwise: the step runs as the game's, and
/// this player's four items are read from its own calls.
pub fn around_hud_step(hud: usize, step: impl FnOnce() -> u64) -> u64 {
    let spectating = crate::boss_rules::spectating();
    let watched = spectating.filter(|_| crate::solo_rules::live_spectate_hud());
    // The skill box has its own hook, state and switch, so it depends neither on the items' functions and their
    // preparation nor on `spectate_hud` (only on the spectate target and `spectate_skill`).
    let skill = if hud < 0x10000 { None } else { catch_unwind(AssertUnwindSafe(|| skill_begin(spectating))).ok().flatten() };
    let ret = items_around_hud_step(hud, watched, step);
    if let Some(s) = skill {
        let _ = catch_unwind(AssertUnwindSafe(|| skill_end(hud, s)));
    }
    ret
}

/// [`around_hud_step`] for the four item slots.
fn items_around_hud_step(hud: usize, watched: Option<usize>, step: impl FnOnce() -> u64) -> u64 {
    let base = ready();
    if base == 0 || hud < 0x10000 || FORMAT_HOOKED.load(Ordering::Relaxed) == 0 || !crate::solo_rules::live_spectate_items() {
        let _ = catch_unwind(release_cache);
        return step();
    }
    let swap = watched.and_then(|chr| catch_unwind(AssertUnwindSafe(|| prepare(base, hud, chr))).ok().flatten());
    if swap.is_none() {
        let _ = catch_unwind(release_cache);
    }
    match swap {
        Some((room, fp, ammo)) => {
            STEP_PGD.with(|p| p.set(0));
            AMMO_SWAPPED.with(|a| a.set(0));
            STEP.with(|s| s.set(Some(Step::Swap { hud, room, fp, ammo })));
        }
        None => {
            CAPTURE.with(|c| c.set([None; 4]));
            AMMO_CAPTURE.with(|c| c.set([None; 2]));
            STEP.with(|s| s.set(Some(Step::Capture { hud })));
        }
    }
    let ret = step();
    STEP.with(|s| s.set(None));
    if let Some((room, fp, ammo)) = swap {
        let _ = catch_unwind(AssertUnwindSafe(|| ammo_after_step(base, hud, room, fp, ammo)));
    }
    if swap.is_some() {
        for (slot, _) in SLOTS {
            // SAFETY: the HUD's own bytes, right after the HUD step wrote them, on the game thread; the HUD reads them
            // later in the same frame.
            unsafe { ((hud + slot + MISSING) as *mut u8).write_volatile(0) };
        }
        for off in NEXT_ICONS {
            // SAFETY: as above.
            unsafe { ((hud + off) as *mut u8).write_volatile(0) };
        }
    } else {
        let _ = catch_unwind(AssertUnwindSafe(|| finish_capture(hud)));
        let _ = catch_unwind(AssertUnwindSafe(|| slot_probe_step(hud)));
    }
    ret
}

/// After a spectating HUD step (spec 2026-12-09/12 decision 1): the ammo element shows the watched player's two slots
/// (formatted here with the step's own PlayerGameData when the step did not format them: this player shows no ammo of
/// its own), or is hidden; with `spectate_ammo` off it stays the step's.
fn ammo_after_step(base: usize, hud: usize, room: usize, fp: i32, ammo: AmmoShow) {
    match ammo {
        AmmoShow::Own => {}
        AmmoShow::Hidden => {
            // SAFETY: the HUD's own ammo shown byte, right after the step wrote it, on the game thread.
            unsafe { ((hud + AMMO_SHOWN) as *mut u8).write_volatile(0) };
        }
        AmmoShow::Watched(_) => {
            let swapped = AMMO_SWAPPED.with(Cell::get);
            let pgd = STEP_PGD.with(Cell::get);
            let mut done = swapped;
            for (j, slot) in AMMO_SLOTS.iter().enumerate() {
                if swapped & (1 << j) != 0 || pgd < 0x10000 {
                    continue;
                }
                // SAFETY: the byte-checked slot formatter, called with the shapes the step's own ammo loop uses (the
                // slot, select 0, usable, the descriptor, FP, the PlayerGameData the step passed it this frame), after
                // the step on the same thread; the formatter keeps no state; our hook on it does nothing outside a step.
                unsafe {
                    std::mem::transmute::<usize, extern "win64" fn(usize, u8, u8, usize, i32, usize) -> u64>(base + FORMAT_OFFSET)(
                        hud + slot,
                        0,
                        1,
                        room + (4 + j) * DESC_SIZE,
                        fp,
                        pgd,
                    )
                };
                done |= 1 << j;
            }
            // SAFETY: as above (the shown byte).
            unsafe { ((hud + AMMO_SHOWN) as *mut u8).write_volatile(u8::from(done == 3)) };
            if done == 3
                && swapped != 3
                && AMMO_FORMATTED_LOGGED.swap(1, Ordering::Relaxed) == 0
                && crate::door_watch::take_line(&AMMO_LOGS, AMMO_LINES, "spectate_items: ammo lines")
            {
                log::info!("spectate_items: the watched player's ammo formatted after the HUD step (this player shows no ammo of its own)");
            }
        }
    }
}

static AMMO_FORMATTED_LOGGED: AtomicU32 = AtomicU32::new(0);

/// After a HUD step that was not spectating: this player's four items (and its ammo element) as the game formatted
/// them (OWN is locked only when they changed).
fn finish_capture(hud: usize) {
    let seen = CAPTURE.with(Cell::get);
    let [Some(a), Some(b), Some(c), Some(d)] = seen else { return };
    let ac = AMMO_CAPTURE.with(Cell::get);
    let shown = crate::patch::field::<u8>(hud, AMMO_SHOWN) != 0;
    let ammo = Ammo { shown: shown && ac.iter().all(Option::is_some), slots: [ac[0].unwrap_or((-1, 0)), ac[1].unwrap_or((-1, 0))] };
    let items = Items { slots: [a, b, c, d], ammo: Some(ammo) };
    OWN_AT_MS.store(now_ms(), Ordering::Relaxed);
    let before = LAST_CAPTURE.with(Cell::get);
    if before == Some(items) {
        return;
    }
    LAST_CAPTURE.with(|l| l.set(Some(items)));
    if let Some(old) = before {
        slot_probe_start(hud, &old, &items);
    }
    if let Ok(mut o) = OWN.lock() {
        *o = Some(items);
    }
    if CAPTURE_LOGGED.fetch_add(1, Ordering::Relaxed) == 0 {
        log::info!("spectate_items: this player's items are read from its own HUD step ({})", encode(&items));
    }
}

/// The own-slot byte probe's start: the first slot whose item changed this frame (one probe at a time).
fn slot_probe_start(hud: usize, old: &Items, new: &Items) {
    if SLOT_PROBE_LOGS.load(Ordering::Relaxed) >= SLOT_PROBE_LINES || SLOT_PROBE.with(|p| p.try_borrow().map(|p| p.is_some()).unwrap_or(true)) {
        return;
    }
    let Some(i) = (0..4).find(|&i| slot_changed(Some(old.slots[i]), new.slots[i])) else { return };
    let (slot, name) = SLOTS[i];
    let last = slot_bytes(hud, slot);
    SLOT_PROBE.with(|p| {
        *p.borrow_mut() = Some(SlotProbe { slot, name, change: (old.slots[i], new.slots[i]), until: Instant::now() + SLOT_PROBE_FOR, last, moved: Vec::new() })
    });
}

fn slot_bytes(hud: usize, slot: usize) -> Vec<u8> {
    (0..SLOT_BYTES).map(|o| crate::patch::field::<u8>(hud, slot + o)).collect()
}

/// After each own HUD step: the probed slot's bytes against last frame's; after a second, one line with the offsets
/// that moved (how often).
fn slot_probe_step(hud: usize) {
    SLOT_PROBE.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else { return };
        let Some(p) = guard.as_mut() else { return };
        let now = slot_bytes(hud, p.slot);
        for (o, (a, b)) in p.last.iter().zip(&now).enumerate() {
            if a != b {
                match p.moved.iter().position(|(off, _)| usize::from(*off) == o) {
                    Some(k) => p.moved[k].1 += 1,
                    None if p.moved.len() < 32 => p.moved.push((o as u16, 1)),
                    None => {}
                }
            }
        }
        p.last = now;
        if Instant::now() < p.until {
            return;
        }
        let Some(p) = guard.take() else { return };
        if crate::door_watch::take_line(&SLOT_PROBE_LOGS, SLOT_PROBE_LINES, "spectate_items: own slot byte probe") {
            let list: Vec<String> = p.moved.iter().map(|(o, n)| format!("+{o:#x} x{n}")).collect();
            log::info!(
                "spectate_items: own slot {} changed ({:#x} -> {:#x}): bytes that moved in the next {} ms: {}",
                p.name,
                p.change.0.0,
                p.change.1.0,
                SLOT_PROBE_FOR.as_millis(),
                if list.is_empty() { "none".to_string() } else { list.join(", ") }
            );
        }
    });
}

/// The slot formatter's entry, inside a HUD step on this thread: a capture reads the game's own descriptor for one of
/// the four slots or the two ammo slots (item id and count); a swap gives that call the kept descriptor, "usable" and
/// the watched FP (an ammo slot only when the watched player's ammo is shown). Every other call is left as it is.
fn on_format(regs: *mut Registers) {
    let Some(step) = STEP.with(Cell::get) else { return };
    // SAFETY: ilhook's registers at the formatter's entry, ours to read or change before it runs.
    let r = unsafe { &mut *regs };
    let hud = match step {
        Step::Capture { hud } | Step::Swap { hud, .. } => hud,
    };
    if let Step::Swap { .. } = step
        && r.rsp != 0
    {
        STEP_PGD.with(|p| p.set(crate::patch::field::<usize>(r.rsp as usize, FORMAT_PGD_ARG)));
    }
    let off = (r.rcx as usize).wrapping_sub(hud);
    if let Some(j) = AMMO_SLOTS.iter().position(|s| *s == off) {
        on_format_ammo(r, step, j);
        return;
    }
    let Some(i) = SLOTS.iter().position(|(slot, _)| off == *slot) else { return };
    match step {
        Step::Capture { .. } => {
            let d = r.r9 as usize;
            if d >= 0x10000 {
                let item = (crate::patch::field::<i32>(d, 0x4c), crate::patch::field::<i32>(d, 0x54));
                CAPTURE.with(|c| {
                    let mut seen = c.get();
                    seen[i] = Some(item);
                    c.set(seen);
                });
            }
        }
        Step::Swap { room, fp, .. } => {
            r.r9 = (room + i * DESC_SIZE) as u64;
            r.r8 = 1;
            if r.rsp != 0 {
                // SAFETY: the formatter's fifth argument (FP, a dword) in its own argument area at entry rsp+0x28.
                unsafe { ((r.rsp as usize + 0x28) as *mut i32).write_volatile(fp) };
            }
        }
    }
}

/// [`on_format`] for ammo slot `j`.
fn on_format_ammo(r: &mut Registers, step: Step, j: usize) {
    match step {
        Step::Capture { .. } => {
            let d = r.r9 as usize;
            if d >= 0x10000 {
                let item = (crate::patch::field::<i32>(d, 0x4c), crate::patch::field::<i32>(d, 0x54));
                AMMO_CAPTURE.with(|c| {
                    let mut seen = c.get();
                    seen[j] = Some(item);
                    c.set(seen);
                });
            }
        }
        Step::Swap { room, fp, ammo: AmmoShow::Watched(_), .. } => {
            r.r9 = (room + (4 + j) * DESC_SIZE) as u64;
            r.r8 = 1;
            if r.rsp != 0 {
                // SAFETY: as in on_format (the FP argument).
                unsafe { ((r.rsp as usize + 0x28) as *mut i32).write_volatile(fp) };
            }
            AMMO_SWAPPED.with(|a| a.set(a.get() | (1 << j)));
        }
        Step::Swap { .. } => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(right: i32, spell: i32) -> Items {
        Items { slots: [(right, 1), (7, 1), (spell, 1), (-1, 0)], ammo: None }
    }

    #[test]
    fn items_round_trip_as_text() {
        let i = Items { slots: [(2_000_000, 1), (31_000_000, 1), (0x4000_0FA0, 1), (0x4000_03E8, 12)], ammo: None };
        assert_eq!(decode(&encode(&i)), Some(i));
        let v2 = Items { ammo: Some(Ammo { shown: true, slots: [(50_000_000, 40), (-1, 0)] }), ..i };
        assert_eq!(decode(&encode(&v2)), Some(v2));
        assert_eq!(decode("1 2 3 4 5"), None);
        assert_eq!(decode("1 2 3 4 5 6 7 8 9"), None);
        assert_eq!(decode("1 2 x 4 5 6 7 8"), None);
    }

    #[test]
    fn the_watched_players_game_stays_picked_through_a_weapon_switch() {
        let (a, b) = (items(100, 1), items(200, 2));
        // Two players sent; the watched character holds weapon 100 here: game 1 is picked.
        assert_eq!(pick_sender(&[(1, a), (2, b)], None, Some((100, 7))), Some(1));
        // It switches weapons: this game's copy says 300 before its message does. The pick stays.
        assert_eq!(pick_sender(&[(1, a), (2, b)], Some(1), Some((300, 7))), Some(1));
        // With one sender, it is that one whatever the weapons say.
        assert_eq!(pick_sender(&[(2, b)], None, Some((999, 7))), Some(2));
        // Nothing matches yet with two senders: no pick.
        assert_eq!(pick_sender(&[(1, a), (2, b)], None, Some((300, 7))), None);
    }

    #[test]
    fn a_slot_never_falls_back_once_items_were_shown() {
        let last = items(100, 5);
        // No message this frame: the last items stay, spell included.
        assert_eq!(resolve(None, Some(last), Some((100, 7))), Some(last));
        // A message replaces them.
        assert_eq!(resolve(Some(items(200, 6)), Some(last), Some((100, 7))), Some(items(200, 6)));
        // Before any message: the weapons as this game holds them, no spell or quick item.
        let bare = Items { slots: [(100, 1), (7, 1), (-1, 0), (-1, 0)], ammo: None };
        assert_eq!(resolve(None, None, Some((100, 7))), Some(bare));
        // A failed read of this game's copy keeps the last items too.
        assert_eq!(resolve(None, Some(last), None), Some(last));
        assert_eq!(resolve(None, None, None), None);
    }

    #[test]
    fn a_new_watch_resends_and_an_unchanged_skill_is_not_resent() {
        let a = Skill { id: 2_400, grey: 0, short: 0 };
        let b = Skill { id: 3_100, grey: 0, short: 1 };
        let long = Some(Duration::from_secs(5));
        // The first skill of a session goes out.
        assert_eq!(skill_to_send(true, Some(a), None, None), Some(a));
        // Unchanged: not re-sent, however long ago.
        assert_eq!(skill_to_send(false, Some(a), Some(a), long), None);
        // A new watch sends it again.
        assert_eq!(skill_to_send(true, Some(a), Some(a), long), Some(a));
        // A change: sent, but at most 4 a second.
        assert_eq!(skill_to_send(false, Some(b), Some(a), Some(Duration::from_millis(100))), None);
        assert_eq!(skill_to_send(false, Some(b), Some(a), Some(SKILL_SEND_EVERY)), Some(b));
        // A new watch inside the 250 ms: held, and (the caller forgot the last one) sent on a later tick.
        assert_eq!(skill_to_send(true, Some(a), Some(a), Some(Duration::from_millis(100))), None);
        assert_eq!(skill_to_send(false, Some(a), None, Some(SKILL_SEND_EVERY)), Some(a));
        // Nothing read yet: nothing sent.
        assert_eq!(skill_to_send(true, None, None, None), None);
    }

    #[test]
    fn the_skill_follows_the_items_pick_and_never_guesses() {
        // The items picked game 1, which sent a skill: game 1.
        assert_eq!(pick_skill_sender(&[1, 2], Some(1)), Some(1));
        // The items picked game 3, which sent none yet: no skill (never another game's).
        assert_eq!(pick_skill_sender(&[1, 2], Some(3)), None);
        // No items pick: the only game that sent one, else none.
        assert_eq!(pick_skill_sender(&[2], None), Some(2));
        assert_eq!(pick_skill_sender(&[1, 2], None), None);
        assert_eq!(pick_skill_sender(&[], None), None);
    }

    /// Build 22 review: a skill message from before this player's death (a third player watched earlier, a player who
    /// left, another session's partner) is not this watch's, so the only-sender rule never picks it; and a skill shown
    /// from one game is dropped once the items name another.
    #[test]
    fn an_old_skill_message_is_never_the_watched_players() {
        let (a, b) = (Skill { id: 2_400, grey: 0, short: 0 }, Skill { id: 3_100, grey: 0, short: 1 });
        // B's message came at 1000 ms (another player's watch), this player was last alive at 5000 ms, H's at 5200 ms.
        let all = [(2, b, 1_000), (1, a, 5_200)];
        assert_eq!(skill_candidates(&all, 5_000, None), vec![(1, a)]);
        assert_eq!(skill_candidates(&all[..1], 5_000, None), vec![], "only B's old message: none (the box stays empty)");
        let senders: Vec<u64> = skill_candidates(&all[..1], 5_000, None).iter().map(|(s, _)| *s).collect();
        assert_eq!(pick_skill_sender(&senders, None), None);
        // Never seen alive: every message counts.
        assert_eq!(skill_candidates(&all, 0, None).len(), 2);
        // An items pick names the game: its message counts whatever its age (H watched since another player's death).
        let senders: Vec<u64> = skill_candidates(&all, 6_000, Some(1)).iter().map(|(s, _)| *s).collect();
        assert_eq!(pick_skill_sender(&senders, Some(1)), Some(1));
        // A shown skill from B is kept with no items pick or with B picked, dropped when the items pick H.
        assert_eq!(kept_skill(Some((b, 2)), None), Some(b));
        assert_eq!(kept_skill(Some((b, 2)), Some(2)), Some(b));
        assert_eq!(kept_skill(Some((b, 2)), Some(1)), None);
        assert_eq!(kept_skill(None, Some(1)), None);
    }

    #[test]
    fn the_skill_progress_kind_is_free() {
        let others = [
            KIND_ITEMS,
            crate::spectate_hud::KIND_VITALS,
            crate::spectate_hud::KIND_WATCHING,
            crate::show_players::KIND_LOADED,
            crate::follow_host::KIND_MOVED,
            crate::session_flow::KIND_SESSION,
            crate::respawn_target::KIND_SPOT,
            crate::net_watch::KIND_LOADING,
            crate::cutscene_watch::KIND_SCENE_END,
            crate::travel::KIND_TRAVEL,
            crate::travel::KIND_TRAVEL_START,
            crate::talk_sync::KIND_LINE,
            crate::talk_sync::KIND_END,
            crate::solo_rules::KIND_OWNERS_PLEASE,
            crate::instant_join::KIND_REST,
            crate::ending::KIND_ENDING,
            crate::items_both::KIND_TREASURE,
            crate::items_both::KIND_EVENT_LOT,
            crate::grace_map::KIND_GRACE_MAP,
            unseamless_core::protocol::progress_kind::GRACE,
        ];
        assert_eq!(KIND_SKILL, 34);
        assert!(!others.contains(&KIND_SKILL));
        // flag_sync's own kinds lie in 2..=31 and 40..=47.
        assert!(!(2..=33).contains(&KIND_SKILL) && !(40..=47).contains(&KIND_SKILL));
    }

    #[test]
    fn the_skill_site_guard_covers_the_stolen_bytes() {
        // ilhook's jump is 14 bytes; the four instructions at the site are 8 + 3 + 2 + 1 = 14 bytes, all inside the
        // guard, and the guard's bytes are those instructions (no relative ones).
        assert!(SKILL_SITE_PROLOGUE.len() >= 14);
        assert_eq!(&SKILL_SITE_PROLOGUE[..8], &[0x49, 0x8B, 0x84, 0x24, 0x90, 0x01, 0x00, 0x00]);
        assert_eq!(&SKILL_SITE_PROLOGUE[8..14], &[0x48, 0x8B, 0x08, 0x8B, 0xC7, 0x99]);
        // The lookup's guard ends with its rip-relative read of the repository global (0x140D541C3 + 7 + disp).
        let disp = i32::from_le_bytes(SKILL_LOOKUP_PROLOGUE[38..42].try_into().unwrap());
        assert_eq!(SKILL_LOOKUP_OFFSET + 0x23 + 7 + disp as usize, SKILL_PARAMS_OFFSET);
        assert_eq!(SKILL_RELEASE_PROLOGUE, [0xC2, 0x00, 0x00]);
    }

    #[test]
    fn the_swap_stores_the_games_own_empty_pair() {
        // 0x140D54180: `xor eax,eax` (33 C0), `mov [rcx],eax` (89 01), `mov [rcx+8],rax` (48 89 41 08): id 0, row null.
        assert_eq!(&SKILL_EMPTY_PROLOGUE[..2], &[0x33, 0xC0]);
        assert_eq!(&SKILL_EMPTY_PROLOGUE[2..4], &[0x89, 0x01]);
        assert_eq!(&SKILL_EMPTY_PROLOGUE[4..8], &[0x48, 0x89, 0x41, 0x08]);
        assert_eq!(SKILL_EMPTY_ID, 0);
    }

    /// Spec 2026-12-09/12: the ammo element's slots follow the four item slots' pattern (the step's loop: +0x750, stride
    /// 0x148) and lie past every other slot this module writes; the room holds the four items and the two ammo slots.
    #[test]
    fn the_ammo_slots_are_the_steps_loop() {
        assert_eq!(AMMO_SLOTS, [0x750, 0x898]);
        assert!(AMMO_SHOWN < AMMO_SLOTS[0] && SLOTS.iter().all(|(s, _)| *s < AMMO_SHOWN));
        assert_eq!(std::mem::size_of::<[Desc; 6]>(), 6 * DESC_SIZE);
        assert_eq!(ammo_text(None), "hidden (its game sends version 1 or none read)");
        assert_eq!(ammo_text(Some(Ammo { shown: false, slots: [(-1, 0); 2] })), "hidden (none)");
        assert_eq!(ammo_text(Some(Ammo { shown: true, slots: [(0x10, 5), (-1, 0)] })), "shown (0x10 x5, 0xffffffff x0)");
    }

    #[test]
    fn the_skill_box_follows_its_own_switch_not_the_hud_one() {
        // Not spectating: capture this player's own box, whatever the switch.
        assert_eq!(skill_mode(None, true), Some(None));
        assert_eq!(skill_mode(None, false), Some(None));
        // Spectating: the watched player's skill with `spectate_skill` on; the step left alone with it off.
        assert_eq!(skill_mode(Some(0x1234_0000), true), Some(Some(0x1234_0000)));
        assert_eq!(skill_mode(Some(0x1234_0000), false), None);
    }
}
