//! A boss intro belongs to whoever walks in (docs/plans/2026-12-08/04-boss-intro-by-the-walker.md, PORT item 146; live
//! switches `intro_by_walker`, `intro_far_none`, reserved `boss_start_distance` and `far_boss_on_guest`). Owner (R1,
//! both ways): the player who walks into a boss controls and skips its first cutscene, a nearby partner watches it, a
//! far partner gets nothing and is never pulled in.
//!
//! Static, 2.7.2.0 (read-only, PORT item 146): the EMEVD bank-2002 handler `0x140573960(rcx = the bank, xmm1, r8 = the
//! event)` plays on the host (lobby 3) and sends 0x68 {event +0x30 (8 bytes), +0x38 key, the cutscene id} through
//! `0x140CA39A0` to every member; on a guest (lobby 6) it marks the event and stores ONE wait, returning 1; the dispatcher
//! advances only when it returns non-zero (al 0: asked again next frame, no timer). The guest's consumer `0x14058A4B0`
//! plays a 0x68 for no running event directly. The skip prompt's check `0x140A9E190(remo, &id)` (one caller, the key
//! guide) fails on a follower by its follower test alone; the skip `0x140A9E5D0(remo, &id)` acts only on the master.
//!
//! This module (every hook byte-checked, every game read guarded, lines capped as boss_start's: 20 a load, 100 a
//! session per kind):
//! - takes over cutscene_watch's two log hooks (one hook per site): the bank-2002 handler as a `Retn` hook (cutscene_watch
//!   keeps its instruction line through [`crate::cutscene_watch::log_event_instruction`]) and the skip as a `Retn` hook
//!   (its line through [`crate::cutscene_watch::log_skip`]);
//! - on the host: the walker of a recognised boss start (boss_start's record of the guest copy that started it, decision
//!   1); a guest walker's warp test answered "another world" ([`another_world`], decision 4: no warp, no pull); at the
//!   intro the near test of decision 2 (the walker as this game draws it is the anchor): near -> the game's own handler
//!   (the host watches, the walker's wait resumes) and the walker controls the skip; far, toward a guest offering
//!   `INTRO_WALKER` -> the host sends the 0x68 itself, holds its start (al 0) until the walker's scene ends, no scene
//!   starts within 5 s, the walker is gone or 180 s, then releases (al 1) and sends 0x66 {id} (decision 4's fallback: the
//!   far fight of decision 7 is reserved); a guest offering nothing -> the game's own handler (a viewer, no warp);
//! - on the host: its recognised boss starts (event, block) of the last seconds go to guests offering `INTRO_WALKER`
//!   (kind 65, on change);
//! - on a guest: a host's 0x68 for a known boss start is dropped (read answered 0) when its event does not run here or
//!   this player is far from the host ([`drop_0x68`], decision 3); its own 2002 step then returns 1 with no wait (the
//!   orphan guard); a guest walker's skip prompt is given when only the follower test failed, its press goes to the host
//!   (kind 63), its scene's phases go to the host (kind 64);
//! - on a guest: a first walk into a boss fog whose block the host has not loaded is refused (decision 7's last resort:
//!   the vanilla phantom fog and "This boss wakes only while the host is in this area", [`refuse_fog`]).
//!
//! A guest's own rest scene (docs/plans/2026-12-28/07-a-guests-rest-plays-its-own-scene.md, PORT item 192, live switch
//! `guest_rest_story`; the rules are `unseamless_core::own_scene`): events 950 and 3041 are told "this is your world" on a
//! guest, so their scene step does not store a wait for a 0x68 nobody sends; it makes the call of the handler's solo branch,
//! `0x140573C60(bank, &played id, time, event, index, args, 1)`, which plays the scene and registers the event's wait for its
//! end ([`own_step`]). The skip prompt and the skip are this player's, as in solo; a 0x68 for the scene it has just seen is
//! dropped. The end is cutscene_watch.rs's.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState, PlayerIns, WorldChrMan};
use fromsoftware_shared::Subclass;
use ilhook::x64::{CallbackOption, HookFlags, Registers};
use unseamless_core::boss_intro::{self as rule, Anchor68, Answer68, HostFar, Notice, Phase, ReleaseWhy, Role, SkipAct, Walker};
use unseamless_core::boss_start::{LineBudget, Take};
use unseamless_core::combat::caps;
use unseamless_core::diagnostics::peer_tag;
use unseamless_core::nearby::{self, Near};
use unseamless_core::own_scene::{self, OwnStart};
use unseamless_core::party_loss as loss;

/// Progress kinds (README "Shared numbers" of the 2026-12-08 batch: 62-66).
pub(crate) const KIND_INTRO_NOTICE: u8 = 62;
pub(crate) const KIND_SCENE_SKIP: u8 = 63;
pub(crate) const KIND_SCENE_PHASE: u8 = 64;
pub(crate) const KIND_BOSS_STARTS: u8 = 65;
/// Decision 7's far fight word: reserved (research 11 stopped the far fight); never sent by build 25, logged if read.
pub(crate) const KIND_FAR_FIGHT: u8 = 66;

/// The EMEVD bank-2002 (cutscene) instruction handler. The hook moves its first 20 bytes (the last instruction a
/// rip-relative load of the session manager, which the hook library relocates).
pub(crate) const CUTSCENE_EVENT_OFFSET: usize = 0x1_4057_3960 - 0x1_4000_0000;
pub(crate) const CUTSCENE_EVENT_PROLOGUE: [u8; 20] =
    [0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x81, 0xEC, 0x80, 0x00, 0x00, 0x00, 0x48, 0x8B, 0x05, 0xEC, 0xDB, 0x80, 0x03];
/// The key guide's skip prompt check `(remo, &id) -> bool` (one direct caller, `0x140B03A2F`). The hook moves its
/// first 18 bytes (three plain instructions).
const PROMPT_CHECK_OFFSET: usize = 0x1_40a9_e190 - 0x1_4000_0000;
const PROMPT_CHECK_PROLOGUE: [u8; 18] = [0x48, 0x83, 0xEC, 0x38, 0x48, 0xC7, 0x44, 0x24, 0x20, 0xFE, 0xFF, 0xFF, 0xFF, 0x48, 0x83, 0x79, 0x08, 0x00];
/// The skip request `(remo, &id) -> bool` (callers: the skip key `0x1408BDB80` and the map exit). The hook moves its
/// first 18 bytes (three plain instructions).
pub(crate) const SKIP_PRESS_OFFSET: usize = 0x1_40a9_e5d0 - 0x1_4000_0000;
pub(crate) const SKIP_PRESS_PROLOGUE: [u8; 18] = [0x48, 0x83, 0xEC, 0x38, 0x48, 0xC7, 0x44, 0x24, 0x20, 0xFE, 0xFF, 0xFF, 0xFF, 0x48, 0x83, 0x79, 0x08, 0x00];
/// The scene's id match `(scene, &id) -> bool` (id -1 or scene +0xB8, scene +0x140 clear), called read-only.
const SCENE_MATCH_OFFSET: usize = 0x1_40aa_7e70 - 0x1_4000_0000;
const SCENE_MATCH_PROLOGUE: [u8; 11] = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x8B, 0x02, 0x48, 0x8B, 0xD9];
/// The session manager's send to every member `(session manager, type, &data, len)` (the scene end's 0x39 / 0x66).
const BROADCAST_OFFSET: usize = 0x1_40cb_2450 - 0x1_4000_0000;
const BROADCAST_PROLOGUE: [u8; 15] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x6C, 0x24, 0x10, 0x48, 0x89, 0x74, 0x24, 0x18];
/// The scene handler's own play `(bank, &played id, xmm2 time, event, instruction index, arguments, 1 = the event waits for
/// the end) -> bool` (three callers, all in the handler and its 0x68 entry).
const PLAY_SCENE_OFFSET: usize = 0x1_4057_3c60 - 0x1_4000_0000;
const PLAY_SCENE_PROLOGUE: [u8; 16] = [0x48, 0x8B, 0xC4, 0x4C, 0x89, 0x48, 0x20, 0x48, 0x89, 0x50, 0x10, 0x55, 0x56, 0x57, 0x41, 0x54];
/// Where an instruction's arguments are `(script context, offset) -> pointer or 0`, as the handler asks it.
const SCRIPT_ARGS_OFFSET: usize = 0x1_40ce_3a30 - 0x1_4000_0000;
const SCRIPT_ARGS_PROLOGUE: [u8; 13] = [0x48, 0x8B, 0x41, 0x08, 0x48, 0x85, 0xC0, 0x74, 0x11, 0x48, 0x8B, 0x48, 0x78];
/// The game's skip and end messages (4 bytes: the cutscene id).
const MSG_SKIP: u32 = 0x39;
const MSG_END: u32 = 0x66;

/// A guest 0x68 drop, a notice and a walker record are kept this long.
const KEEP: Duration = Duration::from_secs(60);
/// The host's boss-start list: a start counts as running while its test was asked within this long.
const START_RECENT: Duration = Duration::from_secs(3);
/// The list is sent on change, at most this often, and again after [`STARTS_AGAIN`].
const STARTS_EVERY: Duration = Duration::from_secs(1);
const STARTS_AGAIN: Duration = Duration::from_secs(30);
/// A guest walker's control ends this long after its notice with no scene played.
const CONTROL_NO_SCENE: Duration = Duration::from_secs(10);
/// The host's control record ends after this long whatever happens (a safety).
const CONTROL_MAX: Duration = Duration::from_secs(300);
/// Kept decisions and records.
const DECISIONS_MAX: usize = 32;
const DROPS_MAX: usize = 16;
const NOTICES_MAX: usize = 8;
/// The refusal message is shown at most once per fog block, load and this long.
const REFUSE_EVERY: Duration = Duration::from_secs(30);
const REFUSAL_TEXT: &str = "This boss wakes only while the host is in this area";

static BASE: AtomicUsize = AtomicUsize::new(0);
/// The three hooks are in (combat_caps offers `INTRO_WALKER` only with all three and the id match, review fix).
static HANDLER_HOOKED: AtomicBool = AtomicBool::new(false);
static PROMPT_HOOKED: AtomicBool = AtomicBool::new(false);
static SKIP_HOOKED: AtomicBool = AtomicBool::new(false);
/// The active host-far hold's (event id << 32 | key) and load, readable with no lock (review fix: a busy lock or an
/// unreadable event during the hold answers 0, never the game's own handler); `u64::MAX` when none.
static HOLD_EVENT: AtomicU64 = AtomicU64::new(u64::MAX);
static HOLD_LOAD: AtomicU32 = AtomicU32::new(0);
/// The two functions of [`own_step`] read as expected.
static OWN_PLAY_OK: AtomicBool = AtomicBool::new(false);
/// The scene match and the broadcast send read as expected (the prompt's re-check, the 0x39 / 0x66 sends).
static MATCH_OK: AtomicBool = AtomicBool::new(false);
static BROADCAST_OK: AtomicBool = AtomicBool::new(false);
/// The 0x68 send read as expected before cutscene_watch's log hook went on it.
static SEND_OK: AtomicBool = AtomicBool::new(false);
/// This module's own call of the skip (the host's skip for a walker): its hook body only logs it.
static OWN_SKIP: AtomicBool = AtomicBool::new(false);
/// The frame counter (this module's tick).
static FRAME: AtomicU32 = AtomicU32::new(0);

static DECISION_LINES: Mutex<LineBudget> = Mutex::new(LineBudget::new());
static SKIP_LINES: Mutex<LineBudget> = Mutex::new(LineBudget::new());
static NOTE_LINES: Mutex<LineBudget> = Mutex::new(LineBudget::new());

fn peek<T: Copy + Default>(addr: usize) -> T {
    crate::patch::field::<T>(addr, 0)
}

/// A guest copy's record of having started a boss (boss_start, decision 1).
#[derive(Clone, Copy, Debug)]
struct WalkerRec {
    id: u32,
    load: u32,
    steam: u64,
    at: Instant,
    frame: u32,
}

/// What the host's bank-2002 step does for one (event, key, load, instruction index).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Plan {
    /// The game's own handler (a host walker, a near host, a viewer, anything not ours).
    Original,
    /// The host-far hold: the first frame sends the 0x68 and returns 0, later frames return 0 until the release.
    Hold,
    /// Released: 1 (the instruction is done; the host does not play it).
    Done,
}

#[derive(Clone, Copy, Debug)]
struct Decision {
    id: u32,
    key: u32,
    load: u32,
    index: u32,
    plan: Plan,
}

/// The host-far hold (decision 4's fallback).
#[derive(Clone, Copy, Debug)]
struct Hold {
    id: u32,
    key: u32,
    load: u32,
    cutscene: i32,
    walker: u64,
    since: Instant,
    started: bool,
    ended: bool,
    sent: bool,
    /// When the host's own 0x68 went out (the 5 s "no scene" count starts there, review fix).
    sent_at: Option<Instant>,
    /// The early 0x66 that frees the walker's follower end went out (review fix).
    end_sent: bool,
}

fn hold_word(id: u32, key: u32) -> u64 {
    (u64::from(id) << 32) | u64::from(key)
}

fn set_hold_atomic(hold: Option<(u32, u32, u32)>) {
    match hold {
        Some((id, key, load)) => {
            HOLD_LOAD.store(load, Ordering::Relaxed);
            HOLD_EVENT.store(hold_word(id, key), Ordering::Relaxed);
        }
        None => HOLD_EVENT.store(u64::MAX, Ordering::Relaxed),
    }
}

/// Cross review of build 25: the lock-free marker is cleared only while it still names this hold (`id`, `key`), so a
/// stale hold's step never clears a live hold's marker.
fn clear_hold_atomic_for(id: u32, key: u32) {
    let _ = HOLD_EVENT.compare_exchange(hold_word(id, key), u64::MAX, Ordering::Relaxed, Ordering::Relaxed);
}

/// Cross review of build 25 (pure): a second host-far hold is refused while another intro's hold of the same load is
/// live (`active`: its id, key and load). The host keeps one hold; overwriting it would drop the first walker's 0x66
/// (its follower end step would wait) and clear the live marker. A hold of an older load was forgotten with that load.
fn second_hold_refused(active: Option<(u32, u32, u32)>, new: (u32, u32, u32)) -> bool {
    active.is_some_and(|a| a.2 == new.2 && (a.0, a.1) != (new.0, new.1))
}

/// Whether the event at `event` is the active host-far hold's (lock-free).
fn held_event(event: usize) -> bool {
    let word = HOLD_EVENT.load(Ordering::Relaxed);
    if word == u64::MAX || HOLD_LOAD.load(Ordering::Relaxed) != crate::world_load::seq() {
        return false;
    }
    crate::door_watch::event_of(event).is_some_and(|(id, _)| hold_word(id, peek::<u32>(event + 0x38)) == word)
}

/// The host's record of a guest controlling a scene's skip (decision 6).
#[derive(Clone, Copy, Debug)]
struct Control {
    cutscene: i32,
    walker: u64,
    since: Instant,
    /// The host plays this scene too (near); false: the host-far hold (the control lasts while the hold does).
    host_plays: bool,
    /// The host played that id while the control lasted.
    played: bool,
    /// The walker's skip word not answered yet (since).
    skip_since: Option<Instant>,
}

/// A guest walker's own control of its scene (from the host's notice).
#[derive(Clone, Copy, Debug)]
struct MyControl {
    event: u32,
    cutscene: i32,
    at: Instant,
    playing_seen: bool,
    pressed: Option<Instant>,
    skip_seen: bool,
    fallback_done: bool,
}

/// A fight this host was judged far from and whose boss its game runs after the hold (decision 8): its block, and
/// whether this host has since entered it by its own body.
#[derive(Clone, Copy, Debug)]
struct FarFightHere {
    id: u32,
    block: u32,
    load: u32,
    entered: bool,
    said: bool,
    /// The walker (review fix: the host's own absent-fight wipe check reads its copy).
    walker: u64,
    /// The last frame a bar of this fight's block was up on this host.
    bar_seen: Option<Instant>,
    /// The kind 51 for the walker's current death went out.
    absent_sent: bool,
}

/// This guest walked into a boss intro this load (the host's notice named it the walker; review fixes).
#[derive(Clone, Copy, Debug)]
struct Walked {
    event: u32,
    /// The fight's map block (the host's start list, else this game's running event; 0 unknown).
    block: u32,
    load: u32,
    /// The host was far (held).
    far: bool,
    /// The "host left this area" message was shown.
    said_left: bool,
}

#[derive(Default)]
struct Intro {
    walker: Option<WalkerRec>,
    host_body: Option<(u32, u32, u32)>,
    decisions: Vec<Decision>,
    hold: Option<Hold>,
    control: Option<Control>,
    far_here: Option<FarFightHere>,
    /// Host: recognised boss starts asked, by event id: (block, last asked, load).
    starts: HashMap<u32, (u32, Instant, u32)>,
    starts_sent: Option<(Vec<(u32, u32)>, Instant)>,
    /// Guest: the host (the sender of its boss-start list and notices).
    host_id: u64,
    host_starts: Option<(Vec<(u32, u32)>, Instant)>,
    /// Guest: the host's own map block from its start list (review fix), when it came.
    host_block: Option<(u32, Instant)>,
    notices: Vec<(u32, Notice, Instant)>,
    /// Guest: dropped 0x68s (event, key, load), kept for the whole load (review fix).
    dropped: Vec<(u32, u32, u32, Instant)>,
    /// Guest: 0x68s left to the game with no wait stored yet (event, key, load, read at; research 9's line).
    queued: Vec<(u32, u32, u32, Instant)>,
    /// Guest: host boss starts this guest's own body made true (event, load, last at; review fix).
    own_walks: Vec<(u32, u32, Instant)>,
    /// Guest: the intro this guest walked into this load.
    walked: Option<Walked>,
    mine: Option<MyControl>,
    /// Host: the walker's skip to run on the game thread.
    pending_skip: Option<i32>,
    refused: Vec<(u32, u32, Instant)>,
    /// Host: boss_watch's line after a guest start (since, lines written).
    probe: Option<(Instant, u32)>,
}

/// Records kept at most (the guest's queued 0x68s and own walks).
const QUEUED_MAX: usize = 8;
/// boss_watch's line after a guest start: once a second this many times (spec log list).
const PROBE_LINES: u32 = 10;
/// A bar of the far fight seen this recently counts as the fight being up (the host's absent-fight wipe).
const BAR_RECENT: Duration = Duration::from_secs(15);
const HOST_LEFT_TEXT: &str = "The host left this area - the boss fight ended";

static STATE: Mutex<Option<Intro>> = Mutex::new(None);

fn with_state<R>(f: impl FnOnce(&mut Intro) -> R) -> Option<R> {
    let mut g = STATE.try_lock().ok()?;
    Some(f(g.get_or_insert_with(Intro::default)))
}

/// [`with_state`] that waits for the lock: only for the records a decision must not lose (the hold, the decision),
/// never from inside another `with_state` (every holder keeps the lock for a few plain reads and writes).
fn with_state_wait<R>(f: impl FnOnce(&mut Intro) -> R) -> Option<R> {
    let mut g = STATE.lock().ok()?;
    Some(f(g.get_or_insert_with(Intro::default)))
}

fn lobby() -> Option<LobbyState> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
}

fn rule_on() -> bool {
    crate::solo_rules::live_intro_by_walker()
}

fn far_none_on() -> bool {
    crate::solo_rules::live_intro_by_walker() && crate::solo_rules::live_intro_far_none()
}

fn say(budget: &Mutex<LineBudget>, kind: &str, line: impl FnOnce() -> String) {
    let load = crate::world_load::seq();
    let Ok(step) = budget.try_lock().map(|mut b| b.take(load)) else { return };
    match step {
        Take::Write => log::info!("{}", line()),
        Take::LoadCap => log::info!("boss_intro: {kind} lines: cap reached for this load; more after the next load"),
        Take::SessionCap => log::info!("boss_intro: {kind} lines: line cap reached; nothing more of this kind is logged this session"),
        Take::Quiet => {}
    }
}

fn decision_line(line: impl FnOnce() -> String) {
    say(&DECISION_LINES, "decision", line);
}

fn skip_line(line: impl FnOnce() -> String) {
    say(&SKIP_LINES, "skip", line);
}

fn note_line(line: impl FnOnce() -> String) {
    say(&NOTE_LINES, "notice", line);
}

// ---------------------------------------------------------------------------------------------------------------
// Install.

/// Install the hooks (solo_rules' install list, before cutscene_watch's: the 0x68 send's bytes are read before its log
/// hook goes on). Each site is byte-checked; a mismatch leaves that part as build 24 with one warning.
pub fn install(base: usize) {
    // Review fix (switch off = build 24's code path): `intro_by_walker` off in the switch file at start installs none of
    // the three replacing hooks; cutscene_watch then puts back build 24's log-only hooks on the free sites.
    if crate::solo_rules::intro_by_walker_off_at_start() {
        log::info!(
            "boss_intro: not hooked (live switch intro_by_walker is off in the switch file at start); build 24's cutscene hooks, no rest scene of a guest's own"
        );
        return;
    }
    BASE.store(base, Ordering::Relaxed);
    SEND_OK.store(crate::cutscene_watch::send_reads_as_expected(base), Ordering::Relaxed);
    MATCH_OK.store(crate::door_watch::code_matches(base + SCENE_MATCH_OFFSET, &SCENE_MATCH_PROLOGUE), Ordering::Relaxed);
    BROADCAST_OK.store(crate::door_watch::code_matches(base + BROADCAST_OFFSET, &BROADCAST_PROLOGUE), Ordering::Relaxed);
    if !SEND_OK.load(Ordering::Relaxed) || !BROADCAST_OK.load(Ordering::Relaxed) {
        log::warn!("boss_intro: the 0x68 send or the broadcast send does not read as expected; the host-far hold is off (the game's own intro)");
    }
    if !MATCH_OK.load(Ordering::Relaxed) {
        log::warn!("boss_intro: the scene id match does not read as expected; the walker's skip prompt is not given");
    }
    let own_play = crate::door_watch::code_matches(base + PLAY_SCENE_OFFSET, &PLAY_SCENE_PROLOGUE)
        && crate::door_watch::code_matches(base + SCRIPT_ARGS_OFFSET, &SCRIPT_ARGS_PROLOGUE);
    OWN_PLAY_OK.store(own_play, Ordering::Relaxed);
    if !own_play {
        log::warn!("boss_intro: the scene handler's own play does not read as expected; a guest's rest starts no scene of its own");
    }
    let handler = base + CUTSCENE_EVENT_OFFSET;
    if crate::door_watch::code_matches(handler, &CUTSCENE_EVENT_PROLOGUE) {
        // SAFETY: a byte-checked function entry; the moved bytes are plain instructions and a rip-relative load the hook
        // library relocates; the body calls the original with every argument the dispatcher passes (rcx, xmm1, r8).
        match unsafe { crate::hook::place_retn("boss_intro: the bank-2002 handler", handler, handler_hook, CallbackOption::None, HookFlags::empty()) } {
            Ok(h) => {
                std::mem::forget(h);
                HANDLER_HOOKED.store(true, Ordering::Relaxed);
                log::info!("boss_intro: hooked the bank-2002 handler at {handler:#x} (cutscene_watch's instruction line runs from it)");
            }
            Err(e) => log::warn!("boss_intro: the bank-2002 handler not hooked ({e:?}); intros stay build 24's"),
        }
    } else {
        log::warn!("boss_intro: the bank-2002 handler at {handler:#x} does not read as expected; not hooked (intros stay build 24's)");
    }
    let prompt = base + PROMPT_CHECK_OFFSET;
    if crate::door_watch::code_matches(prompt, &PROMPT_CHECK_PROLOGUE) {
        // SAFETY: a byte-checked function entry (three plain instructions moved); the body calls the original first.
        match unsafe { crate::hook::place_retn("boss_intro: the skip prompt check", prompt, prompt_hook, CallbackOption::None, HookFlags::empty()) } {
            Ok(h) => {
                std::mem::forget(h);
                PROMPT_HOOKED.store(true, Ordering::Relaxed);
                log::info!("boss_intro: hooked the skip prompt check at {prompt:#x}");
            }
            Err(e) => log::warn!("boss_intro: the skip prompt check not hooked ({e:?})"),
        }
    } else {
        log::warn!("boss_intro: the skip prompt check at {prompt:#x} does not read as expected; not hooked");
    }
    let skip = base + SKIP_PRESS_OFFSET;
    if crate::door_watch::code_matches(skip, &SKIP_PRESS_PROLOGUE) {
        // SAFETY: a byte-checked function entry (three plain instructions moved); the body calls the original.
        match unsafe { crate::hook::place_retn("boss_intro: the skip request", skip, skip_hook, CallbackOption::None, HookFlags::empty()) } {
            Ok(h) => {
                std::mem::forget(h);
                SKIP_HOOKED.store(true, Ordering::Relaxed);
                log::info!("boss_intro: hooked the cutscene skip request at {skip:#x} (cutscene_watch's skip line runs from it)");
            }
            Err(e) => log::warn!("boss_intro: the cutscene skip request not hooked ({e:?})"),
        }
    } else {
        log::warn!("boss_intro: the cutscene skip request at {skip:#x} does not read as expected; not hooked");
    }
}

/// Whether this game can run intros by their walker (combat_caps' `INTRO_WALKER` offer; review fix: every hook the
/// intro needs and the scene's id match, so a walker always gets its prompt while the host's is withheld).
pub(crate) fn hooked() -> bool {
    rule::offers_walker(
        true,
        HANDLER_HOOKED.load(Ordering::Relaxed),
        PROMPT_HOOKED.load(Ordering::Relaxed),
        SKIP_HOOKED.load(Ordering::Relaxed),
        MATCH_OK.load(Ordering::Relaxed),
    )
}

/// Whether boss_intro took the bank-2002 handler's site (cutscene_watch then installs no log hook there).
pub(crate) fn handler_taken() -> bool {
    HANDLER_HOOKED.load(Ordering::Relaxed)
}

/// Whether a guest's rest event can play its scene here from start to end; without it no such event is told "this is your
/// world" (solo_rules), never one half without the other.
pub(crate) fn own_scene_ready() -> bool {
    handler_taken() && OWN_PLAY_OK.load(Ordering::Relaxed) && crate::cutscene_watch::own_scene_can_end()
}

/// Whether boss_intro took the skip request's site (cutscene_watch then installs no log hook there).
pub(crate) fn skip_taken() -> bool {
    SKIP_HOOKED.load(Ordering::Relaxed)
}

// ---------------------------------------------------------------------------------------------------------------
// The bank-2002 handler.

/// The arguments the body forwards (its `hook::RETN_ARITY` row: the dispatcher passes rcx, xmm1 and r8).
#[cfg(test)]
pub(crate) const HANDLER_FORWARDS: usize = <HandlerFn as crate::hook::Arity>::ARGS;
/// The handler's float travels in xmm1 (the second position), forwarded raw as an f32.
type HandlerFn = extern "win64" fn(u64, f32, u64, u64) -> u64;

fn call_handler(r: &Registers, ori: usize) -> u64 {
    // SAFETY: ilhook's trampoline of the bank-2002 handler, called with its entry registers (xmm1's low 32 bits).
    let f: HandlerFn = unsafe { std::mem::transmute(ori) };
    f(r.rcx, f32::from_bits(r.xmm1 as u32), r.r8, r.r9)
}

fn handler_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    // A frame of the arrival's wait, before the instruction's log line (it is asked every frame).
    if catch_unwind(AssertUnwindSafe(|| arrival_waits(r.r8 as usize))).unwrap_or(false) {
        return 0;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| crate::cutscene_watch::log_event_instruction(regs)));
    let own = catch_unwind(AssertUnwindSafe(|| own_step(r))).unwrap_or(None);
    let step = own.unwrap_or_else(|| catch_unwind(AssertUnwindSafe(|| step_for(r.r8 as usize))).unwrap_or(Step::Original));
    match step {
        Step::Original => call_handler(r, ori) as usize,
        // The dispatcher reads al only (non-zero: advance).
        Step::Answer(al) => usize::from(al),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Original,
    Answer(bool),
}

/// The event's (id, key, map block, instruction index, cutscene id): None when anything is unreadable.
fn event_view(event: usize) -> Option<(u32, u32, u32, u32, i32)> {
    let (id, _slot) = crate::door_watch::event_of(event)?;
    let ins = peek::<usize>(event + 0xd0);
    if ins < 0x10000 || !ins.is_multiple_of(4) {
        return None;
    }
    let args = crate::cutscene_watch::instruction_args(event, ins)?;
    if args.len() < 4 {
        return None;
    }
    let cutscene = i32::from_le_bytes([args[0], args[1], args[2], args[3]]);
    Some((id, peek::<u32>(event + 0x38), peek::<u32>(event + 0x7c), peek::<u32>(ins + 4), cutscene))
}

/// The handler's solo branch.
type PlayFn = extern "win64" fn(u64, *mut u32, f32, usize, u32, usize, u8) -> u8;

/// A guest's rest event runs its scene instruction: played here, as in its own world (None: not such an event). With its
/// arguments unreadable the step is done with no scene: the event goes on, clears its lock and Melina still comes. The host's
/// 0x68 may have started the same scene here a moment before (two players resting at one grace): it is taken over, the step
/// waits for its end and nothing is played a second time.
fn own_step(r: &Registers) -> Option<Step> {
    let event = r.r8 as usize;
    let (id, _slot) = crate::door_watch::event_of(event)?;
    if !own_scene::own_scene_event(id) || lobby() != Some(LobbyState::Client) || !own_scene_ready() {
        return None;
    }
    let Some((_, _, _, index, cutscene)) = event_view(event) else {
        crate::cutscene_watch::own_line(|| format!("{id}: its scene's arguments cannot be read; no scene"));
        return Some(Step::Answer(true));
    };
    match crate::cutscene_watch::own_start(cutscene) {
        OwnStart::Play => {}
        OwnStart::Wait => return Some(Step::Answer(false)),
        OwnStart::TakeOver => {
            crate::cutscene_watch::own_scene_started(id, cutscene);
            crate::cutscene_watch::own_line(|| format!("{id} scene {cutscene} plays here already (the host's 0x68); now this player's own"));
            return Some(Step::Answer(false));
        }
        OwnStart::Done => {
            crate::cutscene_watch::own_line(|| format!("{id} scene {cutscene} was just seen here; not played again"));
            return Some(Step::Answer(true));
        }
    }
    let base = BASE.load(Ordering::Relaxed);
    let mut args = peek::<usize>(event + 0xd8);
    if args == 0 {
        // SAFETY: the byte-checked leaf the handler asks itself, with the event's script context and its instruction's argument
        // offset (both just read by `event_view`).
        let find: extern "win64" fn(usize, u64) -> usize = unsafe { std::mem::transmute(base + SCRIPT_ARGS_OFFSET) };
        args = find(peek::<usize>(event + 0xc8), peek::<u64>(peek::<usize>(event + 0xd0) + 0x10));
    }
    if args < 0x10000 {
        return Some(Step::Answer(true));
    }
    let mut played = u32::MAX;
    // SAFETY: the byte-checked play, called as the handler's solo branch calls it: the handler's own bank and time (xmm1), the
    // running event, its instruction's index and arguments, "the event waits for the end"; on the game thread, inside the
    // event's own step.
    let play: PlayFn = unsafe { std::mem::transmute(base + PLAY_SCENE_OFFSET) };
    let done = play(r.rcx, &mut played, f32::from_bits(r.xmm1 as u32), event, index, args, 1) != 0;
    if done {
        crate::cutscene_watch::own_scene_started(id, cutscene);
    }
    crate::cutscene_watch::own_line(|| format!("{id} scene {cutscene} played here (answer {}); sync bit off", u8::from(done)));
    Some(Step::Answer(done))
}

fn step_for(event: usize) -> Step {
    if !rule_on() || event < 0x10000 {
        return Step::Original;
    }
    match lobby() {
        Some(LobbyState::Host) => host_step(event),
        Some(LobbyState::Client) => guest_step(event),
        _ => Step::Original,
    }
}

/// The arrival scene's wait in this load: (load, since when, over).
static ARRIVAL: Mutex<Option<(u32, Instant, bool)>> = Mutex::new(None);

/// Spec 2026-12-28/05 decision 6 (PORT item 190): after a wipe in the Chapel both games restart into the Stranded Graveyard,
/// each at its own pace, and the arrival scene (18000020's 2002[3], in the host's world only) reaches a guest only if its game
/// stands there when the host sends it. So the host's step answers 0 (asked again next frame, as the host-far hold) until
/// every player that comes along is there, at most [`loss::ARRIVAL_WAIT`]. Whether this frame waits.
fn arrival_waits(event: usize) -> bool {
    if crate::door_watch::event_of(event).is_none_or(|(id, _)| id != loss::ARRIVAL_EVENT) || lobby() != Some(LobbyState::Host) {
        return false;
    }
    if event_view(event).is_none_or(|(_, _, _, _, scene)| scene != loss::ARRIVAL_SCENE) {
        return false;
    }
    // Only a death restart brings the players here one by one; the loss's own scene moves them together.
    let restarted = crate::solo_rules::last_load_kind() == crate::leave_watch::Arm::DeathLoad || crate::solo_rules::death_restart_ran_this_load();
    if !crate::solo_rules::live_scripted_loss_host_dies() || !restarted {
        return false;
    }
    let load = crate::world_load::seq();
    let mut state = ARRIVAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let first = state.is_none_or(|(l, _, _)| l != load);
    if first {
        *state = Some((load, Instant::now(), false));
    }
    let Some((_, since, over)) = state.as_mut() else { return false };
    if *over {
        return false;
    }
    let missing = still_to_come();
    let waits = loss::arrival_waits(missing, since.elapsed());
    if waits && first {
        note_line(|| format!("boss_intro: {} 2002[3] waits for {missing} player(s)", loss::ARRIVAL_EVENT));
    } else if !waits {
        *over = true;
        let ms = since.elapsed().as_millis();
        note_line(|| format!("boss_intro: {} 2002[3] runs after {ms} ms ({missing} player(s) not here)", loss::ARRIVAL_EVENT));
    }
    waits
}

/// How many players come along to the graveyard and do not stand there yet, as this game sees them (a busy roster: one).
fn still_to_come() -> usize {
    let Some(roster) = crate::combat_caps::roster_now() else { return 1 };
    let here: Vec<u64> = crate::boss_start::copy_list()
        .into_iter()
        .filter(|&(chr, _, alive)| {
            // SAFETY: a living copy of the player set at the in-world status, read just now (its block fields are part of the
            // ChrIns).
            alive && crate::boss_start::copy_block(unsafe { &*(chr as *const PlayerIns) }).is_none_or(|b| b >> 16 == loss::ARRIVAL_MAP >> 16)
        })
        .map(|(_, steam, _)| steam)
        .collect();
    roster
        .iter()
        .filter(|id| !here.contains(id) && loss::comes_along(crate::respawn_target::spot_from(**id).map(|(s, _)| (s.alive, s.block))))
        .count()
}

/// The guest's own 2002 step (decision 3's orphan guard): a 0x68 this game dropped for this event -> 1, no wait.
fn guest_step(event: usize) -> Step {
    let Some((id, _slot)) = crate::door_watch::event_of(event) else { return Step::Original };
    let key = peek::<u32>(event + 0x38);
    let load = crate::world_load::seq();
    let (dropped, queued) = with_state(|st| {
        let at = st.dropped.iter().position(|d| d.0 == id && d.1 == key && d.2 == load);
        let dropped = at.map(|i| st.dropped.remove(i));
        let q = st.queued.iter().position(|d| d.0 == id && d.1 == key && d.2 == load);
        (dropped, q.map(|i| st.queued.remove(i)))
    })
    .unwrap_or((None, None));
    if let Some(q) = queued {
        note_line(|| format!("boss_intro: 0x68 for {id} queued with no wait - resumed after {} ms", q.3.elapsed().as_millis()));
    }
    if !rule::orphan_guard(dropped.is_some()) {
        return Step::Original;
    }
    let age = dropped.map_or(0, |d| d.3.elapsed().as_secs());
    decision_line(|| format!("boss_intro: {id} 2002 done with no wait (dropped here {age} s ago)"));
    Step::Answer(true)
}

/// The host's 2002 step for a recognised boss start (decisions 1, 4, 6 and 12).
fn host_step(event: usize) -> Step {
    // Review fix: while this event is held, anything unreadable or busy this frame answers 0 (asked again next step, no
    // side effect, research 2), never the game's own handler (which would play the intro on the far host and send a
    // second 0x68).
    let held = held_event(event);
    let unread = if held { Step::Answer(false) } else { Step::Original };
    let Some((id, key, block, index, cutscene)) = event_view(event) else { return unread };
    if held {
        return hold_step(id, key, crate::world_load::seq());
    }
    if crate::boss_start::recognised_start(id) != Some(true) {
        return Step::Original;
    }
    let load = crate::world_load::seq();
    // A kept decision first (the hold answers every frame). A busy state on a recognised start: asked again next step.
    let kept = with_state(|st| st.decisions.iter().find(|d| d.id == id && d.key == key && d.load == load && d.index == index).map(|d| d.plan));
    let Some(kept) = kept else { return Step::Answer(false) };
    if let Some(plan) = kept {
        return match plan {
            Plan::Original => Step::Original,
            Plan::Done => Step::Answer(true),
            Plan::Hold => hold_step(id, key, load),
        };
    }
    let Some((recorded, host_body)) = with_state(|st| {
        let rec = st.walker.filter(|w| w.id == id && w.load == load && w.at.elapsed() <= rule::WALKER_KEEP);
        let body = st.host_body.filter(|b| b.0 == id && b.1 == load);
        (rec, body)
    }) else {
        return Step::Answer(false);
    };
    let same_frame = matches!((recorded, host_body), (Some(w), Some(b)) if w.frame == b.2);
    let walker = rule::walker(host_body.is_some(), recorded.map(|w| w.steam), same_frame);
    let plan = match walker {
        Walker::Host => {
            let near_text = recorded.map_or(String::new(), |_| " (both in one frame)".to_string());
            decision_line(|| format!("boss_intro: event {id} 2002[{index}] cutscene {cutscene}: walker host (own body){near_text} - vanilla"));
            Plan::Original
        }
        Walker::Peer(peer) => {
            // The spec's log list: boss_watch's target and anim line once a second for 10 s after a guest start.
            with_state(|st| st.probe = Some((Instant::now(), 0)));
            peer_plan(id, key, block, index, cutscene, peer, load)
        }
    };
    // The decision is kept with the waiting lock (a lost record would decide again next frame: a second notice).
    with_state_wait(|st| {
        if st.decisions.len() >= DECISIONS_MAX {
            st.decisions.remove(0);
        }
        st.decisions.push(Decision { id, key, load, index, plan });
    });
    match plan {
        Plan::Original => Step::Original,
        Plan::Done => Step::Answer(true),
        Plan::Hold => hold_step(id, key, load),
    }
}

/// A guest walker's intro on the host: near or far, and what the host does (decision 4).
fn peer_plan(id: u32, key: u32, block: u32, index: u32, cutscene: i32, peer: u64, load: u32) -> Plan {
    let peer_caps = crate::combat_caps::peer_caps(peer);
    let anchor = copy_of(peer).and_then(|c| c.pos);
    let near = judge_near(block, anchor);
    let where_text = near_text(&near, block);
    // Decision 12: the notices and words go only to games that all read them (a broadcast; a build 24 game in the session
    // makes every guest-walker intro a viewer's).
    let peer_caps = if crate::combat_caps::every_peer_offers(caps::INTRO_WALKER) { peer_caps } else { peer_caps & !caps::INTRO_WALKER };
    if peer_caps & caps::INTRO_WALKER == 0 {
        decision_line(|| {
            format!("boss_intro: event {id} 2002[{index}] cutscene {cutscene}: walker {} (guest start); here {where_text} - peer offers no intro capability - viewer, no warp", peer_tag(peer))
        });
        return Plan::Original;
    }
    if near.near || !crate::solo_rules::live_intro_far_none() {
        send_notice(id, Notice { key, cutscene, walker: peer, host_sees: true });
        with_state(|st| st.control = Some(Control { cutscene, walker: peer, since: Instant::now(), host_plays: true, played: false, skip_since: None }));
        decision_line(|| {
            format!("boss_intro: event {id} 2002[{index}] cutscene {cutscene}: walker {} (guest start); here {where_text} - played, the walker controls the skip", peer_tag(peer))
        });
        return Plan::Original;
    }
    let plan = rule::host_far_plan(peer_caps, None, true);
    if plan != HostFar::Hold || !SEND_OK.load(Ordering::Relaxed) || !BROADCAST_OK.load(Ordering::Relaxed) {
        decision_line(|| format!("boss_intro: event {id} 2002[{index}] cutscene {cutscene}: walker {}; here {where_text} - vanilla (the hold is off)", peer_tag(peer)));
        return Plan::Original;
    }
    // Cross review of build 25 (3+ players): one host-far hold at a time; a second guest's intro in the same load while
    // another is held runs as build 24 did (vanilla on the host).
    let active = with_state_wait(|st| st.hold.map(|h| (h.id, h.key, h.load))).flatten();
    if second_hold_refused(active, (id, key, load)) {
        let other = active.map_or(0, |a| a.0);
        decision_line(|| {
            format!("boss_intro: event {id} 2002[{index}] cutscene {cutscene}: walker {}; here {where_text} - vanilla (event {other} is held; one hold at a time)", peer_tag(peer))
        });
        return Plan::Original;
    }
    send_notice(id, Notice { key, cutscene, walker: peer, host_sees: false });
    with_state_wait(|st| {
        st.hold = Some(Hold {
            id,
            key,
            load,
            cutscene,
            walker: peer,
            since: Instant::now(),
            started: false,
            ended: false,
            sent: false,
            sent_at: None,
            end_sent: false,
        });
        st.far_here = Some(FarFightHere { id, block, load, entered: false, said: false, walker: peer, bar_seen: None, absent_sent: false });
        st.control = Some(Control { cutscene, walker: peer, since: Instant::now(), host_plays: false, played: false, skip_since: None });
    });
    set_hold_atomic(Some((id, key, load)));
    decision_line(|| format!("boss_intro: event {id} 2002[{index}] cutscene {cutscene}: walker {} (guest start); here {where_text} - held, sent by the mod", peer_tag(peer)));
    Plan::Hold
}

/// One frame of the host-far hold: the first sends the 0x68, every frame returns 0 until the release, which returns 1
/// and sends 0x66 {id}.
fn hold_step(id: u32, key: u32, load: u32) -> Step {
    let Some(hold) = with_state(|st| st.hold.filter(|h| h.id == id && h.key == key && h.load == load)) else {
        // A busy state: held one more frame.
        return Step::Answer(false);
    };
    let Some(hold) = hold else {
        // The hold is gone (forgotten on a new load): the start goes on, unplayed here. Cross review of build 25: the
        // marker is cleared only if it still names this hold.
        clear_hold_atomic_for(id, key);
        return Step::Answer(true);
    };
    if !hold.sent {
        let sent = send_0x68(id, key, hold.cutscene);
        with_state_wait(|st| {
            if let Some(h) = st.hold.as_mut() {
                h.sent = true;
                h.sent_at = Some(Instant::now());
            }
        });
        note_line(|| {
            format!(
                "boss_intro: host far - {} sent to {}, not played; start held{}",
                hold.cutscene,
                peer_tag(hold.walker),
                if sent { "" } else { " (the send did not run)" }
            )
        });
        return Step::Answer(false);
    }
    let held_for = hold.since.elapsed();
    let gone = copy_of(hold.walker).is_none_or(|c| !c.alive);
    let since_sent = hold.sent_at.map(|t| t.elapsed());
    let Some(why) = rule::release(hold.ended, hold.started, gone, since_sent, held_for) else { return Step::Answer(false) };
    release(id, key, load, hold, why);
    Step::Answer(true)
}

fn release(id: u32, key: u32, load: u32, hold: Hold, why: ReleaseWhy) {
    set_hold_atomic(None);
    with_state_wait(|st| {
        st.hold = None;
        if let Some(d) = st.decisions.iter_mut().find(|d| d.id == id && d.key == key && d.load == load) {
            d.plan = Plan::Done;
        }
    });
    let sent = broadcast(MSG_END, hold.cutscene);
    note_line(|| {
        format!(
            "boss_intro: start released after {:.1} s ({}); 0x66 {}{}",
            hold.since.elapsed().as_secs_f32(),
            why.text(),
            if sent { "sent" } else { "not sent (the send did not run)" },
            if hold.end_sent { " (again: the first went at the scene's start)" } else { "" }
        )
    });
}

/// The host's own 0x68 for a held intro: the handler's layout {event +0x30 id and slot, +0x38 key, the cutscene id}.
fn send_0x68(id: u32, key: u32, cutscene: i32) -> bool {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 || !SEND_OK.load(Ordering::Relaxed) {
        return false;
    }
    let mut msg = [0u8; 16];
    msg[0..4].copy_from_slice(&id.to_le_bytes());
    msg[8..12].copy_from_slice(&key.to_le_bytes());
    msg[12..16].copy_from_slice(&cutscene.to_le_bytes());
    // The handler's own call passes a scratch frame pointer in rcx (unused by the send); a zeroed local stands in.
    let mut scratch = [0u64; 16];
    // SAFETY: the byte-checked send (its entry read before cutscene_watch's log hook went on it), on the game thread
    // (the handler's own), with a 16-byte message in the handler's layout; it takes no lock (static, PORT item 101).
    let f: extern "win64" fn(*mut u64, *const u8) = unsafe { std::mem::transmute(base + crate::cutscene_watch::CUTSCENE_SEND_OFFSET) };
    f(scratch.as_mut_ptr(), msg.as_ptr());
    true
}

/// The game's send to every member of a 4-byte scene message (0x39 skip, 0x66 end) through the session manager.
fn broadcast(kind: u32, cutscene: i32) -> bool {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 || !BROADCAST_OK.load(Ordering::Relaxed) {
        return false;
    }
    let Some(sm) = crate::sdk::with_instance::<CSSessionManager, _>(|s| s as *const CSSessionManager as usize) else { return false };
    let data = cutscene.to_le_bytes();
    // SAFETY: the byte-checked send to all, on the game thread, with the live session manager and a 4-byte message
    // (the scene end's own call, PORT item 101).
    let f: extern "win64" fn(usize, u32, *const u8, u32) = unsafe { std::mem::transmute(base + BROADCAST_OFFSET) };
    f(sm, kind, data.as_ptr(), 4);
    true
}

fn send_notice(id: u32, n: Notice) {
    crate::progress::report(KIND_INTRO_NOTICE, id, rule::notice_text(n));
}

// ---------------------------------------------------------------------------------------------------------------
// Positions.

/// Another player's copy as this game draws it.
#[derive(Clone, Copy, Debug)]
struct CopyView {
    alive: bool,
    pos: Option<[f32; 3]>,
}

/// The copy of the player with Steam id `steam` (entry status 4), alive and its physics position when wired.
fn copy_of(steam: u64) -> Option<CopyView> {
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        let main = wcm.main_player.as_ref().map(|p| p.as_ptr() as usize);
        let set = &wcm.player_chr_set;
        for i in 0..set.capacity as usize {
            // SAFETY: an index inside the set's entry array; plain reads of its pointer and raw status byte.
            let (chr, status) = unsafe {
                let entry = set.entries.as_ptr().add(i);
                (std::ptr::read(std::ptr::addr_of!((*entry).chr_ins)), std::ptr::read(std::ptr::addr_of!((*entry).chr_load_status).cast::<u8>()))
            };
            let Some(chr) = chr else { continue };
            if Some(chr.as_ptr() as usize) == main || status != 4 {
                continue;
            }
            // SAFETY: a PlayerIns of the set at the in-world status; its session entry pointer is null-checked.
            let id = unsafe {
                let p: &PlayerIns = chr.as_ref();
                let entry = p.session_manager_player_entry.as_ptr();
                if entry.is_null() { 0 } else { (*entry).steam_id }
            };
            if id != steam {
                continue;
            }
            // SAFETY: as above; the modules are read only while the character is wired (active).
            let c = unsafe { chr.as_ref() }.superclass();
            if !c.chr_flags1c8.is_active() {
                return Some(CopyView { alive: true, pos: None });
            }
            let p = c.modules.physics.position;
            let alive = !c.chr_flags1c5.death_flag() && c.modules.data.hp > 0;
            return Some(CopyView { alive, pos: Some([p.0, p.1, p.2]) });
        }
        None
    })
    .flatten()
}

/// This player's physics position (the same frame as the copies', research 6) and its map block.
fn own_view() -> Option<(u32, Option<[f32; 3]>)> {
    let block = crate::follow_host::live_place().map(|(b, _, _)| b)?;
    let pos = crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        wcm.main_player.as_ref().and_then(|p| {
            let c = p.superclass();
            c.chr_flags1c8.is_active().then(|| {
                let q = c.modules.physics.position;
                [q.0, q.1, q.2]
            })
        })
    })
    .flatten();
    Some((block, pos))
}

/// Decision 2: this player against an anchor (its physics position, as this game draws it) of an event in `block`.
fn judge_near(block: u32, anchor: Option<[f32; 3]>) -> Near {
    match own_view() {
        // The chunk is the event's block against this player's; the distance needs no tile shift (one physics frame).
        Some((own, pos)) if nearby::same_chunk(own, block) => nearby::near((block, pos), (block, anchor)),
        Some(_) => Near { near: false, dist_m: None, why: nearby::NearWhy::OtherChunk },
        None => Near { near: true, dist_m: None, why: nearby::NearWhy::PositionUnread },
    }
}

fn near_text(n: &Near, block: u32) -> String {
    let own = own_view().map(|(b, _)| b);
    let dist = n.dist_m.map_or("?".to_string(), |d| format!("{d:.1}"));
    let block_word = own.map_or("?".to_string(), |b| nearby::block_text(b, block));
    format!(
        "{} ({dist} m to the fog, block {block_word}, pos {}; {})",
        if n.near { "near" } else { "far" },
        if n.dist_m.is_some() { "read" } else { "unread" },
        n.why.text()
    )
}

// ---------------------------------------------------------------------------------------------------------------
// Records from other modules.

/// boss_start wrote a guest copy's start (decision 1).
pub(crate) fn record_walker(id: u32, load: u32, steam: u64) {
    let frame = FRAME.load(Ordering::Relaxed);
    with_state(|st| st.walker = Some(WalkerRec { id, load, steam, at: Instant::now(), frame }));
}

/// boss_start saw the host's own body make a recognised start's verdict true.
pub(crate) fn record_host_body(id: u32, load: u32) {
    let frame = FRAME.load(Ordering::Relaxed);
    with_state(|st| {
        st.host_body = Some((id, load, frame));
        if let Some(f) = st.far_here.as_mut().filter(|f| f.id == id && f.load == load) {
            f.entered = true;
        }
    });
}

/// boss_start on a guest: this guest's own body made a region test of event `id` true (review fix: a guest that walked
/// into one of the host's boss starts never drops the host's 0x68 for it, even when the host's notice comes later).
/// Only ids of the host's start list are kept (a few a load).
pub(crate) fn record_own_walk(id: u32) {
    if !far_none_on() {
        return;
    }
    let load = crate::world_load::seq();
    let listed = with_state(|st| st.host_starts.as_ref().is_some_and(|(list, _)| list.iter().any(|(e, _)| *e == id))).unwrap_or(false);
    if !listed || lobby() != Some(LobbyState::Client) {
        return;
    }
    with_state(|st| {
        match st.own_walks.iter_mut().find(|w| w.0 == id && w.1 == load) {
            Some(w) => w.2 = Instant::now(),
            None => {
                if st.own_walks.len() >= QUEUED_MAX {
                    st.own_walks.remove(0);
                }
                st.own_walks.push((id, load, Instant::now()));
            }
        }
    });
}

/// Whether this guest walked into a boss intro this load (the host's notice named it the walker): follow_host's held
/// move and solo_rules' deferred reset apply only to such a fight (review fix).
pub(crate) fn walked_here() -> bool {
    let load = crate::world_load::seq();
    with_state(|st| st.walked.is_some_and(|w| w.load == load)).unwrap_or(false)
}

/// boss_start asked a recognised boss start's region test on the host (its block): the host's running starts list.
pub(crate) fn start_asked(id: u32, block: u32, load: u32) {
    with_state(|st| {
        if st.starts.len() < 256 || st.starts.contains_key(&id) {
            st.starts.insert(id, (block, Instant::now(), load));
        }
    });
}

// ---------------------------------------------------------------------------------------------------------------
// The host's warp test (decision 4), from solo_rules' "is my world (now)" hook.

/// Whether the host answers "another world" for this test: a guest walker of this recognised start (this load, within
/// [`rule::WALKER_KEEP`]) and the running test the one whose covered range holds the intro's 2002[11]/[12].
pub(crate) fn another_world(event: usize, id: u32) -> bool {
    if !rule_on() || lobby() != Some(LobbyState::Host) || crate::boss_start::recognised_start(id) != Some(true) {
        return false;
    }
    let load = crate::world_load::seq();
    let Some(walker) = with_state(|st| st.walker.filter(|w| w.id == id && w.load == load && w.at.elapsed() <= rule::WALKER_KEEP)).flatten() else {
        return false;
    };
    let host_body = with_state(|st| st.host_body.filter(|b| b.0 == id && b.1 == load)).flatten();
    if rule::walker(host_body.is_some(), Some(walker.steam), host_body.is_some_and(|b| b.2 == walker.frame)) == Walker::Host {
        return false;
    }
    let Some(index) = crate::door_watch::current_index(event) else {
        decision_line(|| format!("boss_intro: event {id} index ?: warp branch kept (test shape not found)"));
        return false;
    };
    let Some(ids) = crate::door_watch::instruction_ids(event) else {
        decision_line(|| format!("boss_intro: event {id} index {index}: warp branch kept (test shape not found)"));
        return false;
    };
    let first_arg = crate::draw_watch::script_args(event, 1)
        .filter(|(bank, op, _)| ids.get(index) == Some(&(*bank, *op)))
        .and_then(|(_, _, words)| words.first().map(|w| *w as u8));
    if !unseamless_core::fog_rules::covers_intro(&ids, index, first_arg) {
        return false;
    }
    decision_line(|| format!("boss_intro: event {id} index {index}: world test answered another world (walker {}) - no warp", peer_tag(walker.steam)));
    true
}

// ---------------------------------------------------------------------------------------------------------------
// The guest's 0x68 (decision 3), from net_trace's per-member read.

/// The running event with this id and key.
fn find_running(id: u32, key: u32) -> Option<usize> {
    match crate::cutscene_watch::find_running(id, key) {
        crate::cutscene_watch::Running::At(event) => Some(event),
        _ => None,
    }
}

/// The host's own Melina meeting, when this player's own at the same grace plays or has just ended: not watched twice.
fn second_scene(event: u32, cutscene: i32) -> bool {
    let own = crate::cutscene_watch::own_scene_run();
    let drop = own_scene::drop_second(own, event, cutscene);
    if drop {
        let when = own.and_then(|(_, over)| over).map_or("playing".to_string(), |d| format!("{} s ago", d.as_secs()));
        crate::cutscene_watch::own_line(|| format!("0x68 for {cutscene} dropped (own scene {when})"));
    }
    drop
}

/// Whether this guest's read of the host's 0x68 (`readable` bytes at `data`, from `from`) is answered 0 (dropped).
pub(crate) fn drop_0x68(from: u64, data: usize, readable: u32) -> bool {
    if readable < 16 || data < 0x10000 || lobby() != Some(LobbyState::Client) {
        return false;
    }
    if second_scene(peek::<u32>(data), peek::<i32>(data + 0xc)) {
        return true;
    }
    if !far_none_on() {
        return false;
    }
    if crate::combat_caps::peer_caps(from) & caps::INTRO_WALKER == 0 {
        return false;
    }
    let (id, key, cutscene) = (peek::<u32>(data), peek::<u32>(data + 8), peek::<i32>(data + 0xc));
    let load = crate::world_load::seq();
    let me = crate::steam::self_steam_id();
    let Some((known, own_walk, notice_walker)) = with_state(|st| {
        st.host_id = from;
        let known = st.host_starts.as_ref().is_some_and(|(list, _)| list.iter().any(|(e, _)| *e == id));
        // Review fix: this guest's own region test of the host's start (recorded locally, so the 0x68 may come before the
        // host's notice), and the walker a fresh notice names.
        let own_walk = st.own_walks.iter().any(|w| w.0 == id && w.1 == load && w.2.elapsed() <= KEEP);
        let walker = st.notices.iter().rev().find(|(e, n, at)| *e == id && n.key == key && at.elapsed() <= KEEP).map(|(_, n, _)| n.walker);
        (known, own_walk, walker)
    }) else {
        return false;
    };
    if !known {
        note_line(|| format!("boss_intro: 0x68 {id} key {key:#x} cutscene {cutscene}: unknown - vanilla"));
        return false;
    }
    let anchor = rule::anchor_for_0x68(own_walk, notice_walker, me, from);
    let (anchor_id, anchor_word) = match anchor {
        Anchor68::Mine => {
            let how = if own_walk { "its own region test" } else { "the host's notice" };
            note_line(|| format!("boss_intro: 0x68 {id} key {key:#x} cutscene {cutscene}: this player walked in ({how}) - vanilla"));
            return false;
        }
        Anchor68::Walker(w) => (w, format!("the walker {}", peer_tag(w))),
        Anchor68::Host(h) => (h, "the host".to_string()),
    };
    if crate::cutscene_watch::stored_wait() == Some((id, key)) {
        note_line(|| format!("boss_intro: 0x68 {id} key {key:#x} cutscene {cutscene}: this game's own start already waits for it - vanilla"));
        return false;
    }
    let block = find_running(id, key).map(|ev| peek::<u32>(ev + 0x7c));
    let near = block.map(|b| (b, judge_near(b, copy_of(anchor_id).and_then(|c| c.pos))));
    let answer = rule::on_0x68(known, near.is_none_or(|(_, n)| n.near), block.is_some());
    let what = match (answer, near) {
        (Answer68::Vanilla, Some((b, n))) => format!("near {anchor_word} - vanilla ({})", near_text(&n, b)),
        (Answer68::Drop, Some((b, n))) => format!("far from {anchor_word} - dropped ({})", near_text(&n, b)),
        (Answer68::Drop, None) => "not running, known boss start - dropped".to_string(),
        (Answer68::Vanilla, None) => "vanilla".to_string(),
    };
    note_line(|| format!("boss_intro: 0x68 {id} key {key:#x} cutscene {cutscene}: {what}"));
    if answer != Answer68::Drop {
        // Research 9's stop rule: a 0x68 left to the game while this game's own start has stored no wait yet sits at the
        // head of the queue; guest_step logs how long until the wait came.
        if block.is_some() {
            with_state(|st| {
                if st.queued.len() >= QUEUED_MAX {
                    st.queued.remove(0);
                }
                st.queued.push((id, key, load, Instant::now()));
            });
        }
        return false;
    }
    with_state(|st| {
        if st.dropped.len() >= DROPS_MAX {
            st.dropped.remove(0);
        }
        st.dropped.push((id, key, load, Instant::now()));
    });
    true
}

// ---------------------------------------------------------------------------------------------------------------
// The skip (decision 6).

/// The cutscene manager (`[[0x143D75AE8]+8]`), when read.
fn manager() -> Option<usize> {
    let base = BASE.load(Ordering::Relaxed);
    let remo = peek::<usize>(base + crate::cutscene_watch::REMO_OFFSET);
    let man = peek::<usize>(remo + 8);
    (base != 0 && remo >= 0x10000 && man >= 0x10000).then_some(man)
}

/// The id of the scene that plays.
fn playing_id() -> Option<i32> {
    if peek::<u32>(manager()? + 0x14c) & 1 == 0 {
        return None;
    }
    crate::cutscene_watch::current_ins().ok().map(|ins| peek::<i32>(ins + crate::cutscene_watch::INS_ID))
}

/// Sets the manager's "skip" bit: what the game's skip does in solo, and what a guest's game does at the host's 0x39.
fn set_skip(man: usize) {
    let at = (man + 0x14c) as *mut u32;
    // SAFETY: the live cutscene manager's state word, on the game thread (its own skip sets the same bit).
    unsafe { at.write_volatile(at.read_volatile() | rule::SKIP_BIT) };
}

/// Whether only the follower test failed for `id` (decision 6): the manager's +0xB8, a scene, the id match and bit 1
/// (skippable), re-read here.
fn only_follower_failed(id: i32) -> bool {
    let base = BASE.load(Ordering::Relaxed);
    if !MATCH_OK.load(Ordering::Relaxed) || base == 0 {
        return false;
    }
    let Some(man) = manager() else { return false };
    if peek::<u64>(man + 0xb8) == 0 || peek::<u32>(man + 0x14c) & 2 == 0 {
        return false;
    }
    let Ok(scene) = crate::cutscene_watch::current_ins() else { return false };
    // SAFETY: the byte-checked, read-only id match with a live scene of the live manager and a local id.
    let f: extern "win64" fn(usize, *const i32) -> u8 = unsafe { std::mem::transmute(base + SCENE_MATCH_OFFSET) };
    f(scene, &id) != 0
}

/// The arguments the prompt and skip bodies forward (their `hook::RETN_ARITY` rows: rcx and rdx).
#[cfg(test)]
pub(crate) const PROMPT_FORWARDS: usize = <PromptFn as crate::hook::Arity>::ARGS;
type PromptFn = extern "win64" fn(u64, u64, u64, u64) -> u64;

fn call_two(r: &Registers, ori: usize) -> u64 {
    // SAFETY: ilhook's trampoline of the prompt check or the skip (register arguments only).
    let f: PromptFn = unsafe { std::mem::transmute(ori) };
    f(r.rcx, r.rdx, r.r8, r.r9)
}

fn prompt_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_two(r, ori);
    let answer = catch_unwind(AssertUnwindSafe(|| prompt_answer(r.rdx as usize, ret & 0xff != 0))).ok().flatten();
    match answer {
        Some(a) => ((ret & !0xff) | u64::from(a)) as usize,
        None => ret as usize,
    }
}

fn prompt_answer(id_at: usize, vanilla: bool) -> Option<bool> {
    if id_at < 0x10000 {
        return None;
    }
    // The key guide asks for -1, the current scene.
    let id = peek::<i32>(id_at);
    if let Some(own) = own_scene_now(id) {
        if vanilla {
            return None;
        }
        let answer = rule::prompt(Role::Guest, true, only_follower_failed(id));
        if answer == Some(true) && once_per_scene(own) {
            skip_line(|| format!("boss_intro: skip prompt given to this player for its own scene {own}"));
        }
        return answer;
    }
    if !rule_on() {
        return None;
    }
    match lobby() {
        Some(LobbyState::Client) => {
            let controller = with_state(|st| st.mine.is_some_and(|m| m.cutscene == id || id == -1)).unwrap_or(false);
            if vanilla || !controller {
                return None;
            }
            let answer = rule::prompt(Role::Guest, true, only_follower_failed(id));
            if answer == Some(true) && once_per_scene(id) {
                skip_line(|| format!("boss_intro: skip prompt given to this walker for {id}"));
            }
            answer
        }
        Some(LobbyState::Host) => {
            let controlled = with_state(|st| st.control.is_some_and(|c| c.cutscene == id || id == -1)).unwrap_or(false);
            let answer = rule::prompt(Role::Host, controlled, false);
            if answer.is_some() && vanilla && once_per_scene(id) {
                skip_line(|| format!("boss_intro: skip prompt withheld from the host for {id}"));
            }
            answer
        }
        _ => None,
    }
}

/// This guest's own rest scene, when `id` (-1: the current scene) names it.
fn own_scene_now(id: i32) -> Option<i32> {
    crate::cutscene_watch::own_scene_playing().filter(|own| id == *own || (id == -1 && playing_id() == Some(*own)))
}

static PROMPT_SAID: AtomicU32 = AtomicU32::new(0);

fn once_per_scene(id: i32) -> bool {
    PROMPT_SAID.swap(id as u32, Ordering::Relaxed) != id as u32
}

fn skip_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let _ = catch_unwind(AssertUnwindSafe(|| crate::cutscene_watch::log_skip(regs)));
    if !OWN_SKIP.load(Ordering::Relaxed) {
        let _ = catch_unwind(AssertUnwindSafe(|| on_press(r.rdx as usize, r.rsp as usize)));
    }
    call_two(r, ori) as usize
}

/// A skip press on this game: this guest's own rest scene is skipped here; a walker guest's press for its scene goes to the
/// host (kind 63). The skip key asks with -1, the current scene (`0x1408BDC9C`).
fn on_press(id_at: usize, rsp: usize) {
    if id_at < 0x10000 || crate::cutscene_watch::skip_is_map_exit(rsp) {
        return;
    }
    let id = peek::<i32>(id_at);
    if let Some(own) = own_scene_now(id) {
        // As the game's skip outside a session: the scene can be skipped now. Its own call after this one only marks a guest's
        // scene; out of the session it sets the same bit itself.
        if only_follower_failed(id)
            && let Some(man) = manager()
        {
            set_skip(man);
            crate::cutscene_watch::own_line(|| format!("skip by this player ({own})"));
        }
        return;
    }
    if !rule_on() || lobby() != Some(LobbyState::Client) {
        return;
    }
    let id = if id == -1 { playing_id().unwrap_or(-1) } else { id };
    let mine = with_state(|st| match st.mine.as_mut() {
        Some(m) if m.cutscene == id && m.pressed.is_none() => {
            m.pressed = Some(Instant::now());
            true
        }
        _ => false,
    })
    .unwrap_or(false);
    if mine {
        crate::progress::report(KIND_SCENE_SKIP, id as u32, "skip1".to_string());
        skip_line(|| format!("boss_intro: this player skipped {id} - host told"));
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Progress words (flag_sync's dispatch, game thread).

pub(crate) fn on_progress(from: u64, kind: u8, id: u32, who: &str) {
    let _ = catch_unwind(AssertUnwindSafe(|| match kind {
        KIND_INTRO_NOTICE => on_notice(from, id, who),
        KIND_SCENE_SKIP => on_skip_word(from, id),
        KIND_SCENE_PHASE => on_phase(from, id, who),
        KIND_BOSS_STARTS => on_starts(from, who),
        _ => note_line(|| format!("boss_intro: far fight word from {} ignored (far_boss_on_guest is reserved in this build)", peer_tag(from))),
    }));
}

fn on_notice(from: u64, event: u32, who: &str) {
    let Some(n) = rule::parse_notice(who) else { return };
    let me = crate::steam::self_steam_id();
    with_state(|st| {
        st.host_id = from;
        if st.notices.len() >= NOTICES_MAX {
            st.notices.remove(0);
        }
        st.notices.push((event, n, Instant::now()));
        if Some(n.walker) == me && rule_on() {
            st.mine = Some(MyControl { event, cutscene: n.cutscene, at: Instant::now(), playing_seen: false, pressed: None, skip_seen: false, fallback_done: false });
            let block = st.host_starts.as_ref().and_then(|(list, _)| list.iter().find(|(e, _)| *e == event).map(|(_, b)| *b)).unwrap_or(0);
            st.walked = Some(Walked { event, block, load: crate::world_load::seq(), far: !n.host_sees, said_left: false });
        }
    });
    if Some(n.walker) == me {
        note_line(|| {
            format!("boss_intro: notice for event {event} cutscene {}: this player walked in; the host {}", n.cutscene, if n.host_sees { "watches it" } else { "is far (held)" })
        });
    }
}

fn on_skip_word(from: u64, id: u32) {
    let id = id as i32;
    let Some((from_walker, open)) = with_state(|st| match st.control {
        Some(c) if c.cutscene == id => (c.walker == from, true),
        _ => (false, false),
    }) else {
        return;
    };
    let act = rule::skip_act(from_walker, open, playing_id() == Some(id));
    match act {
        SkipAct::Refuse => skip_line(|| format!("boss_intro: skip from {} for {id} - refused (not the walker of an open intro)", peer_tag(from))),
        SkipAct::CallSkip => {
            with_state(|st| {
                st.pending_skip = Some(id);
                if let Some(c) = st.control.as_mut() {
                    c.skip_since = Some(Instant::now());
                }
            });
        }
        SkipAct::Send39 => {
            let sent = broadcast(MSG_SKIP, id);
            with_state(|st| {
                if let Some(c) = st.control.as_mut() {
                    c.skip_since = Some(Instant::now());
                }
            });
            skip_line(|| format!("boss_intro: skip from {} for {id} - {}", peer_tag(from), if sent { "0x39 sent" } else { "refused (the send did not run)" }));
        }
    }
}

fn on_phase(from: u64, event: u32, who: &str) {
    let Some(p) = rule::parse_phase(who) else { return };
    let lag = with_state_wait(|st| {
        let h = st.hold.as_mut().filter(|h| h.walker == from && h.id == event)?;
        match p {
            Phase::Started => h.started = true,
            Phase::Ended { .. } => h.ended = true,
        }
        h.sent_at.map(|t| t.elapsed())
    })
    .flatten();
    let lag = lag.map_or(String::new(), |d| format!(" ({} ms after the host's 0x68)", d.as_millis()));
    note_line(|| format!("boss_intro: scene phase from {} for event {event}: {}{lag}", peer_tag(from), rule::phase_text(p)));
}

fn on_starts(from: u64, who: &str) {
    let Some((list, host_block)) = rule::parse_starts(who) else { return };
    with_state(|st| {
        st.host_id = from;
        st.host_starts = Some((list, Instant::now()));
        if let Some(b) = host_block {
            st.host_block = Some((b, Instant::now()));
        }
    });
}

/// The host's map block as its start list last said (kind 65: sent on change and every 30 s); None: no fresh word.
pub(crate) fn host_block() -> Option<u32> {
    with_state(|st| st.host_block.filter(|(_, at)| at.elapsed() <= KEEP).map(|(b, _)| b)).flatten().filter(|b| *b != 0)
}

// ---------------------------------------------------------------------------------------------------------------
// The refusal (decision 7's last resort), from solo_feel's guest-first fog.

/// Whether a guest's first walk into this boss fog is refused: the host has not loaded its block (by the host's running
/// boss starts and its place). Shows the message once per fog block and load (and [`REFUSE_EVERY`]).
pub(crate) fn refuse_fog(event: usize) -> bool {
    if !far_none_on() || lobby() != Some(LobbyState::Client) {
        return false;
    }
    let fog_block = peek::<u32>(event + 0x7c);
    let Some((host, starts, listed_block)) = with_state(|st| {
        (st.host_id, st.host_starts.as_ref().map(|(l, _)| l.clone()), st.host_block.filter(|(_, at)| at.elapsed() <= KEEP).map(|(b, _)| b))
    }) else {
        return false;
    };
    if host == 0 {
        return false;
    }
    let host_caps = crate::combat_caps::peer_caps(host);
    // Review fix: the host's block from its start list (sent on change and every 30 s), else its place message (sent
    // only around deaths).
    let host_block = listed_block.or_else(|| crate::respawn_target::spot_from(host).filter(|(_, at)| at.elapsed() <= KEEP).map(|(s, _)| s.block));
    if !rule::refuse_walk(true, host_caps, starts.as_deref(), host_block, fog_block) {
        return false;
    }
    let load = crate::world_load::seq();
    let show = with_state(|st| {
        st.refused.retain(|r| r.1 == load && r.2.elapsed() < REFUSE_EVERY);
        let new = !st.refused.iter().any(|r| r.0 == fog_block);
        if new && st.refused.len() < 16 {
            st.refused.push((fog_block, load, Instant::now()));
        }
        new
    })
    .unwrap_or(false);
    if show {
        crate::coop_messages::show(REFUSAL_TEXT);
        decision_line(|| {
            format!(
                "boss_intro: far fight block {fog_block:#x}: refused (the host's block {} has not loaded it; far_boss_on_guest is reserved) - vanilla phantom fog",
                host_block.map_or("?".to_string(), |b| format!("{b:#x}"))
            )
        });
    }
    true
}

// ---------------------------------------------------------------------------------------------------------------
// Boss bars, fight terms (decisions 8 and 11), from boss_rules.

/// Whether a boss bar of the block `block` belongs to a fight this host was judged far from and has not entered by its
/// own fog (decision 8): counted elsewhere.
/// Review fix: `boss` is the bar's boss character (boss_rules' lookup, when found): the host counts as entered once its
/// own block is in the fight's chunk and its body comes within [`rule::ENTER_M`] of the boss (kept for the load), so a
/// host that walks through the fog to help fights with its bar counting.
pub(crate) fn bar_elsewhere(block: u32, boss: Option<usize>) -> bool {
    if !far_none_on() {
        return false;
    }
    let load = crate::world_load::seq();
    let Some(Some(id)) = with_state(|st| {
        let f = st.far_here.as_mut().filter(|f| f.load == load && f.block == block)?;
        f.bar_seen = Some(Instant::now());
        (!f.entered).then_some(f.id)
    }) else {
        return false;
    };
    let own = own_view();
    let in_chunk = own.is_some_and(|(b, _)| nearby::same_chunk(b, block));
    let dist = own.and_then(|(_, p)| p).zip(boss.and_then(chr_position)).map(|(a, b)| nearby::distance(a, b));
    let entered = rule::entered_by(in_chunk, dist);
    let Some(Some(first)) = with_state(|st| {
        let f = st.far_here.as_mut().filter(|f| f.load == load && f.block == block)?;
        if entered {
            f.entered = true;
        }
        if !rule::far_fight_term(true, f.entered) {
            return Some(None);
        }
        let first = !f.said;
        f.said = true;
        Some(Some(first))
    })
    .flatten() else {
        if entered {
            note_line(|| format!("boss_intro: host entered far fight {id} ({:.1} m from the boss) - its bar counts again", dist.unwrap_or(0.0)));
        }
        return false;
    };
    if first {
        note_line(|| format!("boss_rules: bar of far fight {id} counted elsewhere"));
    }
    true
}

/// A character's physics position (the game's lookup returned it this frame; read only while its modules are wired).
fn chr_position(addr: usize) -> Option<[f32; 3]> {
    if addr < 0x10000 {
        return None;
    }
    // SAFETY: a ChrIns boss_rules' lookup returned this frame, on the game thread; its modules are read only when its
    // active flag says they are wired (as horse_watch's character reads).
    unsafe {
        let chr = &*(addr as *const eldenring::cs::ChrIns);
        chr.chr_flags1c8.is_active().then(|| {
            let p = chr.modules.physics.position;
            [p.0, p.1, p.2]
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Per frame (game thread).

pub fn tick() {
    FRAME.fetch_add(1, Ordering::Relaxed);
    let _ = catch_unwind(AssertUnwindSafe(work));
}

fn work() {
    if BASE.load(Ordering::Relaxed) == 0 {
        return;
    }
    let lobby = lobby();
    let load = crate::world_load::seq();
    // Forget what belongs to an earlier load (a hold of a freed event, drops, the far fight's bar).
    let never_resumed = with_state(|st| {
        if st.hold.is_some_and(|h| h.load != load) {
            st.hold = None;
            set_hold_atomic(None);
        }
        // Review fix: a drop is kept for its whole load (its own 2002 may come much later).
        st.dropped.retain(|d| rule::keep_drop(d.2, load));
        st.notices.retain(|n| n.2.elapsed() <= KEEP);
        if st.far_here.is_some_and(|f| f.load != load) {
            st.far_here = None;
        }
        if st.walked.is_some_and(|w| w.load != load) {
            st.walked = None;
        }
        st.own_walks.retain(|w| w.1 == load);
        st.decisions.retain(|d| d.load == load);
        let old: Vec<u32> = st.queued.iter().filter(|q| q.2 == load && q.3.elapsed() > KEEP).map(|q| q.0).collect();
        st.queued.retain(|q| q.2 == load && q.3.elapsed() <= KEEP);
        old
    })
    .unwrap_or_default();
    for id in never_resumed {
        note_line(|| format!("boss_intro: 0x68 for {id} queued with no wait - no wait stored within {} s", KEEP.as_secs()));
    }
    match lobby {
        Some(LobbyState::Host) => host_work(load),
        Some(LobbyState::Client) => guest_work(),
        _ => {
            with_state(|st| *st = Intro::default());
            set_hold_atomic(None);
        }
    }
}

/// The host-far hold's early 0x66 (review fix, [`rule::end_early`]): once the walker's scene has started.
fn end_word_due() {
    let due = with_state(|st| {
        let h = st.hold.as_mut().filter(|h| rule::end_early(h.started, h.end_sent))?;
        h.end_sent = true;
        Some(h.cutscene)
    })
    .flatten();
    if let Some(cutscene) = due {
        let sent = broadcast(MSG_END, cutscene);
        note_line(|| {
            format!(
                "boss_intro: host far - 0x66 {cutscene} {} at the walker's scene start (frees its follower end; the start stays held)",
                if sent { "sent" } else { "not sent (the send did not run)" }
            )
        });
    }
}

/// Decision 9 on the host by its own reads (review fix, [`rule::absent_walker_wipe`]): the walker of a fight this host
/// was judged far from died while that fight's bar was up here, the host not in it and no other player alive -> the
/// kind 51 notice naming that walker, once per death.
fn absent_walker_check() {
    if !crate::solo_rules::live_wipe_reset_first() || !crate::boss_rules::in_session_now() {
        return;
    }
    let load = crate::world_load::seq();
    let Some(Some((id, block, walker, entered, bar_up, sent))) = with_state(|st| {
        st.far_here
            .filter(|f| f.load == load)
            .map(|f| (f.id, f.block, f.walker, f.entered, f.bar_seen.is_some_and(|t| t.elapsed() <= BAR_RECENT), f.absent_sent))
    }) else {
        return;
    };
    let copy = copy_of(walker);
    let dead = copy.is_some_and(|c| !c.alive);
    if !dead {
        if sent {
            with_state(|st| {
                if let Some(f) = st.far_here.as_mut() {
                    f.absent_sent = false;
                }
            });
        }
        return;
    }
    let others = crate::boss_rules::others_alive();
    let fight = crate::boss_rules::fight_on();
    if sent || !bar_up || !rule::absent_walker_wipe(true, entered, fight, dead, others) {
        return;
    }
    with_state_wait(|st| {
        if let Some(f) = st.far_here.as_mut() {
            f.absent_sent = true;
        }
    });
    let text = rule::absent_text(&unseamless_core::wipe::blocks_text(&[block]), walker);
    crate::progress::report(crate::boss_rules::KIND_DEATH_RESET, block, text);
    log::info!("boss_rules: absent-fight wipe confirmed for {} (host not in fight {id}, block {block:#x}) - notice sent", peer_tag(walker));
}

/// The spec's log list: boss_watch's target and anim line once a second for [`PROBE_LINES`] s after a guest start.
fn probe_step() {
    let due = with_state(|st| {
        let (since, n) = st.probe?;
        if n >= PROBE_LINES {
            st.probe = None;
            return None;
        }
        if since.elapsed() < Duration::from_secs(u64::from(n)) {
            return None;
        }
        st.probe = Some((since, n + 1));
        Some(n + 1)
    })
    .flatten();
    if let Some(n) = due {
        crate::boss_watch::guest_start_line(n, PROBE_LINES);
    }
}

/// Decision 11's fallback on the walker guest: the host's game ran the boss after its hold and the host's block no
/// longer holds the fight's block -> told once ("The host left this area - the boss fight ended") and logged. The boss
/// goes with the block (the game's own unload); nothing is forced here.
fn host_left_check() {
    let fight = crate::boss_rules::fight_on();
    let load = crate::world_load::seq();
    let left = with_state(|st| {
        let host_block = st.host_block.filter(|(_, at)| at.elapsed() <= KEEP).map(|(b, _)| b);
        let w = st.walked.as_mut().filter(|w| w.load == load && !w.said_left && w.block != 0)?;
        if !rule::host_left(w.far, fight, host_block, w.block) {
            return None;
        }
        w.said_left = true;
        Some((w.event, w.block, host_block.unwrap_or(0)))
    })
    .flatten();
    if let Some((event, block, host)) = left {
        crate::coop_messages::show(HOST_LEFT_TEXT);
        log::info!("boss_intro: far fight {event} block {block:#x}: ended (left) - the host's block {host:#x} no longer holds it; told this player");
    }
}

fn host_work(load: u32) {
    end_word_due();
    absent_walker_check();
    probe_step();
    // The walker's skip, on the game thread.
    if let Some(id) = with_state(|st| st.pending_skip.take()).flatten() {
        let called = call_own_skip(id);
        skip_line(|| format!("boss_intro: skip from the walker for {id} - {}", if called { "host skip called" } else { "refused (no manager)" }));
    }
    // The control's end: the prompt comes back (decision 6).
    let playing = crate::cutscene_watch::playing();
    let back = with_state(|st| {
        let c = st.control.as_mut()?;
        if playing_id() == Some(c.cutscene) {
            c.played = true;
        }
        let gone = copy_of(c.walker).is_none_or(|v| !v.alive);
        let ended = if c.host_plays {
            (c.played && !playing) || (!c.played && c.since.elapsed() >= CONTROL_NO_SCENE)
        } else {
            !st.hold.is_some_and(|h| h.cutscene == c.cutscene)
        } || c.since.elapsed() >= CONTROL_MAX;
        let unanswered = c.skip_since.map(|s| s.elapsed());
        let why = if gone {
            "the walker left or died"
        } else if ended {
            "the scene ended"
        } else {
            "no ack in 2 s"
        };
        let cutscene = c.cutscene;
        rule::prompt_back(gone, ended, unanswered).then(|| {
            st.control = None;
            (cutscene, why)
        })
    })
    .flatten();
    if let Some((id, why)) = back {
        skip_line(|| format!("boss_intro: skip prompt given back ({why}) for {id}"));
    }
    // The running boss starts and this host's own block (review fix), to guests offering the capability.
    let now = Instant::now();
    let own_block = own_view().map(|(b, _)| b);
    let due = with_state(|st| {
        let mut list: Vec<(u32, u32)> =
            st.starts.iter().filter(|(_, (_, at, l))| *l == load && at.elapsed() <= START_RECENT).map(|(id, (b, _, _))| (*id, *b)).collect();
        list.sort_unstable();
        st.starts.retain(|_, (_, at, _)| at.elapsed() <= KEEP);
        // The host's block rides in the list's key (sent on change, at most every STARTS_EVERY).
        let mut keyed = list.clone();
        keyed.push((u32::MAX, own_block.unwrap_or(0)));
        let send = match &st.starts_sent {
            Some((last, at)) => (now.duration_since(*at) >= STARTS_EVERY && *last != keyed) || now.duration_since(*at) >= STARTS_AGAIN,
            None => true,
        };
        send.then(|| {
            st.starts_sent = Some((keyed, now));
            list
        })
    })
    .flatten();
    if let Some(list) = due
        && far_none_on()
        && crate::combat_caps::every_peer_offers(caps::INTRO_WALKER)
    {
        crate::progress::report(KIND_BOSS_STARTS, load, rule::starts_text(&list, own_block));
    }
}

/// The host's own skip of `id` (its master sync sets 0x200 and sends 0x39).
fn call_own_skip(id: i32) -> bool {
    let base = BASE.load(Ordering::Relaxed);
    let remo = peek::<usize>(base + crate::cutscene_watch::REMO_OFFSET);
    if base == 0 || remo < 0x10000 || manager().is_none() {
        return false;
    }
    OWN_SKIP.store(true, Ordering::Relaxed);
    // SAFETY: the byte-checked skip (our own hook on it only logs this call), on the game thread, with the live
    // cutscene singleton and a local id.
    let f: extern "win64" fn(usize, *const i32) -> u8 = unsafe { std::mem::transmute(base + SKIP_PRESS_OFFSET) };
    f(remo, &id);
    OWN_SKIP.store(false, Ordering::Relaxed);
    true
}

fn guest_work() {
    host_left_check();
    let playing = crate::cutscene_watch::playing();
    let bits = manager().map(|m| peek::<u32>(m + 0x14c));
    let mut phase: Option<(u32, Phase)> = None;
    let mut fallback: Option<(i32, Duration)> = None;
    let mut done = false;
    with_state(|st| {
        let Some(m) = st.mine.as_mut() else { return };
        if playing && !m.playing_seen {
            m.playing_seen = true;
            phase = Some((m.event, Phase::Started));
        }
        if bits.is_some_and(|b| b & rule::SKIP_BIT != 0) {
            m.skip_seen = true;
        }
        if let Some(at) = m.pressed
            && !m.fallback_done
            && rule::skip_fallback(at.elapsed(), m.skip_seen, playing)
        {
            m.fallback_done = true;
            fallback = Some((m.cutscene, at.elapsed()));
        }
        if m.playing_seen && !playing {
            phase = Some((m.event, Phase::Ended { skipped: m.pressed.is_some() || m.skip_seen }));
            done = true;
        } else if !m.playing_seen && m.at.elapsed() >= CONTROL_NO_SCENE {
            done = true;
        }
        if done {
            st.mine = None;
        }
    });
    if let Some((event, p)) = phase {
        crate::progress::report(KIND_SCENE_PHASE, event, rule::phase_text(p).to_string());
    }
    if let Some((id, after)) = fallback
        && let Some(man) = manager()
    {
        set_skip(man);
        skip_line(|| format!("boss_intro: this player skipped {id} - no skip state after {} ms; set its own skip", after.as_millis()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The prompt and skip guards are the moved run: three plain instructions, 18 bytes, no relative operand.
    #[test]
    fn the_guards_cover_the_moved_bytes() {
        assert_eq!(PROMPT_CHECK_PROLOGUE.len(), 18);
        assert_eq!(SKIP_PRESS_PROLOGUE, PROMPT_CHECK_PROLOGUE);
        assert_eq!(CUTSCENE_EVENT_PROLOGUE.len(), 20);
        assert_eq!(HANDLER_FORWARDS, 4);
        assert_eq!(PROMPT_FORWARDS, 4);
    }

    /// Cross review of build 25: a second far hold in the same load is refused (one hold at a time); the same intro, or a
    /// hold of an older load, is not in the way.
    #[test]
    fn a_second_far_hold_waits_for_the_first() {
        assert!(second_hold_refused(Some((1, 10, 5)), (2, 20, 5)));
        assert!(second_hold_refused(Some((1, 10, 5)), (1, 11, 5)));
        assert!(!second_hold_refused(Some((1, 10, 5)), (1, 10, 5)));
        assert!(!second_hold_refused(Some((1, 10, 4)), (2, 20, 5)));
        assert!(!second_hold_refused(None, (2, 20, 5)));
        // The marker of a live hold survives a stale hold's clear.
        set_hold_atomic(Some((2, 20, 5)));
        clear_hold_atomic_for(1, 10);
        assert_eq!(HOLD_EVENT.load(Ordering::Relaxed), hold_word(2, 20));
        clear_hold_atomic_for(2, 20);
        assert_eq!(HOLD_EVENT.load(Ordering::Relaxed), u64::MAX);
    }

    /// Spec 2026-12-28/07: the two rest events never reach the branch that stores a wait for the host's 0x68, on a guest whose
    /// game reads as expected; without the reading they are not told "this is your world" at all.
    #[test]
    fn an_own_scene_never_stores_a_wait() {
        assert!(!own_scene_ready(), "nothing is hooked in a test");
        assert!(own_scene::OWN_SCENE_EVENTS.iter().all(|e| own_scene::own_scene_event(*e)));
        // A second scene is judged before the intro rules: a host with no such capability sends 950's 0x68 too.
        crate::cutscene_watch::own_scene_started(950, 60_420_005);
        assert!(second_scene(950, 60_420_005));
        assert!(!second_scene(950, 60_420_004));
        assert!(!second_scene(10_010_020, 60_420_005));
        assert_eq!(crate::cutscene_watch::own_scene_playing(), Some(60_420_005));
    }

    #[test]
    fn the_kinds_are_the_batch_numbers() {
        assert_eq!([KIND_INTRO_NOTICE, KIND_SCENE_SKIP, KIND_SCENE_PHASE, KIND_BOSS_STARTS, KIND_FAR_FIGHT], [62, 63, 64, 65, 66]);
    }
}
