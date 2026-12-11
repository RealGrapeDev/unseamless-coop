//! Combat probes (docs/plans/2026-12-07/01-combat-probes.md, PORT item 137; live switch `combat_watch`), log only: who
//! decided each hit and parry, what each hit sent, how late the guest's copies of the enemies are, and which game runs
//! which enemy. Nothing is written to the game and no game function is called from a hook.
//!
//! Static analysis of 2.7.2.0 (read-only; the research answers are in PORT item 137):
//! - Every damage module's "receive a hit" method (vtable slot 7) is `0x140445650` for the plain and enemy damage
//!   modules; the player damage module's own slot 7 `0x14044D130` goes on into it with the same stack, except for two
//!   cases it applies itself (the damage struct's +0x115 bit 1 with the victim this game's main player, or a player
//!   character with a small event id). Both entries get a log-only jmp-back hook ([`DAMAGE_HIT_PROLOGUE`],
//!   [`DAMAGE_PLAYER_HIT_PROLOGUE`]); the player function's hook keeps only those two cases.
//! - rcx is the victim's damage module (its owner at +0x8), rdx the attacker (a character only when its vtable is one of
//!   the RTTI character classes, [`class_of`]), r8 the damage struct. The game sorts both into categories and reads its
//!   own 7 x 7 table at `0x142A3B3F0` (`0x142A3B4C0` when the struct's +0x11C is set), victim x 7 + attacker; the hook
//!   reads the same cell (the tables are read-only data, read at run time, never copied here).
//! - The hit test `0x14044AF50` calls slot 7 (a 3-byte call through the vtable at +0x38) from five places ([`HIT_SITE_RVAS`], the return
//!   addresses): the parry block, the defender's force-parry block, the normal hit, the parry counter, and the nested
//!   call inside slot 7 itself (on a linked character's damage module).
//! - "Runs here" ([`runs_here`]) follows the game's own test `0x1403F4060` with reads only: outside a session always; a
//!   ridden mount follows its rider (unknown here); the main player; the main player's own handle; ChrIns +0x53B bit 4;
//!   else the character's NetChrSync entry (its set from the p2p handle at +0x70, the set's index of the character, and
//!   that index's flag word, bit 1).
//! - The hit's sends (0x0F, 0x15, 0x57, 0x1C) reach the per-member send inside the slot-7 call, on its thread: net_trace's
//!   send hook hands each send's type and stack pointer to [`on_send`], which gives it to the innermost hit open on that
//!   thread ([`unseamless_core::combat::HitStack`]).
//!
//! Threads: the hooks keep their hits in [`BOOK`] (a `try_lock`; a busy lock loses the hit and counts it); [`tick`] on
//! the game thread resolves nothing by pointer: every read is made in the hook while the game holds the characters, and
//! the tick writes the lines at the frame's end. Lines only in a session; every line carries the shared clock.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use eldenring::cs::{CSSessionManager, ChrIns, LobbyState, WorldChrMan};
use fromsoftware_shared::Subclass;
use ilhook::x64::{CallbackOption, HookFlags, Registers};
use unseamless_core::combat::{self, CombatSet, Gaps, HitStack, LineBudget};
use unseamless_core::motion::EventStep;

/// The damage modules' "receive a hit" (vtable slot 7 of the plain and enemy damage modules).
const DAMAGE_HIT_OFFSET: usize = 0x1_4044_5650 - 0x1_4000_0000;
/// Seven register pushes and the frame pointer's set-up: no relative operand.
const DAMAGE_HIT_PROLOGUE: [u8; 20] = [0x40, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8D, 0xAC, 0x24, 0x10, 0xFE, 0xFF, 0xFF];
/// The player damage module's slot 7 (two cases of its own, else on into [`DAMAGE_HIT_OFFSET`] with the same stack).
const DAMAGE_PLAYER_HIT_OFFSET: usize = 0x1_4044_d130 - 0x1_4000_0000;
/// Two register saves, a push and the frame: no relative operand.
const DAMAGE_PLAYER_HIT_PROLOGUE: [u8; 15] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x10, 0x57, 0x48, 0x83, 0xEC, 0x20];
/// The return addresses of the slot-7 calls (each after a 3-byte call through vtable slot +0x38): the parry block, the defender's
/// force-parry block, the hit test's normal hit, the parry counter, and the nested call inside slot 7.
const HIT_SITE_RVAS: [usize; 5] = [0x44_b565, 0x44_b32a, 0x44_b3c9, 0x44_b409, 0x44_5af8];
const SITE_PARRY: usize = 0;
const SITE_FORCE_PARRY: usize = 1;
const SITE_COUNTER: usize = 3;
const SITE_NESTED: usize = 4;

/// The RTTI vtables of ChrIns and the classes derived from it (offset 0); the last two are the player classes.
const HIT_CHR_INS_VTABLE_OFFSET: usize = 0x1_42a3_30d8 - 0x1_4000_0000;
const HIT_ENEMY_INS_VTABLE_OFFSET: usize = 0x1_42a4_9090 - 0x1_4000_0000;
const HIT_REPLAY_ENEMY_INS_VTABLE_OFFSET: usize = 0x1_42a4_dd48 - 0x1_4000_0000;
const HIT_HAMARI_CHR_INS_VTABLE_OFFSET: usize = 0x1_42bf_8b90 - 0x1_4000_0000;
const HIT_PLAYER_INS_VTABLE_OFFSET: usize = 0x1_42a8_1cb0 - 0x1_4000_0000;
const HIT_REPLAY_GHOST_INS_VTABLE_OFFSET: usize = 0x1_42a4_e558 - 0x1_4000_0000;
/// The two character set classes a NetChrSync entry's set can be (their index lookups are read, not called).
const HIT_CHR_SET_VTABLE_OFFSET: usize = 0x1_42a4_3348 - 0x1_4000_0000;
const HIT_OPEN_FIELD_CHR_SET_VTABLE_OFFSET: usize = 0x1_42a4_d620 - 0x1_4000_0000;

/// The game's own data: WorldChrMan, CSSessionManager and GameMan pointers, the two authority tables (7 x 7 u32), the
/// ride states (9 u32), and the network handle masks (three u32: the shifted part's mask and shift, the index mask).
const HIT_WORLD_CHR_MAN_OFFSET: usize = 0x1_43d6_d018 - 0x1_4000_0000;
const HIT_SESSION_MAN_OFFSET: usize = 0x1_43d8_1560 - 0x1_4000_0000;
const HIT_GAME_MAN_OFFSET: usize = 0x1_43d7_09a8 - 0x1_4000_0000;
const HIT_TABLE_OFFSET: usize = 0x1_42a3_b3f0 - 0x1_4000_0000;
const HIT_TABLE_ALT_OFFSET: usize = 0x1_42a3_b4c0 - 0x1_4000_0000;
const HIT_RIDE_STATES_OFFSET: usize = 0x1_42a3_f520 - 0x1_4000_0000;
const HIT_SET_MASKS_OFFSET: usize = 0x1_43b3_a938 - 0x1_4000_0000;

// Fields (static analysis of 2.7.2.0; the SDK charts the ChrIns ones under the names given).
const DAMAGE_OWNER: usize = 0x8;
const CHR_HANDLE: usize = 0x8; // field_ins_handle
const CHR_P2P_HANDLE: usize = 0x70; // p2p_entity_handle
const CHR_OMISSION: usize = 0xb4; // omission_mode (raw i32)
const CHR_MODULES: usize = 0x190;
const CHR_SYNC_FLAGS: usize = 0x1c9; // net_chr_sync_flags (raw)
const CHR_AUTHORITY: usize = 0x1e4; // network_authority (raw)
const CHR_RUN_FLAGS: usize = 0x53b;
const CHR_GAME_DATA: usize = 0x580;
const GAME_DATA_EVENT_ID: usize = 0x8;
const GAME_DATA_OWN_HANDLE: usize = 0x950;
const MODULE_ACTION_FLAG: usize = 0x8;
const MODULE_TIME_ACT: usize = 0x18;
const MODULE_SUPER_ARMOR: usize = 0x40;
const MODULE_RIDE: usize = 0xe8;
const ACTION_FLAG_LATCH: usize = 0x214; // the parried latch, bit 4 (not charted by the SDK)
/// docs/plans/2026-12-09b/05: the pending reaction (99999 = none) and the byte the enemy damage module's slot +0x50
/// (`0x14044C310`) reads for its parried reaction (6/7/8 -> 0x3F3/0x3F4/0x3F5, else 5); static, PORT items 141 and 174.
const ACTION_FLAG_REACTION: usize = 0x34;
const ACTION_FLAG_PARRY_STATE: usize = 0x1d0;
const RIDE_NODE: usize = 0x10;
const RIDE_NODE_STATE: usize = 0x50;
const SUPER_ARMOR_DURABILITY: usize = 0x10;
const DATA_KIND: usize = 0x34;
const DATA_PLAYER_FLAGS: usize = 0x115;
const DATA_TABLE_SELECT: usize = 0x11c;
const DATA_PARRY: usize = 0x25e;
/// A parry block's damage struct: kind 0x40 and the two parry bytes 0x01 0x01 (parry_sole's applies write the same).
const PARRY_KIND: u32 = 0x40;
const PARRY_BYTES: u16 = 0x0101;
const WCM_MAIN_PLAYER: usize = 0x1e508;
const WCM_NET_CHR_SYNC: usize = 0x1e5e0;
const WCM_LOCAL_SET: usize = 0x10d90;
const LOCAL_SET_NUMBER: usize = 0x140;
const SESSION_STATE: usize = 0xc;
const GAME_MAN_SESSION_BYTE: usize = 0xbca;
const SYNC_COUNT: usize = 0x8;
const SYNC_SETS: usize = 0x10;
const SET_SYNC_SET: usize = 0x8;
const SET_SYNC_FLAG_COUNT: usize = 0x10;
const SET_SYNC_FLAGS: usize = 0x18;
const OPEN_FIELD_TABLE: usize = 0x5e48;
const OPEN_FIELD_COUNT: usize = 0x5dc8;
/// The open-field table holds no more than its space allows (0x5DC8 bytes of 16-byte entries).
const OPEN_FIELD_MAX: usize = 0x5dc8 / 16;

/// Hits kept for the tick at most (more are lost and counted).
const CLOSED_MAX: usize = 256;
/// Threads with a hit stack at most.
const STACKS_MAX: usize = 16;
/// Every this long in a session: the characters near the players and who runs them (ms).
const CENSUS_MS: u64 = 30_000;
/// The census's reach (m).
const CENSUS_REACH: f32 = 30.0;
/// Every this long per watched enemy in combat: its 0x04 gaps, update mode and owner (ms).
const REPORT_MS: u64 = combat::GAP_WINDOW_MS;
/// Every this long, if any: hook calls off the tick thread and hits lost (ms).
const THREAD_NOTE_MS: u64 = 60_000;
/// Watched enemies: the fight's three boss slots and the combat set.
const WATCH_MAX: usize = 3 + combat::COMBAT_SET_MAX;
/// The largest 0x04 message walked (bytes).
const SYNC_WALK_MAX: u32 = 8192;
/// "Runs here" flip lines a session.
const FLIP_LINES_MAX: u32 = 300;

static BASE: AtomicUsize = AtomicUsize::new(0);
static HOOKED: AtomicBool = AtomicBool::new(false);
static IN_SESSION: AtomicBool = AtomicBool::new(false);
static FIGHT: AtomicBool = AtomicBool::new(false);
/// The last player HP drop or hit with a player ([`crate::net_watch::mono_ms`]; `u64::MAX` none).
static LAST_HIT_MS: AtomicU64 = AtomicU64::new(u64::MAX);
static FRAME: AtomicU32 = AtomicU32::new(0);
static OPEN_HITS: AtomicU32 = AtomicU32::new(0);
static LOST_HITS: AtomicU32 = AtomicU32::new(0);
static FLIP_LINES: AtomicU32 = AtomicU32::new(0);
static WALK_WARNED: AtomicBool = AtomicBool::new(false);
/// The watched enemies' p2p handles (0 none), for the 0x04 read filter on any thread.
static WATCHED_P2P: [AtomicU64; WATCH_MAX] = [const { AtomicU64::new(0) }; WATCH_MAX];
/// The combat set's handles, for partner_motion's HP lines.
static WATCHED: Mutex<Vec<u64>> = Mutex::new(Vec::new());
/// Per watched p2p handle: its 0x04 records' arrival times.
static GAPS: Mutex<Vec<(u64, Gaps)>> = Mutex::new(Vec::new());
/// P3's budget (net_trace's hooks, any thread). Only `try_lock`, and no line is written while it is held: a change the
/// tick could not make at once waits in [`MESSAGES_PENDING`] for the next holder.
static MESSAGES: Mutex<LineBudget> = Mutex::new(LineBudget::new(20, 3000));
/// What the next holder of [`MESSAGES`] does first: [`PENDING_NONE`], [`PENDING_SCOPE`] (a new scope) or [`PENDING_RESET`]
/// (the session ended: a fresh budget).
static MESSAGES_PENDING: AtomicU8 = AtomicU8::new(PENDING_NONE);
const PENDING_NONE: u8 = 0;
const PENDING_SCOPE: u8 = 1;
const PENDING_RESET: u8 = 2;

/// Research 11: the first thread id seen at each place (0 none yet), the tick's, and the calls off it.
const THREAD_HIT: usize = 0;
const THREAD_READ: usize = 1;
const THREAD_SEND: usize = 2;
const THREAD_TICK: usize = 3;
const THREAD_NAMES: [&str; 4] = ["hit hook", "gate_read", "send hook", "tick"];
static THREADS: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];
static THREADS_LOGGED: [AtomicBool; 4] = [const { AtomicBool::new(false) }; 4];
static TICK_THREAD: AtomicU32 = AtomicU32::new(0);
/// Hook calls off the tick thread, per hook (hit, gate_read, send; plan 2026-12-08/05's split of build 24's one count).
static OFF_TICK: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];

/// Plan 2026-12-08/05: the parry marks, per enemy (any parrier), for claim_watch's and parry_sole's "already parried":
/// the hit hook writes one at each parry-block or force-parry slot-7 call (`0x44B565`, `0x44B32A`), parry_sole one for
/// each of its applies. A ring of (enemy handle, monotonic ms with bit 63 = one of our applies); any thread.
const MARKS_MAX: usize = 32;
static MARK_HANDLE: [AtomicU64; MARKS_MAX] = [const { AtomicU64::new(0) }; MARKS_MAX];
static MARK_AT: [AtomicU64; MARKS_MAX] = [const { AtomicU64::new(0) }; MARKS_MAX];
static MARK_NEXT: AtomicUsize = AtomicUsize::new(0);
const MARK_OURS: u64 = 1 << 63;

/// A parry mark on `handle` at `at_mono` (ms); `ours` for one of parry_sole's applies. Any thread, no lock.
pub(crate) fn note_mark(handle: u64, at_mono: u64, ours: bool) {
    let i = MARK_NEXT.fetch_add(1, Ordering::Relaxed) % MARKS_MAX;
    // The time cleared first: a reader never pairs a new handle with an old time.
    MARK_AT[i].store(0, Ordering::Relaxed);
    MARK_HANDLE[i].store(handle, Ordering::Relaxed);
    MARK_AT[i].store((at_mono & !MARK_OURS) | if ours { MARK_OURS } else { 0 }, Ordering::Relaxed);
}

/// The parry marks kept for `handle`: (monotonic ms, one of our applies).
pub(crate) fn marks(handle: u64) -> Vec<(u64, bool)> {
    (0..MARKS_MAX)
        .filter(|&i| MARK_HANDLE[i].load(Ordering::Relaxed) == handle)
        .map(|i| MARK_AT[i].load(Ordering::Relaxed))
        .filter(|&at| at != 0)
        .map(|at| (at & !MARK_OURS, at & MARK_OURS != 0))
        .collect()
}

/// This thread's id (parry_sole's thread lines).
pub(crate) fn thread_id_now() -> u32 {
    thread_id()
}

/// Whether a character is a player class (`Some(true)`), another character (`Some(false)`) or not one (`None`), by its
/// vtable (parry_sole's hooks; any thread).
pub(crate) fn is_player_chr(chr: usize) -> Option<bool> {
    if chr < 0x10000 {
        return None;
    }
    class_of(BASE.load(Ordering::Relaxed), peek::<usize>(chr))
}

/// This game's main player (0 before install; any thread, reads only).
pub(crate) fn main_player_now() -> usize {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 { 0 } else { main_player(base) }
}

/// A character's current animation (id, ms into it) (parry_sole).
pub(crate) fn anim_now(chr: usize) -> (i32, u32) {
    if chr < 0x10000 { (-1, 0) } else { anim_of(chr) }
}

fn peek<T: Copy + Default>(addr: usize) -> T {
    if !(0x10000..0x7fff_ffff_0000).contains(&addr) {
        return T::default();
    }
    // SAFETY: callers pass fields of game objects the game gave this frame or the image's own data.
    unsafe { (addr as *const T).read_unaligned() }
}

fn code_reads(site: usize, expected: &[u8]) -> bool {
    // The game's bytes, read through every hook and patch this mod placed (spec 07, PORT item 149).
    crate::patch::code_matches(site, expected)
}

/// This thread's id (the TEB's client id), with no call.
fn thread_id() -> u32 {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        let id: u64;
        // SAFETY: on x64 Windows gs holds the running thread's TEB; +0x48 is its thread id.
        unsafe { std::arch::asm!("mov {}, gs:[0x48]", out(reg) id, options(nostack, readonly, preserves_flags)) };
        id as u32
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        0
    }
}

fn note_thread(place: usize, tid: u32) {
    let _ = THREADS[place].compare_exchange(0, tid, Ordering::Relaxed, Ordering::Relaxed);
    let tick = TICK_THREAD.load(Ordering::Relaxed);
    if place != THREAD_TICK && tick != 0 && tick != tid {
        OFF_TICK[place].fetch_add(1, Ordering::Relaxed);
    }
}

/// Which kind of character a vtable names (pure): `Some(true)` a player class, `Some(false)` another character class,
/// `None` not a character (bullets, assets, nothing).
fn class_of(base: usize, vtable: usize) -> Option<bool> {
    if base == 0 || vtable < base {
        return None;
    }
    match vtable - base {
        HIT_PLAYER_INS_VTABLE_OFFSET | HIT_REPLAY_GHOST_INS_VTABLE_OFFSET => Some(true),
        HIT_CHR_INS_VTABLE_OFFSET | HIT_ENEMY_INS_VTABLE_OFFSET | HIT_REPLAY_ENEMY_INS_VTABLE_OFFSET | HIT_HAMARI_CHR_INS_VTABLE_OFFSET => {
            Some(false)
        }
        _ => None,
    }
}

/// The site a slot-7 call returns to (pure): its index in [`HIT_SITE_RVAS`].
fn site_of(base: usize, ret: usize) -> Option<usize> {
    let rva = ret.checked_sub(base)?;
    HIT_SITE_RVAS.iter().position(|s| *s == rva)
}

/// One side of a hit, as read in the hook.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Side {
    /// A character (a known vtable).
    present: bool,
    handle: u64,
    main: bool,
    /// A player class (PlayerIns, ReplayGhostIns).
    player: bool,
    /// A player character with a small event id (the game's category 2).
    special: bool,
    cat: u8,
    runs: Option<bool>,
    authority: u32,
    sync_flags: u8,
    anim: (i32, u32),
}

impl Side {
    /// Whether its category is the game's for sure (3 to 6 need "runs here").
    fn sure(&self) -> bool {
        !self.present || self.cat <= 2 || self.runs.is_some()
    }
}

fn main_player(base: usize) -> usize {
    peek::<usize>(peek::<usize>(base + HIT_WORLD_CHR_MAN_OFFSET) + WCM_MAIN_PLAYER)
}

/// A character's current animation (id, elapsed ms), as partner_motion's B3 reads it.
fn anim_of(chr: usize) -> (i32, u32) {
    let modules = peek::<usize>(chr + CHR_MODULES);
    if peek::<usize>(modules + MODULE_TIME_ACT) < 0x10000 {
        return (-1, 0);
    }
    // SAFETY: a character the game handed the hit function (or found this frame) with its time-act module present.
    let c = unsafe { &*(chr as *const ChrIns) };
    let ta = &c.modules.time_act;
    let slot = (ta.read_idx as usize) % ta.anim_queue.len();
    let anim = &ta.anim_queue[slot];
    let elapsed = if anim.play_time.is_finite() && anim.play_time >= 0.0 { (anim.play_time * 1000.0) as u32 } else { 0 };
    (anim.anim_id, elapsed)
}

fn read_side(base: usize, chr: usize) -> Side {
    let Some(player) = class_of(base, peek::<usize>(chr)) else { return Side::default() };
    let main = chr == main_player(base);
    let event = if player { peek::<i32>(peek::<usize>(chr + CHR_GAME_DATA) + GAME_DATA_EVENT_ID) } else { 0 };
    let special = player && !main && combat::special_event_id(event);
    let player_id = player && combat::player_event_id(event);
    let runs = runs_here(base, chr);
    Side {
        present: true,
        handle: peek::<u64>(chr + CHR_HANDLE),
        main,
        player,
        special,
        cat: combat::category(true, main, special, player_id, runs.unwrap_or(true)),
        runs,
        authority: peek::<u32>(chr + CHR_AUTHORITY),
        sync_flags: peek::<u8>(chr + CHR_SYNC_FLAGS),
        anim: anim_of(chr),
    }
}

/// [`runs_here`] with the base `install` stored (claim_watch's owner reads, docs/plans/2026-12-07/04; game thread);
/// `None` before `install`.
pub(crate) fn runs_here_now(chr: usize) -> Option<bool> {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 || chr < 0x10000 {
        return None;
    }
    runs_here(base, chr)
}

/// Whether the hit hooks are in (claim logging needs them: combat_caps' `hit_hook`).
pub(crate) fn hooked() -> bool {
    HOOKED.load(Ordering::Relaxed)
}

/// Whether this game runs a character, by the game's own steps read without a call; `None` where a step would need one
/// (a ridden mount follows its rider) or a read is not what the game's own code expects.
fn runs_here(base: usize, chr: usize) -> Option<bool> {
    let session = peek::<usize>(base + HIT_SESSION_MAN_OFFSET);
    if session == 0 {
        return None;
    }
    let state = peek::<u32>(session + SESSION_STATE);
    let game_man = peek::<usize>(base + HIT_GAME_MAN_OFFSET);
    let in_session = state == 3 || (state == 6 && game_man != 0 && peek::<u8>(game_man + GAME_MAN_SESSION_BYTE) != 0);
    if !in_session {
        return Some(true);
    }
    let modules = peek::<usize>(chr + CHR_MODULES);
    let node = peek::<usize>(peek::<usize>(modules + MODULE_RIDE) + RIDE_NODE);
    if node == 0 {
        return None;
    }
    let ride_state = peek::<u32>(node + RIDE_NODE_STATE);
    if ride_state >= 9 || peek::<u32>(base + HIT_RIDE_STATES_OFFSET + 4 * ride_state as usize) == 2 {
        return None;
    }
    let wcm = peek::<usize>(base + HIT_WORLD_CHR_MAN_OFFSET);
    if wcm == 0 {
        return None;
    }
    let main = peek::<usize>(wcm + WCM_MAIN_PLAYER);
    if chr == main {
        return Some(true);
    }
    if main != 0 {
        let data = peek::<usize>(main + CHR_GAME_DATA);
        let own = if data == 0 { u64::MAX } else { peek::<u64>(data + GAME_DATA_OWN_HANDLE) };
        let handle = peek::<u64>(chr + CHR_HANDLE);
        let same = if own as u32 == u32::MAX { handle as u32 == u32::MAX } else { handle == own };
        if same {
            return Some(true);
        }
    }
    if peek::<u8>(chr + CHR_RUN_FLAGS) & 0x10 != 0 {
        return Some(true);
    }
    let first = peek::<u32>(chr + CHR_P2P_HANDLE);
    let second = peek::<u32>(chr + CHR_P2P_HANDLE + 4);
    if second == u32::MAX {
        return Some(false);
    }
    let set = ((second >> 11) & 0xff) as i32;
    let local = peek::<i32>(peek::<usize>(wcm + WCM_LOCAL_SET) + LOCAL_SET_NUMBER);
    if set == local.wrapping_add(3) {
        return Some(true);
    }
    let sync = peek::<usize>(wcm + WCM_NET_CHR_SYNC);
    if sync == 0 {
        return None;
    }
    if set >= peek::<i32>(sync + SYNC_COUNT) {
        return Some(false);
    }
    let set_sync = peek::<usize>(sync + SYNC_SETS + 8 * set as usize);
    if set_sync == 0 {
        return Some(false);
    }
    if first == u32::MAX {
        return None;
    }
    let index = set_index(base, peek::<usize>(set_sync + SET_SYNC_SET), first, second & 0x7ff)?;
    let index = index as i32;
    if index < 0 || index >= peek::<i32>(set_sync + SET_SYNC_FLAG_COUNT) {
        return Some(false);
    }
    let flags = peek::<usize>(set_sync + SET_SYNC_FLAGS);
    if flags == 0 {
        return None;
    }
    Some(peek::<u32>(flags + 4 * index as usize) & 0x2 != 0)
}

/// A NetChrSync entry's set's index of a character, read as the set's own lookup would find it.
fn set_index(base: usize, set: usize, first: u32, index_bits: u32) -> Option<u32> {
    let vtable = peek::<usize>(set).checked_sub(base)?;
    let m1 = peek::<u32>(base + HIT_SET_MASKS_OFFSET);
    let s1 = peek::<u32>(base + HIT_SET_MASKS_OFFSET + 4);
    let m2 = peek::<u32>(base + HIT_SET_MASKS_OFFSET + 8);
    match vtable {
        HIT_CHR_SET_VTABLE_OFFSET => combat::plain_set_index(index_bits, m1, s1, m2),
        HIT_OPEN_FIELD_CHR_SET_VTABLE_OFFSET => {
            let table = set + OPEN_FIELD_TABLE;
            let count = peek::<i32>(table + OPEN_FIELD_COUNT);
            if count < 0 || count as usize > OPEN_FIELD_MAX {
                return None;
            }
            let entries = table + (table.wrapping_neg() & 7);
            combat::open_field_find(
                count as usize,
                |i| {
                    let at = entries + 16 * i;
                    Some((peek::<u64>(at), peek::<u32>(at + 8)))
                },
                first,
                index_bits,
                m2,
            )
        }
        _ => None,
    }
}

/// One hit as read in the hook.
#[derive(Clone, Debug, Default)]
struct Hit {
    frame: u32,
    at_ms: u64,
    thread: u32,
    site: Option<usize>,
    site_rva: usize,
    /// The player hit function's own apply (its network flag), when it skips the table.
    player_apply: Option<u8>,
    victim: Side,
    attacker: Side,
    table: Option<u32>,
    alt_table: bool,
    kind: u32,
    parry_bytes: u16,
    latch: bool,
    /// docs/plans/2026-12-09b/05: at a parry block's slot-7 entry, the parried's pending reaction (slot 9's request) and
    /// its parry-state byte; (99999, 0) elsewhere.
    reaction_in: i32,
    parry_state: u8,
    /// Review of plan 2026-12-08/05: one of parry_sole's own applies (its slot-7 call on this thread).
    ours: bool,
    /// The hit's own sends ([`combat::HIT_SEND_TYPES`]).
    sends: Vec<u8>,
    /// Any other type sent on this thread from deeper in the stack while the hit was open (not counted as the hit's).
    other_sends: Vec<u8>,
    /// The stack pointer at the entry and the return address it held: once that slot holds something else, the hit has
    /// returned (read on the hit's own thread only).
    entry_rsp: u64,
    ret: usize,
}

impl Hit {
    fn add_send(&mut self, kind: u8) {
        let list = if combat::HIT_SEND_TYPES.contains(&kind) { &mut self.sends } else { &mut self.other_sends };
        if list.len() < 12 {
            list.push(kind);
        }
    }

    /// Whether the hit has returned for sure: its entry's return-address slot changed. Only on the hit's own thread
    /// (its stack is live; another thread's may be gone).
    fn returned(&self) -> bool {
        self.ret != 0 && peek::<usize>(self.entry_rsp as usize) != self.ret
    }
}

struct Book {
    stacks: Vec<(u32, HitStack<Hit>)>,
    closed: Vec<Hit>,
}

static BOOK: Mutex<Book> = Mutex::new(Book { stacks: Vec::new(), closed: Vec::new() });

impl Book {
    fn stack(&mut self, tid: u32) -> &mut HitStack<Hit> {
        if let Some(i) = self.stacks.iter().position(|(t, _)| *t == tid) {
            return &mut self.stacks[i].1;
        }
        if self.stacks.len() >= STACKS_MAX
            && let Some(i) = self.stacks.iter().position(|(_, s)| s.is_empty())
        {
            self.stacks.remove(i);
        }
        self.stacks.push((tid, HitStack::default()));
        let last = self.stacks.len() - 1;
        &mut self.stacks[last].1
    }

    fn close(&mut self, hits: Vec<Hit>) {
        for hit in hits {
            if self.closed.len() >= CLOSED_MAX {
                LOST_HITS.fetch_add(1, Ordering::Relaxed);
            } else {
                self.closed.push(hit);
            }
        }
    }

    fn count_open(&self) {
        OPEN_HITS.store(self.stacks.iter().map(|(_, s)| s.len() as u32).sum(), Ordering::Relaxed);
    }
}

/// The hook's body: reads only.
fn on_hit(regs: *mut Registers, player_fn: bool) {
    if !crate::solo_rules::live_combat_watch() || !IN_SESSION.load(Ordering::Relaxed) {
        return;
    }
    let _timer = crate::net_watch::HookTimer::start(crate::net_watch::HookSlot::CombatHit);
    let tid = thread_id();
    note_thread(THREAD_HIT, tid);
    // SAFETY: ilhook's saved registers at the function's entry (rsp = the return address).
    let (module, attacker, data, rsp) = unsafe {
        let r = &*regs;
        (r.rcx as usize, r.rdx as usize, r.r8 as usize, r.rsp)
    };
    let base = BASE.load(Ordering::Relaxed);
    let victim_chr = peek::<usize>(module + DAMAGE_OWNER);
    let victim = read_side(base, victim_chr);
    let player_apply = if player_fn {
        // The player function's own two cases; everything else goes on into the plain function (hooked there).
        if peek::<u8>(data + DATA_PLAYER_FLAGS) & 0x02 == 0 {
            return;
        }
        match (victim.main, victim.special) {
            (true, _) => Some(0),
            (false, true) => Some(1),
            _ => return,
        }
    } else {
        None
    };
    let attacker = read_side(base, attacker);
    let at_ms = crate::net_watch::mono_ms();
    // A hit with a player opens the combat window now, before its own sends pass net_trace (P3).
    let player = |s: &Side| s.present && (s.main || s.player);
    if player(&victim) || player(&attacker) {
        note_hit_at(at_ms);
    }
    let alt_table = peek::<u8>(data + DATA_TABLE_SELECT) != 0;
    let table = (player_apply.is_none() && attacker.present && victim.present)
        .then(|| combat::table_index(victim.cat, attacker.cat))
        .flatten()
        .map(|i| peek::<u32>(base + if alt_table { HIT_TABLE_ALT_OFFSET } else { HIT_TABLE_OFFSET } + 4 * i));
    let ret = peek::<usize>(rsp as usize);
    let site = site_of(base, ret);
    // Plan 2026-12-08/05: a parry mark on the parried enemy, whoever parried.
    if matches!(site, Some(SITE_PARRY | SITE_FORCE_PARRY)) && victim.present && !victim.main && !victim.player {
        note_mark(victim.handle, at_ms, false);
    }
    let at_parry = matches!(site, Some(SITE_PARRY | SITE_FORCE_PARRY));
    let victim_flags = if at_parry { peek::<usize>(peek::<usize>(victim_chr + CHR_MODULES) + MODULE_ACTION_FLAG) } else { 0 };
    let latch = at_parry && peek::<u32>(victim_flags + ACTION_FLAG_LATCH) & 0x10 != 0;
    // docs/plans/2026-12-09b/05: slot 9's request is in the pending reaction now (guarded reads; 99999 when unread).
    let (reaction_in, parry_state) = if at_parry && victim_flags >= 0x10000 {
        (peek::<i32>(victim_flags + ACTION_FLAG_REACTION), peek::<u8>(victim_flags + ACTION_FLAG_PARRY_STATE))
    } else {
        (combat::NO_REACTION, 0)
    };
    let hit = Hit {
        frame: FRAME.load(Ordering::Relaxed),
        at_ms,
        thread: tid,
        site,
        site_rva: ret.saturating_sub(base),
        player_apply,
        victim,
        attacker,
        table,
        alt_table,
        kind: peek::<u32>(data + DATA_KIND),
        parry_bytes: peek::<u16>(data + DATA_PARRY),
        latch,
        reaction_in,
        parry_state,
        ours: crate::parry_sole::applying_on(tid),
        sends: Vec::new(),
        other_sends: Vec::new(),
        entry_rsp: rsp,
        ret,
    };
    let Ok(mut book) = BOOK.try_lock() else {
        LOST_HITS.fetch_add(1, Ordering::Relaxed);
        return;
    };
    let stack = book.stack(tid);
    let mut closed = stack.close_returned(Hit::returned);
    closed.extend(stack.enter(rsp, hit));
    book.close(closed);
    book.count_open();
}

/// From net_trace's send hook (any thread): a send of `kind` at stack pointer `rsp` goes to the innermost hit open on
/// this thread, if any.
pub(crate) fn on_send(rsp: u64, kind: u8) {
    if !HOOKED.load(Ordering::Relaxed) || !crate::solo_rules::live_combat_watch() {
        return;
    }
    let tid = thread_id();
    note_thread(THREAD_SEND, tid);
    if OPEN_HITS.load(Ordering::Relaxed) == 0 {
        return;
    }
    let Ok(mut book) = BOOK.try_lock() else { return };
    let Some(i) = book.stacks.iter().position(|(t, _)| *t == tid) else { return };
    let stack = &mut book.stacks[i].1;
    let mut closed = stack.close_returned(Hit::returned);
    closed.extend(stack.send(rsp, |h| h.add_send(kind)));
    book.close(closed);
    book.count_open();
}

/// In combat: a boss fight on, or within 10 s of a player's HP drop or a hit with a player (any thread).
pub(crate) fn in_combat() -> bool {
    let last = LAST_HIT_MS.load(Ordering::Relaxed);
    combat::in_combat(FIGHT.load(Ordering::Relaxed), crate::net_watch::mono_ms(), (last != u64::MAX).then_some(last))
}

/// From partner_motion: a player's HP dropped (opens the combat window).
pub(crate) fn note_player_hit() {
    note_hit_at(crate::net_watch::mono_ms());
}

/// Whether a hit at `at` is newer than the last one noted (pure; `u64::MAX` none yet).
fn newer_hit(last: u64, at: u64) -> bool {
    last == u64::MAX || at > last
}

/// A hit with a player (or a hit record sent or read) at `at` (mono ms): the combat window runs from it. Lock-free, any
/// thread.
fn note_hit_at(at: u64) {
    let _ = LAST_HIT_MS.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |last| newer_hit(last, at).then_some(at));
}

/// From net_trace (any thread): a hit record (0x0F, 0x15) was sent or read: the combat window opens, so the first hit
/// of a field fight is traced on both games.
pub(crate) fn note_hit_record() {
    if IN_SESSION.load(Ordering::Relaxed) {
        note_hit_at(crate::net_watch::mono_ms());
    }
}

/// The combat set's handles (newest last), for partner_motion's HP lines.
pub(crate) fn watched_enemies() -> Vec<u64> {
    WATCHED.try_lock().map(|w| w.clone()).unwrap_or_default()
}

fn clock_text(shared: bool) -> &'static str {
    if shared { "shared clock" } else { "own clock" }
}

/// P3's budget, with any change the tick left pending made first; `None` when busy.
fn messages_budget() -> Option<MutexGuard<'static, LineBudget>> {
    let mut budget = MESSAGES.try_lock().ok()?;
    match MESSAGES_PENDING.swap(PENDING_NONE, Ordering::Relaxed) {
        PENDING_RESET => *budget = LineBudget::new(20, 3000),
        PENDING_SCOPE => budget.new_scope(),
        _ => {}
    }
    Some(budget)
}

/// From the tick: a change to P3's budget, made now if it is free, else by its next holder (never a blocking lock: the
/// hooks may hold it on another thread). A reset is never downgraded to a new scope.
fn messages_change(change: u8) {
    MESSAGE_SCOPE.fetch_add(1, Ordering::Relaxed);
    let _ = MESSAGES_PENDING.fetch_max(change, Ordering::Relaxed);
    drop(messages_budget());
}

/// From net_trace (any thread): one combat message (P3), `head` its first bytes as hex. The budget is held only for its
/// step; the line is written after it is let go.
pub(crate) fn message_line(inbound: bool, kind: u8, len: u32, peer: &str, head: impl FnOnce() -> String) {
    if !other_message_admitted(kind) {
        return;
    }
    let (step, cap) = {
        let Some(mut budget) = messages_budget() else { return };
        let step = budget.take(crate::net_watch::mono_ms());
        let cap = (step == EventStep::Cap).then(|| cap_text("message", &budget, FIGHT.load(Ordering::Relaxed)));
        (step, cap)
    };
    match step {
        EventStep::Write => {
            let (t, shared) = crate::net_watch::shared_clock_ms();
            log::info!(
                "combat: msg {t} ms ({}) {} {kind:#04x} {len} B {} {peer} [{}]",
                clock_text(shared),
                if inbound { "read" } else { "sent" },
                if inbound { "from" } else { "to" },
                head()
            );
        }
        EventStep::Cap => {
            if let Some(cap) = cap {
                log::info!("{cap}");
            }
        }
        EventStep::Quiet | EventStep::FightCap { .. } => {}
    }
}

/// docs/plans/2026-12-08/14-smaller-logs-and-missing-probes.md decision 1 (`log_budgets`): the combat messages no proof
/// reads (0x46, 0x47, 0x57, 0x30: 6.6k of the host's 7.9k build 24 lines) have their own budget, 500 a boss fight and 100
/// a load outside one, inside P3's; the proof types (the hit records 0x0F / 0x15, 0x1C, the riposte 0x12) keep P3's
/// budget alone. The scope is P3's (a fight began, a load ended, a reset), numbered by [`MESSAGE_SCOPE`].
static MESSAGE_SCOPE: AtomicU64 = AtomicU64::new(0);
static OTHER_MESSAGES: Mutex<Option<unseamless_core::log_budget::Lines>> = Mutex::new(None);

/// Whether the budget of the messages no proof reads starts a new scope besides P3's (pure): a fight ended (its 500 a
/// fight would otherwise carry into the 100 a load after it, review of spec 2026-12-08/14).
fn other_scope_ends(was_fight: bool, fight: bool) -> bool {
    was_fight && !fight
}

/// Whether a combat message of `kind` may go on to P3's budget (any thread; a busy budget skips the line, never waits).
fn other_message_admitted(kind: u8) -> bool {
    if !crate::solo_rules::live_log_budgets() || !unseamless_core::log_budget::combat_other(kind) {
        return true;
    }
    let (max, per) = unseamless_core::log_budget::combat_other_max(FIGHT.load(Ordering::Relaxed));
    let step = {
        let Ok(mut g) = OTHER_MESSAGES.try_lock() else { return false };
        g.get_or_insert_with(Default::default).admit(MESSAGE_SCOPE.load(Ordering::Relaxed), max)
    };
    match step {
        unseamless_core::log_budget::Admit::Write => true,
        unseamless_core::log_budget::Admit::Cap => {
            log::info!(
                "{} (0x46, 0x47, 0x57, 0x30; the hit records, 0x1c and 0x12 go on)",
                unseamless_core::log_budget::cap_line("combat messages no proof reads", max, per)
            );
            false
        }
        unseamless_core::log_budget::Admit::Skip => false,
    }
}

/// From net_trace's read wrapper (any thread): a 0x04 message of `len` bytes, `readable` of them in the handler's buffer
/// at `buf`: the arrival of each watched enemy's record (P4).
pub(crate) fn on_sync_read(buf: usize, len: u32, readable: u32) {
    // Not tied to the hit hook: the fight bosses' gaps are wanted even when the hit function is not hooked.
    if !crate::solo_rules::live_combat_watch() || !IN_SESSION.load(Ordering::Relaxed) {
        return;
    }
    note_thread(THREAD_READ, thread_id());
    if !in_combat() || readable < len || len > SYNC_WALK_MAX || buf < 0x10000 {
        return;
    }
    let watched: Vec<u64> = WATCHED_P2P.iter().map(|w| w.load(Ordering::Relaxed)).filter(|h| *h != 0).collect();
    if watched.is_empty() {
        return;
    }
    // SAFETY: the handler's own buffer, `len` bytes of it filled by the game's read that just returned.
    let bytes = unsafe { std::slice::from_raw_parts(buf as *const u8, len as usize) };
    let Some(handles) = combat::walk_sync_records(bytes) else {
        if !WALK_WARNED.swap(true, Ordering::Relaxed) {
            log::warn!("combat_watch: a 0x04 message of {len} B did not walk to its length; its records are not counted (once a session)");
        }
        return;
    };
    let now = crate::net_watch::mono_ms();
    let Ok(mut gaps) = GAPS.try_lock() else { return };
    for h in handles.into_iter().filter(|h| watched.contains(h)) {
        if let Some(i) = gaps.iter().position(|(p, _)| *p == h) {
            gaps[i].1.note(now);
        } else if gaps.len() < WATCH_MAX {
            let mut g = Gaps::default();
            g.note(now);
            gaps.push((h, g));
        }
    }
}

/// From net_trace's read wrapper: the thread it runs on (research 11).
pub(crate) fn note_read_thread() {
    if crate::solo_rules::live_combat_watch() {
        note_thread(THREAD_READ, thread_id());
    }
}

fn cap_text(what: &str, budget: &LineBudget, fight: bool) -> String {
    if budget.session_full() {
        format!("combat: {what} lines: cap reached ({}); nothing more this session", budget.session_max())
    } else {
        format!("combat: {what} lines: cap reached ({}); nothing more this {}", budget.per_scope(), if fight { "fight" } else { "load" })
    }
}

fn cap_line(what: &str, budget: &LineBudget, fight: bool) {
    log::info!("{}", cap_text(what, budget, fight));
}

fn budget_line(budget: &mut LineBudget, what: &str, fight: bool, now: u64, line: impl FnOnce() -> String) {
    match budget.take(now) {
        EventStep::Write => log::info!("{}", line()),
        EventStep::Cap => cap_line(what, budget, fight),
        EventStep::Quiet | EventStep::FightCap { .. } => {}
    }
}

fn runs_text(runs: Option<bool>) -> &'static str {
    match runs {
        Some(true) => "runs here",
        Some(false) => "copy",
        None => "runs ?",
    }
}

/// A side's words in a line (pure).
fn side_label(s: &Side) -> String {
    if !s.present {
        "not a character".to_string()
    } else if s.main {
        "own player".to_string()
    } else if s.player {
        format!("player {:#x} ({})", s.handle, runs_text(s.runs))
    } else {
        format!("enemy {:#x} ({})", s.handle, runs_text(s.runs))
    }
}

/// The sends' words (pure).
fn sends_text(sends: &[u8]) -> String {
    if sends.is_empty() {
        "nothing".to_string()
    } else {
        sends.iter().map(|k| format!("{k:#04x}")).collect::<Vec<_>>().join(" ")
    }
}

/// A hit's sends' words (pure): its own types, then any other type seen while it was open, apart.
fn hit_sends_text(hit: &Hit) -> String {
    let mut text = sends_text(&hit.sends);
    if !hit.other_sends.is_empty() {
        text.push_str(&format!(" (other sends while open: {})", sends_text(&hit.other_sends)));
    }
    text
}

/// P2's words after the sides (pure).
fn hit_text(hit: &Hit) -> String {
    let mut text = match (hit.player_apply, hit.table) {
        (Some(flag), _) => format!("the player hit function's own apply (flag {flag}), no table"),
        (None, Some(v)) => {
            let sure = hit.victim.sure() && hit.attacker.sure();
            let mut t = format!("table {v}{} ({}/{})", if sure { "" } else { "~" }, hit.victim.cat, hit.attacker.cat);
            if !sure {
                for (who, s) in [("victim", &hit.victim), ("attacker", &hit.attacker)] {
                    if !s.sure() {
                        t.push_str(&format!(", {who} authority {:#x} sync {:#04x}", s.authority, s.sync_flags));
                    }
                }
            }
            t
        }
        (None, None) => "no table".to_string(),
    };
    if hit.alt_table {
        text.push_str(", second table");
    }
    match hit.site {
        Some(SITE_COUNTER) => text.push_str(", parry counter"),
        Some(SITE_NESTED) => text.push_str(", nested"),
        None if hit.ours => text.push_str(", one parry verdict apply"),
        None => text.push_str(&format!(", from {:#x}", hit.site_rva)),
        _ => {}
    }
    if hit.parry_bytes & 0xff != 0 {
        text.push_str(", parry bytes set");
    }
    if hit.kind != 0 {
        text.push_str(&format!(", kind {:#x}", hit.kind));
    }
    format!("{text}; sent {}", hit_sends_text(hit))
}

/// Whether a hit came from one of the parry blocks (pure): P1 writes every one of them, before P2's filter.
fn is_parry(hit: &Hit) -> bool {
    matches!(hit.site, Some(SITE_PARRY | SITE_FORCE_PARRY))
}

/// Whether a hit goes to claim_watch's overlay learner (pure; plan 2026-12-08/05, R3's fallback): a hit on an enemy by a
/// character, never one of parry_sole's own applies nor any parry-shaped hit (kind 0x40 with the parry bytes): the
/// parried stagger that follows it is not a flinch overlay (review: three applies taught the stagger as an overlay and
/// the breaker then tripped on every later apply).
fn feeds_overlay_learner(hit: &Hit) -> bool {
    let parry_shaped = hit.kind == PARRY_KIND && hit.parry_bytes == PARRY_BYTES;
    hit.victim.present && !hit.victim.main && !hit.victim.player && hit.attacker.present && !hit.ours && !parry_shaped
}

/// Whether a hit gets a P2 line (pure): a player on either side, or a fight boss or a combat-set enemy.
fn hit_wanted(hit: &Hit, watched: &[u64]) -> bool {
    let player = |s: &Side| s.present && (s.main || s.player);
    let watched = |s: &Side| s.present && watched.contains(&s.handle);
    player(&hit.victim) || player(&hit.attacker) || watched(&hit.victim) || watched(&hit.attacker)
}

/// One enemy watched per frame (P4, P5's flips, P7).
#[derive(Clone, Debug, Default)]
struct Enemy {
    handle: u64,
    boss: bool,
    anim: i32,
    runs: Option<Option<bool>>,
    armor: Option<f32>,
    reported: u64,
}

struct State {
    live: bool,
    fight: bool,
    loaded: bool,
    hits: LineBudget,
    parries: LineBudget,
    enemy_lines: LineBudget,
    /// docs/plans/2026-12-09b/05: open reaction traces, their budget and the parries per enemy this scope.
    traces: Vec<combat::ParryTrace>,
    trace_lines: LineBudget,
    parry_counts: Vec<(u64, u32)>,
    set: CombatSet,
    enemies: Vec<Enemy>,
    census_at: u64,
    note_at: u64,
}

impl State {
    const fn new() -> Self {
        Self {
            live: false,
            fight: false,
            loaded: false,
            hits: LineBudget::new(20, 3000),
            parries: LineBudget::new(20, 300),
            enemy_lines: LineBudget::new(20, 400),
            traces: Vec::new(),
            trace_lines: LineBudget::new(20, 200),
            parry_counts: Vec::new(),
            set: CombatSet::new(),
            enemies: Vec::new(),
            census_at: 0,
            note_at: 0,
        }
    }

    fn new_scope(&mut self) {
        self.hits.new_scope();
        self.parries.new_scope();
        self.enemy_lines.new_scope();
        self.trace_lines.new_scope();
        self.parry_counts.clear();
        messages_change(PENDING_SCOPE);
    }
}

static STATE: Mutex<State> = Mutex::new(State::new());

/// Every frame on the game thread: the hits closed since the last frame get their lines; the watched enemies, the
/// census and the thread notes.
pub fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(frame));
}

fn frame() {
    let tid = thread_id();
    TICK_THREAD.store(tid, Ordering::Relaxed);
    note_thread(THREAD_TICK, tid);
    let frame = FRAME.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    let in_session = crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        matches!(crate::session::read(s).lobby_state, LobbyState::Host | LobbyState::Client)
    })
    .unwrap_or(false);
    // The per-frame part does not need the hit hook: with the hit function not hooked (its bytes read differently) the
    // fight, the combat window, P3, P5 and the bosses' P4 / P7 / P6 lines still run; only the hits' lines are missing.
    let on = crate::solo_rules::live_combat_watch();
    IN_SESSION.store(on && in_session, Ordering::Relaxed);
    let Ok(mut st) = STATE.try_lock() else { return };
    let st = &mut *st;
    let hits = take_hits(frame, tid);
    if !on || !in_session {
        if st.live {
            *st = State::new();
            clear_watch();
            LAST_HIT_MS.store(u64::MAX, Ordering::Relaxed);
            FIGHT.store(false, Ordering::Relaxed);
            WALK_WARNED.store(false, Ordering::Relaxed);
            messages_change(PENDING_RESET);
        }
        return;
    }
    st.live = true;
    let now = crate::net_watch::mono_ms();
    thread_lines(st, now);
    // Cross review of build 24: the fight as boss_watch keeps it through this player's own death and hold in it (the
    // latch partner_motion's fight lines use); boss_rules' fight goes off at 0 HP, which made a dead or held host log the
    // boss as a plain enemy and its combat messages only inside the 10 s hit window.
    let bosses = crate::boss_watch::fight_bosses();
    let fight = bosses.is_some();
    let loaded = crate::sdk::with_active_main_player(|_| ()).is_some();
    if (fight && !st.fight) || (loaded && !st.loaded) {
        st.new_scope();
    }
    if other_scope_ends(st.fight, fight) {
        // Review of spec 2026-12-08/14: the budget of the messages no proof reads starts over when a fight ends, so the
        // field after it gets its own 100 a load (P3's own scope is unchanged).
        MESSAGE_SCOPE.fetch_add(1, Ordering::Relaxed);
    }
    st.fight = fight;
    st.loaded = loaded;
    FIGHT.store(fight, Ordering::Relaxed);
    let boss_handles: Vec<u64> = bosses.unwrap_or([u64::MAX; 3]).into_iter().filter(|h| *h as u32 != u32::MAX).collect();
    let (clock, shared) = crate::net_watch::shared_clock_ms();
    for hit in hits {
        report_hit(st, &hit, &boss_handles, now, (clock, shared));
    }
    trace_reactions(st, now);
    if !loaded {
        return;
    }
    watch_enemies(st, &boss_handles, now, (clock, shared));
    if now.saturating_sub(st.census_at) >= CENSUS_MS {
        st.census_at = now;
        census(&boss_handles);
    }
}

/// docs/plans/2026-12-09b/05: each open reaction trace reads its enemy (by handle) once a frame; a done one writes its line.
fn trace_reactions(st: &mut State, now: u64) {
    if st.traces.is_empty() {
        return;
    }
    let fight = st.fight;
    let mut i = 0;
    while i < st.traces.len() {
        let chr = crate::horse_watch::chr_by_handle(st.traces[i].handle).unwrap_or(0);
        let flags = if chr != 0 { peek::<usize>(peek::<usize>(chr + CHR_MODULES) + MODULE_ACTION_FLAG) } else { 0 };
        let pending = (flags >= 0x10000).then(|| peek::<i32>(flags + ACTION_FLAG_REACTION));
        let anim = (chr != 0).then(|| anim_now(chr).0);
        if st.traces[i].step(now, pending, anim) {
            let t = st.traces.remove(i);
            budget_line(&mut st.trace_lines, "parry reaction trace", fight, now, || t.text());
        } else {
            i += 1;
        }
    }
}

/// The hits closed since the last frame, and the ones still open from an earlier frame (or on this thread, which is not
/// inside a hit at the frame's end).
fn take_hits(frame: u32, tid: u32) -> Vec<Hit> {
    let Ok(mut book) = BOOK.try_lock() else { return Vec::new() };
    let mut hits = std::mem::take(&mut book.closed);
    for (t, stack) in book.stacks.iter_mut() {
        let own = *t == tid;
        hits.extend(stack.drain_where(|h| own || h.frame.wrapping_add(1) < frame));
    }
    book.count_open();
    hits
}

fn clear_watch() {
    for w in &WATCHED_P2P {
        w.store(0, Ordering::Relaxed);
    }
    if let Ok(mut w) = WATCHED.try_lock() {
        w.clear();
    }
    if let Ok(mut g) = GAPS.try_lock() {
        g.clear();
    }
}

fn thread_lines(st: &mut State, now: u64) {
    for (i, name) in THREAD_NAMES.iter().enumerate() {
        let id = THREADS[i].load(Ordering::Relaxed);
        if id != 0 && !THREADS_LOGGED[i].swap(true, Ordering::Relaxed) {
            log::info!("combat_watch: thread {name} = {id}");
        }
    }
    if now.saturating_sub(st.note_at) < THREAD_NOTE_MS {
        return;
    }
    st.note_at = now;
    let off: [u32; 3] = std::array::from_fn(|i| OFF_TICK[i].swap(0, Ordering::Relaxed));
    if off.iter().any(|&n| n != 0) {
        log::info!("combat_watch: hook calls off the tick thread this minute: {}", off_tick_words(off));
    }
    let lost = LOST_HITS.swap(0, Ordering::Relaxed);
    if lost != 0 {
        log::info!("combat_watch: {lost} hits lost (the book busy or full)");
    }
}

/// The off-tick counts' words (pure): "hit {a}, gate_read {b}, send {c}".
fn off_tick_words(off: [u32; 3]) -> String {
    format!("{} {}, {} {}, send {}", "hit", off[THREAD_HIT], THREAD_NAMES[THREAD_READ], off[THREAD_READ], off[THREAD_SEND])
}

/// The shared-clock time of something at `at_ms` (mono), from the clock read now.
fn clock_at(clock: (u64, bool), now: u64, at_ms: u64) -> u64 {
    clock.0.saturating_sub(now.saturating_sub(at_ms))
}

fn report_hit(st: &mut State, hit: &Hit, bosses: &[u64], now: u64, clock: (u64, bool)) {
    let player = |s: &Side| s.present && (s.main || s.player);
    if player(&hit.victim) || player(&hit.attacker) {
        note_hit_at(hit.at_ms);
        for s in [&hit.victim, &hit.attacker] {
            if s.present && !s.main && !s.player {
                st.set.touch(s.handle, now);
            }
        }
    }
    let t = clock_at(clock, now, hit.at_ms);
    let clock_words = clock_text(clock.1);
    let fight = st.fight;
    // P1: every parry the parry test fires, whoever the two are (its own budget, before P2's filter).
    if is_parry(hit) {
        // The parry block called the parried character's slot 7: rcx's owner is the parried, rdx the parrier.
        let (parried, parrier) = (&hit.victim, &hit.attacker);
        // docs/plans/2026-12-07/04: every P1 parry goes to claim_watch (a claim when the parrier is this game's player and
        // the parried an enemy another game runs; an own parry of an enemy run here is kept for the owner's line).
        crate::claim_watch::on_parry(crate::claim_watch::ParrySeen {
            at_mono_ms: hit.at_ms,
            parrier_main: parrier.present && parrier.main,
            parried_handle: parried.handle,
            parried_present: parried.present,
            parried_player: parried.main || parried.player,
            parried_runs_here: parried.runs,
            parried_anim: parried.anim,
            parried_reaction: hit.reaction_in,
        });
        // docs/plans/2026-12-09b/05: the reaction trace of every vanilla parry (both games), when its enemy is a character.
        if parried.present && crate::solo_rules::live_parry_two_requests() && st.traces.len() < combat::TRACES_MAX {
            let count = combat::count_parry(&mut st.parry_counts, parried.handle);
            st.traces.push(combat::ParryTrace {
                handle: parried.handle,
                at_ms: hit.at_ms,
                after_slot9: hit.reaction_in,
                state: hit.parry_state,
                anim: parried.anim.0,
                after_slot7: None,
                next: None,
                count,
            });
        }
        budget_line(&mut st.parries, "parry", fight, now, || {
            format!(
                "combat: parry {t} ms ({clock_words}) — {} parried {} ({}), its anim {} ({} ms in), parrier anim {}, latch {}{}; sent {}",
                side_label(parrier),
                side_label(parried),
                if parried.runs == Some(false) { "a copy" } else { runs_text(parried.runs) },
                parried.anim.0,
                parried.anim.1,
                parrier.anim.0,
                u8::from(hit.latch),
                if hit.site == Some(SITE_FORCE_PARRY) { ", the defender's force parry" } else { "" },
                hit_sends_text(hit)
            )
        });
        return;
    }
    // docs/plans/2026-12-11/08: another player's copy hit one of the fight's bosses (boss_watch's share nudge counts it;
    // kept only with `boss_target_share` on).
    if hit.attacker.present && hit.attacker.player && !hit.attacker.main && hit.victim.present && bosses.contains(&hit.victim.handle) {
        crate::boss_watch::note_copy_hit(hit.victim.handle, hit.attacker.handle, hit.at_ms);
    }
    // docs/plans/2026-12-07/04: a hit an enemy landed (the attacker no player), for claim_watch's "hits since its anim
    // began" (kept only while a peer takes claims).
    if hit.attacker.present && !hit.attacker.main && !hit.attacker.player && hit.victim.present {
        let victim = if hit.victim.main {
            combat::Victim::OwnPlayer
        } else if hit.victim.player {
            combat::Victim::Player
        } else {
            combat::Victim::Other
        };
        crate::claim_watch::on_hit(hit.at_ms, hit.attacker.handle, victim);
    }
    // Plan 2026-12-08/05: a hit on an enemy, for claim_watch's overlay learner (R3's fallback).
    if feeds_overlay_learner(hit) {
        crate::claim_watch::on_hit_taken(hit.at_ms, hit.victim.handle);
    }
    let mut watched: Vec<u64> = st.set.active(now).collect();
    watched.extend_from_slice(bosses);
    if !hit_wanted(hit, &watched) {
        return;
    }
    budget_line(&mut st.hits, "hit", fight, now, || {
        format!(
            "combat: hit {t} ms ({clock_words}) — {} by {}: {}{}",
            side_label(&hit.victim),
            side_label(&hit.attacker),
            hit_text(hit),
            if hit.thread != TICK_THREAD.load(Ordering::Relaxed) { format!(" (thread {})", hit.thread) } else { String::new() }
        )
    });
}

/// Per frame: the fight's bosses and the combat set (at most [`WATCH_MAX`]): copies' animation starts (P4, the combat
/// set only: the bosses' are B3's), every 5 s each one's 0x04 gaps, update mode and owner (P4), owner flips (P5) and
/// stance breaks (P7).
fn watch_enemies(st: &mut State, bosses: &[u64], now: u64, clock: (u64, bool)) {
    let base = BASE.load(Ordering::Relaxed);
    let set: Vec<u64> = st.set.active(now).collect();
    if let Ok(mut w) = WATCHED.try_lock() {
        w.clone_from(&set);
    }
    let mut handles: Vec<(u64, bool)> = bosses.iter().map(|h| (*h, true)).collect();
    for h in &set {
        if !bosses.contains(h) {
            handles.push((*h, false));
        }
    }
    handles.truncate(WATCH_MAX);
    st.enemies.retain(|e| handles.iter().any(|(h, _)| *h == e.handle));
    let combat_now = in_combat();
    let fight = st.fight;
    let clock_words = clock_text(clock.1);
    for (slot, (handle, boss)) in handles.iter().enumerate() {
        let Some(chr) = crate::horse_watch::chr_by_handle(*handle) else {
            WATCHED_P2P[slot].store(0, Ordering::Relaxed);
            continue;
        };
        let runs = runs_here(base, chr);
        let (anim, elapsed) = anim_of(chr);
        let armor = peek::<f32>(peek::<usize>(peek::<usize>(chr + CHR_MODULES) + MODULE_SUPER_ARMOR) + SUPER_ARMOR_DURABILITY);
        let mode = peek::<i32>(chr + CHR_OMISSION);
        let p2p = peek::<u64>(chr + CHR_P2P_HANDLE);
        WATCHED_P2P[slot].store(p2p, Ordering::Relaxed);
        let i = match st.enemies.iter().position(|e| e.handle == *handle) {
            Some(i) => i,
            None => {
                // First seen now: the animation it is already in is not a start (no line for it).
                st.enemies.push(Enemy { handle: *handle, boss: *boss, anim, reported: now, ..Enemy::default() });
                st.enemies.len() - 1
            }
        };
        let e = &mut st.enemies[i];
        e.boss = *boss;
        // P4: an animation start of a combat-set enemy, on both games (the copy's and the owner's, on the shared clock),
        // with how far into it the character is at first sight.
        if anim != e.anim {
            e.anim = anim;
            if !e.boss && combat_now {
                let h = *handle;
                budget_line(&mut st.enemy_lines, "enemy", fight, now, || anim_line(h, anim, elapsed, clock, runs));
            }
        }
        let e = &mut st.enemies[i];
        // P5: who runs it, when that changes.
        if let Some(before) = e.runs
            && before != runs
            && runs.is_some()
            && crate::door_watch::take_line(&FLIP_LINES, FLIP_LINES_MAX, "combat: enemy owner flips")
        {
            log::info!(
                "combat: enemy {handle:#x} now runs {}",
                match runs {
                    Some(true) => "here",
                    _ => "elsewhere",
                }
            );
        }
        if runs.is_some() || e.runs.is_none() {
            e.runs = Some(runs);
        }
        // P7: a stance break (its poise, the super armor's durability, falling to zero).
        let broke = matches!(e.armor, Some(a) if a > 0.0) && armor.is_finite() && armor <= 0.0;
        e.armor = armor.is_finite().then_some(armor);
        if broke {
            let h = *handle;
            budget_line(&mut st.hits, "hit", fight, now, || {
                format!("combat: enemy {h:#x} stance break {} ms ({clock_words}) ({}), anim {anim}", clock.0, runs_text(runs))
            });
        }
        // P4: every 5 s in combat, the 0x04 gaps, the update mode and the owner.
        let e = &mut st.enemies[i];
        if combat_now && now.saturating_sub(e.reported) >= REPORT_MS {
            e.reported = now;
            let gaps = GAPS.try_lock().ok().and_then(|g| g.iter().find(|(p, _)| *p == p2p).and_then(|(_, g)| g.summary(now)));
            let h = *handle;
            budget_line(&mut st.enemy_lines, "enemy", fight, now, || match gaps {
                Some((p50, max, n)) => {
                    format!("combat: enemy {h:#x} 0x04 every {p50} ms (max {max}, {n} records), update mode {mode}, {}", runs_text(runs))
                }
                None => format!("combat: enemy {h:#x} 0x04 fewer than two records in 5 s, update mode {mode}, {}", runs_text(runs)),
            });
        }
    }
    for w in WATCHED_P2P.iter().skip(handles.len()) {
        w.store(0, Ordering::Relaxed);
    }
    if let Ok(mut g) = GAPS.try_lock() {
        let keep: Vec<u64> = WATCHED_P2P.iter().map(|w| w.load(Ordering::Relaxed)).collect();
        g.retain(|(p, _)| keep.contains(p));
    }
}

/// P4's animation start line (pure).
fn anim_line(handle: u64, anim: i32, elapsed: u32, clock: (u64, bool), runs: Option<bool>) -> String {
    format!(
        "combat: enemy {handle:#x} anim {anim} {} ms ({}) ({elapsed} ms in at first sight, {})",
        clock.0,
        clock_text(clock.1),
        runs_text(runs)
    )
}

/// P5: how many active characters within 30 m of a player this game runs, and each fight boss's owner.
fn census(bosses: &[u64]) {
    let base = BASE.load(Ordering::Relaxed);
    let counts = crate::sdk::with_instance::<WorldChrMan, _>(|w| {
        let mut players: Vec<(f32, f32, f32)> = Vec::new();
        let set = &w.player_chr_set;
        for i in 0..set.capacity as usize {
            // SAFETY: an index inside the set's entry array; plain reads of its pointer and status.
            let (chr, status) = unsafe {
                let entry = set.entries.as_ptr().add(i);
                (std::ptr::read(std::ptr::addr_of!((*entry).chr_ins)), std::ptr::read(std::ptr::addr_of!((*entry).chr_load_status).cast::<u8>()))
            };
            let Some(chr) = chr else { continue };
            if status != 4 {
                continue;
            }
            // SAFETY: an entry at the normal active status: its modules are wired.
            let p = unsafe { chr.as_ref() }.superclass().modules.physics.position;
            players.push((p.0, p.1, p.2));
        }
        let (mut near, mut here, mut unknown) = (0u32, 0u32, 0u32);
        for set in w.chr_sets.iter().flatten() {
            for i in 0..set.capacity as usize {
                // SAFETY: as above.
                let (chr, status) = unsafe {
                    let entry = set.entries.as_ptr().add(i);
                    (std::ptr::read(std::ptr::addr_of!((*entry).chr_ins)), std::ptr::read(std::ptr::addr_of!((*entry).chr_load_status).cast::<u8>()))
                };
                let Some(chr) = chr else { continue };
                if status != 4 {
                    continue;
                }
                // SAFETY: as above.
                let c = unsafe { chr.as_ref() };
                if !c.chr_flags1c8.is_active() {
                    continue;
                }
                let p = c.modules.physics.position;
                let reach = CENSUS_REACH * CENSUS_REACH;
                if !players.iter().any(|q| (q.0 - p.0).powi(2) + (q.1 - p.1).powi(2) + (q.2 - p.2).powi(2) <= reach) {
                    continue;
                }
                near += 1;
                match runs_here(base, chr.as_ptr() as usize) {
                    Some(true) => here += 1,
                    Some(false) => {}
                    None => unknown += 1,
                }
            }
        }
        (near, here, unknown)
    });
    let Some((near, here, unknown)) = counts else { return };
    let bosses_text: Vec<String> = bosses
        .iter()
        .map(|h| {
            let owner = crate::horse_watch::chr_by_handle(*h).map(|c| runs_here(base, c));
            format!(
                "{h:#x} {}",
                match owner {
                    Some(Some(true)) => "here",
                    Some(Some(false)) => "elsewhere",
                    _ => "?",
                }
            )
        })
        .collect();
    log::info!(
        "combat: this game runs {here} of {near} characters within 30 m of a player ({unknown} unknown); bosses {}",
        if bosses_text.is_empty() { "none".to_string() } else { bosses_text.join(", ") }
    );
}

fn hook_one(site: usize, prologue: &[u8], player_fn: bool, what: &str) -> bool {
    if !code_reads(site, prologue) {
        log::warn!("combat_watch: the {what} reads differently at {site:#x} - not hooked (no parry or hit lines)");
        return false;
    }
    // SAFETY: a byte-checked function entry with no relative instruction in the stolen bytes; the callback reads
    // registers and memory and returns (registers untouched).
    let hook = unsafe {
        crate::hook::place_jmp_back(
            what,
            site,
            move |regs: *mut Registers| {
                let _ = catch_unwind(AssertUnwindSafe(|| on_hit(regs, player_fn)));
            },
            CallbackOption::None,
            HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            true
        }
        Err(e) => {
            log::warn!("combat_watch: the {what} hook failed at {site:#x}: {e:?}");
            false
        }
    }
}

/// Hook the two hit functions (log only), unless `combat_watch` is off in the switch file at start.
pub fn install(base: usize, on_at_start: bool) {
    BASE.store(base, Ordering::Relaxed);
    if !on_at_start {
        log::info!(
            "combat_watch: the hit function not hooked (combat_watch off at start); parry claim logging rides on these hooks, so no claim is seen and the hello offers none this run"
        );
        return;
    }
    let site = base + DAMAGE_HIT_OFFSET;
    if !hook_one(site, &DAMAGE_HIT_PROLOGUE, false, "hit function") {
        return;
    }
    HOOKED.store(true, Ordering::Relaxed);
    log::info!(
        "combat_watch: the hit function hooked at {site:#x} (parry sites {:#x}, {:#x})",
        base + HIT_SITE_RVAS[SITE_PARRY],
        base + HIT_SITE_RVAS[SITE_FORCE_PARRY]
    );
    let player = base + DAMAGE_PLAYER_HIT_OFFSET;
    if hook_one(player, &DAMAGE_PLAYER_HIT_PROLOGUE, true, "player hit function") {
        log::info!("combat_watch: the player hit function hooked at {player:#x} (its own two cases)");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const B: usize = 0x1_4000_0000;

    #[test]
    fn the_vtables_tell_players_from_other_characters_and_from_anything_else() {
        assert_eq!(class_of(B, B + HIT_PLAYER_INS_VTABLE_OFFSET), Some(true));
        assert_eq!(class_of(B, B + HIT_REPLAY_GHOST_INS_VTABLE_OFFSET), Some(true));
        for v in [HIT_CHR_INS_VTABLE_OFFSET, HIT_ENEMY_INS_VTABLE_OFFSET, HIT_REPLAY_ENEMY_INS_VTABLE_OFFSET, HIT_HAMARI_CHR_INS_VTABLE_OFFSET] {
            assert_eq!(class_of(B, B + v), Some(false));
        }
        assert_eq!(class_of(B, B + HIT_CHR_SET_VTABLE_OFFSET), None, "a set is not a character");
        assert_eq!(class_of(B, 0), None);
        assert_eq!(class_of(0, B + HIT_PLAYER_INS_VTABLE_OFFSET), None);
    }

    /// Plan 2026-12-08/05: the parry marks keep the newest 32 by enemy, ours told apart; the off-tick count is per hook.
    #[test]
    fn parry_marks_are_kept_per_enemy_and_the_off_tick_count_per_hook() {
        let h = 0xABCD_0000_1234_0001;
        note_mark(h, 1_000, false);
        note_mark(h, 1_200, true);
        let mut m = marks(h);
        m.sort_unstable();
        assert_eq!(m, vec![(1_000, false), (1_200, true)]);
        assert!(marks(h + 1).is_empty());
        for i in 0..MARKS_MAX as u64 {
            note_mark(h + 2, 2_000 + i, false);
        }
        assert!(marks(h).is_empty(), "the ring holds the newest 32");
        assert_eq!(off_tick_words([3, 0, 7]), "hit 3, gate_read 0, send 7");
    }

    #[test]
    fn the_parry_sites_are_told_by_the_return_address() {
        assert_eq!(site_of(B, B + 0x44_b565), Some(SITE_PARRY));
        assert_eq!(site_of(B, B + 0x44_b32a), Some(SITE_FORCE_PARRY));
        assert_eq!(site_of(B, B + 0x44_b409), Some(SITE_COUNTER));
        assert_eq!(site_of(B, B + 0x44_5af8), Some(SITE_NESTED));
        assert_eq!(site_of(B, B + 0x44_b3c9), Some(2));
        assert_eq!(site_of(B, B + 0x44_b566), None);
        assert_eq!(site_of(B, 0x1000), None);
        // The hooks move whole instructions and at least the 14 bytes of a far jump.
        assert!(DAMAGE_HIT_PROLOGUE.len() >= 14 && DAMAGE_PLAYER_HIT_PROLOGUE.len() >= 14);
    }

    #[test]
    fn a_hit_line_names_the_sides_the_table_and_what_was_sent() {
        let own = Side { present: true, handle: 0x1_0000_0001, main: true, player: true, cat: 1, runs: Some(true), ..Side::default() };
        let copy = Side { present: true, handle: 0xffff_ffff_0010_0042, cat: 6, runs: Some(false), ..Side::default() };
        let unknown = Side { present: true, handle: 0x42, cat: 5, runs: None, authority: 2, sync_flags: 0x41, ..Side::default() };
        assert_eq!(side_label(&own), "own player");
        assert_eq!(side_label(&copy), "enemy 0xffffffff00100042 (copy)");
        assert_eq!(side_label(&Side::default()), "not a character");
        let hit = Hit { victim: own, attacker: copy, table: Some(1), site: Some(2), kind: 0x10, ..Hit::default() };
        assert_eq!(hit_text(&hit), "table 1 (1/6), kind 0x10; sent nothing");
        let mut hit = Hit { victim: unknown, attacker: own, table: Some(3), site: Some(SITE_COUNTER), alt_table: true, ..Hit::default() };
        hit.add_send(0x0f);
        hit.add_send(0x1c);
        assert_eq!(hit_text(&hit), "table 3~ (5/1), victim authority 0x2 sync 0x41, second table, parry counter; sent 0x0f 0x1c");
        let hit = Hit { victim: own, attacker: copy, player_apply: Some(0), site: None, site_rva: 0x123, parry_bytes: 0x0101, ..Hit::default() };
        assert_eq!(hit_text(&hit), "the player hit function's own apply (flag 0), no table, from 0x123, parry bytes set; sent nothing");
    }

    #[test]
    fn only_hits_with_a_player_or_a_watched_enemy_get_a_line() {
        let own = Side { present: true, main: true, player: true, cat: 1, ..Side::default() };
        let a = Side { present: true, handle: 7, cat: 5, runs: Some(true), ..Side::default() };
        let b = Side { present: true, handle: 8, cat: 6, runs: Some(false), ..Side::default() };
        assert!(hit_wanted(&Hit { victim: own, attacker: a, ..Hit::default() }, &[]));
        assert!(hit_wanted(&Hit { victim: a, attacker: own, ..Hit::default() }, &[]));
        assert!(!hit_wanted(&Hit { victim: a, attacker: b, ..Hit::default() }, &[]));
        assert!(hit_wanted(&Hit { victim: a, attacker: b, ..Hit::default() }, &[8]));
        assert!(!hit_wanted(&Hit { victim: a, attacker: Side::default(), ..Hit::default() }, &[]), "a bullet between enemies");
    }

    /// Review of spec 01: every parry gets P1's line, whoever the two are; P2's filter is for the other hits only.
    #[test]
    fn every_parry_is_a_p1_line_before_the_hit_filter() {
        let a = Side { present: true, handle: 7, cat: 5, runs: Some(true), ..Side::default() };
        let b = Side { present: true, handle: 8, cat: 6, runs: Some(false), ..Side::default() };
        for site in [SITE_PARRY, SITE_FORCE_PARRY] {
            let hit = Hit { victim: a, attacker: b, site: Some(site), ..Hit::default() };
            assert!(is_parry(&hit) && !hit_wanted(&hit, &[]), "an NPC's parry of an enemy no player touched");
        }
        assert!(!is_parry(&Hit { site: Some(SITE_COUNTER), ..Hit::default() }));
        assert!(!is_parry(&Hit { site: None, ..Hit::default() }));
    }

    /// Review of plan 2026-12-08/05: parry_sole's own apply (slot 7 called from our DLL: no site, kind 0x40, the parry
    /// bytes) never feeds the overlay learner, by its thread flag or by its shape; an ordinary hit on an enemy does.
    #[test]
    fn our_own_apply_is_not_a_hit_for_the_overlay_learner() {
        let enemy = Side { present: true, handle: 7, cat: 5, runs: Some(true), ..Side::default() };
        let copy = Side { present: true, handle: 8, player: true, cat: 6, runs: Some(false), ..Side::default() };
        let own = Side { present: true, main: true, player: true, cat: 1, ..Side::default() };
        assert!(feeds_overlay_learner(&Hit { victim: enemy, attacker: copy, kind: 0x10, ..Hit::default() }));
        let apply = Hit { victim: enemy, attacker: copy, site: None, kind: PARRY_KIND, parry_bytes: PARRY_BYTES, ours: true, ..Hit::default() };
        assert!(!is_parry(&apply) && !feeds_overlay_learner(&apply));
        assert!(!feeds_overlay_learner(&Hit { ours: false, ..apply.clone() }), "parry-shaped");
        assert!(!feeds_overlay_learner(&Hit { kind: 0x10, parry_bytes: 0, ..apply.clone() }), "our thread's flag");
        assert!(hit_text(&apply).contains("one parry verdict apply"));
        assert!(!feeds_overlay_learner(&Hit { victim: own, attacker: enemy, ..Hit::default() }), "a hit on a player");
        assert!(!feeds_overlay_learner(&Hit { victim: enemy, attacker: Side::default(), ..Hit::default() }), "no attacker");
    }

    /// Review of spec 01: only the hit's own types are its sends; anything else seen while it was open is apart.
    #[test]
    fn a_hit_lists_only_its_own_types_as_sent() {
        let mut hit = Hit::default();
        hit.add_send(0x0f);
        hit.add_send(0x30);
        hit.add_send(0x1c);
        assert_eq!(hit.sends, vec![0x0f, 0x1c]);
        assert_eq!(hit_sends_text(&hit), "0x0f 0x1c (other sends while open: 0x30)");
        let mut hit = Hit::default();
        hit.add_send(0x04);
        assert_eq!(hit_sends_text(&hit), "nothing (other sends while open: 0x04)");
        assert_eq!(hit_sends_text(&Hit::default()), "nothing");
        // A hit with no return address noted is never taken as returned.
        assert!(!Hit::default().returned());
    }

    /// Review of spec 01: the combat window takes the newest hit only, from any thread.
    #[test]
    fn the_combat_window_keeps_the_newest_hit() {
        assert!(newer_hit(u64::MAX, 0));
        assert!(newer_hit(100, 101));
        assert!(!newer_hit(100, 100) && !newer_hit(100, 50));
    }

    /// Review of spec 01: P4's animation line carries the shared clock and says whose game runs the enemy.
    #[test]
    fn an_animation_start_line_has_the_shared_clock_and_the_owner() {
        assert_eq!(
            anim_line(0x42, 3000, 40, (1_234_567, true), Some(false)),
            "combat: enemy 0x42 anim 3000 1234567 ms (shared clock) (40 ms in at first sight, copy)"
        );
        assert_eq!(
            anim_line(0x42, 3000, 0, (99, false), Some(true)),
            "combat: enemy 0x42 anim 3000 99 ms (own clock) (0 ms in at first sight, runs here)"
        );
    }

    /// Review of spec 01: the tick never waits for P3's budget (a hook may hold it on another thread); its change is made
    /// by the next holder, and a session's reset is never turned into a mere new scope.
    #[test]
    fn a_budget_change_never_waits_and_is_made_by_the_next_holder() {
        {
            let mut b = MESSAGES.lock().unwrap_or_else(|e| e.into_inner());
            for _ in 0..20 {
                b.take(1_000);
            }
            assert_eq!(b.take(1_000), EventStep::Quiet);
            messages_change(PENDING_SCOPE);
            messages_change(PENDING_RESET);
            messages_change(PENDING_SCOPE);
            assert_eq!(MESSAGES_PENDING.load(Ordering::Relaxed), PENDING_RESET, "a reset is never downgraded");
        }
        let mut b = messages_budget().expect("free now");
        assert_eq!(MESSAGES_PENDING.load(Ordering::Relaxed), PENDING_NONE);
        assert_eq!(b.take(1_000), EventStep::Write, "a fresh budget");
    }

    #[test]
    fn a_side_is_sure_unless_its_owner_is_needed_and_unknown() {
        let s = |cat, runs| Side { present: true, cat, runs, ..Side::default() };
        assert!(s(1, None).sure() && s(2, None).sure());
        assert!(!s(3, None).sure() && !s(6, None).sure());
        assert!(s(4, Some(false)).sure());
        assert!(Side::default().sure());
    }

    #[test]
    fn the_shared_time_of_a_hit_is_moved_back_by_its_age() {
        assert_eq!(clock_at((1_000_000, true), 5_000, 4_980), 999_980);
        assert_eq!(clock_at((10, true), 5_000, 0), 0);
    }

    /// Review of spec 2026-12-08/14: after a fight that used 450 of its 500, the field after it gets its own 100 (the
    /// scope ends with the fight), not a cap line at once.
    #[test]
    fn the_field_after_a_fight_gets_its_own_budget() {
        use unseamless_core::log_budget::{Admit, Lines, combat_other_max};
        assert!(other_scope_ends(true, false));
        assert!(!other_scope_ends(false, false) && !other_scope_ends(false, true) && !other_scope_ends(true, true));
        let mut l = Lines::default();
        let mut scope = 1;
        for _ in 0..450 {
            assert_eq!(l.admit(scope, combat_other_max(true).0), Admit::Write);
        }
        if other_scope_ends(true, false) {
            scope += 1;
        }
        for _ in 0..100 {
            assert_eq!(l.admit(scope, combat_other_max(false).0), Admit::Write, "the field's 100");
        }
        assert_eq!(l.admit(scope, combat_other_max(false).0), Admit::Cap);
    }
}
