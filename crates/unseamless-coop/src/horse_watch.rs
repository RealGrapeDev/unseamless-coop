//! Fork (2026-12-02): another player's Torrent. Run 36 (owner): the host could ride Torrent, "but torrent
//! was invisible for the guest, even without teleporting ... just invisible when I got on torrent in
//! front of the guest."
//!
//! Static analysis of 2.7.2.0 (read-only): every player's horse exists on every game ahead of time
//! (PlayerGameData +0x950 is its FieldInsHandle; the remote-player creator `0x140B091A0` makes the remote
//! player's at `0x140B09413`, in "backread": ChrIns +0x20 = 1). Only `0x14065ACB0` (the summon: places it,
//! +0x20 = 0, mounts or stores the pending pair) brings a horse out, and its usual caller (the PlayerIns
//! update `0x140661030`) runs it for the game's own main player only. The rider's mount packet (0x12,
//! receive loop `0x1404EF060` -> `0x140478580`) finds the remote horse still in backread and only stores a
//! pending pair (rider `[chr+0x18]+0x84` = 5, horse 6). So on the other game the horse never appears.
//!
//! This module:
//! - logs, on change, each remote player's horse as this game sees it (found, +0x20 backread, +0x1C4,
//!   +0x1C5, +0x1C8, the rider's / horse's pending ride state +0x84 / +0x88 under +0x18), and both games'
//!   horse handles (a collision would map the other's horse onto this one);
//! - live switch `remote_horse_summon` (on since run 37's log confirmed the chain: the host's mount reached
//!   the guest as rider pending 5 / horse pending 6 with the horse in backread): the moment a remote rider's
//!   pending mount appears (+0x84 = 5) with its horse still in backread, this game runs the game's own
//!   main-player summon for that rider, as the PlayerIns update does at `0x14066113F`:
//!   `0x14065ED90(player, &pos, &rot, horse)` (where to place it; false = no summon) then
//!   `0x14065ACB0(player, &pos, &rot, 0, 1)` (r9 = 0, the stack byte = 1).

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use eldenring::cs::{CSSessionManager, LobbyState, WorldChrMan};

const LOOKUP_OFFSET: usize = 0x1_4050_8cd0 - 0x1_4000_0000;
const LOOKUP_PROLOGUE: [u8; 9] = [0x48, 0x83, 0xEC, 0x28, 0xE8, 0x17, 0xFF, 0xFF, 0xFF];
const SUMMON_PREP_OFFSET: usize = 0x1_4065_ed90 - 0x1_4000_0000;
const SUMMON_PREP_PROLOGUE: [u8; 11] = [0x48, 0x8B, 0xC4, 0x55, 0x53, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55];
const SUMMON_OFFSET: usize = 0x1_4065_acb0 - 0x1_4000_0000;
const SUMMON_PROLOGUE: [u8; 16] = [0x40, 0x56, 0x57, 0x41, 0x56, 0x48, 0x83, 0xEC, 0x40, 0x48, 0xC7, 0x44, 0x24, 0x28, 0xFE, 0xFF];

static BASE: AtomicUsize = AtomicUsize::new(0);

#[derive(Default)]
struct State {
    /// Last logged state per remote player (address -> text).
    logged: HashMap<usize, String>,
    /// Last pending-ride value per remote player (address -> +0x84).
    pending: HashMap<usize, i32>,
    /// Summons to look at again: (rider, horse handle, when summoned, checks done).
    after: Vec<(usize, u64, std::time::Instant, u8)>,
    /// Riders whose current pending mount was summoned for (cleared when the pending mount ends).
    summoned: std::collections::HashSet<usize>,
}

/// CSRideNode's mount send (vtable `0x142A3F458` slot +0x48): `0x140478BF0(horse node, rider node) -> sent`, builds
/// packet 0x12 type 3 (both net ids and places) and sends it to every member (`0x140CA0D70` -> `0x140CB2450`).
/// The game sends it once, when a mount starts (the ride manager's flush `0x1404EEFD7`); nothing re-sends it, so a
/// game that loads in while this player rides never learns of the mount and shows the rider floating, the horse
/// parked (owner: "if a player is on torrent while the other is loading into the area, torrent is invisible").
const MOUNT_SEND_OFFSET: usize = 0x1_4047_8bf0 - 0x1_4000_0000;
const MOUNT_SEND_HEAD: [u8; 16] = [0x48, 0x8B, 0xC4, 0x55, 0x57, 0x41, 0x56, 0x48, 0x8B, 0xEC, 0x48, 0x81, 0xEC, 0x80, 0x00, 0x00];
const RIDE_NODE_VTABLE: usize = 0x1_42a3_f458 - 0x1_4000_0000;
/// The ride node's partner lookup: `0x1404F0A60(rider node) -> horse ChrIns` (`0x140508CD0(WCM, node+0x18)`).
const PARTNER_OFFSET: usize = 0x1_404f_0a60 - 0x1_4000_0000;
const PARTNER_HEAD: [u8; 9] = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0xD9];
/// Re-sends after another game finished loading (seconds): its copy of this rider may be built a little later.
const RESEND_AT: [f32; 3] = [0.0, 1.5, 4.0];
static RESENDS: Mutex<Vec<std::time::Instant>> = Mutex::new(Vec::new());

/// From show_players: another game finished a load. If this game's player is riding, its mount is sent again
/// (now and twice more), so that game summons the horse under the rider (the receiver skips a mount it has).
pub fn resend_mount_soon() {
    let now = std::time::Instant::now();
    if let Ok(mut q) = RESENDS.lock() {
        q.clear();
        q.extend(RESEND_AT.iter().map(|s| now + std::time::Duration::from_secs_f32(*s)));
    }
}

fn ride_node(chr: usize) -> usize {
    peek::<usize>(peek::<usize>(peek::<usize>(chr + 0x190) + 0xe8) + 0x10)
}

/// One re-send of this game's own mount, when it is riding (rider node state 3, the horse's node state 4 and the
/// horse's node naming this player).
fn resend_mount(base: usize, main: usize) {
    if !crate::solo_rules::live_remote_horse_summon() {
        return;
    }
    let rider_node = ride_node(main);
    if rider_node < 0x10000 || peek::<i32>(rider_node + 0x50) != 3 {
        return;
    }
    let reads = |off: usize, bytes: &[u8]| (0..bytes.len()).all(|i| peek::<u8>(base + off + i) == bytes[i]);
    if !reads(MOUNT_SEND_OFFSET, &MOUNT_SEND_HEAD) || !reads(PARTNER_OFFSET, &PARTNER_HEAD) {
        log::warn!("horse_watch: the mount send does not read as expected; not re-sending");
        return;
    }
    // SAFETY: the byte-checked partner lookup the game itself uses on a ride node, on the game thread.
    let horse = unsafe { std::mem::transmute::<usize, extern "win64" fn(usize) -> usize>(base + PARTNER_OFFSET)(rider_node) };
    let horse_node = ride_node(horse);
    let ok = horse >= 0x10000
        && horse_node >= 0x10000
        && peek::<i32>(horse_node + 0x50) == 4
        && peek::<u64>(horse_node + 0x18) == peek::<u64>(main + 8)
        && peek::<usize>(horse_node) == base + RIDE_NODE_VTABLE
        && peek::<usize>(base + RIDE_NODE_VTABLE + 0x48) == base + MOUNT_SEND_OFFSET;
    if !ok {
        log::info!("horse_watch: riding, but the horse's ride node does not read as this mount's; not re-sending");
        return;
    }
    // SAFETY: CSRideNode's own send (vtable +0x48), called with the argument order of the game's flush
    // (0x1404EEFC3..D7: rcx = the horse's node, rdx = the rider's), on the game thread.
    let sent = unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, usize) -> u8>(base + MOUNT_SEND_OFFSET)(horse_node, rider_node) };
    log::info!("horse_watch: this player is riding — its mount sent again for a game that just loaded (sent {})", sent != 0);
}

/// When to look at a summoned horse again (seconds after the summon).
const CHECK_AT: [f32; 3] = [0.5, 2.0, 5.0];

/// A character's physics position and its active / draw flags, when it is active (modules wired).
fn chr_state(addr: usize) -> String {
    if addr < 0x10000 {
        return "none".to_string();
    }
    // SAFETY: a ChrIns the game's own lookup returned this frame, on the game thread; its module pointers
    // are read only when its active flag says they are wired.
    unsafe {
        let chr = &*(addr as *const eldenring::cs::ChrIns);
        let active = chr.chr_flags1c8.is_active();
        let render = chr.chr_flags1c5.enable_render();
        if active {
            let p = chr.modules.physics.position;
            format!("at ({:.1}, {:.1}, {:.1}) block {:#x}, active, draw {render}", p.0, p.1, p.2, chr.block_id.0)
        } else {
            format!("not active, draw {render}, block {:#x}", chr.block_id.0)
        }
    }
}
static STATE: Mutex<Option<State>> = Mutex::new(None);

#[repr(C, align(16))]
#[derive(Default)]
struct Vec4([f32; 4]);

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects.
    unsafe { (addr as *const T).read_volatile() }
}

fn code_reads(site: usize, expected: &[u8]) -> bool {
    (0..expected.len()).all(|i| peek::<u8>(site + i) == expected[i])
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
}

/// The character lookup's entry (with the callee its rel32 names) read as expected, checked once: a mismatch stops
/// every lookup for good. False before [`install`].
static LOOKUP_CHECKED: OnceLock<bool> = OnceLock::new();

/// Whether the game's character lookup `0x140508CD0` may be called (its 9-byte guard matched; boss_rules logs once
/// when it does not).
pub(crate) fn lookup_ok() -> bool {
    let base = BASE.load(Ordering::Relaxed);
    base != 0 && *LOOKUP_CHECKED.get_or_init(|| code_reads(base + LOOKUP_OFFSET, &LOOKUP_PROLOGUE))
}

/// The game's lookup `(WorldChrMan, &FieldInsHandle) -> ChrIns*` on a copy of `handle` (never a pointer into game
/// memory that could change under the call). Callers have checked [`lookup_ok`] and a non-null WorldChrMan.
fn lookup_in(base: usize, wcm: usize, handle: u64) -> usize {
    let local = handle;
    // SAFETY: the byte-checked lookup the game calls from 266 sites (its own HUD loop for the boss bars among them):
    // no lock, no allocation, no write; WorldChrMan is non-null (the block path reads +0x10ED8 without a check); the
    // handle is a local copy. Game thread only.
    unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, *const u64) -> usize>(base + LOOKUP_OFFSET)(wcm, &local) }
}

/// WorldChrMan's address while this game's main player is active (not in a load), else `None`.
fn ready_world() -> Option<usize> {
    crate::sdk::with_instance::<WorldChrMan, _>(|w| {
        let active = w.main_player.as_ref().is_some_and(|p| {
            use fromsoftware_shared::Subclass;
            p.superclass().chr_flags1c8.is_active()
        });
        active.then_some(w as *const WorldChrMan as usize)
    })
    .flatten()
}

/// Whether [`chr_by_handle`] can run now: the lookup's guard matched, WorldChrMan exists and this game's main player is
/// active (not a load). `false` means "unknown", not "not found".
pub(crate) fn lookup_ready() -> bool {
    lookup_ok() && ready_world().is_some()
}

/// The character a FieldInsHandle names, through the game's own lookup (boss_rules: a boss bar's boss). `None`: not
/// found, or the lookup cannot run now (see [`lookup_ready`]). Game thread only.
pub(crate) fn chr_by_handle(handle: u64) -> Option<usize> {
    if !lookup_ok() {
        return None;
    }
    let wcm = ready_world()?;
    let chr = lookup_in(BASE.load(Ordering::Relaxed), wcm, handle);
    (chr >= 0x10000).then_some(chr)
}

/// Every frame on the game thread (reads; the summon only at a pending mount's first frame).
pub fn tick() {
    let _ = std::panic::catch_unwind(frame);
}

fn frame() {
    let base = BASE.load(Ordering::Relaxed);
    let in_session = crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        matches!(crate::session::read(s).lobby_state, LobbyState::Host | LobbyState::Client)
    })
    .unwrap_or(false);
    if base == 0 || !in_session || !lookup_ok() {
        return;
    }
    let Some((wcm, main, others)) = crate::sdk::with_instance::<WorldChrMan, _>(|w| {
        let main = w.main_player.as_ref().map(|p| p.as_ptr() as usize).unwrap_or(0);
        let set = &w.player_chr_set;
        let others: Vec<usize> = (0..set.capacity as usize)
            .filter_map(|i| {
                // SAFETY: an index inside the set's entry array; a plain read of its pointer.
                let chr = unsafe { std::ptr::read(std::ptr::addr_of!((*set.entries.as_ptr().add(i)).chr_ins)) };
                chr.map(|c| c.as_ptr() as usize).filter(|a| *a != main)
            })
            .collect();
        (w as *const WorldChrMan as usize, main, others)
    }) else {
        return;
    };
    let own_handle = peek::<u64>(peek::<usize>(main + 0x580) + 0x950);
    let due = RESENDS.lock().map(|mut q| {
        let now = std::time::Instant::now();
        let n = q.len();
        q.retain(|t| *t > now);
        n != q.len()
    });
    if due.unwrap_or(false) {
        resend_mount(base, main);
    }
    let Ok(mut guard) = STATE.lock() else { return };
    let state = guard.get_or_insert_with(State::default);
    state.logged.retain(|a, _| others.contains(a));
    state.pending.retain(|a, _| others.contains(a));
    // The byte-checked lookup (WorldChrMan, &FieldInsHandle) -> ChrIns* or null, on the game thread, on a copy of the
    // handle (chr_by_handle's own call; this frame keeps its own guards, without the main player's active test).
    let lookup = |wcm: usize, handle: u64| lookup_in(base, wcm, handle);
    for rider in others {
        let pgd = peek::<usize>(rider + 0x580);
        if pgd < 0x10000 {
            continue;
        }
        let handle_at = (pgd + 0x950) as *const u64;
        let horse = lookup(wcm, peek::<u64>(handle_at as usize));
        let rider_ride = peek::<usize>(rider + 0x18);
        let (rp, rpp) = (peek::<i32>(rider_ride + 0x84), peek::<u64>(rider_ride + 0x88));
        let text = if horse < 0x10000 {
            format!("horse not found (handle {:#x}; this game's own {own_handle:#x}); rider pending {rp} {rpp:#x}", peek::<u64>(handle_at as usize))
        } else {
            let horse_ride = peek::<usize>(horse + 0x18);
            format!(
                "horse found: backread {} +1C4 {:#x} +1C5 {:#x} +1C8 {:#x}; rider pending {rp} {rpp:#x}, horse pending {} (handle {:#x}; own {own_handle:#x})",
                peek::<u8>(horse + 0x20),
                peek::<u8>(horse + 0x1c4),
                peek::<u8>(horse + 0x1c5),
                peek::<u8>(horse + 0x1c8),
                peek::<i32>(horse_ride + 0x84),
                peek::<u64>(handle_at as usize)
            )
        };
        if state.logged.get(&rider) != Some(&text) {
            log::info!("horse_watch: another player's horse — {text}");
            state.logged.insert(rider, text);
        }
        state.pending.insert(rider, rp);
        if rp != 5 {
            state.summoned.remove(&rider);
        }
        // A pending mount (+0x84 = 5) with the horse still parked: summon once, as soon as the rider is active
        // (run 38's wrong place came from an inactive rider) and the horse is alive (a dead horse would take the
        // summon's flask-revive path on the remote rider's inventory, 0x140659D10).
        let rider_active = peek::<u8>(rider + 0x1c8) & 0x10 != 0;
        let horse_alive = horse >= 0x10000 && peek::<i32>(peek::<usize>(peek::<usize>(horse + 0x190)) + 0x138) > 0;
        if rp == 5
            && horse >= 0x10000
            && peek::<u8>(horse + 0x20) != 0
            && rider_active
            && horse_alive
            && !state.summoned.contains(&rider)
            && crate::solo_rules::live_remote_horse_summon()
        {
            state.summoned.insert(rider);
            if summon(base, rider, horse) {
                // Run 39: the summoned horse stayed inactive 5.5 s, until this game's next wanted-characters
                // list (packet 0x16, on the session's ~5 s timer) named it; send that list now.
                crate::join_speed::sync_now();
                log::info!("horse_watch: this game's character sync made due now (the horse joins its wanted list)");
            }
            state.after.push((rider, peek::<u64>(handle_at as usize), std::time::Instant::now(), 0));
        }
    }
    // A summoned horse, looked at again: where it is against its rider, and whether it is drawn.
    let mut keep = Vec::new();
    for (rider, handle, at, done) in std::mem::take(&mut state.after) {
        let Some(due) = CHECK_AT.get(done as usize) else { continue };
        if at.elapsed().as_secs_f32() < *due {
            keep.push((rider, handle, at, done));
            continue;
        }
        let horse = lookup(wcm, handle);
        log::info!(
            "horse_watch: {:.1} s after the summon — horse {} (backread {}, +1C4 {:#x}); rider {}",
            due,
            chr_state(horse),
            peek::<u8>(horse + 0x20),
            peek::<u8>(horse + 0x1c4),
            chr_state(rider)
        );
        keep.push((rider, handle, at, done + 1));
    }
    state.after = keep;
}

/// The game's own main-player summon, for a remote rider whose mount is pending.
fn summon(base: usize, rider: usize, horse: usize) -> bool {
    if !code_reads(base + SUMMON_PREP_OFFSET, &SUMMON_PREP_PROLOGUE) || !code_reads(base + SUMMON_OFFSET, &SUMMON_PROLOGUE) {
        log::warn!("horse_watch: a summon function does not read as expected; not summoning");
        return false;
    }
    let (mut pos, mut rot) = (Vec4::default(), Vec4::default());
    log::info!("horse_watch: a remote rider's mount is pending with its horse in backread — summoning it here");
    // SAFETY: byte-checked game functions called with the shapes the game's own PlayerIns update uses for
    // its main player (`0x14066112F..0x14066115D`), on the game thread.
    let placed = unsafe {
        std::mem::transmute::<usize, extern "win64" fn(usize, *mut Vec4, *mut Vec4, usize) -> u8>(base + SUMMON_PREP_OFFSET)(
            rider, &mut pos, &mut rot, horse,
        )
    };
    if placed == 0 {
        log::info!("horse_watch: the game found no place for that horse; not summoning");
        return false;
    }
    // SAFETY: as above; the argument order of the game's own call at 0x14066113F.
    unsafe {
        std::mem::transmute::<usize, extern "win64" fn(usize, *const Vec4, *const Vec4, u8, u8) -> u64>(base + SUMMON_OFFSET)(
            rider, &pos, &rot, 0, 1,
        );
    }
    log::info!(
        "horse_watch: summoned — place ({:.1}, {:.1}, {:.1}, {:.1}), turn ({:.2}, {:.2}, {:.2}, {:.2}); rider {}; horse {}",
        pos.0[0], pos.0[1], pos.0[2], pos.0[3], rot.0[0], rot.0[1], rot.0[2], rot.0[3], chr_state(rider), chr_state(horse)
    );
    true
}
