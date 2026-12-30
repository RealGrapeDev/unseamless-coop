//! Fork (2026-12-01): a meter for the partner's movement (owner: "I'm also noticing some of the choppy
//! movement I was talking about in seamless"). Every frame it reads the first remote player's physics
//! position (an entry at load status 4 = the normal active state, `ChrIns+0x1C8` active) and, every
//! `WINDOW` seconds while the partner moves, logs: frames and position updates per second, frames with
//! no change while moving (holds), the longest hold, the largest single step, and the step spread. A
//! choppy partner shows as few updates per second, long holds and large steps. Measurement only; no
//! position is written. One PC runs both games slowly on the test rig, so judge the numbers with a
//! second PC.
//!
//! 2026-12-06 (docs/plans/2026-12-06/04-smooth-partner-movement.md, live switches `smooth_partner` and
//! `smooth_partner_more`): the game's chase of a remote character divides the error by the time since the last applied
//! sample (the manipulator's +0x148), built for about 12 samples a second; at our 60 a second each missed frame is a stop
//! and the next a double step, and on Torrent a double step snaps. A hook on the chase's per-frame apply
//! (`0x1403D62B0`, called from `0x1403D6940`, return `0x1403D6A02`) floors that time at two (or three) frames of this
//! game's frame time (`unseamless_core::motion::chase_time`); the game zeroes the field itself right after the apply.
//! No position is written. Probes under `net_watch`: applies and the time base at each apply, floors, snaps (a log-only
//! hook at `0x1403D6A02` reads the snap flag +0x120 the apply just set), and B3's event lines (HP drops and animation
//! changes on the shared clock, [`crate::net_watch::shared_clock_ms`]).
//!
//! 2026-12-07 (docs/plans/2026-12-07/03-fast-enemy-sync.md, live switch `smooth_enemy`; research 4, PORT item 139): an
//! enemy copy (a character this game does not run) is not moved by the player chase but by its NetAIManipulator
//! (`0x1403D3B10`): each update takes the latest 0x04 record and applies it (`0x1403D4730`, called once from
//! `0x1403D3D4D`, return `0x1403D3D52`, where the time is zeroed), with velocity = error / (1.1 x the time since the last
//! record, +0x104) and a jump to the target (flag +0x100) when that time is 0 or less, over 2 s, or the implied speed over
//! the character's own cap (+0xA0). The same rule as the player chase, so at 60 records a second (fast enemy sync) the
//! same two-frame floor is written on entry to the apply, for a copy updated every frame (update mode 0 or 1; a mode N of
//! 2 or more already gives N frames). A log-only hook at the move's snap test (`0x1403D4056`, rdi = the manipulator)
//! counts the jumps.
//!
//! 2026-12-09 (docs/plans/2026-12-09/11-a-riding-partner-looks-right.md decision 3, live switch `rider_no_snap`, PORT item
//! 168; the rule since docs/plans/2026-12-28/10 decision 3): a seated rider is hung on its horse's saddle by the game every
//! frame, so what the player sees moving is the horse copy. A second hook inside the player chase's apply, where the error's
//! length is computed and the time base is about to be read (`0x1403D659B`), gives such a rider (`horse_watch` names them
//! each frame) a time base of 1.9 s ([`motion::rider_time_base`]), so its own chase hardly pulls it off the saddle.
//!
//! 2026-12-28 (docs/plans/2026-12-28/10-the-ridden-horse-moves-without-jumps.md, live switch `horse_no_jump`, PORT item 195):
//! at every-frame records the enemy chase's jump rule allowed a horse copy (limit 16 m/s) 0.53 m instead of the 1.33 m of
//! the game's own pace, less than a gallop with one late record. On entry to the enemy apply, another player's ridden horse
//! ([`set_ridden`]) gets a time base that closes the error at 22 m/s at most and a limit of 40 m/s ([`motion::horse_time_base`]);
//! every other floored enemy copy keeps the jump distance of the game's own pace ([`motion::enemy_time_base`]). The error is
//! the one the apply computes a few instructions later on the same thread: the record's place (rdx) + the copy's ChrIns
//! +0x80 - its place. No position is written. A 5 s line per ridden horse says how evenly its copy moved.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{ChrIns, WorldChrMan};
use fromsoftware_shared::Subclass;
use unseamless_core::motion::{self, EventBudget, EventKind, EventStep};

const WINDOW: f32 = 5.0;
/// Steps below this (metres) count as "no change".
const STILL: f32 = 0.001;
/// Steps above this (metres) are not movement: the map moves its coordinate origin back towards zero to
/// keep the numbers small (owner), which shows as one jump of a whole block (32 m and the like).
const ORIGIN_SHIFT: f32 = 10.0;

struct Meter {
    last_pos: Option<(f32, f32, f32)>,
    started: Instant,
    frames: u32,
    updates: u32,
    holds: u32,
    run: u32,
    longest_hold: u32,
    max_step: f32,
    steps: Vec<f32>,
    moved: f32,
    shifts: u32,
    /// Frames seen per the partner's update-omission mode (ChrIns `omission_mode`: 0 every frame, 20 /
    /// 30 = every 20th / 30-fps style budget levels, 1 / 5, -2 no update).
    omission: std::collections::BTreeMap<i32, u32>,
}

impl Meter {
    fn new() -> Self {
        Self {
            last_pos: None,
            started: Instant::now(),
            frames: 0,
            updates: 0,
            holds: 0,
            run: 0,
            longest_hold: 0,
            max_step: 0.0,
            steps: Vec::new(),
            moved: 0.0,
            shifts: 0,
            omission: std::collections::BTreeMap::new(),
        }
    }
}

static METER: Mutex<Option<Meter>> = Mutex::new(None);

/// The first remote player's physics position and its update-omission mode, if one is active.
fn partner_position() -> Option<((f32, f32, f32), i32)> {
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        let main = wcm.main_player.as_ref().map(|p| p.as_ptr() as usize);
        let set = &wcm.player_chr_set;
        for i in 0..set.capacity as usize {
            // SAFETY: an index inside the set's entry array.
            let entry = unsafe { set.entries.as_ptr().add(i) };
            // SAFETY: plain field reads of the entry (raw bytes, no enum materialised).
            let (chr, status) = unsafe {
                (
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_ins)),
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_load_status).cast::<u8>()),
                )
            };
            let Some(chr) = chr else { continue };
            if Some(chr.as_ptr() as usize) == main || status != 4 {
                continue;
            }
            // SAFETY: an entry at the normal active status: its ChrIns modules are wired.
            let base = unsafe { chr.as_ref() }.superclass();
            if !base.chr_flags1c8.is_active() {
                continue;
            }
            let p = base.modules.physics.position;
            // SAFETY: the enum field read as its i32 representation (no enum materialised).
            let omission = unsafe { std::ptr::read(std::ptr::addr_of!(base.omission_mode).cast::<i32>()) };
            return Some(((p.0, p.1, p.2), omission));
        }
        None
    })
    .flatten()
}

/// Live switch `partner_full_update`: every other player's character is updated every frame. Static
/// analysis of 2.7.2.0: WorldChrMan's update (`0x1405113A0`, gate at `0x14051185A`) updates a character
/// with omission mode N > 0 only every Nth frame; `CalcOmissionLevel` (`0x140510120`, once per frame)
/// gives remote players 0 while the near budget lasts, then 2 (every other frame), 5 or 30; the received
/// position is followed inside that update, so the partner moves only on those frames.
/// `omission_mode_override` (ChrIns +0xB8) = 0 is honoured by every path, and the game resets it, so it
/// is written at the moment the game reads it: on entry to `CalcOmissionLevel` (owner: "find the correct
/// moments ... rather than spamming them"), with the `force_update` flag (+0x1C4 bit 1, cleared by the
/// game's update stages) set there too.
const OMISSION_OFFSET: usize = 0x1_4051_0120 - 0x1_4000_0000;
const OMISSION_PROLOGUE: [u8; 14] = [0x40, 0x55, 0x48, 0x83, 0xEC, 0x50, 0x48, 0x8B, 0x81, 0xD0, 0xF1, 0x01, 0x00, 0x48];
/// Live switch `fast_sync`: this game sends its player's movement every frame. Static analysis: the
/// player's PadManipulator (`0x1403D99F0`, every frame) sends a sync message when the session's 67 ms
/// timer is due (`0x140CB1360`, CSSessionManager+0x1CC vs 0.067 at `0x142B9F820`; ~12/s at 60 fps) or
/// when PlayerIns+0x705 is set (read and cleared at `0x1403D9A84`, inside that function). Set on entry to
/// it, so the very check that reads it sends.
const SYNC_SEND_OFFSET: usize = 0x1_403d_99f0 - 0x1_4000_0000;
const SYNC_SEND_PROLOGUE: [u8; 17] =
    [0x48, 0x89, 0x5C, 0x24, 0x10, 0x56, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0x81, 0xA8, 0x00, 0x00, 0x00];

/// Live switches `smooth_partner` / `smooth_partner_more` (static analysis of 2.7.2.0, docs/PORT-2.7.2.0.md, the smooth
/// partner item): the chase's per-frame apply. `0x1403D6940` drains a remote character's sample queue and, when it read
/// one, calls `0x1403D62B0(manipulator)` once (return site `0x1403D6A02`; its other caller `0x1403D6E1C` is left alone).
/// That function reads the time since the last applied sample (+0x148, frame time added after each frame's chase in
/// `0x1403D5AA0`, set to 0 at `0x1403D6C7E` after the apply) twice: the position branch (jump to the target, flag +0x120,
/// when the time is 0 or less, over 2 s, or the implied speed over 20 m/s; else velocity = error / (1.05 x time)) and
/// the turn branch (turn rate +0x110 = turn delta / time; the turn applier `0x1403D6150` stops at its target, so the
/// entry floor covers turning too). mov rax,rsp; mov [rax+10h],rbx; mov [rax+18h],rsi; push rbp; push rdi; push r14:
/// the 15 bytes the hook moves, no relative operand.
const CHASE_OFFSET: usize = 0x1_403d_62b0 - 0x1_4000_0000;
const CHASE_PROLOGUE: [u8; 15] = [0x48, 0x8B, 0xC4, 0x48, 0x89, 0x58, 0x10, 0x48, 0x89, 0x70, 0x18, 0x55, 0x57, 0x41, 0x56];
/// The per-frame apply's return address (rva).
const CHASE_RETURN: usize = 0x3D_6A02;
/// The apply's return site, log only (`net_watch`): mov rax,[rdi+0A8h]; mov rcx,[rax+190h], the 14 bytes the hook moves,
/// no relative operand; no jump of the image lands inside them (whole-image scan, 2.7.2.0). rdi = the manipulator.
const CHASE_DONE_OFFSET: usize = 0x1_403d_6a02 - 0x1_4000_0000;
const CHASE_DONE_PROLOGUE: [u8; 14] = [0x48, 0x8B, 0x87, 0xA8, 0x00, 0x00, 0x00, 0x48, 0x8B, 0x88, 0x90, 0x01, 0x00, 0x00];
/// docs/plans/2026-12-09/11 decision 3 (static, 2.7.2.0, PORT item 168): inside the chase's apply, reached only from the
/// "error not tiny" branch, with the error's length in xmm2 (the square root just taken) and the time base +0x148 about
/// to be read: `movss xmm0,[rbx+148h]`, `comiss xmm10,xmm0`, a short `jae` (14 bytes; ilhook relocates the short jump; no
/// jump of the image lands inside them, whole-image scan). rbx = the manipulator; the apply's return address sits at
/// rsp+0x128 there (three pushes and `sub rsp,110h`).
const RIDER_CHASE_OFFSET: usize = 0x1_403d_659b - 0x1_4000_0000;
const RIDER_CHASE_PROLOGUE: [u8; 14] = [0xF3, 0x0F, 0x10, 0x83, 0x48, 0x01, 0x00, 0x00, 0x44, 0x0F, 0x2F, 0xD0, 0x73, 0x4C];
const RIDER_CHASE_RET_AT: usize = 0x128;
/// The manipulator's owner (ChrIns), its time since the last applied sample, and its jump-to-target flag.
const MANIP_OWNER: usize = 0xA8;
const MANIP_TIME: usize = 0x148;
const MANIP_SNAP: usize = 0x120;
/// The ChrIns' update-omission mode (+0xB4, the SDK's `omission_mode`): the chase's third branch divides the frame time by
/// it when it is not 0, so the floor is written only for a character updated every frame (mode 0; `partner_full_update`
/// keeps every remote player there).
const CHR_OMISSION: usize = 0xB4;

/// Live switch `smooth_enemy` (research 4): the enemy copy's record apply. mov rax,rsp; mov [rax+18h],rbx; mov
/// [rax+20h],rdi; push rbp; lea rbp,[rax-5Fh]: the 16 bytes the hook moves, no relative operand; no jump of the image
/// lands inside them. rcx = the NetAIManipulator.
const ENEMY_APPLY_OFFSET: usize = 0x1_403d_4730 - 0x1_4000_0000;
const ENEMY_APPLY_PROLOGUE: [u8; 16] = [0x48, 0x8B, 0xC4, 0x48, 0x89, 0x58, 0x18, 0x48, 0x89, 0x78, 0x20, 0x55, 0x48, 0x8D, 0x68, 0xA1];
/// The apply's only call returns here (inside the manipulator's update, [`ENEMY_UPDATE_OFFSET`]); the port script
/// checks the call.
const ENEMY_APPLY_RETURN_OFFSET: usize = 0x1_403d_3d52 - 0x1_4000_0000;
#[cfg_attr(not(test), allow(dead_code))]
const ENEMY_UPDATE_OFFSET: usize = 0x1_403d_3b10 - 0x1_4000_0000;
/// The move's snap test (log only): cmp byte [rdi+100h],0; je (short); lea rdx,[rdi+0E0h]: the 16 bytes the hook moves
/// (ilhook re-encodes the short jump); no jump of the image lands inside them. rdi = the manipulator. The apply's
/// return site cannot be hooked: a jump lands inside its first 14 bytes.
const ENEMY_SNAP_OFFSET: usize = 0x1_403d_4056 - 0x1_4000_0000;
const ENEMY_SNAP_PROLOGUE: [u8; 16] = [0x80, 0xBF, 0x00, 0x01, 0x00, 0x00, 0x00, 0x74, 0x25, 0x48, 0x8D, 0x97, 0xE0, 0x00, 0x00, 0x00];
/// The NetAIManipulator's time since its last record and its jump-to-target flag (its owner is at +0xA8 too).
const ENEMY_TIME: usize = 0x104;
const ENEMY_SNAP: usize = 0x100;
/// Its jump limit (m/s; NpcParam +0x90, written at its creation `0x1403D3013` and read only by the apply `0x1403D4848`:
/// every function of the class read, 2.7.2.0).
const ENEMY_LIMIT: usize = 0xA0;
/// A 0x04 record's word for a place on a moving platform (i16 at +0x30; under 0: the plain place at +0).
const RECORD_PLATFORM: usize = 0x30;
/// The Network manipulator's target (what the player chase follows), and the ChrIns byte that says that a copy's last target
/// was a place on a moving platform.
const MANIP_TARGET: usize = 0xE0;
const CHR_ON_PLATFORM: usize = 0x364;
static ENEMY_FLOOR_HOOKED: AtomicBool = AtomicBool::new(false);
/// The enemy chase's window counters (every enemy copy; enemy_sync's 5 s line takes them): applies, the time base at each
/// apply in frames (1, 2, 3+, before the floor) at update mode 0 or 1 and, apart (review 2026-12-07: research 4's
/// inference that a mode N >= 2 gives N frames is checked by them), at a slower update mode (not floored), floors
/// written, snaps.
static ENEMY_APPLIES: AtomicU32 = AtomicU32::new(0);
static ENEMY_AT_FRAMES: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];
static ENEMY_SLOW_AT_FRAMES: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];
static ENEMY_FLOORS: AtomicU32 = AtomicU32::new(0);
static ENEMY_SNAPS: AtomicU32 = AtomicU32::new(0);

static BASE: AtomicUsize = AtomicUsize::new(0);
/// This game's frame-time average (f32 bits; 0 = none yet, read as 1/60 s).
static DT_EWMA: AtomicU32 = AtomicU32::new(0);
/// This frame's other players' characters (ChrIns addresses, 0 = none), refreshed every tick.
static REMOTES: [AtomicUsize; 8] = [const { AtomicUsize::new(0) }; 8];
/// In a session (lobby Host or Client) and in the world (protocol 6), as of the last tick.
static SESSION_OK: AtomicBool = AtomicBool::new(false);
/// The session's roster holds another player, as of the last tick (B3's budget is per session with another player).
static ROSTER_OTHERS: AtomicBool = AtomicBool::new(false);
/// In a session (lobby Host or Client), whatever the protocol, as of the last tick: a load inside the session (protocol
/// 7 and on, lobby kept) does not end B3's session (build 22 review).
static IN_LOBBY: AtomicBool = AtomicBool::new(false);
/// Window counters (the 5 s line) of the other player the line follows ([`REMOTES`]`[0]`, the same pick as
/// [`partner_position`]): applies, the time base at each apply in frames (1, 2, 3+), floors written, snaps. The floor
/// itself is written for every other player.
static APPLIES: AtomicU32 = AtomicU32::new(0);
static AT_FRAMES: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];
static FLOORS: AtomicU32 = AtomicU32::new(0);
static SNAPS: AtomicU32 = AtomicU32::new(0);
static LAST_TICK: Mutex<Option<Instant>> = Mutex::new(None);

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects (a manipulator the game is applying, its owner, the stack).
    unsafe { (addr as *const T).read_volatile() }
}

/// Whether `chr` is one of this frame's other players.
fn is_remote(chr: usize) -> bool {
    chr >= 0x10000 && REMOTES.iter().any(|r| r.load(Ordering::Relaxed) == chr)
}

/// Whether an enemy copy at update mode `mode` (ChrIns +0xB4) gets the floor (pure): 0 (every frame) and 1 (every
/// frame, the omission level's own value) do; a mode N of 2 or more updates every Nth frame with N frames as its time,
/// so its time base is already N frames (research 4); -2 (no update) and anything else are left alone.
fn enemy_floored_at(mode: i32) -> bool {
    mode == 0 || mode == 1
}

/// Whether the enemy floor's hooks are in (spec 02's `enemy_floor`, with `smooth_enemy` on).
pub(crate) fn enemy_floor_hooked() -> bool {
    ENEMY_FLOOR_HOOKED.load(Ordering::Relaxed)
}

/// (In a session as Host or Client, and in the world at protocol 6) as of the last tick.
pub(crate) fn session_flags() -> (bool, bool) {
    (IN_LOBBY.load(Ordering::Relaxed), SESSION_OK.load(Ordering::Relaxed))
}

/// Whether an apply of `owner` counts in the window line, which follows the first other player `first` (pure).
fn counted(owner: usize, first: usize) -> bool {
    owner >= 0x10000 && owner == first
}

fn code_reads(site: usize, expected: &[u8]) -> bool {
    // The game's bytes, read through every hook and patch this mod placed (spec 07, PORT item 149).
    crate::patch::code_matches(site, expected)
}

fn in_session() -> bool {
    crate::sdk::with_instance::<eldenring::cs::CSSessionManager, _>(|s| {
        matches!(crate::session::read(s).lobby_state, eldenring::cs::LobbyState::Host | eldenring::cs::LobbyState::Client)
    })
    .unwrap_or(false)
}

/// Hook the two moments (boot, with `gameplay.solo_rules`), and the chase's apply and its return site.
pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    install_chase(base);
    if crate::solo_rules::smooth_enemy_off_at_start() {
        log::info!("partner_motion: smooth_enemy is off in the switch file - the enemy chase is not hooked (enemy copies as the game does it)");
    } else {
        install_enemy_chase(base);
    }
    type Body = fn();
    let hooks: [(&str, usize, &[u8], Body); 2] = [
        ("update-rate decision", base + OMISSION_OFFSET, &OMISSION_PROLOGUE, before_omission),
        ("player sync send", base + SYNC_SEND_OFFSET, &SYNC_SEND_PROLOGUE, before_sync_send),
    ];
    for (name, site, bytes, body) in hooks {
        if !code_reads(site, bytes) {
            log::warn!("partner_motion: the {name} at {site:#x} does not read as expected; not hooked");
            continue;
        }
        // SAFETY: a byte-checked function entry with no relative instructions in the stolen bytes; the
        // callback writes only the game's own per-character fields named above, on the game's thread.
        let hook = unsafe {
            crate::hook::place_jmp_back(
                name,
                site,
                move |_regs: *mut ilhook::x64::Registers| {
                    let _ = std::panic::catch_unwind(body);
                },
                ilhook::x64::CallbackOption::None,
                ilhook::x64::HookFlags::empty(),
            )
        };
        match hook {
            Ok(h) => {
                std::mem::forget(h);
                log::info!("partner_motion: {name} hooked at {site:#x}");
            }
            Err(e) => log::warn!("partner_motion: {name} hook failed: {e:?}"),
        }
    }
}

/// The chase's apply (its time base floor) and its return site (the snap count), byte-checked. Installed whatever the
/// switches say (they are read at every apply, so the live file turns them on and off).
fn install_chase(base: usize) {
    let site = base + CHASE_OFFSET;
    if !code_reads(site, &CHASE_PROLOGUE) {
        log::warn!("partner_motion: the chase reads differently at {site:#x} — not hooked (movement as the game does it)");
        return;
    }
    // SAFETY: a byte-checked function entry with no relative instruction in the 15 moved bytes; the callback reads the
    // entry registers and the return address, and writes only the game's own time field of a remote player's
    // manipulator, before the function reads it.
    let hook = unsafe {
        crate::hook::place_jmp_back(
            "partner_motion: CHASE_OFFSET",
            site,
            |regs: *mut ilhook::x64::Registers| {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| on_chase(regs)));
            },
            ilhook::x64::CallbackOption::None,
            ilhook::x64::HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            let on = if crate::solo_rules::live_smooth_partner() { "on" } else { "off" };
            log::info!("partner_motion: the chase hooked at {site:#x} (two-frame time base: {on})");
        }
        Err(e) => {
            log::warn!("partner_motion: the chase reads differently at {site:#x} — not hooked (movement as the game does it): {e:?}");
            return;
        }
    }
    install_rider_chase(base);
    let done = base + CHASE_DONE_OFFSET;
    if !code_reads(done, &CHASE_DONE_PROLOGUE) {
        log::warn!("partner_motion: the chase's return site reads differently at {done:#x} — snaps not counted");
        return;
    }
    // SAFETY: two byte-checked rip-free movs that no jump lands inside; the callback only reads rdi's fields and counts.
    let hook = unsafe {
        crate::hook::place_jmp_back(
            "partner_motion: CHASE_DONE_OFFSET",
            done,
            |regs: *mut ilhook::x64::Registers| {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| on_chase_done(regs)));
            },
            ilhook::x64::CallbackOption::None,
            ilhook::x64::HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("partner_motion: the chase's return site hooked at {done:#x} (snap count, net_watch)");
        }
        Err(e) => log::warn!("partner_motion: the chase's return site hook failed: {e:?} — snaps not counted"),
    }
}

/// Spec 2026-12-09/11 decision 3: the rider time base inside the chase's apply (byte-checked; `rider_no_snap` is read at
/// every apply, so the live file turns it on and off; the counts run either way).
fn install_rider_chase(base: usize) {
    let site = base + RIDER_CHASE_OFFSET;
    if !code_reads(site, &RIDER_CHASE_PROLOGUE) {
        log::warn!("partner_motion: the chase's time base read reads differently at {site:#x} - not hooked (riders snap as in build 25)");
        return;
    }
    // SAFETY: 14 byte-checked bytes inside the apply (a load, a compare and a short jump ilhook relocates) that no jump
    // lands inside; the callback reads rbx's fields, xmm2 and the return address, and writes only the game's own time
    // field of a remote rider's manipulator, right before the moved load reads it.
    let hook = unsafe {
        crate::hook::place_jmp_back(
            "partner_motion: RIDER_CHASE_OFFSET",
            site,
            |regs: *mut ilhook::x64::Registers| {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| on_rider_chase(regs)));
            },
            ilhook::x64::CallbackOption::None,
            ilhook::x64::HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            let on = if crate::solo_rules::live_rider_no_snap() { "on" } else { "off" };
            log::info!("partner_motion: the chase's time base read hooked at {site:#x} (riders in the saddle rest on it: {on})");
        }
        Err(e) => log::warn!("partner_motion: the chase's time base read hook failed: {e:?} - riders snap as in build 25"),
    }
}

/// Remote riders in the saddle of an active horse copy (ChrIns) and their horses' handles, set each frame by
/// `horse_watch` (spec 2026-12-09/11 decision 3).
static RIDERS: [AtomicUsize; 8] = [const { AtomicUsize::new(0) }; 8];
static RIDER_HORSES: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
/// The rider chase's counts for the 5 s riding line (taken by it): applies, time bases raised, snaps, the largest error
/// (f32 bits), the error and time base the last snap was left with (f32 bits).
static RIDER_APPLIES: AtomicU32 = AtomicU32::new(0);
static RIDER_RAISED: AtomicU32 = AtomicU32::new(0);
static RIDER_SNAPS: AtomicU32 = AtomicU32::new(0);
static RIDER_ERR_MAX: AtomicU32 = AtomicU32::new(0);
static RIDER_SNAP_ERR: AtomicU32 = AtomicU32::new(0);
static RIDER_SNAP_T: AtomicU32 = AtomicU32::new(0);
/// The riding lines of a session.
const RIDING_LINES_MAX: u32 = 120;
static RIDING_LINES: AtomicU32 = AtomicU32::new(0);

/// `horse_watch`, each frame (game thread): this frame's remote riders on an active horse copy, (rider, horse handle).
pub(crate) fn set_riders(riders: &[(usize, u64)]) {
    for (i, (slot, horse)) in RIDERS.iter().zip(RIDER_HORSES.iter()).enumerate() {
        let (r, h) = riders.get(i).copied().unwrap_or((0, 0));
        slot.store(r, Ordering::Relaxed);
        horse.store(h, Ordering::Relaxed);
    }
}

/// The other players' horses somebody is on (raw nodes 3 to 8), per [`REMOTE_HORSES`] slot.
static RIDDEN: [AtomicBool; 8] = [const { AtomicBool::new(false) }; 8];

/// `horse_watch`, each frame (game thread, after [`set_remote_horses`]): the horses (handles) a remote rider is jumping on,
/// riding or jumping off here.
pub(crate) fn set_ridden(horses: &[u64]) {
    for (slot, handle) in RIDDEN.iter().zip(&REMOTE_HORSES) {
        let h = handle.load(Ordering::Relaxed);
        slot.store(h != 0 && horses.contains(&h), Ordering::Relaxed);
    }
}

fn is_rider(chr: usize) -> bool {
    chr >= 0x10000 && RIDERS.iter().any(|r| r.load(Ordering::Relaxed) == chr)
}

/// Inside the chase's apply: a rider in the saddle of an active horse copy, in the per-frame apply, gets a time base of
/// 1.9 s (spec 2026-12-28/10 decision 3). Cheap: atomics, a few reads, one write at most.
fn on_rider_chase(regs: *mut ilhook::x64::Registers) {
    // SAFETY: ilhook's saved registers at the site (read only).
    let r = unsafe { &*regs };
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 || r.rsp == 0 || !SESSION_OK.load(Ordering::Relaxed) {
        return;
    }
    if peek::<usize>(r.rsp as usize + RIDER_CHASE_RET_AT) != base + CHASE_RETURN {
        return;
    }
    let manip = r.rbx as usize;
    if manip < 0x10000 || !is_rider(peek::<usize>(manip + MANIP_OWNER)) {
        return;
    }
    let error = f32::from_bits(r.xmm2 as u32);
    let field = manip + MANIP_TIME;
    let t = peek::<f32>(field);
    RIDER_APPLIES.fetch_add(1, Ordering::Relaxed);
    if error.is_finite() && error >= 0.0 {
        RIDER_ERR_MAX.fetch_max(error.to_bits(), Ordering::Relaxed);
    }
    let new = if crate::solo_rules::live_rider_no_snap() { motion::rider_time_base(error, t) } else { t };
    if new.to_bits() != t.to_bits() {
        // SAFETY: the time field of the manipulator in rbx, read just above; the moved load reads it next.
        unsafe { (field as *mut f32).write_volatile(new) };
        RIDER_RAISED.fetch_add(1, Ordering::Relaxed);
    }
    if !new.is_finite() || new <= 0.0 || new > motion::SNAP_TIME || error / new > motion::SNAP_SPEED {
        RIDER_SNAP_ERR.store(error.to_bits(), Ordering::Relaxed);
        RIDER_SNAP_T.store(new.to_bits(), Ordering::Relaxed);
    }
}

/// The 5 s riding window (game thread): rider-to-horse distances sampled each frame.
struct RideWindow {
    started: Instant,
    dist_sum: f32,
    dist_n: u32,
    dist_max: f32,
    horse: u64,
}

static RIDE_WINDOW: Mutex<Option<RideWindow>> = Mutex::new(None);

/// The riding line (pure).
#[allow(clippy::too_many_arguments)]
fn riding_text(secs: f32, applies: u32, raised: u32, snaps: u32, err_max: f32, last_snap: Option<(f32, f32)>, dist: Option<(f32, f32)>, horse_rate: Option<f32>, on: bool) -> String {
    let snap = last_snap.map_or_else(String::new, |(e, t)| format!(" (last at error {e:.2} m, time base {t:.3} s)"));
    let dist = dist.map_or_else(|| "?".to_string(), |(mean, max)| format!("mean {mean:.2} m max {max:.2} m"));
    let rate = horse_rate.map_or_else(|| "?".to_string(), |r| format!("{r:.0}/s"));
    format!(
        "partner_motion: riding window {secs:.1} s: rider chase applies {applies} ({raised} time bases raised; rider_no_snap {}), snaps {snaps}{snap}, largest error {err_max:.2} m; rider-to-horse distance {dist}; horse 0x04 applies {rate}",
        if on { "on" } else { "off" }
    )
}

/// Each frame: while a remote rider rides an active horse copy, its distance to the horse; every 5 s a riding line.
fn riding_tick() {
    let rider = RIDERS[0].load(Ordering::Relaxed);
    let horse_handle = RIDER_HORSES[0].load(Ordering::Relaxed);
    let Ok(mut guard) = RIDE_WINDOW.try_lock() else { return };
    if rider == 0 || !REMOTES.iter().any(|r| r.load(Ordering::Relaxed) == rider) {
        if guard.take().is_some() {
            let _ = (RIDER_APPLIES.swap(0, Ordering::Relaxed), RIDER_RAISED.swap(0, Ordering::Relaxed), RIDER_SNAPS.swap(0, Ordering::Relaxed));
        }
        return;
    }
    let w = guard.get_or_insert_with(|| RideWindow { started: Instant::now(), dist_sum: 0.0, dist_n: 0, dist_max: 0.0, horse: horse_handle });
    w.horse = horse_handle;
    if let (Some(a), Some(b)) = (chr_position(rider), crate::horse_watch::chr_by_handle(horse_handle).and_then(chr_position)) {
        let d = dist(a, b);
        if d.is_finite() {
            w.dist_sum += d;
            w.dist_n += 1;
            w.dist_max = w.dist_max.max(d);
        }
    }
    let secs = w.started.elapsed().as_secs_f32();
    if secs < WINDOW {
        return;
    }
    let applies = RIDER_APPLIES.swap(0, Ordering::Relaxed);
    let raised = RIDER_RAISED.swap(0, Ordering::Relaxed);
    let snaps = RIDER_SNAPS.swap(0, Ordering::Relaxed);
    let err_max = f32::from_bits(RIDER_ERR_MAX.swap(0, Ordering::Relaxed));
    let (se, st) = (RIDER_SNAP_ERR.swap(0, Ordering::Relaxed), RIDER_SNAP_T.swap(0, Ordering::Relaxed));
    let last_snap = (se != 0 || st != 0).then(|| (f32::from_bits(se), f32::from_bits(st)));
    let dist = (w.dist_n > 0).then(|| (w.dist_sum / w.dist_n as f32, w.dist_max));
    if applies > 0 && crate::door_watch::take_line(&RIDING_LINES, RIDING_LINES_MAX, "partner_motion: riding lines") {
        log::info!("{}", riding_text(secs, applies, raised, snaps, err_max, last_snap, dist, horse_apply_rate(w.horse), crate::solo_rules::live_rider_no_snap()));
    }
    *w = RideWindow { started: Instant::now(), dist_sum: 0.0, dist_n: 0, dist_max: 0.0, horse: horse_handle };
}

/// Per [`REMOTE_HORSES`] slot, for the pair line (taken by it): jumps, records that came after 3 frames or more, the longest
/// gap between two (ms).
static HORSE_JUMPS: [AtomicU32; 8] = [const { AtomicU32::new(0) }; 8];
static HORSE_LATE: [AtomicU32; 8] = [const { AtomicU32::new(0) }; 8];
static HORSE_GAP_MS: [AtomicU32; 8] = [const { AtomicU32::new(0) }; 8];
/// The pair lines of a session.
const PAIR_LINES_MAX: u32 = 240;
static PAIR_LINES: AtomicU32 = AtomicU32::new(0);

/// One ridden horse copy's 5 s window: its steps, measured without the map's origin shifts (place - ChrIns +0x80).
struct PairWindow {
    handle: u64,
    started: Instant,
    last: Option<[f32; 3]>,
    steps: Vec<f32>,
}

static PAIR_WINDOWS: Mutex<[Option<PairWindow>; 8]> = Mutex::new([const { None }; 8]);

/// The pair line (pure): `steps` of the frames in which the horse moved.
fn pair_text(steps: &[f32], jumps: u32, late: u32, gap_ms: u32) -> String {
    let n = steps.len().max(1) as f32;
    let mean = steps.iter().sum::<f32>() / n;
    let spread = (steps.iter().map(|s| (s - mean).powi(2)).sum::<f32>() / n).sqrt();
    let max = steps.iter().copied().fold(0.0f32, f32::max);
    format!(
        "riding pair: horse jumps {jumps}, horse step mean {mean:.3} spread {spread:.3} max {max:.2}, late records {late}, longest gap {gap_ms} ms"
    )
}

/// Each frame: every remote horse somebody is on, its step; every 5 s of a ride in which it moved, a pair line.
fn pair_tick() {
    let Ok(mut windows) = PAIR_WINDOWS.try_lock() else { return };
    for (i, w) in windows.iter_mut().enumerate() {
        let handle = REMOTE_HORSES[i].load(Ordering::Relaxed);
        let take = || (HORSE_JUMPS[i].swap(0, Ordering::Relaxed), HORSE_LATE[i].swap(0, Ordering::Relaxed), HORSE_GAP_MS[i].swap(0, Ordering::Relaxed));
        if !RIDDEN[i].load(Ordering::Relaxed) || w.as_ref().is_some_and(|w| w.handle != handle) {
            *w = None;
            continue;
        }
        // Its modules are read only while its active bit is set.
        let Some(horse) = crate::horse_watch::chr_by_handle(handle).filter(|h| peek::<u8>(h + CHR_FLAGS_1C8) & 0x10 != 0) else { continue };
        let Some(pos) = chr_position(horse) else { continue };
        let w = w.get_or_insert_with(|| {
            let _ = take();
            PairWindow { handle, started: Instant::now(), last: None, steps: Vec::new() }
        });
        let at: [f32; 3] = std::array::from_fn(|k| pos[k] - peek::<f32>(horse + CHR_CHUNK + 4 * k));
        if let Some(last) = w.last.replace(at) {
            let step = dist(last, at);
            if step.is_finite() && step > STILL && w.steps.len() < 4096 {
                w.steps.push(step);
            }
        }
        if w.started.elapsed().as_secs_f32() < WINDOW {
            continue;
        }
        let (jumps, late, gap) = take();
        if w.steps.iter().sum::<f32>() > 1.0 && crate::door_watch::take_line(&PAIR_LINES, PAIR_LINES_MAX, "partner_motion: riding pair lines") {
            log::info!("{}", pair_text(&w.steps, jumps, late, gap));
        }
        w.started = Instant::now();
        w.steps.clear();
    }
}

/// This frame's number (the tick's), and per [`REMOTES`] / [`REMOTE_HORSES`] slot the last target a chase was given with the
/// frame it was given in (0: none, or on a moving platform), for `horse_watch`'s anchor. The frame is written last.
static FRAME: AtomicU32 = AtomicU32::new(1);

struct Target {
    at: [AtomicU32; 3],
    frame: AtomicU32,
}

impl Target {
    const fn new() -> Self {
        Self { at: [const { AtomicU32::new(0) }; 3], frame: AtomicU32::new(0) }
    }

    fn set(&self, at: Option<[f32; 3]>) {
        self.frame.store(0, Ordering::Relaxed);
        if let Some(at) = at {
            for (slot, v) in self.at.iter().zip(at) {
                slot.store(v.to_bits(), Ordering::Relaxed);
            }
            self.frame.store(FRAME.load(Ordering::Relaxed), Ordering::Release);
        }
    }

    fn get(&self) -> (u32, [f32; 3]) {
        let frame = self.frame.load(Ordering::Acquire);
        (frame, std::array::from_fn(|i| f32::from_bits(self.at[i].load(Ordering::Relaxed))))
    }
}

static RIDER_TARGETS: [Target; 8] = [const { Target::new() }; 8];
static HORSE_TARGETS: [Target; 8] = [const { Target::new() }; 8];

/// Where the last frame's messages put a remote rider and its horse, when both got one in that same frame (so both are in the
/// same coordinates), and that frame's number.
pub(crate) fn fresh_targets(rider: usize, horse: u64) -> Option<([f32; 3], [f32; 3], u32)> {
    let i = REMOTES.iter().position(|r| rider >= 0x10000 && r.load(Ordering::Relaxed) == rider)?;
    let (rf, r) = RIDER_TARGETS[i].get();
    let (hf, h) = HORSE_TARGETS[remote_horse_slot(horse)?].get();
    (rf != 0 && rf == hf && FRAME.load(Ordering::Relaxed).wrapping_sub(rf) <= 1).then_some((r, h, rf))
}

/// The enemy copy's record apply (its time base floor) and the move's snap test (the snap count), byte-checked. The
/// switch is read at every apply.
fn install_enemy_chase(base: usize) {
    let site = base + ENEMY_APPLY_OFFSET;
    if !code_reads(site, &ENEMY_APPLY_PROLOGUE) {
        log::warn!("partner_motion: the enemy chase reads differently at {site:#x} - not hooked (enemy copies as the game does it)");
        return;
    }
    // SAFETY: a byte-checked function entry with no relative instruction in the 16 moved bytes; the callback reads the
    // entry registers and the return address, and writes only the game's own time field of an enemy copy's manipulator,
    // before the function reads it.
    let hook = unsafe {
        crate::hook::place_jmp_back(
            "partner_motion: ENEMY_APPLY_OFFSET",
            site,
            |regs: *mut ilhook::x64::Registers| {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| on_enemy_apply(regs)));
            },
            ilhook::x64::CallbackOption::None,
            ilhook::x64::HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            ENEMY_FLOOR_HOOKED.store(true, Ordering::Relaxed);
            let on = if crate::solo_rules::live_smooth_enemy() { "on" } else { "off" };
            log::info!("partner_motion: the enemy chase hooked at {site:#x} (two-frame time base: {on})");
        }
        Err(e) => {
            log::warn!("partner_motion: the enemy chase reads differently at {site:#x} - not hooked (enemy copies as the game does it): {e:?}");
            return;
        }
    }
    let snap = base + ENEMY_SNAP_OFFSET;
    if !code_reads(snap, &ENEMY_SNAP_PROLOGUE) {
        log::warn!("partner_motion: the enemy chase's snap test reads differently at {snap:#x} - enemy snaps not counted");
        return;
    }
    // SAFETY: a byte-checked compare, short jump and lea that no jump lands inside (ilhook re-encodes the jump); the
    // callback only reads rdi's fields and counts.
    let hook = unsafe {
        crate::hook::place_jmp_back(
            "partner_motion: ENEMY_SNAP_OFFSET",
            snap,
            |regs: *mut ilhook::x64::Registers| {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| on_enemy_snap(regs)));
            },
            ilhook::x64::CallbackOption::None,
            ilhook::x64::HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("partner_motion: the enemy chase's snap test hooked at {snap:#x} (enemy snap count)");
        }
        Err(e) => log::warn!("partner_motion: the enemy chase's snap test hook failed: {e:?} - enemy snaps not counted"),
    }
}

/// On entry to the enemy copy's record apply (from the manipulator's update only; rcx = the manipulator, rdx = the record),
/// in a session: a remote player's ridden horse gets its own time base and limit, any other copy the floor (when updated
/// every frame, [`enemy_floored_at`]) and the game's own jump distance; the window counters move. Cheap: atomics, a dozen
/// reads, two writes at most.
fn on_enemy_apply(regs: *mut ilhook::x64::Registers) {
    // SAFETY: ilhook's saved registers of this call (read only).
    let r = unsafe { &*regs };
    let base = BASE.load(Ordering::Relaxed);
    if base == 0
        || r.rsp == 0
        || !SESSION_OK.load(Ordering::Relaxed)
        || peek::<usize>(r.rsp as usize) != base + ENEMY_APPLY_RETURN_OFFSET
    {
        return;
    }
    let manip = r.rcx as usize;
    let owner = peek::<usize>(manip + MANIP_OWNER);
    if owner < 0x10000 || is_remote(owner) {
        return;
    }
    let field = manip + ENEMY_TIME;
    let t = peek::<f32>(field);
    let ewma = f32::from_bits(DT_EWMA.load(Ordering::Relaxed));
    ENEMY_APPLIES.fetch_add(1, Ordering::Relaxed);
    let new_rule = crate::solo_rules::live_horse_no_jump();
    let slot = remote_horse_slot(peek::<u64>(owner + 8));
    // Where the apply will send the copy (`0x1403D4540`): nothing for a record on a moving platform.
    let record = r.rdx as usize;
    let target = (record >= 0x10000 && (new_rule || slot.is_some()) && peek::<i16>(record + RECORD_PLATFORM) < 0)
        .then(|| std::array::from_fn::<f32, 3, _>(|i| peek::<f32>(record + 4 * i) + peek::<f32>(owner + CHR_CHUNK + 4 * i)));
    let error = target.and_then(|to| chr_position(owner).map(|at| dist(to, at)));
    let bucket = motion::frames_bucket(t, ewma) - 1;
    let write = |new: f32| {
        if new.to_bits() != t.to_bits() {
            // SAFETY: the time field of the manipulator the game passed in, read just above; the function reads it next.
            unsafe { (field as *mut f32).write_volatile(new) };
            ENEMY_FLOORS.fetch_add(1, Ordering::Relaxed);
        }
    };
    if let Some(slot) = slot {
        let now = crate::net_watch::mono_ms();
        let prev = HORSE_APPLY_MS[slot].swap(now + 1, Ordering::Relaxed);
        note_horse_apply(slot, now);
        HORSE_TARGETS[slot].set(target);
        let since = (prev != 0).then(|| Duration::from_millis(now.saturating_sub(prev - 1)));
        // Spec 2026-12-28/10 decision 1: a horse somebody is on never jumps over a late record.
        let ridden = RIDDEN[slot].load(Ordering::Relaxed);
        let chase = (new_rule && ridden).then(|| motion::horse_time_base(error, t, ewma));
        horse_limit(manip, slot, chase.is_some_and(|c| c.raised));
        if ridden {
            if bucket == 2 {
                HORSE_LATE[slot].fetch_add(1, Ordering::Relaxed);
            }
            if let Some(gap) = since {
                HORSE_GAP_MS[slot].fetch_max(gap.as_millis().min(60_000) as u32, Ordering::Relaxed);
            }
        }
        if let Some(chase) = chase {
            ENEMY_AT_FRAMES[bucket].fetch_add(1, Ordering::Relaxed);
            HORSE_FLOOR_KEPT.fetch_add(1, Ordering::Relaxed);
            write(chase.time);
            return;
        }
        // Spec 2026-12-08/03 F4: a horse nobody is on follows the game's own chase rule when its records come at the game's
        // own pace; one sent every frame (a build 24 peer's fast sync) keeps the floor.
        if crate::solo_rules::live_horse_copy_vanilla_sync() {
            if flip::remote_horse_floor_off(since) {
                HORSE_FLOOR_OFF.fetch_add(1, Ordering::Relaxed);
                return;
            }
            HORSE_FLOOR_KEPT.fetch_add(1, Ordering::Relaxed);
        }
    }
    let floored = enemy_floored_at(peek::<i32>(owner + CHR_OMISSION));
    let counts = if floored { &ENEMY_AT_FRAMES } else { &ENEMY_SLOW_AT_FRAMES };
    counts[bucket].fetch_add(1, Ordering::Relaxed);
    let frames = motion::floor_frames(crate::solo_rules::live_smooth_enemy(), crate::solo_rules::live_smooth_partner_more());
    if new_rule {
        // Decision 2. A copy at a slower update mode has its N frames as its time already: no floor, but its jump distance
        // shrinks with our every-frame records all the same.
        write(motion::enemy_time_base(error, t, ewma, peek::<f32>(manip + ENEMY_LIMIT), if floored { frames } else { frames.min(1) }));
    } else if floored {
        write(motion::chase_time(t, ewma, frames));
    }
}

/// Another player's horse copy's jump limit: raised for this record, or the game's own again (only the apply reads the
/// field, so putting it back at the next record is in time; a copy that gets none any more is gone or parked).
fn horse_limit(manip: usize, slot: usize, raise: bool) {
    let at = manip + ENEMY_LIMIT;
    let now = peek::<f32>(at);
    let new = if raise {
        if now != motion::HORSE_LIMIT {
            HORSE_LIMIT_WAS[slot].store(now.to_bits(), Ordering::Relaxed);
        }
        motion::HORSE_LIMIT
    } else if now == motion::HORSE_LIMIT {
        match f32::from_bits(HORSE_LIMIT_WAS[slot].load(Ordering::Relaxed)) {
            was if was > 0.0 => was,
            _ => motion::HORSE_GAME_LIMIT,
        }
    } else {
        now
    };
    if new.to_bits() != now.to_bits() {
        // SAFETY: the limit field of the NetAI manipulator the game passed in, read just above and by the apply next.
        unsafe { (at as *mut f32).write_volatile(new) };
    }
}

/// At the move's snap test: the apply chose to jump an enemy copy to its target (flag +0x100; only the apply sets it).
fn on_enemy_snap(regs: *mut ilhook::x64::Registers) {
    if !SESSION_OK.load(Ordering::Relaxed) {
        return;
    }
    // SAFETY: ilhook's saved registers of this call (read only): rdi = the manipulator (the update's own register).
    let manip = unsafe { (*regs).rdi } as usize;
    if manip >= 0x10000 && peek::<u8>(manip + ENEMY_SNAP) != 0 {
        ENEMY_SNAPS.fetch_add(1, Ordering::Relaxed);
        if let Some(slot) = remote_horse_slot(peek::<u64>(peek::<usize>(manip + MANIP_OWNER) + 8)) {
            HORSE_JUMPS[slot].fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// enemy_sync's 5 s line, the enemy chase part: applies a second, the time base at the applies at mode 0/1 and at a
/// slower update mode, floors, snaps; the counters start again. Also the window's applies (the line is written while
/// fast sync is off too when enemy copies moved).
pub(crate) fn enemy_chase_text(secs: f32) -> (String, u32) {
    let applies = ENEMY_APPLIES.swap(0, Ordering::Relaxed);
    let take = |a: &[AtomicU32; 3]| [a[0].swap(0, Ordering::Relaxed), a[1].swap(0, Ordering::Relaxed), a[2].swap(0, Ordering::Relaxed)];
    let at = take(&ENEMY_AT_FRAMES);
    let slow = take(&ENEMY_SLOW_AT_FRAMES);
    let floors = ENEMY_FLOORS.swap(0, Ordering::Relaxed);
    let snaps = ENEMY_SNAPS.swap(0, Ordering::Relaxed);
    if !enemy_floor_hooked() {
        return ("; enemy chase not hooked".to_string(), 0);
    }
    (enemy_chase_words(secs, applies, at, slow, floors, snaps), applies)
}

/// The enemy chase part of the 5 s line (pure): a slower mode's applies get their own 1/2/3+ frame buckets, so a mode
/// N >= 2 apply at one frame (research 4's inference wrong) shows.
fn enemy_chase_words(secs: f32, applies: u32, at: [u32; 3], slow: [u32; 3], floors: u32, snaps: u32) -> String {
    format!(
        "; enemy chase applies {:.0}/s, at 1/2/3+ frames {}/{}/{}, at a slower update mode {} (at 1/2/3+ frames {}/{}/{}), floors {floors}, snaps {snaps}",
        applies as f32 / secs.max(0.001),
        at[0],
        at[1],
        at[2],
        slow.iter().sum::<u32>(),
        slow[0],
        slow[1],
        slow[2]
    )
}

/// On entry to the chase's apply: for the per-frame apply of another player's character in a session, the time base is
/// floored ([`motion::chase_time`]) and the window counters move. Cheap: atomics and four reads; one write at most.
fn on_chase(regs: *mut ilhook::x64::Registers) {
    // SAFETY: ilhook's saved registers of this call (read only).
    let r = unsafe { &*regs };
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 || r.rsp == 0 || !SESSION_OK.load(Ordering::Relaxed) || peek::<usize>(r.rsp as usize) != base + CHASE_RETURN {
        return;
    }
    let manip = r.rcx as usize;
    let owner = peek::<usize>(manip + MANIP_OWNER);
    if !is_remote(owner) {
        return;
    }
    let field = manip + MANIP_TIME;
    let t = peek::<f32>(field);
    let ewma = f32::from_bits(DT_EWMA.load(Ordering::Relaxed));
    let count = counted(owner, REMOTES[0].load(Ordering::Relaxed));
    if crate::solo_rules::live_copy_flip_watch()
        && let Some(i) = REMOTES.iter().position(|r| r.load(Ordering::Relaxed) == owner)
    {
        CHASE_AT_MS[i].store(crate::net_watch::mono_ms() + 1, Ordering::Relaxed);
        CHASE_T[i].store(t.to_bits(), Ordering::Relaxed);
    }
    if count {
        APPLIES.fetch_add(1, Ordering::Relaxed);
        AT_FRAMES[motion::frames_bucket(t, ewma) - 1].fetch_add(1, Ordering::Relaxed);
    }
    let frames = motion::floor_frames(crate::solo_rules::live_smooth_partner(), crate::solo_rules::live_smooth_partner_more());
    if frames == 0 || peek::<i32>(owner + CHR_OMISSION) != 0 {
        return;
    }
    let floored = motion::chase_time(t, ewma, frames);
    if floored.to_bits() != t.to_bits() {
        // SAFETY: the time field of the manipulator the game passed in, read just above; the function reads it next.
        unsafe { (field as *mut f32).write_volatile(floored) };
        if count {
            FLOORS.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// At the apply's return site (`net_watch`): the apply chose to jump to the target (flag +0x120) for the other player the
/// window line follows.
fn on_chase_done(regs: *mut ilhook::x64::Registers) {
    // Spec 2026-12-09/11: a rider's snap (the riding line), whatever the other switches say.
    if SESSION_OK.load(Ordering::Relaxed) {
        // SAFETY: as below (read only).
        let manip = unsafe { (*regs).rdi } as usize;
        if manip >= 0x10000 {
            let owner = peek::<usize>(manip + MANIP_OWNER);
            if peek::<u8>(manip + MANIP_SNAP) != 0 && is_rider(owner) {
                RIDER_SNAPS.fetch_add(1, Ordering::Relaxed);
            }
            if let Some(i) = REMOTES.iter().position(|r| owner >= 0x10000 && r.load(Ordering::Relaxed) == owner) {
                let plain = peek::<u8>(owner + CHR_ON_PLATFORM) == 0;
                RIDER_TARGETS[i].set(plain.then(|| std::array::from_fn(|k| peek::<f32>(manip + MANIP_TARGET + 4 * k))));
            }
        }
    }
    let flips = crate::solo_rules::live_copy_flip_watch();
    if !(crate::solo_rules::live_net_watch() || flips) || !SESSION_OK.load(Ordering::Relaxed) {
        return;
    }
    // SAFETY: ilhook's saved registers of this call (read only): rdi = the manipulator (callee-saved in 0x1403D6940).
    let manip = unsafe { (*regs).rdi } as usize;
    if flips && peek::<u8>(manip + MANIP_SNAP) != 0 {
        let owner = peek::<usize>(manip + MANIP_OWNER);
        if let Some(i) = REMOTES.iter().position(|r| owner >= 0x10000 && r.load(Ordering::Relaxed) == owner) {
            CHASE_SNAPS[i].fetch_add(1, Ordering::Relaxed);
        }
    }
    if !crate::solo_rules::live_net_watch() {
        return;
    }
    if counted(peek::<usize>(manip + MANIP_OWNER), REMOTES[0].load(Ordering::Relaxed)) && peek::<u8>(manip + MANIP_SNAP) != 0 {
        SNAPS.fetch_add(1, Ordering::Relaxed);
    }
}

/// Every tick: this frame's other players and the session state for the hooks, and the frame-time average.
fn refresh_chase_inputs() {
    let now = Instant::now();
    if let Ok(mut last) = LAST_TICK.try_lock()
        && let Some(prev) = last.replace(now)
    {
        let prev_avg = f32::from_bits(DT_EWMA.load(Ordering::Relaxed));
        DT_EWMA.store(motion::dt_ewma(prev_avg, (now - prev).as_secs_f32()).to_bits(), Ordering::Relaxed);
    }
    let (lobby, ok, others) = crate::sdk::with_instance::<eldenring::cs::CSSessionManager, _>(|s| {
        let lobby = matches!(crate::session::read(s).lobby_state, eldenring::cs::LobbyState::Host | eldenring::cs::LobbyState::Client);
        let ok = lobby && peek::<u32>(s as *const eldenring::cs::CSSessionManager as usize + 0x10) == 6;
        (lobby, ok, ok && s.players.iter().any(|p| !p.is_local_player))
    })
    .unwrap_or((false, false, false));
    IN_LOBBY.store(lobby, Ordering::Relaxed);
    SESSION_OK.store(ok, Ordering::Relaxed);
    ROSTER_OTHERS.store(others, Ordering::Relaxed);
    let mut found = [0usize; 8];
    if ok {
        let _ = crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
            let main = wcm.main_player.as_ref().map(|p| p.as_ptr() as usize);
            let set = &wcm.player_chr_set;
            let mut n = 0;
            for i in 0..set.capacity as usize {
                if n == found.len() {
                    break;
                }
                // SAFETY: an index inside the set's entry array.
                let entry = unsafe { set.entries.as_ptr().add(i) };
                // SAFETY: plain reads of the entry's pointer and status (raw byte).
                let (chr, status) = unsafe {
                    (
                        std::ptr::read(std::ptr::addr_of!((*entry).chr_ins)),
                        std::ptr::read(std::ptr::addr_of!((*entry).chr_load_status).cast::<u8>()),
                    )
                };
                let Some(chr) = chr else { continue };
                let addr = chr.as_ptr() as usize;
                if Some(addr) == main || status != 4 {
                    continue;
                }
                // SAFETY: an entry at the normal active status: its ChrIns is wired.
                if unsafe { chr.as_ref() }.superclass().chr_flags1c8.is_active() {
                    found[n] = addr;
                    n += 1;
                }
            }
        });
    }
    for (slot, addr) in REMOTES.iter().zip(found) {
        slot.store(addr, Ordering::Relaxed);
    }
}

/// The window line's chase part: applies a second, the time base at the applies, floors, the frame time, the switches,
/// snaps; the counters start again.
fn chase_text(secs: f32) -> String {
    let applies = APPLIES.swap(0, Ordering::Relaxed);
    let at: Vec<u32> = AT_FRAMES.iter().map(|a| a.swap(0, Ordering::Relaxed)).collect();
    let floors = FLOORS.swap(0, Ordering::Relaxed);
    let snaps = SNAPS.swap(0, Ordering::Relaxed);
    let ewma = f32::from_bits(DT_EWMA.load(Ordering::Relaxed));
    let smooth = crate::solo_rules::live_smooth_partner();
    let frames = if crate::solo_rules::live_smooth_partner_more() { 3 } else { 2 };
    format!(
        "; applies {:.0}/s, at 1/2/3+ frames {}/{}/{}, floors {floors}, dt {:.1} ms, smooth {} {frames}, snaps {snaps}",
        applies as f32 / secs.max(0.001),
        at[0],
        at[1],
        at[2],
        ewma * 1000.0,
        if smooth { "on" } else { "off" }
    )
}

/// docs/plans/2026-12-06/04 B3 (`net_watch`, log only): HP drops and animation changes on the shared clock. One per
/// session with another player in the roster: the budget and the values start again when it ends (a guest's leave and
/// rejoin is a new session on both games: the host's roster empties in between). A load inside the session (a death
/// respawn, a travel, a cutscene transfer: the lobby kept, protocol not 6) only pauses it: nothing logged, the budget
/// kept, the values read again after it (build 22 review).
struct Events {
    budget: EventBudget,
    /// Spec 2026-12-07/01 P6, review: the fight bosses' and combat-set enemies' HP lines have an allowance of their own
    /// (a second budget: `EventKind::FightHp` in a boss fight, reset with the players' at each fight's start, and
    /// `EventKind::Hp` outside one), so they never use up the players' HP lines.
    enemy_budget: EventBudget,
    own_hp: i32,
    own_anim: i32,
    partner: usize,
    partner_hp: i32,
    partner_anim: i32,
    bosses: [(u64, i32); 3],
    /// Spec 2026-12-07/01 P6 (`combat_watch`): the fight bosses' HP per boss bar slot, and the combat set's enemies'.
    boss_hp: [i32; 3],
    enemy_hp: Vec<(u64, i32)>,
    fight: bool,
    /// The last HP drop of this player or the other player (monotonic ms): the combat window of the animation lines
    /// outside boss fights.
    last_hit: Option<u64>,
    /// In such a session as of the last frame.
    live: bool,
}

impl Events {
    const fn new() -> Self {
        Self {
            budget: EventBudget::new(),
            enemy_budget: EventBudget::new(),
            own_hp: -1,
            own_anim: -1,
            partner: 0,
            partner_hp: -1,
            partner_anim: -1,
            bosses: [(u64::MAX, -1); 3],
            boss_hp: [-1; 3],
            enemy_hp: Vec::new(),
            fight: false,
            last_hit: None,
            live: false,
        }
    }

    /// Whether this frame logs (pure). `ended`: out of the lobby, or in the world with no other player in the roster:
    /// everything starts again (once). `live`: in the world with another player; not live but not ended (a load):
    /// nothing logged, the budget and the fight kept, the values read again after it.
    fn session(&mut self, ended: bool, live: bool) -> bool {
        if ended {
            if self.live {
                *self = Self::new();
            }
            return false;
        }
        if !live {
            if self.live {
                let budget = std::mem::take(&mut self.budget);
                let enemy_budget = std::mem::take(&mut self.enemy_budget);
                *self = Self { budget, enemy_budget, fight: self.fight, live: true, ..Self::new() };
            }
            return false;
        }
        self.live = true;
        true
    }
}

static EVENTS: Mutex<Events> = Mutex::new(Events::new());

/// A character's HP and current animation (id, elapsed ms): the time-act module's queue entry at its read index (the
/// SDK's `CSChrTimeActModule`: the last animation played or updated, its play time).
fn chr_state(chr: &ChrIns) -> (i32, (i32, u32)) {
    let hp = chr.modules.data.hp;
    let ta = &chr.modules.time_act;
    let slot = (ta.read_idx as usize) % ta.anim_queue.len();
    let anim = &ta.anim_queue[slot];
    let elapsed = if anim.play_time.is_finite() && anim.play_time >= 0.0 { (anim.play_time * 1000.0) as u32 } else { 0 };
    (hp, (anim.anim_id, elapsed))
}

/// Spec 2026-12-09/11 (ride traces): an other player's current animation id (its TimeAct queue's read entry), or -1 when
/// it is not one of this frame's active other players.
pub(crate) fn anim_id(chr: usize) -> i32 {
    if chr < 0x10000 || !REMOTES.iter().any(|r| r.load(Ordering::Relaxed) == chr) {
        return -1;
    }
    anim_of_active(chr).0
}

/// The current animation (id, elapsed ms) of an active character: the caller has just seen its active bit (its modules are
/// wired), on the game thread.
pub(crate) fn anim_of_active(chr: usize) -> (i32, u32) {
    // SAFETY: as above.
    chr_state(unsafe { &*(chr as *const ChrIns) }).1
}

/// [`anim_id`] as text (`?` when unknown).
pub(crate) fn anim_text(chr: usize) -> String {
    match anim_id(chr) {
        -1 => "?".to_string(),
        a => a.to_string(),
    }
}

/// The kind of this player's and the other player's HP lines (pure): with `combat_watch` on their own allowance
/// ([`motion::hp_kind`], spec 2026-12-07/01 P6); off, a boss fight's still use the fight's own cap ([`EventKind::FightHp`],
/// docs/plans/2026-12-07c/04-boss-targets-probe.md) and outside a fight build 23's plain kind (the animation lines' shared
/// allowance).
fn player_hp_kind(combat: bool, fight: bool) -> EventKind {
    if combat || fight { motion::hp_kind(fight) } else { EventKind::Plain }
}

/// A fight boss's or a combat-set enemy's HP line (spec 2026-12-07/01 P6): its own budget and cap line.
fn enemy_hp_line(budget: &mut EventBudget, kind: EventKind, what: impl FnOnce() -> String) {
    let (t, shared) = crate::net_watch::shared_clock_ms();
    match budget.take(crate::net_watch::mono_ms(), kind) {
        EventStep::Write => {
            log::info!("net: event {t} ms ({}) — {}", if shared { "shared clock" } else { "own clock" }, what());
        }
        EventStep::Cap => log::info!(
            "net: event boss and enemy HP lines: line cap reached ({} lines); nothing more of this kind is logged this session",
            motion::HP_MAX
        ),
        EventStep::FightCap { what, lines } => {
            log::info!("net: event boss and enemy HP lines: {what} cap reached for this fight ({lines} lines)")
        }
        EventStep::Quiet => {}
    }
}

fn event_line(budget: &mut EventBudget, kind: EventKind, what: impl FnOnce() -> String) {
    let (t, shared) = crate::net_watch::shared_clock_ms();
    match budget.take(crate::net_watch::mono_ms(), kind) {
        EventStep::Write => {
            log::info!("net: event {t} ms ({}) — {}", if shared { "shared clock" } else { "own clock" }, what());
        }
        EventStep::Cap if kind == EventKind::Hp => {
            log::info!("net: event HP lines: line cap reached ({} lines); nothing more of this kind is logged this session", motion::HP_MAX)
        }
        EventStep::Cap => {
            log::info!("net: event lines: line cap reached ({} lines); nothing more of this kind is logged this session", motion::EVENTS_MAX)
        }
        EventStep::FightCap { what, lines } => log::info!("net: event lines: {what} cap reached for this fight ({lines} lines)"),
        EventStep::Quiet => {}
    }
}

/// One frame of B3: this game's player and the first other player as read here (HP drops; animation changes in a boss
/// fight, and outside one within [`motion::COMBAT_WINDOW_MS`] after an HP drop of either), and the fight's bosses
/// (animation changes with their elapsed time). In a boss fight (this player's death in it included,
/// `boss_watch::fight_bosses`) the HP lines use the fight's own cap ([`EventKind::FightHp`],
/// docs/plans/2026-12-07c/04-boss-targets-probe.md), never the session's.
///
/// Spec 2026-12-07/01 P6: HP lines have their own allowance ([`motion::hp_kind`]) and are written with `net_watch` or
/// `combat_watch` on; with `combat_watch` on also each fight boss's and each combat-set enemy's HP drop (on both games:
/// the owner's real value, the copy's predicted one), and a player's HP drop opens combat_watch's combat window. The
/// animation lines stay `net_watch`'s.
fn events_tick() {
    let Ok(mut ev) = EVENTS.try_lock() else { return };
    let ev = &mut *ev;
    let (ok, others) = (SESSION_OK.load(Ordering::Relaxed), ROSTER_OTHERS.load(Ordering::Relaxed));
    // The roster is trusted only in the world (protocol 6): a load neither logs nor ends the session.
    let ended = !IN_LOBBY.load(Ordering::Relaxed) || (ok && !others);
    let (net, combat) = (crate::solo_rules::live_net_watch(), crate::solo_rules::live_combat_watch());
    if !ev.session(ended, ok && others) || !(net || combat) {
        return;
    }
    let now = crate::net_watch::mono_ms();
    // The fight kept through this player's own death in it (boss_rules drops its fight at 0 HP): a dead or held host's
    // fight lines keep the fight's caps and its bosses' lines (docs/plans/2026-12-07c/04-boss-targets-probe.md).
    let bosses = crate::boss_watch::fight_bosses();
    let fight = bosses.is_some();
    if fight && !ev.fight {
        ev.budget.fight_started();
        ev.enemy_budget.fight_started();
    }
    ev.fight = fight;
    let own = crate::sdk::with_active_main_player(|p| chr_state(p.superclass()));
    let partner = REMOTES[0].load(Ordering::Relaxed);
    if partner != ev.partner {
        ev.partner = partner;
        ev.partner_hp = -1;
        ev.partner_anim = -1;
    }
    // SAFETY: this frame's other player at the normal active status (refreshed this tick on the game thread).
    let other = (partner >= 0x10000).then(|| chr_state(unsafe { &*(partner as *const ChrIns) }));
    // The HP drops first: a hit opens the combat window for this frame's animation changes too.
    let hp_kind = player_hp_kind(combat, fight);
    if let Some((hp, _)) = own {
        if let Some(n) = motion::hp_drop(ev.own_hp, hp) {
            ev.last_hit = Some(now);
            if combat {
                crate::combat_watch::note_player_hit();
            }
            event_line(&mut ev.budget, hp_kind, || format!("own hp -{n}"));
        }
        ev.own_hp = hp;
    }
    if let Some((hp, _)) = other {
        if let Some(n) = motion::hp_drop(ev.partner_hp, hp) {
            ev.last_hit = Some(now);
            if combat {
                crate::combat_watch::note_player_hit();
            }
            event_line(&mut ev.budget, hp_kind, || format!("partner hp -{n}"));
        }
        ev.partner_hp = hp;
    }
    let enemy_kind = motion::hp_kind(fight);
    if combat {
        enemy_hp_lines(ev, enemy_kind);
    }
    if !net {
        // Without `net_watch`: the bosses' HP lines only (their animation lines are B3's).
        if combat {
            boss_lines(ev, bosses, false, enemy_kind);
        }
        return;
    }
    let anim = motion::anim_kind(fight, now, ev.last_hit);
    if let Some((_, (id, elapsed))) = own
        && id != ev.own_anim
    {
        ev.own_anim = id;
        if let Some(kind) = anim {
            event_line(&mut ev.budget, kind, || format!("own anim {id} (elapsed {elapsed} ms)"));
        }
    }
    if let Some((_, (id, elapsed))) = other
        && id != ev.partner_anim
    {
        ev.partner_anim = id;
        if let Some(kind) = anim {
            event_line(&mut ev.budget, kind, || format!("partner anim {id} (elapsed {elapsed} ms)"));
        }
    }
    boss_lines(ev, bosses, true, enemy_kind);
}

/// The fight's bosses: animation changes with their elapsed time (B3, `anims`), and with `combat_watch` their HP drops
/// (spec 2026-12-07/01 P6).
fn boss_lines(ev: &mut Events, bosses: Option<[u64; 3]>, anims: bool, hp_kind: EventKind) {
    let combat = crate::solo_rules::live_combat_watch();
    let handles = bosses.unwrap_or([u64::MAX; 3]);
    for (slot, handle) in handles.into_iter().enumerate() {
        if ev.bosses[slot].0 != handle {
            ev.bosses[slot] = (handle, -1);
            ev.boss_hp[slot] = -1;
        }
        if handle as u32 == u32::MAX {
            continue;
        }
        let Some(addr) = crate::horse_watch::chr_by_handle(handle) else { continue };
        // SAFETY: a character the game's own lookup found this frame, on the game thread.
        let (hp, (id, elapsed)) = chr_state(unsafe { &*(addr as *const ChrIns) });
        if combat {
            if let Some(n) = motion::hp_drop(ev.boss_hp[slot], hp) {
                enemy_hp_line(&mut ev.enemy_budget, hp_kind, || format!("boss hp -{n}"));
            }
            ev.boss_hp[slot] = hp;
        }
        if anims && id != ev.bosses[slot].1 {
            ev.bosses[slot].1 = id;
            event_line(&mut ev.budget, EventKind::FightAnim, || format!("boss anim {id} (elapsed {elapsed} ms)"));
        }
    }
}

/// Spec 2026-12-07/01 P6: each combat-set enemy's HP drop (combat_watch's set; the fight's bosses have their own lines).
fn enemy_hp_lines(ev: &mut Events, hp_kind: EventKind) {
    let watched = crate::combat_watch::watched_enemies();
    ev.enemy_hp.retain(|(h, _)| watched.contains(h));
    for handle in watched {
        if ev.bosses.iter().any(|b| b.0 == handle) {
            continue;
        }
        let Some(addr) = crate::horse_watch::chr_by_handle(handle) else { continue };
        // SAFETY: a character the game's own lookup found this frame, on the game thread.
        let (hp, _) = chr_state(unsafe { &*(addr as *const ChrIns) });
        let before = match ev.enemy_hp.iter_mut().find(|(h, _)| *h == handle) {
            Some(e) => std::mem::replace(&mut e.1, hp),
            None => {
                ev.enemy_hp.push((handle, hp));
                -1
            }
        };
        if let Some(n) = motion::hp_drop(before, hp) {
            enemy_hp_line(&mut ev.enemy_budget, hp_kind, || format!("enemy {handle:#x} hp -{n}"));
        }
    }
}

/// On entry to `CalcOmissionLevel`: every other player's character is updated this frame.
fn before_omission() {
    if !crate::solo_rules::live_partner_full_update() {
        return;
    }
    let _ = crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        let main = wcm.main_player.as_ref().map(|p| p.as_ptr() as usize);
        let set = &wcm.player_chr_set;
        for i in 0..set.capacity as usize {
            // SAFETY: an index inside the set's entry array.
            let entry = unsafe { set.entries.as_ptr().add(i) };
            // SAFETY: plain reads of the entry's pointer and status (raw byte).
            let (chr, status) = unsafe {
                (
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_ins)),
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_load_status).cast::<u8>()),
                )
            };
            let Some(chr) = chr else { continue };
            let addr = chr.as_ptr() as usize;
            if Some(addr) == main || status != 4 {
                continue;
            }
            // SAFETY: a remote player at the normal active status; its own force-update bit (+0x1C4 bit 1)
            // and its i32 update-rate override (+0xB8), written raw (the game also stores values the SDK's
            // enum lacks), at the moment the game reads them.
            unsafe {
                let flags = (addr + 0x1c4) as *mut u8;
                flags.write_volatile(flags.read_volatile() | 0x02);
                ((addr + 0xb8) as *mut i32).write_volatile(0);
            }
        }
    });
}

/// On entry to the player's sync send: send this frame (in a session).
fn before_sync_send() {
    if !crate::solo_rules::live_fast_sync() || !in_session() {
        return;
    }
    let _ = crate::sdk::with_active_main_player(|p| {
        // SAFETY: the active local PlayerIns's own "send the sync now" byte, read by the function this
        // hook is entering.
        unsafe { ((p as *mut eldenring::cs::PlayerIns as usize + 0x705) as *mut u8).write_volatile(1) };
    });
}

// ---- Spec 2026-12-08/03 (partners never blink after a ride; PORT item 145) ----
//
// A remote copy whose block words are re-based one way by its sample and the other way by its ride link (a ride end that
// left the rider linked to a horse copy in another block) jumps by a whole block offset every frame. `copy_flip_watch`
// (log only) notices that from the copy's own steps ([`flip::flip_frame`]: the copy jumps, this game's player does
// not), logs the episode with two frames of snapshots, and, with `ride_end_resync` on, asks `horse_watch` for the
// game's own ride end once (F3's first step). The re-sync after a failed correction (`copy_flip_rebuild`) is reserved:
// the decision is logged only. `horse_copy_vanilla_sync` (F4): the other players' horses follow the game's own enemy
// chase (no floor), and this game's own horse goes out at the game's own pace (`enemy_sync`).

use unseamless_core::motion::flip::{self, AltNote, AltWatch, FlipAction, FlipNote, FlipWatch};

/// Flip lines a session (start, progress, correction, decision, end, the ride-end lines of `horse_watch`).
const FLIP_LINES_MAX: u32 = 60;
static FLIP_LINES: AtomicU32 = AtomicU32::new(0);
/// The other players' horses (their PlayerGameData +0x950 handles, 0 = none), from `horse_watch` each frame.
static REMOTE_HORSES: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
/// When each of [`REMOTE_HORSES`] last had a 0x04 record applied (`net_watch::mono_ms` + 1; 0 = none since it was set).
static HORSE_APPLY_MS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
/// Per [`REMOTES`] slot: the last chase apply (`mono_ms` + 1), its time base (f32 bits, before the floor) and the
/// apply's snaps, for the flip lines.
static CHASE_AT_MS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
static CHASE_T: [AtomicU32; 8] = [const { AtomicU32::new(0) }; 8];
static CHASE_SNAPS: [AtomicU32; 8] = [const { AtomicU32::new(0) }; 8];
/// A ChrIns's block words (+0x30 current, +0x34 previous, +0x38 current origin, +0x3C previous origin) and its chunk
/// position (+0x80); the same fields `horse_watch` charts and pins.
const CHR_WORDS: usize = 0x30;
const CHR_CHUNK: usize = 0x80;
/// The flag byte whose bit 0x10 says that a character is active.
const CHR_FLAGS_1C8: usize = 0x1c8;

/// One flip line from the session's budget.
pub(crate) fn flip_line() -> bool {
    crate::door_watch::take_line(&FLIP_LINES, FLIP_LINES_MAX, "partner_motion: copy flip lines")
}

/// The other players' horse handles (game thread, each frame of `horse_watch`); a changed slot forgets its apply time.
pub(crate) fn set_remote_horses(handles: &[u64]) {
    for (i, slot) in REMOTE_HORSES.iter().enumerate() {
        let h = handles.get(i).copied().unwrap_or(0);
        if slot.swap(h, Ordering::Relaxed) != h {
            HORSE_APPLY_MS[i].store(0, Ordering::Relaxed);
            HORSE_COUNT_FROM_MS[i].store(0, Ordering::Relaxed);
            HORSE_COUNT[i].store(0, Ordering::Relaxed);
            HORSE_RATE[i].store(0, Ordering::Relaxed);
            HORSE_LIMIT_WAS[i].store(0, Ordering::Relaxed);
        }
    }
}

/// Per [`REMOTE_HORSES`] slot: 0x04 applies counted in the current window and when it began (`mono_ms` + 1), and the
/// last whole window's rate (f32 bits; 0 = none yet), for the ride-end line.
static HORSE_COUNT: [AtomicU32; 8] = [const { AtomicU32::new(0) }; 8];
static HORSE_COUNT_FROM_MS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
static HORSE_RATE: [AtomicU32; 8] = [const { AtomicU32::new(0) }; 8];
/// The jump limit a horse copy had before it was raised (f32 bits; 0 = not raised since the slot was set).
static HORSE_LIMIT_WAS: [AtomicU32; 8] = [const { AtomicU32::new(0) }; 8];
const HORSE_RATE_WINDOW_MS: u64 = 2000;
/// The other players' horse applies left off the floor (paced) and kept on it (sent every frame), for the 5 s line.
static HORSE_FLOOR_OFF: AtomicU32 = AtomicU32::new(0);
static HORSE_FLOOR_KEPT: AtomicU32 = AtomicU32::new(0);

/// One 0x04 apply of another player's horse (hook; atomics only).
fn note_horse_apply(slot: usize, now: u64) {
    let from = HORSE_COUNT_FROM_MS[slot].load(Ordering::Relaxed);
    if from == 0 {
        HORSE_COUNT_FROM_MS[slot].store(now + 1, Ordering::Relaxed);
        HORSE_COUNT[slot].store(1, Ordering::Relaxed);
        return;
    }
    let span = now.saturating_sub(from - 1);
    if span >= HORSE_RATE_WINDOW_MS {
        let n = HORSE_COUNT[slot].swap(1, Ordering::Relaxed);
        HORSE_RATE[slot].store((n as f32 * 1000.0 / span as f32).to_bits(), Ordering::Relaxed);
        HORSE_COUNT_FROM_MS[slot].store(now + 1, Ordering::Relaxed);
    } else {
        HORSE_COUNT[slot].fetch_add(1, Ordering::Relaxed);
    }
}

/// Another player's horse (by handle): its 0x04 applies a second over the last whole 2 s window (or the current one).
pub(crate) fn horse_apply_rate(handle: u64) -> Option<f32> {
    let slot = remote_horse_slot(handle)?;
    let rate = HORSE_RATE[slot].load(Ordering::Relaxed);
    if rate != 0 {
        return Some(f32::from_bits(rate));
    }
    let from = HORSE_COUNT_FROM_MS[slot].load(Ordering::Relaxed);
    let span = crate::net_watch::mono_ms().saturating_sub(from.checked_sub(1)?);
    (span > 0).then(|| HORSE_COUNT[slot].load(Ordering::Relaxed) as f32 * 1000.0 / span as f32)
}

/// enemy_sync's 5 s line, F4's receive part: the other players' horse applies left off the floor and kept on it.
pub(crate) fn remote_horse_floor_text() -> Option<String> {
    let off = HORSE_FLOOR_OFF.swap(0, Ordering::Relaxed);
    let kept = HORSE_FLOOR_KEPT.swap(0, Ordering::Relaxed);
    (off + kept > 0).then(|| format!("; other players' horses: {off} applies at the game's own pace (no floor), {kept} floored (sent every frame, or ridden)"))
}

/// The slot of another player's horse, by its FieldInsHandle.
fn remote_horse_slot(handle: u64) -> Option<usize> {
    if handle == 0 || handle == u64::MAX {
        return None;
    }
    REMOTE_HORSES.iter().position(|h| h.load(Ordering::Relaxed) == handle)
}

/// How long ago another player's horse (by handle) last had a 0x04 record applied here, in ms.
pub(crate) fn horse_apply_age_ms(handle: u64) -> Option<u64> {
    let at = HORSE_APPLY_MS[remote_horse_slot(handle)?].load(Ordering::Relaxed);
    (at != 0).then(|| crate::net_watch::mono_ms().saturating_sub(at - 1))
}

/// One frame's view of a copy, kept for the next frame's lines.
#[derive(Clone, Copy, Default)]
struct Snap {
    pos: [f32; 3],
    chunk: [f32; 3],
    words: [u32; 4],
}

impl Snap {
    fn of(chr: usize, pos: [f32; 3]) -> Self {
        let w = |i: usize| peek::<u32>(chr + CHR_WORDS + 4 * i);
        let c = |i: usize| peek::<f32>(chr + CHR_CHUNK + 4 * i);
        Self { pos, chunk: [c(0), c(1), c(2)], words: [w(0), w(1), w(2), w(3)] }
    }

    fn text(&self) -> String {
        format!(
            "at ({:.1}, {:.1}, {:.1}) chunk ({:.1}, {:.1}, {:.1}) words {:#x}/{:#x}/{:#x}/{:#x}",
            self.pos[0], self.pos[1], self.pos[2], self.chunk[0], self.chunk[1], self.chunk[2], self.words[0], self.words[1],
            self.words[2], self.words[3]
        )
    }
}

struct CopyFlip {
    watch: FlipWatch,
    last: Snap,
    progress_at: Duration,
    /// The correction's one-second look: (when it was asked, looked yet).
    checked: bool,
    /// Spec 2026-12-09b/07 decision 2: the alternating watch, the copy's positions over the last [`flip::WINDOW`], the
    /// two spots of a running episode (the frame before and the frame of its start) and its last progress line.
    alt: AltWatch,
    points: std::collections::VecDeque<(Duration, [f32; 3])>,
    spots: [Snap; 2],
    alt_progress: Duration,
}

/// Spec 2026-12-09b/07 decision 2 (PORT item 176): alternating-flip lines a session (their own budget, so the build 25
/// watch's lines do not starve them), and how often a running one says it is still going.
const ALT_LINES_MAX: u32 = 40;
static ALT_LINES: AtomicU32 = AtomicU32::new(0);
const ALT_PROGRESS: Duration = Duration::from_secs(5);

fn alt_line() -> bool {
    crate::door_watch::take_line(&ALT_LINES, ALT_LINES_MAX, "partner_motion: alternating copy flip lines")
}

/// One frame of a copy's alternating watch (log only). R4 (static) found no writer of the second spot, so
/// `copy_flip_rebuild` (191) stays reserved and the snap pause is a logged test: the line says what would pause.
fn alt_tick(chr: usize, i: usize, c: &mut CopyFlip, before: Snap, snap: Snap, now: Duration) {
    c.points.push_back((now, snap.pos));
    while c.points.front().is_some_and(|(t, _)| now.saturating_sub(*t) > flip::WINDOW) || c.points.len() > 64 {
        c.points.pop_front();
    }
    let points: Vec<[f32; 3]> = c.points.iter().map(|(_, p)| *p).collect();
    let found = flip::alternating_flip(&points);
    let step = dist(snap.pos, before.pos);
    match c.alt.note(found.is_some(), step, now) {
        AltNote::Started => {
            c.spots = [before, snap];
            c.alt_progress = now;
            if alt_line() {
                let f = found.unwrap_or(flip::Flip { steps: 0, step_m: step, spread_m: 0.0 });
                log::info!(
                    "partner_motion: copy flip (alternating) of {chr:#x}: spots A / B {:.2} m apart ({} steps of {:.2} m, spread {:.3} m in {} ms): A {}; B {}; {}; last 0x12 {}; {}; the chase's snaps on this copy would pause for 1 s (a logged test only: copy_flip_rebuild is reserved: not built in build 27 (see PORT item 176)); still going",
                    dist(before.pos, snap.pos),
                    f.steps,
                    f.step_m,
                    f.spread_m,
                    flip::WINDOW.as_millis(),
                    before.text(),
                    snap.text(),
                    crate::horse_watch::ride_link_text(chr),
                    crate::horse_watch::last_ride_text(chr),
                    chase_info(i)
                );
            }
        }
        AltNote::Going if now.saturating_sub(c.alt_progress) >= ALT_PROGRESS => {
            c.alt_progress = now;
            if alt_line() {
                log::info!(
                    "partner_motion: copy flip (alternating) of {chr:#x}: {} flip frames in {} ms, step {step:.2} m; spots A {} / B {}; now {}; {}; still going",
                    c.alt.frames,
                    c.alt.from.map_or(0, |s| now.saturating_sub(s).as_millis()),
                    c.spots[0].text(),
                    c.spots[1].text(),
                    snap.text(),
                    chase_info(i)
                );
            }
        }
        AltNote::Ended { lasted } if alt_line() => {
            log::info!(
                "partner_motion: copy flip (alternating) of {chr:#x} ended (steps < {} m for {} s) after {} ms: {}; {}",
                flip::ALT_QUIET_M,
                flip::ALT_QUIET.as_secs(),
                lasted.as_millis(),
                snap.text(),
                crate::horse_watch::ride_link_text(chr)
            );
        }
        _ => {}
    }
}

struct Flips {
    started: Instant,
    own_last: Option<[f32; 3]>,
    copies: std::collections::HashMap<usize, CopyFlip>,
    /// Re-syncs decided this session (reserved: logged only).
    session_used: u32,
}

static FLIPS: Mutex<Option<Flips>> = Mutex::new(None);

/// Whether a copy is in a flip episode now (for `horse_watch`'s ride-end lines); `None` when not watched.
pub(crate) fn copy_flipping(chr: usize) -> Option<bool> {
    let g = FLIPS.try_lock().ok()?;
    let f = g.as_ref()?;
    let c = f.copies.get(&chr)?;
    Some(c.watch.flipping(f.started.elapsed()))
}

pub(crate) fn chr_position(chr: usize) -> Option<[f32; 3]> {
    if chr < 0x10000 {
        return None;
    }
    // SAFETY: one of this frame's other players (active, at load status 4: its modules are wired), or the main player.
    let c = unsafe { (chr as *const ChrIns).as_ref() }?;
    let p = c.modules.physics.position;
    Some([p.0, p.1, p.2])
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// The chase part of a flip line for a copy in [`REMOTES`] slot `i`.
fn chase_info(i: usize) -> String {
    let at = CHASE_AT_MS[i].load(Ordering::Relaxed);
    let age = if at == 0 { "none".to_string() } else { format!("{} ms ago", crate::net_watch::mono_ms().saturating_sub(at - 1)) };
    format!(
        "last chase apply {age} (time base {:.3} s), chase snaps {}",
        f32::from_bits(CHASE_T[i].load(Ordering::Relaxed)),
        CHASE_SNAPS[i].load(Ordering::Relaxed)
    )
}

/// Each frame (game thread): the other players' copies watched for flips (`copy_flip_watch`).
fn flip_tick() {
    let Ok(mut g) = FLIPS.try_lock() else { return };
    if !IN_LOBBY.load(Ordering::Relaxed) {
        if g.is_some() {
            *g = None;
            FLIP_LINES.store(0, Ordering::Relaxed);
            ALT_LINES.store(0, Ordering::Relaxed);
        }
        return;
    }
    let f = g.get_or_insert_with(|| Flips {
        started: Instant::now(),
        own_last: None,
        copies: std::collections::HashMap::new(),
        session_used: 0,
    });
    let watch = crate::solo_rules::live_copy_flip_watch();
    let loading = crate::join_speed::loading() || crate::join_speed::in_load();
    if !watch || loading || !SESSION_OK.load(Ordering::Relaxed) {
        // A load (or the watch off): every episode is over and the steps start again after it.
        for (chr, c) in f.copies.iter_mut() {
            if c.watch.episode_from.is_some() && watch && flip_line() {
                log::info!("partner_motion: copy flip of {chr:#x} - watch ended by a load ({} flip frames)", c.watch.frames);
            }
        }
        f.copies.clear();
        f.own_last = None;
        return;
    }
    let now = f.started.elapsed();
    let main = crate::sdk::with_instance::<WorldChrMan, _>(|wcm| wcm.main_player.as_ref().map(|p| p.as_ptr() as usize)).flatten();
    let Some(own) = main.and_then(chr_position) else { return };
    let own_step = f.own_last.map_or(0.0, |l| dist(own, l));
    f.own_last = Some(own);
    let remotes: Vec<usize> = REMOTES.iter().map(|r| r.load(Ordering::Relaxed)).collect();
    f.copies.retain(|chr, _| remotes.contains(chr));
    for (i, &chr) in remotes.iter().enumerate() {
        let Some(pos) = chr_position(chr) else { continue };
        let snap = Snap::of(chr, pos);
        let Some(c) = f.copies.get_mut(&chr) else {
            f.copies.insert(
                chr,
                CopyFlip {
                    watch: FlipWatch::default(),
                    last: snap,
                    progress_at: now,
                    checked: true,
                    alt: AltWatch::default(),
                    points: std::collections::VecDeque::new(),
                    spots: [snap; 2],
                    alt_progress: now,
                },
            );
            continue;
        };
        let counted = flip::flip_frame(dist(pos, c.last.pos), own_step);
        let before = c.last;
        c.last = snap;
        alt_tick(chr, i, c, before, snap, now);
        match c.watch.note(counted, now) {
            FlipNote::Started => {
                c.progress_at = now;
                if flip_line() {
                    log::info!(
                        "partner_motion: copy flip of {chr:#x} started ({} jumps over {} m in {} ms with this player still): frame before {}; this frame {}; {}; last 0x12 {}; {}",
                        c.watch.frames,
                        flip::STEP_M,
                        flip::WINDOW.as_millis(),
                        before.text(),
                        snap.text(),
                        crate::horse_watch::ride_link_text(chr),
                        crate::horse_watch::last_ride_text(chr),
                        chase_info(i)
                    );
                }
            }
            FlipNote::Counted if c.watch.episode_from.is_some() && now.saturating_sub(c.progress_at) >= flip::RECHECK => {
                c.progress_at = now;
                if flip_line() {
                    log::info!(
                        "partner_motion: copy flip of {chr:#x} goes on ({} flip frames in {} ms): {}; {}; {}",
                        c.watch.frames,
                        c.watch.episode_from.map_or(0, |s| now.saturating_sub(s).as_millis()),
                        snap.text(),
                        crate::horse_watch::ride_link_text(chr),
                        chase_info(i)
                    );
                }
            }
            FlipNote::Ended { lasted, corrected } => {
                // The correction's 1 s look falls on this frame when the correction worked (the episode ends a quiet
                // second after its last flip frame, the correction's own): it is part of the end line.
                let look = if c.checked { "" } else { "; 1 s after the correction: stopped" };
                c.checked = true;
                if flip_line() {
                    log::info!(
                        "partner_motion: copy flip of {chr:#x} ended after {} ms, {}{look}: {}; {}",
                        lasted.as_millis(),
                        if corrected { "by the correction (no flip frame after it)" } else { "by itself" },
                        snap.text(),
                        crate::horse_watch::ride_link_text(chr)
                    );
                }
                continue;
            }
            _ => {}
        }
        let action = flip::flip_action(&c.watch, now, f.session_used);
        match action {
            FlipAction::None => {}
            FlipAction::Correct => {
                let done = if crate::solo_rules::live_ride_end_resync() {
                    crate::horse_watch::correct_ride_link(chr)
                } else {
                    "not done (ride_end_resync is off)".to_string()
                };
                c.checked = false;
                if flip_line() {
                    log::info!("partner_motion: copy flip of {chr:#x} correction: {done}");
                }
            }
            FlipAction::Rebuild => {
                f.session_used += 1;
                if flip_line() {
                    log::info!(
                        "partner_motion: copy flip of {chr:#x} still flipping {} s after its correction - a re-sync would be next ({} this session); copy_flip_rebuild is reserved: not built in build 27 (see PORT item 176)",
                        flip::RECHECK.as_secs(),
                        f.session_used
                    );
                }
            }
            FlipAction::GiveUp => {
                if flip_line() {
                    log::info!(
                        "partner_motion: copy flip of {chr:#x} still flipping; no re-sync (this copy's in the last {} s or {} this session used)",
                        flip::COPY_EVERY.as_secs(),
                        flip::SESSION_MAX
                    );
                }
            }
        }
        c.watch.mark(action, now);
        if !c.checked && c.watch.corrected_at.is_some_and(|t| now.saturating_sub(t) >= Duration::from_secs(1)) {
            c.checked = true;
            let still = c.watch.flipping(now);
            if flip_line() {
                log::info!(
                    "partner_motion: copy flip of {chr:#x} 1 s after the correction: {}; {}",
                    if still { "still flipping" } else { "stopped" },
                    crate::horse_watch::ride_link_text(chr)
                );
            }
        }
    }
}

/// Call every frame on the game thread.
pub fn tick() {
    FRAME.store(FRAME.load(Ordering::Relaxed).wrapping_add(1).max(1), Ordering::Relaxed);
    let _ = std::panic::catch_unwind(refresh_chase_inputs);
    let _ = std::panic::catch_unwind(events_tick);
    let _ = std::panic::catch_unwind(flip_tick);
    let _ = std::panic::catch_unwind(riding_tick);
    let _ = std::panic::catch_unwind(pair_tick);
    let _ = std::panic::catch_unwind(|| {
        let Ok(mut guard) = METER.try_lock() else { return };
        let Some((pos, omission)) = partner_position() else {
            *guard = None;
            return;
        };
        let m = guard.get_or_insert_with(Meter::new);
        m.frames += 1;
        *m.omission.entry(omission).or_insert(0) += 1;
        if let Some(last) = m.last_pos {
            let step = ((pos.0 - last.0).powi(2) + (pos.1 - last.1).powi(2) + (pos.2 - last.2).powi(2)).sqrt();
            if step > ORIGIN_SHIFT {
                m.shifts += 1;
            } else if step > STILL {
                m.updates += 1;
                m.run = 0;
                m.max_step = m.max_step.max(step);
                m.moved += step;
                if m.steps.len() < 4096 {
                    m.steps.push(step);
                }
            } else {
                m.holds += 1;
                m.run += 1;
                m.longest_hold = m.longest_hold.max(m.run);
            }
        }
        m.last_pos = Some(pos);
        let secs = m.started.elapsed().as_secs_f32();
        if secs < WINDOW {
            return;
        }
        // Spec 2026-12-08/03: with copy_flip_watch, a window of origin shifts or snaps is logged even with no movement.
        let flipped = crate::solo_rules::live_copy_flip_watch() && (m.shifts >= 5 || SNAPS.load(Ordering::Relaxed) >= 20);
        if m.moved > 1.0 || flipped {
            let n = m.steps.len().max(1) as f32;
            let mean = m.steps.iter().sum::<f32>() / n;
            let spread = (m.steps.iter().map(|s| (s - mean).powi(2)).sum::<f32>() / n).sqrt();
            log::info!(
                "partner_motion: {:.0} frames/s, {:.0} position updates/s, {} holds (longest {} frames), \
                 step mean {:.3} m spread {:.3} m max {:.2} m, moved {:.1} m in {:.1} s ({} origin shifts skipped);                  update modes {:?}, forced every frame {}{}",
                m.frames as f32 / secs,
                m.updates as f32 / secs,
                m.holds,
                m.longest_hold,
                mean,
                spread,
                m.max_step,
                m.moved,
                secs,
                m.shifts,
                m.omission,
                crate::solo_rules::live_partner_full_update(),
                chase_text(secs)
            );
        } else {
            let _ = chase_text(secs);
        }
        let last = m.last_pos;
        *m = Meter::new();
        m.last_pos = last;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_enemy_copy_is_floored_only_when_it_updates_every_frame() {
        assert!(enemy_floored_at(0));
        assert!(enemy_floored_at(1));
        for mode in [2, 5, 20, 30, -2, -1] {
            assert!(!enemy_floored_at(mode), "mode {mode}");
        }
    }

    /// Review 2026-12-07: the slower modes' applies are bucketed apart from mode 0/1's.
    #[test]
    fn the_enemy_chase_words_keep_the_slower_modes_apart() {
        assert_eq!(
            enemy_chase_words(5.0, 360, [10, 290, 0], [0, 0, 60], 10, 0),
            "; enemy chase applies 72/s, at 1/2/3+ frames 10/290/0, at a slower update mode 60 (at 1/2/3+ frames 0/0/60), floors 10, snaps 0"
        );
        // A slow mode at one frame is visible on its own.
        assert!(enemy_chase_words(5.0, 60, [0, 0, 0], [60, 0, 0], 0, 0).contains("at a slower update mode 60 (at 1/2/3+ frames 60/0/0)"));
        assert!(enemy_chase_words(0.0, 0, [0; 3], [0; 3], 0, 0).starts_with("; enemy chase applies 0/s"));
    }

    #[test]
    fn the_enemy_hook_sites_are_the_charted_ones() {
        assert_eq!(ENEMY_APPLY_OFFSET, 0x3D_4730);
        assert_eq!(ENEMY_APPLY_RETURN_OFFSET, 0x3D_3D52);
        const { assert!(ENEMY_UPDATE_OFFSET < ENEMY_APPLY_RETURN_OFFSET && ENEMY_APPLY_RETURN_OFFSET < ENEMY_SNAP_OFFSET) };
        assert_eq!((ENEMY_TIME, ENEMY_SNAP), (0x104, 0x100));
        // The place the apply compares with is the physics module's +0x70 (`0x14045E9D0`), what [`chr_position`] reads.
        assert_eq!(std::mem::offset_of!(eldenring::cs::CSChrPhysicsModule, position), 0x70);
        assert_eq!(CHR_CHUNK, std::mem::offset_of!(ChrIns, chunk_position));
    }

    /// Spec 2026-12-28/10: a horse copy's jump limit is raised only while it is ridden and is the game's own again after.
    #[test]
    fn a_ridden_horses_limit_goes_back() {
        let mut manip = vec![0u64; 0x40];
        let at = manip.as_mut_ptr() as usize;
        let limit = |v: Option<f32>| {
            let p = (at + ENEMY_LIMIT) as *mut f32;
            // SAFETY: inside this test's own buffer.
            unsafe {
                if let Some(v) = v {
                    p.write(v);
                }
                p.read()
            }
        };
        limit(Some(15.0));
        horse_limit(at, 7, false);
        assert_eq!(limit(None), 15.0, "never raised: never written");
        horse_limit(at, 7, true);
        horse_limit(at, 7, true);
        assert_eq!(limit(None), motion::HORSE_LIMIT);
        horse_limit(at, 7, false);
        assert_eq!(limit(None), 15.0);
        // The slot was given to another horse meanwhile: the game's own number for every Torrent.
        horse_limit(at, 7, true);
        HORSE_LIMIT_WAS[7].store(0, Ordering::Relaxed);
        horse_limit(at, 7, false);
        assert_eq!(limit(None), motion::HORSE_GAME_LIMIT);
    }

    /// The targets count only when both were given in the same frame, the last one.
    #[test]
    fn a_target_on_a_platform_or_of_another_frame_is_not_fresh() {
        let t = Target::new();
        assert_eq!(t.get().0, 0);
        t.set(Some([1.0, 2.0, 3.0]));
        assert_eq!(t.get(), (FRAME.load(Ordering::Relaxed), [1.0, 2.0, 3.0]));
        t.set(None);
        assert_eq!(t.get().0, 0, "a moving platform: no plain place");
    }

    #[test]
    fn the_pair_line_shows_how_evenly_the_horse_moved() {
        assert_eq!(
            pair_text(&[0.2, 0.2, 0.2, 0.2], 0, 3, 50),
            "riding pair: horse jumps 0, horse step mean 0.200 spread 0.000 max 0.20, late records 3, longest gap 50 ms"
        );
        assert!(pair_text(&[0.1, 0.3], 2, 0, 0).contains("horse jumps 2, horse step mean 0.200 spread 0.100 max 0.30"));
    }

    /// Spec 2026-12-09/11 decision 3: the rider hook sits inside the chase's apply (`0x1403D62B0`..`0x1403D6711`), after
    /// its entry hook and before its return site; its return address is three pushes and 0x110 bytes up.
    #[test]
    fn the_rider_hook_sits_inside_the_apply() {
        const { assert!(CHASE_OFFSET < RIDER_CHASE_OFFSET && RIDER_CHASE_OFFSET < 0x3D_6711) };
        assert_eq!(RIDER_CHASE_OFFSET, 0x3D_659B);
        assert_eq!(RIDER_CHASE_RET_AT, 3 * 8 + 0x110);
        assert_eq!(&RIDER_CHASE_PROLOGUE[..8], &[0xF3, 0x0F, 0x10, 0x83, 0x48, 0x01, 0x00, 0x00], "movss xmm0,[rbx+MANIP_TIME]");
        assert_eq!(u32::from_le_bytes(RIDER_CHASE_PROLOGUE[4..8].try_into().unwrap()) as usize, MANIP_TIME);
        let line = riding_text(5.0, 280, 190, 0, 1.4, None, Some((0.3, 0.9)), Some(60.0), true);
        assert!(line.contains("applies 280 (190 time bases raised; rider_no_snap on), snaps 0, largest error 1.40 m"), "{line}");
        assert!(line.contains("distance mean 0.30 m max 0.90 m; horse 0x04 applies 60/s"), "{line}");
        let snapped = riding_text(5.0, 1, 0, 1, 40.0, Some((40.0, 0.016)), None, None, false);
        assert!(snapped.contains("snaps 1 (last at error 40.00 m, time base 0.016 s)") && snapped.contains("distance ?"), "{snapped}");
    }

    #[test]
    fn the_window_line_counts_only_the_partner_it_follows() {
        assert!(counted(0x7000_0000, 0x7000_0000));
        assert!(!counted(0x7100_0000, 0x7000_0000), "a second other player's applies and snaps are not this line's");
        assert!(!counted(0, 0));
    }

    #[test]
    fn a_new_session_gets_a_new_event_budget() {
        let mut ev = Events::new();
        assert!(ev.session(false, true));
        let mut steps = Vec::new();
        for s in 0..400u64 {
            for _ in 0..2 {
                steps.push(ev.budget.take(s * 1000, EventKind::Plain));
            }
        }
        assert_eq!(ev.budget.take(900_000, EventKind::Plain), EventStep::Quiet, "the first session's cap is used up");
        ev.last_hit = Some(5);
        // The session ends (the guest left: no other player in the roster), then another begins.
        assert!(!ev.session(true, false));
        assert!(!ev.session(true, false));
        assert!(ev.session(false, true));
        assert_eq!(ev.last_hit, None);
        assert_eq!(ev.budget.take(901_000, EventKind::Plain), EventStep::Write);
    }

    /// Spec 2026-12-07/01 review: with `combat_watch` off the players' HP lines are build 23's plain kind outside a boss
    /// fight (in one the fight's own `FightHp`, spec 2026-12-07c/04); the bosses' and enemies' HP lines never use up the
    /// players' allowance.
    #[test]
    fn hp_lines_use_build_23s_kind_with_combat_watch_off_and_enemy_lines_have_their_own_budget() {
        assert_eq!(player_hp_kind(false, false), EventKind::Plain);
        assert_eq!(player_hp_kind(false, true), EventKind::FightHp, "a boss fight's cap (spec 2026-12-07c/04)");
        assert_eq!(player_hp_kind(true, false), motion::hp_kind(false));
        assert_eq!(player_hp_kind(true, true), motion::hp_kind(true));
        let mut ev = Events::new();
        assert!(ev.session(false, true));
        for s in 0..300u64 {
            for _ in 0..motion::HP_PER_SECOND {
                ev.enemy_budget.take(s * 1000, motion::hp_kind(true));
            }
        }
        assert_eq!(ev.enemy_budget.take(400_000, motion::hp_kind(true)), EventStep::Quiet, "the enemies' allowance is used up");
        assert_eq!(ev.budget.take(400_000, player_hp_kind(true, true)), EventStep::Write, "the players' is untouched");
        // A load inside the session keeps both.
        assert!(!ev.session(false, false));
        assert!(ev.session(false, true));
        assert_eq!(ev.enemy_budget.take(401_000, motion::hp_kind(true)), EventStep::Quiet);
    }

    /// Build 22 review: a load inside the session (lobby kept, protocol not 6) logs nothing and keeps the used budget;
    /// the HP and animation values are read again after it.
    #[test]
    fn a_load_inside_the_session_keeps_the_event_budget() {
        let mut ev = Events::new();
        assert!(ev.session(false, true));
        for s in 0..400u64 {
            for _ in 0..2 {
                ev.budget.take(s * 1000, EventKind::Plain);
            }
        }
        assert_eq!(ev.budget.take(900_000, EventKind::Plain), EventStep::Quiet, "the cap is used up");
        ev.own_hp = 455;
        ev.last_hit = Some(5);
        ev.fight = true;
        // A death respawn's load: a few frames not live, not ended.
        for _ in 0..30 {
            assert!(!ev.session(false, false));
        }
        assert!(ev.session(false, true));
        assert_eq!(ev.budget.take(901_000, EventKind::Plain), EventStep::Quiet, "still the same session's cap");
        assert_eq!((ev.own_hp, ev.last_hit, ev.fight), (-1, None, true), "values read again, the fight kept");
        // Not yet in a session with another player: a load before it changes nothing.
        let mut fresh = Events::new();
        assert!(!fresh.session(false, false));
        assert!(!fresh.live);
    }
}
