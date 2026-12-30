//! Fork (2026-12-02): why a door's "Open" prompt is missing. Owner, second two-PC run: the door at the end of
//! the Stranded Graveyard (after the lift, into Limgrave) showed no prompt on either game. Read only: nothing
//! here changes the game.
//!
//! Static analysis of 2.7.2.0 (docs/PORT-2.7.2.0.md item 71): the EMEVD action-button condition
//! (`CS::EcTestActionButtonRegion`, vtable `0x142A5FEA8`) is tested by `0x140577F90(cond, _, CSEmkEventIns*)`;
//! the condition holds the ActionButtonParam id at +0x28, the entity at +0x2C, the verdict in bit 0 of +0x18. The
//! test first gives up if an earlier condition of its group already decides it (an AND with a false one, an OR
//! with a true one), then finds the player and the entity, then asks the region system `0x140A67800(sys,
//! player, target, abp id, key, dummy-poly offset, margin)` (the only caller is this test), and only then the button manager (invalid /
//! greyout flags, riding, HUD state), which shows the prompt. Nothing in that path reads the session, the world
//! owner or the chr type. So this logs, per (event, slot, button, entity), whether the region was reached and its
//! answer, and the verdict; and once per event its EMEVD instructions (bank[id] and the first argument bytes):
//! the script's own earlier conditions are what a "not reached" points at.
//!
//! 2026-12-05 (docs/plans/2026-12-05/02-wall-and-door-probes.md, probe C): build 19 and test 3 logged no "player in
//! it" and no "verdict 1" line on either game: a key's 8 lines went on flips between "not reached" and "not in it",
//! and the counts started over only when the session state flipped, so a guest that reached a door late was never
//! logged. Now "not reached" and "not in it" are one state (out), a key logs its region edges and verdict changes,
//! its counts start over at every load and every spectate edge (an epoch), and each epoch ends with a summary line.
//! Live switch `door_watch` (off: the hooks only call the original). The script dumps here are extended under
//! `script_watch` (every map's start-up scripts in full, keyed by map block).
//!
//! Build 21 (docs/plans/2026-12-05b/02-guest-door-prompts.md), under `script_watch`: a dumped event whose event-flag
//! test (3[0] IfEventFlag, 1003[1] SkipIfEventFlag, 1003[2] EndIfEventFlag; the flag id at argument +4) reads flag 200,
//! 201 or 202 (event 710's "own world" / "in another player's world", event 711's multiplay state) is named once per
//! event id: whether a map script needs those flags themselves (the guest's prompts are opened through the rows
//! instead, guest_objacts.rs).
//!
//! Build 21 (docs/plans/2026-12-05b/05-melina-torrent-probes.md), under `melina_watch`: event 950 (Melina's first
//! meeting) is dumped to its end, not cut at instruction 80 (its steps after the cutscene).
//!
//! Build 22 (docs/plans/2026-12-06/01-boss-fog-prompts.md, PORT item 107): the region hook passed the region function 5
//! of its 7 arguments since build 13. The two left out (a dummy-poly offset and a radius margin) were junk, so a box
//! region (every boss fog wall, imp seal and script lever) fell back to its asset's origin and never held the player:
//! no 3[24] prompt was drawn on any game. The hook now forwards all three stack slots (`hook::forward_with_stack`), is
//! installed only when both callers and its two stack reads still read as charted, and only with `door_watch` on at
//! start (off: the region function is not hooked at all). The first in-region line of each key in a load names the
//! forwarded offset and margin.

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use ilhook::x64::{CallbackOption, HookFlags, Registers};

const TEST_OFFSET: usize = 0x1_4057_7f90 - 0x1_4000_0000;
const TEST_PROLOGUE: [u8; 18] =
    [0x48, 0x8B, 0xC4, 0x55, 0x57, 0x41, 0x56, 0x48, 0x8D, 0x68, 0x88, 0x48, 0x81, 0xEC, 0x60, 0x01, 0x00, 0x00];
const REGION_OFFSET: usize = 0x1_40a6_7800 - 0x1_4000_0000;
const REGION_PROLOGUE: [u8; 16] = [0x48, 0x8B, 0xC4, 0x41, 0x54, 0x41, 0x56, 0x41, 0x57, 0x48, 0x81, 0xEC, 0x80, 0x00, 0x00, 0x00];
/// The region function takes seven arguments (PORT item 107): sys, player, target, the ActionButtonParam id in
/// registers, then on the stack the key (entry `+0x28`), a dword dummy-poly offset (`+0x30`, read by all three shape
/// tests: the box test adds it to the row's dummy poly before the lookup) and a float radius margin (`+0x38`, the
/// cylinder test). The hook forwards all three stack slots.
pub(crate) const REGION_STACK_SLOTS: usize = 3;
/// Its two callers in the condition test `0x140577F90`, from the zeroing of xmm6 through the call: xmm6 stored as the
/// margin at `[rsp+0x30]`, a dword 0 as the dummy-poly offset at `[rsp+0x28]`, the key at `[rsp+0x20]`, r9d/r8/rdx (and
/// at B rcx), the call. The install refuses the hook when either differs (fail closed: the game's own test runs).
const REGION_CALL_A_OFFSET: usize = 0x1_4057_80da - 0x1_4000_0000;
const REGION_CALL_A_PROLOGUE: [u8; 37] = [
    0x0F, 0x57, 0xF6, 0xF3, 0x0F, 0x11, 0x74, 0x24, 0x30, 0xC7, 0x44, 0x24, 0x28, 0x00, 0x00, 0x00, 0x00, 0x48, 0x89,
    0x7C, 0x24, 0x20, 0x44, 0x8B, 0x4B, 0x28, 0x4D, 0x8B, 0xC6, 0x48, 0x8B, 0xD6, 0xE8, 0x01, 0xF7, 0x4E, 0x00,
];
const REGION_CALL_B_OFFSET: usize = 0x1_4057_8174 - 0x1_4000_0000;
const REGION_CALL_B_PROLOGUE: [u8; 40] = [
    0x0F, 0x57, 0xF6, 0xF3, 0x0F, 0x11, 0x74, 0x24, 0x30, 0xC7, 0x44, 0x24, 0x28, 0x00, 0x00, 0x00, 0x00, 0x48, 0x89,
    0x44, 0x24, 0x20, 0x44, 0x8B, 0x4B, 0x28, 0x4D, 0x8B, 0xC6, 0x48, 0x8B, 0xD6, 0x48, 0x8B, 0xCF, 0xE8, 0x64, 0xF6, 0x4E,
    0x00,
];
/// The region function's own reads of its stack arguments (three pushes and a 0x80 frame: entry `+0x30` is `[rsp+0xC8]`,
/// `+0x38` is `[rsp+0xD0]`): the dummy-poly offset (a dword load) and the margin (a float load).
const REGION_READ_DUMMY_OFFSET: usize = 0x1_40a6_7916 - 0x1_4000_0000;
const REGION_READ_DUMMY_PROLOGUE: [u8; 7] = [0x8B, 0x84, 0x24, 0xC8, 0x00, 0x00, 0x00];
const REGION_READ_MARGIN_OFFSET: usize = 0x1_40a6_7976 - 0x1_4000_0000;
const REGION_READ_MARGIN_PROLOGUE: [u8; 9] = [0xF3, 0x0F, 0x10, 0x84, 0x24, 0xD0, 0x00, 0x00, 0x00];
/// `CSEmkEventIns`'s vtable (the asking event).
const EVENT_VTABLE_OFFSET: usize = 0x1_42a6_2d40 - 0x1_4000_0000;

static BASE: AtomicUsize = AtomicUsize::new(0);
/// Inside a test: the region system was asked (1 = false, 2 = true; 0 = not asked).
static IN_TEST: AtomicBool = AtomicBool::new(false);
static REGION: AtomicU8 = AtomicU8::new(0);
/// Inside a test: the dummy-poly offset and the margin's bits the region system was asked with (forwarded unchanged).
static REGION_DUMMY: AtomicU32 = AtomicU32::new(0);
/// The region function was hooked at start ([`install_region`]). Without it the condition hook never sees a region
/// answer (REGION stays 0, which would read as "not reached"): its lines then say `unhooked` instead.
static REGION_HOOKED: AtomicBool = AtomicBool::new(false);
/// The one "on, but the region function is not hooked" line was written.
static UNHOOKED_SAID: AtomicBool = AtomicBool::new(false);
static REGION_MARGIN: AtomicU32 = AtomicU32::new(0);
/// Keys whose first in-region line of the current load was written (with the forwarded offset and margin), and the
/// lines written (one cap line after [`FIRST_IN_LOG_MAX`]).
static FIRST_IN: Mutex<Option<FirstIn>> = Mutex::new(None);
static FIRST_IN_LOGS: AtomicU32 = AtomicU32::new(0);
const FIRST_IN_LOG_MAX: u32 = 300;
/// Region and edge lines per session (the verdict lines have their own ceiling, [`VERDICT_LOG_MAX`]).
const LOG_MAX: u32 = 1500;
static LOGS: AtomicU32 = AtomicU32::new(0);
/// Verdict changes are written whatever the per-key cap; this ceiling only keeps a verdict that flips every frame
/// from filling the log (the old LOG_MAX).
const VERDICT_LOG_MAX: u32 = 3000;
static VERDICT_LOGS: AtomicU32 = AtomicU32::new(0);
/// Script dumps per session (each a distinct (event, block) key).
const DUMP_MAX: usize = 600;
/// Instructions dumped per script; a map's start-up scripts (event 0 and 50) get [`STARTUP_DUMP_INSTRUCTIONS`] under
/// live switch `script_watch` (build 19 cut m18's event 0 at instruction 79).
const DUMP_INSTRUCTIONS: usize = 80;
const STARTUP_DUMP_INSTRUCTIONS: usize = 600;
/// A watched story rest event (event 950, live switch `melina_watch`) is dumped to its end, up to this many instructions
/// (build 20 cut event 950 at instruction 80, inside its cutscene steps).
const STORY_DUMP_INSTRUCTIONS: usize = 400;
/// (event, slot, button, entity).
type Key = (u32, u16, i32, i32);
/// Edge lines per key and epoch.
const KEY_LOG_MAX: u16 = 32;
/// Keys in one summary line (those never reached first).
const SUMMARY_KEYS: usize = 40;
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
/// Spectate edges seen by [`note`] (a part of the epoch) and the last spectate state.
static SPECTATE_EDGES: AtomicU32 = AtomicU32::new(0);
static WAS_SPECTATING: AtomicBool = AtomicBool::new(false);
static DUMPED: Mutex<Option<HashSet<(u32, u32)>>> = Mutex::new(None);
/// The one "script dumps: line cap reached" line was written (the set is shared by every dump asker).
static DUMP_CAP_SAID: AtomicBool = AtomicBool::new(false);
/// Event ids already named for a world-flag test, and the lines written (one cap line after [`FLAG_TEST_LOG_MAX`]).
static FLAG_TESTED: Mutex<Option<HashSet<u32>>> = Mutex::new(None);
static FLAG_TEST_LOGS: AtomicU32 = AtomicU32::new(0);
const FLAG_TEST_LOG_MAX: u32 = 200;
/// The world flags a script test is named for: 200 "own world", 201 "in another player's world" (common event 710),
/// 202 the multiplay state (event 711).
const WORLD_FLAGS: [u32; 3] = [200, 201, 202];

/// What one door key did in the current epoch.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct KeyState {
    /// The player was in the region at the last test.
    in_region: bool,
    /// The last verdict (0 or 1).
    verdict: u8,
    /// Tests, tests that reached the region, tests with the player in it, tests with verdict 1.
    asked: u32,
    reached: u32,
    in_frames: u32,
    verdict1_frames: u32,
    /// When the player entered the region, and whether verdict 1 was seen since.
    in_since: Option<std::time::Instant>,
    verdict1_in_stay: bool,
    /// Edge lines written for this key in this epoch.
    lines: u16,
}

/// The per-key states of the current epoch.
#[derive(Default)]
struct Seen {
    epoch: u64,
    keys: HashMap<Key, KeyState>,
}

/// The keys of one load that already wrote their first in-region line.
#[derive(Default)]
struct FirstIn {
    load: u32,
    keys: HashSet<Key>,
}

/// Whether this in-region edge is the key's first in `load` (pure): a new load forgets the keys of the last one.
fn first_in_load(seen: &mut FirstIn, load: u32, key: Key) -> bool {
    if seen.load != load {
        seen.load = load;
        seen.keys.clear();
    }
    seen.keys.insert(key)
}

/// What the region hook does at start (pure): hooked only with `door_watch` on at start and every byte check passed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Install {
    Hook,
    /// `door_watch` off at start: nothing hooked on the region function.
    Off,
    /// A caller, the entry or one of its stack reads differs from what was charted: nothing hooked.
    Differs,
}

/// The region part of a verdict line (pure): the region answer (0 not reached, 1 not in it, 2 in it), or `unhooked` when
/// the region function was not hooked at start and no answer is seen.
fn region_text(region: u8, hooked: bool) -> String {
    if hooked { region.to_string() } else { "unhooked".to_string() }
}

/// A summary line's text (pure): with the region function not hooked, its "reached" and "in" counts were not measured
/// (every test reads as not reached), and the line says so.
fn summary_text(text: &str, hooked: bool) -> String {
    if hooked { text.to_string() } else { format!("{text} (region function not hooked: reached and in not measured)") }
}

fn region_install(on: bool, checks_ok: bool) -> Install {
    match (on, checks_ok) {
        (false, _) => Install::Off,
        (true, true) => Install::Hook,
        (true, false) => Install::Differs,
    }
}

/// A region edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RegionEdge {
    Entered,
    Left,
}

/// What changed at one test of a key (pure, [`edge`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Edge {
    region: Option<RegionEdge>,
    /// (old, new) verdict.
    verdict: Option<(u8, u8)>,
}

/// What changed between a key's last state and this test (pure). Region 0 ("not reached") and 1 ("not in it") are one
/// state, out; 2 is in. None when nothing changed.
fn edge(prev: KeyState, region: u8, verdict: u8) -> Option<Edge> {
    let inside = region >= 2;
    let region_edge = match (prev.in_region, inside) {
        (false, true) => Some(RegionEdge::Entered),
        (true, false) => Some(RegionEdge::Left),
        _ => None,
    };
    let verdict_edge = (prev.verdict != verdict).then_some((prev.verdict, verdict));
    (region_edge.is_some() || verdict_edge.is_some()).then_some(Edge { region: region_edge, verdict: verdict_edge })
}

/// The state after one test (pure): the counts and the stay in the region.
fn step(mut s: KeyState, region: u8, verdict: u8, now: std::time::Instant) -> KeyState {
    let inside = region >= 2;
    s.asked = s.asked.saturating_add(1);
    if region != 0 {
        s.reached = s.reached.saturating_add(1);
    }
    if inside {
        s.in_frames = s.in_frames.saturating_add(1);
        if !s.in_region {
            s.in_since = Some(now);
            s.verdict1_in_stay = false;
        }
        if verdict == 1 {
            s.verdict1_in_stay = true;
        }
    }
    if verdict == 1 {
        s.verdict1_frames = s.verdict1_frames.saturating_add(1);
    }
    s.in_region = inside;
    s.verdict = verdict;
    s
}

/// The epoch of a test (pure): this game's load number and the spectate edges seen so far.
fn epoch_of(load: u32, spectate_edges: u32) -> u64 {
    (u64::from(load) << 32) | u64::from(spectate_edges)
}

/// The summary of an epoch (pure): `{k} keys asked; id/entity: asked a reached r in i v1 v; ...`, the keys never
/// reached first, at most [`SUMMARY_KEYS`] of them.
fn summary(keys: &[(Key, KeyState)]) -> String {
    let mut list: Vec<&(Key, KeyState)> = keys.iter().filter(|(_, s)| s.asked > 0).collect();
    list.sort_by_key(|(k, s)| (s.reached != 0, k.0, k.3, k.1, k.2));
    let shown: Vec<String> = list
        .iter()
        .take(SUMMARY_KEYS)
        .map(|((id, _, _, entity), s)| {
            format!("{id}/{entity}: asked {} reached {} in {} v1 {}", s.asked, s.reached, s.in_frames, s.verdict1_frames)
        })
        .collect();
    let more = list.len().saturating_sub(SUMMARY_KEYS);
    let tail = if more > 0 { format!("; {more} more") } else { String::new() };
    format!("{} keys asked; {}{tail}", list.len(), shown.join("; "))
}

/// `PlayerGameData` (`[GameDataMan+8]`) for the own chr type at `+0x98` (session_probe reads it the same way).
const GAME_DATA_MAN_OFFSET: usize = 0x1_43d6_4fb8 - 0x1_4000_0000;

/// This game's own chr type (`[[GameDataMan]+8]+0x98`; what packet 0x0B sends the others), if readable.
pub(crate) fn own_chr_type() -> Option<i32> {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 || !readable(base + GAME_DATA_MAN_OFFSET, 8) {
        return None;
    }
    let gdm = peek::<usize>(base + GAME_DATA_MAN_OFFSET);
    if !readable(gdm + 8, 8) {
        return None;
    }
    let own = peek::<usize>(gdm + 8);
    readable(own + 0x98, 4).then(|| peek::<i32>(own + 0x98))
}

/// This game's player for a probe line: `session {lobby:?}, chr type {ct}, hp>0 {a}, spectating {yes|no}, block {b:#x},
/// pos (x, y, z)`; a field that cannot be read prints `?`. Formatted only for a line that is written.
pub(crate) fn who_line() -> String {
    let lobby = crate::sdk::with_instance::<eldenring::cs::CSSessionManager, _>(|s| crate::session::read(s).lobby_state);
    let chr_type = own_chr_type().map_or_else(|| "?".to_string(), |t| t.to_string());
    let player = crate::sdk::with_instance::<eldenring::cs::WorldChrMan, _>(|w| {
        use fromsoftware_shared::Subclass;
        let p = w.main_player.as_ref()?;
        let chr = p.superclass();
        if !chr.chr_flags1c8.is_active() {
            return None;
        }
        let pos = chr.modules.physics.position;
        Some((chr.modules.data.hp > 0, i32::from(p.current_block_id) as u32, (pos.0, pos.1, pos.2)))
    })
    .flatten();
    let spectating = if crate::boss_rules::spectating().is_some() { "yes" } else { "no" };
    match player {
        Some((alive, block, (x, y, z))) => format!(
            "session {lobby:?}, chr type {chr_type}, hp>0 {alive}, spectating {spectating}, block {block:#x}, pos ({x:.1}, {y:.1}, {z:.1})"
        ),
        None => format!("session {lobby:?}, chr type {chr_type}, hp>0 ?, spectating {spectating}, block ?, pos ?"),
    }
}

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects (or ranges checked by `readable`).
    unsafe { (addr as *const T).read_volatile() }
}

/// One run of readable pages the OS reported, `[base, end)`, and when it said so.
#[derive(Clone, Copy)]
struct Region {
    base: usize,
    end: usize,
    at: std::time::Instant,
}

/// The last readable regions the OS reported. Asking the OS costs 6 to 17 ms a call inside this game (measured
/// in the logs of builds 16 to 18: every `dump_event` stalled the game thread by that much per instruction; on
/// 2026-12-05 the 99 dumps of a new character's first load added up to 29 s and Windows closed the game as
/// hung). So an answer is kept for [`REGION_TTL`] and an address inside a kept region asks nobody.
///
/// What the wait can cost: a region the game gives back to the OS inside that second would still read "readable"
/// here. The callers read script data and objects of events that are running, which the game does not unmap
/// under a running event; and the check never guarded a freed heap object anyway (its pages stay committed). An
/// address outside every kept region is asked as before, so a wild pointer is still refused.
struct Regions {
    slots: [Option<Region>; REGION_SLOTS],
    next: usize,
}

const REGION_SLOTS: usize = 16;
const REGION_TTL: std::time::Duration = std::time::Duration::from_millis(1000);
static REGIONS: Mutex<Regions> = Mutex::new(Regions { slots: [None; REGION_SLOTS], next: 0 });
/// Memory questions answered from [`REGIONS`], asked of the OS, and the microseconds the OS took in all.
static REGION_HITS: AtomicU32 = AtomicU32::new(0);
static REGION_ASKED: AtomicU32 = AtomicU32::new(0);
static REGION_ASK_MICROS: AtomicU32 = AtomicU32::new(0);
static REGION_NOTES: AtomicU32 = AtomicU32::new(0);

impl Regions {
    /// Whether `[addr, last)` lies inside a region reported less than [`REGION_TTL`] ago.
    fn holds(&self, addr: usize, last: usize, now: std::time::Instant) -> bool {
        self.slots.iter().flatten().any(|r| addr >= r.base && last <= r.end && now.saturating_duration_since(r.at) < REGION_TTL)
    }

    /// The region reported less than [`REGION_TTL`] ago that `addr` lies in.
    fn span(&self, addr: usize, now: std::time::Instant) -> Option<(usize, usize)> {
        let holds = |r: &&Region| addr >= r.base && addr < r.end && now.saturating_duration_since(r.at) < REGION_TTL;
        self.slots.iter().flatten().find(holds).map(|r| (r.base, r.end))
    }

    /// Keep a reported region. Two answers with the same end are the same run of pages (the OS reports from the
    /// asked page to the run's end), so the lower start is kept in one slot; else the oldest slot is replaced.
    fn put(&mut self, base: usize, end: usize, now: std::time::Instant) {
        if let Some(same) = self.slots.iter_mut().flatten().find(|r| r.end == end) {
            // An entry that ran out is not stretched downwards: only what the OS said now is known.
            same.base = if now.saturating_duration_since(same.at) < REGION_TTL { same.base.min(base) } else { base };
            same.at = now;
            return;
        }
        self.slots[self.next] = Some(Region { base, end, at: now });
        self.next = (self.next + 1) % REGION_SLOTS;
    }
}

/// What the OS said about the region of one address (`VirtualQuery`): its base and size, and the raw state, type and
/// protection words (kept for the slowest-query line, spec 2026-12-07c/11).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct OsRegion {
    base: usize,
    size: usize,
    state: u32,
    kind: u32,
    protect: u32,
}

/// The OS's words this module reads (the `windows` crate's MEM_* / PAGE_* values; a test pins them).
const MEM_COMMIT_WORD: u32 = 0x1000;
const MEM_RESERVE_WORD: u32 = 0x2000;
const MEM_FREE_WORD: u32 = 0x1_0000;
const MEM_PRIVATE_WORD: u32 = 0x2_0000;
const MEM_MAPPED_WORD: u32 = 0x4_0000;
const MEM_IMAGE_WORD: u32 = 0x100_0000;
const PAGE_NOACCESS_WORD: u32 = 0x01;
const PAGE_GUARD_WORD: u32 = 0x100;

/// The OS's answer for `addr`'s page now, None when it gave none.
fn query_region(addr: usize) -> Option<OsRegion> {
    use windows::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};
    let mut info = MEMORY_BASIC_INFORMATION::default();
    // SAFETY: VirtualQuery only fills our local struct.
    let n = unsafe { VirtualQuery(Some(addr as *const _), &mut info, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) };
    if n == 0 {
        return None;
    }
    Some(OsRegion {
        base: info.BaseAddress as usize,
        size: info.RegionSize,
        state: info.State.0,
        kind: info.Type.0,
        protect: info.Protect.0,
    })
}

/// The run of committed, readable pages an answer gives (pure): `[base, end)`, None when the region is not committed or
/// is no-access or a guard page (build 23's test, unchanged).
fn readable_span(r: &OsRegion) -> Option<(usize, usize)> {
    if r.state != MEM_COMMIT_WORD || r.protect & (PAGE_NOACCESS_WORD | PAGE_GUARD_WORD) != 0 {
        return None;
    }
    Some((r.base, r.base.checked_add(r.size)?))
}

/// A region's state word as the slowest-query line names it (pure).
fn state_text(state: u32) -> &'static str {
    match state {
        MEM_COMMIT_WORD => "committed",
        MEM_RESERVE_WORD => "reserved",
        MEM_FREE_WORD => "free",
        _ => "state ?",
    }
}

/// A region's type word as the slowest-query line names it (pure).
fn kind_text(kind: u32) -> &'static str {
    match kind {
        MEM_PRIVATE_WORD => "private",
        MEM_MAPPED_WORD => "mapped",
        MEM_IMAGE_WORD => "image",
        0 => "no type",
        _ => "type ?",
    }
}

/// Whether `len` bytes at `addr` are committed, readable memory. Answered from the regions the OS reported in the
/// last second where it can be ([`Regions`]); the OS is asked only for an address outside all of them, and with
/// `os_check_budget` on only within the budget ([`readable_now`]: an ask over it reads "no" here, so a probe skips its
/// line).
#[track_caller]
pub(crate) fn readable(addr: usize, len: usize) -> bool {
    let budgeted = !OS_ASK_EXEMPT.with(std::cell::Cell::get);
    readable_with(addr, len, budgeted, std::panic::Location::caller()).unwrap_or(false)
}

/// [`readable`] with the over-budget answer told apart: None when the cache does not know the address and the OS may
/// not be asked now (`os_check_budget`); the caller can try again on a later frame.
#[track_caller]
pub(crate) fn readable_now(addr: usize, len: usize) -> Option<bool> {
    let budgeted = !OS_ASK_EXEMPT.with(std::cell::Cell::get);
    readable_with(addr, len, budgeted, std::panic::Location::caller())
}

/// [`readable`] without the budget (build 21): for the callers whose answer decides behaviour (solo_feel's boss fog
/// rules through [`instruction_ids`] / [`current_index`], spirit_share's create guard) and the probes with their own
/// budget of OS questions (wall_watch's walk, objact_watch's node walk, horse_watch's origin probe: 2 a load key),
/// and the one-shot reads a refusal would lose for the session ([`dump_event`]: its key is kept before it reads, once
/// per (event, block) and at most [`DUMP_MAX`] a session; solo_feel's install-time mode line) or for the load
/// (sign_watch's placed line through `draw_watch::script_args`: once per NPC and load). A caller that keeps its answers
/// and has no budget of its own uses [`readable_now`] and keeps nothing on None (objact_watch's entry array, talk_sync's
/// grace talk poll).
#[track_caller]
pub(crate) fn readable_always(addr: usize, len: usize) -> bool {
    readable_with(addr, len, false, std::panic::Location::caller()).unwrap_or(false)
}

/// The run of readable pages `addr` lies in, `[base, end)`: a fresh answer (under [`REGION_TTL`]) or a new question to the
/// OS, budgeted and counted like every other ([`ask_os`]). `Some(None)`: no readable run there; None: the OS may not be
/// asked now, the caller tries again on a later frame. world_mirror.rs (spec 2026-12-08/10, live switch
/// `mirror_cheap_reads`) learns its flag heap from it, once per range and load: its [`readable_now`] before is answered
/// by `mem_ask.rs`, which knows pages and no runs.
#[track_caller]
pub(crate) fn span_now(addr: usize) -> Option<Option<(usize, usize)>> {
    let now = std::time::Instant::now();
    if let Some(span) = REGIONS.try_lock().ok().and_then(|regions| regions.span(addr, now)) {
        REGION_HITS.fetch_add(1, Ordering::Relaxed);
        return Some(Some(span));
    }
    let budgeted = !OS_ASK_EXEMPT.with(std::cell::Cell::get);
    ask_os(addr, budgeted, now, std::panic::Location::caller())
}

/// `budgeted`: the caller is a budgeted one ([`readable`] / [`readable_now`] outside [`Known::check`]); which budgets
/// apply follows the switches (`os_check_budget`: the 0.5 s count; `os_query_budget`: the frame's 2 ms).
fn readable_with(addr: usize, len: usize, budgeted: bool, at: &'static std::panic::Location<'static>) -> Option<bool> {
    if addr < 0x10000 {
        return Some(false);
    }
    let Some(last) = addr.checked_add(len) else { return Some(false) };
    let now = std::time::Instant::now();
    if REGIONS.try_lock().is_ok_and(|regions| regions.holds(addr, last, now)) || crate::mem_ask::resident(addr, len) {
        REGION_HITS.fetch_add(1, Ordering::Relaxed);
        return Some(true);
    }
    ask_os(addr, budgeted, now, at).map(|span| span.is_some_and(|(_, end)| last <= end))
}

/// The slow question, for every caller of this module: the budgets first (None: not now), then the time it took in every
/// sum, and the answer kept in [`REGIONS`]. `Some(None)`: `addr` is not readable. `now`: when the caller began.
fn ask_os(addr: usize, budgeted: bool, now: std::time::Instant, at: &'static std::panic::Location<'static>) -> Option<Option<(usize, usize)>> {
    let count_on = budgeted && crate::solo_rules::live_os_check_budget();
    let frame_on = budgeted && crate::solo_rules::live_os_query_budget();
    let key = frame_key(FRAME_SEQ.load(Ordering::Relaxed), FRAME_TICK_MS.load(Ordering::Relaxed), epoch_ms(now));
    match ask_step(count_on, frame_on, frame_spent(FRAME_SPENT.load(Ordering::Relaxed), key), || claim_os_ask(now)) {
        AskStep::Ask => {}
        step => {
            REGION_SKIPPED.fetch_add(1, Ordering::Relaxed);
            if step == AskStep::SkipFrame {
                FRAME_SKIPS.fetch_add(1, Ordering::Relaxed);
                FRAME_SKIPS_ALL.fetch_add(1, Ordering::Relaxed);
            }
            note_asker(at, None);
            return None;
        }
    }
    let region = query_region(addr);
    let answer = region.as_ref().and_then(readable_span);
    let micros = u32::try_from(now.elapsed().as_micros()).unwrap_or(u32::MAX);
    // Spec 2026-12-07c/11 decision 3: every ask's time counts in its frame (decision callers' too: they are never refused,
    // but a frame they made slow refuses the budgeted callers for its rest).
    let _ = FRAME_SPENT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |p| Some(frame_add(p, key, micros)));
    note_slowest(SlowAsk { us: micros, file: at.file(), line: at.line(), addr, region });
    // Spec 2026-12-07b/04 item 1 (`hook_timing`): the OS's time, already measured here (no extra clock read).
    crate::net_watch::hook_time_us(crate::net_watch::HookSlot::OsAsk, micros);
    note_asker(at, Some(micros));
    if !count_on && !frame_on {
        REGION_UNBUDGETED.fetch_add(1, Ordering::Relaxed);
    }
    let total = REGION_ASK_MICROS.fetch_add(micros, Ordering::Relaxed).saturating_add(micros);
    let asked = REGION_ASKED.fetch_add(1, Ordering::Relaxed) + 1;
    // Evidence for the next log: how often the OS was asked and what it cost (one line per 64 questions, 40 at most).
    if asked.is_multiple_of(64) && take_line(&REGION_NOTES, 40, "door_watch: memory checks") {
        let top = ASKERS.try_lock().map(|t| askers_text(&t.rows)).unwrap_or_default();
        log::info!(
            "door_watch: memory checks so far: {asked} asked of the OS ({} ms in all; {} of them outside the budget), {} answered from the last second's answers, {} skipped over the budget ({} of them by the frame's 2 ms); top askers: {top}",
            total / 1000,
            REGION_UNBUDGETED.load(Ordering::Relaxed),
            REGION_HITS.load(Ordering::Relaxed),
            REGION_SKIPPED.load(Ordering::Relaxed),
            FRAME_SKIPS_ALL.load(Ordering::Relaxed)
        );
    }
    if let Some((base, end)) = answer
        && let Ok(mut regions) = REGIONS.try_lock()
    {
        regions.put(base, end, now);
    }
    Some(answer)
}

/// docs/plans/2026-12-06/13-session-side-fixes.md item 2 (live switch `os_check_budget`): build 21 asked the OS 960
/// times on the guest in 35 minutes, 9.7 ms each on the asking thread (the game thread for the probes). With the switch
/// on the OS is asked at most once per [`OS_ASK_GAP`] (per process) by the budgeted callers.
const OS_ASK_GAP: std::time::Duration = std::time::Duration::from_millis(500);
/// When the OS was last asked by a budgeted caller: microseconds since [`OS_EPOCH`] plus one (0: never).
static LAST_OS_ASK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static OS_EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
/// Asks refused by the budget.
static REGION_SKIPPED: AtomicU32 = AtomicU32::new(0);
/// Asks made outside the budget (`readable_always`, [`Known::check`], or every ask with `os_check_budget` off): the
/// "at most twice a second" of the switch holds for the others only.
static REGION_UNBUDGETED: AtomicU32 = AtomicU32::new(0);

thread_local! {
    /// Set while [`Known::check`] asks: a pointer is asked once per load there, so its asks are never budgeted (a
    /// refusal would be kept for the load).
    static OS_ASK_EXEMPT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether a budgeted ask may go to the OS now (pure): never asked, or the last ask [`OS_ASK_GAP`] or longer ago.
fn os_ask_allowed(last_us: u64, now_us: u64) -> bool {
    last_us == 0 || now_us.saturating_sub(last_us) >= OS_ASK_GAP.as_micros() as u64
}

// ---- docs/plans/2026-12-07c/11-logs-that-last-and-fewer-hitches.md decision 3 (live switch `os_query_budget`) ---------
//
// Live (build 23): single OS asks took 10-35 ms on these PCs (host 01:53:41-42: two asks 32.6 ms of a 49 ms frame;
// guest 02:00:08: three asks 43.4 ms of a 58 ms frame); the 0.5 s count budget cannot help, the cost is per call, and
// most of the time is spent by the decision callers and `Known` (research R1, PORT item 136). Now every ask's time is
// summed per frame (from one frame's start, [`frame_begin`], to the next; review of the spec: a long frame of 280-470 ms
// at a death or a load keeps one budget, and the asks of the modules before door_watch count in their own frame; only
// when no frame has started for [`FRAME_STALE_MS`], per [`FRAME_SLOT_MS`] slot), and
// once a frame has spent [`FRAME_OS_BUDGET_US`] the budgeted callers read "not now" for its rest; the ask that crosses
// the budget still costs its own time. A decision caller is never refused. The load-long region cache was NOT built:
// research R3 found no complete static proof that the game never releases or decommits those regions within a load
// ([`LOAD_CACHE_BUILT`]), so the 1 s answer life ([`REGION_TTL`]) stays and nothing weaker replaces it.

/// The OS time a frame may spend before the budgeted callers wait for the next frame (µs).
const FRAME_OS_BUDGET_US: u32 = 2_000;
/// No frame start for this long: the game's frame loop is not running the feature's tick (a stall of a second or more,
/// longer than any slow frame seen live), frames are counted by time slots so the budgeted callers are not refused for
/// good.
const FRAME_STALE_MS: u64 = 1_000;
/// A frame's length when frames are counted by time (ms).
const FRAME_SLOT_MS: u64 = 33;
/// Whether the load-long region cache was built (research R3: no; PORT item 136).
const LOAD_CACHE_BUILT: bool = false;
/// The frames started ([`frame_begin`], one a frame on the game thread) and when the last one did (ms since
/// [`OS_EPOCH`], plus one).
static FRAME_SEQ: AtomicU32 = AtomicU32::new(0);
static FRAME_TICK_MS: AtomicU64 = AtomicU64::new(0);
/// The frame's OS time: (frame key << 32) | µs.
static FRAME_SPENT: AtomicU64 = AtomicU64::new(0);
/// Budgeted asks refused by the frame budget: since the last slowest-query line, and in all.
static FRAME_SKIPS: AtomicU32 = AtomicU32::new(0);
static FRAME_SKIPS_ALL: AtomicU32 = AtomicU32::new(0);

/// Milliseconds from [`OS_EPOCH`] to `now`.
fn epoch_ms(now: std::time::Instant) -> u64 {
    let epoch = *OS_EPOCH.get_or_init(std::time::Instant::now);
    u64::try_from(now.saturating_duration_since(epoch).as_millis()).unwrap_or(u64::MAX)
}

/// The frame an ask at `now_ms` belongs to (pure): the count of frames started while they start (`tick_ms` is the last
/// start's time plus one, 0 never), else a [`FRAME_SLOT_MS`] slot of the clock (high bit set, so the two never meet).
fn frame_key(seq: u32, tick_ms: u64, now_ms: u64) -> u32 {
    if tick_ms != 0 && now_ms.saturating_sub(tick_ms.saturating_sub(1)) < FRAME_STALE_MS {
        seq & 0x7FFF_FFFF
    } else {
        0x8000_0000 | ((now_ms / FRAME_SLOT_MS) as u32 & 0x7FFF_FFFF)
    }
}

/// The OS time already spent in frame `key` (pure; another frame's sum counts as none).
fn frame_spent(packed: u64, key: u32) -> u32 {
    if (packed >> 32) as u32 == key { packed as u32 } else { 0 }
}

/// The frame sum after an ask of `us` in frame `key` (pure).
fn frame_add(packed: u64, key: u32, us: u32) -> u64 {
    (u64::from(key) << 32) | u64::from(frame_spent(packed, key).saturating_add(us))
}

/// Whether a budgeted ask may go to the OS (pure).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AskStep {
    Ask,
    /// The frame spent its [`FRAME_OS_BUDGET_US`] (`os_query_budget`).
    SkipFrame,
    /// The 0.5 s count budget (`os_check_budget`).
    SkipCount,
}

/// The step of an ask (pure apart from `claim`, the count budget's claim, asked only when it applies and the frame
/// allows). `count_on` / `frame_on` are false for a decision caller: it always asks.
fn ask_step(count_on: bool, frame_on: bool, frame_spent_us: u32, claim: impl FnOnce() -> bool) -> AskStep {
    if frame_on && frame_spent_us >= FRAME_OS_BUDGET_US {
        return AskStep::SkipFrame;
    }
    if count_on && !claim() {
        return AskStep::SkipCount;
    }
    AskStep::Ask
}

/// The slowest OS ask since the last slowest-query line: its time (µs), its caller, the address and the OS's answer.
#[derive(Clone, Copy, Debug)]
struct SlowAsk {
    us: u32,
    file: &'static str,
    line: u32,
    addr: usize,
    region: Option<OsRegion>,
}

static SLOWEST: Mutex<Option<SlowAsk>> = Mutex::new(None);
/// The slowest-query line's period, its last time (ms since [`OS_EPOCH`], plus one) and its session cap.
const SLOWEST_EVERY_MS: u64 = 10_000;
static SLOWEST_AT: AtomicU64 = AtomicU64::new(0);
const SLOWEST_LINES_MAX: u32 = 1500;
static SLOWEST_LINES: AtomicU32 = AtomicU32::new(0);

/// Keeps `ask` when it is the slowest since the last line (try_lock: a busy note drops it).
fn note_slowest(ask: SlowAsk) {
    if let Ok(mut g) = SLOWEST.try_lock()
        && g.is_none_or(|s| ask.us > s.us)
    {
        *g = Some(ask);
    }
}

/// The slowest-query line (pure): None when nothing was asked or skipped.
fn slowest_text(slowest: Option<&SlowAsk>, skipped: u32) -> Option<String> {
    let region = |r: Option<OsRegion>| match r {
        Some(r) => format!("region {:#x} +{:#x} {} {}", r.base, r.size, kind_text(r.kind), state_text(r.state)),
        None => "region unknown: the OS gave no answer".to_string(),
    };
    match slowest {
        Some(s) => {
            let file = s.file.rsplit(['/', '\\']).next().unwrap_or(s.file);
            Some(format!(
                "door_watch: slowest OS query in the last 10 s: {:.1} ms at {file}:{} for {:#x} ({}); {skipped} asks skipped by the frame budget",
                f64::from(s.us) / 1000.0,
                s.line,
                s.addr,
                region(s.region)
            ))
        }
        None if skipped > 0 => {
            Some(format!("door_watch: slowest OS query in the last 10 s: none asked; {skipped} asks skipped by the frame budget"))
        }
        None => None,
    }
}

/// The frames started so far ([`frame_begin`]): talk_sync's per-key idle frames (spec 2026-12-09/09 decision 2).
pub(crate) fn frame_seq() -> u32 {
    FRAME_SEQ.load(Ordering::Relaxed)
}

/// A frame starts (the session-actions feature's frame, before any module tick, whatever the switches): the frame
/// budget's count (no OS call here).
pub(crate) fn frame_begin() {
    let now_ms = epoch_ms(std::time::Instant::now());
    FRAME_SEQ.fetch_add(1, Ordering::Relaxed);
    FRAME_TICK_MS.store(now_ms + 1, Ordering::Relaxed);
}

/// Once a frame on the game thread (door_watch's module tick, whatever the switches): every [`SLOWEST_EVERY_MS`] the
/// slowest-query line (no OS call here).
fn os_frame_tick() {
    let now_ms = epoch_ms(std::time::Instant::now());
    let last = SLOWEST_AT.load(Ordering::Relaxed);
    if last == 0 {
        SLOWEST_AT.store(now_ms + 1, Ordering::Relaxed);
        return;
    }
    if now_ms + 1 < last + SLOWEST_EVERY_MS {
        return;
    }
    let Ok(mut slowest) = SLOWEST.try_lock() else { return };
    SLOWEST_AT.store(now_ms + 1, Ordering::Relaxed);
    let slow = slowest.take();
    drop(slowest);
    let skipped = FRAME_SKIPS.swap(0, Ordering::Relaxed);
    if let Some(line) = slowest_text(slow.as_ref(), skipped)
        && take_line(&SLOWEST_LINES, SLOWEST_LINES_MAX, "door_watch: slowest OS query lines")
    {
        log::info!("{line}");
    }
}

/// The install line of the load-long region cache (pure).
fn load_cache_text(built: bool) -> String {
    if built {
        "door_watch: load-long region cache built".to_string()
    } else {
        format!(
            "door_watch: load-long region cache not built (research R3 found no complete static proof that the game never releases those regions within a load; PORT item 136): OS answers live {} ms",
            REGION_TTL.as_millis()
        )
    }
}

/// Takes the budget's next ask (lock-free; of two threads at once only one wins).
fn claim_os_ask(now: std::time::Instant) -> bool {
    let epoch = *OS_EPOCH.get_or_init(std::time::Instant::now);
    let now_us = u64::try_from(now.saturating_duration_since(epoch).as_micros()).unwrap_or(u64::MAX - 1) + 1;
    let last = LAST_OS_ASK.load(Ordering::Relaxed);
    os_ask_allowed(last, now_us) && LAST_OS_ASK.compare_exchange(last, now_us, Ordering::Relaxed, Ordering::Relaxed).is_ok()
}

/// One caller location's OS asks: (file, line, asks, microseconds, skips).
type Asker = (&'static str, u32, u32, u64, u32);
const ASKER_ROWS: usize = 16;
struct Askers {
    rows: Vec<Asker>,
}
static ASKERS: Mutex<Askers> = Mutex::new(Askers { rows: Vec::new() });

/// Counts an ask (`Some(micros)`) or a skip (None) for its caller location (try_lock: a busy table drops the count).
fn note_asker(at: &'static std::panic::Location<'static>, took: Option<u32>) {
    let Ok(mut t) = ASKERS.try_lock() else { return };
    let (file, line) = (at.file(), at.line());
    let i = match t.rows.iter().position(|r| r.0 == file && r.1 == line) {
        Some(i) => i,
        None if t.rows.len() < ASKER_ROWS => {
            t.rows.push((file, line, 0, 0, 0));
            t.rows.len() - 1
        }
        None => return,
    };
    let row = &mut t.rows[i];
    match took {
        Some(us) => {
            row.2 += 1;
            row.3 += u64::from(us);
        }
        None => row.4 += 1,
    }
}

/// The five callers that cost the most OS time (pure): "file:line N asks M ms (K skipped)", most first.
fn askers_text(rows: &[Asker]) -> String {
    let mut rows: Vec<&Asker> = rows.iter().collect();
    rows.sort_by(|a, b| b.3.cmp(&a.3).then(b.4.cmp(&a.4)));
    let parts: Vec<String> = rows
        .iter()
        .take(5)
        .map(|(file, line, asks, us, skips)| {
            let file = file.rsplit(['/', '\\']).next().unwrap_or(file);
            format!("{file}:{line} {asks} asks {} ms ({skips} skipped)", us / 1000)
        })
        .collect();
    if parts.is_empty() { "none".to_string() } else { parts.join(", ") }
}

/// Whether `len` bytes at `addr` lie in a region the OS reported in the last second or are readable by the cheap question
/// (`mem_ask.rs`, 2 microseconds; never the slow one; a hit counts as one). A probe with a budget of OS questions
/// (wall_watch's walk) asks [`readable`] only when this says no.
pub(crate) fn readable_cached(addr: usize, len: usize) -> bool {
    if addr < 0x10000 {
        return false;
    }
    let Some(last) = addr.checked_add(len) else { return false };
    let now = std::time::Instant::now();
    let hit = REGIONS.try_lock().is_ok_and(|regions| regions.holds(addr, last, now)) || crate::mem_ask::resident(addr, len);
    if hit {
        REGION_HITS.fetch_add(1, Ordering::Relaxed);
    }
    hit
}

/// Pointers already checked in this load, with their answers: a per-frame probe that reads fields of a few long-lived
/// objects (a singleton from the exe, this game's live player and its own sub-objects) asks about each object once,
/// not once a second as [`readable`]'s one-second answers would (each OS question costs 6 to 17 ms in this game). A
/// changed pointer, or a new load, is checked again; a refused pointer stays refused until it changes.
pub(crate) struct Known<const N: usize> {
    load: u32,
    links: [(usize, bool); N],
}

impl<const N: usize> Known<N> {
    pub(crate) const fn new() -> Self {
        Self { load: u32::MAX, links: [(0, false); N] }
    }

    /// Whether `len` bytes at `ptr` (link `i`) can be read in load `load`: the last answer for the same pointer, else
    /// `ask` (pure apart from `ask`).
    pub(crate) fn check(&mut self, i: usize, ptr: usize, len: usize, load: u32, ask: impl FnOnce(usize, usize) -> bool) -> bool {
        if load != self.load {
            self.load = load;
            self.links = [(0, false); N];
        }
        if ptr < 0x10000 {
            return false;
        }
        let Some(link) = self.links.get_mut(i) else { return exempt_ask(ask, ptr, len) };
        if link.0 == ptr {
            return link.1;
        }
        let ok = exempt_ask(ask, ptr, len);
        *link = (ptr, ok);
        ok
    }
}

/// A [`Known`] ask: outside the OS check budget (asked once per pointer per load; build 21 behaviour).
fn exempt_ask(ask: impl FnOnce(usize, usize) -> bool, ptr: usize, len: usize) -> bool {
    let was = OS_ASK_EXEMPT.with(|e| e.replace(true));
    let ok = ask(ptr, len);
    OS_ASK_EXEMPT.with(|e| e.set(was));
    ok
}

/// What one line of a capped kind does (pure): write it, write the one cap line instead (the first line over the cap),
/// or nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CapStep {
    Write,
    Cap,
    Quiet,
}

/// The step for the line that finds `old` lines of its kind written so far (pure).
pub(crate) fn cap_step(old: u32, max: u32) -> CapStep {
    match old.cmp(&max) {
        std::cmp::Ordering::Less => CapStep::Write,
        std::cmp::Ordering::Equal => CapStep::Cap,
        std::cmp::Ordering::Greater => CapStep::Quiet,
    }
}

/// Whether a capped kind may still write a line or its cap line (one load: a hook's cheap gate before any work).
pub(crate) fn cap_open(counter: &AtomicU32, max: u32) -> bool {
    counter.load(Ordering::Relaxed) <= max
}

/// docs/plans/2026-12-07c/11-logs-that-last-and-fewer-hitches.md decision 1 (`log_budgets`): a cap per load. `packed`
/// holds (load << 32) | the lines of that load; a line in another load starts at 0 (pure). Returns the new word and the
/// step ([`cap_step`]'s: the first line over `max` writes the cap line).
pub(crate) fn load_cap_step(packed: u64, load: u32, max: u32) -> (u64, CapStep) {
    let lines = if (packed >> 32) as u32 == load { packed as u32 } else { 0 };
    let step = cap_step(lines, max);
    let next = if step == CapStep::Quiet { lines } else { lines.saturating_add(1) };
    ((u64::from(load) << 32) | u64::from(next), step)
}

/// Whether a per-load capped kind may still write in load `load` (one load: a hook's cheap gate).
pub(crate) fn load_cap_open(counter: &AtomicU64, load: u32, max: u32) -> bool {
    let p = counter.load(Ordering::Relaxed);
    (p >> 32) as u32 != load || (p as u32) <= max
}

/// One line of a kind capped at `max` per load: true to write it. The first line over the cap writes `{what}: {max}
/// lines in load L{load}; nothing more of this kind until the next load` once instead.
pub(crate) fn take_load_line(counter: &AtomicU64, load: u32, max: u32, what: &str) -> bool {
    let mut step = CapStep::Quiet;
    let _ = counter.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |p| {
        let (next, s) = load_cap_step(p, load, max);
        step = s;
        Some(next)
    });
    match step {
        CapStep::Write => true,
        CapStep::Cap => {
            log::info!("{what}: {max} lines in load L{load}; nothing more of this kind until the next load");
            false
        }
        CapStep::Quiet => false,
    }
}

/// One line of a capped kind (at most `max` per session): true to write it. The first line over the cap writes
/// `{what}: line cap reached ({max} lines); nothing more of this kind is logged this session` once instead, so a missing
/// line is never read as a missing event; after that a call costs one load.
pub(crate) fn take_line(counter: &AtomicU32, max: u32, what: &str) -> bool {
    if !cap_open(counter, max) {
        return false;
    }
    match cap_step(counter.fetch_add(1, Ordering::Relaxed), max) {
        CapStep::Write => true,
        CapStep::Cap => {
            log::info!("{what}: line cap reached ({max} lines); nothing more of this kind is logged this session");
            false
        }
        CapStep::Quiet => false,
    }
}

fn code_reads(site: usize, expected: &[u8]) -> bool {
    // The game's bytes, read through every hook and patch this mod placed (spec 07, PORT item 149).
    crate::patch::code_matches(site, expected)
}

/// Whether `len` bytes of the game's code at `site` read `expected` (the probes' hook check).
pub(crate) fn code_matches(site: usize, expected: &[u8]) -> bool {
    code_reads(site, expected)
}

/// Install a log-only `Retn` hook of a probe at a byte-checked function entry: `{probe}: {name} hooked at ..`, or once
/// `{probe}: {name} not hooked (the code differs at ..)` and nothing installed. The body calls the original with the
/// same registers and only reads.
pub(crate) fn install_probe_retn(probe: &str, name: &str, site: usize, prologue: &[u8], body: fn(*mut Registers, usize) -> usize) -> bool {
    if !code_reads(site, prologue) {
        log::warn!("{probe}: {name} not hooked (the code differs at {site:#x})");
        return false;
    }
    // SAFETY: a byte-checked function entry whose stolen bytes hold no relative instruction; the body calls the
    // original with the same registers and only reads.
    match unsafe { crate::hook::place_retn(name, site, body, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("{probe}: {name} hooked at {site:#x}");
            true
        }
        Err(e) => {
            log::warn!("{probe}: hooking {name} failed: {e:?}");
            false
        }
    }
}

/// Install the probe. `door_watch_on`: the live switch `door_watch` at start (off: the region function is not hooked at
/// all, the game's own region test runs untouched; the condition hook only forwards while the switch is off; switched on
/// later, its lines say `unhooked` for the region until a restart).
pub fn install(base: usize, door_watch_on: bool) {
    BASE.store(base, Ordering::Relaxed);
    log::info!("{}", load_cache_text(LOAD_CACHE_BUILT));
    install_region(base, door_watch_on);
    install_probe_retn("door_watch", "the action-button condition", base + TEST_OFFSET, &TEST_PROLOGUE, test_hook);
}

/// The bytes the region hook is installed on: its entry (the bytes the hook library moves), its two callers (they pass
/// the seven arguments the hook forwards) and its two reads of the stack arguments.
fn region_checks() -> [(usize, &'static [u8]); 5] {
    [
        (REGION_OFFSET, &REGION_PROLOGUE),
        (REGION_CALL_A_OFFSET, &REGION_CALL_A_PROLOGUE),
        (REGION_CALL_B_OFFSET, &REGION_CALL_B_PROLOGUE),
        (REGION_READ_DUMMY_OFFSET, &REGION_READ_DUMMY_PROLOGUE),
        (REGION_READ_MARGIN_OFFSET, &REGION_READ_MARGIN_PROLOGUE),
    ]
}

fn install_region(base: usize, on: bool) {
    // Off at start: no byte is read and nothing is hooked.
    let differs = if on { region_checks().into_iter().find(|(offset, bytes)| !code_reads(base + offset, bytes)) } else { None };
    match region_install(on, differs.is_none()) {
        Install::Off => {
            log::info!("door_watch: region hook off (door_watch off at start; the game's own region test runs untouched)");
        }
        Install::Differs => {
            let rva = 0x1_4000_0000 + differs.map_or(0, |(offset, _)| offset);
            log::warn!("door_watch: the region's callers or reads differ at {rva:#x} — not hooked (the game's own region test runs untouched)");
        }
        Install::Hook => {
            let site = base + REGION_OFFSET;
            // SAFETY: a byte-checked function entry whose moved bytes (the 16 checked ones) hold no relative instruction;
            // its two callers and its stack reads were checked too; the body forwards every argument unchanged.
            match unsafe { crate::hook::place_retn("door_watch: REGION_OFFSET", site, region_hook, CallbackOption::None, HookFlags::empty()) } {
                Ok(h) => {
                    std::mem::forget(h);
                    REGION_HOOKED.store(true, Ordering::Relaxed);
                    log::info!(
                        "door_watch: the action-button region hooked at {site:#x} ({} arguments forwarded)",
                        4 + REGION_STACK_SLOTS
                    );
                }
                Err(e) => log::warn!("door_watch: hooking the action-button region failed: {e:?}"),
            }
        }
    }
}

fn call_original(r: &Registers, ori: usize) -> u64 {
    // SAFETY: ilhook's trampoline for a function of register arguments only (the condition test's three).
    let f: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    f(r.rcx, r.rdx, r.r8, r.r9)
}

fn region_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    // Seven arguments `0x140A67800(sys, player, target, abp id, key, dummy-poly offset, margin)`: the last three on the
    // stack at entry +0x28/+0x30/+0x38, forwarded raw (builds 13-21 forwarded the key only: the box fell back to the
    // asset's origin and no 3[24] prompt was ever drawn). Slot 0 is the key.
    let slots = crate::hook::stack_slots::<REGION_STACK_SLOTS>(r.rsp);
    let ret = crate::hook::forward_with_stack(r, ori, &slots);
    if IN_TEST.load(Ordering::Relaxed) {
        REGION.store(if ret as u8 != 0 { 2 } else { 1 }, Ordering::Relaxed);
        REGION_DUMMY.store(slots[1] as u32, Ordering::Relaxed);
        REGION_MARGIN.store(slots[2] as u32, Ordering::Relaxed);
    }
    ret as usize
}

fn test_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    if !crate::solo_rules::live_door_watch() {
        IN_TEST.store(false, Ordering::Relaxed);
        return call_original(r, ori) as usize;
    }
    // Switched on with the region function not hooked (off at start, or its bytes differed): said once; the lines then
    // read `unhooked` for the region.
    if !REGION_HOOKED.load(Ordering::Relaxed) && !UNHOOKED_SAID.swap(true, Ordering::Relaxed) {
        log::info!(
            "door_watch: on, but the action-button region function is not hooked (door_watch was off at start, or its bytes differ: see the start lines); region answers read 'unhooked' until a restart with door_watch on"
        );
    }
    IN_TEST.store(true, Ordering::Relaxed);
    REGION.store(0, Ordering::Relaxed);
    let ret = call_original(r, ori);
    IN_TEST.store(false, Ordering::Relaxed);
    let region = REGION.load(Ordering::Relaxed);
    let _ = catch_unwind(AssertUnwindSafe(|| note(r.rcx as usize, r.r8 as usize, region)));
    ret as usize
}

pub(crate) fn event_of(event: usize) -> Option<(u32, u16)> {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 || event < 0x10000 || peek::<usize>(event) != base + EVENT_VTABLE_OFFSET {
        return None;
    }
    Some((peek::<u32>(event + 0x30), peek::<u16>(event + 0x34)))
}

/// What [`note`] decided to write for one test.
struct Lines {
    /// The epoch that just ended and its summary.
    summary: Option<(u64, String)>,
    edge: Option<Edge>,
    /// The region edge may be written (inside the per-key and session caps).
    region_ok: bool,
    /// The stay that just ended: its length in seconds and whether verdict 1 was seen in it.
    stay: Option<(f32, bool)>,
    new_key: bool,
}

fn note(cond: usize, event: usize, region: u8) {
    if cond < 0x10000 {
        return;
    }
    let (id, slot) = event_of(event).unwrap_or((0, 0));
    let abp = peek::<i32>(cond + 0x28);
    let entity = peek::<i32>(cond + 0x2c);
    let verdict = peek::<u8>(cond + 0x18) & 1;
    let key = (id, slot, abp, entity);
    let (load, epoch) = epoch_now();
    let now = std::time::Instant::now();
    let lines = {
        let Ok(mut seen) = SEEN.try_lock() else { return };
        let seen = seen.get_or_insert_with(Seen::default);
        let summary_text = roll_epoch(seen, epoch);
        let new_key = !seen.keys.contains_key(&key);
        let state = seen.keys.entry(key).or_default();
        let prev = *state;
        let change = edge(prev, region, verdict);
        *state = step(prev, region, verdict, now);
        let mut region_ok = false;
        if change.is_some_and(|c| c.region.is_some()) && state.lines < KEY_LOG_MAX {
            state.lines += 1;
            region_ok = true;
        }
        let stay = match change.and_then(|c| c.region) {
            Some(RegionEdge::Left) => Some((prev.in_since.map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32()), prev.verdict1_in_stay)),
            _ => None,
        };
        Lines { summary: summary_text, edge: change, region_ok, stay, new_key }
    };
    if let Some((old, text)) = lines.summary {
        write_summary(old, &text);
    }
    if let Some(change) = lines.edge {
        let what = format!("event {id} slot {slot} button {abp} entity {entity}");
        if lines.region_ok && take_line(&LOGS, LOG_MAX, "door_watch: region edges") {
            match (change.region, lines.stay) {
                (Some(RegionEdge::Entered), _) => {
                    log::info!("door_watch: L{load} in region: {what}: verdict {verdict} ({})", who_line());
                }
                (Some(RegionEdge::Left), Some((seconds, v1))) => {
                    log::info!(
                        "door_watch: L{load} left region: {what} after {seconds:.1} s; verdict 1 seen {}",
                        if v1 { "yes" } else { "no" }
                    );
                }
                _ => {}
            }
        }
        if let Some((old, new)) = change.verdict
            && take_line(&VERDICT_LOGS, VERDICT_LOG_MAX, "door_watch: verdict changes")
        {
            log::info!("door_watch: L{load} verdict {old}->{new}: {what} (region {})", region_text(region, REGION_HOOKED.load(Ordering::Relaxed)));
        }
        // Once per key and load: the stack arguments the region system was asked with (both expected 0; PORT item 107).
        if change.region == Some(RegionEdge::Entered)
            && cap_open(&FIRST_IN_LOGS, FIRST_IN_LOG_MAX)
            && FIRST_IN.try_lock().is_ok_and(|mut g| first_in_load(g.get_or_insert_with(FirstIn::default), load, key))
            && take_line(&FIRST_IN_LOGS, FIRST_IN_LOG_MAX, "door_watch: first in-region lines")
        {
            let offset = REGION_DUMMY.load(Ordering::Relaxed) as i32;
            let margin = f32::from_bits(REGION_MARGIN.load(Ordering::Relaxed));
            log::info!("door_watch: L{load} first in-region for key {what}: dummy-poly offset {offset}, margin {margin}");
        }
    }
    if lines.new_key && id != 0 {
        dump_event(id, event);
    }
}

/// Summary lines per session (one per epoch in which a door was asked).
const SUMMARY_LOG_MAX: u32 = 300;
static SUMMARY_LOGS: AtomicU32 = AtomicU32::new(0);

fn write_summary(epoch: u64, text: &str) {
    if take_line(&SUMMARY_LOGS, SUMMARY_LOG_MAX, "door_watch: summaries") {
        log::info!("door_watch: L{} summary: {}", epoch >> 32, summary_text(text, REGION_HOOKED.load(Ordering::Relaxed)));
    }
}

/// This moment's load number and epoch (the load and the spectate edges seen so far). An edge is counted by whichever
/// of [`note`] and [`tick`] sees it first.
fn epoch_now() -> (u32, u64) {
    let spectating = crate::boss_rules::spectating().is_some();
    if WAS_SPECTATING.swap(spectating, Ordering::Relaxed) != spectating {
        SPECTATE_EDGES.fetch_add(1, Ordering::Relaxed);
    }
    let load = crate::world_load::seq();
    (load, epoch_of(load, SPECTATE_EDGES.load(Ordering::Relaxed)))
}

/// Move to `epoch` (pure): when it is new, the summary of the epoch that ended (if any key was asked in it) and every
/// key's state cleared; None when the epoch is the same.
fn roll_epoch(seen: &mut Seen, epoch: u64) -> Option<(u64, String)> {
    if seen.epoch == epoch {
        return None;
    }
    let ended = (!seen.keys.is_empty()).then(|| {
        let keys: Vec<(Key, KeyState)> = seen.keys.iter().map(|(k, s)| (*k, *s)).collect();
        (seen.epoch, summary(&keys))
    });
    seen.keys.clear();
    seen.epoch = epoch;
    ended
}

/// Every frame on the game thread (session_actions): an epoch that ended (a load, a spectate edge) is summarised at
/// once, not at the next door test, and a spectate on/off between two tests still starts a new epoch.
pub fn tick() {
    os_frame_tick();
    if !crate::solo_rules::live_door_watch() {
        return;
    }
    let (_, epoch) = epoch_now();
    let ended = {
        let Ok(mut seen) = SEEN.try_lock() else { return };
        let Some(seen) = seen.as_mut() else { return };
        roll_epoch(seen, epoch)
    };
    if let Some((old, text)) = ended {
        write_summary(old, &text);
    }
}

/// Once per event id: its EMEVD instructions (`bank[id]` and up to 16 argument bytes each). Layout (static
/// analysis): `[event+0xA0]+8` = the EMEVD data; `[event+0xA8]` = the event's header (+8 instruction count,
/// +0x10 instruction offset); instruction i at data + `[data+0x28]` + offset + i*0x20 (u32 bank, u32 id, u64
/// argument length, i64 argument offset); raw arguments at data + `[data+0x78]` + offset. A common function's
/// parameters (X0_4 ...) are substituted elsewhere, so its raw arguments show the parameter slots' zeros.
/// Instructions read per event by [`instruction_ids`] (the longest common scripts are a few hundred).
const IDS_MAX: usize = 2048;
/// The most argument words one instruction can hold (the start of a common event carries its parameters; the longest is 72).
const ARG_WORDS_MAX: usize = 256;

/// The (bank, index) of every instruction of a running event (`CSEmkEventIns`), in order: the same reads as
/// [`dump_event`] without the arguments. None when any part is unreadable (the caller then decides nothing).
pub(crate) fn instruction_ids(event: usize) -> Option<Vec<(u32, u32)>> {
    if !readable_always(event + 0xa0, 0x10) {
        return None;
    }
    let ctx = peek::<usize>(event + 0xa0);
    let header = peek::<usize>(event + 0xa8);
    if !readable_always(ctx + 8, 8) || !readable_always(header, 0x18) {
        return None;
    }
    let data = peek::<usize>(ctx + 8);
    if !readable_always(data, 0x80) {
        return None;
    }
    let count = peek::<u64>(header + 8) as usize;
    if count == 0 || count > IDS_MAX {
        return None;
    }
    let first = data + peek::<u64>(data + 0x28) as usize + peek::<u64>(header + 0x10) as usize;
    if !readable_always(first, count * 0x20) {
        return None;
    }
    Some((0..count).map(|i| (peek::<u32>(first + i * 0x20), peek::<u32>(first + i * 0x20 + 4))).collect())
}

/// The instructions of a running event with their first four argument words, when it has at most `max` of them
/// (`Some(None)`: a longer script). None when any part is unreadable. The parameters of a caller are not filled in: such a
/// word reads as the script holds it.
pub(crate) fn short_script(event: usize, max: usize) -> Option<Option<Vec<unseamless_core::temp_flags::Ins>>> {
    script_list(event, max, 4)
}

/// Every instruction of a running event with all its argument words, and which argument bytes its caller's parameters
/// overwrite. None when any part is unreadable or out of range.
pub(crate) fn whole_script(event: usize) -> Option<(Vec<unseamless_core::temp_flags::Ins>, Vec<unseamless_core::fog_rules::ParamEntry>)> {
    let list = script_list(event, IDS_MAX, usize::MAX)??;
    Some((list, param_entries(event)?))
}

/// The entries of a running event's parameter table (static, 2.7.2.0, PORT item 127): the event's script state at `+0xA0`
/// (`[+0xA0]` the script holder, its `+8` the script data; `[+0xA8]` the event header); the header's `+0x18` entry count and
/// `+0x20` offset into the data's parameter table (`[data+0x58]`, 0x20 bytes an entry, `0x140CE3A50`). None when any part is
/// unreadable or out of range (the longest table of the game's scripts has 395).
pub(crate) fn param_entries(event: usize) -> Option<Vec<unseamless_core::fog_rules::ParamEntry>> {
    if !readable_always(event + 0xa0, 0x10) {
        return None;
    }
    let (holder, header) = (peek::<usize>(event + 0xa0), peek::<usize>(event + 0xa8));
    if !readable_always(holder + 8, 8) || !readable_always(header, 0x28) {
        return None;
    }
    let data = peek::<usize>(holder + 8);
    let count = peek::<u32>(header + 0x18) as usize;
    if count == 0 {
        return Some(Vec::new());
    }
    if count > 1024 || !readable_always(data, 0x80) {
        return None;
    }
    let table = data.wrapping_add(peek::<u64>(data + 0x58) as usize).wrapping_add(peek::<u64>(header + 0x20) as usize);
    if !readable_always(table, count * 0x20) {
        return None;
    }
    let entry = |at: usize| unseamless_core::fog_rules::ParamEntry {
        instruction: peek::<u32>(at),
        target: peek::<u64>(at + 8),
        source: peek::<u64>(at + 0x10),
        count: peek::<u32>(at + 0x18),
    };
    Some((0..count).map(|k| entry(table + k * 0x20)).collect())
}

/// The instructions of a running event with their first `most` argument words (see [`short_script`]).
fn script_list(event: usize, max: usize, most: usize) -> Option<Option<Vec<unseamless_core::temp_flags::Ins>>> {
    if !readable_always(event + 0xa0, 0x10) {
        return None;
    }
    let (ctx, header) = (peek::<usize>(event + 0xa0), peek::<usize>(event + 0xa8));
    if !readable_always(ctx + 8, 8) || !readable_always(header, 0x18) {
        return None;
    }
    let data = peek::<usize>(ctx + 8);
    let count = peek::<u64>(header + 8) as usize;
    if count > max {
        return Some(None);
    }
    if !readable_always(data, 0x80) {
        return None;
    }
    let first = data + peek::<u64>(data + 0x28) as usize + peek::<u64>(header + 0x10) as usize;
    let args = data + peek::<u64>(data + 0x78) as usize;
    if count > 0 && !readable_always(first, count * 0x20) {
        return None;
    }
    // Each instruction's argument words: where, and how many. An argument block is a few dozen bytes; one that says more is
    // not a script.
    let spans: Vec<(usize, usize)> = (0..count)
        .map(|i| {
            let ins = first + i * 0x20;
            let (len, off) = (peek::<u64>(ins + 8) as usize, peek::<i64>(ins + 0x10));
            if off < 0 { (args, 0) } else { (args.wrapping_add(off as usize), (len / 4).min(most)) }
        })
        .collect();
    if spans.iter().any(|(_, words)| *words > ARG_WORDS_MAX) {
        return None;
    }
    let held: Vec<(usize, usize)> = spans.iter().filter(|(_, words)| *words > 0).map(|(at, words)| (*at, words * 4)).collect();
    let all = argument_span(&held).is_some_and(|(low, high)| readable_always(low, high - low));
    if !all && !held.iter().all(|(at, len)| readable_always(*at, *len)) {
        return None;
    }
    let ins = |(i, (at, words)): (usize, &(usize, usize))| {
        let ins = first + i * 0x20;
        (peek::<u32>(ins), peek::<u32>(ins + 4), (0..*words).map(|w| peek::<u32>(at + w * 4)).collect())
    };
    Some(Some(spans.iter().enumerate().map(ins).collect()))
}

/// The index of the instruction a running event is executing: `[event+0xD0]` points at it (the 1003 bank handler
/// `0x14056F3A7` / `0x14057021E`: r15 = r8 = the event, `[r8+0xD0]` the instruction, `[r8+0xD8]` its arguments).
/// Reliable inside an instruction's own handler (the 1003 "now" tests); None when unreadable or out of range.
pub(crate) fn current_index(event: usize) -> Option<usize> {
    if !readable_always(event + 0xa0, 0x38) {
        return None;
    }
    let ctx = peek::<usize>(event + 0xa0);
    let header = peek::<usize>(event + 0xa8);
    if !readable_always(ctx + 8, 8) || !readable_always(header, 0x18) {
        return None;
    }
    let data = peek::<usize>(ctx + 8);
    if !readable_always(data, 0x80) {
        return None;
    }
    let count = peek::<u64>(header + 8) as usize;
    let first = data + peek::<u64>(data + 0x28) as usize + peek::<u64>(header + 0x10) as usize;
    let now = peek::<usize>(event + 0xd0);
    if now < first || !(now - first).is_multiple_of(0x20) {
        return None;
    }
    let index = (now - first) / 0x20;
    (index < count).then_some(index)
}

/// Whether an event id is a map's start-up script (event 0 or 50 of every map).
fn startup_script(id: u32) -> bool {
    id == 0 || id == 50
}

/// The dump key and instruction limit of an event (pure). With live switch `script_watch` a map's start-up scripts
/// (ids 0 and 50, a different script in every map block) are keyed by (id, block) and dumped up to
/// [`STARTUP_DUMP_INSTRUCTIONS`]; every other script (a shared common script id >= 90000000 included) is dumped once
/// per id, up to [`DUMP_INSTRUCTIONS`], as in build 19. Switch off: build 19's rule for every id. `story` (a watched story
/// rest event with live switch `melina_watch`, docs/plans/2026-12-05b/05-melina-torrent-probes.md): once per id, up to
/// [`STORY_DUMP_INSTRUCTIONS`].
fn dump_key(id: u32, block: u32, script_watch: bool, story: bool) -> ((u32, u32), usize) {
    if story {
        ((id, 0), STORY_DUMP_INSTRUCTIONS)
    } else if script_watch && startup_script(id) {
        ((id, block), STARTUP_DUMP_INSTRUCTIONS)
    } else {
        ((id, 0), DUMP_INSTRUCTIONS)
    }
}

/// The one range that holds every instruction's shown argument bytes, `[low, high)`, when it is small enough to check
/// with one memory question (pure). `None`: no argument bytes, or a spread over 64 KiB (each is then checked alone).
fn argument_span(spans: &[(usize, usize)]) -> Option<(usize, usize)> {
    let low = spans.iter().map(|s| s.0).min()?;
    let high = spans.iter().map(|s| s.0.saturating_add(s.1)).max()?;
    (high > low && high - low <= 0x10000).then_some((low, high))
}

/// Whether a script dump keyed `key` is written (pure apart from `cap_said`): a key already dumped writes nothing; a new
/// key past `max` dumped keys writes the one cap line (the set is shared by script_watch's start-up dumps and every
/// map-owner, character-type and multiplay-state asker), then nothing.
fn dump_admit(set: &mut HashSet<(u32, u32)>, key: (u32, u32), max: usize, cap_said: &AtomicBool) -> CapStep {
    if set.contains(&key) {
        return CapStep::Quiet;
    }
    if set.len() >= max {
        return if cap_said.swap(true, Ordering::Relaxed) { CapStep::Quiet } else { CapStep::Cap };
    }
    set.insert(key);
    CapStep::Write
}

/// Whether an instruction is an event-flag test of a world flag (pure): 3[0] IfEventFlag, 1003[1] SkipIfEventFlag or
/// 1003[2] EndIfEventFlag (each holds the flag id at argument +4) reading 200, 201 or 202.
fn world_flag_test(bank: u32, op: u32, flag: u32) -> bool {
    matches!((bank, op), (3, 0) | (1003, 1) | (1003, 2)) && WORLD_FLAGS.contains(&flag)
}

/// Whether an event id is named for its world-flag tests now (pure apart from the set): once per id.
fn first_flag_naming(set: &mut HashSet<u32>, id: u32) -> bool {
    set.insert(id)
}

pub(crate) fn dump_event(id: u32, event: usize) {
    let block = peek::<u32>(event + 0x7c);
    let story = crate::solo_rules::live_melina_watch() && crate::solo_rules::story_rest_event(id);
    let (key, limit) = dump_key(id, block, crate::solo_rules::live_script_watch(), story);
    {
        let Ok(mut done) = DUMPED.try_lock() else { return };
        match dump_admit(done.get_or_insert_with(HashSet::new), key, DUMP_MAX, &DUMP_CAP_SAID) {
            CapStep::Write => {}
            CapStep::Cap => {
                log::info!(
                    "door_watch: script dumps: line cap reached ({DUMP_MAX} events and blocks); nothing more of this kind is logged this session"
                );
                return;
            }
            CapStep::Quiet => return,
        }
    }
    if !readable_always(event + 0xa0, 0x10) {
        return;
    }
    let ctx = peek::<usize>(event + 0xa0);
    let header = peek::<usize>(event + 0xa8);
    if !readable_always(ctx + 8, 8) || !readable_always(header, 0x18) {
        return;
    }
    let data = peek::<usize>(ctx + 8);
    if !readable_always(data, 0x80) {
        return;
    }
    let total = peek::<u64>(header + 8) as usize;
    let count = total.min(limit);
    let first = data + peek::<u64>(data + 0x28) as usize + peek::<u64>(header + 0x10) as usize;
    let args = data + peek::<u64>(data + 0x78) as usize;
    if !readable_always(first, count * 0x20) {
        return;
    }
    // Each instruction's (argument address, shown length); the arguments are checked as one range where they can be
    // (one memory question per dump, not one per instruction).
    let spans: Vec<(usize, usize)> = (0..count)
        .filter_map(|i| {
            let ins = first + i * 0x20;
            let (len, off) = (peek::<u64>(ins + 8) as usize, peek::<i64>(ins + 0x10));
            let shown = len.min(16);
            (off >= 0 && shown > 0).then(|| (args.wrapping_add(off as usize), shown))
        })
        .collect();
    let all_readable = argument_span(&spans).is_some_and(|(low, high)| readable_always(low, high - low));
    let flag_tests = crate::solo_rules::live_script_watch() && cap_open(&FLAG_TEST_LOGS, FLAG_TEST_LOG_MAX);
    let mut world_tests = Vec::new();
    let mut lines = Vec::new();
    for i in 0..count {
        let ins = first + i * 0x20;
        let (bank, op) = (peek::<u32>(ins), peek::<u32>(ins + 4));
        let (len, off) = (peek::<u64>(ins + 8) as usize, peek::<i64>(ins + 0x10));
        let at = args.wrapping_add(off as usize);
        let shown = len.min(16);
        let args_readable = off >= 0 && shown > 0 && (all_readable || readable_always(at, shown));
        let bytes = if args_readable {
            (0..shown).map(|k| format!("{:02x}", peek::<u8>(at + k))).collect::<Vec<_>>().join("")
        } else {
            String::new()
        };
        // The flag id at +4 lies inside the shown bytes (at least 8 of them).
        if flag_tests && args_readable && shown >= 8 {
            let flag = peek::<u32>(at + 4);
            if world_flag_test(bank, op, flag) {
                world_tests.push((flag, bank, op, i));
            }
        }
        lines.push(format!("{bank}[{op}]({bytes})"));
    }
    if !world_tests.is_empty() && FLAG_TESTED.try_lock().is_ok_and(|mut set| first_flag_naming(set.get_or_insert_with(HashSet::new), id)) {
        for (flag, bank, op, i) in world_tests {
            if take_line(&FLAG_TEST_LOGS, FLAG_TEST_LOG_MAX, "door_watch: world-flag tests") {
                log::info!("door_watch: event {id} tests flag {flag} (instruction {bank}[{op}], #{i})");
            }
        }
    }
    if limit == STARTUP_DUMP_INSTRUCTIONS {
        log::info!(
            "door_watch: event {id} dump for map block {block:#x} (L{}): {count} of {total} instructions",
            crate::world_load::seq()
        );
    }
    if limit == STORY_DUMP_INSTRUCTIONS {
        log::info!("door_watch: event {id} dumped to its end (L{}): {count} of {total} instructions", crate::world_load::seq());
    }
    for (k, chunk) in lines.chunks(16).enumerate() {
        log::info!("door_watch: event {id} instructions {}-: {}", k * 16, chunk.join(" "));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn empty() -> Regions {
        Regions { slots: [None; REGION_SLOTS], next: 0 }
    }

    /// The question for a run's ends is counted and timed like every other one (it was asked past both once), and
    /// waits when the frame's budget is spent.
    #[test]
    fn the_question_for_a_run_is_counted_and_budgeted() {
        let mut regions = empty();
        let now = std::time::Instant::now();
        regions.put(0x10_0000, 0x20_0000, now);
        assert_eq!(regions.span(0x1f_ffff, now), Some((0x10_0000, 0x20_0000)));
        assert_eq!((regions.span(0x20_0000, now), regions.span(0x10_0000, now + REGION_TTL)), (None, None));

        // A page run of its own, so no other test's answer holds it.
        let own = vec![1u8; 4 << 20];
        let at = own.as_ptr() as usize + (2 << 20);
        let here = std::panic::Location::caller();
        let asked = REGION_ASKED.load(Ordering::Relaxed);
        let (base, end) = ask_os(at, false, std::time::Instant::now(), here).unwrap().unwrap();
        assert!(base <= at && at < end);
        assert!(REGION_ASKED.load(Ordering::Relaxed) > asked);
        assert_eq!(ask_os(0x10, false, std::time::Instant::now(), here), Some(None), "not readable is an answer");
        assert_eq!(ask_step(false, true, FRAME_OS_BUDGET_US, || true), AskStep::SkipFrame);
    }

    #[test]
    fn an_address_inside_a_fresh_region_asks_nobody() {
        let now = Instant::now();
        let mut regions = empty();
        regions.put(0x10_0000, 0x20_0000, now);
        assert!(regions.holds(0x10_0000, 0x10_0020, now));
        assert!(regions.holds(0x1f_ffe0, 0x20_0000, now + Duration::from_millis(999)));
        // Past the end, below the start, or after the answer ran out: the OS is asked again.
        assert!(!regions.holds(0x1f_ffe0, 0x20_0001, now));
        assert!(!regions.holds(0x0f_fff0, 0x10_0010, now));
        assert!(!regions.holds(0x10_0000, 0x10_0020, now + REGION_TTL));
        // Nothing kept: nothing is taken on trust.
        assert!(!empty().holds(0x10_0000, 0x10_0020, now));
    }

    #[test]
    fn two_answers_with_one_end_are_one_region_from_the_lower_start() {
        let now = Instant::now();
        let mut regions = empty();
        regions.put(0x15_0000, 0x20_0000, now);
        regions.put(0x10_0000, 0x20_0000, now + Duration::from_millis(10));
        assert_eq!(regions.slots.iter().flatten().count(), 1);
        assert!(regions.holds(0x10_0000, 0x10_0020, now + Duration::from_millis(20)));
        // A higher start does not shrink a fresh region.
        regions.put(0x18_0000, 0x20_0000, now + Duration::from_millis(30));
        assert!(regions.holds(0x10_0000, 0x10_0020, now + Duration::from_millis(40)));
        // An answer that ran out is replaced by what the OS says now, not stretched.
        let later = now + Duration::from_secs(5);
        regions.put(0x18_0000, 0x20_0000, later);
        assert!(!regions.holds(0x10_0000, 0x10_0020, later));
        assert!(regions.holds(0x18_0000, 0x18_0020, later));
    }

    #[test]
    fn the_oldest_region_makes_room_for_a_new_one() {
        let now = Instant::now();
        let mut regions = empty();
        for i in 0..=REGION_SLOTS {
            regions.put(0x100_0000 * (i + 1), 0x100_0000 * (i + 1) + 0x1000, now);
        }
        assert_eq!(regions.slots.iter().flatten().count(), REGION_SLOTS);
        assert!(!regions.holds(0x100_0000, 0x100_0010, now));
        assert!(regions.holds(0x100_0000 * (REGION_SLOTS + 1), 0x100_0000 * (REGION_SLOTS + 1) + 0x10, now));
    }

    /// Region 0 ("not reached") and 1 ("not in it") are one state: flipping between them is no change (build 19 spent
    /// every key's 8 lines on that flip).
    #[test]
    fn a_flip_between_not_reached_and_not_in_it_is_no_change() {
        let now = Instant::now();
        let mut s = KeyState::default();
        for i in 0..100 {
            let region = (i % 2) as u8;
            assert_eq!(edge(s, region, 0), None, "flip {i}");
            s = step(s, region, 0, now);
        }
        assert_eq!(s.asked, 100);
        assert_eq!(s.reached, 50);
        assert_eq!(s.lines, 0);
        assert!(!s.in_region);
    }

    /// Entering the region is an edge whatever came before it (a key that flipped all session long still logs the
    /// guest walking in), and leaving it is one too.
    #[test]
    fn entering_the_region_is_logged_even_after_the_cap() {
        let now = Instant::now();
        let mut s = KeyState::default();
        for i in 0..1000 {
            s = step(s, (i % 2) as u8, 0, now);
        }
        assert_eq!(edge(s, 2, 0), Some(Edge { region: Some(RegionEdge::Entered), verdict: None }));
        s = step(s, 2, 0, now);
        assert!(s.in_region && s.in_since.is_some());
        assert_eq!(edge(s, 2, 0), None);
        s = step(s, 2, 1, now + Duration::from_millis(500));
        assert!(s.verdict1_in_stay);
        assert_eq!(edge(s, 1, 1), Some(Edge { region: Some(RegionEdge::Left), verdict: None }));
    }

    /// A verdict change is an edge in or out of the region, together with a region edge when both change.
    #[test]
    fn a_verdict_change_is_always_logged() {
        let now = Instant::now();
        let s = KeyState::default();
        assert_eq!(edge(s, 0, 1), Some(Edge { region: None, verdict: Some((0, 1)) }));
        assert_eq!(edge(s, 2, 1), Some(Edge { region: Some(RegionEdge::Entered), verdict: Some((0, 1)) }));
        let s = step(s, 2, 1, now);
        assert_eq!(s.verdict1_frames, 1);
        assert_eq!(edge(s, 2, 0), Some(Edge { region: None, verdict: Some((1, 0)) }));
    }

    /// A new load (or a spectate edge) is a new epoch, and the summary lists the keys never reached first.
    #[test]
    fn a_new_load_starts_the_counts_over() {
        assert_ne!(epoch_of(4, 0), epoch_of(5, 0));
        assert_ne!(epoch_of(4, 0), epoch_of(4, 1));
        assert_eq!(epoch_of(4, 1) >> 32, 4);
        let now = Instant::now();
        let reached = step(step(KeyState::default(), 2, 1, now), 1, 0, now);
        let never = step(KeyState::default(), 0, 0, now);
        let line = summary(&[((18000050, 0, 9000, 18001542), reached), ((18000540, 1, 9000, 18001540), never)]);
        assert_eq!(
            line,
            "2 keys asked; 18000540/18001540: asked 1 reached 0 in 0 v1 0; 18000050/18001542: asked 2 reached 2 in 1 v1 1"
        );
        assert_eq!(summary(&[]), "0 keys asked; ");
    }

    /// A map's start-up scripts are dumped once per map block with the switch on; everything else once per id.
    /// The world flags 200/201/202 are named for the three event-flag tests only, once per event id
    /// (docs/plans/2026-12-05b/02-guest-door-prompts.md).
    #[test]
    fn a_world_flag_test_is_named_once_per_event() {
        assert!(world_flag_test(3, 0, 201));
        assert!(world_flag_test(1003, 1, 200));
        assert!(world_flag_test(1003, 2, 202));
        assert!(!world_flag_test(3, 0, 203));
        assert!(!world_flag_test(3, 0, 6001));
        assert!(!world_flag_test(2003, 66, 201));
        assert!(!world_flag_test(1003, 3, 201));
        let mut set = HashSet::new();
        assert!(first_flag_naming(&mut set, 710));
        assert!(!first_flag_naming(&mut set, 710));
        assert!(first_flag_naming(&mut set, 950));
    }

    #[test]
    fn a_start_up_script_is_dumped_once_per_block() {
        assert_eq!(dump_key(0, 0x1200_0000, true, false), ((0, 0x1200_0000), STARTUP_DUMP_INSTRUCTIONS));
        assert_eq!(dump_key(50, 0x0A01_0000, true, false), ((50, 0x0A01_0000), STARTUP_DUMP_INSTRUCTIONS));
        assert_ne!(dump_key(0, 0x1200_0000, true, false).0, dump_key(0, 0x0A01_0000, true, false).0);
        // A shared common script and an ordinary map script: once per id, the old length.
        assert_eq!(dump_key(90005620, 0x1200_0000, true, false), ((90005620, 0), DUMP_INSTRUCTIONS));
        assert_eq!(dump_key(18000050, 0x1200_0000, true, false), ((18000050, 0), DUMP_INSTRUCTIONS));
        // Switch off: build 19's rule.
        assert_eq!(dump_key(0, 0x1200_0000, false, false), ((0, 0), DUMP_INSTRUCTIONS));
    }

    /// Event 950 (melina_watch) is dumped once, to its end; with the switch off it keeps build 20's 80 instructions.
    #[test]
    fn a_story_rest_event_is_dumped_to_its_end() {
        assert_eq!(dump_key(950, 0xFFFF_FFFF, true, true), ((950, 0), STORY_DUMP_INSTRUCTIONS));
        assert_eq!(dump_key(950, 0xFFFF_FFFF, false, true), ((950, 0), STORY_DUMP_INSTRUCTIONS));
        assert_eq!(dump_key(950, 0xFFFF_FFFF, true, false), ((950, 0), DUMP_INSTRUCTIONS));
        assert_ne!(STORY_DUMP_INSTRUCTIONS, STARTUP_DUMP_INSTRUCTIONS, "the dump's header line tells the two apart");
    }

    /// The arguments of a dump are checked as one range when they lie close together.
    #[test]
    fn the_arguments_are_one_range_when_close() {
        assert_eq!(argument_span(&[]), None);
        assert_eq!(argument_span(&[(0x1000, 8), (0x1100, 16), (0x1010, 4)]), Some((0x1000, 0x1110)));
        assert_eq!(argument_span(&[(0x1000, 8), (0x10_0000, 8)]), None);
    }

    /// A capped kind writes `max` lines, then its one cap line, then nothing (the cap line can be written: the gate stays
    /// open until it is).
    #[test]
    fn a_capped_kind_says_its_cap_once() {
        assert_eq!(cap_step(0, 3), CapStep::Write);
        assert_eq!(cap_step(2, 3), CapStep::Write);
        assert_eq!(cap_step(3, 3), CapStep::Cap);
        assert_eq!(cap_step(4, 3), CapStep::Quiet);
        let counter = AtomicU32::new(0);
        let written: Vec<bool> = (0..6).map(|_| take_line(&counter, 3, "test")).collect();
        assert_eq!(written, [true, true, true, false, false, false]);
        // The gate let exactly one call past the cap (the cap line), then closed: the counter stops moving.
        assert_eq!(counter.load(Ordering::Relaxed), 4);
        assert!(!cap_open(&counter, 3));
        let gate = AtomicU32::new(3);
        assert!(cap_open(&gate, 3), "the call that writes the cap line still passes the gate");
    }

    /// The shared script-dump set says its cap once: new keys up to `max`, then one cap line for the first new key past
    /// it, then nothing; a key already dumped never writes a cap line.
    #[test]
    fn the_script_dump_cap_is_said_once() {
        let mut set = HashSet::new();
        let said = AtomicBool::new(false);
        assert_eq!(dump_admit(&mut set, (1, 0x10), 2, &said), CapStep::Write);
        assert_eq!(dump_admit(&mut set, (1, 0x10), 2, &said), CapStep::Quiet, "already dumped");
        assert_eq!(dump_admit(&mut set, (1, 0x20), 2, &said), CapStep::Write, "the same event in another block");
        assert_eq!(dump_admit(&mut set, (1, 0x20), 2, &said), CapStep::Quiet, "already dumped, at the cap: no cap line");
        assert_eq!(dump_admit(&mut set, (2, 0x10), 2, &said), CapStep::Cap);
        assert_eq!(dump_admit(&mut set, (3, 0x10), 2, &said), CapStep::Quiet);
        assert_eq!(set.len(), 2);
    }

    /// A known pointer is asked about once per load; a changed pointer or a new load asks again; a refusal is kept.
    #[test]
    fn a_known_pointer_asks_once_per_load() {
        let mut known = Known::<2>::new();
        let mut asked = 0;
        for _ in 0..5 {
            assert!(known.check(0, 0x7000_0000, 8, 1, |_, _| {
                asked += 1;
                true
            }));
        }
        assert_eq!(asked, 1);
        // Another pointer on the same link, and a new load: asked again.
        assert!(known.check(0, 0x7000_1000, 8, 1, |_, _| true));
        assert!(!known.check(0, 0x7000_1000, 8, 2, |_, _| false));
        // The refusal is kept for the same pointer (no question per frame for a bad one).
        assert!(!known.check(0, 0x7000_1000, 8, 2, |_, _| panic!("asked again")));
        // A null pointer never asks; a link out of range always asks.
        assert!(!known.check(1, 0, 8, 2, |_, _| panic!("asked about null")));
        assert!(known.check(7, 0x7000_2000, 8, 2, |_, _| true));
    }

    /// An epoch that ends writes its summary once and clears the keys; the same epoch again writes nothing.
    #[test]
    fn an_ended_epoch_is_summarised_once() {
        let now = Instant::now();
        let mut seen = Seen { epoch: epoch_of(3, 0), keys: HashMap::new() };
        assert_eq!(roll_epoch(&mut seen, epoch_of(3, 0)), None);
        seen.keys.insert((18000050, 0, 9000, 18001542), step(KeyState::default(), 0, 0, now));
        let (old, text) = roll_epoch(&mut seen, epoch_of(3, 1)).expect("a summary");
        assert_eq!(old >> 32, 3);
        assert_eq!(text, "1 keys asked; 18000050/18001542: asked 1 reached 0 in 0 v1 0");
        assert!(seen.keys.is_empty());
        // Nothing asked in the new epoch: its end writes nothing.
        assert_eq!(roll_epoch(&mut seen, epoch_of(4, 1)), None);
        assert_eq!(seen.epoch, epoch_of(4, 1));
    }

    /// The region hook is installed only with `door_watch` on at start and every byte check passed; off at start nothing
    /// is checked or hooked whatever the bytes say.
    #[test]
    fn the_region_hook_installs_only_with_the_switch_on() {
        assert_eq!(region_install(true, true), Install::Hook);
        assert_eq!(region_install(true, false), Install::Differs);
        assert_eq!(region_install(false, true), Install::Off);
        assert_eq!(region_install(false, false), Install::Off);
        // The checks cover the entry the hook library moves, both callers and both stack reads, each at its own site.
        let checks = region_checks();
        assert_eq!(checks[0], (REGION_OFFSET, &REGION_PROLOGUE[..]));
        let sites: HashSet<usize> = checks.iter().map(|(offset, _)| *offset).collect();
        assert_eq!(sites.len(), checks.len());
        // Each caller's run ends with its call of the region function (E8 rel32 to 0x140A67800).
        for (offset, bytes) in &checks[1..3] {
            let call = offset + bytes.len() - 5;
            assert_eq!(bytes[bytes.len() - 5], 0xE8);
            let rel = i32::from_le_bytes(bytes[bytes.len() - 4..].try_into().expect("4 bytes"));
            assert_eq!((call + 5).wrapping_add_signed(rel as isize), REGION_OFFSET);
        }
        assert_eq!(REGION_STACK_SLOTS, 3, "key, dummy-poly offset, margin");
    }

    /// Without the region hook (off at start, or its bytes differed) the condition hook sees no region answer: the verdict
    /// and summary lines say `unhooked` / "not measured" instead of reading as "not reached".
    #[test]
    fn an_unhooked_region_is_named_not_read_as_not_reached() {
        assert_eq!(region_text(0, true), "0");
        assert_eq!(region_text(2, true), "2");
        assert_eq!(region_text(0, false), "unhooked");
        let text = "1 keys asked; 9005800/10001850: asked 6 reached 0 in 0 v1 0";
        assert_eq!(summary_text(text, true), text);
        assert_eq!(
            summary_text(text, false),
            "1 keys asked; 9005800/10001850: asked 6 reached 0 in 0 v1 0 (region function not hooked: reached and in not measured)"
        );
    }

    /// The first in-region line is written once per key and load; a new load writes it again.
    #[test]
    fn the_first_in_region_line_is_once_per_key_and_load() {
        let mut seen = FirstIn::default();
        let fog = (10000851, 0, 10000, 10001850);
        let seal = (10000852, 1, 9000, 10001851);
        assert!(first_in_load(&mut seen, 4, fog));
        assert!(!first_in_load(&mut seen, 4, fog));
        assert!(first_in_load(&mut seen, 4, seal));
        assert!(first_in_load(&mut seen, 5, fog), "a new load");
        assert!(!first_in_load(&mut seen, 5, fog));
    }

    /// docs/plans/2026-12-06/13-session-side-fixes.md item 2: one OS question per 0.5 s; an ask over the budget is
    /// "not known now" (None), never "not readable".
    #[test]
    fn an_ask_over_budget_is_unknown_not_false() {
        assert!(os_ask_allowed(0, 1), "never asked");
        assert!(!os_ask_allowed(1_000_000, 1_200_000));
        assert!(!os_ask_allowed(1_000_000, 1_499_999));
        assert!(os_ask_allowed(1_000_000, 1_500_000));
        assert!(!os_ask_allowed(2_000_000, 1_000_000), "a clock that went back asks nothing");
        // Through the real check: a budgeted ask right after an ask is None, a cached or a low address still answers.
        let block = vec![7u8; 4096];
        let at = block.as_ptr() as usize;
        let here = std::panic::Location::caller();
        let _ = claim_os_ask(std::time::Instant::now());
        assert_eq!(readable_with(0x7fff_fff0_0000, 8, true, here), None, "not cached, over the budget");
        assert_eq!(readable_with(0x1000, 8, true, here), Some(false));
        assert!(readable_always(at, 16));
        assert_eq!(readable_with(at, 16, true, here), Some(true), "the kept region answers without the OS");
        let text = askers_text(&[("src/a.rs", 3, 2, 12_000, 1), ("src\\b.rs", 9, 1, 30_000, 0)]);
        assert_eq!(text, "b.rs:9 1 asks 30 ms (0 skipped), a.rs:3 2 asks 12 ms (1 skipped)");
    }

    /// A [`Known`] pointer is asked outside the budget (once per load), so a refusal it keeps is a real one.
    #[test]
    fn known_asks_are_never_budgeted() {
        let mut known = Known::<1>::new();
        assert!(known.check(0, 0x7000_0000, 8, 1, |_, _| OS_ASK_EXEMPT.with(std::cell::Cell::get)));
        assert!(!OS_ASK_EXEMPT.with(std::cell::Cell::get), "the exemption ends with the ask");
        assert!(known.check(5, 0x7000_0000, 8, 1, |_, _| OS_ASK_EXEMPT.with(std::cell::Cell::get)));
    }

    #[test]
    fn the_real_check_answers_for_our_own_memory_and_refuses_a_wild_address() {
        let block = vec![7u8; 4096];
        let at = block.as_ptr() as usize;
        // Unbudgeted: another test's ask within 0.5 s must not make this one unknown.
        assert!(readable_always(at, 16));
        // The second question about the same bytes is answered from the kept region.
        let before = REGION_HITS.load(Ordering::Relaxed);
        assert!(readable(at, 16));
        assert!(REGION_HITS.load(Ordering::Relaxed) > before);
        assert!(!readable(0x1000, 8));
        assert!(!readable(usize::MAX - 4, 16));
        assert!(!readable(0x7fff_ffff_0000, 8));
    }

    /// Spec 2026-12-07c/11 decision 3: a frame's asks are summed; once 2 ms are spent the budgeted callers read "not now"
    /// for the rest of that frame (the ask that crossed it was already made); the next frame starts at 0.
    #[test]
    fn frame_time_budget_reads_none_after_2_ms() {
        let mut p = 0u64;
        p = frame_add(p, 7, 1_200);
        assert_eq!(frame_spent(p, 7), 1_200);
        assert_eq!(ask_step(false, true, frame_spent(p, 7), || true), AskStep::Ask, "under 2 ms: asked");
        // One slow ask crosses the budget: it was made; the next budgeted ask of the frame is refused.
        p = frame_add(p, 7, 16_000);
        assert_eq!(frame_spent(p, 7), 17_200);
        assert_eq!(ask_step(false, true, frame_spent(p, 7), || true), AskStep::SkipFrame);
        assert_eq!(ask_step(true, true, 2_000, || true), AskStep::SkipFrame, "exactly 2 ms is spent");
        assert_eq!(ask_step(true, true, 1_999, || true), AskStep::Ask);
        // The next frame starts over.
        assert_eq!(frame_spent(p, 8), 0);
        assert_eq!(frame_add(p, 8, 300), (8u64 << 32) | 300);
        // The frame refusal comes first and takes no count claim; the count budget still applies under it.
        let mut claimed = false;
        assert_eq!(
            ask_step(true, true, 5_000, || {
                claimed = true;
                true
            }),
            AskStep::SkipFrame
        );
        assert!(!claimed);
        assert_eq!(ask_step(true, true, 0, || false), AskStep::SkipCount);
        // The switch off: build 23 (only the count budget).
        assert_eq!(ask_step(true, false, 50_000, || true), AskStep::Ask);
        // A frame runs from one frame start to the next; a long frame (470 ms at a death) keeps its one budget (review:
        // a 100 ms limit gave such a frame a new 2 ms every 33 ms); only after 1 s with no frame start a 33 ms slot.
        assert_eq!(frame_key(41, 1_001, 1_050), 41);
        assert_eq!(frame_key(41, 1_001, 1_470), 41, "one long frame, one budget");
        assert_eq!(frame_key(41, 1_001, 1_999), 41);
        let slot = frame_key(41, 1_001, 2_100);
        assert_eq!(slot, 0x8000_0000 | (2_100 / 33));
        assert_ne!(slot, frame_key(41, 1_001, 2_140), "the next slot");
        assert_eq!(frame_key(0, 0, 10), 0x8000_0000, "no tick yet");
        assert_eq!(FRAME_OS_BUDGET_US, 2_000);
    }

    /// Spec 2026-12-07c/11 decision 3: a decision caller (`readable_always`, `Known`) is never refused, whatever the
    /// frame spent or the count budget says.
    #[test]
    fn decision_callers_are_never_budgeted() {
        let mut claimed = false;
        assert_eq!(
            ask_step(false, false, u32::MAX, || {
                claimed = true;
                false
            }),
            AskStep::Ask
        );
        assert!(!claimed, "no count claim for a decision caller");
        // In the process: a frame that spent its budget still answers a decision caller.
        let key = frame_key(FRAME_SEQ.load(Ordering::Relaxed), FRAME_TICK_MS.load(Ordering::Relaxed), epoch_ms(Instant::now()));
        FRAME_SPENT.store((u64::from(key) << 32) | 1_000_000, Ordering::Relaxed);
        let block = [3u8; 64];
        assert!(readable_always(block.as_ptr() as usize + 8, 8));
    }

    /// Spec 2026-12-07c/11 decision 3 and R3: without the static proof no load-long cache exists; an OS answer lives 1 s
    /// as in build 23.
    #[test]
    fn without_the_proof_the_ttl_stays_1_s() {
        const { assert!(!LOAD_CACHE_BUILT) };
        assert_eq!(REGION_TTL, Duration::from_millis(1000));
        let now = Instant::now();
        let mut regions = empty();
        regions.put(0x10_0000, 0x20_0000, now);
        assert!(regions.holds(0x10_0000, 0x10_0020, now + Duration::from_millis(999)));
        assert!(!regions.holds(0x10_0000, 0x10_0020, now + Duration::from_millis(1000)));
        assert!(load_cache_text(false).contains("not built") && load_cache_text(false).contains("1000 ms"));
    }

    /// The OS answer's words: the readable test is build 23's; the slowest-query line names the region.
    #[test]
    fn the_slowest_query_line_names_the_region() {
        use windows::Win32::System::Memory::{MEM_COMMIT, MEM_FREE, MEM_IMAGE, MEM_MAPPED, MEM_PRIVATE, MEM_RESERVE, PAGE_GUARD, PAGE_NOACCESS};
        assert_eq!(
            (MEM_COMMIT.0, MEM_RESERVE.0, MEM_FREE.0, MEM_PRIVATE.0, MEM_MAPPED.0, MEM_IMAGE.0, PAGE_NOACCESS.0, PAGE_GUARD.0),
            (
                MEM_COMMIT_WORD,
                MEM_RESERVE_WORD,
                MEM_FREE_WORD,
                MEM_PRIVATE_WORD,
                MEM_MAPPED_WORD,
                MEM_IMAGE_WORD,
                PAGE_NOACCESS_WORD,
                PAGE_GUARD_WORD
            )
        );
        let heap = OsRegion { base: 0x2_0000_0000, size: 0x40_0000, state: MEM_COMMIT_WORD, kind: MEM_PRIVATE_WORD, protect: 0x04 };
        assert_eq!(readable_span(&heap), Some((0x2_0000_0000, 0x2_0040_0000)));
        assert_eq!(readable_span(&OsRegion { state: MEM_RESERVE_WORD, ..heap }), None);
        assert_eq!(readable_span(&OsRegion { protect: PAGE_NOACCESS_WORD, ..heap }), None);
        assert_eq!(readable_span(&OsRegion { protect: 0x04 | PAGE_GUARD_WORD, ..heap }), None);
        let slow = SlowAsk { us: 16_500, file: "src\\door_watch.rs", line: 959, addr: 0x2_0001_0000, region: Some(heap) };
        assert_eq!(
            slowest_text(Some(&slow), 3).as_deref(),
            Some(
                "door_watch: slowest OS query in the last 10 s: 16.5 ms at door_watch.rs:959 for 0x200010000 (region 0x200000000 +0x400000 private committed); 3 asks skipped by the frame budget"
            )
        );
        let lost = SlowAsk { region: None, ..slow };
        assert!(slowest_text(Some(&lost), 0).unwrap().contains("region unknown"));
        assert!(slowest_text(None, 2).unwrap().contains("none asked; 2 asks skipped"));
        assert_eq!(slowest_text(None, 0), None, "nothing asked, nothing skipped: no line");
    }

    /// Spec 2026-12-07c/11 decision 1: a per-load cap writes `max` lines, one cap line, then nothing until the next load.
    #[test]
    fn a_load_cap_starts_over_at_each_load() {
        let mut p = 0u64;
        for _ in 0..3 {
            let (next, step) = load_cap_step(p, 5, 3);
            assert_eq!(step, CapStep::Write);
            p = next;
        }
        let (next, step) = load_cap_step(p, 5, 3);
        assert_eq!(step, CapStep::Cap);
        p = next;
        let (next, step) = load_cap_step(p, 5, 3);
        assert_eq!(step, CapStep::Quiet);
        assert_eq!(next, p, "a quiet line does not count");
        assert_eq!(load_cap_step(p, 6, 3).1, CapStep::Write, "the next load");
        let counter = AtomicU64::new(p);
        assert!(!load_cap_open(&counter, 5, 3));
        assert!(load_cap_open(&counter, 6, 3));
        assert!(take_load_line(&counter, 6, 3, "test"));
        assert_eq!(counter.load(Ordering::Relaxed), (6u64 << 32) | 1);
    }
}
