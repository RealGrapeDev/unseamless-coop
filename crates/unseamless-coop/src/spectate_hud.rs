//! Fork (2026-12-03, test 1 note 4): while spectating, the HUD shows the watched player's HP, FP and stamina. Owner:
//! "Spectating should show the stats and items of the player being watched: HP, stamina and FP." Live switch
//! `spectate_hud` (on). Equipment and quick items are a later step.
//!
//! Static analysis of 2.7.2.0 (research notes, not in the repo): each frame the HUD's update `0x140772F00` calls the
//! gauge fill `0x140773DB0(hud, ...)`, which copies the local player's gauges into the HUD's own copy (i32 at
//! +0x84 HP, +0x88, +0x8C, +0x90 (the HP bar's other parts), +0x98 FP, +0xA4 max FP, +0xAC stamina, +0xB8 max
//! stamina; flag bytes +0x80/+0x94/+0xA8/+0xBC). The HUD reads that copy right after, so a post-hook may overwrite it.
//! The local player's own values are never written.
//!
//! The watched player's numbers come from its own game: every game reads its HUD copy after the fill and, while another
//! player in the session asks or is dead, sends the eight values ([`KIND_VITALS`]: when they change, at most 4 times a second, and once a second while unchanged).
//!
//! 2026-12-03 (test 2 note 4): no gauges were sent (the living game looked for another player's death flag, which this
//! game never sets on other players' characters), and the fallback read FP and stamina from the watched character as
//! this game holds it, which has none (maximum 1). Now a dead player's game asks ([`KIND_WATCHING`], once a second
//! while it is dead), a game that was asked within [`ASK_FRESH`] sends; without a fresh message only HP comes from the
//! character, and FP/stamina keep the last numbers its game sent (else this game's own). The quick slots and
//! equipment (bottom left) are built from the player's own equipment and inventory each frame, not plain ids; this
//! build only logs what this game holds for the watched player (its equipment, spells, quick items), to judge the
//! next step.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ilhook::x64::{CallbackOption, HookFlags, Registers};

/// Progress kind: this player's HUD gauges (`who` = eight numbers), sent while another player asks or is dead.
pub const KIND_VITALS: u8 = 24;
/// Progress kind: a dead player's game asks the others for their gauges and place.
pub const KIND_WATCHING: u8 = 26;

const GAUGE_FILL_OFFSET: usize = 0x1_4077_3db0 - 0x1_4000_0000;
const GAUGE_FILL_PROLOGUE: [u8; 40] = [
    0x48, 0x8B, 0xC4, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8D, 0xA8, 0xA8, 0xFD, 0xFF,
    0xFF, 0x48, 0x81, 0xEC, 0x20, 0x03, 0x00, 0x00, 0x48, 0xC7, 0x45, 0xA0, 0xFE, 0xFF, 0xFF, 0xFF, 0x48, 0x89, 0x58, 0x18,
];
/// The HUD copy's gauge fields (i32), in the order they are sent.
const GAUGES: [usize; 8] = [0x84, 0x88, 0x8C, 0x90, 0x98, 0xA4, 0xAC, 0xB8];
/// Gauges are sent at most this often, and only when they changed (2026-12-03, owner: "we don't spam calls or
/// updates")...
const SEND_EVERY: Duration = Duration::from_millis(250);
/// ... and at least this often while unchanged, so the spectator's copy stays fresh.
const KEEP_ALIVE: Duration = Duration::from_secs(1);
const FRESH: Duration = Duration::from_millis(1500);
const ASK_EVERY: Duration = Duration::from_secs(1);
/// An ask keeps this game sending this long.
const ASK_FRESH: Duration = Duration::from_secs(2);

static BASE: AtomicUsize = AtomicUsize::new(0);
static OWN: Mutex<Option<[i32; 8]>> = Mutex::new(None);
static LAST_SENT: Mutex<Option<Instant>> = Mutex::new(None);
static SEQ: AtomicU32 = AtomicU32::new(0);
/// Each other game's latest gauges and when they came (by sender).
type Received = HashMap<u64, ([i32; 8], Instant)>;
static RECEIVED: Mutex<Option<Received>> = Mutex::new(None);
static LOGS: AtomicU32 = AtomicU32::new(0);
static LAST_ASK_SENT: Mutex<Option<Instant>> = Mutex::new(None);
static ASKED_AT: Mutex<Option<Instant>> = Mutex::new(None);
/// Each other game's last ask, by sender (revive_players).
static WATCHING_FROM: Mutex<Option<HashMap<u64, Instant>>> = Mutex::new(None);
static LAST_VALUES: Mutex<Option<[i32; 8]>> = Mutex::new(None);
/// Another player watched this one at the last tick (a new watch sends everything once).
static WAS_WATCHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The last source logged and when (the HUD line is logged when its source changes, else every few seconds).
static LAST_LOG: Mutex<Option<(&'static str, Instant)>> = Mutex::new(None);
/// The watched character whose items were logged last.
static ITEMS_LOGGED_FOR: AtomicUsize = AtomicUsize::new(0);

fn logging(source: &'static str) -> bool {
    let Ok(mut last) = LAST_LOG.lock() else { return false };
    let due = last.is_none_or(|(s, t)| s != source || t.elapsed() >= Duration::from_secs(5));
    if due && LOGS.fetch_add(1, Ordering::Relaxed) < 400 {
        *last = Some((source, Instant::now()));
        return true;
    }
    false
}

/// Whether another game asked for this player's gauges and place lately.
pub fn asked_recently() -> bool {
    ASKED_AT.lock().ok().and_then(|t| *t).is_some_and(|t| t.elapsed() <= ASK_FRESH)
}

/// Another game's ask (flag_sync's progress dispatch): `from`'s player is dead.
pub fn on_watching(from: u64) {
    let now = Instant::now();
    if let Ok(mut t) = ASKED_AT.lock() {
        *t = Some(now);
    }
    if let Ok(mut w) = WATCHING_FROM.lock() {
        w.get_or_insert_with(HashMap::new).insert(from, now);
    }
}

/// When `steam_id`'s game last asked (its player was dead then). docs/plans/2026-12-06/02-revive-remote-players.md: a
/// fresh ask holds the revive of that player's copy.
pub fn last_watching(steam_id: u64) -> Option<Instant> {
    WATCHING_FROM.try_lock().ok().and_then(|w| w.as_ref().and_then(|m| m.get(&steam_id).copied()))
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let site = base + GAUGE_FILL_OFFSET;
    if !crate::patch::code_matches(site, &GAUGE_FILL_PROLOGUE) {
        log::warn!("spectate_hud: the HUD gauge fill at {site:#x} does not read as expected; not hooked");
        return;
    }
    // SAFETY: a byte-checked function entry; the body calls the original first.
    match unsafe { crate::hook::place_retn("spectate_hud: GAUGE_FILL_OFFSET", site, gate_fill, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("spectate_hud: the HUD gauge fill hooked at {site:#x}");
        }
        Err(e) => log::warn!("spectate_hud: hooking the HUD gauge fill failed: {e:?}"),
    }
}

/// The eight gauge values as text (the message body).
fn encode(v: &[i32; 8]) -> String {
    v.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(" ")
}

fn decode(text: &str) -> Option<[i32; 8]> {
    let mut out = [0i32; 8];
    let mut parts = text.split_whitespace();
    for slot in &mut out {
        *slot = parts.next()?.parse().ok()?;
    }
    parts.next().is_none().then_some(out)
}

/// The watched character's own numbers as this game holds them (the fallback): [[chr+0x190]] is its data module.
fn from_character(chr: usize) -> Option<[i32; 8]> {
    let data = crate::patch::field::<usize>(crate::patch::field::<usize>(chr, 0x190), 0);
    if data < 0x10000 {
        return None;
    }
    let f = |off: usize| crate::patch::field::<i32>(data, off);
    let (hp, max_hp, fp, max_fp, sp, max_sp) = (f(0x138), f(0x13C), f(0x148), f(0x14C), f(0x154), f(0x158));
    (max_hp > 0).then_some([hp, max_hp, 0, max_hp, fp, max_fp, sp, max_sp])
}

/// The watched character's numbers: a fresh message from its game (the one whose HP matches, or the only one); else HP
/// from the character here, FP/stamina from the last message (any age), and the rest as the game filled them (`now`).
fn watched(chr: usize, now: [i32; 8]) -> Option<([i32; 8], &'static str)> {
    let here = from_character(chr);
    let hp_here = here.map(|v| v[0]);
    let (fresh, newest): (Vec<[i32; 8]>, Option<[i32; 8]>) = RECEIVED
        .lock()
        .ok()
        .and_then(|r| {
            r.as_ref().map(|m| {
                let fresh = m.values().filter(|(_, t)| t.elapsed() <= FRESH).map(|(v, _)| *v).collect();
                let newest = m.values().max_by_key(|(_, t)| *t).map(|(v, _)| *v);
                (fresh, newest)
            })
        })
        .unwrap_or_default();
    let pick = match fresh.len() {
        0 => None,
        1 => Some(fresh[0]),
        _ => fresh.iter().copied().find(|v| Some(v[0]) == hp_here),
    };
    if let Some(v) = pick {
        return Some((v, "its game's message"));
    }
    let here = here?;
    let mut v = now;
    v[..4].copy_from_slice(&here[..4]);
    match newest {
        Some(last) => {
            v[4..].copy_from_slice(&last[4..]);
            Some((v, "HP here, FP/stamina from its last message"))
        }
        None => Some((v, "HP here, FP/stamina not known yet"))
    }
}

/// Read only: what this game holds for the watched player's equipment, spells and quick items (test 2 note 4).
fn log_items(chr: usize) {
    if ITEMS_LOGGED_FOR.swap(chr, Ordering::Relaxed) == chr {
        return;
    }
    let pgd = crate::patch::field::<usize>(chr, std::mem::offset_of!(eldenring::cs::PlayerIns, player_game_data));
    if pgd < 0x10000 {
        log::info!("spectate_hud: the watched player has no game data here");
        return;
    }
    // SAFETY: a live PlayerGameData of the watched character (checked non-null); the equipment block is read by value
    // through raw field addresses, pointers inside it are checked before use.
    let text = unsafe {
        let data = pgd as *const eldenring::cs::PlayerGameData;
        let eq = std::ptr::addr_of!((*data).equipment);
        let ids: [i32; 22] = std::ptr::read(std::ptr::addr_of!((*eq).chr_asm.equipment_param_ids));
        let item = std::ptr::addr_of!((*eq).equip_item_data);
        let selected_quick = std::ptr::read(std::ptr::addr_of!((*item).selected_quick_slot));
        let quick: Vec<i32> = (0..10).map(|i| std::ptr::read(std::ptr::addr_of!((*item).quick_slots[i].index))).collect();
        let magic = std::ptr::read(std::ptr::addr_of!((*eq).equip_magic_data).cast::<usize>());
        let spells = if magic >= 0x10000 {
            let m = magic as *const eldenring::cs::EquipMagicData;
            let sel = std::ptr::read(std::ptr::addr_of!((*m).selected_slot));
            let ids: Vec<i32> = (0..14).map(|i| std::ptr::read(std::ptr::addr_of!((*m).entries[i].param_id))).collect();
            format!("selected {sel}, ids {ids:?}")
        } else {
            "none".to_string()
        };
        format!("equipment ids {ids:?}; quick slot selected {selected_quick}, indexes {quick:?}; spells {spells}")
    };
    log::info!("spectate_hud: the watched player's items as this game holds them: {text}");
}

fn gate_fill(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    // SAFETY: `ori` is ilhook's trampoline of the gauge fill `(hud, frame time in xmm1, r8)` (its caller
    // `0x140772F00` sets rcx, xmm1 and r8); the float goes back in xmm1, r9 is inert.
    let f: extern "win64" fn(u64, f32, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    // spectate_items runs the step with the watched player's item descriptors swapped in (no double format).
    let ret = crate::spectate_items::around_hud_step(r.rcx as usize, || f(r.rcx, f32::from_bits(r.xmm1 as u32), r.r8, r.r9));
    let _ = catch_unwind(AssertUnwindSafe(|| after_fill(r.rcx as usize)));
    ret as usize
}

/// After the game filled the HUD copy: remember this player's own gauges, or show the watched player's.
fn after_fill(hud: usize) {
    if hud < 0x10000 {
        return;
    }
    let target = crate::boss_rules::spectating().filter(|_| crate::solo_rules::live_spectate_hud());
    let Some(chr) = target else {
        let own = GAUGES.map(|off| crate::patch::field::<i32>(hud, off));
        if let Ok(mut o) = OWN.lock() {
            *o = Some(own);
        }
        return;
    };
    log_items(chr);
    let now = GAUGES.map(|off| crate::patch::field::<i32>(hud, off));
    let Some((values, source)) = watched(chr, now) else { return };
    crate::spectate_items::set_watched_fp(chr, values[4]);
    for (off, v) in GAUGES.iter().zip(values) {
        // SAFETY: the HUD copy's i32 gauge fields, written right after the game filled them, on the game thread.
        unsafe { ((hud + off) as *mut i32).write_volatile(v) };
    }
    if logging(source) {
        log::info!("spectate_hud: the HUD shows the watched player (HP {} / {}, FP {} / {}, stamina {} / {}; from {source})", values[0], values[3], values[4], values[5], values[6], values[7]);
    }
}

/// Per frame on the game thread: while this player is dead, ask the others; send this player's gauges while another
/// player asks or is dead.
pub fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !crate::boss_rules::in_session_now() {
            return;
        }
        let ask_on = crate::solo_rules::live_spectate_hud() || crate::solo_rules::live_reload_at_host();
        if ask_on && crate::solo_rules::player_alive() == Some(false) {
            let due = LAST_ASK_SENT.lock().ok().is_some_and(|t| t.is_none_or(|t| t.elapsed() >= ASK_EVERY));
            if due {
                if let Ok(mut t) = LAST_ASK_SENT.lock() {
                    *t = Some(Instant::now());
                }
                crate::progress::report(KIND_WATCHING, SEQ.fetch_add(1, Ordering::Relaxed), "watching".to_string());
            }
        }
        let watched = crate::solo_rules::live_spectate_hud()
            && (asked_recently() || crate::boss_rules::other_player_dead())
            && !crate::boss_rules::held();
        let started = watched && !WAS_WATCHED.swap(watched, Ordering::Relaxed);
        if !watched {
            WAS_WATCHED.store(false, Ordering::Relaxed);
            return;
        }
        // Items: once when the watch begins, then only on a change.
        crate::spectate_items::send_due(started);
        // The skill box (docs/plans/2026-12-06/11-spectate-skill-box.md): the same rule, at most 4 a second.
        crate::spectate_items::send_skill_due(started);
        // The pouch (docs/plans/2026-12-09b/16-spectate-pouch.md): on a new watch, a change, and once a second while held.
        crate::spectate_items::send_pouch_due(started);
        let since = LAST_SENT.lock().ok().and_then(|t| t.map(|t| t.elapsed()));
        let Some(own) = OWN.lock().ok().and_then(|o| *o) else { return };
        let changed = LAST_VALUES.lock().ok().is_none_or(|l| *l != Some(own));
        let due = started || since.is_none_or(|e| e >= KEEP_ALIVE || (changed && e >= SEND_EVERY));
        if !due {
            return;
        }
        if let Ok(mut t) = LAST_SENT.lock() {
            *t = Some(Instant::now());
        }
        if let Ok(mut l) = LAST_VALUES.lock() {
            *l = Some(own);
        }
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        crate::progress::report(KIND_VITALS, seq, encode(&own));
    }));
}

/// Another game's gauges (flag_sync's progress dispatch).
pub fn on_vitals(from: u64, text: &str) {
    let Some(v) = decode(text) else {
        log::warn!("spectate_hud: unreadable gauges from another game: {text:?}");
        return;
    };
    if let Ok(mut r) = RECEIVED.lock() {
        r.get_or_insert_with(HashMap::new).insert(from, (v, Instant::now()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gauges_round_trip_as_text() {
        let v = [420, 420, 0, 455, 78, 95, 101, 120];
        assert_eq!(decode(&encode(&v)), Some(v));
        assert_eq!(decode("1 2 3"), None);
        assert_eq!(decode("1 2 3 4 5 6 7 8 9"), None);
        assert_eq!(decode("a 2 3 4 5 6 7 8"), None);
    }
}
