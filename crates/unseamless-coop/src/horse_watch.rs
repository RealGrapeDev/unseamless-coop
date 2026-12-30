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
//!   With `mount_real_branch` (docs/plans/2026-12-28/09-a-partners-mount-plays-the-mount.md) the kept mount message is
//!   the trigger, the pending pair is cleared, the horse is told "ready" here, and the mount runs through the game's own
//!   receive once the horse is active; the summon is the same.
//! - live switch `horse_sync_nudge` (docs/plans/2026-12-06/10-torrent-ready-sooner.md): a horse this game summoned
//!   stays inactive (not drawn, its rider floating) until the character handshake readies it. While it stays inactive
//!   with its rider mounting, this game's character sync is made due again ([`crate::join_speed::sync_now`]) when the
//!   horse's block changes and at [`NUDGE_AT`], for at most [`NUDGE_FOR`]; never a re-summon.
//!   One line per summoned horse says when it became active.
//!
//! Live switch `horse_origin_probe` (log only; docs/plans/2026-12-06/03-horse-after-join-probe.md, PORT item after
//! 108): build 21's bad mounts were all on copies the viewing game built while it was not loading (a join or rejoin
//! seen from the host, the guest's instant join), with the horse and rider about 110 m up and tens of metres off. Each
//! remote horse gets a `created` line at its first sight in each load (the creation context, and the block / origin
//! fields, chunk position, physics position, +0x20 and the bytes +0x1C4/+0x1C5/+0x1C8/+0x1C9 of the horse, its rider,
//! this game's own player and own horse), the same fields just before and after the summon and at each check (two early
//! checks more), `far` when the horse stands over 30 m from the rider's place at the summon, the session's 3 s / 5 s
//! character-sync timers, this player's menu gate and state word while the horse is inactive, one header dump of the
//! first far and the first good horse, every block change of a remote horse and a remote horse going inactive again
//! while its rider rides. Reads only; 300 lines a session. An active character's modules are read directly (as
//! `chr_state` does); an inactive one's pointers are checked from the last second's OS answers, with at most two OS
//! questions per load key (a load's start and end each start over). A copy not found in a frame (its rider gone) is
//! forgotten, so a rebuilt copy at the same address gets a fresh created line; a line written while this game loads names
//! the load in progress.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use eldenring::cs::{CSChrPhysicsModule, CSSessionManager, ChrIns, ChrInsModuleContainer, LobbyState, WorldChrMan};

use crate::door_watch::{cap_open, take_line};

const LOOKUP_OFFSET: usize = 0x1_4050_8cd0 - 0x1_4000_0000;
const LOOKUP_PROLOGUE: [u8; 9] = [0x48, 0x83, 0xEC, 0x28, 0xE8, 0x17, 0xFF, 0xFF, 0xFF];
const SUMMON_PREP_OFFSET: usize = 0x1_4065_ed90 - 0x1_4000_0000;
const SUMMON_PREP_PROLOGUE: [u8; 11] = [0x48, 0x8B, 0xC4, 0x55, 0x53, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55];
const SUMMON_OFFSET: usize = 0x1_4065_acb0 - 0x1_4000_0000;
const SUMMON_PROLOGUE: [u8; 16] = [0x40, 0x56, 0x57, 0x41, 0x56, 0x48, 0x83, 0xEC, 0x40, 0x48, 0xC7, 0x44, 0x24, 0x28, 0xFE, 0xFF];

static BASE: AtomicUsize = AtomicUsize::new(0);

#[derive(Default)]
struct State {
    /// The "another player's horse" lines per remote player (address -> its last text and its count this load).
    logged: HashMap<usize, RiderLines>,
    /// Last pending-ride value per remote player (address -> +0x84).
    pending: HashMap<usize, i32>,
    /// Summons to look at again.
    after: Vec<After>,
    /// Riders whose current pending mount was summoned for (cleared when the pending mount ends).
    summoned: std::collections::HashSet<usize>,
    /// horse_origin_probe: each remote horse seen (horse address -> what is kept of it).
    horses: HashMap<usize, Seen>,
    /// horse_origin_probe: the last load number seen (`world_load::seq`) and when it changed while this module ran.
    load_seen: Option<u32>,
    load_at: Option<Instant>,
    /// horse_origin_probe: when an instant join was last seen in progress (`instant_join::busy`).
    join_at: Option<Instant>,
    /// horse_origin_probe: pointers behind the fields of inactive characters, checked once per load key with a budget
    /// of OS questions (each can cost 6 to 17 ms).
    checked: Checked,
    /// Summoned horses watched until they are active (spec 2026-12-06/10).
    nudges: Vec<NudgeWatch>,
    /// Spec 2026-12-28/09: mounts read with a copy asleep, waiting for the horse (then the ride's messages read meanwhile).
    mount_waits: Vec<MountWait>,
    /// A finish (kind 5) read for a rider on foot, and when: a mount right after it is a partner who rode already.
    finish_on_foot: HashMap<usize, Instant>,
    /// Kept mounts that ran, watched until the rider sits (one line each).
    mounts_seen: Vec<MountSeen>,
    /// Remote riders in the jump-on (raw 3): since when, an end read since, the finish asked for.
    jump_ons: HashMap<usize, JumpOn>,
    /// Spec 2026-12-28/10 decision 4: the origin anchor of each remote ride.
    anchors: HashMap<usize, AnchorRide>,
    /// Spec 2026-12-09/11: remote riders whose ride nodes are traced after a 0x12 message (2 s).
    traces: Vec<RideTrace>,
    /// The last 0x12 kind per rider and when (the trace line's "since its previous kind").
    last_kinds: HashMap<usize, (u8, Instant)>,
    /// Spec 2026-12-09b/07 decision 3: this game's player's whistle bit (PlayerIns +0x69C bit 5) last frame, and a use
    /// whose outcome is read [`WHISTLE_LOOK`] later (when, the horse handle then).
    whistle_bit: bool,
    whistle_used: Option<(Instant, u64)>,
}

/// The most "another player's horse" lines per rider and load (spec 2026-12-07b/04 item 2: test 8 wrote 45 on the
/// guest and 21 on the host in minutes, most of them the +0x1C4 byte flickering 0x84 / 0x94).
const HORSE_LINES_PER_LOAD: u32 = 10;

/// One rider's "another player's horse" lines (pure): the last text's key (the text without the +0x1C4 / +0x1C5 bytes,
/// [`horse_found_texts`]), the load it counts in, the lines written in it and the changes not written.
#[derive(Default, Debug)]
struct RiderLines {
    key: String,
    load: u32,
    lines: u32,
    more: u32,
}

impl RiderLines {
    /// The lines of a rider first seen in `load`.
    fn new(load: u32) -> Self {
        Self { load, ..Self::default() }
    }

    /// A frame's text with key `key` in load `load`: (the count of the last load's unwritten changes, to say first,
    /// if any; whether this text's line is written). A same key is no change; a new load starts the count again.
    fn step(&mut self, load: u32, key: &str) -> (Option<u32>, bool) {
        let mut said = None;
        if load != self.load {
            said = (self.more > 0).then_some(self.more);
            self.load = load;
            self.lines = 0;
            self.more = 0;
        }
        if self.key == key {
            return (said, false);
        }
        self.key = key.to_string();
        if self.lines < HORSE_LINES_PER_LOAD {
            self.lines += 1;
            (said, true)
        } else {
            self.more += 1;
            (said, false)
        }
    }
}

/// The count line of a rider's unwritten changes (pure).
fn horse_more_text(more: u32) -> String {
    format!("horse_watch: another player's horse — ({more} more changes since the last load)")
}

/// The "horse found" text and its change key (pure): the key leaves out the +0x1C4 and +0x1C5 bytes, which flicker
/// while nothing else changes; the text prints them.
#[allow(clippy::too_many_arguments)]
fn horse_found_texts(
    backread: u8,
    b1c4: u8,
    b1c5: u8,
    b1c8: u8,
    rider: (i32, u64),
    horse_pending: i32,
    handle: u64,
    own_handle: u64,
) -> (String, String) {
    let (rp, rpp) = rider;
    let rest = format!(
        "+1C8 {b1c8:#x}; rider pending {rp} {rpp:#x}, horse pending {horse_pending} (handle {handle:#x}; own {own_handle:#x})"
    );
    (format!("horse found: backread {backread} {rest}"), format!("horse found: backread {backread} +1C4 {b1c4:#x} +1C5 {b1c5:#x} {rest}"))
}

/// A summon to look at again.
struct After {
    rider: usize,
    /// The horse's FieldInsHandle.
    handle: u64,
    at: Instant,
    /// Checks done: an index into [`CHECK_AT`] (always the full list, whatever the switch says later).
    done: u8,
    /// The rider's physics position at the summon (horse_origin_probe's `far`).
    rider_at: Option<[f32; 3]>,
}

/// The load a line names (pure): `world_load::seq` in the world; while this game loads (its main player not active)
/// the load in progress, `seq + 1`, which is the number `world_load` gives it on the frame the player is active again
/// (world_load::tick runs before this module each frame). A copy built during a load is then tagged with that load
/// once, not with the one before it and again with this one.
fn load_tag(seq: u32, loading: bool) -> u32 {
    if loading { seq.wrapping_add(1) } else { seq }
}

/// The key the memory checks are kept under (pure): the load tag and whether this game is loading, so the answers start
/// over when a load starts (the game deletes and rebuilds the remote copies) and again when it ends.
fn check_key(seq: u32, loading: bool) -> (u32, bool) {
    (load_tag(seq, loading), loading)
}

/// OS questions allowed per load key (each can cost 6 to 17 ms on the game thread). Past them a pointer outside the
/// last second's answers reads `?`.
const ASKS_PER_LOAD: u32 = 2;

/// One memory check's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Yes,
    No,
    /// Not known and no OS question left under this key; `true` the first time under it.
    OutOfAsks(bool),
}

/// horse_origin_probe's memory checks (pure apart from the two closures): an answer is kept per pointer under one load
/// key, the last second's OS answers are used first (`cached`, never asks the OS), and the OS is asked (`ask`) at most
/// [`ASKS_PER_LOAD`] times per key.
#[derive(Default)]
struct Checked {
    key: Option<(u32, bool)>,
    answers: HashMap<usize, bool>,
    asks: u32,
    said: bool,
}

impl Checked {
    fn check(
        &mut self,
        ptr: usize,
        len: usize,
        key: (u32, bool),
        cached: impl FnOnce(usize, usize) -> bool,
        ask: impl FnOnce(usize, usize) -> bool,
    ) -> Answer {
        if self.key != Some(key) {
            *self = Self { key: Some(key), ..Self::default() };
        }
        if ptr < 0x10000 {
            return Answer::No;
        }
        if let Some(ok) = self.answers.get(&ptr) {
            return if *ok { Answer::Yes } else { Answer::No };
        }
        let ok = if cached(ptr, len) {
            true
        } else if self.asks < ASKS_PER_LOAD {
            self.asks += 1;
            ask(ptr, len)
        } else {
            let first = !self.said;
            self.said = true;
            return Answer::OutOfAsks(first);
        };
        if self.answers.len() >= CHECKED_MAX {
            self.answers.clear();
        }
        self.answers.insert(ptr, ok);
        if ok { Answer::Yes } else { Answer::No }
    }
}

/// horse_origin_probe: one remote horse as last seen.
struct Seen {
    /// The rider whose horse it was (a copy at the same address for another rider is a new copy).
    rider: usize,
    origin: CopyOrigin,
    /// The load in which it was first seen ([`load_tag`]), and the load its created line was last written for.
    first_load: u32,
    logged_load: u32,
    /// Its block_id (+0x30) and active flag last frame.
    block: u32,
    active: bool,
}

/// How a remote horse's copy came to be on this game, judged at its first sight (pure input to the created line).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CopyOrigin {
    /// This game was loading, or finished a load within [`ORIGIN_WINDOW`].
    Load,
    /// An instant join was in progress, or ended within [`ORIGIN_WINDOW`].
    InstantJoin,
    /// rebuild_players set a member's join_wait within [`ORIGIN_WINDOW`] (no load of this game near).
    Rebuilt,
    /// None of these: built while this game was in the world (another player's join or rejoin).
    MidWorld,
}

/// How long after a load, an instant join or a rebuild a first-seen copy still counts as built by it.
const ORIGIN_WINDOW: Duration = Duration::from_secs(5);

/// The copy's origin (pure): an instant join first (it does not load), then this game's load, then a rebuild.
fn copy_origin(loading: bool, since_load: Option<Duration>, since_join: Option<Duration>, since_rebuild: Option<Duration>) -> CopyOrigin {
    let recent = |d: Option<Duration>| d.is_some_and(|d| d <= ORIGIN_WINDOW);
    if recent(since_join) {
        CopyOrigin::InstantJoin
    } else if loading || recent(since_load) {
        CopyOrigin::Load
    } else if recent(since_rebuild) {
        CopyOrigin::Rebuilt
    } else {
        CopyOrigin::MidWorld
    }
}

fn copy_origin_text(origin: CopyOrigin) -> &'static str {
    match origin {
        CopyOrigin::Load => "at this game's load",
        CopyOrigin::InstantJoin => "at an instant join",
        CopyOrigin::Rebuilt => "mid-world (rebuild_players)",
        CopyOrigin::MidWorld => "mid-world",
    }
}

/// A horse further than this from its rider's place at the summon is `far`.
const FAR_M: f32 = 30.0;

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// Whether the horse is `far` from the rider's place at the summon (pure; `None` when either is unknown).
fn far_from_summon(rider_at: Option<[f32; 3]>, horse_at: Option<[f32; 3]>) -> Option<(bool, f32)> {
    let d = distance(rider_at?, horse_at?);
    Some((d > FAR_M, d))
}

fn far_text(far: Option<(bool, f32)>) -> String {
    match far {
        Some((true, d)) => format!("far {d:.0} m"),
        Some((false, _)) => "near".to_string(),
        None => "distance ?".to_string(),
    }
}

/// A remote horse that was active and is not any more while its rider's mount is pending (5) or it rides (pure). With
/// `unknown_counts` (`copy_flip_watch`, spec 2026-12-08/03) a riding state that could not be read (`?`) counts too.
fn went_inactive_again(was_active: bool, active: bool, rider_pending: i32, riding: Option<bool>, unknown_counts: bool) -> bool {
    was_active && !active && (rider_pending == 5 || riding == Some(true) || (unknown_counts && riding.is_none()))
}

/// This player's state from the door finder's inputs (objact_watch: `[CSMenuMan]+0x1C`, the state word), pure.
fn player_state_text(inputs: Option<(Option<u32>, Option<i32>)>) -> String {
    match inputs {
        Some((Some(gate), _)) if gate != 0 => format!("menu (gate {gate:#x})"),
        Some((_, Some(word))) if word != 0 => format!("busy (state word {word}: talk, grace or another action)"),
        Some((Some(_), Some(_))) => "free".to_string(),
        _ => "? (objact_watch off or not read yet)".to_string(),
    }
}

/// Seconds as the check lines print them: one decimal, two where one would round (0.25).
fn secs_text(s: f32) -> String {
    if ((s * 10.0).round() - s * 10.0).abs() < 1e-4 { format!("{s:.1}") } else { format!("{s:.2}") }
}

/// Bytes as hex rows of 16, each led by its offset (pure).
fn hex_rows(bytes: &[u8]) -> String {
    bytes
        .chunks(16)
        .enumerate()
        .map(|(i, row)| format!("+{:02x} {}", i * 16, row.iter().map(|b| format!("{b:02x}")).collect::<String>()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The fields of one character the probe lines show.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Fields {
    block: u32,
    block_override: u32,
    origin_override: u32,
    origin: u32,
    chunk: [f32; 3],
    /// Physics position (`None`: a pointer behind it could not be read).
    at: Option<[f32; 3]>,
    backread: u32,
    b1c4: u8,
    b1c5: u8,
    b1c8: u8,
    b1c9: u8,
}

fn pos_text(p: Option<[f32; 3]>) -> String {
    p.map_or_else(|| "?".to_string(), |p| format!("({:.1}, {:.1}, {:.1})", p[0], p[1], p[2]))
}

/// `block .. override .. origin-override .. origin .. chunk .. at .. +0x20 .. bytes ..`, or `none` (pure).
fn fields_text(f: Option<&Fields>) -> String {
    let Some(f) = f else { return "none".to_string() };
    format!(
        "block {:#x} override {:#x} origin-override {:#x} origin {:#x} chunk {} at {} +0x20 {:#x} bytes {:#x} {:#x} {:#x} {:#x}",
        f.block,
        f.block_override,
        f.origin_override,
        f.origin,
        pos_text(Some(f.chunk)),
        pos_text(f.at),
        f.backread,
        f.b1c4,
        f.b1c5,
        f.b1c8,
        f.b1c9
    )
}

/// The ChrSet whose entry array holds `entry` (pure): its name and the entry's index.
fn which_set(entry: usize, sets: &[(String, usize, u32)]) -> Option<(String, usize)> {
    sets.iter().find_map(|(name, first, capacity)| {
        let end = first.checked_add(*capacity as usize * SET_ENTRY_SIZE)?;
        (*first >= 0x10000 && entry >= *first && entry < end && (entry - first).is_multiple_of(SET_ENTRY_SIZE)).then(|| (name.clone(), (entry - first) / SET_ENTRY_SIZE))
    })
}

/// ChrSetEntry's size (the SDK's: the character pointer, status, target / update type, flags, padding).
const SET_ENTRY_SIZE: usize = 0x10;

// ChrIns fields by their SDK names (offsets checked in the tests against the numbers the logs and the plan use).
const CHR_SET_ENTRY: usize = std::mem::offset_of!(ChrIns, chr_set_entry);
const BACKREAD: usize = std::mem::offset_of!(ChrIns, backread_state);
const BLOCK_ID: usize = std::mem::offset_of!(ChrIns, block_id);
const BLOCK_ID_OVERRIDE: usize = std::mem::offset_of!(ChrIns, block_id_override);
const BLOCK_ORIGIN_OVERRIDE: usize = std::mem::offset_of!(ChrIns, block_origin_override);
const BLOCK_ORIGIN: usize = std::mem::offset_of!(ChrIns, block_origin);
const CHUNK_POSITION: usize = std::mem::offset_of!(ChrIns, chunk_position);
const MODULES: usize = std::mem::offset_of!(ChrIns, modules);
const FLAGS_1C4: usize = std::mem::offset_of!(ChrIns, chr_flags1c4);
const FLAGS_1C5: usize = std::mem::offset_of!(ChrIns, chr_flags1c5);
const FLAGS_1C8: usize = std::mem::offset_of!(ChrIns, chr_flags1c8);
const SYNC_FLAGS_1C9: usize = std::mem::offset_of!(ChrIns, net_chr_sync_flags);
const PHYSICS_MODULE: usize = std::mem::offset_of!(ChrInsModuleContainer, physics);
const PHYSICS_POSITION: usize = std::mem::offset_of!(CSChrPhysicsModule, position);
/// CSSessionManager's character-sync timers (f32 seconds; join_speed::sync_now sets them to their periods).
const SYNC_TIMER_3S: usize = 0x1d4;
const SYNC_TIMER_5S: usize = 0x1d8;

/// horse_origin_probe's lines this session (one cap line), and the block-change lines among them.
static PROBE_LINES: AtomicU32 = AtomicU32::new(0);
const PROBE_LINES_MAX: u32 = 300;
static BLOCK_LINES: AtomicU32 = AtomicU32::new(0);
const BLOCK_LINES_MAX: u32 = 50;
/// The two header dumps (first far horse, first good one), once a session each.
static DUMPED_FAR: AtomicBool = AtomicBool::new(false);
static DUMPED_GOOD: AtomicBool = AtomicBool::new(false);
/// Pointers remembered per load key before the answers are started over (the OS budget is not).
const CHECKED_MAX: usize = 256;
/// The "out of OS questions" notes (one per load key at most, through the probe's own cap too).
static ASK_NOTES: AtomicU32 = AtomicU32::new(0);
const ASK_NOTES_MAX: u32 = 20;

fn probe_line() -> bool {
    take_line(&PROBE_LINES, PROBE_LINES_MAX, "horse_watch: horse_origin_probe")
}

/// Whether a character is active (+0x1C8 bit 0x10: its modules are wired, as [`chr_state`] reads them).
fn is_active(chr: usize) -> bool {
    chr >= 0x10000 && peek::<u8>(chr + FLAGS_1C8) & 0x10 != 0
}

impl State {
    /// Whether `len` bytes at `ptr` can be read, through [`Checked`] (the last second's answers, then at most
    /// [`ASKS_PER_LOAD`] OS questions per load key); `false` reads `?` in the lines.
    ///
    /// Cross review of build 22: the OS question is `door_watch::readable_always` (outside `os_check_budget`), as spec
    /// 13 did for the other probes with their own budget (wall_watch's walk, objact_watch's node walk). Plain `readable`
    /// read a question the shared budget refused as "no": [`Checked`] kept that for the load key and counted it against
    /// its two questions, and the lines read `?` with no note saying why. The probe's own limit (2 a load key, so at most
    /// 4 a load) is the bound.
    fn can_read(&mut self, ptr: usize, len: usize, key: (u32, bool)) -> bool {
        let ask = |p: usize, n: usize| crate::door_watch::readable_always(p, n);
        match self.checked.check(ptr, len, key, crate::door_watch::readable_cached, ask) {
            Answer::Yes => true,
            Answer::No => false,
            Answer::OutOfAsks(first) => {
                if first && take_line(&ASK_NOTES, ASK_NOTES_MAX, "horse_watch: horse_origin_probe memory notes") && probe_line() {
                    log::info!(
                        "horse_watch: horse_origin_probe: {ASKS_PER_LOAD} OS memory checks used in L{}{}; an inactive character's position outside the last second's answers reads ? until the next load",
                        key.0,
                        if key.1 { " (loading)" } else { "" }
                    );
                }
                false
            }
        }
    }

    /// A character's physics position through its module container. An active character's modules are wired and read
    /// directly (as [`chr_state`] does, no OS question); an inactive one's pointers go through [`State::can_read`].
    fn physics_at(&mut self, chr: usize, key: (u32, bool)) -> Option<[f32; 3]> {
        if chr < 0x10000 {
            return None;
        }
        let active = is_active(chr);
        let slot = peek::<usize>(chr + MODULES) + PHYSICS_MODULE;
        if slot < 0x10000 || (!active && !self.can_read(slot, 8, key)) {
            return None;
        }
        let module = peek::<usize>(slot);
        let at = module + PHYSICS_POSITION;
        if module < 0x10000 || (!active && !self.can_read(at, 12, key)) {
            return None;
        }
        Some([peek::<f32>(at), peek::<f32>(at + 4), peek::<f32>(at + 8)])
    }

    /// Whether an active character rides: its ride node (`[[chr+0x190]+0xE8]+0x10`) in state 3, each pointer checked
    /// (`None` for an inactive one or an unreadable pointer).
    fn riding(&mut self, chr: usize, key: (u32, bool)) -> Option<bool> {
        if !is_active(chr) {
            return None;
        }
        let slot = peek::<usize>(chr + MODULES) + 0xe8;
        if !self.can_read(slot, 8, key) {
            return None;
        }
        let node_slot = peek::<usize>(slot) + 0x10;
        if !self.can_read(node_slot, 8, key) {
            return None;
        }
        let state_at = peek::<usize>(node_slot) + 0x50;
        if !self.can_read(state_at, 4, key) {
            return None;
        }
        Some(peek::<i32>(state_at) == 3)
    }

    /// The fields of a character (its own fields are read directly: the game's lookup or set returned it this frame;
    /// callers pass 0 for a stored rider that is no longer in this frame's player set).
    fn fields(&mut self, chr: usize, key: (u32, bool)) -> Option<Fields> {
        if chr < 0x10000 {
            return None;
        }
        Some(Fields {
            block: peek::<u32>(chr + BLOCK_ID),
            block_override: peek::<u32>(chr + BLOCK_ID_OVERRIDE),
            origin_override: peek::<u32>(chr + BLOCK_ORIGIN_OVERRIDE),
            origin: peek::<u32>(chr + BLOCK_ORIGIN),
            chunk: [peek::<f32>(chr + CHUNK_POSITION), peek::<f32>(chr + CHUNK_POSITION + 4), peek::<f32>(chr + CHUNK_POSITION + 8)],
            at: self.physics_at(chr, key),
            backread: peek::<u32>(chr + BACKREAD),
            b1c4: peek::<u8>(chr + FLAGS_1C4),
            b1c5: peek::<u8>(chr + FLAGS_1C5),
            b1c8: peek::<u8>(chr + FLAGS_1C8),
            b1c9: peek::<u8>(chr + SYNC_FLAGS_1C9),
        })
    }
}

/// The session manager's 3 s and 5 s character-sync timers.
fn sync_timers() -> String {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        let g = s as *const CSSessionManager as usize;
        format!("timers {:.2} {:.2}", peek::<f32>(g + SYNC_TIMER_3S), peek::<f32>(g + SYNC_TIMER_5S))
    })
    .unwrap_or_else(|| "timers ? ?".to_string())
}

/// Which of WorldChrMan's sets holds a character, with its entry's status / target / flags bytes.
fn set_text(chr: usize) -> String {
    let entry = peek::<usize>(chr + CHR_SET_ENTRY);
    let sets = crate::sdk::with_instance::<WorldChrMan, _>(|w| {
        let mut sets: Vec<(String, usize, u32)> = vec![
            ("player".to_string(), w.player_chr_set.entries.as_ptr() as usize, w.player_chr_set.capacity),
            ("ghost".to_string(), w.ghost_chr_set.entries.as_ptr() as usize, w.ghost_chr_set.capacity),
            ("summon_buddy".to_string(), w.summon_buddy_chr_set.entries.as_ptr() as usize, w.summon_buddy_chr_set.capacity),
            ("debug".to_string(), w.debug_chr_set.entries.as_ptr() as usize, w.debug_chr_set.capacity),
            ("open_field".to_string(), w.open_field_chr_set.base.entries.as_ptr() as usize, w.open_field_chr_set.base.capacity),
        ];
        for (i, set) in w.chr_sets.iter().enumerate() {
            if let Some(set) = set.as_ref() {
                sets.push((format!("chr_sets[{i}]"), set.entries.as_ptr() as usize, set.capacity));
            }
        }
        sets
    })
    .unwrap_or_default();
    match which_set(entry, &sets) {
        Some((name, index)) => format!(
            "set {name} #{index} entry {}/{} flags {:#x}",
            peek::<u8>(entry + 8),
            peek::<u8>(entry + 9),
            peek::<u8>(entry + 0xa)
        ),
        None => format!("set ? (entry {entry:#x} in no set) entry ?/?"),
    }
}

/// What the probe needs of this frame.
struct Ctx {
    base: usize,
    wcm: usize,
    main: usize,
    own_handle: u64,
    /// The load the lines name ([`load_tag`]) and the memory checks' key ([`check_key`]).
    load: u32,
    key: (u32, bool),
    loading: bool,
    now: Instant,
}

/// Whether a remote horse seen before is the same copy (pure): the same address for the same rider, and found in every
/// frame since (a copy that was not found, or whose rider left the player set, is forgotten at that frame's end, see
/// [`forget_unseen`]).
fn same_copy(seen: Option<&Seen>, rider: usize) -> bool {
    seen.is_some_and(|s| s.rider == rider)
}

/// Keeps only the horses found this frame for their rider (pure): a copy destroyed and rebuilt at the same address (a
/// partner who leaves and rejoins while this game stays in its load) then gets a fresh first sight and origin.
fn forget_unseen(horses: &mut HashMap<usize, Seen>, found: &[(usize, usize)]) {
    horses.retain(|horse, seen| found.contains(&(*horse, seen.rider)));
}

/// horse_origin_probe, every frame for each remote horse the lookup found: its first sight (and first sight in each
/// load), block changes, going inactive again while its rider rides. Two field reads a frame otherwise.
fn watch_horse(state: &mut State, ctx: &Ctx, rider: usize, horse: usize, rider_pending: i32) {
    let block = peek::<u32>(horse + BLOCK_ID);
    let active = peek::<u8>(horse + FLAGS_1C8) & 0x10 != 0;
    let lines_open = cap_open(&PROBE_LINES, PROBE_LINES_MAX);
    if !same_copy(state.horses.get(&horse), rider) {
        let since = |t: Option<Instant>| t.map(|t| ctx.now.saturating_duration_since(t));
        let origin = copy_origin(ctx.loading, since(state.load_at), since(state.join_at), crate::rebuild_players::since_rebuild());
        state.horses.insert(horse, Seen { rider, origin, first_load: ctx.load, logged_load: ctx.load, block, active });
        if lines_open {
            created_line(state, ctx, rider, horse);
        }
        return;
    }
    let Some(seen) = state.horses.get_mut(&horse) else { return };
    let relog = seen.logged_load != ctx.load;
    seen.logged_load = ctx.load;
    let old_block = std::mem::replace(&mut seen.block, block);
    let was_active = std::mem::replace(&mut seen.active, active);
    if relog && lines_open {
        created_line(state, ctx, rider, horse);
    }
    if old_block != block && cap_open(&BLOCK_LINES, BLOCK_LINES_MAX) && lines_open {
        let at = state.physics_at(horse, ctx.key);
        if take_line(&BLOCK_LINES, BLOCK_LINES_MAX, "horse_watch: remote horse block changes") && probe_line() {
            log::info!(
                "horse_watch: remote horse {horse:#x} moved block {old_block:#x} -> {block:#x} at {} ({})",
                pos_text(at),
                if active { "active" } else { "inactive" }
            );
        }
    }
    if was_active && !active && lines_open {
        // The ride node is read only at this (rare) moment.
        let riding = if rider_pending == 5 { None } else { state.riding(rider, ctx.key) };
        if went_inactive_again(was_active, active, rider_pending, riding, crate::solo_rules::live_copy_flip_watch()) && probe_line() {
            let at = state.physics_at(horse, ctx.key);
            log::info!(
                "horse_watch: remote horse {horse:#x} went inactive again while its rider rides (block {block:#x}, at {}, rider pending {rider_pending}, riding {})",
                pos_text(at),
                riding.map_or_else(|| "?".to_string(), |r| r.to_string())
            );
        }
    }
}

/// The created line of a remote horse (its first sight in this load).
fn created_line(state: &mut State, ctx: &Ctx, rider: usize, horse: usize) {
    let Some(seen) = state.horses.get(&horse) else { return };
    let (origin, first_load) = (seen.origin, seen.first_load);
    let own_horse = if ctx.own_handle != 0 { lookup_in(ctx.base, ctx.wcm, ctx.own_handle) } else { 0 };
    let horse_f = state.fields(horse, ctx.key);
    let rider_f = state.fields(rider, ctx.key);
    let own_f = state.fields(ctx.main, ctx.key);
    let own_horse_f = state.fields(own_horse, ctx.key);
    if !probe_line() {
        return;
    }
    let first = if first_load == ctx.load { String::new() } else { format!(", first seen in L{first_load}") };
    log::info!(
        "horse_watch: remote horse {horse:#x} created (L{}, this game {}, copy {}{first}) — horse {}; rider {}; own player {}; own horse {}; {}",
        ctx.load,
        if ctx.loading { "loading" } else { "in the world" },
        copy_origin_text(origin),
        fields_text(horse_f.as_ref()),
        fields_text(rider_f.as_ref()),
        fields_text(own_f.as_ref()),
        fields_text(own_horse_f.as_ref()),
        set_text(horse)
    );
}

/// A fields line of a summoned horse (`before summon`, `after summon`, `at {t} s`), with the header dumps at the
/// checks. `rider` is 0 (`rider none`) when the rider stored at the summon is no longer in this frame's player set.
fn fields_line(state: &mut State, key: (u32, bool), horse: usize, rider: usize, when: &str, rider_at: Option<[f32; 3]>, check: bool) {
    if !cap_open(&PROBE_LINES, PROBE_LINES_MAX) {
        return;
    }
    let horse_f = state.fields(horse, key);
    let rider_f = state.fields(rider, key);
    let far = far_from_summon(rider_at, horse_f.and_then(|f| f.at));
    let inactive = horse_f.is_some_and(|f| f.b1c8 & 0x10 == 0);
    let tail = if inactive {
        format!("; inactive, this player {}", player_state_text(crate::objact_watch::latest_gate_and_idle()))
    } else {
        String::new()
    };
    if probe_line() {
        log::info!(
            "horse_watch: remote horse {horse:#x} {when}: horse {}; rider {}; {}; {}{tail}",
            fields_text(horse_f.as_ref()),
            fields_text(rider_f.as_ref()),
            far_text(far),
            sync_timers()
        );
    }
    if !check || horse < 0x10000 {
        return;
    }
    let dump = match far {
        Some((true, _)) if !DUMPED_FAR.load(Ordering::Relaxed) => Some((&DUMPED_FAR, "far")),
        Some((false, _)) if !inactive && !DUMPED_GOOD.load(Ordering::Relaxed) => Some((&DUMPED_GOOD, "good")),
        _ => None,
    };
    if let Some((flag, kind)) = dump
        && probe_line()
    {
        flag.store(true, Ordering::Relaxed);
        let bytes: Vec<u8> = (0..0x100).map(|i| peek::<u8>(horse + i)).collect();
        log::info!("horse_watch: remote horse {horse:#x} header dump ({kind}): {}", hex_rows(&bytes));
    }
}

/// A horse this game summoned for a remote rider, watched until it is active.
struct NudgeWatch {
    rider: usize,
    handle: u64,
    at: std::time::Instant,
    /// The horse's block when last read (`None`: not read yet).
    block: Option<i32>,
    /// Handshake asks made for it, and the timed retries passed.
    nudges: u32,
    retries: usize,
}

/// When a still-inactive summoned horse gets its handshake asked again (seconds after the summon), and for how long it
/// is watched at most.
const NUDGE_AT: [f32; 2] = [0.5, 2.0];
const NUDGE_FOR: f32 = 10.0;
/// Line caps a session: the nudge lines, and the per-horse result lines.
const NUDGE_LINES: u32 = 50;
const RESULT_LINES: u32 = 100;
static NUDGE_LOGS: AtomicU32 = AtomicU32::new(0);
static RESULT_LOGS: AtomicU32 = AtomicU32::new(0);

/// One frame's look at a watched summoned horse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NudgeStep {
    /// Nothing to do this frame.
    Wait,
    /// The horse is active: the watch ends.
    Active,
    /// The rider no longer mounts, or [`NUDGE_FOR`] has passed: the watch ends, no more asks.
    Ended,
    /// The horse's block changed while it is inactive: ask again now.
    BlockChanged,
    /// A timed retry of [`NUDGE_AT`] has come: ask again now.
    Retry,
}

/// How many of [`NUDGE_AT`]'s retries have come `elapsed` seconds after the summon (pure).
fn retries_due(elapsed: f32) -> usize {
    NUDGE_AT.iter().filter(|t| elapsed >= **t).count()
}

/// The decision for a watched summoned horse (pure): `elapsed` seconds since the summon, whether the horse is active
/// (+0x1C8 bit 0x10), whether its rider still mounts (pending 5 or riding), its block when last read and now (`None`:
/// unknown), and the retries already passed.
fn nudge_due(elapsed: f32, active: bool, mounting: bool, block_before: Option<i32>, block_now: Option<i32>, retries_done: usize) -> NudgeStep {
    if active {
        return NudgeStep::Active;
    }
    if !mounting || elapsed >= NUDGE_FOR {
        return NudgeStep::Ended;
    }
    if let (Some(a), Some(b)) = (block_before, block_now)
        && a != b
    {
        return NudgeStep::BlockChanged;
    }
    if retries_due(elapsed) > retries_done {
        return NudgeStep::Retry;
    }
    NudgeStep::Wait
}

/// How a summoned horse's watch ended (its one result line).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WatchEnd {
    /// The horse became active.
    Active,
    /// Still inactive when the rider's mount ended.
    MountEnded,
    /// Still inactive after [`NUDGE_FOR`].
    TimeOver,
    /// Still inactive at the last look, then the rider left this game's player set (a trip reload, F10, the session's
    /// end): nothing is read any more.
    RiderLeft,
}

/// The result line of a summoned horse's watch (pure). The horse is named by the FieldInsHandle saved at the summon, as
/// horse_watch's other lines name it; `horse` is this frame's ChrIns (0 = not found, or not read).
fn result_line(handle: u64, ms: u128, nudges: u32, end: WatchEnd, horse: usize) -> String {
    let why = match end {
        WatchEnd::Active => return format!("horse_watch: summoned horse {handle:#x} active after {ms} ms ({nudges} nudges; ChrIns {horse:#x})"),
        WatchEnd::MountEnded => "the rider's mount ended",
        WatchEnd::TimeOver => "watch time over",
        WatchEnd::RiderLeft => "the rider left this game",
    };
    let chr = if end == WatchEnd::RiderLeft { String::new() } else { format!("; ChrIns {horse:#x}") };
    format!("horse_watch: summoned horse {handle:#x} still not active after {ms} ms ({why}; {nudges} nudges{chr}); no more asks")
}

/// A character's block id (ChrIns +0x30), or `None` for no character.
fn block_of(addr: usize) -> Option<i32> {
    if addr < 0x10000 {
        return None;
    }
    // SAFETY: a ChrIns the game's own lookup returned this frame, on the game thread; one plain field read.
    Some(unsafe { std::ptr::read_volatile(std::ptr::addr_of!((*(addr as *const eldenring::cs::ChrIns)).block_id)).0 })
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

/// From show_players: another game finished a load. If this game's player is jumping on or riding, its mount is sent again
/// (now and twice more), so that game summons the horse under the rider. A game that has the ride already ignores it
/// ([`mount_known_here`]; the game's receive skips only a rider who is still jumping on).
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

/// CSRideNode's finish / dismount send `0x140478EA0(rider node, horse node, r8)`: packet 0x12 kind 5 (r8 not 0) or 6, both net
/// ids, no places. push rbp/rsi/rdi; sub rsp,30h. Called, not hooked.
const FINISH_SEND_OFFSET: usize = 0x1_4047_8ea0 - 0x1_4000_0000;
const FINISH_SEND_PROLOGUE: [u8; 8] = [0x40, 0x55, 0x56, 0x57, 0x48, 0x83, 0xEC, 0x30];

/// One re-send of this game's own ride: in the jump-on (rider node raw 3, horse 4) the mount; in the saddle (5, 6; spec
/// 2026-12-28/09 decision 3) finish, mount, finish, so the other game knows a partner who rode already.
fn resend_mount(base: usize, main: usize) {
    use unseamless_core::motion::flip::{RIDER_MOUNTING, RIDER_SEATED, Resend, resend_due};
    if !crate::solo_rules::live_remote_horse_summon() {
        return;
    }
    let rider_node = ride_node(main);
    let rider_raw = if rider_node < 0x10000 { 0 } else { peek::<i32>(rider_node + NODE_STATE) };
    let in_saddle = rider_raw == RIDER_SEATED && mount_real_branch(base);
    if rider_raw != RIDER_MOUNTING && !in_saddle {
        return;
    }
    let reads = |off: usize, bytes: &[u8]| crate::patch::code_matches(base + off, bytes);
    if !reads(MOUNT_SEND_OFFSET, &MOUNT_SEND_HEAD) || !reads(PARTNER_OFFSET, &PARTNER_HEAD) {
        log::warn!("horse_watch: the mount send does not read as expected; not re-sending");
        return;
    }
    // SAFETY: the byte-checked partner lookup the game itself uses on a ride node, on the game thread.
    let horse = unsafe { std::mem::transmute::<usize, extern "win64" fn(usize) -> usize>(base + PARTNER_OFFSET)(rider_node) };
    let horse_node = ride_node(horse);
    let horse_raw = if horse_node < 0x10000 { 0 } else { peek::<i32>(horse_node + NODE_STATE) };
    let due = resend_due(rider_raw, horse_raw).filter(|_| {
        horse >= 0x10000
            && horse_node >= 0x10000
            && peek::<u64>(horse_node + NODE_PARTNER) == peek::<u64>(main + 8)
            && peek::<usize>(rider_node) == base + RIDE_NODE_VTABLE
            && peek::<usize>(horse_node) == base + RIDE_NODE_VTABLE
            && peek::<usize>(base + RIDE_NODE_VTABLE + 0x48) == base + MOUNT_SEND_OFFSET
    });
    let Some(due) = due else {
        log::info!("horse_watch: riding, but the horse's ride node does not read as this mount's (raw {rider_raw}/{horse_raw}); not re-sending");
        return;
    };
    let finish = || {
        // SAFETY: the byte-checked finish send ([`mount_real_branch`]) with the argument order and the r8 of the game's own
        // call for a finished mount (0x140475865), on this player's own two ride nodes, game thread.
        unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, usize, u8) -> u8>(base + FINISH_SEND_OFFSET)(rider_node, horse_node, 1) != 0 }
    };
    let riding = due == Resend::Riding;
    let first = riding && finish();
    // SAFETY: CSRideNode's own send (vtable +0x48), called with the argument order of the game's flush
    // (0x1404EEFC3..D7: rcx = the horse's node, rdx = the rider's), on the game thread.
    let sent = unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, usize) -> u8>(base + MOUNT_SEND_OFFSET)(horse_node, rider_node) } != 0;
    let last = riding && finish();
    log::info!(
        "horse_watch: mount sent again (raw {rider_raw}/{horse_raw}) for a game that just loaded (sent {sent}{})",
        if riding { format!(", finish before {first} and after {last}") } else { String::new() }
    );
}

/// When to look at a summoned horse again (seconds after the summon). Every summon walks this whole list, whatever the
/// switch says later (review of 03: a list picked again each frame skipped or mislabelled checks when the switch
/// flipped mid-way); with `horse_origin_probe` off only the times of [`CHECK_AT_PLAIN`] write a line. The two early
/// checks time spec 10's faster activation.
const CHECK_AT: [f32; 5] = [0.1, 0.25, 0.5, 2.0, 5.0];
/// The checks that write a line with `horse_origin_probe` off (build 21's).
const CHECK_AT_PLAIN: [f32; 3] = [0.5, 2.0, 5.0];

/// Whether the check at `due` seconds writes build 21's check line (pure): always with the probe on, else only at
/// build 21's times.
fn check_writes(due: f32, probe: bool) -> bool {
    probe || CHECK_AT_PLAIN.contains(&due)
}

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
    // The game's bytes, read through every hook and patch this mod placed (spec 07, PORT item 149).
    crate::patch::code_matches(site, expected)
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    install_ride_msg(base);
}

/// This game's own horse (its PlayerGameData +0x950 handle) as of the last frame in a session, 0 for none (enemy_sync's
/// own-horse pacing, spec 2026-12-08/03 F4).
static OWN_HORSE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) fn own_horse_handle() -> u64 {
    OWN_HORSE.load(Ordering::Relaxed)
}

/// This game's own player is linked to its horse (its ride node in a rider state) as of the last frame in a session
/// (enemy_sync: the own horse goes out every frame while it carries this player, spec 2026-12-09/11 decision 3).
static OWN_CARRIED: AtomicBool = AtomicBool::new(false);

pub(crate) fn own_horse_carries() -> bool {
    OWN_CARRIED.load(Ordering::Relaxed)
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
        OWN_HORSE.store(0, Ordering::Relaxed);
        OWN_CARRIED.store(false, Ordering::Relaxed);
        crate::partner_motion::set_remote_horses(&[]);
        crate::partner_motion::set_riders(&[]);
        crate::partner_motion::set_ridden(&[]);
        if !in_session {
            RIDE_LINES.store(0, Ordering::Relaxed);
            forget_rides();
        }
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
    OWN_HORSE.store(own_handle, Ordering::Relaxed);
    // Spec 2026-12-08/03 F4: the other players' horses (their PlayerGameData +0x950), for partner_motion's enemy floor.
    let horses: Vec<u64> = others
        .iter()
        .map(|r| peek::<usize>(r + 0x580))
        .filter(|pgd| *pgd >= 0x10000)
        .map(|pgd| peek::<u64>(pgd + 0x950))
        .collect();
    crate::partner_motion::set_remote_horses(&horses);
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
    whistle_watch(state, main, own_handle, |handle| lookup_in(base, wcm, handle));
    // A rider gone from this game: its unwritten changes are said now (its count would be lost with it).
    state.logged.retain(|a, lines| {
        let keep = others.contains(a);
        if !keep && lines.more > 0 {
            log::info!("{}", horse_more_text(lines.more));
        }
        keep
    });
    state.pending.retain(|a, _| others.contains(a));
    let probe = crate::solo_rules::live_horse_origin_probe();
    let load = crate::world_load::seq();
    let now = Instant::now();
    if probe {
        // The creation context of a copy first seen later: when this game last finished a load (seen changing here),
        // and when an instant join was last in progress.
        match state.load_seen {
            Some(seen) if seen == load => {}
            Some(_) => {
                state.load_seen = Some(load);
                state.load_at = Some(now);
            }
            None => state.load_seen = Some(load),
        }
        if crate::instant_join::busy() {
            state.join_at = Some(now);
        }
    } else {
        // Switched off: nothing kept, so switching it on again starts every copy with a fresh first sight.
        state.horses.clear();
    }
    let loading = !is_active(main);
    let ctx = Ctx { base, wcm, main, own_handle, load: load_tag(load, loading), key: check_key(load, loading), loading, now };
    // The remote horses the lookup found this frame, with their riders (horse_origin_probe forgets the others).
    let mut found: Vec<(usize, usize)> = Vec::new();
    // Spec 2026-12-28/09: before any summon, so the pending pair is gone before a horse can wake.
    mount_waits(base, wcm, &others, state, ctx.load);
    // The byte-checked lookup (WorldChrMan, &FieldInsHandle) -> ChrIns* or null, on the game thread, on a copy of the
    // handle (chr_by_handle's own call; this frame keeps its own guards, without the main player's active test).
    let lookup = |wcm: usize, handle: u64| lookup_in(base, wcm, handle);
    for &rider in &others {
        let pgd = peek::<usize>(rider + 0x580);
        if pgd < 0x10000 {
            continue;
        }
        let handle_at = (pgd + 0x950) as *const u64;
        let horse = lookup(wcm, peek::<u64>(handle_at as usize));
        let rider_ride = peek::<usize>(rider + 0x18);
        let (rp, rpp) = (peek::<i32>(rider_ride + 0x84), peek::<u64>(rider_ride + 0x88));
        let (key, text) = if horse < 0x10000 {
            let text =
                format!("horse not found (handle {:#x}; this game's own {own_handle:#x}); rider pending {rp} {rpp:#x}", peek::<u64>(handle_at as usize));
            (text.clone(), text)
        } else {
            let horse_ride = peek::<usize>(horse + 0x18);
            horse_found_texts(
                peek::<u8>(horse + 0x20),
                peek::<u8>(horse + 0x1c4),
                peek::<u8>(horse + 0x1c5),
                peek::<u8>(horse + 0x1c8),
                (rp, rpp),
                peek::<i32>(horse_ride + 0x84),
                peek::<u64>(handle_at as usize),
                own_handle,
            )
        };
        if probe && horse >= 0x10000 {
            watch_horse(state, &ctx, rider, horse, rp);
            found.push((horse, rider));
        }
        // Spec 2026-12-07b/04 item 2: compared without the flickering bytes, at most 10 lines per rider and load.
        let (said, write) = state.logged.entry(rider).or_insert_with(|| RiderLines::new(load)).step(load, &key);
        if let Some(more) = said {
            log::info!("{}", horse_more_text(more));
        }
        if write {
            log::info!("horse_watch: another player's horse — {text}");
        }
        state.pending.insert(rider, rp);
        // A mount to come: the pending pair, or a kept message (whose pair is cleared).
        let mounting = rp == 5 || state.mount_waits.iter().any(|w| w.rider == rider && w.run_at.is_none());
        if !mounting {
            state.summoned.remove(&rider);
        }
        // Such a mount with the horse still parked: summon once, as soon as the rider is active (run 38's wrong place
        // came from an inactive rider) and the horse is alive (a dead horse would take the summon's flask-revive path on
        // the remote rider's inventory, 0x140659D10).
        let rider_active = peek::<u8>(rider + 0x1c8) & 0x10 != 0;
        let horse_alive = horse >= 0x10000 && peek::<i32>(peek::<usize>(peek::<usize>(horse + 0x190)) + 0x138) > 0;
        if mounting
            && horse >= 0x10000
            && peek::<u8>(horse + 0x20) != 0
            && rider_active
            && horse_alive
            && !state.summoned.contains(&rider)
            && crate::solo_rules::live_remote_horse_summon()
        {
            state.summoned.insert(rider);
            let rider_at = if probe { state.physics_at(rider, ctx.key) } else { None };
            if probe {
                fields_line(state, ctx.key, horse, rider, "before summon", rider_at, false);
            }
            let summoned = summon(base, rider, horse);
            if probe {
                fields_line(state, ctx.key, horse, rider, "after summon", rider_at, false);
            }
            if summoned {
                // Run 39: the summoned horse stayed inactive 5.5 s, until this game's next wanted-characters
                // list (packet 0x16, on the session's ~5 s timer) named it; send that list now.
                crate::join_speed::sync_now();
                log::info!("horse_watch: this game's character sync made due now (the horse joins its wanted list)");
                state.nudges.retain(|w| w.rider != rider);
                state.nudges.push(NudgeWatch {
                    rider,
                    handle: peek::<u64>(handle_at as usize),
                    at: std::time::Instant::now(),
                    block: block_of(horse),
                    nudges: 0,
                    retries: 0,
                });
            }
            state.after.push(After { rider, handle: peek::<u64>(handle_at as usize), at: Instant::now(), done: 0, rider_at });
        }
        // Spec 2026-12-28/09 decision 1c: out of its parking state but not active: only the permission is missing.
        if mounting && horse_alive && peek::<u8>(horse + BACKREAD) == 0 && !is_active(horse) && mount_real_branch(base) {
            set_ready(base, wcm, horse);
        }
    }
    if probe {
        forget_unseen(&mut state.horses, &found);
    }
    // A summoned horse, looked at again: where it is against its rider, and whether it is drawn.
    let mut keep = Vec::new();
    for a in std::mem::take(&mut state.after) {
        let Some(due) = CHECK_AT.get(a.done as usize) else { continue };
        if a.at.elapsed().as_secs_f32() < *due {
            keep.push(a);
            continue;
        }
        if check_writes(*due, probe) {
            let horse = lookup(wcm, a.handle);
            // The rider stored at the summon is read only while it is still in this frame's player set (a rider that
            // left or was rebuilt within the 5 s would be a freed copy): else `none`.
            let rider = if others.contains(&a.rider) { a.rider } else { 0 };
            log::info!(
                "horse_watch: {} s after the summon — horse {} (backread {}, +1C4 {:#x}); rider {}",
                secs_text(*due),
                chr_state(horse),
                peek::<u8>(horse + 0x20),
                peek::<u8>(horse + 0x1c4),
                chr_state(rider)
            );
            if probe {
                fields_line(state, ctx.key, horse, rider, &format!("at {} s", secs_text(*due)), a.rider_at, true);
            }
        }
        keep.push(After { done: a.done + 1, ..a });
    }
    state.after = keep;
    watch_summoned(state, &others, |handle| lookup(wcm, handle));
    mounts_seen(base, &others, state);
    jump_ons(base, &others, state);
    ride_traces(base, wcm, &others, state);
    riders_for_motion(base, wcm, main, &others);
    anchors(base, &others, state);
    ride_ends(base, wcm, &others);
}

/// Each summoned horse still watched: its handshake asked again on a block change and at [`NUDGE_AT`] while it stays
/// inactive and its rider mounts (live switch `horse_sync_nudge`), one line when it is active or the watch ends.
fn watch_summoned(state: &mut State, others: &[usize], lookup: impl Fn(u64) -> usize) {
    let nudge_on = crate::solo_rules::live_horse_sync_nudge();
    // A rider whose kept mount waits for its horse is still mounting.
    let waiting: Vec<usize> = state.mount_waits.iter().filter(|m| m.run_at.is_none()).map(|m| m.rider).collect();
    let result = |w: &NudgeWatch, outcome: WatchEnd, horse: usize| {
        if crate::door_watch::take_line(&RESULT_LOGS, RESULT_LINES, "horse_watch: summoned horse results") {
            log::info!("{}", result_line(w.handle, w.at.elapsed().as_millis(), w.nudges, outcome, horse));
        }
    };
    state.nudges.retain_mut(|w| {
        // A rider gone from the player set: nothing of it (or its horse) is read again, but the watch still says how it
        // ended (it was inactive at the last look, or the watch would have ended then).
        if !others.contains(&w.rider) {
            result(w, WatchEnd::RiderLeft, 0);
            return false;
        }
        let horse = lookup(w.handle);
        let elapsed = w.at.elapsed();
        let active = horse >= 0x10000 && peek::<u8>(horse + 0x1c8) & 0x10 != 0;
        let rp = peek::<i32>(peek::<usize>(w.rider + 0x18) + 0x84);
        let riding = peek::<i32>(ride_node(w.rider) + 0x50) == 3 || waiting.contains(&w.rider);
        let block_now = block_of(horse);
        let step = nudge_due(elapsed.as_secs_f32(), active, rp == 5 || riding, w.block, block_now, w.retries);
        match step {
            NudgeStep::Wait => {}
            NudgeStep::Active => {
                result(w, WatchEnd::Active, horse);
                return false;
            }
            NudgeStep::Ended => {
                result(w, if rp == 5 || riding { WatchEnd::TimeOver } else { WatchEnd::MountEnded }, horse);
                return false;
            }
            NudgeStep::BlockChanged | NudgeStep::Retry => {
                if nudge_on {
                    crate::join_speed::sync_now();
                    w.nudges += 1;
                    if crate::door_watch::take_line(&NUDGE_LOGS, NUDGE_LINES, "horse_watch: summoned horse nudges") {
                        let why = match (step, w.block, block_now) {
                            (NudgeStep::BlockChanged, Some(a), Some(b)) => format!("block change {a:#x} -> {b:#x}"),
                            _ => format!("at {:.1} s", elapsed.as_secs_f32()),
                        };
                        log::info!("horse_watch: summoned horse {:#x} nudged ({why}; ChrIns {horse:#x})", w.handle);
                    }
                }
            }
        }
        // Every retry already passed is used up by this ask (or by the switch being off), and the block is the new one.
        w.retries = retries_due(elapsed.as_secs_f32());
        if block_now.is_some() {
            w.block = block_now;
        }
        true
    });
}

// ---- docs/plans/2026-12-09b/07-riding-copies-in-place.md (PORT item 176) ------------------------------------------

/// Decision 3's probe: this game's player's whistle (PlayerIns +0x69C bit 5, the summon's special-effect state as the
/// game kept it last frame) rising is a use; [`WHISTLE_LOOK`] later its outcome (the own horse found and active).
const WHISTLE_BYTE: usize = 0x69c;
const WHISTLE_BIT: u8 = 0x20;
const WHISTLE_LOOK: Duration = Duration::from_millis(1500);
const WHISTLE_LINES_MAX: u32 = 20;
static WHISTLE_LINES: AtomicU32 = AtomicU32::new(0);
/// When this game's player last used the whistle (leave_watch's press line).
static WHISTLED: Mutex<Option<Instant>> = Mutex::new(None);

/// Whether this game's player used the whistle at or after `at`.
pub(crate) fn whistled_since(at: Instant) -> bool {
    WHISTLED.try_lock().is_ok_and(|w| w.is_some_and(|t| t >= at))
}

fn whistle_watch(state: &mut State, main: usize, own_handle: u64, lookup: impl Fn(u64) -> usize) {
    if !is_active(main) {
        state.whistle_bit = false;
        state.whistle_used = None;
        return;
    }
    let bit = peek::<u8>(main + WHISTLE_BYTE) & WHISTLE_BIT != 0;
    if bit && !state.whistle_bit {
        let now = Instant::now();
        state.whistle_used = Some((now, own_handle));
        if let Ok(mut w) = WHISTLED.lock() {
            *w = Some(now);
        }
    }
    state.whistle_bit = bit;
    let Some((at, handle)) = state.whistle_used else { return };
    if at.elapsed() < WHISTLE_LOOK {
        return;
    }
    state.whistle_used = None;
    let horse = if handle == 0 || handle == u64::MAX { 0 } else { lookup(handle) };
    let outcome = if is_active(horse) && peek::<u8>(horse + 0x20) == 0 { "summoned" } else { "refused" };
    if take_line(&WHISTLE_LINES, WHISTLE_LINES_MAX, "horse_watch: whistle lines") {
        log::info!(
            "melina_share: whistle used: outcome {outcome} (own horse {}), horse handle +0x950 {handle:#x}, {}, this player's ride node state {}; {}",
            if horse < 0x10000 { "not found".to_string() } else { chr_state(horse) },
            crate::flag_sync::whistle_flags_text(),
            peek::<i32>(ride_node(main) + NODE_STATE),
            crate::flag_sync::whistle_given_text()
        );
    }
}

/// The game's own main-player summon, for a remote rider about to mount.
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

// ---- docs/plans/2026-12-08/03-partners-never-blink-after-a-ride.md (PORT item 145) ----------------------------------
//
// Research (static analysis of 2.7.2.0, read-only): the 0x12 receive handler `0x140478580(rider copy, horse copy,
// message)` acts on the message kind (byte +0x38): 3 starts the mount (both ride nodes to 1 / 2, then 3 / 4), 5 finishes
// it (the ride module's +0x19E request: a rider node 3 -> 5, in the saddle), 6 starts the dismount (+0x19F: 5 -> 7) and
// 4 ends the ride (`motion::flip::KIND_*`). Only 4 and 6 open a ride end here. With both
// copies active a kind 4 sets the rider module's end request (`0x1404751B0`: +0x1A0 = 1) and the ride module's own update
// (`0x140475CE0`) ends both nodes on its next frame (`0x1404758A0` -> `0x1404771B0`). With the horse copy NOT active (in
// backread) a kind 4 only clears the pending pair (`0x1403F76A0(.., 0)`): the rider's node is left as it was. A rider node
// in raw state 5 runs the ride link `0x140479980` every frame, which hands the rider its horse's ground hit through the
// block-change step `0x1403F67E0` (lead (a), the spec's F2); the sync reader `0x1404DA000` hands it the sample's own. Two
// writers with different blocks re-base the copy each way every frame.

/// The 0x12 receive handler's entry: mov [rsp+20h],rbx; push rbp/rsi/rdi/r14/r15; lea rbp,[rsp-37h] (17 bytes, no
/// relative operand; no jump of the image lands inside them). rcx = the rider's copy, rdx = the horse's, r8 = the message.
const RIDE_MSG_OFFSET: usize = 0x1_4047_8580 - 0x1_4000_0000;
const RIDE_MSG_PROLOGUE: [u8; 17] = [0x48, 0x89, 0x5C, 0x24, 0x20, 0x55, 0x56, 0x57, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8D, 0x6C, 0x24, 0xC9];
/// The message's kind byte (`motion::flip::KIND_*`).
const RIDE_MSG_KIND: usize = 0x38;
/// A rider node's raw state while it dismounts (after kind 6): seen with no end read, it opens a dismount end.
const NODE_DISMOUNTING: i32 = 7;
/// A rider node's raw state in the saddle (after kind 5).
const NODE_SADDLED: i32 = 5;
/// The ride module's end request (`mov byte [rcx+1A0h],1; ret`), what the game's own receive calls for a ride end with
/// both copies active; the ride module's update ends both nodes on its next frame.
const RIDE_END_REQUEST_OFFSET: usize = 0x1_4047_51b0 - 0x1_4000_0000;
const RIDE_END_REQUEST_PROLOGUE: [u8; 8] = [0xC6, 0x81, 0xA0, 0x01, 0x00, 0x00, 0x01, 0xC3];
/// The ride module in the module container, its node, the node's state and owner.
const RIDE_MODULE: usize = 0xe8;
const NODE_STATE: usize = 0x50;
const NODE_OWNER: usize = 0x10;
/// The FieldInsHandle of the node's partner.
const NODE_PARTNER: usize = 0x18;

/// One 0x12 message as the hook saw it.
#[derive(Clone, Copy)]
struct RideMsg {
    rider: usize,
    horse: usize,
    kind: u8,
    at: Instant,
}

/// Messages seen by the hook, taken each frame (at most [`RIDE_MSGS_MAX`] kept between frames).
static RIDE_MSGS: Mutex<Vec<RideMsg>> = Mutex::new(Vec::new());
const RIDE_MSGS_MAX: usize = 32;
static RIDE_MSG_HOOKED: AtomicBool = AtomicBool::new(false);

/// A remote rider after a ride-end message: what F2 and the flip lines need of it.
#[derive(Clone, Copy)]
struct RideTrack {
    kind: u8,
    at: Instant,
    /// Its ride end and mounts since ([`ride_clock`] times).
    ends: unseamless_core::motion::flip::RideEnds,
    /// Frames its current block word has differed from its horse's.
    disagree: u32,
    /// When the end request was made, and whether its result was logged.
    requested: Option<Instant>,
    checked: bool,
}

/// The last message per rider copy (game thread only; read by partner_motion's flip lines).
static RIDES: Mutex<Option<HashMap<usize, RideTrack>>> = Mutex::new(None);

/// A ride-end track is dropped this long after its message.
const TRACK_FOR: Duration = Duration::from_secs(30);
/// The ride-end and resync lines a session: their own budget, so ordinary dismounts never use up the flip lines.
const RIDE_LINES_MAX: u32 = 40;
static RIDE_LINES: AtomicU32 = AtomicU32::new(0);

fn ride_line() -> bool {
    take_line(&RIDE_LINES, RIDE_LINES_MAX, "horse_watch: ride end lines")
}

/// The clock of [`RideTrack::ends`]: time since the hook was installed.
static RIDE_CLOCK: OnceLock<Instant> = OnceLock::new();

fn ride_clock(at: Instant) -> Duration {
    at.saturating_duration_since(*RIDE_CLOCK.get_or_init(Instant::now))
}
/// The end request's result is logged this long after it.
const REQUEST_CHECK: Duration = Duration::from_secs(1);

fn install_ride_msg(base: usize) {
    let _ = ride_clock(Instant::now());
    let site = base + RIDE_MSG_OFFSET;
    if !code_reads(site, &RIDE_MSG_PROLOGUE) {
        log::warn!("horse_watch: the ride message handler reads differently at {site:#x} - not hooked (no ride-end lines or ride-end resync)");
        return;
    }
    // SAFETY: a byte-checked function entry with no relative operand in the 17 moved bytes; the callback reads three
    // entry registers and one byte of the message, and stores them (try_lock, never blocking the caller).
    let hook = unsafe {
        crate::hook::place_jmp_back(
            "horse_watch: RIDE_MSG_OFFSET",
            site,
            |regs: *mut ilhook::x64::Registers| {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| on_ride_msg(regs)));
            },
            ilhook::x64::CallbackOption::None,
            ilhook::x64::HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            RIDE_MSG_HOOKED.store(true, Ordering::Relaxed);
            let _ = mount_code_ok(base);
            log::info!("horse_watch: the ride message handler hooked at {site:#x} (ride ends of remote riders, spec 2026-12-08/03)");
        }
        Err(e) => log::warn!("horse_watch: the ride message handler hook failed: {e:?} (no ride-end lines or ride-end resync)"),
    }
}

/// On entry to the 0x12 handler: the rider, the horse and the kind are kept for the next frame. Spec 2026-12-28/09: a ride
/// message read with either copy asleep (or behind others still waiting for that rider) is kept whole for [`mount_waits`],
/// and a mount this game has already is turned into a finish, which does nothing for a rider in the saddle (the receive
/// would play the jump-on again). Atomics only.
fn on_ride_msg(regs: *mut ilhook::x64::Registers) {
    use unseamless_core::motion::flip::{KIND_DISMOUNT, KIND_MOUNT, KIND_SADDLED};
    let base = BASE.load(Ordering::Relaxed);
    let keep = !REPLAYING.load(Ordering::Relaxed) && mount_real_branch(base);
    let lines = crate::solo_rules::live_copy_flip_watch() || crate::solo_rules::live_ride_end_resync();
    if !lines && !keep {
        return;
    }
    // SAFETY: ilhook's saved registers of this call (read only).
    let r = unsafe { &*regs };
    let msg = r.r8 as usize;
    if msg < 0x10000 {
        return;
    }
    let (rider, horse) = (r.rcx as usize, r.rdx as usize);
    let mut kind = peek::<u8>(msg + RIDE_MSG_KIND);
    if keep && rider >= 0x10000 && horse >= 0x10000 && (KIND_MOUNT..=KIND_DISMOUNT).contains(&kind) {
        // The receive's own test of both copies (`0x1403F2AE0`: +0x1C8 bit 4): a copy not active takes its "pending" path.
        let both = is_active(rider) && is_active(horse);
        if !both || (kind != KIND_MOUNT && WAITING.iter().any(|w| w.load(Ordering::Relaxed) == rider)) {
            keep_ride_msg(rider, horse, kind, msg);
        } else if kind == KIND_MOUNT && mount_known_here(rider, horse) {
            // SAFETY: the kind byte of the message the receive loop just read into its own buffer (the loop does not look at it
            // again; the next message overwrites it).
            unsafe { ((msg + RIDE_MSG_KIND) as *mut u8).write_volatile(KIND_SADDLED) };
            kind = KIND_SADDLED;
            MOUNTS_KNOWN.fetch_add(1, Ordering::Relaxed);
        }
    }
    // The lines, the ride-end watch and the jump-on watch.
    if let Ok(mut q) = RIDE_MSGS.try_lock()
        && q.len() < RIDE_MSGS_MAX
    {
        q.push(RideMsg { rider, horse, kind, at: Instant::now() });
    }
}

/// Whether this game shows that rider in the saddle of that very horse already (reads only; both copies active).
fn mount_known_here(rider: usize, horse: usize) -> bool {
    let node = ride_node(rider);
    node >= 0x10000 && unseamless_core::motion::flip::mount_known(peek::<i32>(node + NODE_STATE), peek::<u64>(node + NODE_PARTNER) == peek::<u64>(horse + 8))
}

/// The ride node of an active character and its raw state (`None`: no node, or not a ride node).
fn node_of(base: usize, chr: usize) -> Option<(usize, i32)> {
    if !is_active(chr) {
        return None;
    }
    let module = peek::<usize>(peek::<usize>(chr + MODULES) + RIDE_MODULE);
    let node = peek::<usize>(module + 0x10);
    (module >= 0x10000 && node >= 0x10000 && peek::<usize>(node) == base + RIDE_NODE_VTABLE).then(|| (node, peek::<i32>(node + NODE_STATE)))
}

/// The partner a ride node names, through the game's own lookup (`None`: none, or the lookup does not read as charted).
fn partner_of(base: usize, node: usize) -> Option<usize> {
    if node < 0x10000 || !code_reads(base + PARTNER_OFFSET, &PARTNER_HEAD) || ready_world().is_none() {
        return None;
    }
    // SAFETY: the byte-checked partner lookup the game itself uses on a ride node (WorldChrMan is non-null), game thread.
    let horse = unsafe { std::mem::transmute::<usize, extern "win64" fn(usize) -> usize>(base + PARTNER_OFFSET)(node) };
    (horse >= 0x10000).then_some(horse)
}

/// Whether a horse copy is parked: not active, or in backread.
fn parked(horse: usize) -> bool {
    !is_active(horse) || peek::<u32>(horse + BACKREAD) & 0xff != 0
}

/// The ride module of a remote rider copy linked to a horse, and its node's raw state: only when its node is a ride node in a
/// rider state and owned by it, with its partner (if any) a ride node owned by that horse. `Err` names why not.
fn linked_ride_module(base: usize, rider: usize) -> Result<(usize, i32), &'static str> {
    let Some((node, raw)) = node_of(base, rider) else { return Err("no ride node") };
    if !unseamless_core::motion::flip::rider_state(raw) {
        return Err("not linked to a horse");
    }
    if peek::<usize>(node + NODE_OWNER) != rider {
        return Err("the ride node is not the rider's");
    }
    if let Some(horse) = partner_of(base, node) {
        let horse_node = ride_node(horse);
        if horse_node < 0x10000 || peek::<usize>(horse_node) != base + RIDE_NODE_VTABLE || peek::<usize>(horse_node + NODE_OWNER) != horse {
            return Err("the horse's ride node does not read as this ride's");
        }
    }
    Ok((peek::<usize>(peek::<usize>(rider + MODULES) + RIDE_MODULE), raw))
}

/// The game's own ride end for a remote rider copy still linked to its horse (F2): the end request the game's receive
/// makes for a ride end with both copies active. `Err` names why not.
fn request_ride_end(base: usize, rider: usize) -> Result<i32, &'static str> {
    if !code_reads(base + RIDE_END_REQUEST_OFFSET, &RIDE_END_REQUEST_PROLOGUE) {
        return Err("the ride end request does not read as charted");
    }
    let (module, raw) = linked_ride_module(base, rider)?;
    // SAFETY: the byte-checked one-byte setter the game's own 0x12 receive calls on a rider's ride module, game thread.
    unsafe { std::mem::transmute::<usize, extern "win64" fn(usize)>(base + RIDE_END_REQUEST_OFFSET)(module) };
    Ok(raw)
}

/// The four block words of a character.
fn words_of(chr: usize) -> [u32; 4] {
    [peek::<u32>(chr + BLOCK_ID), peek::<u32>(chr + BLOCK_ID_OVERRIDE), peek::<u32>(chr + BLOCK_ORIGIN_OVERRIDE), peek::<u32>(chr + BLOCK_ORIGIN)]
}

/// `words a/b/c/d chunk (x, y, z)` of a character.
fn words_text(chr: usize) -> String {
    let w = words_of(chr);
    let chunk = [peek::<f32>(chr + CHUNK_POSITION), peek::<f32>(chr + CHUNK_POSITION + 4), peek::<f32>(chr + CHUNK_POSITION + 8)];
    format!("words {:#x}/{:#x}/{:#x}/{:#x} chunk {}", w[0], w[1], w[2], w[3], pos_text(Some(chunk)))
}

/// One character for the ride lines: words, chunk, active, backread, and the position when active.
fn ride_chr_text(chr: usize) -> String {
    if chr < 0x10000 {
        return "none".to_string();
    }
    let at = if is_active(chr) { chr_state(chr) } else { "not active".to_string() };
    format!("{} +0x20 {:#x} +1C8 {:#x}, {at}", words_text(chr), peek::<u32>(chr + BACKREAD), peek::<u8>(chr + FLAGS_1C8))
}

/// For partner_motion's flip lines (game thread): a copy's ride node state and the horse it names, or `none`.
pub(crate) fn ride_link_text(chr: usize) -> String {
    let base = BASE.load(Ordering::Relaxed);
    let Some((node, raw)) = node_of(base, chr) else { return "ride node none".to_string() };
    let horse = partner_of(base, node).unwrap_or(0);
    let age = crate::partner_motion::horse_apply_age_ms(peek::<u64>(horse + 8)).map_or_else(|| "?".to_string(), |a| format!("{a} ms"));
    format!("ride node state {raw}, partner horse {} (last 0x04 apply {age} ago)", ride_chr_text(horse))
}

/// For partner_motion's flip lines: the last 0x12 message of a rider copy (`kind {k} {ms} ms ago`), or `none`.
pub(crate) fn last_ride_text(chr: usize) -> String {
    RIDES
        .try_lock()
        .ok()
        .and_then(|r| r.as_ref().and_then(|m| m.get(&chr).map(|t| format!("kind {} {} ms ago", t.kind, t.at.elapsed().as_millis()))))
        .unwrap_or_else(|| "none".to_string())
}

/// partner_motion's correction of a flipping copy (F3's first step, game thread): the game's own ride end, when the copy
/// is still linked to a horse copy that is parked or whose ride ended (a ride-end message within [`TRACK_FOR`] and no
/// mount since). Returns what was done.
pub(crate) fn correct_ride_link(chr: usize) -> String {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 || !lookup_ok() {
        return "not done (the lookup is not ready)".to_string();
    }
    let Some((node, raw)) = node_of(base, chr) else { return "nothing to correct (no ride node)".to_string() };
    if !unseamless_core::motion::flip::rider_state(raw) {
        return format!("nothing to correct (ride node state {raw}: not linked to a horse)");
    }
    let horse_parked = partner_of(base, node).is_none_or(parked);
    let ended = RIDES.try_lock().ok().and_then(|r| r.as_ref().and_then(|m| m.get(&chr).map(|t| t.ends.open().is_some())));
    if !horse_parked && ended != Some(true) {
        return format!("not done (ride node state {raw} with its horse active and no ride end read: the owner may still ride)");
    }
    match request_ride_end(base, chr) {
        Ok(raw) => format!("the rider was unlinked from its horse through the game's own ride end (ride node state {raw})"),
        Err(why) => format!("not done ({why})"),
    }
}

/// Each frame (inside [`frame`]): the messages the hook kept, the ride-end lines, and F2 for riders still linked.
fn ride_ends(base: usize, wcm: usize, others: &[usize]) {
    let watch = crate::solo_rules::live_copy_flip_watch();
    let resync = crate::solo_rules::live_ride_end_resync();
    let msgs: Vec<RideMsg> = RIDE_MSGS.try_lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
    let Ok(mut rides) = RIDES.try_lock() else { return };
    let rides = rides.get_or_insert_with(HashMap::new);
    rides.retain(|r, t| others.contains(r) && t.at.elapsed() < TRACK_FOR);
    if !watch && !resync {
        rides.clear();
        return;
    }
    let fresh = |kind: u8, at: Instant| RideTrack {
        kind,
        at,
        ends: unseamless_core::motion::flip::RideEnds::default(),
        disagree: 0,
        requested: None,
        checked: false,
    };
    // A ride end opened this frame: (rider, kind, the horse in the message or 0 when seen from the node).
    let mut opened: Vec<(usize, u8, usize)> = Vec::new();
    for m in msgs {
        if !others.contains(&m.rider) {
            continue;
        }
        let t = rides.entry(m.rider).or_insert_with(|| fresh(m.kind, m.at));
        t.kind = m.kind;
        t.at = m.at;
        if t.ends.note(m.kind, ride_clock(m.at)) {
            *t = RideTrack { disagree: 0, requested: None, checked: false, ..*t };
            opened.push((m.rider, m.kind, m.horse));
        }
    }
    // A rider node seen dismounting (raw 7) with no end open: the dismount's message was not read here (a horse copy
    // stashed when it came, or none sent); it opens a dismount end as kind 6 would.
    for &rider in others {
        if rides.get(&rider).is_some_and(|t| t.ends.open().is_some()) {
            continue;
        }
        if node_of(base, rider).is_some_and(|(_, raw)| raw == NODE_DISMOUNTING) {
            let now = Instant::now();
            let t = rides.entry(rider).or_insert_with(|| fresh(unseamless_core::motion::flip::KIND_DISMOUNT, now));
            if t.ends.note(unseamless_core::motion::flip::KIND_DISMOUNT, ride_clock(now)) {
                *t = RideTrack { at: now, disagree: 0, requested: None, checked: false, ..*t };
                opened.push((rider, unseamless_core::motion::flip::KIND_DISMOUNT, 0));
            }
        }
    }
    for (rider, kind, msg_horse) in opened {
        if watch && ride_line() {
            let pgd = peek::<usize>(rider + 0x580);
            let handle = peek::<u64>(pgd + 0x950);
            let horse = if pgd >= 0x10000 { lookup_in(base, wcm, handle) } else { 0 };
            let age = crate::partner_motion::horse_apply_age_ms(handle).map_or_else(|| "?".to_string(), |a| format!("{a} ms"));
            let rate = crate::partner_motion::horse_apply_rate(handle).map_or_else(|| "?".to_string(), |r| format!("{r:.0}/s"));
            let from = if msg_horse == 0 {
                "seen from its ride node in the dismount state, no message read".to_string()
            } else {
                format!("message kind {kind}, horse in the message {msg_horse:#x}")
            };
            log::info!(
                "horse_watch: ride end of rider {:#x} ({from}) - rider {}; its horse {:#x} {}; the horse's 0x04 applies {rate}, last {age} ago",
                peek::<u64>(rider + 8),
                ride_chr_text(rider),
                handle,
                ride_chr_text(horse)
            );
        }
    }
    for (&rider, t) in rides.iter_mut() {
        let Some((end_at, dismount)) = t.ends.open() else { continue };
        let node = node_of(base, rider);
        let linked = node.is_some_and(|(_, raw)| unseamless_core::motion::flip::rider_state(raw));
        if let Some(at) = t.requested {
            if !t.checked && at.elapsed() >= REQUEST_CHECK {
                t.checked = true;
                if watch && ride_line() {
                    log::info!(
                        "horse_watch: ride end resync of rider {:#x}: ride node state now {}, still linked {linked}, flipping {}",
                        peek::<u64>(rider + 8),
                        node.map_or_else(|| "?".to_string(), |(_, raw)| raw.to_string()),
                        crate::partner_motion::copy_flipping(rider).map_or_else(|| "?".to_string(), |f| f.to_string())
                    );
                }
            }
            continue;
        }
        let pgd = peek::<usize>(rider + 0x580);
        let horse = if pgd >= 0x10000 { lookup_in(base, wcm, peek::<u64>(pgd + 0x950)) } else { 0 };
        let horse_block = if horse >= 0x10000 { peek::<u32>(horse + BLOCK_ID) } else { u32::MAX };
        let words = words_of(rider);
        t.disagree = if linked && horse_block != u32::MAX && words[0] != u32::MAX && words[0] != horse_block { t.disagree + 1 } else { 0 };
        // In the saddle of an active horse copy: the owner may still ride (the horse the node names, else its own).
        let riding = node.is_some_and(|(n, raw)| raw == NODE_SADDLED && partner_of(base, n).or((horse >= 0x10000).then_some(horse)).is_some_and(|h| !parked(h)));
        let view = unseamless_core::motion::flip::RideEndView {
            linked,
            riding,
            dismount,
            since_end: ride_clock(Instant::now()).saturating_sub(end_at),
            mounted_since: t.ends.mounted_since,
            pending_mount: peek::<i32>(peek::<usize>(rider + 0x18) + 0x84) == 5,
            disagree: unseamless_core::motion::flip::words_disagree(words, horse_block, t.disagree),
            flipping: crate::partner_motion::copy_flipping(rider).unwrap_or(false),
            dismount_waits: crate::solo_rules::live_dismount_waits(),
        };
        if !resync || !unseamless_core::motion::flip::ride_end_resync_due(&view) {
            continue;
        }
        t.requested = Some(Instant::now());
        let done = request_ride_end(base, rider);
        if watch && ride_line() {
            log::info!(
                "horse_watch: ride end resync of rider {:#x}: still linked to its horse {} ms after the ride end ({}; words disagree with the horse's block {} frames; flip watch {}; dismount_waits {}; horse {}) - {}",
                peek::<u64>(rider + 8),
                view.since_end.as_millis(),
                if dismount { "a dismount start" } else { "an end" },
                t.disagree,
                if view.flipping { "flipping" } else { "not flipping" },
                if view.dismount_waits { "on" } else { "off" },
                if horse >= 0x10000 && parked(horse) { "parked" } else { "active or none" },
                match done {
                    Ok(raw) => format!("unlinked through the game's own ride end (ride node state {raw})"),
                    Err(why) => format!("not done ({why})"),
                }
            );
        }
    }
}

// ---- docs/plans/2026-12-28/09-a-partners-mount-plays-the-mount.md (PORT item 194) -------------------------------------
//
// Research (static analysis of 2.7.2.0, read-only). The summon `0x14065ACB0` with its mount byte 0 (r9) places the horse,
// clears its backread and plays the horse's summon event (20000); it never reads the pending pair. The 0x12 receive tests
// both copies active (`0x1403F2AE0`: +0x1C8 bit 4) and reads only the message's own fields (+0x4 and +0x10 the rider's and
// horse's places, +0x1C and +0x20 their turns, +0x34, the kind +0x38), so a kept copy of those 0x3C bytes can be run through
// it. With a copy asleep a kind 3 stores the pending pair (rider 5, horse 6), a kind 4 clears it, 5 and 6 do nothing; the
// horse's activation step consumes the pair at once (`0x1404752F0` -> `0x140475990`): both in the saddle, no jump-on. The
// horse sleeps only because its "ready" bit (`0x1404DB860`, tested by the activation `0x1403F8800`) waits for a permission
// from its owner (packet 0x17 -> `0x1404DB980`: a handle and one authority byte); the game sets the same bit itself for a
// character it generates, through `0x1404DF6A0`, which this module calls too. A finish asked for a rider in the saddle does
// nothing (`0x140475720`: only from raw 3), and the ride module forgets every request at its next update.

/// The game's "ready" setter `(the character sync, &p2p handle, authority)`: push rdi; sub rsp,40h; mov qword [rsp+20h],-2.
/// Called, not hooked; it copies the handle and tests the index and the set itself.
const READY_BIT_OFFSET: usize = 0x1_404d_f6a0 - 0x1_4000_0000;
const READY_BIT_PROLOGUE: [u8; 15] = [0x40, 0x57, 0x48, 0x83, 0xEC, 0x40, 0x48, 0xC7, 0x44, 0x24, 0x20, 0xFE, 0xFF, 0xFF, 0xFF];
/// WorldChrMan's character sync, and a character's p2p handle (8 bytes; its second word -1: none).
const WCM_CHR_SYNC: usize = 0x1_e5e0;
const CHR_P2P_HANDLE: usize = 0x70;
/// The ride module's finish / dismount request `(module, dl)`: dl not 0 sets +0x19E (raw 3 -> 5 at its next update).
const FINISH_REQUEST_OFFSET: usize = 0x1_4047_5190 - 0x1_4000_0000;
const FINISH_REQUEST_PROLOGUE: [u8; 12] = [0x84, 0xD2, 0x74, 0x08, 0xC6, 0x81, 0x9E, 0x01, 0x00, 0x00, 0x01, 0xC3];
/// The 0x12 receive's clear/store of the pending pair `(rider, horse, store)` (the receive's own call for a parked
/// mount or end): mov r10,[rcx+18h]; xor eax,eax; test rdx,rdx; je (short). Read-only guard: called, not hooked.
const PENDING_PAIR_OFFSET: usize = 0x1_403f_76a0 - 0x1_4000_0000;
const PENDING_PAIR_PROLOGUE: [u8; 11] = [0x4C, 0x8B, 0x51, 0x18, 0x33, 0xC0, 0x48, 0x85, 0xD2, 0x74, 0x06];

/// The four functions this spec calls read as charted (looked at once, at the hook's install).
static MOUNT_CODE: OnceLock<bool> = OnceLock::new();

fn mount_code_ok(base: usize) -> bool {
    *MOUNT_CODE.get_or_init(|| {
        let ok = code_reads(base + READY_BIT_OFFSET, &READY_BIT_PROLOGUE)
            && code_reads(base + FINISH_SEND_OFFSET, &FINISH_SEND_PROLOGUE)
            && code_reads(base + PENDING_PAIR_OFFSET, &PENDING_PAIR_PROLOGUE)
            && code_reads(base + FINISH_REQUEST_OFFSET, &FINISH_REQUEST_PROLOGUE);
        if !ok {
            log::warn!("mount: one of the four ride functions reads differently - a partner's mount seats it at once, as in build 27");
        }
        ok
    })
}

/// Live switch `mount_real_branch`, with the receive's hook in and the four functions as charted.
fn mount_real_branch(base: usize) -> bool {
    base != 0 && RIDE_MSG_HOOKED.load(Ordering::Relaxed) && crate::solo_rules::live_mount_real_branch() && mount_code_ok(base)
}

/// The bytes of a 0x12 message the receive reads (up to the kind at +0x38), as u32 words.
const KEPT_WORDS: usize = 15;
const KEPT_SLOTS: usize = 16;
/// A kept message older than this when the frame takes it (left over from before a load or a session's end) is dropped.
const KEPT_MAX: Duration = Duration::from_secs(2);

/// One kept message (written by the hook, taken by the frame): `state` 0 free, 1 being written, 2 ready; `seq` its order.
struct KeptSlot {
    state: AtomicU32,
    seq: AtomicU32,
    rider: AtomicUsize,
    horse: AtomicUsize,
    kind: AtomicU32,
    at_ms: std::sync::atomic::AtomicU64,
    words: [AtomicU32; KEPT_WORDS],
}

impl KeptSlot {
    const fn new() -> Self {
        Self {
            state: AtomicU32::new(0),
            seq: AtomicU32::new(0),
            rider: AtomicUsize::new(0),
            horse: AtomicUsize::new(0),
            kind: AtomicU32::new(0),
            at_ms: std::sync::atomic::AtomicU64::new(0),
            words: [const { AtomicU32::new(0) }; KEPT_WORDS],
        }
    }
}

static KEPT: [KeptSlot; KEPT_SLOTS] = [const { KeptSlot::new() }; KEPT_SLOTS];
static KEPT_SEQ: AtomicU32 = AtomicU32::new(0);
/// Set while this module runs a kept message through the receive (its hook keeps nothing then).
static REPLAYING: AtomicBool = AtomicBool::new(false);
/// The riders with a kept mount, or kept messages behind it (0: none), for the hook.
static WAITING: [AtomicUsize; 8] = [const { AtomicUsize::new(0) }; 8];
/// Mounts turned away because this game shows that ride already (since the last line).
static MOUNTS_KNOWN: AtomicU32 = AtomicU32::new(0);
/// The mount lines of a session.
const MOUNT_LINES_MAX: u32 = 200;
static MOUNT_LINES: AtomicU32 = AtomicU32::new(0);
/// The ride trace lines of a session.
const TRACE_LINES_MAX: u32 = 300;
static TRACE_LINES: AtomicU32 = AtomicU32::new(0);
/// A rider's nodes are traced this long after a 0x12 message.
const TRACE_FOR: Duration = Duration::from_secs(2);

/// From the hook (atomics only): a free slot takes the message's bytes.
fn keep_ride_msg(rider: usize, horse: usize, kind: u8, msg: usize) {
    for s in &KEPT {
        if s.state.compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed).is_err() {
            continue;
        }
        s.seq.store(KEPT_SEQ.fetch_add(1, Ordering::Relaxed), Ordering::Relaxed);
        s.rider.store(rider, Ordering::Relaxed);
        s.horse.store(horse, Ordering::Relaxed);
        s.kind.store(u32::from(kind), Ordering::Relaxed);
        s.at_ms.store(crate::net_watch::mono_ms(), Ordering::Relaxed);
        for (i, w) in s.words.iter().enumerate() {
            w.store(peek::<u32>(msg + i * 4), Ordering::Relaxed);
        }
        s.state.store(2, Ordering::Release);
        return;
    }
}

/// A kept message as the frame takes it.
struct Kept {
    seq: u32,
    rider: usize,
    horse: usize,
    kind: u8,
    age: Duration,
    words: [u32; KEPT_WORDS],
}

/// The messages kept since the last frame, in the order they came.
fn take_kept() -> Vec<Kept> {
    let mut kept = Vec::new();
    for s in &KEPT {
        if s.state.load(Ordering::Acquire) != 2 {
            continue;
        }
        kept.push(Kept {
            seq: s.seq.load(Ordering::Relaxed),
            rider: s.rider.load(Ordering::Relaxed),
            horse: s.horse.load(Ordering::Relaxed),
            kind: s.kind.load(Ordering::Relaxed) as u8,
            age: Duration::from_millis(crate::net_watch::mono_ms().saturating_sub(s.at_ms.load(Ordering::Relaxed))),
            words: std::array::from_fn(|i| s.words[i].load(Ordering::Relaxed)),
        });
        s.state.store(0, Ordering::Release);
    }
    kept.sort_by_key(|k| k.seq);
    kept
}

/// A mount read with a copy asleep.
struct MountWait {
    rider: usize,
    horse: usize,
    handle: u64,
    /// The load it was read in ([`load_tag`]): another one drops it.
    load: u32,
    words: [u32; KEPT_WORDS],
    at: Instant,
    already_riding: bool,
    prepared: bool,
    /// When the mount ran (or the game seated a partner who rode already); then only `later` is left to do.
    run_at: Option<Instant>,
    /// The ride's messages read meanwhile: kind, how long after the mount.
    later: std::collections::VecDeque<(u8, Duration)>,
}

/// A kept mount that ran, watched until the rider sits.
struct MountSeen {
    rider: usize,
    /// The mount's own time, and when it ran here.
    mount: Instant,
    run: Instant,
    anim: (i32, u32),
    /// The jump-on's time went back this long after the run (from, to, ms after the run): the event started it again.
    cut: Option<(u32, u32, u128)>,
}

/// A remote rider in the jump-on.
struct JumpOn {
    since: Instant,
    ended: bool,
    asked: bool,
}

/// A rider's ride nodes traced after a 0x12 message.
struct RideTrace {
    rider: usize,
    until: Instant,
    /// Rider node, horse node, rider animation, horse animation.
    last: (i32, i32, i32, i32),
}

/// The ride node state of an active character, or -1.
fn node_raw(base: usize, chr: usize) -> i32 {
    node_of(base, chr).map_or(-1, |(_, raw)| raw)
}

/// A horse copy's current animation id, or -1 when it is not active.
fn horse_anim(horse: usize) -> i32 {
    if is_active(horse) { crate::partner_motion::anim_of_active(horse).0 } else { -1 }
}

/// Runs a kept message through the game's own 0x12 receive (game thread), with `kind` in place of its own.
fn replay(base: usize, rider: usize, horse: usize, words: &[u32; KEPT_WORDS], kind: u8) {
    #[repr(C, align(16))]
    struct Msg([u32; 16]);
    let mut m = Msg([0; 16]);
    m.0[..KEPT_WORDS].copy_from_slice(words);
    // The kind is the low byte of word 14 (+0x38).
    m.0[14] = (m.0[14] & !0xff) | u32::from(kind);
    REPLAYING.store(true, Ordering::Relaxed);
    // SAFETY: the game's own 0x12 receive (byte-checked at install, its hook in place: [`mount_real_branch`]), called on the
    // game thread with the argument order the receive loop uses (rider copy, horse copy, message); both copies are this
    // frame's (the rider in the player set, the horse its handle's lookup), and the message is a local copy of the fields it
    // reads.
    unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, usize, *mut Msg) -> u8>(base + RIDE_MSG_OFFSET)(rider, horse, &mut m) };
    REPLAYING.store(false, Ordering::Relaxed);
}

/// The game's own pending-pair call (its bytes were checked before any mount was kept): `store` true puts the pair back (what the receive does for a parked mount).
fn pending_pair(base: usize, rider: usize, horse: usize, store: bool) {
    // The setter reads the rider's ride data without a test when it clears.
    if peek::<usize>(rider + 0x18) < 0x10000 || horse < 0x10000 {
        return;
    }
    // SAFETY: the byte-checked setter ([`mount_real_branch`]) the game's 0x12 receive calls on the same two copies, on the
    // game thread.
    unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, usize, u8)>(base + PENDING_PAIR_OFFSET)(rider, horse, u8::from(store)) };
}

/// Puts the pending pair of a waiting mount back on the copies there are now; false: they are gone, or another load.
fn give_pair_back(base: usize, wcm: usize, others: &[usize], w: &MountWait, load: u32) -> bool {
    let horse = if w.load == load && others.contains(&w.rider) { lookup_in(base, wcm, w.handle) } else { 0 };
    if horse >= 0x10000 {
        pending_pair(base, w.rider, horse, true);
    }
    horse >= 0x10000
}

/// Decision 1c: this horse copy's "ready" bit, as the owner's packet 0x17 sets it, with authority 0 (the horse is the
/// partner's). Setting it again changes nothing.
fn set_ready(base: usize, wcm: usize, horse: usize) {
    let sync = peek::<usize>(wcm + WCM_CHR_SYNC);
    let handle = peek::<u64>(horse + CHR_P2P_HANDLE);
    if sync < 0x10000 || (handle >> 32) as u32 == u32::MAX {
        return;
    }
    // SAFETY: the byte-checked setter ([`mount_real_branch`]) with the object and shapes of the game's own call for a
    // character it generates (0x1404BC610), on a local copy of the handle, game thread.
    unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, *const u64, u8)>(base + READY_BIT_OFFSET)(sync, &handle, 0) };
}

fn mount_line() -> bool {
    take_line(&MOUNT_LINES, MOUNT_LINES_MAX, "horse_watch: mount lines")
}

/// The session is over: nothing kept of any ride (the copies are gone).
fn forget_rides() {
    for w in &WAITING {
        w.store(0, Ordering::Relaxed);
    }
    if let Ok(mut guard) = STATE.lock()
        && let Some(state) = guard.as_mut()
    {
        state.mount_waits.clear();
        state.finish_on_foot.clear();
        state.mounts_seen.clear();
        state.jump_ons.clear();
        state.anchors.clear();
    }
}

/// Each frame, before any summon (decision 1): the kept messages taken, each waiting mount one step on ([`flip::mount_plan`]),
/// and the messages behind a mount that ran ([`flip::kept_step`]).
fn mount_waits(base: usize, wcm: usize, others: &[usize], state: &mut State, load: u32) {
    use unseamless_core::motion::flip::{self, KeptStep, MountPlan};
    let on = mount_real_branch(base);
    let State { mount_waits: waits, finish_on_foot, mounts_seen: seen, .. } = state;
    let kept = take_kept();
    if !on {
        // Switched off in the middle of a wait: the pair goes back, build 27's way.
        for w in waits.drain(..).filter(|w| w.prepared && !w.already_riding && w.run_at.is_none()) {
            give_pair_back(base, wcm, others, &w, load);
        }
        finish_on_foot.clear();
    }
    finish_on_foot.retain(|r, t| others.contains(r) && t.elapsed() <= flip::ALREADY_RIDING);
    for k in kept {
        if !on || !others.contains(&k.rider) || k.age > KEPT_MAX {
            continue;
        }
        let at = Instant::now().checked_sub(k.age).unwrap_or_else(Instant::now);
        let waiting = waits.iter().position(|w| w.rider == k.rider);
        if k.kind == flip::KIND_MOUNT {
            // A new mount takes the place of the one waiting; a finish just before it says that the partner rode already.
            let before = waiting.map(|i| waits.remove(i)).and_then(|w| {
                w.later.back().filter(|(kind, _)| *kind == flip::KIND_SADDLED).map(|(_, gap)| w.at + *gap)
            });
            let finish = finish_on_foot.remove(&k.rider).or(before);
            let already_riding = flip::already_riding(finish.map(|t| at.saturating_duration_since(t)), node_raw(base, k.rider));
            let handle = peek::<u64>(peek::<usize>(k.rider + 0x580) + 0x950);
            waits.push(MountWait {
                rider: k.rider,
                horse: k.horse,
                handle,
                load,
                words: k.words,
                at,
                already_riding,
                prepared: false,
                run_at: None,
                later: std::collections::VecDeque::new(),
            });
        } else if let Some(i) = waiting {
            let w = &mut waits[i];
            w.later.push_back((k.kind, at.saturating_duration_since(w.at)));
        } else if k.kind == flip::KIND_SADDLED {
            finish_on_foot.insert(k.rider, at);
        }
    }
    let known = MOUNTS_KNOWN.swap(0, Ordering::Relaxed);
    if known > 0 && mount_line() {
        log::info!("mount: {known} mounts sent again for a partner this game already shows in the saddle - left as it is");
    }
    waits.retain_mut(|w| {
        let present = w.load == load && others.contains(&w.rider) && lookup_in(base, wcm, w.handle) == w.horse;
        if !present {
            // The horse copy was made again meanwhile (the rider is still here): the new one gets the pair.
            if w.prepared && !w.already_riding && w.run_at.is_none() && give_pair_back(base, wcm, others, w, load) && mount_line() {
                log::info!("mount: pair put back - the horse copy was made again while the mount waited");
            }
            return false;
        }
        let rider_raw = node_raw(base, w.rider);
        if let Some(run) = w.run_at {
            let head = w.later.front().copied();
            match flip::kept_step(head, run.elapsed(), rider_raw) {
                KeptStep::Wait => {}
                KeptStep::Done => return false,
                KeptStep::Skip => {
                    w.later.pop_front();
                }
                KeptStep::Run(kind) => {
                    replay(base, w.rider, w.horse, &w.words, kind);
                    if head.is_some_and(|(k, _)| k == kind) {
                        w.later.pop_front();
                    }
                    if mount_line() {
                        log::info!("mount: kept kind {kind} run {} ms after the mount ran (rider node {rider_raw})", run.elapsed().as_millis());
                    }
                }
            }
            return !w.later.is_empty();
        }
        let awake = is_active(w.horse) && peek::<u8>(w.horse + BACKREAD) == 0;
        let view = flip::MountView { present, rider_raw, ready: is_active(w.rider) && awake };
        let kept = flip::MountKept {
            since: w.at.elapsed(),
            already_riding: w.already_riding,
            prepared: w.prepared,
            ended: w.later.iter().any(|(k, _)| matches!(*k, flip::KIND_END | flip::KIND_DISMOUNT)),
        };
        let ms = w.at.elapsed().as_millis();
        match flip::mount_plan(&view, &kept) {
            MountPlan::Prepare => {
                if !w.already_riding {
                    pending_pair(base, w.rider, w.horse, false);
                }
                w.prepared = true;
                true
            }
            MountPlan::Wait => true,
            MountPlan::Run => {
                let horse_raw = node_raw(base, w.horse);
                replay(base, w.rider, w.horse, &w.words, flip::KIND_MOUNT);
                let (rider_now, horse_now) = (node_raw(base, w.rider), node_raw(base, w.horse));
                let anim = crate::partner_motion::anim_of_active(w.rider);
                let took = rider_now == flip::RIDER_MOUNTING;
                if !took {
                    // The receive did not take it: build 27's way, the game seats both.
                    pending_pair(base, w.rider, w.horse, true);
                }
                if mount_line() {
                    log::info!(
                        "mount: horse active {ms} ms after kind 3, nodes {rider_raw} -> {rider_now} / {horse_raw} -> {horse_now}, rider animation {} ({} ms in){}",
                        anim.0,
                        anim.1,
                        if took { "" } else { " - not taken, pair put back" }
                    );
                }
                let now = Instant::now();
                w.run_at = Some(now);
                if took {
                    seen.retain(|s| s.rider != w.rider);
                    seen.push(MountSeen { rider: w.rider, mount: w.at, run: now, anim, cut: None });
                }
                took && !w.later.is_empty()
            }
            MountPlan::Seated => {
                if mount_line() {
                    log::info!("mount: already riding - seated by the game ({ms} ms after kind 3)");
                }
                w.run_at = Some(Instant::now());
                !w.later.is_empty()
            }
            MountPlan::PairBack => {
                pending_pair(base, w.rider, w.horse, true);
                if mount_line() {
                    let horse = match (awake, peek::<u8>(w.horse + BACKREAD) != 0) {
                        (true, _) => "active, its rider not",
                        (_, true) => "parked",
                        _ => "summoned, not active",
                    };
                    log::info!("mount: pair put back after 1 s (horse {horse})");
                }
                false
            }
            MountPlan::Drop => {
                if (flip::rider_state(rider_raw) || w.already_riding) && mount_line() {
                    log::info!("mount: kept mount dropped after {ms} ms (rider node {rider_raw}, horse {}, already riding {})", if awake { "active" } else { "asleep" }, w.already_riding);
                }
                false
            }
        }
    });
    for (i, slot) in WAITING.iter().enumerate() {
        slot.store(waits.get(i).map_or(0, |w| w.rider), Ordering::Relaxed);
    }
}

/// Each frame: a mount that ran here, until its rider sits: when that was, and whether the mount's event started the jump-on
/// again (research R1: the rider's own animation messages play it already).
fn mounts_seen(base: usize, others: &[usize], state: &mut State) {
    use unseamless_core::motion::flip;
    state.mounts_seen.retain_mut(|m| {
        if !others.contains(&m.rider) || !is_active(m.rider) {
            return false;
        }
        let raw = node_raw(base, m.rider);
        let anim = crate::partner_motion::anim_of_active(m.rider);
        if raw == flip::RIDER_MOUNTING && anim.0 == m.anim.0 && anim.1 + 50 < m.anim.1 && m.cut.is_none() {
            m.cut = Some((m.anim.1, anim.1, m.run.elapsed().as_millis()));
        }
        if raw == flip::RIDER_MOUNTING && m.run.elapsed() < flip::JUMP_ON_MAX + Duration::from_secs(1) {
            m.anim = anim;
            return true;
        }
        if mount_line() {
            log::info!(
                "mount: {} {} ms after kind 3 (rider node {raw}), rider animation {} -> {}{}",
                if raw == flip::RIDER_SEATED { "seated" } else { "jump-on over" },
                m.mount.elapsed().as_millis(),
                m.anim.0,
                anim.0,
                m.cut.map_or_else(String::new, |(a, b, ms)| format!("; the jump-on went back from {a} to {b} ms, {ms} ms after the run"))
            );
        }
        false
    });
}

/// Each frame (decision 2): a remote rider that hangs in the jump-on for [`flip::JUMP_ON_MAX`] with no end read is seated by
/// the game's own finish request, once.
fn jump_ons(base: usize, others: &[usize], state: &mut State) {
    use unseamless_core::motion::flip;
    if !mount_real_branch(base) {
        state.jump_ons.clear();
        return;
    }
    state.jump_ons.retain(|r, _| others.contains(r));
    if let Ok(q) = RIDE_MSGS.try_lock() {
        for m in q.iter().filter(|m| matches!(m.kind, flip::KIND_END | flip::KIND_DISMOUNT)) {
            if let Some(j) = state.jump_ons.get_mut(&m.rider) {
                j.ended = true;
            }
        }
    }
    for &rider in others {
        if node_raw(base, rider) != flip::RIDER_MOUNTING {
            state.jump_ons.remove(&rider);
            continue;
        }
        let j = state.jump_ons.entry(rider).or_insert_with(|| JumpOn { since: Instant::now(), ended: false, asked: false });
        if j.asked || !flip::jump_on_stuck(j.since.elapsed(), j.ended) {
            continue;
        }
        j.asked = true;
        let done = linked_ride_module(base, rider).map(|(module, _)| {
            // SAFETY: the byte-checked setter ([`mount_real_branch`]) the game's own 0x12 receive calls for a finish, on this
            // rider's own ride module, game thread.
            unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, u8)>(base + FINISH_REQUEST_OFFSET)(module, 1) };
        });
        if mount_line() {
            log::info!(
                "mount: no finish {} ms into the jump-on - {}",
                j.since.elapsed().as_millis(),
                done.map_or_else(|why| format!("not finished ({why})"), |()| "finished by the game's own request".to_string())
            );
        }
    }
}

/// Each frame: a remote rider's 0x12 messages (kind, since the previous kind, the horse's active bit, both nodes) and,
/// for 2 s after each, every change of the two nodes and of the rider's and the horse's animation.
fn ride_traces(base: usize, wcm: usize, others: &[usize], state: &mut State) {
    if !crate::solo_rules::live_copy_flip_watch() {
        state.traces.clear();
        return;
    }
    state.last_kinds.retain(|r, _| others.contains(r));
    let msgs: Vec<RideMsg> = RIDE_MSGS.try_lock().map(|q| q.iter().copied().collect()).unwrap_or_default();
    let horse_of = |rider: usize| {
        let pgd = peek::<usize>(rider + 0x580);
        if pgd >= 0x10000 { lookup_in(base, wcm, peek::<u64>(pgd + 0x950)) } else { 0 }
    };
    for m in msgs {
        if !others.contains(&m.rider) {
            continue;
        }
        let prev = state.last_kinds.insert(m.rider, (m.kind, m.at));
        let horse = horse_of(m.rider);
        let (rn, hn) = (node_raw(base, m.rider), node_raw(base, horse));
        let horse_anim = horse_anim(horse);
        if take_line(&TRACE_LINES, TRACE_LINES_MAX, "horse_watch: ride trace lines") {
            log::info!(
                "horse_watch: ride message kind {} from rider {:#x} ({}); horse {}, rider node {rn}, horse node {hn}, rider animation {}, horse animation {horse_anim}",
                m.kind,
                peek::<u64>(m.rider + 8),
                prev.map_or_else(|| "its first".to_string(), |(k, t)| format!("{} ms after kind {k}", m.at.saturating_duration_since(t).as_millis())),
                if horse >= 0x10000 && is_active(horse) { "active" } else { "not active" },
                crate::partner_motion::anim_text(m.rider)
            );
        }
        state.traces.retain(|t| t.rider != m.rider);
        state.traces.push(RideTrace { rider: m.rider, until: Instant::now() + TRACE_FOR, last: (rn, hn, crate::partner_motion::anim_id(m.rider), horse_anim) });
    }
    state.traces.retain_mut(|t| {
        if !others.contains(&t.rider) || Instant::now() >= t.until {
            return false;
        }
        let horse = horse_of(t.rider);
        let now = (node_raw(base, t.rider), node_raw(base, horse), crate::partner_motion::anim_id(t.rider), horse_anim(horse));
        if now != t.last && take_line(&TRACE_LINES, TRACE_LINES_MAX, "horse_watch: ride trace lines") {
            log::info!(
                "horse_watch: ride trace of rider {:#x}: rider node {} -> {}, horse node {} -> {}, rider animation {} -> {}, horse animation {} -> {}",
                peek::<u64>(t.rider + 8),
                t.last.0,
                now.0,
                t.last.1,
                now.1,
                t.last.2,
                now.2,
                t.last.3,
                now.3
            );
        }
        t.last = now;
        true
    });
}

/// Each frame: the remote riders in the saddle of an active horse copy (partner_motion's rider time base), the remote horses
/// somebody is on (its horse rule), and whether this game's own player is linked to its horse (enemy_sync's own-horse pace).
fn riders_for_motion(base: usize, wcm: usize, main: usize, others: &[usize]) {
    use unseamless_core::motion::flip;
    OWN_CARRIED.store(flip::rider_state(node_raw(base, main)), Ordering::Relaxed);
    let mut riders: Vec<(usize, u64)> = Vec::new();
    let mut ridden: Vec<u64> = Vec::new();
    for &rider in others {
        let Some((node, raw)) = node_of(base, rider) else { continue };
        if !(flip::RIDER_MOUNTING..=NODE_DISMOUNTING).contains(&raw) {
            continue;
        }
        let pgd = peek::<usize>(rider + 0x580);
        let handle = if pgd >= 0x10000 { peek::<u64>(pgd + 0x950) } else { 0 };
        let horse = partner_of(base, node).unwrap_or_else(|| if handle != 0 { lookup_in(base, wcm, handle) } else { 0 });
        if horse >= 0x10000 && !parked(horse) {
            ridden.push(peek::<u64>(horse + 8));
            if raw == NODE_SADDLED {
                riders.push((rider, peek::<u64>(horse + 8)));
            }
        }
    }
    crate::partner_motion::set_riders(&riders);
    crate::partner_motion::set_ridden(&ridden);
}

// ---- docs/plans/2026-12-28/10-the-ridden-horse-moves-without-jumps.md decision 4 (PORT item 195) ----------------------
//
// Research (static analysis of 2.7.2.0, read-only): R3: a player sample's place (+0x150) is made from its block id and the
// place in that block through the game's own conversion (`0x14061F420`, in `0x1404EABC0` when the sample leaves the queue),
// and the player chase stores it as its target (the Network manipulator's +0xE0): this game's own coordinates, whatever the
// copy's +0x80 is. The 0x04 record's target is record + the copy's ChrIns +0x80 (`0x1403D4540`). +0x80 is set at a
// character's creation (`0x1403F7340`; 0 for a horse) and changed only by the map's origin shift (`0x1403F7AB0`), which adds
// the shift to it and to the other places the character keeps.

/// One remote ride's anchor.
struct AnchorRide {
    horse: u64,
    anchor: unseamless_core::motion::anchor::HorseAnchor,
    /// The frame of the last look.
    frame: u32,
}

/// The anchor lines a session (two a corrected ride).
const ANCHOR_LINES_MAX: u32 = 60;
static ANCHOR_LINES: AtomicU32 = AtomicU32::new(0);

/// Each frame (live switch `horse_anchor`): while a remote rider is on its active horse, the vector between where the pair
/// stands and where the rider's own samples put it; a wrong origin of the horse copy is added to its +0x80 once.
fn anchors(base: usize, others: &[usize], state: &mut State) {
    use unseamless_core::motion::anchor::{AnchorNote, HorseAnchor};
    use unseamless_core::motion::flip;
    if !crate::solo_rules::live_horse_anchor() {
        state.anchors.clear();
        return;
    }
    state.anchors.retain(|r, _| others.contains(r));
    for &rider in others {
        let Some((node, raw)) = node_of(base, rider).filter(|(_, raw)| matches!(*raw, flip::RIDER_MOUNTING | flip::RIDER_SEATED)) else {
            state.anchors.remove(&rider);
            continue;
        };
        let Some(horse) = partner_of(base, node).filter(|h| !parked(*h)) else { continue };
        let handle = peek::<u64>(horse + 8);
        let ride = state.anchors.entry(rider).or_insert_with(|| AnchorRide { horse: handle, anchor: HorseAnchor::default(), frame: 0 });
        if ride.horse != handle {
            *ride = AnchorRide { horse: handle, anchor: HorseAnchor::default(), frame: 0 };
        }
        // Only a frame in which both got a new place: their targets then belong to the same moment and the same origin.
        let Some((rider_to, horse_to, frame)) = crate::partner_motion::fresh_targets(rider, handle) else { continue };
        if frame == ride.frame {
            continue;
        }
        ride.frame = frame;
        let (Some(r), Some(h)) = (crate::partner_motion::chr_position(rider), crate::partner_motion::chr_position(horse)) else { continue };
        let d: [f32; 3] = std::array::from_fn(|i| rider_to[i] - (r[i] - h[i]) - horse_to[i]);
        let line = || take_line(&ANCHOR_LINES, ANCHOR_LINES_MAX, "horse_watch: horse_anchor lines");
        match ride.anchor.note(d, ride_clock(Instant::now())) {
            AnchorNote::Quiet => {}
            AnchorNote::Add { by, from } => {
                for (i, v) in by.into_iter().enumerate() {
                    let at = horse + CHUNK_POSITION + 4 * i;
                    // SAFETY: the three floats of the origin of a live, active horse copy (its ride node's partner through the
                    // game's own lookup this frame): the field the game's own origin shift adds to, on the game thread.
                    unsafe { (at as *mut f32).write_volatile(peek::<f32>(at) + v) };
                }
                if line() {
                    log::info!(
                        "horse_anchor: a horse copy stood {from:.1} m from its rider's place - ({:.1}, {:.1}, {:.1}) added to its origin, now {} (rider node {raw})",
                        by[0], by[1], by[2],
                        pos_text(Some(std::array::from_fn(|i| peek::<f32>(horse + CHUNK_POSITION + 4 * i))))
                    );
                }
            }
            AnchorNote::Settled { from, to } => {
                if line() {
                    log::info!("horse_anchor: D {from:.1} -> {to:.1} m");
                }
            }
            AnchorNote::NotOurs(m) => {
                if line() {
                    log::warn!(
                        "horse_anchor: the pair stands {m:.1} m ({:.1}, {:.1}, {:.1}) from its rider's place, no shift of the origin - nothing changed",
                        d[0], d[1], d[2]
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Spec 2026-12-07b/04 item 2: the +0x1C4 / +0x1C5 bytes are printed but not compared: their flicker writes no line.
    #[test]
    fn the_flickering_byte_is_not_a_change() {
        let (key_a, text_a) = horse_found_texts(1, 0x84, 0x18, 0x10, (0, 0), 0, 0x1234, 0x5678);
        let (key_b, text_b) = horse_found_texts(1, 0x94, 0x1c, 0x10, (0, 0), 0, 0x1234, 0x5678);
        assert_eq!(key_a, key_b);
        assert_ne!(text_a, text_b);
        assert!(text_a.contains("+1C4 0x84 +1C5 0x18 +1C8 0x10") && !key_a.contains("+1C4"), "{text_a} / {key_a}");
        let mut lines = RiderLines::new(3);
        assert_eq!(lines.step(3, &key_a), (None, true), "the first sight");
        assert_eq!(lines.step(3, &key_b), (None, false), "only the flicker");
        let (key_c, _) = horse_found_texts(1, 0x94, 0x1c, 0x10, (5, 9), 0, 0x1234, 0x5678);
        assert_eq!(lines.step(3, &key_c), (None, true), "a real change (the rider's pending ride)");
    }

    /// Spec 2026-12-07b/04 item 2: at most 10 lines per rider and load; the changes past them are counted and said once
    /// at the next load, which starts the count again.
    #[test]
    fn ten_lines_per_rider_per_load() {
        let mut lines = RiderLines::new(7);
        let written = (0..25).filter(|i| lines.step(7, &format!("text {i}")).1).count();
        assert_eq!(written, HORSE_LINES_PER_LOAD as usize);
        assert_eq!(lines.more, 15);
        assert_eq!(lines.step(8, "text 24"), (Some(15), false), "the same text in the next load: only the count");
        assert_eq!(lines.step(8, "new"), (None, true), "the next load writes again");
        assert_eq!(lines.step(9, "new"), (None, false), "nothing left unsaid");
        assert_eq!(
            horse_more_text(15),
            "horse_watch: another player's horse — (15 more changes since the last load)"
        );
    }

    /// Spec 2026-12-28/09: a kept message holds every field the receive reads (up to the kind byte at +0x38),
    /// the replay puts the kind into that byte, and the pending-pair call is the receive's own (`0x1403F76A0`).
    #[test]
    fn a_kept_mount_holds_every_field_the_receive_reads() {
        const { assert!(KEPT_WORDS * 4 > RIDE_MSG_KIND && RIDE_MSG_KIND / 4 == 14) };
        // One rider's re-send is three messages (finish, mount, finish), three times; several riders in one frame fit.
        const { assert!(KEPT_SLOTS >= 12) };
        assert_eq!(PENDING_PAIR_OFFSET, 0x3F_76A0);
        assert_eq!(&PENDING_PAIR_PROLOGUE[..4], &[0x4C, 0x8B, 0x51, 0x18], "mov r10,[rcx+18h]: the rider's ride data");
        let word = 0x1122_3303u32;
        assert_eq!((word & !0xff) | u32::from(unseamless_core::motion::flip::KIND_SADDLED), 0x1122_3305);
    }

    /// The field offsets the probe reads by the SDK's names are the ones the logs and the plan name (+0x30, +0x34,
    /// +0x38, +0x3C, the chunk position at +0x80, +0x20, the bytes +0x1C4/+0x1C5/+0x1C8/+0x1C9, the modules at +0x190).
    #[test]
    fn the_sdk_field_offsets_are_the_planned_ones() {
        assert_eq!(CHR_SET_ENTRY, 0x10);
        assert_eq!(BACKREAD, 0x20);
        assert_eq!((BLOCK_ID, BLOCK_ID_OVERRIDE, BLOCK_ORIGIN_OVERRIDE, BLOCK_ORIGIN), (0x30, 0x34, 0x38, 0x3c));
        assert_eq!(CHUNK_POSITION, 0x80);
        assert_eq!(MODULES, 0x190);
        assert_eq!((FLAGS_1C4, FLAGS_1C5, FLAGS_1C8, SYNC_FLAGS_1C9), (0x1c4, 0x1c5, 0x1c8, 0x1c9));
        assert_eq!(std::mem::size_of::<eldenring::cs::ChrSetEntry<ChrIns>>(), SET_ENTRY_SIZE);
        // The set the creator's horse branch creates the horse in (WorldChrMan +0x10F90, `0x14050D8C0` ->
        // `0x140493780`) is the SDK's summon_buddy_chr_set (spirit ashes and Torrent).
        assert_eq!(std::mem::offset_of!(WorldChrMan, summon_buddy_chr_set), 0x10f90);
    }

    #[test]
    fn far_is_over_30_m_from_the_summon() {
        let rider = Some([0.3, -1.3, -6.9]);
        // Build 21's host case: the horse 0.5 s after the summon.
        let far = far_from_summon(rider, Some([43.3, 110.7, 91.1])).unwrap();
        assert!(far.0 && far.1 > 100.0);
        assert_eq!(far_text(Some(far)), format!("far {:.0} m", far.1));
        // Beside the rider, and exactly 30 m away: near.
        assert_eq!(far_from_summon(rider, Some([1.3, -1.3, -6.9])).map(|f| f.0), Some(false));
        assert_eq!(far_from_summon(Some([0.0; 3]), Some([30.0, 0.0, 0.0])).map(|f| f.0), Some(false));
        assert_eq!(far_from_summon(Some([0.0; 3]), Some([0.0, 30.1, 0.0])).map(|f| f.0), Some(true));
        assert_eq!(far_text(far_from_summon(rider, Some([1.3, -1.3, -6.9]))), "near");
        // Either place unknown: no verdict.
        assert_eq!(far_from_summon(None, Some([0.0; 3])), None);
        assert_eq!(far_from_summon(rider, None), None);
        assert_eq!(far_text(None), "distance ?");
    }

    #[test]
    fn check_times_are_in_order_and_cover_the_old_ones() {
        assert_eq!(CHECK_AT, [0.1, 0.25, 0.5, 2.0, 5.0]);
        assert!(CHECK_AT.windows(2).all(|w| w[0] < w[1]));
        // Off: build 21's checks write; on: every check writes, build 21's among them.
        assert_eq!(CHECK_AT_PLAIN, [0.5, 2.0, 5.0]);
        assert!(CHECK_AT_PLAIN.iter().all(|t| CHECK_AT.contains(t)));
        let written = |probe: bool| CHECK_AT.iter().copied().filter(|t| check_writes(*t, probe)).collect::<Vec<f32>>();
        assert_eq!(written(false), CHECK_AT_PLAIN);
        assert_eq!(written(true), CHECK_AT);
        // The old lines keep their text ("0.5 s", "2.0 s", "5.0 s"); 0.25 is not rounded away.
        let texts: Vec<String> = CHECK_AT.iter().map(|t| secs_text(*t)).collect();
        assert_eq!(texts, ["0.1", "0.25", "0.5", "2.0", "5.0"]);
    }

    /// Review of 03: a switch flipped while a summon's checks are pending neither skips nor mislabels a check. The
    /// summon walks the one list; each step writes by the switch's value at that moment.
    #[test]
    fn a_switch_flipped_mid_checks_keeps_build_21s_checks() {
        // On for the 0.1 / 0.25 / 0.5 s checks, then off: the 2.0 and 5.0 s checks still write.
        let steps: Vec<(f32, bool)> = CHECK_AT.iter().zip([true, true, true, false, false]).map(|(t, p)| (*t, check_writes(*t, p))).collect();
        assert_eq!(steps, [(0.1, true), (0.25, true), (0.5, true), (2.0, true), (5.0, true)]);
        // Off for the first three steps, then on: 0.5 s is written once with its own time, nothing is labelled 0.25 late.
        let steps: Vec<(f32, bool)> = CHECK_AT.iter().zip([false, false, false, true, true]).map(|(t, p)| (*t, check_writes(*t, p))).collect();
        assert_eq!(steps, [(0.1, false), (0.25, false), (0.5, true), (2.0, true), (5.0, true)]);
    }

    /// Review of 03: a copy built during this game's load is tagged with the load in progress, the number world_load
    /// gives it when the player is active again, so it gets one created line, not one for the previous load and a
    /// second "first seen in" line one frame later.
    #[test]
    fn a_copy_built_during_a_load_is_tagged_with_that_load() {
        // In the world after load 3: L3. Loading (seq still 3): L4, which seq becomes at the load's end.
        assert_eq!(load_tag(3, false), 3);
        assert_eq!(load_tag(3, true), 4);
        let seen_loading = load_tag(3, true);
        let after_load = load_tag(4, false);
        assert_eq!(seen_loading, after_load, "no second created line at the load's end");
        // The memory checks start over when a load starts and again when it ends.
        assert_ne!(check_key(3, false), check_key(3, true));
        assert_ne!(check_key(3, true), check_key(4, false));
        assert_eq!(check_key(4, false), check_key(4, false));
    }

    fn seen(rider: usize) -> Seen {
        Seen { rider, origin: CopyOrigin::Load, first_load: 3, logged_load: 3, block: 0x3c2a_2500, active: false }
    }

    /// Review of 03: a copy destroyed and rebuilt at the same address while this game stays in its load (a partner who
    /// leaves and rejoins) gets a fresh first sight: the old one is forgotten at the frame its rider left the player set
    /// or its horse was not found, and a horse address now ridden by another rider is a new copy.
    #[test]
    fn a_rebuilt_copy_at_the_same_address_is_seen_anew() {
        let (horse, rider) = (0x7ff4_ac63_0800usize, 0x7ff4_a000_0000usize);
        let mut horses = HashMap::from([(horse, seen(rider))]);
        assert!(same_copy(horses.get(&horse), rider));
        // Found again for the same rider: kept.
        forget_unseen(&mut horses, &[(horse, rider)]);
        assert!(same_copy(horses.get(&horse), rider));
        // The rider left (F10): no horse found for it this frame -> forgotten; the rebuilt copy at the same address is new.
        forget_unseen(&mut horses, &[]);
        assert!(!same_copy(horses.get(&horse), rider));
        // Another rider's horse at that address: a new copy, and the old entry is not kept for it.
        let mut horses = HashMap::from([(horse, seen(rider))]);
        assert!(!same_copy(horses.get(&horse), rider + 0x1000));
        forget_unseen(&mut horses, &[(horse, rider + 0x1000)]);
        assert!(horses.is_empty());
    }

    /// Review of 03: the probe's memory checks never ask the OS more than ASKS_PER_LOAD times per load key; answers are
    /// kept per pointer under the key, the last second's answers are used first, a new key starts over.
    #[test]
    fn memory_checks_ask_the_os_at_most_twice_per_load_key() {
        use std::cell::Cell;
        let asked = Cell::new(0u32);
        let ask = |_: usize, _: usize| {
            asked.set(asked.get() + 1);
            true
        };
        let mut c = Checked::default();
        let key = (4, false);
        assert_eq!(c.check(0x8000, 8, key, |_, _| false, ask), Answer::No, "a null-ish pointer asks nobody");
        assert_eq!(c.check(0x10_0000, 8, key, |_, _| true, ask), Answer::Yes, "the last second's answers ask nobody");
        assert_eq!(asked.get(), 0);
        assert_eq!(c.check(0x20_0000, 8, key, |_, _| false, ask), Answer::Yes);
        assert_eq!(c.check(0x20_0000, 8, key, |_, _| false, ask), Answer::Yes, "kept: not asked again");
        assert_eq!(asked.get(), 1);
        assert_eq!(c.check(0x30_0000, 8, key, |_, _| false, ask), Answer::Yes);
        assert_eq!(asked.get(), ASKS_PER_LOAD);
        // Out of questions: `?`, said once.
        assert_eq!(c.check(0x40_0000, 8, key, |_, _| false, ask), Answer::OutOfAsks(true));
        assert_eq!(c.check(0x50_0000, 8, key, |_, _| false, ask), Answer::OutOfAsks(false));
        assert_eq!(asked.get(), ASKS_PER_LOAD);
        // A refused pointer stays refused under the key.
        let mut c = Checked::default();
        assert_eq!(c.check(0x60_0000, 8, key, |_, _| false, |_, _| false), Answer::No);
        assert_eq!(c.check(0x60_0000, 8, key, |_, _| true, |_, _| true), Answer::No);
        // A load starting (another key) starts over: answers and questions.
        assert_eq!(c.check(0x60_0000, 8, (5, true), |_, _| false, ask), Answer::Yes);
        assert_eq!(asked.get(), ASKS_PER_LOAD + 1);
    }

    #[test]
    fn copy_origin_names_the_join_kind() {
        let s = Duration::from_secs;
        // Built while this game loads, or right after its load: at its load.
        assert_eq!(copy_origin(true, None, None, None), CopyOrigin::Load);
        assert_eq!(copy_origin(false, Some(s(2)), None, None), CopyOrigin::Load);
        // An instant join does not load: it wins over a load seen at the same time.
        assert_eq!(copy_origin(false, None, Some(s(0)), None), CopyOrigin::InstantJoin);
        assert_eq!(copy_origin(true, Some(s(1)), Some(s(4)), None), CopyOrigin::InstantJoin);
        // A rebuild with no load near: mid-world, by rebuild_players; after this game's load it is the load's.
        assert_eq!(copy_origin(false, Some(s(60)), None, Some(s(1))), CopyOrigin::Rebuilt);
        assert_eq!(copy_origin(false, Some(s(1)), None, Some(s(1))), CopyOrigin::Load);
        // Build 21's host case: the guest rejoined 4 min after the host's last load.
        assert_eq!(copy_origin(false, Some(s(237)), Some(s(600)), Some(s(30))), CopyOrigin::MidWorld);
        assert_eq!(copy_origin(false, None, None, None), CopyOrigin::MidWorld);
        let texts: Vec<&str> = [CopyOrigin::Load, CopyOrigin::InstantJoin, CopyOrigin::Rebuilt, CopyOrigin::MidWorld]
            .into_iter()
            .map(copy_origin_text)
            .collect();
        assert_eq!(texts, ["at this game's load", "at an instant join", "mid-world (rebuild_players)", "mid-world"]);
    }

    #[test]
    fn a_horse_inactive_again_counts_only_while_its_rider_rides() {
        assert!(went_inactive_again(true, false, 5, None, false));
        assert!(went_inactive_again(true, false, 0, Some(true), false));
        assert!(!went_inactive_again(true, false, 0, Some(false), false));
        assert!(!went_inactive_again(true, false, 0, None, false));
        // Spec 2026-12-08/03 (`copy_flip_watch`): an unreadable riding state counts too; a known "not riding" never.
        assert!(went_inactive_again(true, false, 0, None, true));
        assert!(!went_inactive_again(true, false, 0, Some(false), true));
        // Not active before, or still active: nothing.
        assert!(!went_inactive_again(false, false, 5, Some(true), true));
        assert!(!went_inactive_again(true, true, 5, Some(true), true));
    }

    #[test]
    fn this_players_state_comes_from_the_finders_inputs() {
        assert_eq!(player_state_text(Some((Some(0), Some(0)))), "free");
        assert_eq!(player_state_text(Some((Some(0x10), Some(0)))), "menu (gate 0x10)");
        assert!(player_state_text(Some((Some(0), Some(3)))).starts_with("busy (state word 3"));
        assert!(player_state_text(Some((None, None))).starts_with('?'));
        assert!(player_state_text(None).starts_with('?'));
    }

    #[test]
    fn fields_and_dumps_read_as_planned() {
        let f = Fields {
            block: 0x3c0a_0902,
            block_override: u32::MAX,
            origin_override: u32::MAX,
            origin: 0x3c0a_0902,
            chunk: [3.9, 112.4, 108.6],
            at: None,
            backread: 1,
            b1c4: 2,
            b1c5: 0x18,
            b1c8: 0x10,
            b1c9: 0,
        };
        assert_eq!(
            fields_text(Some(&f)),
            "block 0x3c0a0902 override 0xffffffff origin-override 0xffffffff origin 0x3c0a0902 chunk (3.9, 112.4, 108.6) at ? +0x20 0x1 bytes 0x2 0x18 0x10 0x0"
        );
        assert_eq!(fields_text(None), "none");
        let bytes: Vec<u8> = (0..32).collect();
        assert_eq!(hex_rows(&bytes), "+00 000102030405060708090a0b0c0d0e0f +10 101112131415161718191a1b1c1d1e1f");
    }

    #[test]
    fn a_set_entry_is_found_by_its_array() {
        let sets = vec![("player".to_string(), 0x10_0000, 4u32), ("summon_buddy".to_string(), 0x20_0000, 6u32)];
        assert_eq!(which_set(0x20_0050, &sets), Some(("summon_buddy".to_string(), 5)));
        assert_eq!(which_set(0x10_0000, &sets), Some(("player".to_string(), 0)));
        // Past the end, between entries, or nowhere: no set.
        assert_eq!(which_set(0x20_0060, &sets), None);
        assert_eq!(which_set(0x20_0008, &sets), None);
        assert_eq!(which_set(0x30_0000, &sets), None);
    }

    #[test]
    fn a_summoned_horse_is_nudged_on_a_block_change_and_at_its_retries() {
        let (a, b) = (Some(0x3c2a_2500), Some(0x3c0a_0902));
        // Just summoned, inactive, the rider pending: nothing yet (the summon itself asked once).
        assert_eq!(nudge_due(0.0, false, true, a, a, 0), NudgeStep::Wait);
        assert_eq!(nudge_due(0.3, false, true, a, a, 0), NudgeStep::Wait);
        // The block changes while inactive: asked at once.
        assert_eq!(nudge_due(0.3, false, true, a, b, 0), NudgeStep::BlockChanged);
        // An unknown block (the horse not found this frame) is no change.
        assert_eq!(nudge_due(0.3, false, true, a, None, 0), NudgeStep::Wait);
        assert_eq!(nudge_due(0.3, false, true, None, b, 0), NudgeStep::Wait);
        // The retries at 0.5 s and 2.0 s, each once.
        assert_eq!(nudge_due(0.5, false, true, a, a, 0), NudgeStep::Retry);
        assert_eq!(nudge_due(0.6, false, true, a, a, retries_due(0.5)), NudgeStep::Wait);
        assert_eq!(nudge_due(2.0, false, true, a, a, 1), NudgeStep::Retry);
        assert_eq!(nudge_due(5.0, false, true, a, a, retries_due(2.0)), NudgeStep::Wait);
        // A block change after both retries still asks (inside the 10 s).
        assert_eq!(nudge_due(5.0, false, true, a, b, 2), NudgeStep::BlockChanged);
        // A late first look (both retries passed at once) asks once, then never again.
        assert_eq!(nudge_due(2.5, false, true, a, a, 0), NudgeStep::Retry);
        assert_eq!(retries_due(2.5), 2);
        assert_eq!(nudge_due(2.6, false, true, a, a, 2), NudgeStep::Wait);
        // An active horse ends the watch, whatever else holds.
        assert_eq!(nudge_due(0.2, true, true, a, b, 0), NudgeStep::Active);
        assert_eq!(nudge_due(12.0, true, false, a, b, 0), NudgeStep::Active);
        // An ended mount or 10 s end it with no more asks.
        assert_eq!(nudge_due(0.5, false, false, a, b, 0), NudgeStep::Ended);
        assert_eq!(nudge_due(NUDGE_FOR, false, true, a, b, 0), NudgeStep::Ended);
        assert_eq!(nudge_due(30.0, false, true, a, a, 2), NudgeStep::Ended);
    }

    #[test]
    fn every_watch_end_names_the_horse_by_its_handle() {
        let h = 0x0123_4567_0000_0089u64;
        let active = result_line(h, 240, 1, WatchEnd::Active, 0x7ff6_1234_5000);
        assert_eq!(active, "horse_watch: summoned horse 0x123456700000089 active after 240 ms (1 nudges; ChrIns 0x7ff612345000)");
        // A horse not found this frame still names its summon.
        let over = result_line(h, 10016, 2, WatchEnd::TimeOver, 0);
        assert!(over.contains("summoned horse 0x123456700000089 still not active after 10016 ms (watch time over; 2 nudges; ChrIns 0x0)"));
        assert!(result_line(h, 900, 0, WatchEnd::MountEnded, 0x5000_0000).contains("(the rider's mount ended; 0 nudges; ChrIns 0x50000000)"));
        // A rider gone from this game: a line all the same, with nothing read from the gone characters.
        let left = result_line(h, 3500, 2, WatchEnd::RiderLeft, 0);
        assert_eq!(left, "horse_watch: summoned horse 0x123456700000089 still not active after 3500 ms (the rider left this game; 2 nudges); no more asks");
        assert!(!left.contains("ChrIns"));
    }

    #[test]
    fn the_retries_come_in_order_inside_the_watch_time() {
        assert!(NUDGE_AT.windows(2).all(|w| w[0] < w[1]));
        assert!(NUDGE_AT.iter().all(|t| *t > 0.0 && *t < NUDGE_FOR));
        assert_eq!(retries_due(0.0), 0);
        assert_eq!(retries_due(0.49), 0);
        assert_eq!(retries_due(0.5), 1);
        assert_eq!(retries_due(1.99), 1);
        assert_eq!(retries_due(2.0), 2);
        assert_eq!(retries_due(9.0), NUDGE_AT.len());
    }
}
