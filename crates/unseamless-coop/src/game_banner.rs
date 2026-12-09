//! The game's own banners for the other players (docs/plans/2026-12-08/09-the-games-own-banners.md, owner rulings R2
//! and R3, live switches `grace_banner_near` and `boss_banner_far`, PORT item 151; built, NOT run in game).
//!
//! - R2: "If the guest/host discovers a lost grace, if the host/guest is nearby to the grace I would also like the Lost
//!   grace discovered game text to appear with the sound that normally comes after it." A partner near a grace another
//!   player discovers gets the game's LOST GRACE DISCOVERED banner (FeTextEffectParam row 11, its sound) and the
//!   place-name popup; a far one gets our text "<who> discovered <place>" as before.
//! - R3: "get rid of the defeated great enemy text prompt that we have, since the games own one appears with the sound.
//!   The other player should not have to be nearby for the regular game prompt boss defeat to appear." Our text is gone
//!   (flag_sync); a peer's boss kill that this game did not banner itself gets the game's felled banner here, with the
//!   peer's type, once the player can see it.
//!
//! Static analysis of 2.7.2.0 (read-only; research R-a to R-f in PORT item 151):
//! - every full-screen banner is a request through `0x1407676A0(_, row)`: a FeTextEffectParam lookup, then CSFeMan
//!   (`[0x143D72910]`) +0x3760 = row (`0x14076F6C0`). The front end reads the field each frame, starts its banner job
//!   and resets it to -1 (`0x1408CB0C3`); the job plays the row's `se_id` itself, so the sound comes with the request.
//!   Callers: the Lua full-screen helper (the grace touch's TextEffect, BlockClear2's felled banner, others), EMEVD,
//!   the talk command, one fixed request elsewhere. Nothing of ours hooked it before this module.
//! - `0x14080EBB0(entity)`: the grace's place-name popup (BonfireWarpParam by `bonfire_entity_id`, its text id 1).
//! - A grace's first touch raises Lua event 4079 to every game (0x0e, family 0x36, argument 1 = the grace's entity);
//!   another game only sets its touch request from it (a guest's game lights the grace silently), never the banner.
//! - A boss kill: 2003[12] maps the banner type and raises 4050 (0xFD2, argument 1 = the boss's entity, argument 2 =
//!   the felled row); BlockClear2 shows it, but BlockClear2Start returns at once for the network copy (its byte-0 test,
//!   a landmark below), so a game away from the fight shows nothing.
//!
//! This module: one observe hook on `0x1407676A0` (every request recorded: row, time, caller, ours or not; always runs
//! the original), [`request`] (only into an idle slot), the grace decisions queued by flag_sync, the boss kills seen by
//! net_trace's 0x0e hooks and progress kind [`KIND_BOSS_BANNER`]. Player-visible text only through
//! `flag_sync::show_notice` (coop_messages::show), and only for a far grace; a boss never gets our text.

use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{BonfireWarpParam, CSSessionManager, FeTextEffectParam, LobbyState, SoloParamRepository, WorldChrMan};
use ilhook::x64::{CallbackOption, HookFlags, Registers};
use unseamless_core::banners::{self, BossDrop, BossShow, GraceShow, LightSource, TouchStep};
use unseamless_core::diagnostics::peer_tag;
use unseamless_core::nearby;

/// The full-screen banner request `0x1407676A0(_, row)`; hooked (observe only) and called.
const BANNER_REQUEST_OFFSET: usize = 0x1_4076_76a0 - 0x1_4000_0000;
/// Its first four instructions, 19 bytes: every byte ilhook's jump may move (up to 14) on whole instructions; no
/// relative operand.
const BANNER_REQUEST_PROLOGUE: [u8; 19] =
    [0x40, 0x53, 0x48, 0x83, 0xEC, 0x30, 0x48, 0x8D, 0x4C, 0x24, 0x20, 0xC7, 0x44, 0x24, 0x20, 0xFF, 0xFF, 0xFF, 0xFF];
/// The grace's place-name popup `0x14080EBB0(entity)` (called, not hooked).
const BANNER_NAME_POPUP_OFFSET: usize = 0x1_4080_ebb0 - 0x1_4000_0000;
const BANNER_NAME_POPUP_PROLOGUE: [u8; 13] = [0x89, 0x4C, 0x24, 0x08, 0x48, 0x83, 0xEC, 0x38, 0x48, 0x8D, 0x54, 0x24, 0x40];
/// CSMenuMan's static pointer (what the game's callers pass in rcx; checked non-null before a request).
const BANNER_MENU_MAN_OFFSET: usize = 0x1_43d7_2840 - 0x1_4000_0000;
/// CSFeMan's static pointer (the request field's owner).
const BANNER_FE_MAN_OFFSET: usize = 0x1_43d7_2910 - 0x1_4000_0000;
/// The param repository's static pointer both called functions look their rows up in (each calls an error routine when
/// it is null, so it is checked first).
const BANNER_PARAMS_OFFSET: usize = 0x1_43d8_8f78 - 0x1_4000_0000;
/// Where the code reads the three statics above (each a `mov rcx, [rip+x]`, 48 8B 0D rel32), checked at install and by
/// check-source (STATIC_READS): the request's own CSFeMan read, its FeTextEffectParam lookup's param repository read
/// (the call at [`BANNER_LOOKUP_CALL_OFFSET`]), the Lua full-screen helper's CSMenuMan read (what the game's callers pass
/// in rcx) and the popup's CSFeMan and param repository reads. A patch that moves a static differently from the code
/// turns our calls off (a grace gets our text, a boss nothing) instead of reading a wrong global.
const BANNER_FE_MAN_READ_OFFSET: usize = 0x1_4076_76c3 - 0x1_4000_0000;
/// The request's call of its FeTextEffectParam row lookup (E8 rel32).
const BANNER_LOOKUP_CALL_OFFSET: usize = 0x1_4076_76be - 0x1_4000_0000;
const BANNER_ROW_LOOKUP_OFFSET: usize = 0x1_40d2_c410 - 0x1_4000_0000;
const BANNER_LOOKUP_PARAMS_READ_OFFSET: usize = 0x1_40d2_c43d - 0x1_4000_0000;
const BANNER_LUA_MENU_MAN_READ_OFFSET: usize = 0x1_4059_5f56 - 0x1_4000_0000;
const BANNER_POPUP_FE_MAN_READ_OFFSET: usize = 0x1_4080_ebc7 - 0x1_4000_0000;
const BANNER_POPUP_PARAMS_READ_OFFSET: usize = 0x1_40d2_8400 - 0x1_4000_0000;
/// The popup's call of its BonfireWarpParam lookup (whose param repository read is the line above).
const BANNER_POPUP_LOOKUP_CALL_OFFSET: usize = 0x1_4080_ebc2 - 0x1_4000_0000;
const BANNER_POPUP_LOOKUP_OFFSET: usize = 0x1_40d2_83e0 - 0x1_4000_0000;
/// CSFeMan's `frontend_values.full_screen_message_request_id` (-1 when idle).
const FE_REQUEST_FIELD: usize = 0x3760;
/// BlockClear2Start's test of the event's byte 0 (1: it returns at once): the network copy of a kill shows
/// no banner, which is why a far game gets nothing by itself (landmark, checked at install and by check-source).
const BANNER_KILL_COPY_TEST_OFFSET: usize = 0x1_4059_8632 - 0x1_4000_0000;
const BANNER_KILL_COPY_TEST_PROLOGUE: [u8; 6] = [0x41, 0x80, 0x38, 0x01, 0x0F, 0x84];

/// docs/plans/2026-12-09/08 decisions 1-2 (live switch `partner_touch_request`, PORT item 165): the game's grace touch
/// request. Research (static): a partner's 4079 reaches the remote touch handler `0x14059D570`, which sets the request
/// only when `0x140593A90` passes (CSSessionManager +0xC lobby state == 6, Client: a host fails, r1) through the thunk
/// `0x1405963D0` -> `0x1401C9C60`, which only writes the request word `[0x143D61EAC]` (r2: no send, no banner). Every
/// frame the grace manager's update (`0x1401CDBF0` -> `0x1401C9C90`) copies that word to the latch `[0x143D61EB0]` and
/// clears it; each grace's `CSLuaEventConditionBonfire::check_condition` (`0x1405AB070`) lights its own entity when the
/// latch names it (`0x1401C9B30` -> `0x1401CA3E0`: the list entry, created when missing) and writes the entry's usable
/// and level bytes (+0x11, +0x12) from its own reads (`0x1401CA490`) - the bytes env 37/38 return (r4). So the request
/// lights a grace on any game the way a Client's game lights the host's discovery (r3, INFERRED from that branch: no
/// second discovery later), but only while that grace's check runs (its block loaded).
const GRACE_TOUCH_SET_OFFSET: usize = 0x1_401c_9c60 - 0x1_4000_0000;
/// `mov eax,[rcx]; mov [rip+rel32],eax; ret` (the rel32 names the request word).
const GRACE_TOUCH_SET_PROLOGUE: [u8; 9] = [0x8B, 0x01, 0x89, 0x05, 0x44, 0x82, 0xB9, 0x03, 0xC3];
/// The game's thunk the remote touch handler calls (`mov rcx, rdx; jmp` the setter): a landmark that the setter is
/// still the request's.
const GRACE_TOUCH_THUNK_OFFSET: usize = 0x1_4059_63d0 - 0x1_4000_0000;
const GRACE_TOUCH_THUNK_PROLOGUE: [u8; 8] = [0x48, 0x8B, 0xCA, 0xE9, 0x88, 0x38, 0xC3, 0xFF];
/// The request word (0 when none this frame).
const GRACE_TOUCH_WORD_OFFSET: usize = 0x1_43d6_1eac - 0x1_4000_0000;
/// The grace touch lines' cap (per session).
static TOUCH_REQ_LINES: AtomicU32 = AtomicU32::new(0);
const TOUCH_REQ_LINES_MAX: u32 = 40;
/// The touch request reads as charted.
static TOUCH_CALLABLE: AtomicBool = AtomicBool::new(false);
/// How often the pending partner touches look at the loaded blocks.
const TOUCH_CHECK_EVERY: Duration = Duration::from_millis(250);

/// A partner's grace touch waiting for its grace's block (decisions 1-2).
#[derive(Clone, Copy, Debug)]
struct PartnerTouch {
    entity: u32,
    tries: u8,
    /// When its "waits" line was written (once per touch).
    said_wait: bool,
}

/// A requested grace's list entry, read back after [`banners::TOUCH_READBACK`].
#[derive(Clone, Copy, Debug)]
struct TouchReadback {
    entity: u32,
    flag: u32,
    at: Instant,
    tries: u8,
}

/// Progress kind 68: this game's own boss kill (`id` = the boss flag, `who` = "type|entity|block"). A build 24 game
/// logs it as an unknown kind (three lines) and ignores it.
pub(crate) const KIND_BOSS_BANNER: u8 = 68;

/// Return addresses (rva) of the request's known callers, for the log.
const RET_GRACE_TEXT_EFFECT: usize = 0x59_D5D9;
const RET_BLOCK_CLEAR: [usize; 2] = [0x59_83F0, 0x59_8444];
const RET_EMEVD: usize = 0x57_21C3;
const RET_TALK: usize = 0xEA_A0A5;

static BASE: AtomicUsize = AtomicUsize::new(0);
/// The observe hook is in.
static HOOKED: AtomicBool = AtomicBool::new(false);
/// The request (and the name popup) read as charted: our calls may be made.
static CALLABLE: AtomicBool = AtomicBool::new(false);
static NAME_CALLABLE: AtomicBool = AtomicBool::new(false);
/// The boot line about FeTextEffectParam was written.
static PARAMS_SAID: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// Set around our own call of the request: the hook records it as ours.
    static OURS: Cell<bool> = const { Cell::new(false) };
}

/// One request the observe hook saw.
#[derive(Clone, Copy, Debug)]
struct Req {
    row: i32,
    at: Instant,
    caller: usize,
    ours: bool,
}

static REQS: Mutex<VecDeque<Req>> = Mutex::new(VecDeque::new());
const REQS_MAX: usize = 32;
/// The hook's own lines, waiting for the frame tick (no log call inside the hooked function).
static REQ_LINES: Mutex<Vec<Req>> = Mutex::new(Vec::new());

/// One grace touch event (4079) seen in or out.
#[derive(Clone, Copy, Debug)]
struct Touch {
    own: bool,
    entity: u32,
    at: Instant,
}
static TOUCHES: Mutex<VecDeque<Touch>> = Mutex::new(VecDeque::new());
const TOUCHES_MAX: usize = 16;
/// The touches whose first line per session is still to be written (row lookup on the frame tick).
static TOUCH_LINES: Mutex<Vec<Touch>> = Mutex::new(Vec::new());
static TOUCH_FIRST: [AtomicBool; 2] = [const { AtomicBool::new(false) }, const { AtomicBool::new(false) }];

/// docs/plans/2026-12-09b/09 decision 1 (PORT item 178, under `partner_touch_request`): this player's interact presses
/// at a grace (its entity, when), newest last, handed over by leave_watch's press probe on the frame tick.
static PRESSES: Mutex<VecDeque<(u32, Instant)>> = Mutex::new(VecDeque::new());
const PRESSES_MAX: usize = 8;
const PRESS_KEEP: Duration = Duration::from_secs(5);

/// leave_watch's press probe: an interact press within reach of grace `entity` (frame tick).
pub(crate) fn note_press(entity: u32, at: Instant) {
    if entity == 0 {
        return;
    }
    if let Ok(mut q) = PRESSES.try_lock() {
        q.retain(|(_, t)| at.saturating_duration_since(*t) < PRESS_KEEP);
        if q.len() >= PRESSES_MAX {
            q.pop_front();
        }
        q.push_back((entity, at));
    }
}

/// This player's last kept press at grace `entity` (when).
fn last_press(entity: u32, now: Instant) -> Option<Instant> {
    let q = PRESSES.try_lock().ok()?;
    q.iter().rev().find(|(e, t)| entity != 0 && *e == entity && now.saturating_duration_since(*t) < PRESS_KEEP).map(|(_, t)| *t)
}

/// The first own touch of grace `entity` at or after `from` (when).
fn own_touch_since(entity: u32, from: Instant) -> Option<Instant> {
    let q = TOUCHES.try_lock().ok()?;
    q.iter().filter(|t| t.own && (t.entity == entity || t.entity == 0) && t.at >= from).map(|t| t.at).min()
}

/// One boss kill event (0xFD2) seen in or out, or a kind 68.
#[derive(Clone, Debug)]
struct Kill {
    peer: u64,
    entity: u32,
    row: i32,
    at: Instant,
    via: &'static str,
}
static KILLS_IN: Mutex<Vec<Kill>> = Mutex::new(Vec::new());
/// This game's own kill events, newest last (kind 68 and the "near a kill" window).
static OWN_KILLS: Mutex<VecDeque<Kill>> = Mutex::new(VecDeque::new());
/// The kill events seen (own or peer, 0x0e or kind 68): (boss entity, when), newest last (research R-f: a felled row
/// counts as a boss's banner only near a kill event of that boss).
static KILL_EVENTS: Mutex<VecDeque<(u32, Instant)>> = Mutex::new(VecDeque::new());
const KILL_EVENTS_MAX: usize = 16;

fn note_kill_event(entity: u32, at: Instant) {
    if let Ok(mut q) = KILL_EVENTS.try_lock() {
        if q.len() >= KILL_EVENTS_MAX {
            q.pop_front();
        }
        q.push_back((entity, at));
    }
}

/// A peer's kill waiting for its decision.
struct PendingKill {
    kill: Kill,
    waits_said: bool,
}

/// What this game did with a peer's kill: our request, for the double-banner line.
struct OursShown {
    entity: u32,
    at: Instant,
    said: bool,
}

/// A partner's grace discovery waiting for its decision (decisions 2 and 3).
struct GracePending {
    flag: u32,
    from: u64,
    who: String,
    at: Instant,
    lit_before: bool,
    trying: Option<(Instant, u32)>,
    /// Spec 2026-12-09b/09: the own press this report waited on (its waiting line was written).
    waited_on: Option<Instant>,
}

/// What [`decide_grace`] made of a discovery.
enum Decided {
    /// Shown as text or skipped.
    Done,
    /// The game's banner for this grace entity.
    Banner(u32),
    /// Spec 2026-12-09b/09: waiting for this game's own touch after a recent own press.
    Wait,
}

#[derive(Default)]
struct State {
    session: bool,
    kills: banners::Kills,
    pending: Vec<PendingKill>,
    shown: Vec<OursShown>,
    graces: Vec<GracePending>,
    announced: HashMap<u32, Instant>,
    lit_here: HashMap<u32, (Instant, LightSource)>,
    watch: Option<SlotWatch>,
    /// Spec 2026-12-09/08 decision 3: our text after a near banner (when, flag, who).
    texts_after: Vec<(Instant, u32, String)>,
    /// Same spec, decisions 1-2: the partner touches seen up to this time, waiting ones, requested ones, read-backs.
    touch_scan_at: Option<Instant>,
    touch_pending: Vec<PartnerTouch>,
    touch_done: HashSet<u32>,
    touch_check_at: Option<Instant>,
    touch_readbacks: Vec<TouchReadback>,
}

/// Our request's slot, watched for a few frames.
struct SlotWatch {
    row: i32,
    before: i32,
    at: Instant,
    frames: u32,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

/// Line caps (per session).
static GRACE_LINES: AtomicU32 = AtomicU32::new(0);
static BOSS_LINES: AtomicU32 = AtomicU32::new(0);
static REQ_LOGS: AtomicU32 = AtomicU32::new(0);
static KILL_EVENT_LINES: AtomicU32 = AtomicU32::new(0);
const LINES_MAX: u32 = 50;

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass static pointers of the image and fields of live game objects they found non-null.
    unsafe { (addr as *const T).read_volatile() }
}

fn code_reads(site: usize, expected: &[u8]) -> bool {
    // The game's bytes, read through every hook and patch this mod placed (spec 07, PORT item 149; build 25 merge).
    crate::patch::code_matches(site, expected)
}

/// The target of a `mov rcx, [rip+rel32]` (48 8B 0D) whose seven bytes are `code` at image offset `at`, or None.
fn rip_load_target(code: [u8; 7], at: usize) -> Option<usize> {
    if code[..3] != [0x48, 0x8B, 0x0D] {
        return None;
    }
    let rel = i32::from_le_bytes([code[3], code[4], code[5], code[6]]);
    (at + 7).checked_add_signed(rel as isize)
}

/// The target of an `E8 rel32` call whose five bytes are `code` at image offset `at`, or None.
fn call_target(code: [u8; 5], at: usize) -> Option<usize> {
    if code[0] != 0xE8 {
        return None;
    }
    let rel = i32::from_le_bytes([code[1], code[2], code[3], code[4]]);
    (at + 5).checked_add_signed(rel as isize)
}

/// Whether the code at image offset `at` loads the static at image offset `global` into rcx.
fn reads_static(base: usize, at: usize, global: usize) -> bool {
    let code: [u8; 7] = std::array::from_fn(|i| peek::<u8>(base + at + i));
    rip_load_target(code, at) == Some(global)
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.try_lock().ok().map(|mut g| f(g.get_or_insert_with(State::default)))
}

/// The caller's name for the log.
fn caller_name(rva: usize) -> &'static str {
    match rva {
        RET_GRACE_TEXT_EFFECT => "Lua TextEffect",
        r if RET_BLOCK_CLEAR.contains(&r) => "Lua BlockClear2",
        RET_EMEVD => "EMEVD",
        RET_TALK => "talk command",
        _ => "other",
    }
}

/// Install the observe hook and check the called functions (boot, with `gameplay.solo_rules`).
pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let site = base + BANNER_REQUEST_OFFSET;
    let request_ok = code_reads(site, &BANNER_REQUEST_PROLOGUE);
    let name_ok = code_reads(base + BANNER_NAME_POPUP_OFFSET, &BANNER_NAME_POPUP_PROLOGUE);
    let copy_test = code_reads(base + BANNER_KILL_COPY_TEST_OFFSET, &BANNER_KILL_COPY_TEST_PROLOGUE);
    // The statics our null checks and slot read use must be the ones the called code reads.
    let lookup: [u8; 5] = std::array::from_fn(|i| peek::<u8>(base + BANNER_LOOKUP_CALL_OFFSET + i));
    let statics_ok = reads_static(base, BANNER_FE_MAN_READ_OFFSET, BANNER_FE_MAN_OFFSET)
        && call_target(lookup, BANNER_LOOKUP_CALL_OFFSET) == Some(BANNER_ROW_LOOKUP_OFFSET)
        && reads_static(base, BANNER_LOOKUP_PARAMS_READ_OFFSET, BANNER_PARAMS_OFFSET)
        && reads_static(base, BANNER_LUA_MENU_MAN_READ_OFFSET, BANNER_MENU_MAN_OFFSET);
    let popup_lookup: [u8; 5] = std::array::from_fn(|i| peek::<u8>(base + BANNER_POPUP_LOOKUP_CALL_OFFSET + i));
    let popup_statics_ok = reads_static(base, BANNER_POPUP_FE_MAN_READ_OFFSET, BANNER_FE_MAN_OFFSET)
        && call_target(popup_lookup, BANNER_POPUP_LOOKUP_CALL_OFFSET) == Some(BANNER_POPUP_LOOKUP_OFFSET)
        && reads_static(base, BANNER_POPUP_PARAMS_READ_OFFSET, BANNER_PARAMS_OFFSET);
    CALLABLE.store(request_ok && statics_ok, Ordering::Relaxed);
    // Spec 2026-12-09/08: the touch request's setter and the game's own thunk to it.
    let touch_ok = code_reads(base + GRACE_TOUCH_SET_OFFSET, &GRACE_TOUCH_SET_PROLOGUE) && code_reads(base + GRACE_TOUCH_THUNK_OFFSET, &GRACE_TOUCH_THUNK_PROLOGUE);
    TOUCH_CALLABLE.store(touch_ok, Ordering::Relaxed);
    log::info!(
        "grace_touch: the game's touch request {} (partner_touch_request {})",
        if touch_ok { "reads as charted" } else { "DOES NOT read as charted (a partner's touch is never requested here: build 25)" },
        if crate::solo_rules::live_partner_touch_request() { "on" } else { "off" }
    );
    NAME_CALLABLE.store(request_ok && statics_ok && name_ok && popup_statics_ok, Ordering::Relaxed);
    log::info!(
        "game_banner: the banner request {} at {site:#x}, its statics {}, the place-name popup {}, the kill copy's no-banner test {}",
        if request_ok { "reads as charted" } else { "DOES NOT read as charted (no banner from us this session: a grace gets our text, a boss nothing)" },
        if statics_ok { "read as charted" } else { "DO NOT read as charted (no banner from us this session; the observe hook still records)" },
        if name_ok && popup_statics_ok { "reads as charted" } else { "does not read as charted (the banner alone)" },
        if copy_test { "in place" } else { "not found (a far game may banner a kill by itself; the observe hook still sees it)" },
    );
    if !request_ok {
        return;
    }
    // SAFETY: a byte-checked function entry whose first 19 bytes hold no relative operand; the callback reads two
    // registers and the return address, records them, and leaves every register as it was (the original runs on).
    let hook = unsafe {
        crate::hook::place_jmp_back(
            "game_banner: BANNER_REQUEST_OFFSET",
            site,
            |regs: *mut Registers| {
                let r = &*regs;
                let row = r.rdx as u32 as i32;
                let rsp = r.rsp as usize;
                let _ = catch_unwind(move || on_request(row, rsp));
            },
            CallbackOption::None,
            HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            HOOKED.store(true, Ordering::Relaxed);
            log::info!("game_banner: every full-screen banner request is observed at {site:#x}");
        }
        Err(e) => log::warn!(
            "game_banner: the observe hook failed ({e:?}); near means this game's own fight or kill (boss) and its own touch (grace)"
        ),
    }
}

/// The observe hook's body: one request recorded (a try_lock and a push; its line waits for the frame tick).
fn on_request(row: i32, rsp: usize) {
    let base = BASE.load(Ordering::Relaxed);
    let ret = peek::<usize>(rsp);
    let caller = if base != 0 && ret > base { ret - base } else { 0 };
    let req = Req { row, at: Instant::now(), caller, ours: OURS.with(|c| c.get()) };
    if let Ok(mut q) = REQS.try_lock() {
        if q.len() >= REQS_MAX {
            q.pop_front();
        }
        q.push_back(req);
    }
    if let Ok(mut l) = REQ_LINES.try_lock()
        && l.len() < 16
    {
        l.push(req);
    }
}

/// The newest request the game made (not ours) matching `pred`, within `window` of `around` (either side).
fn game_request_near(around: Instant, window: Duration, pred: impl Fn(&Req) -> bool) -> Option<Req> {
    let q = REQS.try_lock().ok()?;
    q.iter().rev().find(|r| !r.ours && pred(r) && gap(r.at, around) <= window).copied()
}

fn gap(a: Instant, b: Instant) -> Duration {
    if a >= b { a - b } else { b - a }
}

/// The banner slot's value (None: CSFeMan not there).
fn slot() -> Option<i32> {
    let fe = peek::<usize>(BASE.load(Ordering::Relaxed) + BANNER_FE_MAN_OFFSET);
    (fe >= 0x10000).then(|| peek::<i32>(fe + FE_REQUEST_FIELD))
}

/// Ask the game for full-screen banner `row` (and for a grace its place-name popup by `entity`), only into an idle slot,
/// on the game thread. Ok(the slot's value before), or why not.
fn request(row: i32, entity: Option<u32>) -> Result<i32, &'static str> {
    if !CALLABLE.load(Ordering::Relaxed) {
        return Err("the request does not read as charted");
    }
    let base = BASE.load(Ordering::Relaxed);
    if peek::<usize>(base + BANNER_MENU_MAN_OFFSET) < 0x10000 {
        return Err("no CSMenuMan");
    }
    if peek::<usize>(base + BANNER_PARAMS_OFFSET) < 0x10000 {
        return Err("no param repository");
    }
    let before = slot().ok_or("no CSFeMan")?;
    if before != -1 {
        return Err("slot busy");
    }
    OURS.with(|c| c.set(true));
    // SAFETY: the byte-checked request (rcx unused by it, edx the row), on the game thread with its singletons
    // non-null; it looks the row up and writes one field.
    let shown = catch_unwind(|| unsafe {
        std::mem::transmute::<usize, extern "win64" fn(usize, i32) -> u8>(base + BANNER_REQUEST_OFFSET)(0, row)
    });
    OURS.with(|c| c.set(false));
    match shown {
        Ok(1) => {}
        Ok(_) => return Err("the request found no CSFeMan"),
        Err(_) => return Err("panic"),
    }
    if let Some(entity) = entity.filter(|e| *e != 0)
        && NAME_CALLABLE.load(Ordering::Relaxed)
    {
        // SAFETY: the byte-checked popup (ecx the grace's entity), CSFeMan and the param repository non-null (checked
        // above); it looks the BonfireWarpParam row up and asks CSFeMan for its name.
        let _ = catch_unwind(|| unsafe {
            std::mem::transmute::<usize, extern "win64" fn(u32)>(base + BANNER_NAME_POPUP_OFFSET)(entity)
        });
    }
    let _ = with_state(|s| s.watch = Some(SlotWatch { row, before, at: Instant::now(), frames: 0 }));
    Ok(before)
}

// ---- grace touches and lights (decision 4) -------------------------------------------------------------------------

/// net_trace: a Lua event in or out (the send and read hooks; any thread). `own`: sent by this game (or read from its
/// own slot). Only the grace touch and the boss kill are kept.
pub(crate) fn on_lua_event(own: bool, peer: u64, family: u32, id: u32, arg1: u32, arg2: u32) {
    if family != banners::FAMILY {
        return;
    }
    let now = Instant::now();
    if id == banners::EVENT_TOUCH {
        let t = Touch { own, entity: arg1, at: now };
        if let Ok(mut q) = TOUCHES.try_lock() {
            // A send goes to every member: one touch per entity and side within a second.
            if q.iter().any(|x| x.own == own && x.entity == arg1 && now - x.at < Duration::from_secs(1)) {
                return;
            }
            if q.len() >= TOUCHES_MAX {
                q.pop_front();
            }
            q.push_back(t);
        }
        if !TOUCH_FIRST[usize::from(own)].swap(true, Ordering::Relaxed)
            && let Ok(mut l) = TOUCH_LINES.try_lock()
        {
            l.push(t);
        }
    } else if id == banners::EVENT_KILL {
        let kill = Kill { peer, entity: arg1, row: arg2 as i32, at: now, via: "0x0e" };
        note_kill_event(arg1, now);
        if own {
            if let Ok(mut q) = OWN_KILLS.try_lock() {
                if q.iter().any(|k| k.entity == arg1 && now - k.at < Duration::from_secs(1)) {
                    return;
                }
                if q.len() >= 8 {
                    q.pop_front();
                }
                q.push_back(kill.clone());
            }
        } else if let Ok(mut q) = KILLS_IN.try_lock()
            && q.len() < 16
        {
            q.push(kill.clone());
        }
        if crate::door_watch::take_line(&KILL_EVENT_LINES, LINES_MAX, "net_trace: 0x0e kill lines") {
            log::info!(
                "net_trace: 0x0e {} {}: family 0x36 id 4050 (0xfd2) arg1 {arg1} arg2 {arg2}",
                if own { "out" } else { "in" },
                peer_tag(peer)
            );
        }
    }
}

/// When the last own (or partner) touch of the grace with `entity` was seen (a touch with another entity is not it;
/// entity 0 = any, matched by time), as an age.
fn touch_age(own: bool, entity: u32, now: Instant) -> Option<Duration> {
    let q = TOUCHES.try_lock().ok()?;
    q.iter().rev().find(|t| t.own == own && (entity == 0 || t.entity == entity || t.entity == 0)).map(|t| now.saturating_duration_since(t.at))
}

/// The touch of the grace with `entity` nearest `around` (either side), as a gap.
fn touch_gap(own: bool, entity: u32, around: Instant) -> Option<Duration> {
    let q = TOUCHES.try_lock().ok()?;
    q.iter().filter(|t| t.own == own && (t.entity == entity || t.entity == 0)).map(|t| gap(t.at, around)).min()
}

/// flag_sync's setter: grace `flag` turned on here. Its source is recorded (the partner's report checks it) and the
/// answer says whether the light is reported to the others as this player's discovery (decision 4).
pub(crate) fn grace_lit(flag: u32) -> bool {
    let now = Instant::now();
    let entity = grace_row(flag).map_or(0, |g| g.entity);
    let source = banners::light_source(touch_age(true, entity, now), touch_age(false, entity, now));
    let _ = with_state(|s| {
        if s.lit_here.len() >= 512 {
            s.lit_here.clear();
        }
        s.lit_here.insert(flag, (now, source));
    });
    let rule = crate::solo_rules::live_grace_banner_near();
    let reported = banners::reported(source, rule);
    if crate::door_watch::take_line(&GRACE_LINES, LINES_MAX, "grace_banner lines") {
        let own = touch_age(true, entity, now).map_or("-".to_string(), |d| format!("{:.2} s", d.as_secs_f32()));
        let partner = touch_age(false, entity, now).map_or("-".to_string(), |d| format!("{:.2} s", d.as_secs_f32()));
        log::info!(
            "grace {flag} lit here source {} (own touch {own} / partner touch {partner}){}",
            source.text(),
            if reported { "" } else { " - the partner's own discovery: not reported as this player's" }
        );
    }
    reported
}

/// grace_map: whether "Site of grace added to your own world" stays in the log (decision 4) for the grace with
/// `entity` / `flag`, its touch request set (`touched`, not a rest).
pub(crate) fn hide_added_notice(flag: u32, entity: u32, touched: bool) -> bool {
    let now = Instant::now();
    let partner = touched
        && touch_age(false, entity, now).is_some_and(|a| a <= banners::TOUCH_LIGHT)
        && touch_age(true, entity, now).is_none_or(|a| a > banners::TOUCH_LIGHT);
    let announced = with_state(|s| s.announced.get(&flag).map(|t| now.saturating_duration_since(*t))).flatten();
    banners::hide_added_notice(crate::solo_rules::live_grace_banner_near(), partner, announced)
}

/// One grace's BonfireWarpParam facts.
#[derive(Clone, Copy, Debug)]
struct GraceRow {
    entity: u32,
    block: u32,
    pos: [f32; 3],
}

fn grace_row(flag: u32) -> Option<GraceRow> {
    crate::sdk::with_instance::<SoloParamRepository, _>(|repo| {
        repo.rows::<BonfireWarpParam>().find(|(_, r)| r.eventflag_id() == flag).map(|(_, r)| GraceRow {
            entity: r.bonfire_entity_id(),
            block: (u32::from(r.area_no()) << 24) | (u32::from(r.grid_x_no()) << 16) | (u32::from(r.grid_z_no()) << 8),
            pos: [r.pos_x(), r.pos_y(), r.pos_z()],
        })
    })
    .flatten()
}

fn grace_row_of_entity(entity: u32) -> Option<(u32, GraceRow)> {
    crate::sdk::with_instance::<SoloParamRepository, _>(|repo| {
        repo.rows::<BonfireWarpParam>().find(|(_, r)| entity != 0 && r.bonfire_entity_id() == entity).map(|(_, r)| {
            (
                r.eventflag_id(),
                GraceRow {
                    entity,
                    block: (u32::from(r.area_no()) << 24) | (u32::from(r.grid_x_no()) << 16) | (u32::from(r.grid_z_no()) << 8),
                    pos: [r.pos_x(), r.pos_y(), r.pos_z()],
                },
            )
        })
    })
    .flatten()
}

/// This player's block and its block-local position (dead players included).
fn player_place() -> Option<(u32, Option<[f32; 3]>)> {
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        wcm.main_player.as_ref().map(|p| {
            let player = &**p;
            let bp = &player.block_position;
            (i32::from(player.current_block_id) as u32, Some([bp.x, bp.y, bp.z]))
        })
    })
    .flatten()
    .filter(|(b, _)| *b != 0 && *b != u32::MAX)
}

fn chunk_text(a: u32, b: u32) -> &'static str {
    if a == b {
        "same"
    } else if nearby::same_chunk(a, b) {
        "neighbour"
    } else {
        "other"
    }
}

/// flag_sync's GRACE arm (switch on): a partner reported grace `flag`; decided on the frame tick 0.5 s later.
/// `lit_before`: the flag was on here at receipt and not lit by the partner's touch in the last 15 s.
pub(crate) fn queue_grace(flag: u32, from: u64, who: &str, on_at_receipt: bool) {
    let now = Instant::now();
    let _ = with_state(|s| {
        let lit_here = s.lit_here.get(&flag).map(|(t, src)| (now.saturating_duration_since(*t), *src));
        let lit_before = banners::lit_before(on_at_receipt, lit_here);
        if s.graces.len() < 16 {
            s.graces.push(GracePending { flag, from, who: who.to_string(), at: now, lit_before, trying: None, waited_on: None });
        }
    });
}

/// Decide the graces whose wait is over; try the banners being tried.
fn graces_tick(now: Instant) {
    let due: Vec<GracePending> = with_state(|s| {
        let (due, keep): (Vec<_>, Vec<_>) =
            std::mem::take(&mut s.graces).into_iter().partition(|g| g.trying.is_some() || now - g.at >= banners::GRACE_DECIDE_AFTER);
        s.graces = keep;
        due
    })
    .unwrap_or_default();
    for mut g in due {
        if g.trying.is_none() {
            match decide_grace(&mut g, now) {
                Decided::Banner(entity) => g.trying = Some((now, entity)),
                Decided::Done => continue,
                Decided::Wait => {
                    let _ = with_state(|s| s.graces.push(g));
                    continue;
                }
            }
        }
        let Some((since, entity)) = g.trying else { continue };
        // A retry re-checks the player (a load or death since the decision): our text instead of a banner over it.
        let result = match showable_now() {
            Some(why) if since != now => Err(why),
            _ => request(banners::GRACE_ROW, Some(entity)),
        };
        match result {
            Ok(before) => {
                // Spec 2026-12-09/08 decision 3 (owner decision 8): our text follows the banner.
                let after = banners::text_after(GraceShow::Banner).unwrap_or(banners::TEXT_AFTER_BANNER);
                let _ = with_state(|s| {
                    s.announced.insert(g.flag, now);
                    if s.texts_after.len() < 16 {
                        s.texts_after.push((now + after, g.flag, g.who.clone()));
                    }
                });
                if crate::door_watch::take_line(&GRACE_LINES, LINES_MAX, "grace_banner lines") {
                    log::info!("grace_banner: near -> banner + text {} ({} s later)", g.flag, after.as_secs());
                }
                if crate::door_watch::take_line(&GRACE_LINES, LINES_MAX, "grace_banner lines") {
                    log::info!(
                        "game_banner: request id {} by us (grace {}): fe slot +0x3760 = {before} before, after {:.2} s of tries",
                        banners::GRACE_ROW,
                        g.flag,
                        (now - since).as_secs_f32()
                    );
                }
            }
            Err(why) if why == "slot busy" && now - since < banners::GRACE_TRY => {
                let _ = with_state(|s| s.graces.push(g));
            }
            Err(why) => {
                if crate::door_watch::take_line(&GRACE_LINES, LINES_MAX, "grace_banner lines") {
                    log::info!(
                        "game_banner: grace {} fell back to text after {:.1} s ({why})",
                        g.flag,
                        (now - since).as_secs_f32()
                    );
                }
                grace_text(&g, now);
            }
        }
    }
}

/// Why a grace banner cannot be shown to this player now (decision 2's conditions), or None.
fn showable_now() -> Option<&'static str> {
    let alive = crate::solo_rules::player_alive() == Some(true);
    let active = crate::sdk::with_active_main_player(|_| ()).is_some();
    let loading = crate::join_speed::in_load() || crate::join_speed::loading();
    let spectating = crate::boss_rules::spectating().is_some() || crate::boss_rules::held();
    if banners::grace_showable(alive, active, loading, spectating) {
        None
    } else if loading {
        Some("loading since the decision")
    } else if !alive {
        Some("dead since the decision")
    } else if spectating {
        Some("spectating since the decision")
    } else {
        Some("not active since the decision")
    }
}

/// Our text for a far (or failed) grace, once.
fn grace_text(g: &GracePending, now: Instant) {
    let _ = with_state(|s| s.announced.insert(g.flag, now));
    crate::flag_sync::show_notice(format!("{} discovered {}", g.who, crate::flag_sync::grace_place(g.flag)));
}

/// Decision 2 and 3 for one discovery: its line, then the text at once, nothing, the grace's entity for the banner, or
/// (spec 2026-12-09b/09) a wait for this game's own touch.
fn decide_grace(g: &mut GracePending, now: Instant) -> Decided {
    let row = grace_row(g.flag);
    let entity = row.map_or(0, |r| r.entity);
    // The stop rule's own-banner test without the hook: an own touch within 3 s.
    let own_touch = touch_gap(true, entity, g.at).is_some_and(|d| d <= banners::OWN_WINDOW);
    // Spec 2026-12-09b/09 decisions 1-3 (part of `partner_touch_request`; off: build 25's decision at 0.5 s).
    let press = if crate::solo_rules::live_partner_touch_request() { last_press(entity, now) } else { None };
    let report_age = now.saturating_duration_since(g.at);
    let press_pending = banners::own_press_pending(press.map(|p| now.saturating_duration_since(p)), report_age);
    let own_row11 =
        HOOKED.load(Ordering::Relaxed) && game_request_near(g.at, banners::OWN_WINDOW, |r| r.row == banners::GRACE_ROW).is_some();
    let announced = with_state(|s| s.announced.contains_key(&g.flag)).unwrap_or(false);
    let place = player_place();
    let alive = crate::solo_rules::player_alive() == Some(true);
    let active = crate::sdk::with_active_main_player(|_| ()).is_some();
    let loading = crate::join_speed::in_load() || crate::join_speed::loading();
    let spectating = crate::boss_rules::spectating().is_some() || crate::boss_rules::held();
    let near = match (row, place) {
        (Some(r), Some((b, p))) => Some(nearby::near((b, p), (r.block, Some(r.pos)))),
        _ => None,
    };
    let near_ok = near.map(|n| banners::grace_near(n, alive, active, loading, spectating));
    let show = banners::grace_banner(own_touch, press_pending, own_row11, g.lit_before, announced, near_ok);
    if show == GraceShow::Wait {
        if g.waited_on.is_none()
            && let Some(p) = press
        {
            g.waited_on = Some(p);
            if crate::door_watch::take_line(&GRACE_LINES, LINES_MAX, "grace_banner lines") {
                log::info!(
                    "grace_banner: flag {} from {}: own press {} ms before -> waiting for this game's touch (up to {:.1} s)",
                    g.flag,
                    peer_tag(g.from),
                    // Negative: the press came after the report.
                    g.at.saturating_duration_since(p).as_millis() as i64 - p.saturating_duration_since(g.at).as_millis() as i64,
                    banners::OWN_PRESS_WAIT.as_secs_f32()
                );
            }
        }
        return Decided::Wait;
    }
    if let Some(p) = g.waited_on
        && crate::door_watch::take_line(&GRACE_LINES, LINES_MAX, "grace_banner lines")
    {
        let decision = match show {
            GraceShow::Banner => "banner".to_string(),
            GraceShow::Text | GraceShow::Wait => "text".to_string(),
            GraceShow::Skip(why) => format!("skip({})", why.text()),
        };
        match own_touch_since(entity, p) {
            Some(t) if own_touch => log::info!(
                "grace_banner: flag {} own touch {} ms after the press -> {decision}",
                g.flag,
                t.saturating_duration_since(p).as_millis()
            ),
            _ => log::info!(
                "grace_banner: flag {} no own touch in {:.1} s -> {decision}",
                g.flag,
                banners::OWN_PRESS_WAIT.as_secs_f32()
            ),
        }
    }
    if crate::door_watch::take_line(&GRACE_LINES, LINES_MAX, "grace_banner lines") {
        let state = if !alive {
            "dead"
        } else if loading {
            "loading"
        } else if spectating {
            "spectating"
        } else {
            "alive"
        };
        let source = with_state(|s| s.lit_here.get(&g.flag).map(|(_, src)| src.text())).flatten().unwrap_or("not lit here");
        log::info!(
            "grace_banner: flag {} ({}) from {} source(here) {source} {} dist {} chunk {} player block {} grace block {} {state} -> {}",
            g.flag,
            crate::flag_sync::grace_place(g.flag),
            peer_tag(g.from),
            match near_ok {
                Some(true) => "near",
                Some(false) => "far",
                None => "unjudged",
            },
            near.and_then(|n| n.dist_m).map_or("?".to_string(), |d| format!("{d:.1} m")),
            match (row, place) {
                (Some(r), Some((b, _))) => chunk_text(b, r.block),
                _ => "?",
            },
            place.map_or("?".to_string(), |(b, _)| format!("{b:#x}")),
            row.map_or("?".to_string(), |r| format!("{:#x}", r.block)),
            match show {
                GraceShow::Banner => "banner".to_string(),
                GraceShow::Text | GraceShow::Wait => "text".to_string(),
                GraceShow::Skip(why) => format!("skip({})", why.text()),
            }
        );
    }
    match show {
        GraceShow::Banner if entity != 0 => Decided::Banner(entity),
        GraceShow::Banner | GraceShow::Text | GraceShow::Wait => {
            grace_text(g, now);
            Decided::Done
        }
        GraceShow::Skip(_) => {
            let _ = with_state(|s| s.announced.insert(g.flag, now));
            Decided::Done
        }
    }
}

// ---- boss kills (decision 6) ---------------------------------------------------------------------------------------

/// This player's map block for kind 68 (0 unknown).
fn own_block_word() -> u32 {
    player_place().map_or(0, |(b, _)| b)
}

/// flag_sync's boss setter arm: this game's own boss flag turned on. Sent as kind 68 with this game's own kill event
/// (its felled type and entity) once one under 2 s old is seen, whichever came first (the frame tick).
pub(crate) fn own_boss_flag(flag: u32) {
    if !crate::solo_rules::live_boss_banner_far() {
        return;
    }
    if let Ok(mut g) = OWN_FLAGS.try_lock()
        && g.len() < 8
    {
        g.push((flag, Instant::now()));
    }
}

/// Own boss flags waiting for their kill event (kind 68).
static OWN_FLAGS: Mutex<Vec<(u32, Instant)>> = Mutex::new(Vec::new());

/// Kind 68 for each own boss flag whose own kill event is seen within 2 s of it; given up after 2 s without one (the
/// 0x0e copy still reaches the others).
fn own_flags_tick(now: Instant) {
    let Ok(mut flags) = OWN_FLAGS.try_lock() else { return };
    if flags.is_empty() {
        return;
    }
    let kill = OWN_KILLS.try_lock().ok().and_then(|q| q.back().cloned());
    flags.retain(|(flag, at)| {
        if let Some(k) = kill.as_ref().filter(|k| gap(k.at, *at) <= banners::OWN_KILL_FRESH) {
            let who = banners::encode_kill(k.row, k.entity, own_block_word());
            if crate::door_watch::take_line(&BOSS_LINES, LINES_MAX, "boss_banner lines") {
                log::info!("boss_banner: own kill of entity {} (type {}, boss flag {flag}) sent as kind 68", k.entity, k.row);
            }
            crate::progress::report(KIND_BOSS_BANNER, *flag, who);
            return false;
        }
        if now.saturating_duration_since(*at) > banners::OWN_KILL_FRESH {
            if crate::door_watch::take_line(&BOSS_LINES, LINES_MAX, "boss_banner lines") {
                log::info!("boss_banner: own boss flag {flag} with no own kill event within 2 s; no kind 68 (the 0x0e copy stands)");
            }
            return false;
        }
        true
    });
}

/// flag_sync's dispatch: a peer's kind 68 (its own kill: the boss flag, "type|entity|block").
pub(crate) fn on_kill_word(from: u64, flag: u32, who: &str) {
    let Some((row, entity, block)) = banners::decode_kill(who) else {
        if crate::door_watch::take_line(&BOSS_LINES, LINES_MAX, "boss_banner lines") {
            log::info!("boss_banner: no banner type from {} (kind 68 for boss flag {flag} unreadable)", peer_tag(from));
        }
        return;
    };
    if crate::door_watch::take_line(&BOSS_LINES, LINES_MAX, "boss_banner lines") {
        log::info!("boss_banner: kind 68 from {}: boss flag {flag} entity {entity} type {row} in block {block:#x}", peer_tag(from));
    }
    note_kill_event(entity, Instant::now());
    if let Ok(mut q) = KILLS_IN.try_lock()
        && q.len() < 16
    {
        q.push(Kill { peer: from, entity, row, at: Instant::now(), via: "kind68" });
    }
}

/// Whether the game raised its own felled banner for boss `entity` within 10 s of `at` (decision 6, research R-f: only
/// within 3 s of a kill event of that same boss).
fn own_boss_banner(entity: u32, at: Instant) -> Option<Duration> {
    if !HOOKED.load(Ordering::Relaxed) {
        // Stop rule: no observe hook. Near = this game's fight is on, or its own kill went out within 10 s.
        let own_kill = OWN_KILLS.try_lock().ok().is_some_and(|q| q.iter().any(|k| gap(k.at, at) <= banners::BOSS_OWN_WINDOW));
        return (own_kill || crate::boss_rules::fight_on()).then_some(Duration::ZERO);
    }
    let events: Vec<(u32, Instant)> = KILL_EVENTS.try_lock().map(|q| q.iter().copied().collect()).unwrap_or_default();
    game_request_near(at, banners::BOSS_OWN_WINDOW, |r| {
        banners::own_boss_request(r.row, r.ours, banners::kill_gap(&events, entity, r.at))
    })
    .map(|r| gap(r.at, at))
}

fn boss_tick(now: Instant) {
    let arrived: Vec<Kill> = KILLS_IN.try_lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
    let on = crate::solo_rules::live_boss_banner_far();
    let _ = with_state(|s| {
        for kill in arrived {
            if !s.kills.first(kill.entity, kill.at) {
                continue;
            }
            if !on {
                if crate::door_watch::take_line(&BOSS_LINES, LINES_MAX, "boss_banner lines") {
                    log::info!(
                        "boss_banner: {}'s kill of entity {} (type {}, via {}) - boss_banner_far is off: nothing here",
                        peer_tag(kill.peer),
                        kill.entity,
                        kill.row,
                        kill.via
                    );
                }
                continue;
            }
            s.pending.push(PendingKill { kill, waits_said: false });
        }
    });
    let pending: Vec<PendingKill> = with_state(|s| std::mem::take(&mut s.pending)).unwrap_or_default();
    let mut keep = Vec::new();
    for mut p in pending {
        let k = &p.kill;
        let age = now.saturating_duration_since(k.at);
        let own = own_boss_banner(k.entity, k.at);
        let alive = crate::solo_rules::player_alive() == Some(true);
        let loading = crate::join_speed::in_load() || crate::join_speed::loading();
        let cutscene = crate::cutscene_watch::playing();
        let death_screen = !alive || crate::boss_rules::held();
        let idle = slot() == Some(-1);
        let decision = banners::boss_banner(
            own.is_some(),
            crate::boss_rules::fight_on(),
            loading,
            cutscene,
            death_screen,
            idle,
            age,
            banners::boss_type_allowed(k.row),
        );
        let head = format!("boss_banner: {}'s kill of entity {} (type {}, via {})", peer_tag(k.peer), k.entity, k.row, k.via);
        match decision {
            BossShow::Wait(why) => {
                if !p.waits_said && age >= banners::BOSS_HOLD {
                    p.waits_said = true;
                    if crate::door_watch::take_line(&BOSS_LINES, LINES_MAX, "boss_banner lines") {
                        log::info!("{head} -> waiting: {}", why.text());
                    }
                }
                keep.push(p);
            }
            BossShow::Drop(why) => {
                if crate::door_watch::take_line(&BOSS_LINES, LINES_MAX, "boss_banner lines") {
                    match why {
                        BossDrop::OwnBanner => log::info!(
                            "{head} -> near: own banner here (gap {:.1} s)",
                            own.unwrap_or_default().as_secs_f32()
                        ),
                        BossDrop::TooLate => log::info!("{head} -> dropped after 60 s"),
                        BossDrop::RefusedType => log::info!("{head} -> refused type {} (no banner type from that game)", k.row),
                    }
                }
            }
            BossShow::Show => match request(k.row, None) {
                Ok(before) => {
                    if crate::door_watch::take_line(&BOSS_LINES, LINES_MAX, "boss_banner lines") {
                        log::info!(
                            "{head} -> far: game banner requested here after {:.1} s (this player in block {}, {}; fe slot +0x3760 = {before} before)",
                            age.as_secs_f32(),
                            own_block_text(),
                            if alive { "alive" } else { "dead" }
                        );
                    }
                    let _ = with_state(|s| {
                        if s.shown.len() >= 8 {
                            s.shown.remove(0);
                        }
                        s.shown.push(OursShown { entity: k.entity, at: now, said: false });
                    });
                }
                Err("slot busy") => keep.push(p),
                Err(why) => {
                    if crate::door_watch::take_line(&BOSS_LINES, LINES_MAX, "boss_banner lines") {
                        log::info!("{head} -> not requested ({why}); nothing shown (never our text)");
                    }
                }
            },
        }
    }
    let _ = with_state(|s| {
        s.pending.extend(keep);
        // The game's own felled banner after ours: a double (logged once per kill).
        for o in s.shown.iter_mut().filter(|o| !o.said) {
            let late = REQS.try_lock().ok().and_then(|q| {
                q.iter().rev().find(|r| !r.ours && banners::boss_type_allowed(r.row) && banners::double_banner(o.at, r.at)).copied()
            });
            if late.is_some() {
                o.said = true;
                if crate::door_watch::take_line(&BOSS_LINES, LINES_MAX, "boss_banner lines") {
                    log::info!("boss_banner: double banner {}", o.entity);
                }
            }
        }
        s.shown.retain(|o| now.saturating_duration_since(o.at) < banners::BOSS_OWN_WINDOW);
    });
}

fn own_block_text() -> String {
    player_place().map_or("?".to_string(), |(b, _)| format!("{b:#x}"))
}

// ---- the frame tick -------------------------------------------------------------------------------------------------

/// Every frame on the game thread: the session edge, the boot line, the hook's request lines, the touch lines, the
/// grace decisions and tries, the boss kills, our slot watch.
pub fn tick() {
    if BASE.load(Ordering::Relaxed) == 0 {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let now = Instant::now();
        session_edge();
        params_line();
        request_lines();
        touch_lines();
        // The slot watch first: a request made below this frame is read from the next frame on ("after 1 frame" is
        // one frame after our request, and "shown after N frames" counts the frames it really waited).
        watch_tick(now);
        graces_tick(now);
        texts_after_tick(now);
        touch_tick(now);
        own_flags_tick(now);
        boss_tick(now);
    }));
}

/// Spec 2026-12-09/08 decision 3: our "<who> discovered <place>" texts whose banner went out 2 s ago.
fn texts_after_tick(now: Instant) {
    let due: Vec<(Instant, u32, String)> = with_state(|s| {
        if s.texts_after.is_empty() {
            return Vec::new();
        }
        let (due, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut s.texts_after).into_iter().partition(|t| now >= t.0);
        s.texts_after = keep;
        due
    })
    .unwrap_or_default();
    for (_, flag, who) in due {
        crate::flag_sync::show_notice(format!("{who} discovered {}", crate::flag_sync::grace_place(flag)));
    }
}

/// Spec 2026-12-09/08 decisions 1-2 (live switch `partner_touch_request`): every partner touch (4079 in) is requested
/// here once, the way a Client's game requests the host's, on the host too, once its grace's block is loaded; its list
/// entry is read back 3 s later (tried again up to [`banners::TOUCH_TRIES`] times when the check did not take it).
fn touch_tick(now: Instant) {
    let switch = crate::solo_rules::live_partner_touch_request() && TOUCH_CALLABLE.load(Ordering::Relaxed);
    // The partner touches recorded since the last scan (the hook only records; requests are made here, game thread).
    let seen: Vec<(u32, Instant)> =
        TOUCHES.try_lock().map(|q| q.iter().filter(|t| !t.own && t.entity != 0).map(|t| (t.entity, t.at)).collect()).unwrap_or_default();
    let session = with_state(|s| {
        let after = s.touch_scan_at;
        if let Some(last) = seen.iter().map(|t| t.1).max() {
            s.touch_scan_at = Some(after.map_or(last, |a| a.max(last)));
        }
        if switch && s.session {
            for (entity, _) in seen.iter().filter(|(_, at)| after.is_none_or(|a| *at > a)) {
                if !s.touch_done.contains(entity) && !s.touch_pending.iter().any(|p| p.entity == *entity) && s.touch_pending.len() < banners::TOUCH_PENDING_MAX {
                    s.touch_pending.push(PartnerTouch { entity: *entity, tries: 1, said_wait: false });
                }
            }
        }
        s.session
    })
    .unwrap_or(false);
    readback_tick(now);
    let due = with_state(|s| {
        let due = !s.touch_pending.is_empty() && s.touch_check_at.is_none_or(|t| now.saturating_duration_since(t) >= TOUCH_CHECK_EVERY);
        if due {
            s.touch_check_at = Some(now);
        }
        due
    })
    .unwrap_or(false);
    if !due {
        return;
    }
    let base = BASE.load(Ordering::Relaxed);
    let loading = crate::join_speed::in_load() || crate::join_speed::loading();
    let ready = !loading && crate::sdk::with_active_main_player(|_| ()).is_some();
    let blocks = if ready { crate::instant_join::blocks_now() } else { None };
    let role = crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state);
    let who = if role == Some(LobbyState::Host) { "host" } else { "guest" };
    let pending = with_state(|s| std::mem::take(&mut s.touch_pending)).unwrap_or_default();
    let mut keep = Vec::new();
    let mut requested = false;
    for mut p in pending {
        let row = grace_row_of_entity(p.entity);
        let done = with_state(|s| s.touch_done.contains(&p.entity)).unwrap_or(false);
        let word = peek::<u32>(base + GRACE_TOUCH_WORD_OFFSET);
        let busy = requested || !(word == 0 || word == u32::MAX || word == p.entity);
        let loaded = row.and_then(|(_, r)| blocks.as_ref().map(|b| b.contains(&r.block)));
        let step = banners::touch_step(switch, session, row.is_some(), done, ready, loaded, busy);
        match step {
            TouchStep::Request => {
                let Some((flag, r)) = row else { continue };
                let id = p.entity;
                // SAFETY: the byte-checked setter `0x1401C9C60(&entity)` (one u32 store into the request word), on the
                // game thread, as the game's own thunk calls it for a Client.
                unsafe { std::mem::transmute::<usize, extern "win64" fn(*const u32)>(base + GRACE_TOUCH_SET_OFFSET)(&id) };
                requested = true;
                // The light it causes is the partner's touch (flag_sync's setter reads the source: not reported back
                // as this player's discovery; grace_map's "added" notice stays in the log).
                if let Ok(mut q) = TOUCHES.try_lock() {
                    if q.len() >= TOUCHES_MAX {
                        q.pop_front();
                    }
                    q.push_back(Touch { own: false, entity: id, at: Instant::now() });
                }
                let _ = with_state(|s| {
                    s.touch_done.insert(id);
                    if s.touch_readbacks.len() < banners::TOUCH_PENDING_MAX {
                        s.touch_readbacks.push(TouchReadback { entity: id, flag, at: now, tries: p.tries });
                    }
                });
                if crate::door_watch::take_line(&TOUCH_REQ_LINES, TOUCH_REQ_LINES_MAX, "grace_touch lines") {
                    log::info!(
                        "grace_touch: partner touch {id} (grace {flag}, block {:#x}, try {}) -> {who} touch request set (was {word})",
                        r.block,
                        p.tries
                    );
                }
            }
            TouchStep::Wait(why) => {
                if !p.said_wait && crate::door_watch::take_line(&TOUCH_REQ_LINES, TOUCH_REQ_LINES_MAX, "grace_touch lines") {
                    log::info!(
                        "grace_touch: partner touch {} (block {}) waits: {why}",
                        p.entity,
                        row.map_or("?".to_string(), |(_, r)| format!("{:#x}", r.block))
                    );
                }
                p.said_wait = true;
                keep.push(p);
            }
            TouchStep::Drop(why) => {
                if why != "already requested" && crate::door_watch::take_line(&TOUCH_REQ_LINES, TOUCH_REQ_LINES_MAX, "grace_touch lines") {
                    log::info!("grace_touch: partner touch {} not requested ({why})", p.entity);
                }
            }
        }
    }
    let _ = with_state(|s| {
        keep.extend(std::mem::take(&mut s.touch_pending));
        keep.truncate(banners::TOUCH_PENDING_MAX);
        s.touch_pending = keep;
    });
}

/// Whether this game is the session's host (the read-back line's role).
fn is_host() -> bool {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state) == Some(LobbyState::Host)
}

/// The requested graces' list entries 3 s after the request (not while loading): one line each; a grace the check did
/// not take is requested again (at most [`banners::TOUCH_TRIES`] tries).
fn readback_tick(now: Instant) {
    if crate::join_speed::in_load() || crate::join_speed::loading() {
        return;
    }
    let due: Vec<TouchReadback> = with_state(|s| {
        if s.touch_readbacks.is_empty() {
            return Vec::new();
        }
        let (due, keep): (Vec<_>, Vec<_>) =
            std::mem::take(&mut s.touch_readbacks).into_iter().partition(|r| now.saturating_duration_since(r.at) >= banners::TOUCH_READBACK);
        s.touch_readbacks = keep;
        due
    })
    .unwrap_or_default();
    for r in due {
        let item = crate::solo_rules::grace_entry(r.entity);
        let lit = banners::entry_lit(item);
        if crate::door_watch::take_line(&TOUCH_REQ_LINES, TOUCH_REQ_LINES_MAX, "grace_touch lines") {
            let bytes = match item {
                Some(Some([a, b, c])) => format!("+0x10 {a} +0x11 {b} +0x12 {}", c as i8),
                Some(None) => "not in this game's list".to_string(),
                None => "? (no grace list)".to_string(),
            };
            log::info!("grace_list: {} entry {} (grace {}) {bytes} after light by touch (try {})", if is_host() { "host" } else { "guest" }, r.entity, r.flag, r.tries);
        }
        if lit == Some(false) && r.tries < banners::TOUCH_TRIES {
            let _ = with_state(|s| {
                s.touch_done.remove(&r.entity);
                if s.touch_pending.len() < banners::TOUCH_PENDING_MAX {
                    s.touch_pending.push(PartnerTouch { entity: r.entity, tries: r.tries + 1, said_wait: false });
                }
            });
        }
    }
}

/// Entering or leaving a session: the session's records and line caps start over.
fn session_edge() {
    let lobby = crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state);
    let in_session = matches!(lobby, Some(LobbyState::Host | LobbyState::Client));
    let changed = with_state(|s| std::mem::replace(&mut s.session, in_session) != in_session).unwrap_or(false);
    if !changed {
        return;
    }
    let _ = with_state(|s| {
        let session = s.session;
        *s = State { session, ..State::default() };
    });
    for c in [&GRACE_LINES, &BOSS_LINES, &REQ_LOGS, &KILL_EVENT_LINES, &TOUCH_REQ_LINES] {
        c.store(0, Ordering::Relaxed);
    }
    for f in &TOUCH_FIRST {
        f.store(false, Ordering::Relaxed);
    }
}

/// Once, when the params are loaded: FeTextEffectParam row 11 and the felled rows (research R-a: the sound is the
/// row's se_id, which the front end plays itself).
fn params_line() {
    if PARAMS_SAID.load(Ordering::Relaxed) {
        return;
    }
    let line = crate::sdk::with_instance::<SoloParamRepository, _>(|repo| {
        // The table readable at all (any row): said once, row 11 or not (research R-d: its absence is the answer).
        repo.rows::<FeTextEffectParam>().next()?;
        let grace = match repo.get::<FeTextEffectParam>(banners::GRACE_ROW as u32) {
            Some(g) => format!(
                "grace_banner: FeTextEffectParam row 11 res_id {} text_id {} se_id {} mix {}",
                g.res_id(),
                g.text_id(),
                g.se_id(),
                g.can_mix_map_name()
            ),
            None => "grace_banner: FeTextEffectParam row 11: no row (the grace banner request will fail: our text)".to_string(),
        };
        let felled: Vec<String> = banners::BOSS_ROWS
            .iter()
            .map(|row| match repo.get::<FeTextEffectParam>(*row as u32) {
                Some(r) => format!("{row}: text_id {} se_id {}", r.text_id(), r.se_id()),
                None => format!("{row}: no row"),
            })
            .collect();
        Some((grace, felled.join(", ")))
    })
    .flatten();
    if let Some((grace, felled)) = line {
        PARAMS_SAID.store(true, Ordering::Relaxed);
        log::info!("{grace}; fe slot +0x3760 = {}", slot().map_or("?".to_string(), |v| v.to_string()));
        log::info!("boss_banner: FeTextEffectParam felled rows {felled}");
    }
}

/// The observe hook's records, one line each (capped).
fn request_lines() {
    let lines: Vec<Req> = REQ_LINES.try_lock().map(|mut l| std::mem::take(&mut *l)).unwrap_or_default();
    for r in lines {
        if !crate::door_watch::take_line(&REQ_LOGS, LINES_MAX, "game_banner request lines") {
            continue;
        }
        if r.ours {
            log::info!("game_banner: request id {} by us", r.row);
        } else {
            log::info!("game_banner: request id {} by the game (caller rva {:#x}: {})", r.row, r.caller, caller_name(r.caller));
        }
    }
}

/// The first grace touch in and out of each session: its argument and whether it names a BonfireWarpParam row; for an
/// own touch, how far this player stands from the row's position in one frame (research R-d from normal play).
fn touch_lines() {
    let lines: Vec<Touch> = TOUCH_LINES.try_lock().map(|mut l| std::mem::take(&mut *l)).unwrap_or_default();
    for t in lines {
        let row = grace_row_of_entity(t.entity);
        let frame = if t.own {
            match (row, player_place()) {
                (Some((_, r)), Some((b, p))) => {
                    let n = nearby::near((b, p), (r.block, Some(r.pos)));
                    format!(
                        "; the row's position {} m from this player (player block {b:#x}, grace block {:#x}, chunk {})",
                        n.dist_m.map_or("?".to_string(), |d| format!("{d:.1}")),
                        r.block,
                        chunk_text(b, r.block)
                    )
                }
                _ => String::new(),
            }
        } else {
            String::new()
        };
        log::info!(
            "grace touch 0x0e {} arg1 {} (BonfireWarpParam row {}){frame}",
            if t.own { "out" } else { "in" },
            t.entity,
            match row {
                Some((flag, _)) => format!("yes, flag {flag}"),
                None => "no".to_string(),
            }
        );
    }
}

/// Our request's slot: its value one frame later, and when the front end took it.
fn watch_tick(now: Instant) {
    let Some(mut w) = with_state(|s| s.watch.take()).flatten() else { return };
    w.frames += 1;
    let v = slot().unwrap_or(i32::MIN);
    if w.frames == 1 {
        log::info!("game_banner: fe slot +0x3760 = {} before / {v} after 1 frame (row {})", w.before, w.row);
    }
    if v != w.row {
        log::info!("game_banner: row {} shown after {} frames", w.row, w.frames);
        return;
    }
    if now - w.at >= Duration::from_secs(5) {
        log::info!("game_banner: row {} still waiting in the slot after 5 s", w.row);
        return;
    }
    let _ = with_state(|s| s.watch = Some(w));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The callers the log names are the return addresses the research found (one per path).
    #[test]
    fn callers_are_named() {
        assert_eq!(caller_name(RET_GRACE_TEXT_EFFECT), "Lua TextEffect");
        assert_eq!(caller_name(0x59_8444), "Lua BlockClear2");
        assert_eq!(caller_name(RET_EMEVD), "EMEVD");
        assert_eq!(caller_name(RET_TALK), "talk command");
        assert_eq!(caller_name(0x12_3456), "other");
    }

    /// The prologue the hook moves covers ilhook's longest jump (14 bytes) on whole instructions.
    #[test]
    fn the_hooked_bytes_cover_the_jump() {
        assert!(BANNER_REQUEST_PROLOGUE.len() >= 14);
        assert_eq!(BANNER_REQUEST_PROLOGUE[..2], [0x40, 0x53]);
        assert_eq!(KIND_BOSS_BANNER, 68);
    }

    /// The static reads and the lookup call decode as the code reads them (the bytes check-source checks in the exe).
    #[test]
    fn the_static_reads_decode() {
        // mov rcx, [rip+x] at 0x7676C3 reading 0x3D72910: rel32 = 0x3D72910 - (0x7676C3 + 7).
        let rel = (BANNER_FE_MAN_OFFSET as i64 - (BANNER_FE_MAN_READ_OFFSET as i64 + 7)) as i32;
        let mut code = [0x48, 0x8B, 0x0D, 0, 0, 0, 0];
        code[3..].copy_from_slice(&rel.to_le_bytes());
        assert_eq!(rip_load_target(code, BANNER_FE_MAN_READ_OFFSET), Some(BANNER_FE_MAN_OFFSET));
        code[2] = 0x05;
        assert_eq!(rip_load_target(code, BANNER_FE_MAN_READ_OFFSET), None, "not rcx");
        // A forward call: E8 rel32 from 0x7676BE to 0xD2C410.
        let rel = (BANNER_ROW_LOOKUP_OFFSET as i64 - (BANNER_LOOKUP_CALL_OFFSET as i64 + 5)) as i32;
        let mut call = [0xE8, 0, 0, 0, 0];
        call[1..].copy_from_slice(&rel.to_le_bytes());
        assert_eq!(call_target(call, BANNER_LOOKUP_CALL_OFFSET), Some(BANNER_ROW_LOOKUP_OFFSET));
        call[0] = 0xE9;
        assert_eq!(call_target(call, BANNER_LOOKUP_CALL_OFFSET), None);
        // A backward read (negative rel32) decodes too.
        let rel = -0x100i32;
        let mut code = [0x48, 0x8B, 0x0D, 0, 0, 0, 0];
        code[3..].copy_from_slice(&rel.to_le_bytes());
        assert_eq!(rip_load_target(code, 0x1000), Some(0x1000 + 7 - 0x100));
        // The read sites sit after the hook's moved bytes (spec 07: our own hook does not change them).
        assert!(BANNER_FE_MAN_READ_OFFSET >= BANNER_REQUEST_OFFSET + BANNER_REQUEST_PROLOGUE.len());
        assert!(BANNER_LOOKUP_CALL_OFFSET >= BANNER_REQUEST_OFFSET + BANNER_REQUEST_PROLOGUE.len());
    }

    #[test]
    fn gaps_are_symmetric() {
        let t = Instant::now();
        let later = t + Duration::from_secs(2);
        assert_eq!(gap(t, later), gap(later, t));
        assert_eq!(chunk_text(0x3c2a_2400, 0x3c2a_2400), "same");
        assert_eq!(chunk_text(0x3c2a_2400, 0x3c2b_2400), "neighbour");
        assert_eq!(chunk_text(0x3c2a_2400, 0x0a00_0000), "other");
    }
}
