//! Melina at a grace on both screens (docs/plans/2026-12-07c/07-melina-on-both-screens.md decisions 1-7, PORT item
//! 132; live switch `melina_mirror`). Owner: "Melina cutscene played for the guest, but the after part where she sits
//! next to you at the grace, the guest could not see or hear her."
//!
//! Static analysis of 2.7.2.0 (read-only, PORT item 132): Melina at a grace is a local character the grace talk's
//! controller (`CSTalkDynamicChrCtrl` at the talk instance's +0xA8) creates after the grace talk's ESD issues talk
//! command 128, on the resting player's game only. The controller steps inside TalkScript::Update (behind its distance
//! gate); 128 acts only in state None, 129 only in states 2..3; Create takes the main player's position and orientation
//! (the ChrIns getters `0x1403F0E20` / `0x1403EEB80` into two stack locals) and passes them to the placement
//! `0x140E9F740` (single caller) as rdx and r8. The Remove step `0x140EA07B0` takes only rcx (deletes through
//! WorldChrMan, clears +0xA8 and +0xB1, next state None) and is safe outside the controller's update.
//!
//! - **Sender** (talk_sync's command 128 hook): this game's own grace talk spawns her (NpcParam 21800000): SHOW (kind
//!   [`KIND_MELINA_SHOW`]: the eight arguments, the talk script's key, a sequence) to the others, the same SHOW every
//!   5 s while she stands, HIDE (kind [`KIND_MELINA_HIDE`]) on her 129, her controller going null, a load or her talk
//!   script no longer updating.
//! - **Receiver**: inside talk_sync's update hook for the talk script with the same key, its own controller (idle only)
//!   is armed with the game's own command 128; the original update then runs the game's own Create / WaitActivate /
//!   Active. The placement hook here moves her beside the sender's character as drawn here. Not created within 2 s:
//!   unarmed. She is listen-only (talk_sync, solo_rules' env 56); this game's own 129 on her controller is skipped;
//!   its own 128 on it hands her over, in any state (she stands in state 2 or 3). Not created within 2 s with
//!   `melina_rearm` (spec 2026-12-08/08 decision 4): the SHOW goes back to pending with that script tried, so the next
//!   script with the same key is armed (a block with several graces) and a heartbeat re-arms it (a watcher who walks up
//!   later). HIDE, 12 s without a SHOW, the
//!   sender gone or the session over: the game's own 129 from her script's update; a hide not finished within
//!   [`rules::HIDE_WAIT`] (this player out of her controller's range) is let go and kept as a leftover. A load: the
//!   instance's destructor deletes her. instant_leave's in-place switch: [`remove_before_switch`] (the mirror or the
//!   leftover). No character pointer is kept: the sender's character is looked up by Steam id inside the placement
//!   call.
//! - The host relays a guest's SHOW / HIDE to the other guests (each message once).
//!
//! Where she stands (docs/plans/2026-12-08/08-melina-where-she-stands.md, PORT item 150; live switch `melina_spot`): the
//! placement `0x140E9F740` reads the main player itself and STORES her spot and (0, yaw, 0, 0) into its two output
//! locals (build 24's write before it was discarded: she stood beside the watching player, facing it). The hook is a
//! returning one that always runs the original first. The sender (its own controller, [`SENT_CTRL`]) records what its
//! game placed with its own block-local place ([`rules::Spot`]) and sends its first SHOW with it (1 s at most after its
//! 128; each heartbeat carries her live spot). The receiver (the armed controller) overwrites its game's pick with
//! [`rules::place_here`]: the block bridge, else the sender as drawn here, else the game's pick (logged).
//!
//! On time and moving (docs/plans/2026-12-09/10-melina-mirror-on-time-and-moving.md, PORT item 167). Build 25: the
//! right grace script's 2 s try ran out with the watcher 26 m away (the controller steps only for a player in its talk
//! range), so she came 22 s late. With `melina_rearm_in_range` (220) a pending SHOW arms a script only while this player
//! is within the script's talk range (+0x84, default 17 m) of her spot, and an armed script waits while this player is
//! out of range; in range a script whose controller never took the request (state None) is left after 10 frames, its
//! request byte cleared (the asked byte after the clear is logged). Her animation is logged on the sender and on the
//! mirror (one line per change, 4 a second at most), and the facing lines give her yaw against the bearing to the
//! sender and to this player.
//!
//! Her gestures (docs/plans/2026-12-09b/13-melina-gestures-mirrored.md, PORT item 182; live switch `melina_anim_mirror`,
//! 221, reserved in build 26). Each line's gesture comes with the line on the talker's game (bank 2003's
//! ForceAnimationPlayback, which ends in the event module's request `0x14043B020`). The sender sends each change of her
//! animation while she stands (kind [`KIND_MELINA_ANIM`], at most 4 a second: id, her talk and line, the ms into it, the
//! shared clock); the mirror queues it and plays an id of her talk set through the same request (byte-checked, called,
//! not hooked) on her character from her grace talk's update (the controller checked in that update), one per update;
//! ids more than 1 s late are dropped; a hide puts her idle (30000) back first. The host relays a guest's (each once).
//!
//! Her facing (docs/plans/2026-12-09b/14-melina-faces-this-player.md, PORT item 183; live switch `melina_face_here`):
//! the receiver keeps the sender's spot and turns her toward this game's player (yaw = bearing - 180 deg, the game's own
//! convention from three live samples); under 0.6 m the game's own pick's yaw. Off: the sender's yaw (build 26).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use eldenring::cs::{
    CSChrEventModule, CSChrTimeActModule, CSChrTimeActModuleAnim, CSSessionManager, ChrIns, ChrInsModuleContainer, LobbyState, PlayerIns,
    WorldChrMan,
};
use fromsoftware_shared::Subclass;
use ilhook::x64::{CallbackOption, HookFlags, Registers};
use unseamless_core::melina_mirror::{
    self as rules, AnimDrop, AnimMsg, Arm, Create, FirstShow, FullRemove, Hide, Own, Own128, Ready, RemoveStep, Show, Spot, Teardown, Unarmed,
    Via,
};

use crate::talk_sync::{
    CTRL_SPAWN_ASKED, CTRL_SPAWNED, CTRL_STATE, MELINA_DISMISS_OFFSET, MELINA_SPAWN_OFFSET, TI_ACTIVE, TI_BASE, TI_CONTROLLER, TI_LINE,
};

/// `Progress` kind: Melina stands at this player's grace (`id` = sequence, `who` = [`Show::encode`]).
pub const KIND_MELINA_SHOW: u8 = 52;
/// `Progress` kind: she went (`id` = sequence, `who` = [`Hide::encode`]).
pub const KIND_MELINA_HIDE: u8 = 53;
/// `Progress` kind (docs/plans/2026-12-09b/13, append-only): one change of her animation (`id` = a running number,
/// `who` = [`AnimMsg::encode`]). Build 26 logs it as unknown and ignores it.
pub const KIND_MELINA_ANIM: u8 = 75;

/// Spec 2026-12-09b/13 (PORT item 182): the event module's animation request `(module, &id)` (the ForceAnimationPlayback
/// path's last step: it stores the id for the module's own step to play next frame). Called, not hooked: its guard is
/// its first four whole instructions, up to its first call (a relative operand).
const EVENT_ANIM_OFFSET: usize = 0x1_4043_b020 - 0x1_4000_0000;
const EVENT_ANIM_PROLOGUE: [u8; 16] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0xDA, 0x48, 0x8B, 0xF9];
/// The request writes through the module's owner (`CSChrEventModule` +0x08) and that character's +0x18 pointer.
const CHR_EVENT_SLOT: usize = 0x18;
static ANIM_OK: AtomicBool = AtomicBool::new(false);
/// The sender's running number for kind 75 (the relay's key).
static ANIM_N: AtomicU32 = AtomicU32::new(0);
const ANIM_SENT_LINE_MAX: u32 = 60;
static ANIM_SENT_LINES: AtomicU32 = AtomicU32::new(0);
const ANIM_PLAY_LINE_MAX: u32 = 60;
static ANIM_PLAY_LINES: AtomicU32 = AtomicU32::new(0);
/// The played line reads her animation this long after the request (the module plays it on its next step).
const PLAYED_CHECK: Duration = Duration::from_millis(100);

/// The placement `0x140E9F740(controller, &position, &orientation)`: its first 14 bytes are whole instructions with no
/// relative operand (the hook moves them); the guard covers the next instruction too. It reads rcx, rdx and r8 only (no
/// stack or float argument) and its single caller ignores al (research R-b, PORT item 150). The hook forwards the four
/// register arguments (r9 inert), as every register-only returning hook.
const MELINA_PLACE_OFFSET: usize = 0x1_40e9_f740 - 0x1_4000_0000;
const MELINA_PLACE_PROLOGUE: [u8; 21] =
    [0x48, 0x8B, 0xC4, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8D, 0xA8, 0x88, 0xFE, 0xFF, 0xFF];
/// The placement's trampoline type: what the returning hook forwards (hook.rs RETN_ARITY ties its row to it).
type PlaceFn = extern "win64" fn(u64, u64, u64, u64) -> u64;
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const PLACE_FORWARDS: usize = <PlaceFn as crate::hook::Arity>::ARGS;
/// The ChrIns getters Create calls on the main player (`(chr, out16) -> out16`): position and orientation.
const CHR_POS_GETTER_OFFSET: usize = 0x1_403f_0e20 - 0x1_4000_0000;
const CHR_POS_GETTER_PROLOGUE: [u8; 13] = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0x49, 0x58, 0x48, 0x8B, 0xDA];
const CHR_ROT_GETTER_OFFSET: usize = 0x1_403e_eb80 - 0x1_4000_0000;
const CHR_ROT_GETTER_PROLOGUE: [u8; 13] = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0x49, 0x58, 0x48, 0x8B, 0xDA];
/// The game's block-local transform `0x14061F570(&out, &position, &block_id) -> al` (three subtractions of the block's
/// origin; the per-frame `block_position` refresh calls it with the player's origin block, research R-a): this player's
/// own Havok position goes through it in the same call, so its local place and Havok position are one translation apart
/// whatever the refresh's source (the mount while riding, a stored height) and its frame.
const BLOCK_LOCAL_OFFSET: usize = 0x1_4061_f570 - 0x1_4000_0000;
const BLOCK_LOCAL_PROLOGUE: [u8; 12] = [0x48, 0x89, 0x5C, 0x24, 0x10, 0x55, 0x56, 0x57, 0x48, 0x83, 0xEC, 0x40];
/// The controller's Remove step `0x140EA07B0(controller)`.
const TALK_CHR_REMOVE_OFFSET: usize = 0x1_40ea_07b0 - 0x1_4000_0000;
const TALK_CHR_REMOVE_PROLOGUE: [u8; 17] =
    [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x83, 0xB9, 0xA8, 0x00, 0x00, 0x00, 0x00, 0x48, 0x8B, 0xD9];
/// A talk instance's own talk range (a float; negative: WorldTalkMan's default), PORT item 132 research 2.
const TI_TALK_RANGE: usize = 0x84;
/// The sender's talk script stops updating (far away, unloaded) for this long: HIDE.
const SCRIPT_GONE: Duration = Duration::from_secs(2);
/// The created line waits this long for her own talk script's first update.
const HER_SCRIPT_WAIT: Duration = Duration::from_secs(2);
/// A received message is not relayed twice within this time (the side channel may deliver a frame again).
const RELAY_AGAIN: Duration = Duration::from_secs(2);
const LINE_MAX: u32 = 300;
const NOT_MIRRORED_MAX: u32 = 30;
const PLACE_LINE_MAX: u32 = 50;
const SKIP_LINE_MAX: u32 = 50;
const INVITE_LINE_MAX: u32 = 20;
static LINES: AtomicU32 = AtomicU32::new(0);
static NOT_MIRRORED_LINES: AtomicU32 = AtomicU32::new(0);
static PLACE_LINES: AtomicU32 = AtomicU32::new(0);
static SKIP_LINES: AtomicU32 = AtomicU32::new(0);
static INVITE_LINES: AtomicU32 = AtomicU32::new(0);
const HER_FLAG_LINE_MAX: u32 = 50;
static HER_FLAG_LINES: AtomicU32 = AtomicU32::new(0);

static BASE: AtomicUsize = AtomicUsize::new(0);
static SPAWN_HOOKED: AtomicBool = AtomicBool::new(false);
static DISMISS_HOOKED: AtomicBool = AtomicBool::new(false);
static PLACE_HOOKED: AtomicBool = AtomicBool::new(false);
static GETTERS_OK: AtomicBool = AtomicBool::new(false);
static LOCAL_OK: AtomicBool = AtomicBool::new(false);
/// Something for the update hook to do (a sent Melina, a pending SHOW, a mirror): the fast path of every update.
static BUSY: AtomicBool = AtomicBool::new(false);
/// The mirrored controller while it is armed (the placement acts only for it) and while the mirror stands (129 skip).
static ARMED_CTRL: AtomicUsize = AtomicUsize::new(0);
static MIRROR_CTRL: AtomicUsize = AtomicUsize::new(0);
/// The mirrored Melina's own talk instance (her ESD 3000 script's), once seen: env 56 on it is refused.
static HER_TI: AtomicUsize = AtomicUsize::new(0);
/// Her talk script is listen-only (a mirror created here).
static LISTEN_ONLY: AtomicBool = AtomicBool::new(false);
/// Spec 2026-12-09/09 decision 4: a SHOW is pending here, or a mirror is armed or created whose own talk script was not
/// seen yet (a relayed Melina line waits for it).
static COMING: AtomicBool = AtomicBool::new(false);
/// The grace talk instance that has Melina now (sent or mirrored), for the talk start probe's line.
static GRACE_TI: AtomicUsize = AtomicUsize::new(0);
/// Set around this module's own calls of commands 128 and 129 (their hooks leave them alone).
static OWN_CALL: AtomicBool = AtomicBool::new(false);
/// The sender of the armed mirror (its Steam id, wire only) and its name and spot, for the placement.
static SENDER_STEAM: AtomicU64 = AtomicU64::new(0);
static PLACE_INFO: Mutex<Option<PlaceInfo>> = Mutex::new(None);
/// This game's own controller after its 128, while its first SHOW waits for the placement's spot (spec 2026-12-08/08).
static SENT_CTRL: AtomicUsize = AtomicUsize::new(0);
/// What this game's placement did for [`SENT_CTRL`]: (controller, her spot, this player's Havok position then).
static SPOT: Mutex<Option<(usize, Spot, [f32; 3])>> = Mutex::new(None);
/// Spec 2026-12-08/08: the re-arm lines (an unarmed SHOW going back to pending, and its later arms) have their own cap.
const REARM_LINE_MAX: u32 = 40;
static REARM_LINES: AtomicU32 = AtomicU32::new(0);
const DRIFT_LINE_MAX: u32 = 60;
static DRIFT_LINES: AtomicU32 = AtomicU32::new(0);
/// Spec 2026-12-09/10: the range wait lines, her animation lines (sender and mirror) and the sender's facing lines, a
/// session.
const RANGE_LINE_MAX: u32 = 40;
static RANGE_LINES: AtomicU32 = AtomicU32::new(0);
const ANIM_LINE_MAX: u32 = 120;
static ANIM_LINES: AtomicU32 = AtomicU32::new(0);
const FACING_LINE_MAX: u32 = 30;
static FACING_LINES: AtomicU32 = AtomicU32::new(0);
/// The sender's facing line: at most this often while she stands.
const FACING_EVERY: Duration = Duration::from_secs(5);

/// The armed mirror's sender, for the placement: name, its Havok position with the spot, the spot.
#[derive(Clone)]
struct PlaceInfo {
    who: String,
    pos: [f32; 3],
    spot: Option<Spot>,
}

/// A 16-byte, 16-aligned buffer for the game's vector getters (they store with aligned moves).
#[repr(C, align(16))]
#[derive(Clone, Copy, Default)]
struct Vec4([f32; 4]);
/// The talk start refusal is logged once per mirror.
static REFUSED_LOGGED: AtomicBool = AtomicBool::new(false);
/// The invitation probe: the last (instance, base, load) logged.
static INVITE_TI: AtomicUsize = AtomicUsize::new(0);
static INVITE_BASE: AtomicI32 = AtomicI32::new(0);
static INVITE_LOAD: AtomicU32 = AtomicU32::new(u32::MAX);
static TOKEN: OnceLock<u64> = OnceLock::new();

struct Sent {
    show: Show,
    ctrl: usize,
    ti: usize,
    load: u32,
    at: Instant,
    created: bool,
    frames: u32,
    last_sent: Instant,
    last_update: Instant,
    /// The first SHOW went out (spec 2026-12-08/08: it waits up to 1 s for the placement's spot).
    told: bool,
    /// Her live spot, this player's Havok position and when they were read: refreshed by every script update in the
    /// [`rules::LIVE_LEAD`] before a heartbeat, taken by the heartbeat (review fix: the beat is sent from the frame tick,
    /// which runs before the talk scripts' update, so a read made only once the beat was due rarely reached it).
    live: Option<(Spot, [f32; 3], Instant)>,
    /// Spec 2026-12-09/10: her last animation logged, and the last facing line.
    anim: Option<(i32, Instant)>,
    facing_at: Option<Instant>,
    /// Spec 2026-12-09b/13: the last animation sent, and her talk's line here (base, line, when it began).
    gest: SentGest,
}

#[derive(Default)]
struct SentGest {
    sent: Option<(i32, Instant)>,
    line: Option<(i32, i32, Instant)>,
}

/// Spec 2026-12-09b/13: the mirror's received animations (one played per update), her talk's line here, the last id
/// played, the played line waiting for her animation, and whether a hide put her idle back.
#[derive(Default)]
struct MirrorGest {
    queue: Vec<(AnimMsg, Instant)>,
    line_here: Option<(i32, i32, Instant)>,
    played: Option<i32>,
    check: Option<(i32, Instant, String)>,
    idle_back: bool,
}

struct Pending {
    show: Show,
    first: Instant,
    last_beat: Instant,
    /// The not-shown reasons already logged for this sequence.
    logged: Vec<&'static str>,
    /// A talk script with its key updated here (its arm was decided at least once).
    seen: bool,
    /// Spec 2026-12-08/08 decision 4: the talk instances armed for it that did not create her (cleared by a heartbeat).
    tried: Vec<usize>,
    /// Spec 2026-12-09/10: the range wait line was written for it.
    range_logged: bool,
}

struct Mirror {
    show: Show,
    ctrl: usize,
    ti: usize,
    load: u32,
    armed_at: Instant,
    frames: u32,
    created: Option<(u32, Instant)>,
    her_script: Option<u32>,
    created_logged: bool,
    last_beat: Instant,
    last_update: Instant,
    /// Hide asked (why, the dismiss's animation and time); `called`: this game's own 129 was made.
    hide: Option<(String, i32, f32)>,
    /// When the hide was asked (a hide out of this player's range is let go after [`rules::HIDE_WAIT`]).
    hide_at: Option<Instant>,
    called: bool,
    /// Spec 2026-12-08/08: the scripts tried for this SHOW before this one (carried back to pending on an unarm).
    tried: Vec<usize>,
    /// The latest heartbeat that carried a spot is waiting for its drift line; drift lines written; the +2 s one done.
    beat_waiting: bool,
    drift_lines: u32,
    drift_first: bool,
    /// Spec 2026-12-09/10: frames armed with this player in range, the range wait line written, her last animation logged.
    in_range_frames: u32,
    range_logged: bool,
    anim: Option<(i32, Instant)>,
    gest: MirrorGest,
}

impl Mirror {
    /// Ask the hide (once): the game's own 129 from her script's next update.
    fn ask_hide(&mut self, why: String, anim: i32, seconds: f32, now: Instant) {
        if self.hide.is_none() {
            self.hide = Some((why, anim, seconds));
            self.hide_at = Some(now);
        }
    }
}

/// A let-go mirror whose character may still stand (its dismiss stored, out of this player's range): no longer
/// mirrored (no skip, not listen-only), kept only so that an in-place switch can still take her down (review fix).
struct Leftover {
    ctrl: usize,
    ti: usize,
    load: u32,
    last_update: Instant,
}

/// docs/plans/2026-12-11/05 (`melina_full_remove`): a dismissed Melina watched until her controller is idle (this game's
/// own after her 129, or a let-go mirror), removed through the Remove step when it is not idle in
/// [`rules::FULL_REMOVE_AFTER`]; `at` is the dismiss.
struct Dismissed {
    ctrl: usize,
    ti: usize,
    load: u32,
    at: Instant,
    /// Her talk script's last update here (the in-place switch's freshness test; second review, 2026-12-12).
    last_update: Instant,
    what: &'static str,
}

#[derive(Default)]
struct St {
    seq: u32,
    load: u32,
    sent: Option<Sent>,
    pending: Vec<Pending>,
    mirror: Option<Mirror>,
    leftover: Option<Leftover>,
    /// docs/plans/2026-12-11/05: this game's own Melina after her 129 (watched to idle), and the one that stood at the
    /// session's end (removed by an in-place switch).
    own_dismissed: Option<Dismissed>,
    own_left: Option<Leftover>,
    /// (origin, seq) armed here or handed over: never armed again.
    done: Vec<(u64, u32)>,
    relayed: Vec<(u8, u64, u32, Instant)>,
}

static ST: Mutex<Option<St>> = Mutex::new(None);
static INBOX: Mutex<Vec<(u8, u64, String)>> = Mutex::new(Vec::new());

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects (the updating script's instance and controller).
    unsafe { (addr as *const T).read_volatile() }
}

fn code_reads(site: usize, expected: &[u8]) -> bool {
    // The game's bytes, read through every hook and patch this mod placed (spec 07, PORT item 149).
    crate::patch::code_matches(site, expected)
}

fn line(text: &str) {
    if crate::door_watch::take_line(&LINES, LINE_MAX, "melina_mirror: lines") {
        log::info!("{text}");
    }
}

fn token() -> u64 {
    *TOKEN.get_or_init(|| {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
        (nanos ^ (u64::from(std::process::id()) << 32)) | 1
    })
}

fn lobby() -> Option<LobbyState> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
        .filter(|l| matches!(l, LobbyState::Host | LobbyState::Client))
}

/// Whether a player with this Steam id is in this game's session roster.
fn peer_present(steam: u64) -> bool {
    steam != 0
        && crate::sdk::with_instance::<CSSessionManager, _>(|s| s.players.iter().any(|p| !p.is_local_player && p.base.steam_id == steam))
            .unwrap_or(false)
}

/// This game's main player is in the world (active), and its position.
fn own_spot() -> Option<[f32; 3]> {
    crate::sdk::with_instance::<WorldChrMan, _>(|w| {
        let p = w.main_player.as_ref()?;
        let chr = p.superclass();
        if !chr.chr_flags1c8.is_active() {
            return None;
        }
        let pos = chr.modules.physics.position;
        Some([pos.0, pos.1, pos.2])
    })
    .flatten()
}

/// This game's main player's place in one read (active only): its block (`current_block_id`, level 00), its Havok
/// position and that same position local to its block, through the game's own block-local transform with the origin
/// block the per-frame `block_position` refresh uses (research R-a; review fix: the refresh takes the mount's position
/// while riding and a stored height in a special-height state, and runs once a frame, so its `block_position` paired with
/// the rider's live Havok position was off by the rider-to-mount offset or a frame's motion). Plus its yaw (the refresh's,
/// for the sender's bearing line only). None: not active, no block, or the transform unavailable or refused (the
/// receiver then places her by the drawn sender).
fn own_place() -> Option<(Own, f32)> {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 || !LOCAL_OK.load(Ordering::Relaxed) {
        return None;
    }
    crate::sdk::with_instance::<WorldChrMan, _>(|w| {
        let p = w.main_player.as_ref()?;
        let player = &**p;
        let chr = player.superclass();
        if !chr.chr_flags1c8.is_active() {
            return None;
        }
        let pos = chr.modules.physics.position;
        let havok = [pos.0, pos.1, pos.2];
        let block = i32::from(player.current_block_id) as u32;
        if block == 0 || block == u32::MAX {
            return None;
        }
        // The refresh's origin block (ChrIns +0x38 unless -1, else +0x3C).
        let over = i32::from(chr.block_origin_override);
        let origin = if over != -1 { over } else { i32::from(chr.block_origin) };
        let local = block_local(base, havok, origin)?;
        Some((Own { block, local, havok }, player.block_position.yaw))
    })
    .flatten()
}

/// A Havok position local to a block: the game's own transform (byte-checked at install), on the game thread.
fn block_local(base: usize, pos: [f32; 3], block: i32) -> Option<[f32; 3]> {
    if block == -1 || !pos.iter().all(|c| c.is_finite()) {
        return None;
    }
    let input = Vec4([pos[0], pos[1], pos[2], 1.0]);
    let mut out = Vec4::default();
    type Local = extern "win64" fn(*mut Vec4, *const Vec4, *const i32) -> u8;
    // SAFETY: the byte-checked transform `(&out, &position, &block_id) -> al`: it reads three floats and the 4-byte block
    // id from our own buffers, looks the block up through the game's own map manager (null-checked inside; false when
    // the block is not found) and writes 12 bytes into our 16-byte buffer.
    let ok = unsafe { std::mem::transmute::<usize, Local>(base + BLOCK_LOCAL_OFFSET)(&mut out, &input, &block) };
    let local = [out.0[0], out.0[1], out.0[2]];
    (ok != 0 && local.iter().all(|c| c.is_finite())).then_some(local)
}

/// Her spot and yaw as this game holds her: the byte-checked ChrIns getters on the controller's character (+0xA8), only
/// while the controller has one in WaitActivate or Active AND the character is active (review fix: the game's own
/// WaitActivate only tests the active flag, chr+0x1C8 bit 4, before her character is used; a character not active yet
/// may lack the modules the getters walk). Called from inside her grace talk script's update (the controller is that
/// script's, alive), on the game thread; no pointer is kept.
fn her_spot(ctrl: usize) -> Option<([f32; 3], f32)> {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 || ctrl < 0x10000 || !GETTERS_OK.load(Ordering::Relaxed) {
        return None;
    }
    let chr = peek::<usize>(ctrl + CTRL_SPAWNED);
    if chr < 0x10000 || !(2..=3).contains(&peek::<u32>(ctrl + CTRL_STATE)) {
        return None;
    }
    // SAFETY: a plain read of the live character's flag byte (no reference made); the controller's +0xA8 is set.
    let active = unsafe { std::ptr::addr_of!((*(chr as *const ChrIns)).chr_flags1c8).read_volatile() }.is_active();
    if !active || peek::<usize>(chr + std::mem::offset_of!(ChrIns, chr_ctrl)) < 0x10000 {
        return None;
    }
    let (mut pos, mut rot) = (Vec4::default(), Vec4::default());
    type Getter = extern "win64" fn(usize, *mut Vec4) -> *mut Vec4;
    // SAFETY: the byte-checked ChrIns getters (`(chr, out16) -> out16`, the ones Create calls on the main player) on the
    // live character of a controller in WaitActivate / Active, writing our own 16-aligned buffers.
    unsafe {
        std::mem::transmute::<usize, Getter>(base + CHR_POS_GETTER_OFFSET)(chr, &mut pos);
        std::mem::transmute::<usize, Getter>(base + CHR_ROT_GETTER_OFFSET)(chr, &mut rot);
    }
    let at = [pos.0[0], pos.0[1], pos.0[2]];
    (at.iter().all(|c| c.is_finite()) && rot.0[1].is_finite()).then_some((at, rot.0[1]))
}

/// The Havok position of the player with this Steam id as this game draws it (fully loaded, status 4), else None.
fn sender_pos(steam: u64) -> Option<[f32; 3]> {
    let chr = sender_chr(steam)?;
    // SAFETY: a fully loaded PlayerIns of this game's player set found just now on this thread.
    let p = unsafe { (*(chr as *const PlayerIns)).superclass().modules.physics.position };
    Some([p.0, p.1, p.2])
}

/// The character of the player with this Steam id as this game draws it (fully loaded, status 4), else None.
fn sender_chr(steam: u64) -> Option<usize> {
    if steam == 0 {
        return None;
    }
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        let main = wcm.main_player.as_ref().map(|p| p.as_ptr() as usize);
        let set = &wcm.player_chr_set;
        for i in 0..set.capacity as usize {
            // SAFETY: an index inside the set's entry array.
            let entry = unsafe { set.entries.as_ptr().add(i) };
            // SAFETY: plain reads of the entry's pointer and status (raw bytes, no enum materialised).
            let (chr, status) = unsafe {
                (std::ptr::read(std::ptr::addr_of!((*entry).chr_ins)), std::ptr::read(std::ptr::addr_of!((*entry).chr_load_status).cast::<u8>()))
            };
            let Some(chr) = chr else { continue };
            let addr = chr.as_ptr() as usize;
            if Some(addr) == main || status != 4 {
                continue;
            }
            // SAFETY: a fully loaded PlayerIns of the set; its session entry pointer is null-checked.
            let id = unsafe {
                let p: &PlayerIns = chr.as_ref();
                let e = p.session_manager_player_entry.as_ptr();
                if e.is_null() { 0 } else { (*e).steam_id }
            };
            if id == steam {
                return Some(addr);
            }
        }
        None
    })
    .flatten()
}

/// Install the placement hook (solo_rules::install's list). The command hooks are talk_sync's. With `melina_mirror` off
/// in the switch file at start (review fix): not installed (build 23 had no hook there).
pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    // Spec 2026-12-09b/13: the event animation request is called (never hooked); checked whatever the switches say.
    ANIM_OK.store(code_reads(base + EVENT_ANIM_OFFSET, &EVENT_ANIM_PROLOGUE), Ordering::Relaxed);
    if ANIM_OK.load(Ordering::Relaxed) {
        log::info!("melina_mirror: the event animation request checked at {:#x} (called, not hooked)", base + EVENT_ANIM_OFFSET);
    } else {
        log::warn!("melina_mirror: the event animation request differs; Melina's gestures are not played on a mirror");
    }
    if crate::solo_rules::melina_mirror_off_at_start() {
        log::info!("melina_mirror: the placement not hooked (live switch melina_mirror is off in the switch file at start)");
        return;
    }
    GETTERS_OK.store(
        code_reads(base + CHR_POS_GETTER_OFFSET, &CHR_POS_GETTER_PROLOGUE) && code_reads(base + CHR_ROT_GETTER_OFFSET, &CHR_ROT_GETTER_PROLOGUE),
        Ordering::Relaxed,
    );
    LOCAL_OK.store(code_reads(base + BLOCK_LOCAL_OFFSET, &BLOCK_LOCAL_PROLOGUE), Ordering::Relaxed);
    if !LOCAL_OK.load(Ordering::Relaxed) {
        log::warn!("melina_mirror: the block-local transform differs; no block bridge (a mirrored Melina is placed by the sender as drawn here)");
    }
    let site = base + MELINA_PLACE_OFFSET;
    if !GETTERS_OK.load(Ordering::Relaxed) || !code_reads(site, &MELINA_PLACE_PROLOGUE) {
        log::warn!("melina_mirror: the placement or the character getters differ; a mirrored Melina stands beside this player");
        return;
    }
    // SAFETY: a byte-checked function entry whose 14 moved bytes are whole instructions with no relative operand (the
    // first saves rsp in rax, which the trampoline does on its own new frame); the body always calls the original with
    // the game's three register arguments (it reads no stack or float argument) and returns its value, then acts only
    // for this game's own sent controller (reads its outputs) or the armed one (writes its two 16-byte outputs, the
    // single caller's locals). Placed through spec 07's recorded wrapper (build 25 merge).
    let hook = unsafe {
        crate::hook::place_retn(
            "melina_mirror: grace talk character placement",
            site,
            gate_place,
            CallbackOption::None,
            HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            PLACE_HOOKED.store(true, Ordering::Relaxed);
            log::info!("melina_mirror: the grace talk character's placement hooked at {site:#x} (returning)");
        }
        Err(e) => log::warn!("melina_mirror: hooking the placement failed: {e:?}"),
    }
}

pub(crate) fn spawn_hooked() {
    SPAWN_HOOKED.store(true, Ordering::Relaxed);
}

pub(crate) fn dismiss_hooked() {
    DISMISS_HOOKED.store(true, Ordering::Relaxed);
}

/// The placement's returning hook: the game's own placement always runs first; then the sender records what it placed
/// and the receiver overwrites its pick (spec 2026-12-08/08).
fn gate_place(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook's saved registers of this call (read only).
    let r = unsafe { &*regs };
    // SAFETY: `ori` is ilhook's trampoline of the placement `(controller, &position, &orientation)`; its single caller
    // sets rcx, rdx and r8 and nothing else it reads (r9 goes along inert, as every register-only returning hook).
    let f: PlaceFn = unsafe { std::mem::transmute(ori) };
    let ret = f(r.rcx, r.rdx, r.r8, r.r9);
    let _ = catch_unwind(AssertUnwindSafe(|| after_place(r.rcx as usize, r.rdx as usize, r.r8 as usize)));
    ret as usize
}

fn place_line() -> bool {
    crate::door_watch::take_line(&PLACE_LINES, PLACE_LINE_MAX, "melina_mirror: placement lines")
}

fn fmt3(v: [f32; 3]) -> String {
    format!("({:.2},{:.2},{:.2})", v[0], v[1], v[2])
}

/// After the game's placement: [rdx] holds her spot (x, y, z, w) and [r8] (0, yaw, 0, 0), both the caller's locals.
fn after_place(ctrl: usize, pos: usize, rot: usize) {
    if ctrl < 0x10000 || pos < 0x10000 || rot < 0x10000 || !crate::solo_rules::live_melina_mirror() || !crate::solo_rules::live_melina_spot() {
        return;
    }
    // SAFETY: the two 16-byte locals the placement's single caller passed, which the original just stored.
    let (game_pos, game_rot) = unsafe { ((pos as *const [f32; 4]).read_volatile(), (rot as *const [f32; 4]).read_volatile()) };
    // The armed controller first (review fix): an armed controller is never this game's own sent one.
    if ARMED_CTRL.load(Ordering::Relaxed) == ctrl {
        receiver_place(pos, rot, game_pos, game_rot);
    } else if SENT_CTRL.load(Ordering::Relaxed) == ctrl {
        sender_placed(ctrl, game_pos, game_rot);
    }
}

/// The sent Melina is forgotten without a HIDE (the session ended): nothing of it stays for the placement (review fix:
/// a stale [`SENT_CTRL`] made a later placement on that controller record a spot for no SHOW, or skip a receiver's).
fn drop_sent(st: &mut St) {
    st.sent = None;
    SENT_CTRL.store(0, Ordering::Relaxed);
    if let Ok(mut g) = SPOT.try_lock() {
        *g = None;
    }
}

/// The sender: where its game placed her, with this player's place in the same call.
fn sender_placed(ctrl: usize, game_pos: [f32; 4], game_rot: [f32; 4]) {
    let her = [game_pos[0], game_pos[1], game_pos[2]];
    let Some((own, own_yaw)) = own_place() else {
        if place_line() {
            log::info!("melina_mirror: placed here by the game at {} but this player's place could not be read: no spot sent", fmt3(her));
        }
        return;
    };
    let spot = Spot::placed(her, game_rot[1], own);
    if let Ok(mut s) = SPOT.try_lock() {
        *s = Some((ctrl, spot, own.havok));
    }
    if place_line() {
        let (dx, dz) = (her[0] - own.havok[0], her[2] - own.havok[2]);
        let bearing = rules::yaw_diff_deg(dx.atan2(dz), own_yaw);
        log::info!(
            "melina_mirror: placed here by the game: block {:#x} local {} havok {} yaw {:.1} deg, {:.2} m from this player at bearing {:.0} deg (side {})",
            spot.block,
            fmt3(spot.local),
            fmt3(spot.havok),
            spot.yaw.to_degrees(),
            rules::dist(her, own.havok),
            bearing,
            if bearing >= 0.0 { "+" } else { "-" }
        );
    }
}

/// The receiver: her spot and yaw as on the sender's game, written over the game's own pick.
fn receiver_place(pos: usize, rot: usize, game_pos: [f32; 4], game_rot: [f32; 4]) {
    let Some(info) = PLACE_INFO.try_lock().ok().and_then(|p| p.clone()) else { return };
    if info.spot.is_none() {
        if place_line() {
            log::info!("melina_mirror: no spot from the sender (older build, or its placement did not run): the game's own placement beside this player");
        }
        return;
    }
    let own = own_place().map(|(o, _)| o);
    let drawn = sender_pos(SENDER_STEAM.load(Ordering::Relaxed));
    let (new_pos, mut new_rot, via) = rules::place_here(own, info.spot, info.pos, drawn, game_pos, game_rot);
    // Spec 2026-12-09b/14 decision 1: the sender's spot, facing this game's player (the game's pick under 0.6 m).
    let face = crate::solo_rules::live_melina_face_here();
    let player = own.map(|o| o.havok);
    let sender_yaw = new_rot[1];
    let at = [new_pos[0], new_pos[1], new_pos[2]];
    let near = face && player.is_some_and(|p| rules::face_near(at, p));
    if via != Via::Own {
        new_rot[1] = rules::placed_yaw(face, sender_yaw, at, player, game_rot[1]);
        // SAFETY: the placement's two output locals (16 bytes each, its single caller's), on this thread, after the
        // original stored them; Create copies them into its create request next.
        unsafe {
            (pos as *mut [f32; 4]).write_volatile(new_pos);
            (rot as *mut [f32; 4]).write_volatile(new_rot);
        }
    }
    if place_line() {
        let game = [game_pos[0], game_pos[1], game_pos[2]];
        let whose = if via == Via::Own {
            "the game's own pick".to_string()
        } else {
            format!(
                "{}; sender's {:.1} deg; game's pick {:.1} deg{}",
                if face && player.is_some() { "facing this player" } else { "the sender's" },
                sender_yaw.to_degrees(),
                game_rot[1].to_degrees(),
                if near { "; used: under 0.6 m" } else { "" }
            )
        };
        let both = info.spot.and_then(|s| Some((own.and_then(|o| rules::bridge(o, s))?, rules::drawn(s, info.pos, drawn?)?)));
        let check = both.map_or_else(|| "n/a".to_string(), |(b, d)| format!("{:.2} m", rules::dist(b, d)));
        let mine = own.map_or_else(|| "?".to_string(), |o| format!("{:.2}", rules::dist(o.havok, at)));
        log::info!(
            "melina_mirror: placed as on {}'s game via {}: {} yaw {:.1} deg ({whose}); the game's own pick {} yaw {:.1} deg was {:.2} m / {:.1} deg away; block bridge vs drawn sender {check}; this player {mine} m from her",
            info.who,
            via.word(),
            fmt3(at),
            new_rot[1].to_degrees(),
            fmt3(game),
            game_rot[1].to_degrees(),
            rules::dist(at, game),
            rules::yaw_diff_deg(new_rot[1], game_rot[1])
        );
    }
}

/// How far this player is from her spot in this game (the sender's spot bridged here), if it can be told.
fn away_from(show: &Show) -> Option<f32> {
    let at = expected_spot(show)?;
    Some(rules::dist(own_place()?.0.havok, at))
}

fn range_line(text: &str) {
    if crate::door_watch::take_line(&RANGE_LINES, RANGE_LINE_MAX, "melina_mirror: range lines") {
        log::info!("{text}");
    }
}

fn anim_line(text: &str) {
    if crate::door_watch::take_line(&ANIM_LINES, ANIM_LINE_MAX, "melina_mirror: animation lines") {
        log::info!("{text}");
    }
}

/// Her current animation (spec 2026-12-09/10 decision 2's probe): the TimeAct module's current entry of the
/// controller's character, only in WaitActivate / Active; every read guarded, nothing kept.
fn her_anim(ctrl: usize) -> Option<i32> {
    if ctrl < 0x10000 || !(2..=3).contains(&peek::<u32>(ctrl + CTRL_STATE)) {
        return None;
    }
    let chr = peek::<usize>(ctrl + CTRL_SPAWNED);
    let modules = peek::<usize>(chr + std::mem::offset_of!(ChrIns, modules));
    let ta = peek::<usize>(modules + std::mem::offset_of!(ChrInsModuleContainer, time_act));
    if chr < 0x10000 || modules < 0x10000 || ta < 0x10000 {
        return None;
    }
    let slot = peek::<u32>(ta + std::mem::offset_of!(CSChrTimeActModule, read_idx)) as usize % 10;
    let entry = ta + std::mem::offset_of!(CSChrTimeActModule, anim_queue) + slot * std::mem::size_of::<CSChrTimeActModuleAnim>();
    Some(peek::<i32>(entry + std::mem::offset_of!(CSChrTimeActModuleAnim, anim_id)))
}

/// The sender's probes while she stands (spec 2026-12-09/10 decisions 2-3, inside her grace talk script's update): her
/// animation on each change, and every 5 s her yaw against the bearing to this player (the sender).
fn sender_probes(s: &mut Sent, ctrl: usize, now: Instant) {
    if let Some(id) = her_anim(ctrl) {
        if rules::anim_due(s.anim, id, now) {
            s.anim = Some((id, now));
            anim_line(&format!("melina_mirror: her animation now {id}"));
        }
        if crate::solo_rules::live_melina_anim_mirror() && s.told && rules::anim_send_due(s.gest.sent, id, now) && lobby().is_some() {
            send_anim(s, id, now);
        }
    }
    if s.facing_at.is_some_and(|t| now.saturating_duration_since(t) < FACING_EVERY) {
        return;
    }
    s.facing_at = Some(now);
    let Some((her, yaw)) = her_spot(ctrl) else { return };
    let Some((own, _)) = own_place() else { return };
    if let Some((y, bearing, off)) = rules::facing(her, yaw, own.havok)
        && crate::door_watch::take_line(&FACING_LINES, FACING_LINE_MAX, "melina_mirror: facing lines")
    {
        log::info!("melina_mirror: facing here (sender): her yaw {y:.1} deg, toward this player {bearing:.1} deg ({off:+.1} off)");
    }
}

/// Spec 2026-12-09b/13 decision 1: one change of her animation to the others (kind 75), with her talk's line here.
fn send_anim(s: &mut Sent, id: i32, now: Instant) {
    s.gest.sent = Some((id, now));
    let (talk, line, ms) = s.gest.line.map_or((-1, -1, 0), |(b, l, at)| (b, l, now.saturating_duration_since(at).as_millis().min(u128::from(u32::MAX)) as u32));
    let (clock, shared) = crate::net_watch::shared_clock_ms();
    let n = ANIM_N.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    let msg = AnimMsg { origin: s.show.origin, seq: s.show.seq, n, id, talk, line, ms, clock, shared };
    crate::progress::report(KIND_MELINA_ANIM, n, msg.encode());
    if crate::door_watch::take_line(&ANIM_SENT_LINES, ANIM_SENT_LINE_MAX, "melina_mirror: animation sent lines") {
        log::info!("melina_mirror: animation {id} sent (talk {talk} line {line}, {ms} ms into it)");
    }
}

fn play_line(text: &str) {
    if crate::door_watch::take_line(&ANIM_PLAY_LINES, ANIM_PLAY_LINE_MAX, "melina_mirror: animation played lines") {
        log::info!("{text}");
    }
}

/// Spec 2026-12-09b/13 decision 2: the game's own event animation request on the mirror's character (the controller's
/// +0xA8 in WaitActivate / Active, active, its event module owned by it); every read guarded, nothing kept; inside her
/// grace talk's update on the game thread. False: not requested.
fn request_anim(ctrl: usize, id: i32) -> bool {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 || !ANIM_OK.load(Ordering::Relaxed) || ctrl < 0x10000 || !(2..=3).contains(&peek::<u32>(ctrl + CTRL_STATE)) {
        return false;
    }
    let chr = peek::<usize>(ctrl + CTRL_SPAWNED);
    if chr < 0x10000 {
        return false;
    }
    // SAFETY: a plain read of the live character's flag byte (no reference made); the controller's +0xA8 is set.
    let active = unsafe { std::ptr::addr_of!((*(chr as *const ChrIns)).chr_flags1c8).read_volatile() }.is_active();
    let modules = peek::<usize>(chr + std::mem::offset_of!(ChrIns, modules));
    let event = peek::<usize>(modules + std::mem::offset_of!(ChrInsModuleContainer, event));
    if !active
        || modules < 0x10000
        || event < 0x10000
        || peek::<usize>(event + std::mem::offset_of!(CSChrEventModule, owner)) != chr
        || peek::<usize>(chr + CHR_EVENT_SLOT) < 0x10000
    {
        return false;
    }
    let wanted = id;
    type Request = extern "win64" fn(usize, *const i32);
    // SAFETY: the byte-checked request `(event module, &id)`: it reads the id from our local, raises its owner's request
    // priority (+0xBC) and stores the id in the module (+0x18) and through the owner's +0x18 pointer (both checked
    // non-null just now, the owner being this live character); the module's own step plays it next frame.
    unsafe { std::mem::transmute::<usize, Request>(base + EVENT_ANIM_OFFSET)(event, &wanted) };
    true
}

/// Spec 2026-12-09b/13 decision 2 (inside the mirror's grace talk update, created, no hide asked): the played line once
/// her animation could change, then the next received animation.
fn gesture_step(m: &mut Mirror, ctrl: usize, now: Instant) {
    if let Some((id, at, age)) = m.gest.check.as_ref() {
        if now.saturating_duration_since(*at) < PLAYED_CHECK {
            return;
        }
        let after = her_anim(ctrl).map_or_else(|| "?".to_string(), |a| a.to_string());
        play_line(&format!("melina_mirror: played {id} on the mirror ({age} late) -> mirror animation now {after}"));
        m.gest.check = None;
    }
    if m.gest.queue.is_empty() {
        return;
    }
    let (a, got) = m.gest.queue.remove(0);
    let line_here = m.gest.line_here.filter(|(b, l, _)| (*b, *l) == (a.talk, a.line)).map(|(_, _, t)| now.saturating_duration_since(t));
    // At least the time it waited here.
    let waited = now.saturating_duration_since(got);
    let age = rules::anim_age((a.clock, a.shared), crate::net_watch::shared_clock_ms(), line_here, a.ms).map_or(waited, |d| d.max(waited));
    let age_text = format!("{} ms", age.as_millis());
    match rules::anim_apply(a.id, Some(age), true) {
        Ok(id) if request_anim(ctrl, id) => {
            m.gest.played = Some(id);
            m.gest.check = Some((id, now, age_text));
        }
        Ok(id) => play_line(&format!("melina_mirror: {id} dropped (no mirror: her character not ready)")),
        Err(AnimDrop::Late) => play_line(&format!("melina_mirror: {} dropped (late {age_text})", a.id)),
        Err(why) => play_line(&format!("melina_mirror: {} dropped ({})", a.id, why.word())),
    }
}

fn busy_now(st: &St) {
    BUSY.store(
        st.sent.is_some()
            || !st.pending.is_empty()
            || st.mirror.is_some()
            || st.leftover.is_some()
            || st.own_dismissed.is_some()
            || st.own_left.is_some(),
        Ordering::Relaxed,
    );
    COMING.store(!st.pending.is_empty() || st.mirror.as_ref().is_some_and(|m| m.her_script.is_none()), Ordering::Relaxed);
    let grace = st.mirror.as_ref().map(|m| m.ti).or(st.sent.as_ref().map(|s| s.ti)).unwrap_or(0);
    GRACE_TI.store(grace, Ordering::Relaxed);
}

/// The mirror ends here: nothing of it stays armed.
fn forget_mirror(st: &mut St) {
    if let Some(m) = st.mirror.take() {
        st.done.push((m.show.origin, m.show.seq));
        if st.done.len() > 32 {
            st.done.remove(0);
        }
    }
    ARMED_CTRL.store(0, Ordering::Relaxed);
    MIRROR_CTRL.store(0, Ordering::Relaxed);
    HER_TI.store(0, Ordering::Relaxed);
    LISTEN_ONLY.store(false, Ordering::Relaxed);
}

/// This world's readiness for an arm.
fn ready_now() -> Ready {
    if !crate::solo_rules::live_melina_mirror() {
        Ready::SwitchOff
    } else if own_spot().is_none() {
        Ready::Loading
    } else if crate::cutscene_watch::playing() {
        Ready::Cutscene
    } else if crate::instant_join::busy() {
        Ready::WorldReset
    } else {
        Ready::Ready
    }
}

/// From talk_sync's update hook (every talk script, before the original update; game thread).
pub(crate) fn on_update(script: usize, ti: usize, key: (i32, u32)) {
    if !BUSY.load(Ordering::Relaxed) {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| update(script, ti, key)));
}

fn update(_script: usize, ti: usize, key: (i32, u32)) {
    let now = Instant::now();
    let load = crate::world_load::seq();
    let Ok(mut guard) = ST.try_lock() else { return };
    let Some(st) = guard.as_mut() else { return };
    // The instance's controller is read only for the instances this module follows (and a pending SHOW's script).
    sender_update(st, ti, load, now);
    leftover_update(st, ti, load, now);
    own_update(st, ti, load, now);
    if (key.0, key.1) == (rules::MELINA_TALK_ESD, rules::MELINA_TALK_BLOCK)
        && let Some(m) = st.mirror.as_mut()
        && m.created.is_some()
        && m.her_script.is_none()
    {
        m.her_script = Some(m.frames);
        HER_TI.store(ti, Ordering::Relaxed);
        LISTEN_ONLY.store(true, Ordering::Relaxed);
    }
    if (key.0, key.1) == (rules::MELINA_TALK_ESD, rules::MELINA_TALK_BLOCK) {
        her_line(st, ti, now);
    }
    if st.mirror.as_ref().is_some_and(|m| m.ti == ti && m.load == load) {
        mirror_update(st, peek::<usize>(ti + TI_CONTROLLER), now);
    } else if st.mirror.is_none() && st.pending.iter().any(|p| (p.show.esd, p.show.block) == key) {
        arm_update(st, ti, peek::<usize>(ti + TI_CONTROLLER), key, load, now);
    }
    busy_now(st);
}

/// Spec 2026-12-09b/13: her talk's line and when it began here, from her own talk script's update (ESD 3000): the
/// sender's for its messages; on the mirror only her mirror's own script (the late check's fallback).
fn her_line(st: &mut St, ti: usize, now: Instant) {
    if peek::<u8>(ti + TI_ACTIVE) == 0 {
        return;
    }
    let at = (peek::<i32>(ti + TI_BASE), peek::<i32>(ti + TI_LINE));
    let slot = if let Some(s) = st.sent.as_mut() {
        &mut s.gest.line
    } else if let Some(m) = st.mirror.as_mut()
        && HER_TI.load(Ordering::Relaxed) == ti
    {
        &mut m.gest.line_here
    } else {
        return;
    };
    if slot.is_none_or(|(b, l, _)| (b, l) != at) {
        *slot = Some((at.0, at.1, now));
    }
}

/// A let-go mirror's script updates here: it is forgotten once her controller is idle again (the stored dismiss ran) or
/// changed.
fn leftover_update(st: &mut St, ti: usize, load: u32, now: Instant) {
    let Some(l) = st.leftover.as_mut() else { return };
    if l.ti != ti || l.load != load {
        return;
    }
    l.last_update = now;
    let ctrl = peek::<usize>(ti + TI_CONTROLLER);
    if ctrl != l.ctrl || (peek::<u32>(ctrl + CTRL_STATE) == 0 && peek::<usize>(ctrl + CTRL_SPAWNED) == 0) {
        line("melina_mirror: the let-go mirror is gone (her dismiss ran)");
        st.leftover = None;
        return;
    }
    // docs/plans/2026-12-11/05: a let-go mirror is kept HIDE_WAIT after its hide; with `melina_full_remove` it is removed
    // from its script's next update (this player out of her range would otherwise keep her half-dismissed).
    if crate::solo_rules::live_melina_full_remove() {
        let (state, spawned, asked) = ctrl_read(ctrl);
        if let Some(step) = full_remove_now(state, spawned, asked, rules::FULL_REMOVE_AFTER) {
            remove_now(ctrl, step, "the let-go mirror");
            st.leftover = None;
        }
    }
}

/// The controller's state, character and spawn request.
fn ctrl_read(ctrl: usize) -> (u32, bool, bool) {
    (peek::<u32>(ctrl + CTRL_STATE), peek::<usize>(ctrl + CTRL_SPAWNED) != 0, peek::<u8>(ctrl + CTRL_SPAWN_ASKED) != 0)
}

/// The Remove step due now, if any ([`rules::full_remove_step`] with the switch on).
fn full_remove_now(state: u32, spawned: bool, asked: bool, since: Duration) -> Option<RemoveStep> {
    match rules::full_remove_step(true, state, spawned, asked, since) {
        FullRemove::Remove(step) => Some(step),
        FullRemove::Done | FullRemove::Wait => None,
    }
}

/// Runs the Remove step (or takes the spawn request back) on a controller whose talk script is updating now, on this
/// thread (the Remove step is safe outside the controller's own update: research, PORT item 132).
fn remove_now(ctrl: usize, step: RemoveStep, what: &str) {
    let base = BASE.load(Ordering::Relaxed);
    let (state, spawned, _) = ctrl_read(ctrl);
    match step {
        RemoveStep::Remove if base != 0 && code_reads(base + TALK_CHR_REMOVE_OFFSET, &TALK_CHR_REMOVE_PROLOGUE) => {
            // SAFETY: the controller's own byte-checked Remove step `(controller)`, on the game thread, from the update of
            // the talk script that owns this controller (alive while it updates).
            unsafe { std::mem::transmute::<usize, extern "win64" fn(usize)>(base + TALK_CHR_REMOVE_OFFSET)(ctrl) };
            let (after, her, _) = ctrl_read(ctrl);
            line(&format!(
                "melina_mirror: {what} removed (state {state}, character {} -> state {after}, character {}) (melina_full_remove)",
                if spawned { "set" } else { "null" },
                if her { "set" } else { "null" }
            ));
        }
        RemoveStep::Remove => line(&format!("melina_mirror: {what} not removed: the Remove step does not read as expected")),
        RemoveStep::TakeBack => {
            // SAFETY: the same live controller's spawn request byte (command 128 sets it), on the thread updating it.
            unsafe { ((ctrl + CTRL_SPAWN_ASKED) as *mut u8).write_volatile(0) };
            line(&format!("melina_mirror: {what}: spawn request taken back (melina_full_remove)"));
        }
        RemoveStep::Nothing => {}
    }
}

/// docs/plans/2026-12-11/05: this game's own dismissed Melina, from her grace talk script's update: watched until her
/// controller is idle, removed when it is not idle [`rules::FULL_REMOVE_AFTER`] after her 129. The one left standing at
/// the session's end only has its update time kept (for the in-place switch's freshness test) until it is idle.
fn own_update(st: &mut St, ti: usize, load: u32, now: Instant) {
    if let Some(d) = st.own_dismissed.as_mut()
        && d.ti == ti
        && d.load == load
    {
        d.last_update = now;
        let ctrl = peek::<usize>(ti + TI_CONTROLLER);
        let (ctrl_was, at, what) = (d.ctrl, d.at, d.what);
        if ctrl != ctrl_was {
            st.own_dismissed = None;
        } else {
            let (state, spawned, asked) = ctrl_read(ctrl);
            match rules::full_remove_step(crate::solo_rules::live_melina_full_remove(), state, spawned, asked, now.saturating_duration_since(at)) {
                FullRemove::Done => st.own_dismissed = None,
                FullRemove::Wait => {}
                FullRemove::Remove(step) => {
                    remove_now(ctrl, step, what);
                    st.own_dismissed = None;
                }
            }
        }
    }
    if let Some(l) = st.own_left.as_mut()
        && l.ti == ti
        && l.load == load
    {
        l.last_update = now;
        let ctrl = peek::<usize>(ti + TI_CONTROLLER);
        let (state, spawned, _) = ctrl_read(ctrl);
        if ctrl != l.ctrl || (state == 0 && !spawned) {
            st.own_left = None;
        }
    }
}

/// leave_watch's press probe (docs/plans/2026-12-11/05): the Melina controllers this module knows, for a grace press
/// whose env 56 answered 0 ("none" when it follows none).
pub(crate) fn controllers_text() -> String {
    let Ok(guard) = ST.try_lock() else { return "busy".into() };
    let Some(st) = guard.as_ref() else { return "none".into() };
    let mut parts = Vec::new();
    let mut one = |what: &str, ctrl: usize| {
        if ctrl >= 0x10000 {
            let (state, spawned, asked) = ctrl_read(ctrl);
            parts.push(format!("{what} {ctrl:#x} state {state} character {} asked {}", if spawned { "set" } else { "null" }, u8::from(asked)));
        }
    };
    if let Some(s) = st.sent.as_ref() {
        one("own", s.ctrl);
    }
    if let Some(m) = st.mirror.as_ref() {
        one("mirror", m.ctrl);
    }
    if let Some(l) = st.leftover.as_ref() {
        one("let-go mirror", l.ctrl);
    }
    if let Some(d) = st.own_dismissed.as_ref() {
        one("own dismissed", d.ctrl);
    }
    if let Some(l) = st.own_left.as_ref() {
        one("own left at session end", l.ctrl);
    }
    if parts.is_empty() { "none".into() } else { parts.join("; ") }
}

fn sender_update(st: &mut St, ti: usize, load: u32, now: Instant) {
    let Some(s) = st.sent.as_mut() else { return };
    if s.ti != ti || s.load != load {
        return;
    }
    let ctrl = peek::<usize>(ti + TI_CONTROLLER);
    s.last_update = now;
    s.frames += 1;
    if ctrl == s.ctrl {
        sender_spot(s, ctrl, now);
        if s.created {
            sender_probes(s, ctrl, now);
        }
    }
    let why = if ctrl != s.ctrl {
        Some("her controller changed")
    } else {
        let (state, spawned) = (peek::<u32>(ctrl + CTRL_STATE), peek::<usize>(ctrl + CTRL_SPAWNED));
        if !s.created && spawned != 0 {
            s.created = true;
            line(&format!("melina_mirror: created after {} frames", s.frames));
            None
        } else if s.created && spawned == 0 && state == 0 {
            Some("her controller went null")
        } else if !s.created && state == 0 && now.saturating_duration_since(s.at) >= rules::SENDER_CREATE_WITHIN {
            Some("never created")
        } else {
            None
        }
    };
    if let Some(why) = why {
        send_hide(st, rules::DISMISS_ANIM, rules::DISMISS_SECONDS, why);
    }
}

/// Her live spot as the sender's game holds her now, with this player's Havok position (inside her grace talk
/// script's update).
fn live_spot(ctrl: usize) -> Option<(Spot, [f32; 3])> {
    let (her, yaw) = her_spot(ctrl)?;
    let (own, _) = own_place()?;
    Some((Spot::placed(her, yaw, own), own.havok))
}

/// The sender's spot (spec 2026-12-08/08, inside its grace talk script's update): the first SHOW goes out with the
/// spot its game's placement recorded (or her live spot when she already stood), at most [`rules::SPOT_WAIT`] after
/// the 128; in the [`rules::LIVE_LEAD`] before each heartbeat every update reads her live spot again (the frame tick's
/// heartbeat takes the newest, at most a frame old).
fn sender_spot(s: &mut Sent, ctrl: usize, now: Instant) {
    let want = crate::solo_rules::live_melina_spot() && PLACE_HOOKED.load(Ordering::Relaxed);
    if s.told {
        if want
            && rules::live_read_due(s.created, s.last_sent, now)
            && let Some((spot, p)) = live_spot(ctrl)
        {
            s.live = Some((spot, p, now));
        }
        return;
    }
    let placed = SPOT.try_lock().ok().and_then(|g| (*g).filter(|(c, _, _)| *c == ctrl)).map(|(_, spot, p)| (spot, p));
    let live = if placed.is_none() && want { live_spot(ctrl) } else { None };
    let first = rules::first_show(want, placed.is_some(), live.is_some(), now.saturating_duration_since(s.at));
    let spot = match first {
        FirstShow::Wait => return,
        FirstShow::Placed => placed,
        FirstShow::Live => live,
        FirstShow::NoSpot => {
            if want {
                let her = if peek::<usize>(ctrl + CTRL_SPAWNED) == 0 { "null" } else { "set" };
                line(&format!(
                    "melina_mirror: SHOW sent without her spot: the placement did not run within 1 s (state {}, +0xA8 {her})",
                    peek::<u32>(ctrl + CTRL_STATE)
                ));
            }
            None
        }
    };
    if let Some((spot, p)) = spot {
        s.show.spot = Some(spot);
        s.show.pos = p;
    }
    s.told = true;
    s.last_sent = now;
    SENT_CTRL.store(0, Ordering::Relaxed);
    if let Ok(mut g) = SPOT.try_lock() {
        *g = None;
    }
    if lobby().is_some() {
        crate::progress::report(KIND_MELINA_SHOW, s.show.seq, s.show.encode());
        if first == FirstShow::Live {
            line("melina_mirror: SHOW sent with her live spot (she already stood)");
        }
    }
}

/// The sender tells the others she went, and forgets her.
fn send_hide(st: &mut St, anim: i32, seconds: f32, why: &str) {
    let Some(s) = st.sent.take() else { return };
    if SENT_CTRL.load(Ordering::Relaxed) == s.ctrl {
        SENT_CTRL.store(0, Ordering::Relaxed);
    }
    if !s.told {
        line(&format!("melina_mirror: dismissed before her SHOW went out ({why}) - nothing told"));
        return;
    }
    if lobby().is_some() {
        let h = Hide { name: s.show.name.clone(), origin: s.show.origin, seq: s.show.seq, anim, seconds, why: why.to_string() };
        crate::progress::report(KIND_MELINA_HIDE, s.show.seq, h.encode());
    }
    line(&format!("melina_mirror: dismissed ({anim}, {seconds:.1} s, {why}) - told"));
}

fn mirror_update(st: &mut St, ctrl: usize, now: Instant) {
    let Some(m) = st.mirror.as_mut() else { return };
    m.last_update = now;
    m.frames += 1;
    if ctrl != m.ctrl {
        line("melina_mirror: hidden (her controller changed)");
        forget_mirror(st);
        return;
    }
    let (state, spawned, asked) = (peek::<u32>(ctrl + CTRL_STATE), peek::<usize>(ctrl + CTRL_SPAWNED), peek::<u8>(ctrl + CTRL_SPAWN_ASKED));
    if m.created.is_none() && m.hide.is_none() {
        let in_range_mode = crate::solo_rules::live_melina_rearm_in_range();
        let check = if in_range_mode {
            // Spec 2026-12-09/10 decision 1: out of this script's talk range nothing counts (the arm waits); in range a
            // controller that never took the request is left after 10 frames.
            let range = rules::talk_range(peek::<f32>(m.ti + TI_TALK_RANGE));
            let away = away_from(&m.show);
            let in_range = rules::may_try(away, range);
            if in_range {
                m.in_range_frames += 1;
            } else {
                m.in_range_frames = 0;
                m.armed_at = now;
                if !m.range_logged {
                    m.range_logged = true;
                    range_line(&format!(
                        "melina_mirror: waiting: this player {} m > talk range {range:.1} m (armed script {:#x} kept)",
                        away.map_or_else(|| "?".to_string(), |d| format!("{d:.1}")),
                        m.ti
                    ));
                }
            }
            rules::try_check(spawned != 0, in_range, m.in_range_frames, state, now.saturating_duration_since(m.armed_at))
        } else {
            rules::create_check(now.saturating_duration_since(m.armed_at), spawned != 0)
        };
        match check {
            Create::Created => {
                m.created = Some((m.frames, now));
                ARMED_CTRL.store(0, Ordering::Relaxed);
            }
            Create::Unarm => {
                if state == 0 && asked != 0 {
                    // SAFETY: the controller's own spawn request byte (command 128 sets it), on the thread updating it.
                    unsafe { ((ctrl + CTRL_SPAWN_ASKED) as *mut u8).write_volatile(0) };
                }
                if in_range_mode {
                    range_line(&format!(
                        "melina_mirror: unarm: script {:#x} after {} frames in range (controller state {state}); its asked byte {asked} -> {} after the clear",
                        m.ti,
                        m.in_range_frames,
                        peek::<u8>(ctrl + CTRL_SPAWN_ASKED)
                    ));
                }
                if rules::unarmed(crate::solo_rules::live_melina_rearm()) == Unarmed::Pending {
                    unarm_to_pending(st, state, asked, now);
                } else {
                    line(&format!("melina_mirror: not created within 2 s: state {state} - unarmed"));
                    forget_mirror(st);
                }
                return;
            }
            Create::Wait => {}
        }
    }
    drift_check(m, ctrl, now);
    if m.created.is_some()
        && let Some(id) = her_anim(ctrl)
        && rules::anim_due(m.anim, id, now)
    {
        m.anim = Some((id, now));
        anim_line(&format!("melina_mirror: mirror animation now {id}"));
    }
    if m.created.is_some() && m.hide.is_none() && crate::solo_rules::live_melina_anim_mirror() {
        gesture_step(m, ctrl, now);
    }
    if let Some((frames, at)) = m.created
        && !m.created_logged
        && (m.her_script.is_some() || now.saturating_duration_since(at) >= HER_SCRIPT_WAIT)
    {
        m.created_logged = true;
        let her = m.her_script.map_or_else(|| "not seen yet".to_string(), |n| format!("seen after {n} frames"));
        line(&format!("melina_mirror: created after {frames} frames; her talk script ESD 3000 {her}"));
    }
    let Some((why, anim, seconds)) = m.hide.clone() else { return };
    match state {
        2 | 3 if !m.called => {
            // Spec 2026-12-09b/13 decision 2: a gesture played here is ended with her idle first (her dismiss next update).
            if !m.gest.idle_back
                && crate::solo_rules::live_melina_anim_mirror()
                && let Some(idle) = rules::hide_idle(m.gest.played)
            {
                m.gest.idle_back = true;
                if request_anim(ctrl, idle) {
                    play_line(&format!("melina_mirror: hide: idle {idle} put back before her dismiss"));
                    return;
                }
            }
            m.called = true;
            dismiss(ctrl, anim, seconds);
        }
        0 => {
            if asked != 0 && spawned == 0 {
                // SAFETY: as above (a spawn asked but not started: taken back).
                unsafe { ((ctrl + CTRL_SPAWN_ASKED) as *mut u8).write_volatile(0) };
            }
            if spawned == 0 {
                line(&format!("melina_mirror: hidden ({why})"));
                forget_mirror(st);
            }
        }
        _ => {}
    }
}

/// Spec 2026-12-08/08 decision 4: the armed script did not create her within 2 s: its SHOW goes back to pending with
/// that script tried (the next script with the same key is armed; a heartbeat clears the tried list for a re-arm).
fn unarm_to_pending(st: &mut St, state: u32, asked: u8, now: Instant) {
    let Some(m) = st.mirror.take() else { return };
    ARMED_CTRL.store(0, Ordering::Relaxed);
    MIRROR_CTRL.store(0, Ordering::Relaxed);
    HER_TI.store(0, Ordering::Relaxed);
    LISTEN_ONLY.store(false, Ordering::Relaxed);
    st.done.retain(|d| *d != (m.show.origin, m.show.seq));
    let mut tried = m.tried;
    tried.push(m.ti);
    let away = expected_spot(&m.show).and_then(|at| Some(rules::dist(own_place()?.0.havok, at)));
    // The script's own talk range (+0x84; negative: WorldTalkMan's default 17 m, PORT item 132 research 2), read inside
    // that script's update.
    let range = peek::<f32>(m.ti + TI_TALK_RANGE);
    let range = if range.is_finite() && range >= 0.0 { format!("{range:.1} m") } else { "default".to_string() };
    if crate::door_watch::take_line(&REARM_LINES, REARM_LINE_MAX, "melina_mirror: re-arm lines") {
        log::info!(
            "melina_mirror: script {:#x} at {} m (her spot from this player; talk range {range}) not created in 2 s (controller state {state}, spawn asked {asked}) - trying the next script with key (ESD {}, block {:#x}); SHOW kept pending for a heartbeat re-arm",
            m.ti,
            away.map_or_else(|| "?".to_string(), |d| format!("{d:.1}")),
            m.show.esd,
            m.show.block
        );
    }
    if st.pending.len() < 8 {
        st.pending.push(Pending {
            show: m.show,
            first: now,
            last_beat: m.last_beat,
            logged: Vec::new(),
            seen: true,
            tried,
            range_logged: false,
        });
    }
}

/// Where the sender's spot is in this game (the block bridge, else the sender as drawn here), if it can be told.
fn expected_spot(show: &Show) -> Option<[f32; 3]> {
    let spot = show.spot?;
    let own = own_place().map(|(o, _)| o);
    let (at, _, via) = rules::place_here(own, Some(spot), show.pos, sender_pos(show.steam), [0.0; 4], [0.0; 4]);
    (via != Via::Own).then_some([at[0], at[1], at[2]])
}

/// The drift line (spec 2026-12-08/08): her spot here against the sender's spot, 2 s after her creation and after each
/// heartbeat that carried a spot (at most [`rules::DRIFT_LINES`] per mirror): whether her talk ESD turns her toward
/// the talker on the sender's game.
fn drift_check(m: &mut Mirror, ctrl: usize, now: Instant) {
    let created_for = m.created.map(|(_, at)| now.saturating_duration_since(at));
    if !rules::drift_due(created_for, m.drift_first, m.beat_waiting, m.drift_lines) || !crate::solo_rules::live_melina_spot() {
        return;
    }
    m.drift_first = true;
    m.beat_waiting = false;
    m.drift_lines += 1;
    let Some(spot) = m.show.spot else { return };
    let Some((her, yaw)) = her_spot(ctrl) else { return };
    let Some(want) = expected_spot(&m.show) else {
        if crate::door_watch::take_line(&DRIFT_LINES, DRIFT_LINE_MAX, "melina_mirror: drift lines") {
            log::info!("melina_mirror: her spot here {} yaw {:.1} deg; {}'s spot cannot be bridged here", fmt3(her), yaw.to_degrees(), m.show.name);
        }
        return;
    };
    if crate::door_watch::take_line(&DRIFT_LINES, DRIFT_LINE_MAX, "melina_mirror: drift lines") {
        log::info!(
            "melina_mirror: her spot here vs {}'s live spot: {:.2} m, {:.1} deg",
            m.show.name,
            rules::dist(her, want),
            rules::yaw_diff_deg(yaw, spot.yaw)
        );
    }
    // Spec 2026-12-09/10 decision 3 (probe only): her yaw against the bearing to the sender as drawn here and to this
    // player.
    let to = |target: Option<[f32; 3]>| {
        target.and_then(|t| rules::facing(her, yaw, t)).map_or_else(|| "?".to_string(), |(_, b, o)| format!("{b:.1} deg ({o:+.1} off)"))
    };
    let player = own_place().map(|(o, _)| o.havok);
    let (sender, me) = (to(sender_pos(m.show.steam)), to(player));
    // Spec 2026-12-09b/14: against the yaw that faces this player (+0 off: she faces it; she keeps her placed yaw when
    // this player moves on).
    let facing = player.map_or_else(|| "?".to_string(), |p| format!("{:+.1} off", rules::yaw_diff_deg(yaw, rules::face_here(her, p, yaw))));
    if crate::door_watch::take_line(&DRIFT_LINES, DRIFT_LINE_MAX, "melina_mirror: drift lines") {
        log::info!(
            "melina_mirror: facing here (mirror): her yaw {:.1} deg, toward {} {sender}, toward this player {me}; facing this player {facing}; sender's yaw {:.1} deg",
            rules::wrap_pi(yaw).to_degrees(),
            m.show.name,
            rules::wrap_pi(spot.yaw).to_degrees()
        );
    }
}

/// This game's own command 129 on the mirrored controller (through the hooked entry; the hook lets the own call go).
fn dismiss(ctrl: usize, anim: i32, seconds: f32) {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 || !DISMISS_HOOKED.load(Ordering::Relaxed) {
        return;
    }
    OWN_CALL.store(true, Ordering::Relaxed);
    // SAFETY: command 129 `(controller, animation, seconds)` (byte-checked when its hook went on) on the controller of
    // the script whose update runs now, on that thread; its body only stores three fields in states 2..3.
    unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, i32, f32)>(base + MELINA_DISMISS_OFFSET)(ctrl, anim, seconds) };
    OWN_CALL.store(false, Ordering::Relaxed);
}

fn arm_update(st: &mut St, ti: usize, ctrl: usize, key: (i32, u32), load: u32, now: Instant) {
    let Some(i) = st.pending.iter().position(|p| (p.show.esd, p.show.block) == key) else { return };
    // Spec 2026-12-08/08 decision 4: a script already armed for this SHOW without creating her is skipped (the next
    // script with the same key gets its turn; a heartbeat clears the list).
    if !rules::arm_candidate(&st.pending[i].tried, ti) {
        st.pending[i].seen = true;
        return;
    }
    // Spec 2026-12-09/10 decision 1: a script is armed only with this player within its talk range of her spot (its
    // controller steps only then); out of range the SHOW waits, no script is used up.
    if crate::solo_rules::live_melina_rearm_in_range() {
        let range = rules::talk_range(peek::<f32>(ti + TI_TALK_RANGE));
        let away = away_from(&st.pending[i].show);
        if !rules::may_try(away, range) {
            let p = &mut st.pending[i];
            p.seen = true;
            if !p.range_logged {
                p.range_logged = true;
                range_line(&format!(
                    "melina_mirror: waiting: this player {} m > talk range {range:.1} m ({} has Melina; script {ti:#x} not armed yet)",
                    away.map_or_else(|| "?".to_string(), |d| format!("{d:.1}")),
                    p.show.name
                ));
            }
            return;
        }
    }
    let own = st.sent.is_some();
    let seq_seen = st.done.contains(&(st.pending[i].show.origin, st.pending[i].show.seq));
    let (state, spawned, asked) = if ctrl >= 0x10000 {
        (peek::<u32>(ctrl + CTRL_STATE), peek::<usize>(ctrl + CTRL_SPAWNED), peek::<u8>(ctrl + CTRL_SPAWN_ASKED))
    } else {
        (u32::MAX, 0, 0)
    };
    let idle = ctrl >= 0x10000 && rules::controller_idle(state, spawned, asked);
    let decision = if !SPAWN_HOOKED.load(Ordering::Relaxed) { Arm::NotShown("switch off") } else { rules::arm(ready_now(), idle, own, seq_seen) };
    let p = &mut st.pending[i];
    p.seen = true;
    let show = p.show.clone();
    match decision {
        Arm::NotShown("already armed for this sequence") => {}
        Arm::NotShown(why) => {
            if !p.logged.contains(&why) {
                p.logged.push(why);
                let busy = if why == "controller busy" { format!(" {state}") } else { String::new() };
                line(&format!(
                    "melina_mirror: {} has Melina (ESD {} block {:#x}) - not shown: {why}{busy}",
                    show.name, show.esd, show.block
                ));
            }
        }
        Arm::Arm => {
            let base = BASE.load(Ordering::Relaxed);
            if base == 0 {
                return;
            }
            let a = show.args;
            ARMED_CTRL.store(ctrl, Ordering::Relaxed);
            SENDER_STEAM.store(show.steam, Ordering::Relaxed);
            if let Ok(mut info) = PLACE_INFO.try_lock() {
                *info = Some(PlaceInfo { who: show.name.clone(), pos: show.pos, spot: show.spot });
            }
            type Spawn = extern "win64" fn(usize, i32, i32, i32, i32, i32, u8, f32, f32);
            OWN_CALL.store(true, Ordering::Relaxed);
            // SAFETY: the game's own command 128 (byte-checked when its hook went on) on the idle controller of the
            // script whose update runs now, on that thread, with the sender's eight arguments: it stores them and sets
            // the spawn request; the original update then runs the game's own Create.
            unsafe {
                std::mem::transmute::<usize, Spawn>(base + MELINA_SPAWN_OFFSET)(
                    ctrl,
                    a[0] as i32,
                    a[1] as i32,
                    a[2] as i32,
                    a[3] as i32,
                    a[4] as i32,
                    a[5] as u8,
                    f32::from_bits(a[6]),
                    f32::from_bits(a[7]),
                )
            };
            OWN_CALL.store(false, Ordering::Relaxed);
            let taken = peek::<u8>(ctrl + CTRL_SPAWN_ASKED) != 0;
            let tried = st.pending.remove(i).tried;
            st.done.push((show.origin, show.seq));
            if !taken {
                ARMED_CTRL.store(0, Ordering::Relaxed);
                line(&format!("melina_mirror: {} has Melina (ESD {} block {:#x}) - not shown: controller busy {state}", show.name, show.esd, show.block));
                return;
            }
            let text = format!(
                "melina_mirror: {} has Melina (ESD {} block {:#x}) - armed this game's controller (state None){}",
                show.name,
                show.esd,
                show.block,
                if tried.is_empty() { String::new() } else { format!(" of script {ti:#x}, {} tried before", tried.len()) }
            );
            if tried.is_empty() {
                line(&text);
            } else if crate::door_watch::take_line(&REARM_LINES, REARM_LINE_MAX, "melina_mirror: re-arm lines") {
                log::info!("{text}");
            }
            MIRROR_CTRL.store(ctrl, Ordering::Relaxed);
            REFUSED_LOGGED.store(false, Ordering::Relaxed);
            st.mirror = Some(Mirror {
                show,
                ctrl,
                ti,
                load,
                armed_at: now,
                frames: 0,
                created: None,
                her_script: None,
                created_logged: false,
                last_beat: now,
                last_update: now,
                hide: None,
                hide_at: None,
                called: false,
                tried,
                beat_waiting: false,
                drift_lines: 0,
                drift_first: false,
                in_range_frames: 0,
                range_logged: false,
                anim: None,
                gest: MirrorGest::default(),
            });
        }
    }
}

/// From talk_sync's command 128 hook (inside the running script's update): the sender's SHOW, or the handover.
/// `is_script_ctrl`: rcx is the running script's instance's controller; `state`: the controller's state.
pub(crate) fn on_128(rcx: usize, is_script_ctrl: bool, state: u32, script: usize, ti: usize, key: (i32, u32), args: [u32; 8]) {
    if OWN_CALL.load(Ordering::Relaxed) || !crate::solo_rules::live_melina_mirror() {
        return;
    }
    if !rules::mirrored_npc(args[1]) {
        if crate::door_watch::take_line(&NOT_MIRRORED_LINES, NOT_MIRRORED_MAX, "melina_mirror: not mirrored lines") {
            log::info!("melina_mirror: not mirrored: NpcParam {}", args[1] as i32);
        }
        return;
    }
    // Another script's controller: nothing. The handover (decision 5) holds in any state (review fix: a mirrored Melina
    // stands in state 2 or 3, where the game ignores this 128, and this game's own talk with her must not stay
    // listen-only); without a mirror only a 128 in state None spawns her.
    let mirrored = is_script_ctrl && MIRROR_CTRL.load(Ordering::Relaxed) == rcx;
    let step = rules::own_128(is_script_ctrl, state, mirrored);
    if step == Own128::Ignore {
        return;
    }
    invitation_probe("a grace talk's command 128");
    let Ok(mut guard) = ST.try_lock() else { return };
    let st = guard.get_or_insert_with(St::default);
    // Second review (2026-12-12): a new own 128 on a dismissed controller is a new talk; the 5 s removal is off for it.
    if st.own_dismissed.as_ref().is_some_and(|d| d.ctrl == rcx) {
        st.own_dismissed = None;
    }
    if step == Own128::HandOver {
        line(&format!("melina_mirror: own 128 while mirrored (state {state}) - handed over"));
        forget_mirror(st);
    }
    if lobby().is_none() {
        drop_sent(st);
        busy_now(st);
        return;
    }
    st.seq = st.seq.wrapping_add(1);
    let now = Instant::now();
    let show = Show {
        name: crate::flag_sync::own_name(),
        origin: token(),
        steam: crate::steam::self_steam_id().unwrap_or(0),
        seq: st.seq,
        esd: key.0,
        block: key.1,
        args,
        pos: own_spot().unwrap_or([0.0; 3]),
        spot: None,
    };
    // Spec 2026-12-08/08: with `melina_spot` the first SHOW waits (at most 1 s) for the spot the placement records;
    // off (or no placement hook): sent now without one, as build 24.
    let wait_spot = crate::solo_rules::live_melina_spot() && PLACE_HOOKED.load(Ordering::Relaxed);
    if wait_spot {
        if let Ok(mut g) = SPOT.try_lock() {
            *g = None;
        }
        SENT_CTRL.store(rcx, Ordering::Relaxed);
    } else {
        SENT_CTRL.store(0, Ordering::Relaxed);
        crate::progress::report(KIND_MELINA_SHOW, show.seq, show.encode());
    }
    let shown: Vec<String> = args.iter().enumerate().map(|(i, a)| if i >= 6 { format!("{:.3}", f32::from_bits(*a)) } else { (*a as i32).to_string() }).collect();
    line(&format!(
        "melina_mirror: Melina shown here by talk script {script:#x} (ESD {} block {:#x}) args [{}] - {}",
        key.0,
        key.1,
        shown.join(", "),
        if wait_spot { "the SHOW waits for her spot" } else { "told the other players" }
    ));
    st.sent = Some(Sent {
        show,
        ctrl: rcx,
        ti,
        load: crate::world_load::seq(),
        at: now,
        // Handed over standing (state 2 or 3): she is already there; her later 129 sends the HIDE.
        created: state != 0,
        frames: 0,
        last_sent: now,
        last_update: now,
        told: !wait_spot,
        live: None,
        anim: None,
        facing_at: None,
        gest: SentGest::default(),
    });
    busy_now(st);
}

/// From talk_sync's command 129 hook: true skips the game's own command (this game's own 129 on the mirrored
/// controller); the sender's 129 sends HIDE.
pub(crate) fn on_129(rcx: usize, state: u32, anim: i32, seconds: f32) -> bool {
    if OWN_CALL.load(Ordering::Relaxed) || !crate::solo_rules::live_melina_mirror() {
        return false;
    }
    if rules::skip_own_129(MIRROR_CTRL.load(Ordering::Relaxed) == rcx) {
        if crate::door_watch::take_line(&SKIP_LINES, SKIP_LINE_MAX, "melina_mirror: dismiss skip lines") {
            log::info!("melina_mirror: own grace talk's dismiss skipped (mirror stands)");
        }
        return true;
    }
    if !(2..=3).contains(&state) {
        return false;
    }
    let Ok(mut guard) = ST.try_lock() else { return false };
    let Some(st) = guard.as_mut() else { return false };
    if st.sent.as_ref().is_some_and(|s| s.ctrl == rcx) {
        let t = st.sent.as_ref().map_or(0.0, |s| s.at.elapsed().as_secs_f32());
        // docs/plans/2026-12-11/05: her controller is watched until it is idle again (removed if it is not, in 5 s).
        if crate::solo_rules::live_melina_full_remove()
            && let Some(s) = st.sent.as_ref()
        {
            st.own_dismissed = Some(Dismissed {
                ctrl: s.ctrl,
                ti: s.ti,
                load: s.load,
                at: Instant::now(),
                last_update: s.last_update,
                what: "this game's own dismissed Melina",
            });
        }
        send_hide(st, anim, seconds, &format!("her 129 after {t:.0} s"));
        busy_now(st);
    }
    false
}

/// From solo_rules' talk question hook: a talk start (env 56) on the mirrored Melina's own talk instance is refused.
pub(crate) fn refuse_talk_start(ti: usize) -> bool {
    let her = HER_TI.load(Ordering::Relaxed);
    let refuse = crate::solo_rules::live_melina_mirror() && rules::refuse_talk_start((her != 0).then_some(her), ti);
    if refuse && !REFUSED_LOGGED.swap(true, Ordering::Relaxed) {
        line("melina_mirror: talk start on the mirror refused");
    }
    refuse
}

/// Whether a talk script's lines are listen-only here (her own talk script while she is a mirror).
pub(crate) fn listen_only(key: (i32, u32)) -> bool {
    LISTEN_ONLY.load(Ordering::Relaxed) && crate::solo_rules::live_melina_mirror() && !rules::report_line(key.0, key.1, true)
}

/// Where a relayed Melina line may start (spec 2026-12-09/09 decision 4, talk_sync's update): her mirror's own talk
/// instance once seen, and whether her mirror is coming.
pub(crate) fn talk_target() -> (Option<usize>, bool) {
    let her = HER_TI.load(Ordering::Relaxed);
    let her = (her != 0 && LISTEN_ONLY.load(Ordering::Relaxed)).then_some(her);
    (her, COMING.load(Ordering::Relaxed))
}

/// The grace talk instance that has Melina now (0: none), for the talk start probe.
pub(crate) fn grace_ti() -> usize {
    GRACE_TI.load(Ordering::Relaxed)
}

/// From flag_sync's receiver (game thread): a SHOW or HIDE from another game.
pub(crate) fn on_progress(kind: u8, from: u64, who: &str) {
    if let Ok(mut inbox) = INBOX.lock()
        && inbox.len() < 64
    {
        inbox.push((kind, from, who.to_string()));
        BUSY.store(true, Ordering::Relaxed);
    }
}

/// Per frame on the game thread: received messages, relays, heartbeats, stale mirrors and loads.
pub fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(frame));
}

fn frame() {
    let msgs = INBOX.try_lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
    if msgs.is_empty() && !BUSY.load(Ordering::Relaxed) {
        return;
    }
    let now = Instant::now();
    let Ok(mut guard) = ST.try_lock() else { return };
    let st = guard.get_or_insert_with(St::default);
    let lobby = lobby();
    for (kind, from, who) in msgs {
        receive(st, kind, from, &who, lobby, now);
    }
    let load = crate::world_load::seq();
    if st.load != load {
        st.load = load;
        if let Some(m) = st.mirror.as_ref()
            && m.load != load
        {
            line("melina_mirror: hidden (a load: the game deletes her)");
            forget_mirror(st);
        }
        if st.sent.as_ref().is_some_and(|s| s.load != load) {
            send_hide(st, rules::DISMISS_ANIM, rules::DISMISS_SECONDS, "a load");
        }
    }
    if lobby.is_none() {
        // docs/plans/2026-12-11/05: this game's own Melina standing at the session's end is kept for the in-place
        // switch's Remove (build 27: the guest's stood through the switch home).
        if crate::solo_rules::live_melina_full_remove()
            && let Some(s) = st.sent.as_ref()
            && s.created
        {
            st.own_left = Some(Leftover { ctrl: s.ctrl, ti: s.ti, load: s.load, last_update: s.last_update });
        }
        drop_sent(st);
        st.pending.clear();
        // The session's end: a mirror is hidden below through the game's own 129 from her script's next update (where
        // her instance is known to be alive; review fix: no Remove from this tick, whose only liveness proof would be
        // an update in the last 0.5 s while the world may be going down). instant_leave's in-place switch still runs
        // the Remove step itself, in-world, before it switches.
    }
    // Sender: heartbeat, or HIDE once her talk script stopped updating here.
    if let Some(s) = st.sent.as_mut() {
        if now.saturating_duration_since(s.last_update) >= SCRIPT_GONE {
            send_hide(st, rules::DISMISS_ANIM, rules::DISMISS_SECONDS, "her talk script stopped updating here");
        } else if s.told && rules::heartbeat_due(s.created, s.last_sent, now) {
            s.last_sent = now;
            // Spec 2026-12-08/08: her live spot when read for this beat (else the creation spot), so a receiver armed by
            // a heartbeat gets where she stands now.
            let mut show = s.show.clone();
            if let Some((spot, p, at)) = s.live.take()
                && rules::live_fresh(now.saturating_duration_since(at))
                && crate::solo_rules::live_melina_spot()
            {
                show.spot = Some(spot);
                show.pos = p;
            }
            crate::progress::report(KIND_MELINA_SHOW, show.seq, show.encode());
        }
    }
    // Receiver: a mirror whose sender went quiet or left is hidden from its script's next update.
    if let Some(m) = st.mirror.as_mut()
        && m.hide.is_none()
    {
        let gone = lobby.is_none() || !peer_present(m.show.steam) || !crate::solo_rules::live_melina_mirror();
        if rules::hide_due(m.last_beat, now, false, gone) {
            let why = if gone { "the sender left, the session ended or the switch went off" } else { "no heartbeat for 12 s" };
            m.ask_hide(why.to_string(), rules::DISMISS_ANIM, rules::DISMISS_SECONDS, now);
        }
    }
    // A hide that did not finish (her controller steps only within its script's distance gate: this player walked out
    // of range) is let go, so it never holds the next SHOW back until a load (review fix). Kept as a leftover for an
    // in-place switch's Remove until her controller is idle again.
    let waited_out = st.mirror.as_ref().and_then(|m| {
        let (why, _, seconds) = m.hide.as_ref()?;
        rules::hide_waited_out(now.saturating_duration_since(m.hide_at?), *seconds).then(|| (why.clone(), m.called, m.ctrl, m.ti, m.load, m.last_update))
    });
    if let Some((why, called, ctrl, ti, load, last_update)) = waited_out {
        let left = if called { "her dismiss waits for this player to come back in range" } else { "left for the load to delete" };
        line(&format!("melina_mirror: hidden ({why}) - out of range: {left}"));
        forget_mirror(st);
        st.leftover = Some(Leftover { ctrl, ti, load, last_update });
    }
    if st.leftover.as_ref().is_some_and(|l| l.load != load) {
        st.leftover = None;
    }
    if st.own_left.as_ref().is_some_and(|l| l.load != load) {
        st.own_left = None;
    }
    if st.own_dismissed.as_ref().is_some_and(|d| d.load != load) {
        st.own_dismissed = None;
    }
    st.pending.retain(|p| now.saturating_duration_since(p.last_beat) < rules::STALE);
    let why = rules::unseen_reason(st.mirror.as_ref().map(|m| m.hide.is_some()));
    let blocked = st.mirror.is_some();
    for p in st.pending.iter_mut() {
        // Without a mirror, a SHOW whose script was seen already has its own reason logged by the arm.
        if (blocked || !p.seen) && now.saturating_duration_since(p.first) >= rules::UNSEEN_AFTER && !p.logged.contains(&why) {
            p.logged.push(why);
            line(&format!("melina_mirror: {} has Melina (ESD {} block {:#x}) - not shown: {why}", p.show.name, p.show.esd, p.show.block));
        }
    }
    st.relayed.retain(|r| now.saturating_duration_since(r.3) < RELAY_AGAIN);
    busy_now(st);
}

fn receive(st: &mut St, kind: u8, from: u64, who: &str, lobby: Option<LobbyState>, now: Instant) {
    if kind == KIND_MELINA_ANIM {
        receive_anim(st, from, who, lobby, now);
        return;
    }
    let (origin, seq) = match kind {
        KIND_MELINA_SHOW => match Show::decode(who) {
            Some(s) => (s.origin, s.seq),
            None => return,
        },
        _ => match Hide::decode(who) {
            Some(h) => (h.origin, h.seq),
            None => return,
        },
    };
    if origin == token() {
        return;
    }
    // The host passes a guest's message on to the other guests (each message once).
    let host = lobby == Some(LobbyState::Host);
    let already = st.relayed.iter().any(|r| (r.0, r.1, r.2) == (kind, origin, seq));
    if rules::relay(host, from != 0, already) {
        st.relayed.push((kind, origin, seq, now));
        crate::progress::report(kind, seq, who.to_string());
    }
    if kind == KIND_MELINA_SHOW {
        let Some(show) = Show::decode(who) else { return };
        if let Some(m) = st.mirror.as_mut() {
            if (m.show.origin, m.show.seq) == (origin, seq) {
                m.last_beat = now;
                // Spec 2026-12-08/08: the heartbeat's live spot, for the drift line.
                if show.spot.is_some() {
                    m.beat_waiting = true;
                    m.show.spot = show.spot;
                    m.show.pos = show.pos;
                }
                return;
            }
            if m.show.origin == origin {
                m.ask_hide("a new sequence from the same player".to_string(), rules::DISMISS_ANIM, rules::DISMISS_SECONDS, now);
            }
        }
        if st.done.contains(&(origin, seq)) {
            return;
        }
        if let Some(p) = st.pending.iter_mut().find(|p| (p.show.origin, p.show.seq) == (origin, seq)) {
            p.last_beat = now;
            // Spec 2026-12-08/08: the heartbeat's live spot, and a re-arm of the scripts already tried.
            if show.spot.is_some() {
                p.show = show;
            }
            if crate::solo_rules::live_melina_rearm() {
                p.tried.clear();
            }
            return;
        }
        st.pending.retain(|p| p.show.origin != origin);
        if st.pending.len() < 8 {
            st.pending.push(Pending { show, first: now, last_beat: now, logged: Vec::new(), seen: false, tried: Vec::new(), range_logged: false });
        }
        return;
    }
    let Some(h) = Hide::decode(who) else { return };
    st.pending.retain(|p| (p.show.origin, p.show.seq) != (origin, seq));
    if let Some(m) = st.mirror.as_mut()
        && rules::hide_matches(Some((m.show.origin, m.show.seq)), (origin, seq))
    {
        m.ask_hide(format!("{}: {}", h.name, h.why), h.anim, h.seconds, now);
    }
}

/// Spec 2026-12-09b/13: one animation change from another game: relayed by the host (each once), queued on the mirror
/// of its SHOW (created, no hide asked), else dropped.
fn receive_anim(st: &mut St, from: u64, who: &str, lobby: Option<LobbyState>, now: Instant) {
    let Some(a) = AnimMsg::decode(who) else { return };
    if a.origin == token() {
        return;
    }
    let host = lobby == Some(LobbyState::Host);
    let already = st.relayed.iter().any(|r| (r.0, r.1, r.2) == (KIND_MELINA_ANIM, a.origin, a.n));
    if rules::relay(host, from != 0, already) {
        st.relayed.push((KIND_MELINA_ANIM, a.origin, a.n, now));
        crate::progress::report(KIND_MELINA_ANIM, a.n, who.to_string());
    }
    if !crate::solo_rules::live_melina_anim_mirror() {
        return;
    }
    match st.mirror.as_mut() {
        Some(m) if (m.show.origin, m.show.seq) == (a.origin, a.seq) && m.created.is_some() && m.hide.is_none() => {
            if m.gest.queue.len() >= 8 {
                let (old, _) = m.gest.queue.remove(0);
                play_line(&format!("melina_mirror: {} dropped (late: the queue was full)", old.id));
            }
            m.gest.queue.push((a, now));
        }
        _ => play_line(&format!("melina_mirror: {} dropped ({})", a.id, AnimDrop::NoMirror.word())),
    }
}

/// Before an in-place switch (instant_leave, in-world, on the game thread): the mirror's (or a let-go mirror's)
/// character goes through the controller's own Remove step, only when its talk script updated in the last 0.5 s of this
/// load; an armed controller that has not created her yet has its spawn request taken back instead.
pub(crate) fn remove_before_switch() {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Ok(mut guard) = ST.lock() else { return };
        let Some(st) = guard.as_mut() else { return };
        // The mirror, else a let-go one whose character may still stand.
        let found = st.mirror.as_ref().map(|m| (m.ctrl, m.ti, m.load, m.last_update)).or(st.leftover.as_ref().map(|l| (l.ctrl, l.ti, l.load, l.last_update)));
        // docs/plans/2026-12-11/05: this game's own Melina that stood at the session's end goes too. Second review
        // (2026-12-12): else one still being sent (the switch can come before frame() saw the session end), else one
        // dismissed less than 5 s ago (not yet removed). teardown_one's Remove step still needs her created and fresh.
        let own = st
            .own_left
            .take()
            .map(|l| (l.ctrl, l.ti, l.load, l.last_update))
            .or_else(|| st.sent.as_ref().filter(|s| s.created).map(|s| (s.ctrl, s.ti, s.load, s.last_update)))
            .or_else(|| st.own_dismissed.as_ref().map(|d| (d.ctrl, d.ti, d.load, d.last_update)))
            .filter(|_| rules::switch_removes_own(crate::solo_rules::live_melina_full_remove(), true));
        st.own_dismissed = None;
        if found.is_some() {
            forget_mirror(st);
            st.leftover = None;
        }
        busy_now(st);
        drop(guard);
        if let Some((ctrl, ti, load, last_update)) = found {
            teardown_one(ctrl, ti, load, last_update, "");
        }
        if let Some((ctrl, ti, load, last_update)) = own {
            teardown_one(ctrl, ti, load, last_update, "this game's own Melina ");
        }
    }));
}

/// One controller's Remove before the in-place switch (its talk script updated within the last 0.5 s of this load).
fn teardown_one(ctrl: usize, ti: usize, load: u32, last_update: Instant, what: &str) {
    let decision = rules::teardown(true, load == crate::world_load::seq(), last_update.elapsed());
    let base = BASE.load(Ordering::Relaxed);
    match decision {
        Teardown::Remove
            if base != 0 && code_reads(base + TALK_CHR_REMOVE_OFFSET, &TALK_CHR_REMOVE_PROLOGUE) && peek::<usize>(ti + TI_CONTROLLER) == ctrl =>
        {
            let (state, spawned, asked) = (peek::<u32>(ctrl + CTRL_STATE), peek::<usize>(ctrl + CTRL_SPAWNED), peek::<u8>(ctrl + CTRL_SPAWN_ASKED));
            match rules::remove_step(state, spawned != 0, asked != 0) {
                RemoveStep::Remove => {
                    // SAFETY: the controller's own byte-checked Remove step `(controller)`, on the game thread, on
                    // the controller of a talk script that updated within the last 0.5 s of this load (alive until a
                    // load).
                    unsafe { std::mem::transmute::<usize, extern "win64" fn(usize)>(base + TALK_CHR_REMOVE_OFFSET)(ctrl) };
                    line(&format!("melina_mirror: {what}removed before the in-place switch"));
                }
                RemoveStep::TakeBack => {
                    // SAFETY: the same live controller's own spawn request byte (command 128 sets it; the Remove
                    // step never clears it): armed, not created, taken back so it never creates her later.
                    unsafe { ((ctrl + CTRL_SPAWN_ASKED) as *mut u8).write_volatile(0) };
                    line(&format!("melina_mirror: {what}spawn request taken back before the in-place switch (armed, not created)"));
                }
                RemoveStep::Nothing => line(&format!("melina_mirror: {what}nothing to remove before the in-place switch")),
            }
        }
        Teardown::Nothing => {}
        _ => line(&format!("melina_mirror: {what}not touched (stale)")),
    }
}

/// From flag_sync's setter (probe, spec 2026-12-07c/07 research 4): a Talk flag set while the mirrored Melina's own talk
/// script is the one updating here (listen-only should leave this game's flags alone; this line would show otherwise).
pub(crate) fn note_her_flag(id: u32, on: bool) {
    if !LISTEN_ONLY.load(Ordering::Relaxed) || crate::talk_sync::running_key() != (rules::MELINA_TALK_ESD, rules::MELINA_TALK_BLOCK) {
        return;
    }
    if crate::door_watch::take_line(&HER_FLAG_LINES, HER_FLAG_LINE_MAX, "melina_mirror: her talk script's flag lines") {
        log::info!("melina_mirror: flag {id} {} set by her talk script here (listen-only probe)", if on { "on" } else { "off" });
    }
}

/// From talk_sync's update hook: a Roundtable invitation line (base talk 10010500 / 10010600), once per talk.
pub(crate) fn invitation_line(ti: usize, base: i32) {
    let load = crate::world_load::seq();
    if INVITE_TI.load(Ordering::Relaxed) == ti && INVITE_BASE.load(Ordering::Relaxed) == base && INVITE_LOAD.load(Ordering::Relaxed) == load {
        return;
    }
    INVITE_TI.store(ti, Ordering::Relaxed);
    INVITE_BASE.store(base, Ordering::Relaxed);
    INVITE_LOAD.store(load, Ordering::Relaxed);
    invitation_probe(&format!("talk {base}"));
}

/// The Roundtable invitation probe (spec 2026-12-07c/07 decision 11, log only): who, the world, and the trip flags as
/// this game's view and its own save read them.
fn invitation_probe(what: &str) {
    if !crate::door_watch::cap_open(&INVITE_LINES, INVITE_LINE_MAX) {
        return;
    }
    let lobby = crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state);
    let world = crate::flag_sync::world_type_now();
    let ids = [104u32, 105, 945, 11_109_786, 10_009_655];
    let word = |v: Option<bool>| match v {
        Some(true) => "1",
        Some(false) => "0",
        None => "?",
    };
    let view: Vec<&str> = ids.iter().map(|id| word(crate::flag_sync::read_flag(*id))).collect();
    let own: Vec<&str> = ids.iter().map(|id| word(crate::flag_sync::home_value(*id))).collect();
    let side = if world == 0 { "host" } else { "guest" };
    if crate::door_watch::take_line(&INVITE_LINES, INVITE_LINE_MAX, "roundtable: invitation lines") {
        log::info!(
            "roundtable: invitation on {side} world {world} lobby {lobby:?} ({what}) - view 104/105/945/11109786/10009655 = {}; own save = {}",
            view.join("/"),
            own.join("/")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The new progress kinds are free and keep to the spec's numbers (48-50 combat, 51 spec 05).
    #[test]
    fn the_kinds_are_52_and_53() {
        assert_eq!((KIND_MELINA_SHOW, KIND_MELINA_HIDE), (52, 53));
        let taken = [
            crate::talk_sync::KIND_LINE,
            crate::talk_sync::KIND_END,
            crate::travel::KIND_TRAVEL,
            crate::travel::KIND_TRAVEL_START,
        ];
        assert!(!taken.contains(&KIND_MELINA_SHOW) && !taken.contains(&KIND_MELINA_HIDE));
    }

    /// docs/plans/2026-12-09b/13: kind 75 is free (the batch's other new kinds: 70-74, 76-78); the request's guard is its
    /// first four whole instructions (up to its relative call); the owner the request writes through is the SDK's.
    #[test]
    fn the_animation_kind_and_guard() {
        assert_eq!(KIND_MELINA_ANIM, 75);
        let taken = [
            KIND_MELINA_SHOW,
            KIND_MELINA_HIDE,
            crate::solo_rules::KIND_REST_STORY,
            crate::solo_rules::KIND_REST_STORY_ANSWER,
            crate::boss_start::KIND_DISTANCE_START,
            unseamless_core::npc_signs::KIND_SIGN_AVAILABLE,
            unseamless_core::npc_signs::KIND_REGION_IN,
            crate::cutscene_watch::KIND_SCENE_BUSY,
            crate::spirit_share::KIND_SPIRIT_RECORD,
            // docs/plans/2026-12-11/04 (kind 79).
            crate::boss_intro::KIND_REST_STORY_SCENE,
            // docs/plans/2026-12-11/01 revised (kind 80).
            crate::reset_drop::KIND_RESET_SKIPPED,
        ];
        assert!(!taken.contains(&KIND_MELINA_ANIM));
        assert_eq!(EVENT_ANIM_PROLOGUE.len(), 16);
        assert_eq!(std::mem::offset_of!(CSChrEventModule, owner), 8);
        assert_eq!(std::mem::offset_of!(CSChrEventModule, request_animation_id), 0x18);
    }

    /// Same spec: a received change is queued only on the mirror of its SHOW; another sequence, or no mirror, drops it.
    #[test]
    fn an_animation_reaches_only_its_mirror() {
        let now = Instant::now();
        let show = Show {
            name: "p".to_string(),
            origin: 0x55,
            steam: 0,
            seq: 4,
            esd: 1000,
            block: 0x0A00_0000,
            args: [2180, 21_800_000, 1, 3000, 20000, 1, 2.0f32.to_bits(), 1.047f32.to_bits()],
            pos: [0.0; 3],
            spot: None,
        };
        let msg = |seq: u32, n: u32| AnimMsg { origin: 0x55, seq, n, id: 20_004, talk: 10_001_300, line: 0, ms: 250, clock: 0, shared: false };
        let mut st = St::default();
        receive(&mut st, KIND_MELINA_ANIM, 5, &msg(4, 1).encode(), Some(LobbyState::Client), now);
        assert!(st.mirror.is_none());
        st.mirror = Some(Mirror {
            show,
            ctrl: 0x7FF0_0000,
            ti: 0x7FF1_0000,
            load: 1,
            armed_at: now,
            frames: 0,
            created: Some((1, now)),
            her_script: None,
            created_logged: true,
            last_beat: now,
            last_update: now,
            hide: None,
            hide_at: None,
            called: false,
            tried: Vec::new(),
            beat_waiting: false,
            drift_lines: 0,
            drift_first: false,
            in_range_frames: 0,
            range_logged: false,
            anim: None,
            gest: MirrorGest::default(),
        });
        receive(&mut st, KIND_MELINA_ANIM, 5, &msg(3, 2).encode(), Some(LobbyState::Client), now);
        receive(&mut st, KIND_MELINA_ANIM, 5, &msg(4, 3).encode(), Some(LobbyState::Client), now);
        let m = st.mirror.as_ref().unwrap();
        assert_eq!(m.gest.queue.len(), 1);
        assert_eq!(m.gest.queue[0].0.n, 3);
        // The host relays a guest's change once.
        let mut host = St::default();
        receive(&mut host, KIND_MELINA_ANIM, 5, &msg(4, 9).encode(), Some(LobbyState::Host), now);
        receive(&mut host, KIND_MELINA_ANIM, 5, &msg(4, 9).encode(), Some(LobbyState::Host), now);
        assert_eq!(host.relayed.iter().filter(|r| r.0 == KIND_MELINA_ANIM).count(), 1);
    }

    /// The placement's guard covers the 14 bytes the hook moves; the two getters are the same shape.
    #[test]
    fn the_guards_cover_what_the_hooks_move() {
        assert!(MELINA_PLACE_PROLOGUE.len() >= 14);
        assert_eq!(CHR_POS_GETTER_PROLOGUE, CHR_ROT_GETTER_PROLOGUE);
        assert_eq!(TALK_CHR_REMOVE_PROLOGUE.len(), 17);
        // The block-local transform's guard: its first five whole instructions (called, not hooked).
        assert_eq!(BLOCK_LOCAL_PROLOGUE.len(), 12);
    }

    /// Review fix: a sent Melina dropped without a HIDE (the session ended while her first SHOW waited for its spot)
    /// leaves no controller for the placement, so a later placement on that controller is never taken for a sender's.
    #[test]
    fn a_dropped_sent_leaves_no_sender_controller() {
        let now = Instant::now();
        let show = Show {
            name: "p".to_string(),
            origin: token(),
            steam: 0,
            seq: 1,
            esd: 1000,
            block: 0x0A00_0000,
            args: [2180, 21_800_000, 1, 3000, 20000, 1, 2.0f32.to_bits(), 1.047f32.to_bits()],
            pos: [0.0; 3],
            spot: None,
        };
        let ctrl = 0x7FF2_0000;
        let sent = Sent {
            show,
            ctrl,
            ti: 0x7FF3_0000,
            load: 1,
            at: now,
            created: false,
            frames: 0,
            last_sent: now,
            last_update: now,
            told: false,
            live: None,
            anim: None,
            facing_at: None,
            gest: SentGest::default(),
        };
        let mut st = St { sent: Some(sent), ..St::default() };
        SENT_CTRL.store(ctrl, Ordering::Relaxed);
        drop_sent(&mut st);
        assert!(st.sent.is_none());
        assert_eq!(SENT_CTRL.load(Ordering::Relaxed), 0);
        assert!(SPOT.lock().map(|g| g.is_none()).unwrap_or(false));
    }

    /// A SHOW of this game's own token (relayed back by the host) is ignored; a guest's SHOW on the host is relayed
    /// once and kept pending; its heartbeat refreshes the pending SHOW; a HIDE drops it.
    #[test]
    fn a_show_is_kept_relayed_once_and_hidden() {
        let now = Instant::now();
        let mut st = St::default();
        let show = Show {
            name: "p".to_string(),
            origin: token() ^ 2,
            steam: 0,
            seq: 1,
            esd: 1000,
            block: 0x0A00_0000,
            args: [2180, 21_800_000, 1, 3000, 20000, 1, 2.0f32.to_bits(), 1.047f32.to_bits()],
            pos: [0.0; 3],
            spot: None,
        };
        let own = Show { origin: token(), ..show.clone() };
        receive(&mut st, KIND_MELINA_SHOW, 5, &own.encode(), Some(LobbyState::Client), now);
        assert!(st.pending.is_empty());
        receive(&mut st, KIND_MELINA_SHOW, 5, &show.encode(), Some(LobbyState::Client), now);
        assert_eq!(st.pending.len(), 1);
        assert!(st.relayed.is_empty(), "a guest never relays");
        receive(&mut st, KIND_MELINA_SHOW, 5, &show.encode(), Some(LobbyState::Client), now + Duration::from_secs(5));
        assert_eq!(st.pending.len(), 1);
        assert_eq!(st.pending[0].last_beat, now + Duration::from_secs(5));
        let hide = Hide { name: "p".to_string(), origin: show.origin, seq: 1, anim: 20010, seconds: 1.4, why: "x".to_string() };
        receive(&mut st, KIND_MELINA_HIDE, 5, &hide.encode(), Some(LobbyState::Client), now);
        assert!(st.pending.is_empty());
        // Already armed (or handed over) for this sequence: a heartbeat brings nothing back.
        st.done.push((show.origin, 1));
        receive(&mut st, KIND_MELINA_SHOW, 5, &show.encode(), Some(LobbyState::Client), now);
        assert!(st.pending.is_empty());
    }

    /// Review fix: a new sequence from the mirrored player asks the old mirror's hide once (with its time, so a hide
    /// left out of range is let go after HIDE_WAIT) and waits as a pending SHOW; a later HIDE of the old sequence does
    /// not move the hide's time; a HIDE for the new one drops only the pending SHOW.
    #[test]
    fn a_new_sequence_hides_the_old_mirror_and_waits() {
        let now = Instant::now();
        let show = Show {
            name: "p".to_string(),
            origin: token() ^ 4,
            steam: 0,
            seq: 1,
            esd: 1000,
            block: 0x0A00_0000,
            args: [2180, 21_800_000, 1, 3000, 20000, 1, 2.0f32.to_bits(), 1.047f32.to_bits()],
            pos: [0.0; 3],
            spot: None,
        };
        let mirror = Some(Mirror {
            show: show.clone(),
            ctrl: 0x7FF0_0000,
            ti: 0x7FF1_0000,
            load: 1,
            armed_at: now,
            frames: 0,
            created: Some((1, now)),
            her_script: None,
            created_logged: true,
            last_beat: now,
            last_update: now,
            hide: None,
            hide_at: None,
            called: false,
            tried: Vec::new(),
            beat_waiting: false,
            drift_lines: 0,
            drift_first: false,
            in_range_frames: 0,
            range_logged: false,
            anim: None,
            gest: MirrorGest::default(),
        });
        let mut st = St { mirror, ..St::default() };
        let next = Show { seq: 2, ..show.clone() };
        let later = now + Duration::from_secs(1);
        receive(&mut st, KIND_MELINA_SHOW, 5, &next.encode(), Some(LobbyState::Client), later);
        let m = st.mirror.as_ref().expect("the old mirror waits for its hide");
        assert_eq!(m.hide.as_ref().map(|h| h.0.as_str()), Some("a new sequence from the same player"));
        assert_eq!(m.hide_at, Some(later));
        assert_eq!(st.pending.len(), 1);
        assert!(!st.pending[0].seen);
        let old_hide = Hide { name: "p".to_string(), origin: show.origin, seq: 1, anim: 20010, seconds: 1.4, why: "x".to_string() };
        receive(&mut st, KIND_MELINA_HIDE, 5, &old_hide.encode(), Some(LobbyState::Client), later + Duration::from_secs(2));
        assert_eq!(st.mirror.as_ref().and_then(|m| m.hide_at), Some(later));
        assert!(rules::hide_waited_out(Duration::from_secs(5), 1.4));
        let new_hide = Hide { seq: 2, ..old_hide };
        receive(&mut st, KIND_MELINA_HIDE, 5, &new_hide.encode(), Some(LobbyState::Client), later);
        assert!(st.pending.is_empty());
        assert!(st.mirror.is_some());
    }
}
