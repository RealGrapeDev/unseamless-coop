//! Fork (2026-12-02): co-op session items. Owner's rule 11: "Can we also create an item in game like how seamless
//! coop does it, to open the world, close the world for the host. and join and leave for the guest?"
//!
//! Static analysis of 2.7.2.0 (docs/PORT-2.7.2.0.md item 68):
//!
//! - **Rows.** The goods getter `0x140D3CCA0` binary-searches the param file's own lookup table, so a new id cannot be
//!   added without rebuilding the file; two cut, unobtainable goods rows are reused instead (first one that exists:
//!   host 8189 / 8192 / 8860, guest 8156 / 8181 / 8861). Each is a copy of row 100 (Tarnished's Furled Finger:
//!   reusable, usable alone and in multiplay) with `goodsType` 0, `refCategory` 0 and no ref id (the behaviour runner
//!   `0x1403C05C0` treats a category other than 1 bullet / 2 SpEffect as done with no effect), usable in every
//!   character type and in a session, never consumed, sold, dropped, stored or shared. In memory only; stamped
//!   again whenever a regulation re-apply put the rows back.
//! - **Text.** The goods name / info / caption getters `0x140D13430`, `0x140D134B0`, `0x140D133B0`, `0x140D13260`
//!   (`wchar_t*(MsgRepositoryImp*, id)`) answer our ids with our own strings.
//! - **Use.** On a use that completed, the TAE item event (65) handler calls PlayerIns vt+0x2C8 = `0x140654590(chr,
//!   &item)`; the local player's use of our item queues the action, run in [`tick`] on the game thread: host item =
//!   open the world (or close it while in a session), guest item = join (or leave).
//! - **Give.** `0x1405EBC80(0x40000000, id, 1)` once, when the inventory (`0x14024C560(PlayerGameData+0x408, &item)`)
//!   has none. Both players get both items (whoever hosts can change between sessions).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicUsize, Ordering};

use eldenring::cs::{EquipParamGoods, SoloParamRepository};
use ilhook::x64::{CallbackOption, HookFlags, Registers};
use unseamless_core::notifications::{DEFAULT_TOAST_SECS, Severity};

const HOST_CANDIDATES: [u32; 3] = [8189, 8192, 8860];
const GUEST_CANDIDATES: [u32; 3] = [8156, 8181, 8861];
/// Tarnished's Furled Finger: the donor row (reusable, usable alone and in multiplay).
const DONOR: u32 = 100;
/// Icons: the host item keeps the finger's; the guest item takes row 109's (logged at the stamp).
const GUEST_ICON_FROM: u32 = 109;
const GOODS: u32 = 0x4000_0000;

const WORLD_CHR_MAN_OFFSET: usize = 0x1_43d6_d018 - 0x1_4000_0000;
const GAME_DATA_MAN_OFFSET: usize = 0x1_43d6_4fb8 - 0x1_4000_0000;
const USE_OFFSET: usize = 0x1_4065_4590 - 0x1_4000_0000;
const USE_PROLOGUE: [u8; 16] = [0x40, 0x56, 0x57, 0x41, 0x56, 0x48, 0x83, 0xEC, 0x70, 0x48, 0xC7, 0x44, 0x24, 0x28, 0xFE, 0xFF];
const GIVE_OFFSET: usize = 0x1_405e_bc80 - 0x1_4000_0000;
const FIND_OFFSET: usize = 0x1_4024_c560 - 0x1_4000_0000;
const FIND_PROLOGUE: [u8; 12] = [0x40, 0x56, 0x48, 0x83, 0xEC, 0x20, 0x83, 0xCE, 0xFF, 0x83, 0x3A, 0xFF];
/// The goods name getter (the address check reads TEXT_PROLOGUE here; the other three are checked at install).
const TEXT_OFFSET: usize = 0x1_40d1_3430 - 0x1_4000_0000;
/// The text getters (name, name without fallback, info, caption), one shared prologue.
const TEXT_GETTERS: [(&str, usize, Text); 4] = [
    ("goods name", TEXT_OFFSET + 0x1_4000_0000, Text::Name),
    ("goods name (no fallback)", 0x1_40d1_34b0, Text::Name),
    ("goods info", 0x1_40d1_33b0, Text::Info),
    ("goods caption", 0x1_40d1_3260, Text::Caption),
];
const TEXT_PROLOGUE: [u8; 15] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x8B, 0xDA, 0x44, 0x8B, 0xCA];

#[derive(Clone, Copy)]
enum Text {
    Name,
    Info,
    Caption,
}

static BASE: AtomicUsize = AtomicUsize::new(0);
static ARMED: AtomicBool = AtomicBool::new(false);
/// The rows in use (0 = none found yet).
static HOST_ID: AtomicU32 = AtomicU32::new(0);
static GUEST_ID: AtomicU32 = AtomicU32::new(0);
/// A use waiting for the tick: 0 none, 1 host item, 2 guest item.
static USED: AtomicU8 = AtomicU8::new(0);
/// Whether the direct item give read as charted at install, before flag_sync hooked it (the items are given
/// only then).
static GIVE_OK: AtomicBool = AtomicBool::new(false);
static GIVE_REFUSED_LOGGED: AtomicBool = AtomicBool::new(false);
static TICKS: AtomicU32 = AtomicU32::new(0);
static STAMPS: AtomicU32 = AtomicU32::new(0);
static GIVES: AtomicU32 = AtomicU32::new(0);
static TEXT_LOGS: AtomicU32 = AtomicU32::new(0);

/// Whether the host closed its world (auto_session's host start waits while it is). The fact lives in
/// session_flow.rs since 2026-12-04.
pub fn world_closed() -> bool {
    crate::session_flow::world_closed()
}

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game singletons.
    unsafe { (addr as *const T).read_volatile() }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Our strings, built once and never freed (the game keeps the pointer for the frame).
struct Strings {
    host_open: Vec<u16>,
    host_close: Vec<u16>,
    host_info: Vec<u16>,
    host_caption: Vec<u16>,
    guest_join: Vec<u16>,
    guest_leave: Vec<u16>,
    guest_info: Vec<u16>,
    guest_caption: Vec<u16>,
    /// The names of the states session_flow.rs adds.
    host_opening: Vec<u16>,
    host_not_yours: Vec<u16>,
    guest_returning: Vec<u16>,
    guest_not_yours: Vec<u16>,
}

fn strings() -> &'static Strings {
    static S: OnceLock<Strings> = OnceLock::new();
    S.get_or_init(|| Strings {
        host_open: wide("Co-op: Open World"),
        host_close: wide("Co-op: Close World"),
        host_info: wide("Opens your world to your co-op partner, or closes it."),
        host_caption: wide(
            "Use it to open your world so your co-op partner can join you.\n\nUse it again while your world is open to \
             close it; your partner goes back to their own world.\n\nNot consumed. Added by Unseamless Co-op.",
        ),
        guest_join: wide("Co-op: Join World"),
        guest_leave: wide("Co-op: Leave World"),
        guest_info: wide("Joins your co-op partner's open world, or leaves it."),
        guest_caption: wide(
            "Use it to join your co-op partner once they have opened their world.\n\nUse it again while you are with \
             them to go back to your own world.\n\nNot consumed. Added by Unseamless Co-op.",
        ),
        host_opening: wide("Co-op: Opening World..."),
        host_not_yours: wide("Co-op: Open World (the host's item)"),
        guest_returning: wide("Co-op: Returning..."),
        guest_not_yours: wide("Co-op: Join World (your partner's item)"),
    })
}

/// The name session_flow.rs gives an item (1 host item, 2 guest item) in its current state.
fn flow_name(s: &'static Strings, which: u8) -> &'static Vec<u16> {
    use crate::session_flow::ItemName;
    match crate::session_flow::item_name(which) {
        ItemName::HostOpen => &s.host_open,
        ItemName::HostOpening => &s.host_opening,
        ItemName::HostClose => &s.host_close,
        ItemName::HostNotYours => &s.host_not_yours,
        ItemName::GuestJoin => &s.guest_join,
        ItemName::GuestReturning => &s.guest_returning,
        ItemName::GuestLeave => &s.guest_leave,
        ItemName::GuestNotYours => &s.guest_not_yours,
    }
}

fn in_session() -> bool {
    crate::coop::session_flags().in_session
}

fn text_for(id: u32, which: Text) -> Option<*const u16> {
    let s = strings();
    let host = HOST_ID.load(Ordering::Relaxed);
    let guest = GUEST_ID.load(Ordering::Relaxed);
    let v = if id != 0 && id == host {
        match which {
            Text::Name if crate::session_flow::active() => flow_name(s, 1),
            Text::Name if in_session() => &s.host_close,
            Text::Name => &s.host_open,
            Text::Info => &s.host_info,
            Text::Caption => &s.host_caption,
        }
    } else if id != 0 && id == guest {
        match which {
            Text::Name if crate::session_flow::active() => flow_name(s, 2),
            Text::Name if in_session() => &s.guest_leave,
            Text::Name => &s.guest_join,
            Text::Info => &s.guest_info,
            Text::Caption => &s.guest_caption,
        }
    } else {
        return None;
    };
    Some(v.as_ptr())
}

fn text_hook(which: Text, getter: &'static str) -> impl Fn(*mut Registers, usize) -> usize {
    move |regs, ori| {
        // SAFETY: ilhook entry registers (read only).
        let r = unsafe { &*regs };
        let id = r.rdx as u32;
        if let Some(p) = catch_unwind(AssertUnwindSafe(|| text_for(id, which))).ok().flatten() {
            if TEXT_LOGS.fetch_add(1, Ordering::Relaxed) < 12 {
                log::info!("session_items: the {getter} getter asked for goods {id}: our text");
            }
            return p as usize;
        }
        // SAFETY: `ori` is ilhook's trampoline for `wchar_t*(MsgRepositoryImp*, u32)`; extra arguments are inert.
        let ori_fn: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
        ori_fn(r.rcx, r.rdx, r.r8, r.r9) as usize
    }
}

/// The local player (`[WorldChrMan+0x1E508]`).
fn local_player() -> usize {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 {
        return 0;
    }
    let wcm = peek::<usize>(base + WORLD_CHR_MAN_OFFSET);
    if wcm < 0x10000 { 0 } else { peek::<usize>(wcm + 0x1E508) }
}

fn on_use(regs: *mut Registers) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers (read only).
        let r = unsafe { &*regs };
        let item = peek::<u32>(r.rdx as usize);
        if item & 0xF000_0000 != GOODS {
            return;
        }
        let id = item & 0x0FFF_FFFF;
        let which = if id != 0 && id == HOST_ID.load(Ordering::Relaxed) {
            1
        } else if id != 0 && id == GUEST_ID.load(Ordering::Relaxed) {
            2
        } else {
            return;
        };
        let local = r.rcx as usize == local_player();
        log::info!(
            "session_items: goods {id} used by {:#x} (local {local}; in session {}; lobby/protocol {:?})",
            r.rcx,
            in_session(),
            lobby_protocol()
        );
        if local {
            USED.store(which, Ordering::Relaxed);
        }
    }));
}

fn lobby_protocol() -> (u32, u32) {
    crate::sdk::with_instance::<eldenring::cs::CSSessionManager, _>(|s| {
        let sm = s as *const eldenring::cs::CSSessionManager as usize;
        (peek::<u32>(sm + 0xC), peek::<u32>(sm + 0x10))
    })
    .unwrap_or((0, 0))
}

fn toast(text: &str) {
    crate::notify::with_mut(|n| n.toast(Severity::Info, text.to_string(), DEFAULT_TOAST_SECS));
    // The toast is invisible with the overlay off: the game's message line says it too.
    if crate::solo_rules::live(crate::solo_rules::Live::SessionFlow) {
        crate::session_flow::say(text.to_string());
    }
}

fn act(which: u8) {
    let flags = crate::coop::session_flags();
    let ready = crate::steam_ready::status() == crate::steam_ready::Status::Ready;
    match (which, flags.in_session) {
        (1, true) if flags.is_host => {
            log::info!("session_items: the host item closes this world");
            crate::session_flow::close_world("item");
            crate::features::session_actions::leave_session_now("item");
            toast("Your world is closed");
        }
        (2, true) if !flags.is_host => {
            log::info!("session_items: the guest item leaves the host's world");
            crate::features::session_actions::leave_session_now("item");
        }
        (1, true) => toast("You are in your partner's world: use \"Co-op: Leave World\" first"),
        (2, true) => toast("Your world is open: use \"Co-op: Close World\" first"),
        (_, false) if !ready => toast("Co-op is not ready yet (Steam)"),
        (1, false) => {
            log::info!("session_items: the host item opens this world");
            crate::session_flow::open_world("item");
            crate::coop::host(&crate::state::snapshot());
            toast("Opening your world...");
        }
        (2, false) => {
            log::info!("session_items: the guest item joins the partner's world");
            crate::coop::join(&crate::state::snapshot());
            toast("Joining your partner's world...");
        }
        _ => {}
    }
}

/// Copy the donor row over `id` and set the session item fields; returns whether the row was (already) stamped.
fn stamp(repo: &mut SoloParamRepository, id: u32, icon_from: Option<u32>) -> bool {
    let size = std::mem::size_of::<eldenring::param::EQUIP_PARAM_GOODS_ST>();
    let Some(donor) = repo.get::<EquipParamGoods>(DONOR) else {
        return false;
    };
    // SAFETY: a live #[repr(C)] param row, read as bytes.
    let bytes: Vec<u8> = unsafe { std::slice::from_raw_parts(donor as *const _ as *const u8, size) }.to_vec();
    let icon = icon_from.and_then(|f| repo.get::<EquipParamGoods>(f).map(|g| g.icon_id()));
    let Some(row) = repo.get_mut::<EquipParamGoods>(id) else {
        return false;
    };
    if stamped(row) {
        return true;
    }
    let before = format!(
        "type {} ref {}/{} anim {} icon {} multi {} sell {}",
        row.goods_type(),
        row.ref_category(),
        row.ref_id_default(),
        row.goods_use_anim(),
        row.icon_id(),
        row.enable_multi(),
        row.sell_value()
    );
    // SAFETY: both are rows of the same param type; the donor bytes were copied out first.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), row as *mut _ as *mut u8, size) };
    row.set_goods_type(0);
    row.set_ref_category(0);
    row.set_ref_id_default(-1);
    row.set_ref_id_1(-1);
    row.set_enable_live(true);
    row.set_enable_gray(true);
    row.set_enable_white(true);
    row.set_enable_black(true);
    row.set_enable_multi(true);
    row.set_disable_offline(false);
    row.set_is_consume(false);
    row.set_is_discard(false);
    row.set_is_deposit(false);
    row.set_is_drop(false);
    row.set_disable_multi_drop_share(true);
    row.set_is_use_multi_play_preparation(true);
    row.set_basic_price(0);
    row.set_sell_value(-1);
    row.set_max_num(1);
    row.set_max_repository_num(0);
    row.set_pot_group_id(-1);
    if let Some(icon) = icon {
        row.set_icon_id(icon);
    }
    log::info!(
        "session_items: goods row {id} stamped from row {DONOR} (was {before}; now anim {} icon {})",
        row.goods_use_anim(),
        row.icon_id()
    );
    // The row's own bytes that decide where and by whom it may be used (2026-12-04: no log has shown an item
    // used yet; these settle whether the row itself allows it, without a new game call).
    const USE_BYTES: [usize; 13] = [0x3C, 0x3E, 0x42, 0x43, 0x48, 0x49, 0x4A, 0x6C, 0x6F, 0x79, 0x80, 0x82, 0xA0];
    let at = row as *const _ as *const u8;
    let bytes: Vec<String> = USE_BYTES
        .iter()
        .filter(|&&o| o < size)
        // SAFETY: a live #[repr(C)] param row of `size` bytes; each offset is inside it.
        .map(|&o| format!("+{o:#x}={:02x}", unsafe { at.add(o).read() }))
        .collect();
    log::info!("session_items: goods row {id} bytes after the stamp: {}", bytes.join(" "));
    STAMPS.fetch_add(1, Ordering::Relaxed);
    true
}

fn stamped(row: &eldenring::param::EQUIP_PARAM_GOODS_ST) -> bool {
    row.goods_type() == 0
        && row.ref_category() == 0
        && row.ref_id_default() == -1
        && row.enable_multi()
        && row.is_use_multi_play_preparation()
        && !row.is_consume()
        && row.sell_value() == -1
        && row.max_num() == 1
}

/// Pick the rows (first time) and stamp them (again after a regulation re-apply).
fn stamp_rows() -> bool {
    crate::sdk::with_instance_mut::<SoloParamRepository, _>(|repo| {
        if DONOR_MISSING.load(Ordering::Relaxed) {
            return false;
        }
        if repo.get::<EquipParamGoods>(DONOR).is_none() {
            return false;
        }
        for (slot, candidates, icon) in [(&HOST_ID, HOST_CANDIDATES, None), (&GUEST_ID, GUEST_CANDIDATES, Some(GUEST_ICON_FROM))] {
            if slot.load(Ordering::Relaxed) == 0 {
                match candidates.iter().copied().find(|&c| repo.get::<EquipParamGoods>(c).is_some()) {
                    Some(c) => {
                        slot.store(c, Ordering::Relaxed);
                        log::info!("session_items: using goods row {c}");
                    }
                    None => {
                        log::warn!("session_items: none of the goods rows {candidates:?} exist; no item");
                        DONOR_MISSING.store(true, Ordering::Relaxed);
                        return false;
                    }
                }
            }
            if !stamp(repo, slot.load(Ordering::Relaxed), icon) {
                return false;
            }
        }
        true
    })
    .unwrap_or(false)
}

static DONOR_MISSING: AtomicBool = AtomicBool::new(false);

/// This player's inventory (`PlayerGameData+0x2B0+0x158`), or 0.
fn inventory() -> usize {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 {
        return 0;
    }
    let gdm = peek::<usize>(base + GAME_DATA_MAN_OFFSET);
    let pgd = peek::<usize>(gdm + 8);
    if pgd < 0x10000 { 0 } else { pgd + 0x2B0 + 0x158 }
}

fn has_item(inv: usize, id: u32) -> bool {
    let item = GOODS | id;
    let find = BASE.load(Ordering::Relaxed) + FIND_OFFSET;
    // SAFETY: the inventory's find-by-item (`0x14024C560(inventory, &item) -> index or -1`, byte-checked at
    // install), on the game thread with the live inventory.
    let index = unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, *const u32) -> i32>(find)(inv, &item) };
    index >= 0
}

fn give(id: u32) {
    if !GIVE_OK.load(Ordering::Relaxed) {
        if !GIVE_REFUSED_LOGGED.swap(true, Ordering::Relaxed) {
            log::warn!("session_items: goods {id} not given: the direct item give did not read as expected at install");
        }
        return;
    }
    let f = BASE.load(Ordering::Relaxed) + GIVE_OFFSET;
    // SAFETY: the game's direct item give `0x1405EBC80(category << 28, id, quantity)` (byte-checked by flag_sync's
    // hook there, which passes calls from elsewhere through), on the game thread.
    unsafe { std::mem::transmute::<usize, extern "win64" fn(u32, u32, u32)>(f)(GOODS, id, 1) };
}

fn give_missing() {
    if !crate::playstate::in_gameplay() || crate::sdk::with_active_main_player(|_| ()).is_none() {
        return;
    }
    let inv = inventory();
    if inv == 0 {
        return;
    }
    for slot in [&HOST_ID, &GUEST_ID] {
        let id = slot.load(Ordering::Relaxed);
        if id == 0 || has_item(inv, id) {
            continue;
        }
        if GIVES.fetch_add(1, Ordering::Relaxed) >= 20 {
            return;
        }
        give(id);
        log::info!("session_items: gave goods {id} (now in the inventory: {})", has_item(inv, id));
    }
}

/// Per frame on the game thread.
pub fn tick() {
    if !ARMED.load(Ordering::Relaxed) || !crate::solo_rules::live_session_items() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let used = USED.swap(0, Ordering::Relaxed);
        if used != 0 {
            if crate::session_flow::active() {
                crate::session_flow::item_used(used, "item");
            } else {
                act(used);
            }
        }
        if !TICKS.fetch_add(1, Ordering::Relaxed).is_multiple_of(120) {
            return;
        }
        if stamp_rows() {
            give_missing();
        }
    }));
}

fn code_ok(site: usize, expected: &[u8], name: &str) -> bool {
    if crate::patch::code_matches(site, expected) {
        return true;
    }
    log::warn!("session_items: {name} at {site:#x} does not read as expected; no session items");
    false
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    // The direct item give, compared while its entry is still the game's own (flag_sync hooks it right after this
    // install). A mismatch only withholds the give; the rest of the install goes on.
    let give_site = base + GIVE_OFFSET;
    let give_ok = crate::patch::code_matches(give_site, &crate::flag_sync::GIVE_ITEM_PROLOGUE);
    GIVE_OK.store(give_ok, Ordering::Relaxed);
    if !give_ok {
        log::warn!("session_items: the direct item give at {give_site:#x} does not read as expected; the items are not given");
    }
    let use_site = base + USE_OFFSET;
    if !code_ok(use_site, &USE_PROLOGUE, "the item-used call")
        || !code_ok(base + FIND_OFFSET, &FIND_PROLOGUE, "the inventory find")
        || !TEXT_GETTERS.iter().all(|(name, va, _)| code_ok(base + (va - 0x1_4000_0000), &TEXT_PROLOGUE, name))
    {
        return;
    }
    for (name, va, which) in TEXT_GETTERS {
        let site = base + (va - 0x1_4000_0000);
        // SAFETY: a byte-verified entry (mov/push/sub/mov only in the stolen bytes); the body returns our static
        // string for our ids and calls the original otherwise.
        match unsafe { crate::hook::place_retn(name, site, text_hook(which, name), CallbackOption::None, HookFlags::empty()) } {
            Ok(h) => std::mem::forget(h),
            Err(e) => {
                log::error!("session_items: hooking the {name} getter failed: {e:?}");
                return;
            }
        }
    }
    // SAFETY: a byte-verified entry (push/sub/mov only in the stolen bytes); the callback only reads its arguments.
    match unsafe { crate::hook::place_jmp_back("session_items: the goods use", use_site, on_use, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            ARMED.store(true, Ordering::Relaxed);
            log::info!("session_items: the text getters and the item-used call hooked");
        }
        Err(e) => log::error!("session_items: hooking the item-used call failed: {e:?}"),
    }
}
