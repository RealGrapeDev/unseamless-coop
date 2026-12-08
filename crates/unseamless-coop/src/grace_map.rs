//! Fork (2026-12-02): each player keeps their own graces. Owner (rule 10): "if the guest joins late, they should still
//! see the hosts graces on the map, and when they leave it should go back to their own graces discovered on the map.
//! Discovering the grace in the hosts world as the guest goes to their own world, and if the host discovers it while
//! the guest is there, it discovers for the guest as well."
//!
//! Static analysis of 2.7.2.0 (docs/PORT-2.7.2.0.md item 65): the map's pins (`CS::WorldMapWarpPinData::IsOpen`
//! `0x14088D210`) read a grace's BonfireWarpParam `eventflagId` through the flag getter; in flag world mode 1 (a guest
//! in another's world) the grace groups 60..89 still point at the guest's OWN save (`0x1405D1AF0` sets them back to
//! kind 1), and the host never sends its graces (packet 0x10 carries groups 0, 1, 3, 4, 5, 9, 90..99 only). So a
//! guest's map showed its own graces only, and every grace flag written there (its own discoveries, the host's ones
//! flag_sync applies) lands in its own save.
//!
//! Built: the host sends its lit graces as one bitset per grace group (progress 23, `who` = hex) when a guest has
//! loaded in; on the guest, while in mode 1, each grace group is pointed (`0x1405FAE70(flagman, group, buffer)`, kind 2,
//! the game's own setter) at a buffer this module owns holding the guest's own bits OR the host's grace bits: the map,
//! the scripts and the menus read both. Every write the game makes to an overlaid group goes to that buffer and is
//! mirrored into the guest's own save block (flag_sync's setter hook -> [`mirror`]), and a rest or touch at a grace lit
//! only in the host's world writes its bit into the guest's own save ([`on_grace_check`]). At home (mode 0) the game
//! points the groups back at the save by itself: the guest's map is its own again.
//!
//! World changes (2026-12-03, owner: "Yes build it", docs/WORLD-CHANGES-PLAN.md fix 1; live switch `world_changes`): in
//! the host's world the map OFFERS the host's graces only (owner's rule 10: "they should still see the hosts graces on
//! the map"), plus the ones this guest lit there in this session. The flag data is unchanged (the overlay above, the
//! guest's own save): only the map pin's open test `CS::WorldMapWarpPinData::IsOpen` (`0x14088D210`, vtable
//! `0x142ADD398` slot +0x68; rcx = pin, BonfireWarpParam row [pin+0x240], eventflagId [row+4]; returns al) answers
//! "closed" for a grace lit only in this guest's own world. So a place only the guest has reached (Farum Azula or Ashen
//! Leyndell in an unburned host world, old Leyndell in an Ashen one) cannot be travelled to there, and no save byte
//! changes.
//!
//! (2026-12-03, immediate writes) A grace lit on the guest there reaches its own save at once; flag_sync's era check
//! takes one of another era back out of the own save only ([`set_own`]: through the overlay, which keeps it lit in the
//! host's world).

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use eldenring::cs::{BonfireWarpParam, CSSessionManager, LobbyState, SoloParamRepository};

/// Progress kind: the host's lit graces of one flag group (`id` = the group, `who` = 250 hex digits, 1000 bits).
pub const KIND_GRACE_MAP: u8 = 23;
const FLAG_MAN_OFFSET: usize = 0x1_43d6_f4d8 - 0x1_4000_0000;
const SET_WORLD_GROUP_OFFSET: usize = 0x1_405f_ae70 - 0x1_4000_0000;
const SET_WORLD_GROUP_PROLOGUE: [u8; 15] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x18, 0x89, 0x54, 0x24, 0x10, 0x57];
/// The rest and touch requests the grace conditions latch (entity ids): `[0x143D61ED0]`, `[0x143D61EB0]`.
const REST_REQUEST_OFFSET: usize = 0x1_43d6_1ed0 - 0x1_4000_0000;
const TOUCH_REQUEST_OFFSET: usize = 0x1_43d6_1eb0 - 0x1_4000_0000;
const GROUP_BYTES: usize = 125;
/// `CS::WorldMapWarpPinData::IsOpen` (13 bytes, no relative instruction).
const PIN_OPEN_OFFSET: usize = 0x1_4088_d210 - 0x1_4000_0000;
const PIN_OPEN_PROLOGUE: [u8; 13] = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x40, 0x48, 0x8B, 0x81, 0x40, 0x02, 0x00, 0x00];
/// Graces this guest lit while in another's world this session (offered on its map there).
static SESSION_LIT: Mutex<Option<HashSet<u32>>> = Mutex::new(None);
/// Graces whose pin was closed for this guest (logged once each).
static HIDDEN_LOGGED: Mutex<Option<HashSet<u32>>> = Mutex::new(None);

static BASE: AtomicUsize = AtomicUsize::new(0);
/// The host's grace bits by group (on a guest).
static HOST_BITS: Mutex<Option<HashMap<u32, [u8; GROUP_BYTES]>>> = Mutex::new(None);
static HOST_VERSION: AtomicU32 = AtomicU32::new(0);
/// Overlaid groups: group -> (own save block index, our buffer).
static OVERLAY: Mutex<Option<HashMap<u32, (u32, usize)>>> = Mutex::new(None);
/// (mode switches, host version) the overlay was built for.
static APPLIED: Mutex<(u32, u32)> = Mutex::new((u32::MAX, u32::MAX));
static LOGS: AtomicU32 = AtomicU32::new(0);

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of the live flag manager, its map nodes and blocks.
    unsafe { (addr as *const T).read_volatile() }
}

fn flag_man() -> usize {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 { 0 } else { peek::<usize>(base + FLAG_MAN_OFFSET) }
}

fn lobby() -> Option<LobbyState> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
}

/// Every grace flag group (id / 1000).
fn grace_groups() -> Vec<u32> {
    let mut groups: Vec<u32> = crate::flag_sync::grace_flags().into_iter().map(|f| f / 1000).collect();
    groups.sort_unstable();
    groups.dedup();
    groups
}

/// Host: its lit graces, one message per group, for a guest that has just loaded into this world.
pub fn send_to_guests() {
    if lobby() != Some(LobbyState::Host) || crate::flag_sync::this_world_type() != 0 {
        return;
    }
    let graces = crate::flag_sync::grace_flags();
    let mut by_group: HashMap<u32, [u8; GROUP_BYTES]> = HashMap::new();
    let mut lit = 0;
    for f in graces {
        if crate::flag_sync::read_flag(f) == Some(true) {
            let bits = by_group.entry(f / 1000).or_insert([0; GROUP_BYTES]);
            let i = (f % 1000) as usize;
            bits[i / 8] |= 0x80 >> (i % 8);
            lit += 1;
        }
    }
    for (group, bits) in &by_group {
        let hex: String = bits.iter().map(|b| format!("{b:02x}")).collect();
        crate::progress::report(KIND_GRACE_MAP, *group, hex);
    }
    log::info!("grace_map: sent this world's {lit} lit graces ({} groups) to the guests", by_group.len());
}

/// Guest: the host's lit graces of one group.
pub fn on_host_group(group: u32, hex: &str) {
    if hex.len() != GROUP_BYTES * 2 || !grace_groups().contains(&group) {
        log::warn!("grace_map: the host's grace group {group} came malformed ({} digits)", hex.len());
        return;
    }
    let mut bits = [0u8; GROUP_BYTES];
    for (i, b) in bits.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap_or(0);
    }
    if let Ok(mut h) = HOST_BITS.lock() {
        h.get_or_insert_with(HashMap::new).insert(group, bits);
    }
    HOST_VERSION.fetch_add(1, Ordering::Relaxed);
}

/// The group's map node (the getter's own search, flag map at flagman+0x30: head +0x38).
fn node(fm: usize, group: u32) -> Option<usize> {
    let head = peek::<usize>(fm + 0x38);
    if head < 0x10000 {
        return None;
    }
    let mut best = head;
    let mut cur = peek::<usize>(head + 8);
    for _ in 0..64 {
        if cur < 0x10000 || peek::<u8>(cur + 0x19) != 0 {
            break;
        }
        if peek::<u32>(cur + 0x20) < group {
            cur = peek::<usize>(cur + 0x10);
        } else {
            best = cur;
            cur = peek::<usize>(cur);
        }
    }
    (best != head && peek::<u32>(best + 0x20) == group).then_some(best)
}

/// The own save's block of a group index.
fn own_block(fm: usize, index: u32) -> usize {
    let blocks = peek::<usize>(fm + 0x28);
    if blocks < 0x10000 { 0 } else { blocks + index as usize * peek::<u32>(fm + 0x20) as usize }
}

/// Per frame on the game thread (guest): build the overlay once per mode switch / host update; drop it at home.
pub fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(apply));
}

fn apply() {
    let fm = flag_man();
    if fm < 0x10000 {
        return;
    }
    let in_other_world = crate::flag_sync::this_world_type() != 0 && peek::<u32>(fm + 0x78) == 1;
    if !in_other_world || !crate::solo_rules::live_grace_map() {
        if crate::flag_sync::this_world_type() == 0
            && lobby() == Some(LobbyState::None)
            && let Ok(mut h) = HOST_BITS.lock()
        {
            *h = None;
            if let Ok(mut l) = SESSION_LIT.lock() {
                *l = None;
            }
        }
        if let Ok(mut o) = OVERLAY.lock()
            && o.as_ref().is_some_and(|m| !m.is_empty())
        {
            *o = None;
            log::info!("grace_map: back in its own world's flag mode — the map shows this character's own graces");
        }
        return;
    }
    let key = (crate::quest_watch::mode_switches(), HOST_VERSION.load(Ordering::Relaxed));
    if APPLIED.lock().map(|a| *a == key).unwrap_or(true) {
        return;
    }
    let host = HOST_BITS.lock().ok().and_then(|h| h.clone()).unwrap_or_default();
    if host.is_empty() {
        return;
    }
    if peek::<u32>(fm + 0x20) as usize != GROUP_BYTES || peek::<u32>(fm + 0x1C) != 1000 {
        log::warn!("grace_map: the flag blocks are not {GROUP_BYTES} bytes / 1000 flags; no overlay");
        if let Ok(mut a) = APPLIED.lock() {
            *a = key;
        }
        return;
    }
    if !crate::patch::code_matches(BASE.load(Ordering::Relaxed) + SET_WORLD_GROUP_OFFSET, &SET_WORLD_GROUP_PROLOGUE) {
        log::warn!("grace_map: the world-group setter moved; no overlay");
        return;
    }
    let mut overlay = OVERLAY.lock().map(|o| o.clone().unwrap_or_default()).unwrap_or_default();
    let (mut groups, mut added) = (0, 0);
    for (group, bits) in &host {
        let Some(n) = node(fm, *group) else { continue };
        let kind = peek::<u32>(n + 0x28);
        let buffer = match (kind, overlay.get(group)) {
            // Ours already (a newer host bitset): OR the bits in.
            (2, Some(&(_, ours))) if peek::<usize>(n + 0x30) == ours => ours,
            (1, _) => match overlay_group(fm, *group, n) {
                Some(entry) => {
                    overlay.insert(*group, entry);
                    entry.1
                }
                None => continue,
            },
            _ => continue,
        };
        for (i, b) in bits.iter().enumerate() {
            let at = buffer + i;
            let old = peek::<u8>(at);
            added += (b & !old).count_ones();
            // SAFETY: our own leaked buffer of GROUP_BYTES bytes.
            unsafe { (at as *mut u8).write_volatile(old | b) };
        }
        groups += 1;
    }
    if let Ok(mut o) = OVERLAY.lock() {
        *o = Some(overlay);
    }
    if let Ok(mut a) = APPLIED.lock() {
        *a = key;
    }
    log::info!("grace_map: the host's graces are on this guest's map ({groups} groups, {added} graces only the host has)");
}

/// Point a grace group (its node `n`, kind 1: the own save's block) at a buffer of ours holding a copy of its own bits.
/// Returns (own block index, buffer).
fn overlay_group(fm: usize, group: u32, n: usize) -> Option<(u32, usize)> {
    let set = BASE.load(Ordering::Relaxed) + SET_WORLD_GROUP_OFFSET;
    if peek::<u32>(n + 0x28) != 1 || !crate::patch::code_matches(set, &SET_WORLD_GROUP_PROLOGUE) {
        return None;
    }
    let index = peek::<u32>(n + 0x30);
    let own = own_block(fm, index);
    if own == 0 {
        return None;
    }
    let mut copy = Box::new([0u8; GROUP_BYTES]);
    for (i, b) in copy.iter_mut().enumerate() {
        *b = peek::<u8>(own + i);
    }
    // Kept for the session (the game keeps the pointer until the next mode switch; never freed).
    let ptr = Box::leak(copy).as_mut_ptr() as usize;
    // SAFETY: the byte-checked setter the game's own mode switch uses for its world buffers (rcx flagman, edx group, r8
    // buffer of [flagman+0x20] bytes), on the game thread.
    unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, u32, usize)>(set)(fm, group, ptr) };
    Some((index, ptr))
}

/// The own save block index of an overlaid group.
fn overlaid(group: u32) -> Option<u32> {
    OVERLAY.lock().ok().and_then(|o| o.as_ref().and_then(|m| m.get(&group).map(|e| e.0)))
}

/// Whether a group is overlaid here: a write to it in another's world is mirrored into this character's own save
/// block (flag_sync's pickup plan).
pub(crate) fn is_overlaid(group: u32) -> bool {
    overlaid(group).is_some()
}

/// The value of a grace group's flag in this character's own save (flag_sync's own-world read): the own block's bit of
/// an overlaid group, else the flag itself (a grace group points at the own save in another's world).
pub fn own_value(id: u32) -> Option<bool> {
    let fm = flag_man();
    if fm < 0x10000 {
        return None;
    }
    let Some(index) = overlaid(id / 1000) else {
        return crate::flag_sync::read_flag(id);
    };
    let own = own_block(fm, index);
    if own == 0 {
        return None;
    }
    let i = (id % 1000) as usize;
    Some(peek::<u8>(own + i / 8) & (0x80u8 >> (i % 8)) != 0)
}

/// Set a grace in this character's own save only, while it stays as it is in the world it is in (flag_sync's era
/// check): through the overlay; a group not overlaid yet is overlaid first (a copy of its own bits) when this game is
/// in another's world in flag mode 1, else the flag itself is written. Returns whether the own save holds the state.
pub fn set_own(id: u32, on: bool) -> bool {
    let fm = flag_man();
    if fm < 0x10000 {
        return false;
    }
    let group = id / 1000;
    if overlaid(group).is_none()
        && crate::flag_sync::this_world_type() != 0
        && peek::<u32>(fm + 0x78) == 1
        && peek::<u32>(fm + 0x20) as usize == GROUP_BYTES
        && let Some(entry) = node(fm, group).and_then(|n| overlay_group(fm, group, n))
        && let Ok(mut o) = OVERLAY.lock()
    {
        o.get_or_insert_with(HashMap::new).insert(group, entry);
        log::info!("grace_map: grace group {group} overlaid for an own-save-only change");
    }
    if overlaid(group).is_some() {
        write_own(fm, id, on);
    } else {
        crate::flag_sync::write_flag(id, on);
    }
    own_value(id) == Some(on)
}

/// Write one flag bit into the own save block of an overlaid group.
fn write_own(fm: usize, id: u32, on: bool) -> bool {
    let group = id / 1000;
    let Some(index) = overlaid(group) else {
        return false;
    };
    let own = own_block(fm, index);
    if own == 0 {
        return false;
    }
    let i = (id % 1000) as usize;
    let at = own + i / 8;
    let bit = 0x80u8 >> (i % 8);
    let old = peek::<u8>(at);
    let new = if on { old | bit } else { old & !bit };
    if new != old {
        // SAFETY: a byte of this game's own flag block for `group` (index from the group's kind-1 node before the
        // overlay, inside [flagman+0x28]'s array), the bit the game's own writer would set.
        unsafe { (at as *mut u8).write_volatile(new) };
    }
    new != old
}

/// flag_sync's setter hook: a flag write in an overlaid group also goes to the own save (the game wrote our buffer).
pub fn mirror(id: u32, on: bool) {
    let fm = flag_man();
    if fm < 0x10000 || crate::flag_sync::this_world_type() == 0 {
        return;
    }
    if crate::flag_sync::is_grace(id) {
        note_session(id, on);
    }
    if write_own(fm, id, on) && LOGS.fetch_add(1, Ordering::Relaxed) < 200 {
        log::info!("grace_map: flag {id} {} also written to this character's own save", if on { "on" } else { "off" });
    }
}

/// solo_rules' grace condition hook (before the original): a rest or touch at a grace the guest has not lit in its own
/// world (lit only in the host's) records it in its own save.
pub fn on_grace_check(this: usize) {
    let _ = catch_unwind(|| {
        let base = BASE.load(Ordering::Relaxed);
        let fm = flag_man();
        if this < 0x10000 || fm < 0x10000 || crate::flag_sync::this_world_type() == 0 {
            return;
        }
        let entity = peek::<u32>(this + 0x20);
        let rested = peek::<u32>(base + REST_REQUEST_OFFSET) == entity;
        if entity == 0 || (!rested && peek::<u32>(base + TOUCH_REQUEST_OFFSET) != entity) {
            return;
        }
        let flag = crate::sdk::with_instance::<SoloParamRepository, _>(|repo| {
            repo.rows::<BonfireWarpParam>().find(|(_, r)| r.bonfire_entity_id() == entity).map(|(_, r)| r.eventflag_id())
        })
        .flatten();
        let Some(flag) = flag.filter(|f| *f != 0 && *f != u32::MAX) else { return };
        note_session(flag, true);
        // Only a grace of this character's own world's era (docs/WORLD-CHANGES-PLAN.md fix 3).
        if crate::solo_rules::live_world_changes() && !crate::flag_sync::era_ok(flag, |f| crate::flag_sync::home_value(f) == Some(true)) {
            log::info!("grace_map: this guest rested at / touched grace {flag} of another era than its own world — not written there");
            return;
        }
        if write_own(fm, flag, true) {
            log::info!("grace_map: this guest rested at / touched grace {flag} (lit only in the host's world) — now in its own world too");
            // docs/plans/2026-12-08/09-the-games-own-banners.md decision 4 (live switch `grace_banner_near`): logged, not
            // shown, when the touch request came from the partner's 4079 or the partner's discovery was just announced
            // here; kept for this guest's own touch or rest.
            if crate::game_banner::hide_added_notice(flag, entity, !rested) {
                log::info!("grace_map: 'Site of grace added to your own world' for grace {flag} kept in the log (the partner's discovery)");
            } else {
                crate::flag_sync::show_notice("Site of grace added to your own world".to_string());
            }
        }
    });
}

/// A grace lit (or turned off) on this guest while in another's world.
fn note_session(id: u32, on: bool) {
    if let Ok(mut l) = SESSION_LIT.lock() {
        let set = l.get_or_insert_with(HashSet::new);
        if on {
            set.insert(id);
        } else {
            set.remove(&id);
        }
    }
}

/// flag_sync: the host's event script turned grace `id` off (fix 2): its bit leaves the host's copy here too, so a
/// later rebuild of the overlay does not light it again.
pub fn host_grace_off(id: u32) {
    if let Ok(mut h) = HOST_BITS.lock()
        && let Some(bits) = h.as_mut().and_then(|m| m.get_mut(&(id / 1000)))
    {
        let i = (id % 1000) as usize;
        bits[i / 8] &= !(0x80u8 >> (i % 8));
    }
    note_session(id, false);
}

/// flag_sync: a grace lit in the host's world during the session (the host's, or another guest's, both shared): its bit
/// joins the host's copy here, so the map offers it even when this guest already had it in its own save (review
/// 2026-12-03: it stayed hidden until the next member load).
pub fn host_grace_on(id: u32) {
    if let Ok(mut h) = HOST_BITS.lock()
        && let Some(map) = h.as_mut()
    {
        let i = (id % 1000) as usize;
        map.entry(id / 1000).or_insert([0; GROUP_BYTES])[i / 8] |= 0x80u8 >> (i % 8);
    }
}

/// Whether the host's last grace bits have `flag` lit (None: no bits from the host yet, or busy).
fn host_has(flag: u32) -> Option<bool> {
    let h = HOST_BITS.try_lock().ok()?;
    let map = h.as_ref().filter(|m| !m.is_empty())?;
    let i = (flag % 1000) as usize;
    Some(map.get(&(flag / 1000)).is_some_and(|b| b[i / 8] & (0x80u8 >> (i % 8)) != 0))
}

/// The pin open test (after the original): in another's world, a grace lit only in this guest's own world is closed.
fn gate_pin_open(regs: *mut ilhook::x64::Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    // SAFETY: ilhook's trampoline of the byte-checked IsOpen (rcx = pin) -> al.
    let ret = unsafe { std::mem::transmute::<usize, extern "win64" fn(u64) -> u64>(ori)(r.rcx) } as usize;
    if ret & 0xFF == 0 || !crate::solo_rules::live_world_changes() || crate::flag_sync::this_world_type() == 0 {
        return ret;
    }
    let closed = catch_unwind(|| {
        let row = peek::<usize>(r.rcx as usize + 0x240);
        let flag = peek::<u32>(row + 4);
        if row < 0x10000 || flag == 0 || flag == u32::MAX {
            return false;
        }
        let session = SESSION_LIT.try_lock().ok().is_some_and(|l| l.as_ref().is_some_and(|s| s.contains(&flag)));
        let hide = !session && host_has(flag) == Some(false);
        if hide
            && let Ok(mut logged) = HIDDEN_LOGGED.lock()
            && logged.get_or_insert_with(HashSet::new).insert(flag)
            && logged.as_ref().is_some_and(|l| l.len() <= 200)
        {
            log::info!("grace_map: grace {flag} is lit only in this guest's own world — not offered on the map in the host's world");
        }
        hide
    })
    .unwrap_or(false);
    if closed { ret & !0xFF } else { ret }
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let site = base + PIN_OPEN_OFFSET;
    if !crate::patch::code_matches(site, &PIN_OPEN_PROLOGUE) {
        log::warn!("grace_map: the map pin open test moved; the host-only grace map is off");
        return;
    }
    // SAFETY: a byte-checked function entry with no relative instruction in its first 13 bytes; the body calls the
    // original and only lowers its answer.
    match unsafe { crate::hook::place_retn("grace_map: PIN_OPEN_OFFSET", site, gate_pin_open, ilhook::x64::CallbackOption::None, ilhook::x64::HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("grace_map: map pin open test hooked at {site:#x}");
        }
        Err(e) => log::error!("grace_map: hooking the map pin open test failed: {e:?}"),
    }
}
