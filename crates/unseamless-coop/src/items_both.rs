//! Fork (2026-12-02): unique items and rewards go to both players. Owner's rule 1: "A unique item should go to both
//! players ... It should be as if you are playing a single player game, with another person also playing a single
//! player, but together." Each character keeps a ledger of what it already took (solo play too), so nobody ends up
//! with two or none. Static analysis of 2.7.2.0 (docs/PORT-2.7.2.0.md item 62):
//!
//! - a map pickup is `0x14055CD10(MapItemMan, item handle)`: the handle's node (`0x1405645D0`, deepest child `+0x10`,
//!   then siblings `+0x18`) carries `getItemFlagId` at `+0x28`; on a guest in another's world the pickup sets no flag
//!   (`0x140562080` skips it for lobby 6 and world type != 0), so it is caught here, for host and guest alike;
//! - an event script's reward is the lot award `0x140564170` from EMEVD 2003:4 (return `0x14056DFED`);
//! - a copy is the same lot awarded on the other game (flag_sync `award_lot`, the guest rolling as a single player),
//!   which sets the lot's flags itself; on a guest those flags also go into its own save at once (there is no queue).
//!
//! 2026-12-03 (test 1, owner): "The guest picking up an item picked it up for the host. It should be: the guest picks it
//! up, and the host can also pick it up." Live switch `own_pickups` (on): map treasures are no longer copied; each player
//! picks up its own (the ledger still refuses a second copy of the same treasure for one character). Event rewards are
//! still copied. Live switch `quiet_items` (on): a copy arrives with only the game's own item popup.
//!
//! Ledger: `unseamless-coop/ledger/<character>.txt`, one flag per line: every item-lot flag this character's game sets
//! (flag_sync's setter hook), the copies it got, and at each own-world load every treasure flag already on there.
//!
//! 2026-12-04 (docs/plans/2026-12-04/02-world-state-drift.md, live switch `pickup_flags`): the ledger is keyed by the
//! character's name only, so a new character with an old name inherited an earlier one's ledger and was refused items
//! it never took. "Already have it" follows the character's own save now; the ledger is only the fallback for an own
//! save that cannot be read. A guest's pickup sets its item flag in its own save at the moment of the pickup
//! (`flag_sync::pickup_kept`); a flag whose own-save write was not confirmed is refused again for this run only (in
//! memory, never written anywhere). Nothing is ever written into a save from the ledger. With the older live switch
//! `world_changes` off the own save can never get a per-world flag from another's world, so for those flags a guest's
//! ledger entry still decides (`not_in_own_save_yet`).

use std::collections::HashSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState};
use ilhook::x64::{CallbackOption, HookFlags, Registers};

/// Progress kind: this player picked up a unique map treasure (`id` = its `getItemFlagId`).
pub const KIND_TREASURE: u8 = 21;
/// Progress kind: an event script gave this player an item lot (`id` = the lot): boss and event rewards.
pub const KIND_EVENT_LOT: u8 = 22;

const PICKUP_OFFSET: usize = 0x1_4055_cd10 - 0x1_4000_0000;
const PICKUP_PROLOGUE: [u8; 17] =
    [0x48, 0x8B, 0xC4, 0x55, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8D, 0x6C, 0x24, 0x80];
const FIND_NODE_OFFSET: usize = 0x1_4056_45d0 - 0x1_4000_0000;
const FIND_NODE_PROLOGUE: [u8; 16] =
    [0x48, 0x89, 0x5C, 0x24, 0x08, 0x89, 0x54, 0x24, 0x10, 0x55, 0x56, 0x57, 0x48, 0x8B, 0xEC, 0x48];
/// Copies wait for the player to be in the world, one at a time.
const COPY_GAP: Duration = Duration::from_millis(600);

static ARMED: AtomicBool = AtomicBool::new(false);
static BASE: AtomicUsize = AtomicUsize::new(0);
static LOGS: AtomicU32 = AtomicU32::new(0);
const LOG_MAX: u32 = 2000;

struct Ledger {
    name: String,
    flags: HashSet<u32>,
}
static LEDGER: Mutex<Option<Ledger>> = Mutex::new(None);
/// Copies to give: (kind, id, who).
static PENDING: Mutex<Vec<(u8, u32, String)>> = Mutex::new(Vec::new());
static LAST_COPY: Mutex<Option<Instant>> = Mutex::new(None);
/// The "a reward copy waits" line was written for this wait.
static WAIT_SAID: AtomicBool = AtomicBool::new(false);
static SEEDED_LOAD: AtomicU32 = AtomicU32::new(u32::MAX);
static SKIP_NOTICES: Mutex<Option<HashSet<u32>>> = Mutex::new(None);
/// Flags a guest picked up in this run whose own-save write was not confirmed: (character name, flags). Replaced when
/// the name changes; memory only, never used at home.
static UNCONFIRMED: Mutex<Option<(String, HashSet<u32>)>> = Mutex::new(None);
static LEDGER_ONLY_LOGS: AtomicU32 = AtomicU32::new(0);

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects (MapItemMan nodes found by the game's own lookup).
    unsafe { (addr as *const T).read_volatile() }
}

fn logging() -> bool {
    LOGS.fetch_add(1, Ordering::Relaxed) < LOG_MAX
}

fn lobby() -> Option<LobbyState> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
}

fn in_session() -> bool {
    matches!(lobby(), Some(LobbyState::Host | LobbyState::Client))
}

fn ledger_file(name: &str) -> Option<std::path::PathBuf> {
    let clean: String = name.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '_' }).collect();
    let dir = crate::logger::active_log_dir()?.parent()?.join("ledger");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir.join(format!("{}.txt", clean.trim())))
}

/// The current character's ledger (loaded on first use and when the character changes).
fn with_ledger<R>(f: impl FnOnce(&mut Ledger) -> R) -> Option<R> {
    let name = crate::flag_sync::own_name();
    if name == "Your partner" {
        return None;
    }
    let mut guard = LEDGER.lock().ok()?;
    if guard.as_ref().map(|l| l.name.as_str()) != Some(name.as_str()) {
        let flags = ledger_file(&name)
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|t| t.lines().filter_map(|l| l.trim().parse().ok()).collect())
            .unwrap_or_default();
        *guard = Some(Ledger { name, flags });
    }
    guard.as_mut().map(f)
}

/// An item-lot flag this character took (flag_sync's setter hook, copies, the own-world seed).
pub fn note_taken(flag: u32) {
    let added = with_ledger(|l| l.flags.insert(flag).then(|| l.name.clone())).flatten();
    if let Some(name) = added
        && let Some(path) = ledger_file(&name)
    {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{flag}");
        }
    }
}

fn pickup_flags_on() -> bool {
    crate::solo_rules::live(crate::solo_rules::Live::PickupFlags)
}

fn in_ledger(flag: u32) -> bool {
    with_ledger(|l| l.flags.contains(&flag)).unwrap_or(false)
}

/// Whether this character picked `flag` up in this run without its own-save write being confirmed.
fn unconfirmed(flag: u32) -> bool {
    let name = crate::flag_sync::own_name();
    UNCONFIRMED.lock().ok().is_some_and(|u| u.as_ref().is_some_and(|(who, flags)| *who == name && flags.contains(&flag)))
}

/// A flag this guest took in this run whose own-save write was not confirmed (a pickup or copy, or flag_sync's setter
/// hook for a lot the game itself awarded here). Memory only.
pub(crate) fn remember_unconfirmed(flag: u32) {
    let name = crate::flag_sync::own_name();
    if let Ok(mut guard) = UNCONFIRMED.lock() {
        if guard.as_ref().is_none_or(|(who, _)| *who != name) {
            *guard = Some((name, HashSet::new()));
        }
        if let Some((_, flags)) = guard.as_mut() {
            flags.insert(flag);
        }
    }
}

/// Whether a character already has the item behind a flag. In its own world (`world_type` 0) the flag itself says so;
/// as a guest its own save does (`home`), or this run's unconfirmed pickups when the save reads off. The name-keyed
/// ledger decides only when the save cannot be read.
fn taken_verdict(world_type: u8, here: Option<bool>, home: Option<bool>, unconfirmed: bool, ledger: bool) -> bool {
    if world_type == 0 {
        here == Some(true) || (here.is_none() && ledger)
    } else {
        match home {
            Some(true) => true,
            Some(false) => unconfirmed,
            None => ledger,
        }
    }
}

/// What stands for "taken, the own-save write not confirmed" in [`taken_verdict`]: this run's memory, or the ledger for
/// a flag whose own-save write is switched off (live switch `world_changes` off: the own save can never get such a flag
/// from another's world, so it cannot be the test, and the ledger keeps deciding as it did before `pickup_flags`).
fn not_in_own_save_yet(unconfirmed: bool, ledger: bool, home_writes_off: bool) -> bool {
    unconfirmed || (ledger && home_writes_off)
}

/// Whether this character already has the item behind `flag`: its own save (live switch `pickup_flags`; the ledger
/// when the save cannot be read or cannot be written), or with the switch off the ledger, or (in its own world) the
/// flag itself.
fn already_taken(flag: u32) -> bool {
    if !pickup_flags_on() {
        return in_ledger(flag) || (crate::flag_sync::this_world_type() == 0 && crate::flag_sync::read_flag(flag) == Some(true));
    }
    // Each read on its own: no ledger lock is held across the two game reads.
    let world = crate::flag_sync::this_world_type();
    let here = crate::flag_sync::read_flag(flag);
    let home = crate::flag_sync::home_value(flag);
    let ledger = in_ledger(flag);
    let pending = not_in_own_save_yet(unconfirmed(flag), ledger, crate::flag_sync::home_writes_off(flag));
    taken_verdict(world, here, home, pending, ledger)
}

/// A guest's own award of a lot it already has (a copy came first): skipped, so it is not given twice.
pub fn award_is_double(lot: u32) -> bool {
    if lobby() != Some(LobbyState::Client) || crate::flag_sync::this_world_type() == 0 {
        return false;
    }
    let Some(flag) = crate::flag_sync::lot_flag(lot) else {
        return false;
    };
    // A guest in another's world: with `pickup_flags` its own save decides (rule 1, "nobody ends up with two or none":
    // a reward whose flag the own save already has is not given a second time by the host world's script).
    let double = if pickup_flags_on() { already_taken(flag) } else { in_ledger(flag) };
    if double && logging() {
        log::info!("items_both: lot {lot} (flag {flag}) awarded again on this guest — it already has it; skipped");
    }
    double
}

/// flag_sync's award hook: an event script gave this game's player a lot.
pub fn event_lot_awarded(lot: u32) {
    if !ARMED.load(Ordering::Relaxed) || crate::flag_sync::remembrance_lot(lot) || crate::flag_sync::lot_flag(lot).is_none() {
        return;
    }
    if logging() {
        log::info!("items_both: an event script gave lot {lot} — the other players get theirs");
    }
    crate::progress::report(KIND_EVENT_LOT, lot, crate::flag_sync::own_name());
}

/// Another game's player found a treasure / got an event reward: this player gets their own copy (queued for a moment
/// it is in the world).
pub fn on_progress(kind: u8, id: u32, who: &str) {
    if kind == KIND_TREASURE && crate::solo_rules::live_own_pickups() {
        // Each player picks up its own (test 1): another player's pickup leaves this one's item on the ground.
        return;
    }
    if let Ok(mut q) = PENDING.lock()
        && q.len() < 256
    {
        q.push((kind, id, who.to_string()));
    }
}

fn give_copy(kind: u8, id: u32, who: &str) {
    let (lot, flag, what) = match kind {
        KIND_TREASURE => (crate::flag_sync::treasure_lot(id), Some(id), "found an item"),
        _ => (Some(id), crate::flag_sync::lot_flag(id), "received a reward"),
    };
    let (Some(lot), Some(flag)) = (lot, flag) else {
        log::warn!("items_both: {who}'s {} ({id}) is not a known lot here", if kind == KIND_TREASURE { "treasure" } else { "reward" });
        return;
    };
    if already_taken(flag) {
        log::info!("items_both: {who} {what} (lot {lot}, flag {flag}) — this character already has it");
        return;
    }
    crate::flag_sync::give_lot(lot);
    note_taken(flag);
    if !crate::flag_sync::pickup_kept(flag) {
        remember_unconfirmed(flag);
    }
    log::info!("items_both: {who} {what} — gave this player lot {lot} (flag {flag})");
    if !crate::solo_rules::live_quiet_items() {
        crate::flag_sync::show_notice(format!("{who} {what} — you got yours"));
    }
}

/// The flags of the pickup's nodes (as `0x14055CD10` walks them).
fn pickup_flags(man: usize, handle: u32) -> Vec<u32> {
    let base = BASE.load(Ordering::Relaxed);
    let find = base + FIND_NODE_OFFSET;
    if man < 0x10000 || !crate::patch::code_matches(find, &FIND_NODE_PROLOGUE) {
        return Vec::new();
    }
    // SAFETY: the byte-checked lookup the pickup itself calls first (rcx MapItemMan, edx handle) -> node or null, on
    // the game thread inside the pickup's own call.
    let mut node = unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, u32) -> usize>(find)(man, handle) };
    let mut flags = Vec::new();
    if node < 0x10000 {
        return flags;
    }
    for _ in 0..16 {
        let child = peek::<usize>(node + 0x10);
        if child < 0x10000 {
            break;
        }
        node = child;
    }
    for _ in 0..16 {
        if node < 0x10000 {
            break;
        }
        let flag = peek::<u32>(node + 0x28);
        if flag != 0 && flag != u32::MAX {
            flags.push(flag);
        }
        node = peek::<usize>(node + 0x18);
    }
    flags
}

fn call_original(r: &Registers, ori: usize) -> u64 {
    // SAFETY: `ori` is ilhook's trampoline for `0x14055CD10(rcx, edx)`; extra arguments are inert.
    let ori_fn: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    ori_fn(r.rcx, r.rdx, r.r8, r.r9)
}

fn gate_pickup(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let unique = catch_unwind(AssertUnwindSafe(|| {
        if !crate::solo_rules::live_items_both() {
            return Vec::new();
        }
        pickup_flags(r.rcx as usize, r.rdx as u32)
            .into_iter()
            .filter(|f| crate::flag_sync::treasure_lot(*f).is_some())
            .collect::<Vec<_>>()
    }))
    .unwrap_or_default();
    let session = in_session();
    if !unique.is_empty() && unique.iter().all(|f| already_taken(*f)) {
        // This character has it already (taken in its own world, or a copy): the partner gets theirs.
        let first = SKIP_NOTICES.lock().ok().is_some_and(|mut s| s.get_or_insert_with(HashSet::new).insert(unique[0]));
        if first {
            log::info!("items_both: a treasure this character already has (flags {unique:?}) — not taken twice");
            crate::flag_sync::show_notice("You already have this item".to_string());
            if session && !crate::solo_rules::live_own_pickups() {
                for f in &unique {
                    crate::progress::report(KIND_TREASURE, *f, crate::flag_sync::own_name());
                }
            }
        }
        return 0;
    }
    // A ledger entry the own save does not confirm (an earlier character of the same name): taken normally, once.
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !pickup_flags_on() {
            return;
        }
        for f in &unique {
            if in_ledger(*f) && !already_taken(*f) && LEDGER_ONLY_LOGS.fetch_add(1, Ordering::Relaxed) < 50 {
                log::info!("items_both: flag {f} is in this name's ledger but this character's own save reads off — taken normally");
            }
        }
    }));
    let ret = call_original(r, ori);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        for f in &unique {
            note_taken(*f);
            // A guest's pickup sets no flag in the game: it goes into this character's own save now.
            if !crate::flag_sync::pickup_kept(*f) {
                remember_unconfirmed(*f);
            }
            if session && !crate::solo_rules::live_own_pickups() {
                crate::progress::report(KIND_TREASURE, *f, crate::flag_sync::own_name());
            }
        }
        if !unique.is_empty() && logging() {
            let note = match (session, crate::solo_rules::live_own_pickups()) {
                (false, _) => "",
                (true, true) => " — the other players pick up their own",
                (true, false) => " — the other players get theirs",
            };
            log::info!("items_both: picked up a treasure (flags {unique:?}, world type {}){note}", crate::flag_sync::this_world_type());
        }
    }));
    ret as usize
}

/// Per frame on the game thread: give queued copies; seed the ledger at each own-world load.
pub fn tick() {
    if !ARMED.load(Ordering::Relaxed) {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let present = crate::sdk::with_active_main_player(|_| ()).is_some();
        if !present {
            return;
        }
        seed();
        let due = LAST_COPY.lock().ok().is_some_and(|t| t.is_none_or(|t| t.elapsed() >= COPY_GAP));
        if !due {
            return;
        }
        // Spec 2026-12-11/03 (`boss_reward_after_load`, PORT item 189): a guest's event reward copy right after its boss
        // defeat waits for its next load (build 27: its item-get queue stayed stuck from the kill to that load).
        // Revised after review: the fight holds too, one clock, a busy defeat record holds, cap 180 s, a release line.
        let (waits, release) = reward_waits_now();
        let next = PENDING.lock().ok().and_then(|mut q| {
            let i = q.iter().position(|(kind, _, _)| *kind == KIND_TREASURE || !waits)?;
            Some(q.remove(i))
        });
        if waits && PENDING.lock().ok().is_some_and(|q| q.iter().any(|(kind, _, _)| *kind != KIND_TREASURE)) && !WAIT_SAID.swap(true, Ordering::Relaxed) {
            log::info!("items_both: a reward copy waits - this guest's boss fight is on, or its defeat was under 180 s ago and no load has ended after it (its item-get queue stayed stuck there in build 27)");
        }
        if !waits && WAIT_SAID.swap(false, Ordering::Relaxed) {
            log::info!("items_both: the held reward copies go now - {}", release_text(release));
        }
        if let Some((kind, id, who)) = next {
            if let Ok(mut t) = LAST_COPY.lock() {
                *t = Some(Instant::now());
            }
            give_copy(kind, id, &who);
        }
    }));
}

/// Whether a boss reward copy waits now ([`unseamless_core::boss_reward::reward_waits`]), and why it goes when not.
fn reward_waits_now() -> (bool, unseamless_core::boss_reward::Release) {
    use unseamless_core::boss_reward::{Release, release_reason, reward_waits, wait_inputs};
    let guest = crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state == LobbyState::Client).unwrap_or(false);
    let switch = crate::solo_rules::live_boss_reward_after_load();
    if !guest || !switch {
        return (false, Release::NoHold);
    }
    let (since, after) = wait_inputs(
        crate::boss_clear::last_defeat_ms(),
        crate::net_watch::mono_ms(),
        crate::session_probe::last_load_end_ms(),
        crate::join_speed::in_load(),
    );
    let waits = reward_waits(switch, guest, crate::boss_rules::fight_on(), since, after);
    (waits, if waits { Release::NoHold } else { release_reason(switch, guest, since, after) })
}

/// Spec 2026-12-11/03 revised: whether a guest's boss reward copies (event lots here; remembrances and NPC gifts in
/// flag_sync.rs) are held now.
pub(crate) fn reward_hold_now() -> bool {
    reward_waits_now().0
}

/// The release line's reason (pure).
pub(crate) fn release_text(r: unseamless_core::boss_reward::Release) -> String {
    use unseamless_core::boss_reward::Release;
    match r {
        Release::Load(ms) => format!("a load that ended after the defeat has been over {:.1} s", ms as f64 / 1000.0),
        Release::Cap => "180 s after the defeat with no load after it (the cap; the item-get queue may still be stuck as in build 27)".to_string(),
        Release::NoHold => "no hold any more (no defeat to wait on, not a guest, or the switch off)".to_string(),
    }
}

/// The release reason now, for flag_sync's held copies.
pub(crate) fn release_now_text() -> String {
    release_text(reward_waits_now().1)
}

/// At each load of this character's own world: every treasure flag already on there goes into its ledger (also what
/// it took before the mod).
fn seed() {
    if crate::flag_sync::this_world_type() != 0 {
        return;
    }
    let load = crate::world_load::seq();
    if SEEDED_LOAD.swap(load, Ordering::Relaxed) == load {
        return;
    }
    let flags = crate::flag_sync::treasure_flags();
    if flags.is_empty() {
        SEEDED_LOAD.store(u32::MAX, Ordering::Relaxed);
        return;
    }
    let mut added = 0;
    for f in flags {
        if crate::flag_sync::read_flag(f) == Some(true) && with_ledger(|l| !l.flags.contains(&f)).unwrap_or(false) {
            note_taken(f);
            added += 1;
        }
    }
    let total = with_ledger(|l| l.flags.len()).unwrap_or(0);
    log::info!("items_both: own world loaded — {added} treasure flag(s) added to this character's ledger ({total} in all)");
    // 2026-12-02: a pickup this character took (in its ledger) lay on its ground again. Which ledger flags this world
    // has off right at the load (the save never had them, or they are an earlier character's of the same name) - log
    // only: nothing is written; the own save decides, so such an item is picked up normally if found again.
    let mut off: Vec<u32> = with_ledger(|l| {
        l.flags
            .iter()
            .copied()
            .filter(|f| crate::flag_sync::treasure_lot(*f).is_some() && crate::flag_sync::read_flag(*f) == Some(false))
            .collect()
    })
    .unwrap_or_default();
    if !off.is_empty() {
        off.sort_unstable();
        log::info!(
            "items_both: own world loaded — {} flag(s) of this name's ledger read off in this character's own save (picked up normally if found again): {:?}",
            off.len(),
            &off[..off.len().min(32)]
        );
    }
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let site = base + PICKUP_OFFSET;
    if !crate::patch::code_matches(site, &PICKUP_PROLOGUE) {
        log::warn!("items_both: the map pickup at {site:#x} moved; treasure copies off");
        return;
    }
    // SAFETY: a byte-verified entry (mov/push/lea only in the stolen bytes); the body calls the original or returns 0.
    match unsafe { crate::hook::place_retn("items_both: PICKUP_OFFSET", site, gate_pickup, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            ARMED.store(true, Ordering::Relaxed);
            log::info!("items_both: the map pickup hooked at {site:#x}");
        }
        Err(e) => log::error!("items_both: hooking the map pickup failed: {e:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taken_follows_the_own_save_and_the_ledger_only_when_unreadable() {
        // At home the flag itself says so; a ledger entry alone (an earlier character of the same name) does not.
        assert!(taken_verdict(0, Some(true), Some(true), false, false));
        assert!(!taken_verdict(0, Some(false), Some(false), false, true));
        assert!(taken_verdict(0, None, None, false, true));
        assert!(!taken_verdict(0, None, None, false, false));
        // As a guest the own save decides, whatever the host's world reads.
        assert!(taken_verdict(1, Some(false), Some(true), false, false));
        assert!(!taken_verdict(1, Some(true), Some(false), false, true));
        // A pickup of this run whose own-save write was not confirmed is still refused in this run.
        assert!(taken_verdict(1, Some(true), Some(false), true, false));
        // An unreadable own save falls back to the ledger.
        assert!(taken_verdict(1, Some(true), None, false, true));
        assert!(!taken_verdict(1, Some(true), None, true, false));
    }

    #[test]
    fn the_ledger_still_decides_for_a_guest_whose_home_writes_are_switched_off() {
        // `world_changes` off: the own save never gets a per-world flag, so a ledger entry (the guest's own award or
        // pickup) must still stop a second copy, as it did before the own save became the test.
        assert!(not_in_own_save_yet(false, true, true));
        assert!(taken_verdict(1, Some(true), Some(false), not_in_own_save_yet(false, true, true), true));
        // With home writes on (the default) a ledger entry alone decides nothing: an earlier character's of the same name.
        assert!(!not_in_own_save_yet(false, false, true));
        assert!(!not_in_own_save_yet(false, true, false));
        assert!(!taken_verdict(1, Some(true), Some(false), not_in_own_save_yet(false, true, false), true));
        // This run's memory counts either way (also an award the setter hook could not write home).
        assert!(not_in_own_save_yet(true, false, false));
        assert!(taken_verdict(1, Some(true), Some(false), not_in_own_save_yet(true, false, false), false));
        // At home the flag itself decides, whatever the switch says.
        assert!(!taken_verdict(0, Some(false), Some(false), not_in_own_save_yet(false, true, true), true));
    }
}
