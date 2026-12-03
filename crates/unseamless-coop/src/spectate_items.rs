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

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use ilhook::x64::{CallbackOption, HookFlags, Registers, hook_closure_jmp_back};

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

/// The four HUD slots (offset in the HUD, name), in the order of [`Items::slots`].
const SLOTS: [(usize, &str); 4] = [(0x4B0, "right weapon"), (0x600, "left weapon"), (0xD0, "spell"), (0x2C0, "quick item")];
/// A slot's "not in the inventory" byte.
const MISSING: usize = 0x141;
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

thread_local! {
    /// Set on the game thread for the length of one HUD step only.
    static STEP: Cell<Option<Step>> = const { Cell::new(None) };
    /// The four slots' (id, count) as the HUD step formats them this frame (not spectating).
    static CAPTURE: Cell<[Option<(i32, i32)>; 4]> = const { Cell::new([None; 4]) };
    static LAST_CAPTURE: Cell<Option<Items>> = const { Cell::new(None) };
    /// The spectator's built descriptors (game thread only).
    static CACHE: RefCell<Option<Cache>> = const { RefCell::new(None) };
}

/// What the formatter hook does inside the current HUD step.
#[derive(Clone, Copy)]
enum Step {
    /// Not spectating: read this player's own four items.
    Capture { hud: usize },
    /// Spectating: hand each slot the kept descriptor.
    Swap { hud: usize, room: usize, fp: i32 },
}

/// A player's four bottom-left items, in [`SLOTS`] order: (item id as the HUD's descriptor holds it, count); id -1 = none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Items {
    slots: [(i32, i32); 4],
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
    room: Box<[Desc; 4]>,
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

fn encode(i: &Items) -> String {
    i.slots.iter().map(|(id, n)| format!("{id} {n}")).collect::<Vec<_>>().join(" ")
}

fn decode(text: &str) -> Option<Items> {
    let p: Vec<i32> = text.split_whitespace().map(|v| v.parse().ok()).collect::<Option<_>>()?;
    let p = <[i32; 8]>::try_from(p).ok()?;
    Some(Items { slots: [(p[0], p[1]), (p[2], p[3]), (p[4], p[5]), (p[6], p[7])] })
}

fn code_reads(site: usize, expected: &[u8]) -> bool {
    // SAFETY: reading our own process's code bytes.
    (0..expected.len()).all(|i| unsafe { ((site + i) as *const u8).read_volatile() } == expected[i])
}

/// Byte checks of the game functions used here, and the formatter's entry hook (done once at install).
pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let _ = now_ms();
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
    match unsafe { hook_closure_jmp_back(site, on_format, CallbackOption::None, HookFlags::empty()) } {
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
    Some(Items { slots: [weapon(right), weapon(left), spell, own_quick(base, pgd)] })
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
    message.or(last).or_else(|| here.map(|(right, left)| Items { slots: [weapon(right), weapon(left), (-1, 0), (-1, 0)] }))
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

/// Builds the four descriptors for `items` into `room`; returns how many were built.
fn build(base: usize, items: &Items, room: usize) -> usize {
    let handle = 0u32;
    for (i, &(id, count)) in items.slots.iter().enumerate() {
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
    items.slots.len()
}

/// The kept descriptors for the watched character (rebuilt only when its items or the character change) and the FP
/// the spell slot is judged by.
fn prepare(base: usize, hud: usize, chr: usize) -> Option<(usize, i32)> {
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
        let room = c.room();
        CACHE.with(|cell| *cell.borrow_mut() = slot);
        return Some((room, fp));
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
        let room = c.room();
        CACHE.with(|cell| *cell.borrow_mut() = slot);
        return Some((room, fp));
    }
    if let Some(old) = slot.take() {
        release(old);
    }
    let room: Box<[Desc; 4]> = Box::new(std::array::from_fn(|_| Desc([0; DESC_SIZE])));
    let mut cache = Cache { chr, hud, generation, sender, items, from_here, checked: Instant::now(), room, built: 0 };
    cache.built = build(base, &items, cache.room());
    if LOGS.fetch_add(1, Ordering::Relaxed) < 100 {
        let list = SLOTS.iter().zip(items.slots).map(|((_, name), (id, n))| format!("{name} {id:#x} x{n}")).collect::<Vec<_>>();
        log::info!(
            "spectate_items: the HUD shows the watched player's items ({}): {}",
            if from_here { "weapons as this game holds them; no message yet" } else { "its game's message" },
            list.join(", ")
        );
    }
    let room = cache.room();
    CACHE.with(|cell| *cell.borrow_mut() = Some(cache));
    Some((room, fp))
}

/// spectate_hud's HUD step hook. Spectating: the step runs with the kept descriptors handed to its four slot calls,
/// then the bytes with no counterpart for the watched player are cleared. Otherwise: the step runs as the game's, and
/// this player's four items are read from its own calls.
pub fn around_hud_step(hud: usize, step: impl FnOnce() -> u64) -> u64 {
    let base = ready();
    if base == 0 || hud < 0x10000 || FORMAT_HOOKED.load(Ordering::Relaxed) == 0 || !crate::solo_rules::live_spectate_items() {
        let _ = catch_unwind(release_cache);
        return step();
    }
    let watched = crate::boss_rules::spectating().filter(|_| crate::solo_rules::live_spectate_hud());
    let swap = watched.and_then(|chr| catch_unwind(AssertUnwindSafe(|| prepare(base, hud, chr))).ok().flatten());
    if swap.is_none() {
        let _ = catch_unwind(release_cache);
    }
    match swap {
        Some((room, fp)) => STEP.with(|s| s.set(Some(Step::Swap { hud, room, fp }))),
        None => {
            CAPTURE.with(|c| c.set([None; 4]));
            STEP.with(|s| s.set(Some(Step::Capture { hud })));
        }
    }
    let ret = step();
    STEP.with(|s| s.set(None));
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
        let _ = catch_unwind(finish_capture);
    }
    ret
}

/// After a HUD step that was not spectating: this player's four items as the game formatted them (OWN is locked only
/// when they changed).
fn finish_capture() {
    let seen = CAPTURE.with(Cell::get);
    let [Some(a), Some(b), Some(c), Some(d)] = seen else { return };
    let items = Items { slots: [a, b, c, d] };
    OWN_AT_MS.store(now_ms(), Ordering::Relaxed);
    if LAST_CAPTURE.with(Cell::get) == Some(items) {
        return;
    }
    LAST_CAPTURE.with(|l| l.set(Some(items)));
    if let Ok(mut o) = OWN.lock() {
        *o = Some(items);
    }
    if CAPTURE_LOGGED.fetch_add(1, Ordering::Relaxed) == 0 {
        log::info!("spectate_items: this player's items are read from its own HUD step ({})", encode(&items));
    }
}

/// The slot formatter's entry, inside a HUD step on this thread: a capture reads the game's own descriptor for one of
/// the four slots (item id and count); a swap gives that call the kept descriptor, "usable" and the watched FP. Every
/// other call is left as it is.
fn on_format(regs: *mut Registers) {
    let Some(step) = STEP.with(Cell::get) else { return };
    // SAFETY: ilhook's registers at the formatter's entry, ours to read or change before it runs.
    let r = unsafe { &mut *regs };
    let hud = match step {
        Step::Capture { hud } | Step::Swap { hud, .. } => hud,
    };
    let Some(i) = SLOTS.iter().position(|(slot, _)| (r.rcx as usize).wrapping_sub(hud) == *slot) else { return };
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

#[cfg(test)]
mod tests {
    use super::*;

    fn items(right: i32, spell: i32) -> Items {
        Items { slots: [(right, 1), (7, 1), (spell, 1), (-1, 0)] }
    }

    #[test]
    fn items_round_trip_as_text() {
        let i = Items { slots: [(2_000_000, 1), (31_000_000, 1), (0x4000_0FA0, 1), (0x4000_03E8, 12)] };
        assert_eq!(decode(&encode(&i)), Some(i));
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
        let bare = Items { slots: [(100, 1), (7, 1), (-1, 0), (-1, 0)] };
        assert_eq!(resolve(None, None, Some((100, 7))), Some(bare));
        // A failed read of this game's copy keeps the last items too.
        assert_eq!(resolve(None, Some(last), None), Some(last));
        assert_eq!(resolve(None, None, None), None);
    }
}
