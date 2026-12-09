//! Fork (2026-12-02): the guest's loading screen after it is summoned. Owner: "the loading screen for the
//! guest after they get summoned takes very long."
//!
//! Static analysis of 2.7.2.0 (read-only): after the summon it is almost all the guest's own loading, no
//! network wait and no fixed minimum: WaitReload (the host's map, MoveMapStep BeginInit..CreateDrawPlan:
//! ~6 s on the rig) and WaitReload2 (InitAnim, FixedGridInitPos, EscapeDeathLoop, three HitStabilizeWait
//! steps and TexStabilizeWait `0x140AFAE50`: ~4 s), which goes Ingame only when collision around the
//! player, every map resource and several managers (likely texture/model residency, `0x140647CF0`) are
//! ready. The host's data had arrived 2.5 s before Ingame. In a Remote world TexStabilizeWait stops
//! waiting for `0x140647CF0` once its cap (MoveMapStep+0x2A4 = 30.0, set at `0x140AF4306`) runs out.
//!
//! This module:
//! - logs every MoveMapStep step advance (`0x140AFB570`, its step index `[rcx+0x48]`) with the time
//!   since the previous one, so a run shows how the load splits;
//! - live switch `quick_tex_wait` (OFF until measured): that cap 30 s -> 1 s for loads into another's
//!   world (textures may pop in; the collision and resource gates stay);
//! - live switch `quick_world_sync` (on): the moment a guest reaches Ingame, the session's 3 s and 5 s
//!   timers (CSSessionManager +0x1D4 / +0x1D8, which pace the character net sync) are made due once, so
//!   the host's enemies and NPCs sync right after the fade instead of up to 5 s later.
//! - the "Finish" split (owner: "Yes, trace it"; run 36: the guest's 1.2-1.6 s from Cleanup's advance to
//!   the next BeginInit's against the host's ~0.7 s). Static analysis: MoveMapStep Finish `0x140AF71F0`
//!   (two frames at least, its child step, CSRemo idle, the protocol-4 home record `0x140AFEED0` and
//!   `0x1405CF270`), then InGameStep MoveMap_Finish `0x140AED820` (waits for `[0x144590748]+0x40`, a pending
//!   count), RequestWait `0x140AEE3E0`, LoadlistInit / LoadlistWait `0x140AEDE30` (file reads, sound),
//!   MoveMap_Init `0x140AED8F0` (builds the next MoveMapStep). No session timer or packet wait. Entry hooks
//!   (log only) on the hookable ones mark when each stage starts; this module's frame tick counts the frames
//!   and when that pending count last read non-zero. One summary line per load.
//! - TexStabilizeWait's checks (run 37: a guest's trip that loaded alongside the host's spent 15.3 s here,
//!   normally 0.2-0.4 s; the host's character on the guest only began to load after it). The step is done
//!   when all of: A `0x14061CAE0` (not called here: takes the frame time), B `0x140622300([step+0xF0])`,
//!   C = c1 `0x140732850([0x143D713B0])`, c2 `0x140711C10([0x143D71170])`, c3 `[0x143D6D018]+0x1E530`,
//!   c4 `0x1406D2310([0x143D70C38])`, c5 `[0x143D70410]` set, c6 `0x140647CF0([0x143D70410])` (skipped once a
//!   Remote world's cap +0x2A4 runs out), D `0x1406D2080([0x143D70C38])`, E `0x1407327D0([0x143D713B0])` and
//!   `0x1406D21F0([0x143D70C38])`. Each is a query the step itself makes every frame; an entry hook makes
//!   them once more just before it and logs which are false whenever that set changes (log only).
//! - live switch `reentry_reads_all` (run 39: a trip loaded beside the host's still held 15.4 s with the
//!   host's arrival read; net_trace showed the host's character sync (0x01, 0x04, 0x24, 0x46, 0x1a, 0x31,
//!   0x34 ...) all held unread until the wait ran out): outside protocol 6 the per-member read lets only the
//!   types of the table at `0x140CB110C` through. A join moves its session to protocol 6 during
//!   TexStabilizeWait (it took ~0.3 s), a trip's reload stays in 7 until after HorseWait. So the moment a
//!   protocol-7 load reaches TexStabilizeWait the whole table reads "allowed", and its bytes go back the
//!   moment the session is out of protocol 7 (or after a minute).
//! - the lighting blend (run 42: a guest following the host's trip still held 15.4 s on c6 with the
//!   `guest_instant_lighting` patch on). Every lighting-parameter change goes through `0x140ABB2E0(manager,
//!   id, blend seconds)` (CSWorldSceneDrawParamManagerImp: +0x2E8 id, +0x2EC time, +0x2E6 pending), called only
//!   from `0x14064B943` and `0x14064BAC5`, whose 15 s / instant choice comes from flags other than the session
//!   check patched at `0x14064B5A5`. A hook at its entry logs each call (id, time, caller) and, on a session's
//!   Client with live switch `guest_instant_lighting` on, makes the blend 0.01 s (as the host and single player
//!   switch), so a load no longer waits on it.
//! - live switch `quick_wanted_reply` (docs/plans/2026-12-06/10-torrent-ready-sooner.md; build 21 live: the host's
//!   summoned Torrent waited 1.6-2.4 s on the guest): the owner of a block answers another game's wanted-characters
//!   list (0x16) with its reply 0x17 only when its 3 s timer CSSessionManager +0x1D4 is due (the getter `0x140CB1300`:
//!   +0x1D4 at least 3.0 and the 67 ms tick +0x1CC due; the 0x17 sender `0x1404E1BA0` asks it). When net_trace's read
//!   hook sees a 0x16 read, this module's frame tick writes +0x1D4 = 3.0 (never +0x1D8), at most every
//!   [`REPLY_MIN_GAP`]; a read that comes inside the gap is kept and answered when the gap ends. Its line is written
//!   for the first [`REPLY_FIRST_LINES`] and then for every list read off its sender's 5 s cadence ([`OFF_CADENCE`],
//!   per sender), so a summon's reply is always in the log; routine replies only count in the 30 s line.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState};

const STEP_OFFSET: usize = 0x1_40af_b570 - 0x1_4000_0000;
const STEP_PROLOGUE: [u8; 15] = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x70, 0x48, 0xC7, 0x44, 0x24, 0x28, 0xFE, 0xFF, 0xFF, 0xFF];
/// `mov dword ptr [rsi+2A4h], 30.0` in MoveMapStep's constructor; the float's high bytes `F0 41`.
const TEX_CAP_SITE: &[pelite::pattern::Atom] = pelite::pattern!("C7 86 A4 02 00 00 00 00 F0 41");
const TEX_CAP_ON: [u8; 2] = [0x80, 0x3F];
const TEX_CAP_OFF: [u8; 2] = [0xF0, 0x41];
const STEP_LOG_MAX: u32 = 600;
/// MoveMapStep's step table (`0x143D778F0`); the logged index is the step that just finished minus one.
const STEP_NAMES: [&str; 21] = [
    "BeginInit", "MsbLoad", "MsbLoadWait", "WorldResWait", "CurrentLodBlockWait", "LeaveSessionWait", "SignIn",
    "SignInWaitAndLogIn", "WaitChrTypeSyncReady", "CreateDrawPlan", "InitAnim", "FixedGridInitPos", "EscapeDeathLoop",
    "HitStabilizeWait", "HitStabilizeWaitPost", "HitStabilizeWaitPostPost", "TexStabilizeWait", "HorseWait", "MoveMap",
    "Cleanup", "Finish",
];
/// CurrentLodBlockWait's "blocks loaded?" branch (`0x140AF7130`, after `call 0x140625F50; test al,al`):
/// `je` 0x17 -> two `nop`s advances at once. Live switch `quick_lod_wait` (OFF): run 35's join spent
/// 3.0 s here (0.6 s in the guest's own load); every load of this game while on (distant blocks may pop in;
/// collision is still waited for in HitStabilizeWait).
const LOD_WAIT_SITE: &[pelite::pattern::Atom] = pelite::pattern!("E8 20 EE B2 FF 84 C0 74 17");
static LOD_SITE: AtomicUsize = AtomicUsize::new(0);
static LOD_ON: AtomicBool = AtomicBool::new(false);

static TEX_SITE: AtomicUsize = AtomicUsize::new(0);
static TEX_ON: AtomicBool = AtomicBool::new(false);
static STEP_LOGS: AtomicU32 = AtomicU32::new(0);
static LAST_STEP: Mutex<Option<(Instant, u32)>> = Mutex::new(None);
static WAS_INGAME_CLIENT: AtomicBool = AtomicBool::new(false);

/// The stages after Cleanup that have a hookable entry (no relative instruction in the stolen bytes).
const SPLIT_HOOKS: [(&str, usize, &[u8]); 5] = [
    ("RequestWait", 0x1_40ae_e3e0, &[0x48, 0x8B, 0xC4, 0x55, 0x48, 0x8B, 0xEC, 0x48, 0x83, 0xEC, 0x70, 0x48, 0xC7, 0x45, 0xC0, 0xFE, 0xFF]),
    ("LoadlistWait", 0x1_40ae_de30, &[0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x10, 0x57, 0x48, 0x83, 0xEC, 0x30]),
    ("MoveMap_Init", 0x1_40ae_d8f0, &[0x48, 0x8B, 0xC4, 0x55, 0x57, 0x41, 0x54, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8D, 0x68, 0x98]),
    ("home record", 0x1_40af_eed0, &[0x48, 0x8B, 0xC4, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8D, 0x68, 0xA1, 0x48, 0x81, 0xEC, 0xA0, 0x00, 0x00, 0x00]),
    ("join step 0x1405CF270", 0x1_405c_f270, &[0x4C, 0x8B, 0xDC, 0x55, 0x56, 0x41, 0x56, 0x49, 0x8D, 0x6B, 0xA1, 0x48, 0x81, 0xEC, 0xA0, 0x00, 0x00, 0x00]),
];
/// MoveMap_Finish / Cleanup's pending count: `[0x144590748]+0x40`.
const PENDING_GLOBAL: usize = 0x1_4459_0748 - 0x1_4000_0000;
static FRAMES: AtomicU32 = AtomicU32::new(0);
static BASE: AtomicUsize = AtomicUsize::new(0);

struct Split {
    start: Instant,
    frame0: u32,
    /// Per SPLIT_HOOKS entry: the first call (ms since start, frame) and the call count.
    marks: [(Option<(f32, u32)>, u32); 5],
    pending_first: u32,
    pending_last_nonzero: Option<f32>,
}
static SPLIT: Mutex<Option<Split>> = Mutex::new(None);

const TEX_STEP_OFFSET: usize = 0x1_40af_ae50 - 0x1_4000_0000;
const TEX_STEP_PROLOGUE: [u8; 25] = [
    0x40, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x83, 0xEC, 0x50, 0x48, 0xC7, 0x44, 0x24, 0x30, 0xFE,
    0xFF, 0xFF, 0xFF,
];
/// The queries TexStabilizeWait makes (offset, the bytes at their entry).
const TEX_QUERIES: [(usize, &[u8]); 8] = [
    (0x62_2300, &[0x48, 0x8B, 0x49, 0x10, 0xE9, 0x17, 0xC3, 0x04, 0x00]),
    (0x73_2850, &[0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x6C, 0x24, 0x10, 0x48, 0x89, 0x74, 0x24, 0x18, 0x57]),
    (0x71_1c10, &[0x48, 0x89, 0x5C, 0x24, 0x10, 0x56, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x63, 0xB1, 0xF0, 0x51, 0x01]),
    (0x6d_2310, &[0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0x79, 0x20, 0x48, 0x8B, 0x1F]),
    (0x6d_2080, &[0x48, 0x8B, 0x49, 0x20, 0x48, 0x8B, 0x01, 0x48, 0x3B, 0xC1, 0x74, 0x67]),
    (0x73_27d0, &[0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x6C, 0x24, 0x10, 0x48, 0x89, 0x74, 0x24, 0x18, 0x57]),
    (0x6d_21f0, &[0x48, 0x8B, 0x49, 0x20, 0x48, 0x8B, 0x01, 0x48, 0x3B, 0xC1, 0x74, 0x67]),
    (0x64_7cf0, &[0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x80, 0xB9, 0xF5, 0x00, 0x00, 0x00]),
];
const TEX_NAMES: [&str; 10] = ["B", "c1", "c2", "c3", "c4", "c5", "c6", "D", "E1", "E2"];
const TEX_LOGS_PER_LOAD: u32 = 40;

struct TexWatch {
    step: usize,
    since: Instant,
    last: u16,
    logs: u32,
}
static TEX_WATCH: Mutex<Option<TexWatch>> = Mutex::new(None);

/// TexStabilizeWait's own queries, made once more just before it runs (bit set = not ready).
fn tex_checks(base: usize, step: usize) -> u16 {
    let q = |i: usize, obj: usize| -> bool {
        if obj < 0x10000 {
            return false;
        }
        // SAFETY: byte-checked (at install) const queries of the game's managers, with the objects the step
        // passes, on the game thread inside the step's own call.
        unsafe { std::mem::transmute::<usize, extern "win64" fn(usize) -> u8>(base + TEX_QUERIES[i].0)(obj) != 0 }
    };
    let g = |va: usize| peek::<usize>(base + (va - 0x1_4000_0000));
    let (resident, chr_man, streaming, res, other) = (g(0x1_43d7_13b0), g(0x1_43d7_1170), g(0x1_43d7_0c38), g(0x1_43d7_0410), g(0x1_43d6_d018));
    let ready = [
        q(0, peek::<usize>(step + 0xf0)),
        q(1, resident),
        q(2, chr_man),
        other >= 0x10000 && peek::<u8>(other + 0x1_e530) != 0,
        q(3, streaming),
        res >= 0x10000,
        q(7, res),
        q(4, streaming),
        q(5, resident),
        q(6, streaming),
    ];
    ready.iter().enumerate().fold(0u16, |bits, (i, ok)| if *ok { bits } else { bits | (1 << i) })
}

fn tex_watch(step: usize) {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 || !TEX_QUERIES_OK.load(Ordering::Relaxed) {
        return;
    }
    let Ok(mut g) = TEX_WATCH.lock() else { return };
    if g.as_ref().is_none_or(|w| w.step != step || w.since.elapsed().as_secs() > 120) {
        *g = Some(TexWatch { step, since: Instant::now(), last: u16::MAX, logs: 0 });
    }
    let Some(w) = g.as_mut() else { return };
    let bits = tex_checks(base, step);
    if bits == w.last || w.logs >= TEX_LOGS_PER_LOAD {
        return;
    }
    w.last = bits;
    w.logs += 1;
    let waiting: Vec<&str> = (0..TEX_NAMES.len()).filter(|i| bits & (1 << i) != 0).map(|i| TEX_NAMES[i]).collect();
    log::info!(
        "join_speed: TexStabilizeWait at {:.0} ms — not ready: {} (cap left {:.1} s)",
        w.since.elapsed().as_secs_f32() * 1000.0,
        if waiting.is_empty() { "none of these (A or done)".to_string() } else { waiting.join(" ") },
        peek::<f32>(step + 0x2a4)
    );
}
static TEX_QUERIES_OK: AtomicBool = AtomicBool::new(false);

const BLEND_START: usize = 0x1_40ab_b2e0 - 0x1_4000_0000;
const BLEND_START_BYTES: [u8; 22] = [
    0xF3, 0x0F, 0x11, 0x91, 0xEC, 0x02, 0x00, 0x00, 0xC6, 0x81, 0xE6, 0x02, 0x00, 0x00, 0x01, 0x89, 0x91, 0xE8, 0x02, 0x00, 0x00, 0xC3,
];
static BLEND_LOGS: AtomicU32 = AtomicU32::new(0);

fn install_blend_hook(base: usize) {
    let site = base + BLEND_START;
    if !crate::patch::code_matches(site, &BLEND_START_BYTES) {
        log::warn!("join_speed: the lighting blend start at {site:#x} does not read as expected; not hooked");
        return;
    }
    // SAFETY: a byte-checked function entry whose stolen bytes (two moves) hold no relative instruction; the
    // callback only reads the arguments and logs.
    let hook = unsafe {
        crate::hook::place_jmp_back(
            "join_speed: BLEND_START",
            site,
            |regs: *mut ilhook::x64::Registers| {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let r = &*regs;
                    let seconds = f32::from_bits(r.xmm2 as u32);
                    let id = r.rdx as u32;
                    let caller = peek::<usize>(r.rsp as usize).wrapping_sub(BASE.load(Ordering::Relaxed));
                    if BLEND_LOGS.fetch_add(1, Ordering::Relaxed) < 200 {
                        log::info!(
                            "join_speed: lighting change to {id} over {seconds:.1} s (caller rva {caller:#x}, protocol {:?}, loading {})",
                            session_protocol(),
                            LOADING.load(Ordering::Relaxed)
                        );
                    }
                }));
            },
            ilhook::x64::CallbackOption::None,
            ilhook::x64::HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("join_speed: lighting blend start hooked at {site:#x}");
        }
        Err(e) => log::warn!("join_speed: lighting blend hook failed: {e:?}"),
    }
}

/// While this game's own MoveMapStep load runs (from BeginInit's advance to HorseWait's end).
static LOADING: AtomicBool = AtomicBool::new(false);

/// Whether this game's own MoveMapStep load runs now.
pub(crate) fn loading() -> bool {
    LOADING.load(Ordering::Relaxed)
}

/// How many of this game's own MoveMapStep loads have started.
static LOADS: AtomicU32 = AtomicU32::new(0);
pub(crate) fn loads() -> u32 {
    LOADS.load(Ordering::Relaxed)
}
/// The step machine's last logged step value (`[step+0x48]` at the advance).
static CUR_STEP: AtomicU32 = AtomicU32::new(u32::MAX);

/// The step value of MoveMap, the step the machine sits in while this game's player is in the world. A load of this
/// game runs 17 -> 18 (Cleanup) -> 19 (Finish) -> 0 .. 16 -> 17 (live, build 19: steps 18, 19 and 0 logged 12 ms and
/// 0.7 s apart), so [`loading`] (`step <= 16`) reads false for the load's first 0.7 s.
const MOVE_MAP_STEP: u32 = 17;

/// Whether a load of this game runs, from the moment it leaves the in-world step (2026-12-05 spec 05 item 2: the
/// network period stepped back 0.2 s late, at step 0). [`loading`] and its other users are unchanged.
pub(crate) fn in_load() -> bool {
    in_load_at(CUR_STEP.load(Ordering::Relaxed))
}

/// The MoveMap step value now (`u32::MAX`: not read yet; spec 2026-12-08 02's member-state lines).
pub(crate) fn current_step() -> u32 {
    CUR_STEP.load(Ordering::Relaxed)
}

/// [`in_load`] for a step value: known (not the start value `u32::MAX`) and not the in-world step.
fn in_load_at(step: u32) -> bool {
    step != u32::MAX && step != MOVE_MAP_STEP
}

/// Whether an advance from `prev` to `step` leaves the in-world step: the start of a load of this game (once per load).
fn leaves_world_step(prev: u32, step: u32) -> bool {
    prev == MOVE_MAP_STEP && step != MOVE_MAP_STEP
}

/// Whether the step hook sends the "load started" word (`net_watch::KIND_LOADING`) for an advance from `prev` to
/// `step`: the load starts, this game is in a session, and its "finished loading" word will be sent too (show_players'
/// `KIND_LOADED` goes out only while the live switch `show_players` is on). Review 2026-12-05: with `show_players`
/// off, a start word alone held the partner's network period at 33 ms for the 30 s expiry after every load, and its
/// "30 s old" line read like a lost message. So `show_players` off leaves the partner's period as build 19 had it.
fn load_word_due(prev: u32, step: u32, in_session: bool, end_word_sent: bool) -> bool {
    leaves_world_step(prev, step) && in_session && end_word_sent
}

/// The area-lighting controller's update (`0x14064B400`, rcx = `[0x143D70410]`).
const AREA_LIGHT_UPDATE: usize = 0x1_4064_b400 - 0x1_4000_0000;
const AREA_LIGHT_HEAD: [u8; 18] = [0x48, 0x8B, 0xC4, 0x55, 0x56, 0x41, 0x57, 0x48, 0x8D, 0x68, 0xA1, 0x48, 0x81, 0xEC, 0xA0, 0x00, 0x00, 0x00];
static LIGHT_FIXES_LOGGED: AtomicU32 = AtomicU32::new(0);

/// The 0x52 fix (docs/PORT-2.7.2.0.md item 45): the host's area-lighting sync reaches a guest without its
/// instant byte; the guest's MsbLoadWait drain makes it instant (`0x140648800`), but one taken later by the
/// controller update (`0x14064BBF0`, instant 0) is blended over 15 s, draw params and every geometry block,
/// and TexStabilizeWait waits for the geometry. At the controller update's entry, while this game is a
/// session's Client and its own load runs, the queued (+0..+8) and pending (+0xC..+0x14) requests are made
/// instant, as the load path does. Changes in the world keep their blend. Live switch `guest_instant_lighting`.
fn install_area_light_hook(base: usize) {
    let site = base + AREA_LIGHT_UPDATE;
    if !crate::patch::code_matches(site, &AREA_LIGHT_HEAD) {
        log::warn!("join_speed: the area-lighting update at {site:#x} does not read as expected; not hooked");
        return;
    }
    // SAFETY: a byte-checked function entry whose stolen bytes hold no relative instruction; the callback writes
    // the controller's own request bytes (+8, +0x14) on the game thread, before the update reads them.
    let hook = unsafe {
        crate::hook::place_jmp_back(
            "join_speed: AREA_LIGHT_UPDATE",
            site,
            |regs: *mut ilhook::x64::Registers| {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let ctrl = (*regs).rcx as usize;
                    if ctrl < 0x10000 || !LOADING.load(Ordering::Relaxed) || !crate::solo_rules::live_guest_instant_lighting() {
                        return;
                    }
                    let client = crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state == LobbyState::Client).unwrap_or(false);
                    if !client {
                        return;
                    }
                    for (id_at, instant_at) in [(2usize, 8usize), (0xe, 0x14)] {
                        let id = peek::<u16>(ctrl + id_at);
                        if id != 0xffff && peek::<u8>(ctrl + instant_at) == 0 {
                            ((ctrl + instant_at) as *mut u8).write_volatile(1);
                            if LIGHT_FIXES_LOGGED.fetch_add(1, Ordering::Relaxed) < 100 {
                                log::info!(
                                    "join_speed: a lighting change ({id}) taken during this guest's load — made instant, as the load's own path does (step {}, protocol {:?})",
                                    CUR_STEP.load(Ordering::Relaxed),
                                    session_protocol()
                                );
                            }
                        }
                    }
                }));
            },
            ilhook::x64::CallbackOption::None,
            ilhook::x64::HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("join_speed: area-lighting update hooked at {site:#x}");
        }
        Err(e) => log::warn!("join_speed: area-lighting hook failed: {e:?}"),
    }
}

struct StepWatch {
    step: u32,
    since: Instant,
    last: String,
    logs: u32,
}
static STEP_WATCH: Mutex<Option<StepWatch>> = Mutex::new(None);

/// HitStabilizeWait: the character manager's ready byte (WCM+0x1E530), read while it runs. Run 44: calling the
/// step's other readiness queries (`0x140711270` and the like) from this game's frame task crashed the host's
/// first load (an access violation inside `0x140711270` -> `0x14070C87C` -> `0x14070EDD3`): they are not safe
/// outside the step's own call, so only this plain field is read.
fn hit_state(base: usize) -> String {
    let wcm = peek::<usize>(base + 0x3d6_d018);
    if wcm >= 0x10000 && peek::<u8>(wcm + 0x1_e530) != 0 { "character manager ready".to_string() } else { "character manager not ready".to_string() }
}

/// HorseWait's readiness store (`0x140AF8342`: `movzx edi,al` after the world update `0x14061CAE0`); `mov dil,1`
/// makes the step read as ready. Later code reads only dil (guest-load notes). Live switch `quick_horse_wait`: applied
/// once HorseWait has run [`HORSE_CAP`], put back as soon as the step ends, so it caps the step rather than skipping
/// it. What it waits for at that point: the characters, assets and geometry that TexStabilizeWait's snapshot restore
/// re-created (they finish appearing just after the fade; the player's own collision passed HitStabilizeWait).
const HORSE_READY_SITE: &[pelite::pattern::Atom] = pelite::pattern!("89 F0 00 00 00 E8 9E 47 B2 FF 0F B6 F8");
const HORSE_READY_ON: [u8; 3] = [0x40, 0xB7, 0x01];
const HORSE_READY_OFF: [u8; 3] = [0x0F, 0xB6, 0xF8];
const HORSE_CAP: std::time::Duration = std::time::Duration::from_millis(300);
static HORSE_SITE: AtomicUsize = AtomicUsize::new(0);
static HORSE_PATCHED: AtomicBool = AtomicBool::new(false);
/// When the running HorseWait began (set at TexStabilizeWait's advance).
static HORSE_SINCE: Mutex<Option<Instant>> = Mutex::new(None);

/// Every frame: the HorseWait cap applied while the step runs past its cap, removed when it ends.
fn horse_cap() {
    let site = HORSE_SITE.load(Ordering::Relaxed);
    if site == 0 {
        return;
    }
    let running = CUR_STEP.load(Ordering::Relaxed) == 16;
    let past_cap = running && HORSE_SINCE.lock().ok().and_then(|g| *g).is_some_and(|t| t.elapsed() >= HORSE_CAP);
    let want = past_cap && crate::solo_rules::live_quick_horse_wait();
    if HORSE_PATCHED.swap(want, Ordering::Relaxed) == want {
        return;
    }
    let bytes = if want { HORSE_READY_ON } else { HORSE_READY_OFF };
    // SAFETY: the landmark-checked 3-byte store in HorseWait, on the game thread between its calls.
    match unsafe { crate::patch::apply_named("join_speed: the HorseWait store", site as *mut u8, &bytes) } {
        Ok(_) if want => log::info!("join_speed: HorseWait capped at {} ms ({})", HORSE_CAP.as_millis(), horse_state()),
        Ok(_) => {}
        Err(e) => log::warn!("join_speed: HorseWait cap patch failed: {e:?}"),
    }
}

/// HorseWait's guest-side state: the session protocol and the other players' characters here.
fn horse_state() -> String {
    let others = crate::sdk::with_instance::<eldenring::cs::WorldChrMan, _>(|w| {
        let main = w.main_player.as_ref().map(|p| p.as_ptr() as usize);
        let set = &w.player_chr_set;
        let mut out = Vec::new();
        for i in 0..set.capacity as usize {
            // SAFETY: plain reads of a player set entry's pointer and raw status byte.
            let (chr, status) = unsafe {
                let e = set.entries.as_ptr().add(i);
                (std::ptr::read(std::ptr::addr_of!((*e).chr_ins)), std::ptr::read(std::ptr::addr_of!((*e).chr_load_status).cast::<u8>()))
            };
            if let Some(c) = chr
                && Some(c.as_ptr() as usize) != main
            {
                out.push(status.to_string());
            }
        }
        out
    })
    .unwrap_or_default();
    // The readiness counters the world update's queries leave behind (plain reads; guest-load notes).
    let base = BASE.load(Ordering::Relaxed);
    let wcm = peek::<usize>(base + 0x3d6_d018);
    let hit = peek::<usize>(base + 0x3d7_1170);
    let map = peek::<usize>(base + 0x3d7_13b0);
    format!(
        "protocol {:?}, others' characters (load status) [{}]; chr man {} / {} / {}, flag {}; hit {} {} {}; map {} {} {}",
        session_protocol(),
        others.join(" "),
        crate::patch::field::<u32>(wcm, 0x1_e528),
        crate::patch::field::<u8>(wcm, 0x1_e530),
        crate::patch::field::<u8>(wcm, 0x1_e531),
        peek::<u8>(base + 0x3d7_78d6),
        crate::patch::field::<u32>(hit, 0x1_5240),
        crate::patch::field::<u32>(hit, 0x1_5244),
        crate::patch::field::<u32>(hit, 0x1_5248),
        crate::patch::field::<u32>(map, 0x1_9f84),
        crate::patch::field::<u32>(map, 0x1_9f88),
        crate::patch::field::<u32>(map, 0x1_9f8c)
    )
}

/// Every frame while a load runs: HitStabilizeWait's and HorseWait's waits, logged on change.
fn watch_steps() {
    let base = BASE.load(Ordering::Relaxed);
    let step = CUR_STEP.load(Ordering::Relaxed);
    // Logged value 12: EscapeDeathLoop done, HitStabilizeWait running; 16: TexStabilizeWait done, HorseWait running.
    let text = match step {
        12 => format!("HitStabilizeWait {}", hit_state(base)),
        16 => format!("HorseWait {}", horse_state()),
        _ => return,
    };
    let Ok(mut g) = STEP_WATCH.lock() else { return };
    if g.as_ref().is_none_or(|w| w.step != step || w.since.elapsed().as_secs() > 60) {
        *g = Some(StepWatch { step, since: Instant::now(), last: String::new(), logs: 0 });
    }
    let Some(w) = g.as_mut() else { return };
    if w.last == text || w.logs >= 40 {
        return;
    }
    w.logs += 1;
    log::info!("join_speed: {text} at {:.0} ms", w.since.elapsed().as_secs_f32() * 1000.0);
    w.last = text;
}

/// The trip-home watch (docs/plans/2026-12-09b/06 decision 2, live switch `trip_home_watch`; PORT item 175). Live
/// 2026-12-09 and run 33: the trip home ran Cleanup 18 -> 19 and never reached MsbLoad (step 0, normally 0.5 - 0.8 s
/// later); the screen stayed black until Alt+F4. Research 3 (static) found no release the mod could run: the player is
/// told, and the probe lines carry the run machine (`0x1409fc150`'s object, noted by its hook), the cutscene, the map
/// exit and the lobby.
const FINISH_STEP: u32 = 19;
const TRIP_TEXT: &str = "Your game could not finish returning to your world. Close it (Alt+F4) and start again - nothing is lost.";
/// The map-move run's object (`0x1409fc150`'s rcx), noted by its hook (pseudo_multi's ceremony cleanup or
/// session_probe's tracer): atomics only.
static MOVE_RUN: AtomicUsize = AtomicUsize::new(0);
struct TripWatch {
    since: Instant,
    since_ms: u64,
    probes: u32,
    last_probe: Option<Instant>,
    shown: bool,
}
static TRIP: Mutex<Option<TripWatch>> = Mutex::new(None);

/// The map-move run's hook (any thread): its object, for the trip-home probe lines.
pub(crate) fn note_move_run(machine: usize) {
    MOVE_RUN.store(machine, Ordering::Relaxed);
}

/// Whether a stall in Finish still counts (pure): the MoveMapStep was not destroyed and no title exit started since it
/// began (`since_ms`, `gone_ms`, `title_ms` in `net_watch::mono_ms()`): a return to title leaves the step at 19.
fn stall_counts(since_ms: u64, gone_ms: Option<u64>, title_ms: Option<u64>) -> bool {
    gone_ms.is_none_or(|g| g < since_ms) && title_ms.is_none_or(|t| t + TITLE_GRACE_MS < since_ms)
}
/// A title exit this long before the stall began still counts as the cause.
const TITLE_GRACE_MS: u64 = 30_000;

/// Every frame: the load sitting in Finish (step 19) with no MsbLoad.
fn trip_home_frame() {
    let step = CUR_STEP.load(Ordering::Relaxed);
    let Ok(mut g) = TRIP.try_lock() else { return };
    if step != FINISH_STEP || !crate::solo_rules::live_trip_home_watch() {
        *g = None;
        return;
    }
    let now = Instant::now();
    let now_ms = crate::net_watch::mono_ms();
    let w = g.get_or_insert_with(|| TripWatch { since: now, since_ms: now_ms, probes: 0, last_probe: None, shown: false });
    if !stall_counts(w.since_ms, move_map_steps().0, title_exit_at()) {
        return;
    }
    let at = now.saturating_duration_since(w.since);
    let act = unseamless_core::cutscene::trip_home_step(at, w.last_probe.map(|t| now.saturating_duration_since(t)), w.probes, w.shown);
    if act.probe {
        w.probes += 1;
        w.last_probe = Some(now);
        // The object is checked readable before its fields are read (it may be gone by now).
        let m = MOVE_RUN.load(Ordering::Relaxed);
        let m = if m >= 0x10000 && crate::door_watch::readable(m, 0x1a4) { m } else { 0 };
        let protocol = crate::sdk::with_instance::<CSSessionManager, _>(|s| peek::<u32>(s as *const CSSessionManager as usize + 0x10));
        log::info!(
            "join_speed: trip home after Cleanup {:.0} s, no MsbLoad - run machine {} +0x174 {:#x} +0x178 {:#x} +0x188 {:#x} +0x1A1 {:#x} +0x1A2 {:#x}; cutscene {}; map exit {}; lobby {} protocol {:?}",
            at.as_secs_f32(),
            if m != 0 { "seen" } else { "not seen or not readable" },
            peek::<u32>(m + 0x174),
            peek::<u32>(m + 0x178),
            peek::<u32>(m + 0x188),
            peek::<u8>(m + 0x1a1),
            peek::<u8>(m + 0x1a2),
            crate::cutscene_watch::state_text_cached(),
            map_exit_state().map_or_else(|| "?".to_string(), |s| s.to_string()),
            crate::cutscene_watch::lobby_text(),
            protocol
        );
    }
    if act.message {
        w.shown = true;
        drop(g);
        let shown = crate::coop_messages::show(TRIP_TEXT);
        log::info!("join_speed: trip home stalled 10 s after Cleanup -> the player was told to close the game (shown {shown})");
    }
}

/// The map exit's state (InGameStep +0x12A: fade-out, sound fade, the old map), from instant_join's hook at
/// the update's entry: the time spent in each state, once per change.
static EXIT_STATE: Mutex<Option<(u8, Instant)>> = Mutex::new(None);
static EXIT_LOGS: AtomicU32 = AtomicU32::new(0);
/// The last value [`exit_state`] read (`u32::MAX` before the first read).
static EXIT_NOW: AtomicU32 = AtomicU32::new(u32::MAX);

/// The map exit's state as [`exit_state`] last read it (None before the first read). No read of its own: the value is
/// the one of the last InGameStep update, so it keeps its last value while no InGameStep runs (a load). Read by
/// solo_rules' deferred world resets and cutscene_watch's end wait (docs/plans/2026-12-05b/01-cutscene-end-black-screen.md).
pub(crate) fn map_exit_state() -> Option<u8> {
    u8::try_from(EXIT_NOW.load(Ordering::Relaxed)).ok()
}

// ---- docs/plans/2026-12-09b/01-quit-to-title-leaves-first.md (live switch `title_leave`, PORT item 170) ----------
//
// R1 (static, read-only): the in-game step's update (`0x140AFBEB0`) starts the map exit (+0x12A 0 -> 5) on any of
// several requests; for the system menu's request (the byte `[[CSMenuMan 0x143D72840]+8]+0x5D`, written 1 only by a
// menu callback `0x1407A4BD0` (a std::function the pause menu's two quit sequences build, `0x14079EA30` and
// `0x1407EE250`) it writes the exit kind `[[0x143D74F28]+0x10]+0x180 = 4` (`0x140AFC42F`); for GameMan's warp request
// (+0x10) it writes 3 (`0x140AFC3E1`). No other writer stores 4 there (the other writers store 1, 2 or 3; the reset to
// 0 is `0x140A33076`). So kind 4, written in this exit's first frame, is the title return; the leave the exit makes
// later is the TestNetStep destructor's (`0x140B07910`, caller rva 0xb07b5f), the same call on host and guest (R4).
// R2: no step charted after `~MoveMapStep` on a quit (none is built: the fallback reads that).
// Re-derive after a patch: the guards below (the kind's store with its global, the menu byte's store with CSMenuMan).

/// `mov rax,[0x143D74F28]; mov rax,[rax+0x10]; mov dword [rax+0x180], 4` in the in-game update (the title exit kind).
const EXIT_KIND_TITLE_OFFSET: usize = 0x1_40af_c424 - 0x1_4000_0000;
const EXIT_KIND_TITLE_PROLOGUE: [u8; 21] =
    [0x48, 0x8B, 0x05, 0xFD, 0x8A, 0x27, 0x03, 0x48, 0x8B, 0x40, 0x10, 0xC7, 0x80, 0x80, 0x01, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00];
/// `mov rax,[CSMenuMan]; mov rax,[rax+8]; mov byte [rax+0x5D], 1` in the menu's quit callback.
const MENU_TITLE_REQUEST_OFFSET: usize = 0x1_407a_4c07 - 0x1_4000_0000;
const MENU_TITLE_REQUEST_PROLOGUE: [u8; 15] = [0x48, 0x8B, 0x05, 0x32, 0xDC, 0x5C, 0x03, 0x48, 0x8B, 0x40, 0x08, 0xC6, 0x40, 0x5D, 0x01];
/// The exit kind's owner (`[0x143D74F28]`, +0x10, kind at +0x180) and CSMenuMan (`[0x143D72840]`, +8, request +0x5D).
const EXIT_KIND_OWNER_OFFSET: usize = 0x1_43d7_4f28 - 0x1_4000_0000;
const TITLE_MENU_MAN_OFFSET: usize = 0x1_43d7_2840 - 0x1_4000_0000;
/// GameMan (`[0x143D709A8]`), its warp request at +0x10.
const TITLE_GAME_MAN_OFFSET: usize = 0x1_43d7_09a8 - 0x1_4000_0000;
/// Both guards read as charted at install: the title signal is read (else the fallback alone).
static TITLE_SIGNAL_OK: AtomicBool = AtomicBool::new(false);
/// The exit kind on the last in-world frame (`u32::MAX`: not read).
static KIND_AT_REST: AtomicU32 = AtomicU32::new(u32::MAX);
/// The last exit start: `net_watch::mono_ms() + 1` (0 none) and what it read (kind now | kind before << 8 | menu << 16 |
/// warp << 17 | title << 18).
static EXIT_START_MS: AtomicU64 = AtomicU64::new(0);
static EXIT_START_READ: AtomicU32 = AtomicU32::new(0);
/// The last title exit start (`mono_ms() + 1`, 0 none).
static TITLE_EXIT_MS: AtomicU64 = AtomicU64::new(0);
/// The last `~MoveMapStep` and MoveMapStep constructor (flag 2000 off / on; `mono_ms() + 1`, 0 none).
static STEP_GONE_MS: AtomicU64 = AtomicU64::new(0);
static STEP_BUILT_MS: AtomicU64 = AtomicU64::new(0);
/// MoveMapStep's flag: its constructor sets it on, its destructor off (flag_sync's setter hook, every caller).
pub(crate) const MOVE_MAP_STEP_FLAG: u32 = 2000;

fn ms_stamp(v: u64) -> Option<u64> {
    v.checked_sub(1)
}

/// flag_sync's setter hook: flag 2000 set (`on`: a MoveMapStep was built; off: one was destroyed). Atomics only (any
/// thread).
pub(crate) fn note_move_map_step(on: bool) {
    let at = crate::net_watch::mono_ms() + 1;
    if on { STEP_BUILT_MS.store(at, Ordering::Relaxed) } else { STEP_GONE_MS.store(at, Ordering::Relaxed) }
}

/// The last `~MoveMapStep` and MoveMapStep constructor, in `net_watch::mono_ms()` (None: none this process).
pub(crate) fn move_map_steps() -> (Option<u64>, Option<u64>) {
    (ms_stamp(STEP_GONE_MS.load(Ordering::Relaxed)), ms_stamp(STEP_BUILT_MS.load(Ordering::Relaxed)))
}

/// The last title exit's start (`net_watch::mono_ms()`), None when none was read.
pub(crate) fn title_exit_at() -> Option<u64> {
    ms_stamp(TITLE_EXIT_MS.load(Ordering::Relaxed))
}

/// The last exit start's reading for the leave line: (ms ago, kind now, kind before, menu request, warp requested,
/// title), None before the first or when the title signal is not read.
pub(crate) fn exit_start() -> Option<(u64, u32, u32, bool, bool, bool)> {
    let at = ms_stamp(EXIT_START_MS.load(Ordering::Relaxed))?;
    let r = EXIT_START_READ.load(Ordering::Relaxed);
    let ago = crate::net_watch::mono_ms().saturating_sub(at);
    Some((ago, r & 0xff, (r >> 8) & 0xff, r & (1 << 16) != 0, r & (1 << 17) != 0, r & (1 << 18) != 0))
}

/// The exit kind now (`u32::MAX` when its owner is not there).
fn exit_kind(base: usize) -> u32 {
    let owner = peek::<usize>(base + EXIT_KIND_OWNER_OFFSET);
    let inner = peek::<usize>(owner + 0x10);
    if inner < 0x10000 { u32::MAX } else { peek::<u32>(inner + 0x180) }
}

/// At the in-game update's entry: the exit kind on in-world frames, and on the frame after the exit started (state 0 ->
/// not 0) the title request's reading ([`unseamless_core::title_leave::is_title_exit`]). Game thread.
fn title_watch(prev: u32, state: u8) {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 || !TITLE_SIGNAL_OK.load(Ordering::Relaxed) {
        return;
    }
    if state == 0 {
        KIND_AT_REST.store(exit_kind(base), Ordering::Relaxed);
        return;
    }
    if prev != 0 {
        return;
    }
    let menu = peek::<usize>(base + TITLE_MENU_MAN_OFFSET);
    let menu_data = peek::<usize>(menu + 8);
    let game_man = peek::<usize>(base + TITLE_GAME_MAN_OFFSET);
    let start = unseamless_core::title_leave::ExitStart {
        kind_now: exit_kind(base),
        kind_before: KIND_AT_REST.load(Ordering::Relaxed),
        menu_request: menu_data >= 0x10000 && peek::<u8>(menu_data + 0x5d) != 0,
        warp_requested: game_man >= 0x10000 && peek::<u8>(game_man + 0x10) != 0,
    };
    let title = unseamless_core::title_leave::is_title_exit(start);
    let at = crate::net_watch::mono_ms() + 1;
    let read = (start.kind_now & 0xff)
        | ((start.kind_before & 0xff) << 8)
        | (u32::from(start.menu_request) << 16)
        | (u32::from(start.warp_requested) << 17)
        | (u32::from(title) << 18);
    EXIT_START_READ.store(read, Ordering::Relaxed);
    EXIT_START_MS.store(at, Ordering::Relaxed);
    if title {
        TITLE_EXIT_MS.store(at, Ordering::Relaxed);
    }
    if EXIT_LOGS.load(Ordering::Relaxed) < 400 {
        let kind = |k: u32| if k == u32::MAX { "?".to_string() } else { k.to_string() };
        log::info!(
            "join_speed: map exit started - exit kind {} (before {}), menu title request {}, warp requested {} -> {}",
            kind(start.kind_now),
            kind(start.kind_before),
            u8::from(start.menu_request),
            u8::from(start.warp_requested),
            if title { "a return to title" } else { "not a title return" }
        );
    }
}

/// Check the title signal's guards (install, before any hook of ours could sit on them: neither site is hooked).
fn install_title_signal(base: usize) {
    let ok = crate::patch::code_matches(base + EXIT_KIND_TITLE_OFFSET, &EXIT_KIND_TITLE_PROLOGUE)
        && crate::patch::code_matches(base + MENU_TITLE_REQUEST_OFFSET, &MENU_TITLE_REQUEST_PROLOGUE);
    TITLE_SIGNAL_OK.store(ok, Ordering::Relaxed);
    if ok {
        log::info!("join_speed: the title request is read at each map exit's start (title_leave)");
    } else {
        log::warn!("join_speed: the title exit kind or the menu's request store does not read as expected; title_leave uses its fallback alone");
    }
}

pub fn exit_state(ingame_step: usize) {
    if ingame_step < 0x10000 {
        return;
    }
    let state = peek::<u8>(ingame_step + 0x12a);
    let prev = EXIT_NOW.swap(u32::from(state), Ordering::Relaxed);
    title_watch(prev, state);
    let Ok(mut g) = EXIT_STATE.try_lock() else { return };
    match g.as_ref() {
        Some((s, _)) if *s == state => {}
        prev => {
            if let Some((s, t)) = prev
                && EXIT_LOGS.fetch_add(1, Ordering::Relaxed) < 400
            {
                log::info!("join_speed: map exit state {s} lasted {:.0} ms (now {state})", t.elapsed().as_secs_f32() * 1000.0);
            }
            *g = Some((state, Instant::now()));
        }
    }
}

/// The per-member read's allowed-types table (`0x140CB110C`, 0x76 bytes, index type - 3) after the check's
/// code `0x140CB10D0` (landmark, +0x3C).
const READ_TABLE_SITE: &[pelite::pattern::Atom] = pelite::pattern!("45 32 C0 83 C2 FD 83 FA 75 77 21");
const READ_TABLE_LEN: usize = 0x76;
static READ_TABLE: AtomicUsize = AtomicUsize::new(0);
/// While a trip's reload reads everything: the table's bytes from before, and since when.
static READS_OPEN: Mutex<Option<(Vec<u8>, Instant)>> = Mutex::new(None);

fn session_protocol() -> Option<u32> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| peek::<u32>(s as *const CSSessionManager as usize + 0x10))
}

/// At TexStabilizeWait's start: a protocol-7 load reads every type from here on.
fn open_reads() {
    let site = READ_TABLE.load(Ordering::Relaxed);
    if site == 0 || !crate::solo_rules::live_reentry_reads_all() || session_protocol() != Some(7) {
        return;
    }
    let Ok(mut open) = READS_OPEN.lock() else { return };
    if open.is_some() {
        return;
    }
    // SAFETY: the landmark-checked table in .text (0x76 bytes), read and written on the game thread, which
    // is where the read check runs.
    match unsafe { crate::patch::apply_named("join_speed: the TexStabilizeWait read table", site as *mut u8, &[0u8; READ_TABLE_LEN]) } {
        Ok(orig) => {
            log::info!("join_speed: this trip's reload reads every message type from TexStabilizeWait on");
            *open = Some((orig, Instant::now()));
        }
        Err(e) => log::warn!("join_speed: opening the read table failed: {e:?}"),
    }
}

/// Every frame: the table back once the session is out of protocol 7 (or a minute passed).
fn close_reads() {
    let Ok(mut open) = READS_OPEN.try_lock() else { return };
    let Some((orig, since)) = open.as_ref() else { return };
    if session_protocol() == Some(7) && since.elapsed().as_secs() < 60 {
        return;
    }
    let site = READ_TABLE.load(Ordering::Relaxed);
    // SAFETY: the same table, its own bytes from before.
    match unsafe { crate::patch::apply_named("join_speed: the TexStabilizeWait read table", site as *mut u8, orig) } {
        Ok(_) => log::info!("join_speed: the read table is back ({:.1} s open, protocol {:?})", since.elapsed().as_secs_f32(), session_protocol()),
        Err(e) => log::warn!("join_speed: restoring the read table failed: {e:?}"),
    }
    *open = None;
}

fn install_tex_watch(base: usize) {
    let reads = |site: usize, bytes: &[u8]| crate::patch::code_matches(site, bytes);
    if !TEX_QUERIES.iter().all(|(off, bytes)| reads(base + off, bytes)) {
        log::warn!("join_speed: a TexStabilizeWait query does not read as expected; its checks are not logged");
        return;
    }
    let site = base + TEX_STEP_OFFSET;
    if !reads(site, &TEX_STEP_PROLOGUE) {
        log::warn!("join_speed: TexStabilizeWait at {site:#x} does not read as expected; its checks are not logged");
        return;
    }
    TEX_QUERIES_OK.store(true, Ordering::Relaxed);
    // SAFETY: a byte-checked function entry whose stolen bytes hold no relative instruction; the callback
    // makes the step's own queries and logs (registers untouched).
    let hook = unsafe {
        crate::hook::place_jmp_back(
            "join_speed: TEX_STEP_OFFSET",
            site,
            |regs: *mut ilhook::x64::Registers| {
                let _ = std::panic::catch_unwind(|| tex_watch((*regs).rcx as usize));
            },
            ilhook::x64::CallbackOption::None,
            ilhook::x64::HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => std::mem::forget(h),
        Err(e) => log::warn!("join_speed: TexStabilizeWait hook failed: {e:?}"),
    }
}

fn split_mark(i: usize) {
    let Ok(mut g) = SPLIT.lock() else { return };
    let Some(split) = g.as_mut() else { return };
    let frame = FRAMES.load(Ordering::Relaxed).wrapping_sub(split.frame0);
    let mark = &mut split.marks[i];
    mark.1 += 1;
    if mark.0.is_none() {
        mark.0 = Some((split.start.elapsed().as_secs_f32() * 1000.0, frame));
    }
}

fn pending_count(base: usize) -> u32 {
    peek::<u32>(peek::<usize>(base + PENDING_GLOBAL) + 0x40)
}

/// Opened at Cleanup's advance (Finish starts), closed and logged at the next advance (BeginInit's).
fn split_step(step: u32) {
    let Ok(mut g) = SPLIT.lock() else { return };
    if let Some(split) = g.take() {
        let ms = split.start.elapsed().as_secs_f32() * 1000.0;
        let frames = FRAMES.load(Ordering::Relaxed).wrapping_sub(split.frame0);
        let marks: Vec<String> = SPLIT_HOOKS
            .iter()
            .zip(split.marks.iter())
            .map(|((name, _, _), (first, calls))| match first {
                Some((at, frame)) => format!("{name} from {at:.0} ms (frame {frame}, {calls} calls)"),
                None => format!("{name} not called"),
            })
            .collect();
        log::info!(
            "join_speed: Finish split — {ms:.0} ms over {frames} frames; {}; pending count {} at the start, last non-zero at {:?} ms",
            marks.join(", "),
            split.pending_first,
            split.pending_last_nonzero.map(|t| t.round())
        );
    }
    if step == 19 {
        let base = Some(BASE.load(Ordering::Relaxed)).filter(|b| *b != 0);
        *g = Some(Split {
            start: Instant::now(),
            frame0: FRAMES.load(Ordering::Relaxed),
            marks: Default::default(),
            pending_first: base.map_or(0, pending_count),
            pending_last_nonzero: None,
        });
    }
}

fn split_frame() {
    FRAMES.fetch_add(1, Ordering::Relaxed);
    let Ok(mut g) = SPLIT.lock() else { return };
    let Some(split) = g.as_mut() else { return };
    let base = BASE.load(Ordering::Relaxed);
    if base != 0 && pending_count(base) != 0 {
        split.pending_last_nonzero = Some(split.start.elapsed().as_secs_f32() * 1000.0);
    }
}

fn install_split_hooks(base: usize) {
    for (i, (name, va, prologue)) in SPLIT_HOOKS.iter().enumerate() {
        let site = base + (va - 0x1_4000_0000);
        if !crate::patch::code_matches(site, prologue) {
            log::warn!("join_speed: {name} at {site:#x} does not read as expected; not timed");
            continue;
        }
        // SAFETY: a byte-checked function entry whose stolen bytes hold no relative instruction; the
        // callback only notes the time (registers untouched).
        let hook = unsafe {
            crate::hook::place_jmp_back(
                name,
                site,
                move |_regs: *mut ilhook::x64::Registers| {
                    let _ = std::panic::catch_unwind(|| split_mark(i));
                },
                ilhook::x64::CallbackOption::None,
                ilhook::x64::HookFlags::empty(),
            )
        };
        match hook {
            Ok(h) => std::mem::forget(h),
            Err(e) => log::warn!("join_speed: {name} hook failed: {e:?}"),
        }
    }
}

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects.
    unsafe { (addr as *const T).read_volatile() }
}

pub fn install(base: usize) {
    let site = base + STEP_OFFSET;
    let ok = crate::patch::code_matches(site, &STEP_PROLOGUE);
    if ok {
        // SAFETY: a byte-checked function entry with no relative instructions in the stolen bytes; the
        // callback reads one field of the step machine and logs.
        let hook = unsafe {
            crate::hook::place_jmp_back(
                "join_speed: STEP_OFFSET",
                site,
                |regs: *mut ilhook::x64::Registers| {
                    let _ = std::panic::catch_unwind(|| {
                        let step = peek::<u32>((*regs).rcx as usize + 0x48);
                        log_step(step);
                        split_step(step);
                        let prev = CUR_STEP.swap(step, Ordering::Relaxed);
                        // The others hear the moment this game's load starts (net_watch keeps 33 ms on their side
                        // until this game's "finished loading" word, show_players' KIND_LOADED). Only while that end
                        // word is sent (live switch show_players), so start and end always come as a pair.
                        if load_word_due(prev, step, crate::boss_rules::in_session_now(), crate::solo_rules::live_show_players()) {
                            crate::progress::report(crate::net_watch::KIND_LOADING, crate::world_load::seq(), String::new());
                        }
                        if step == 16 && let Ok(mut h) = HORSE_SINCE.lock() {
                            *h = Some(Instant::now());
                        }
                        if !LOADING.swap(step <= 16, Ordering::Relaxed) && step <= 16 {
                            LOADS.fetch_add(1, Ordering::Relaxed);
                        }
                        if step == 15 {
                            open_reads();
                        }
                        crate::net_trace::detail_for(20, "this game is loading");
                    });
                },
                ilhook::x64::CallbackOption::None,
                ilhook::x64::HookFlags::empty(),
            )
        };
        if let Ok(h) = hook {
            std::mem::forget(h);
            log::info!("join_speed: MoveMapStep step advance hooked at {site:#x}");
        }
    } else {
        log::warn!("join_speed: the step advance at {site:#x} does not read as expected; no step timing");
    }
    BASE.store(base, Ordering::Relaxed);
    install_title_signal(base);
    install_split_hooks(base);
    install_tex_watch(base);
    install_blend_hook(base);
    install_area_light_hook(base);
    if let Some(h) = crate::patch::resolve_landmark("HorseWait readiness store", HORSE_READY_SITE, 10, 0x0F) {
        HORSE_SITE.store(h as usize, Ordering::Relaxed);
    }
    if let Some(t) = crate::patch::resolve_landmark("per-member read allowed-types table", READ_TABLE_SITE, 0x3C, 0x00) {
        READ_TABLE.store(t as usize, Ordering::Relaxed);
    }
    if let Some(tex) = crate::patch::resolve_landmark("MoveMapStep texture wait cap", TEX_CAP_SITE, 8, 0xF0) {
        TEX_SITE.store(tex as usize, Ordering::Relaxed);
    }
    if let Some(lod) = crate::patch::resolve_landmark("CurrentLodBlockWait blocks-loaded branch", LOD_WAIT_SITE, 7, 0x74) {
        LOD_SITE.store(lod as usize, Ordering::Relaxed);
    }
}

fn log_step(step: u32) {
    if STEP_LOGS.fetch_add(1, Ordering::Relaxed) >= STEP_LOG_MAX {
        return;
    }
    let now = Instant::now();
    let Ok(mut last) = LAST_STEP.lock() else { return };
    let since = last.map(|(t, s)| (now.duration_since(t).as_secs_f32() * 1000.0, s));
    *last = Some((now, step));
    let protocol = crate::sdk::with_instance::<CSSessionManager, _>(|s| peek::<u32>(s as *const CSSessionManager as usize + 0x10));
    // The guest's queued block claims (owner map MOM = [SM+0x30]: +0x2054 count, +0x2080 timer).
    let claims = crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        let mom = peek::<usize>(s as *const CSSessionManager as usize + 0x30);
        (peek::<u32>(mom + 0x2054), peek::<f32>(mom + 0x2080))
    });
    let name = |i: u32| STEP_NAMES.get(i as usize + 1).copied().unwrap_or("?");
    match since {
        Some((ms, prev)) if ms < 60_000.0 => {
            log::info!(
                "join_speed: {} took {ms:.0} ms (steps {prev} -> {step}, protocol {protocol:?}, block claims queued {:?})",
                name(prev),
                claims
            )
        }
        _ => log::info!("join_speed: load step {step} (protocol {protocol:?})"),
    }
}

/// Every frame on the game thread.
pub fn tick() {
    let _ = std::panic::catch_unwind(|| {
        split_frame();
        close_reads();
        watch_steps();
        trip_home_frame();
        horse_cap();
        tex_cap();
        lod_wait();
        world_sync_after_join();
        skip_arrival();
        reply_due();
    });
}

/// GameMan (`[0x143D709A8]`) and its one-shot "no load-in motion" byte +0xBF4.
const GAME_MAN_OFFSET: usize = 0x1_43d7_09a8 - 0x1_4000_0000;
const ARRIVAL_SKIP: usize = 0xbf4;
/// The game's own setter `0x14067BB50` (`mov rax,[GameMan]; mov [rax+0xBF4],cl; ret`), checked so the offset is
/// the one this build of the game uses.
const ARRIVAL_SETTER: usize = 0x1_4067_bb50 - 0x1_4000_0000;
const ARRIVAL_SETTER_BYTES: [u8; 14] = [0x48, 0x8B, 0x05, 0x51, 0x4E, 0x6F, 0x03, 0x88, 0x88, 0xF4, 0x0B, 0x00, 0x00, 0xC3];
/// 0 unchecked, 1 usable, 2 not as expected.
static ARRIVAL_STATE: AtomicU32 = AtomicU32::new(0);
/// This game set the byte and the game has not yet taken it.
static ARRIVAL_SET: AtomicBool = AtomicBool::new(false);
static ARRIVAL_LOGS: AtomicU32 = AtomicU32::new(0);

/// No summon motion for a guest that is already in the session (owner 2026-12-02: after a grace trip together "it
/// has the whole resummon animation ... I want them to just be in the world"). Static analysis of 2.7.2.0
/// (docs/PORT-2.7.2.0.md item 70): every load ends in the Lua handler InGameStart (`0x14059A690`, from
/// HorseWait), which for a white phantom (chr type 1/17/19) waits 0.3 s, shows the character (OnEnableDraw) and
/// plays its RoleParam arrival animation through SynchroAnim (seen by everyone), unless its script object's +0x16
/// is set (`0x1405A15B4`). The script object's constructor (`0x140597D00`) copies +0x16 from GameMan+0xBF4 and
/// clears it: the game's own one-shot, set before cutscene and event warps. While this game is a session's
/// Client and its own load runs, the byte is set; the character is still shown, without the motion.
fn skip_arrival() {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 {
        return;
    }
    if ARRIVAL_STATE.load(Ordering::Relaxed) == 0 {
        let ok = crate::patch::code_matches(base + ARRIVAL_SETTER, &ARRIVAL_SETTER_BYTES);
        ARRIVAL_STATE.store(if ok { 1 } else { 2 }, Ordering::Relaxed);
        if !ok {
            log::warn!("join_speed: the load-in motion setter does not read as expected; the guest's arrival motion stays");
        }
    }
    if ARRIVAL_STATE.load(Ordering::Relaxed) != 1 {
        return;
    }
    let gm = peek::<usize>(base + GAME_MAN_OFFSET);
    if gm < 0x10000 {
        return;
    }
    let byte = (gm + ARRIVAL_SKIP) as *mut u8;
    let client = crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state == LobbyState::Client)
        .unwrap_or(false);
    let now = peek::<u8>(gm + ARRIVAL_SKIP);
    if ARRIVAL_SET.load(Ordering::Relaxed) && now == 0 {
        ARRIVAL_SET.store(false, Ordering::Relaxed);
        if ARRIVAL_LOGS.fetch_add(1, Ordering::Relaxed) < 20 {
            log::info!(
                "join_speed: this guest's load took the no-arrival-motion mark (step {})",
                CUR_STEP.load(Ordering::Relaxed)
            );
        }
    }
    if client && LOADING.load(Ordering::Relaxed) && now == 0 {
        // SAFETY: a byte of the live GameMan singleton (checked above against the game's own setter), written on
        // the game thread, as the game's setter does.
        unsafe { byte.write_volatile(1) };
        ARRIVAL_SET.store(true, Ordering::Relaxed);
    } else if !client && ARRIVAL_SET.swap(false, Ordering::Relaxed) && now == 1 {
        // Out of the session with the mark still unused: put it back so this game's own next load is untouched.
        unsafe { byte.write_volatile(0) };
    }
}

fn tex_cap() {
    let site = TEX_SITE.load(Ordering::Relaxed);
    let want = crate::solo_rules::live_quick_tex_wait();
    if site == 0 || TEX_ON.swap(want, Ordering::Relaxed) == want {
        return;
    }
    let bytes = if want { TEX_CAP_ON } else { TEX_CAP_OFF };
    // SAFETY: the landmark-checked immediate of MoveMapStep's constructor (2 bytes), read by new loads.
    match unsafe { crate::patch::apply_named("join_speed: the texture wait cap", site as *mut u8, &bytes) } {
        Ok(_) => log::info!("join_speed: texture wait cap for loads into another's world {}", if want { "1 s" } else { "30 s (vanilla)" }),
        Err(e) => log::warn!("join_speed: texture wait cap patch failed: {e:?}"),
    }
}

fn lod_wait() {
    let site = LOD_SITE.load(Ordering::Relaxed);
    let want = crate::solo_rules::live_quick_lod_wait();
    if site == 0 || LOD_ON.swap(want, Ordering::Relaxed) == want {
        return;
    }
    let bytes: [u8; 2] = if want { [0x90, 0x90] } else { [0x74, 0x17] };
    // SAFETY: the landmark-checked two-byte branch in CurrentLodBlockWait.
    match unsafe { crate::patch::apply_named("join_speed: the CurrentLodBlockWait branch", site as *mut u8, &bytes) } {
        Ok(_) => log::info!("join_speed: CurrentLodBlockWait {}", if want { "no longer waits for the blocks" } else { "waits for the blocks (vanilla)" }),
        Err(e) => log::warn!("join_speed: LOD wait patch failed: {e:?}"),
    }
}

/// The moment a guest reaches Ingame: the session's 3 s / 5 s sync timers made due once.
fn world_sync_after_join() {
    let state = crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        let addr = s as *const CSSessionManager as usize;
        (addr, crate::session::read(s).lobby_state == LobbyState::Client && peek::<u32>(addr + 0x10) == 6)
    });
    let Some((g, ingame_client)) = state else { return };
    let was = WAS_INGAME_CLIENT.swap(ingame_client, Ordering::Relaxed);
    if !ingame_client || was || !crate::solo_rules::live_quick_world_sync() {
        return;
    }
    make_sync_due(g);
    log::info!("join_speed: in the host's world — its characters' sync timers made due now");
}

/// The session's character-sync timers (+0x1D4 3 s, +0x1D8 5 s; among them the wanted-characters list,
/// packet 0x16) made due on its next update. Also used by horse_watch the moment a remote horse appears.
pub fn sync_now() {
    if let Some(g) = crate::sdk::with_instance::<CSSessionManager, _>(|s| s as *const CSSessionManager as usize) {
        make_sync_due(g);
    }
}

fn make_sync_due(g: usize) {
    // SAFETY: the live session manager's own sync timers (f32 seconds counted up by `0x140CB7EB0`), on
    // the game thread; set to their periods so they are due on the next update.
    unsafe {
        ((g + 0x1d4) as *mut f32).write_volatile(3.0);
        ((g + 0x1d8) as *mut f32).write_volatile(5.0);
    }
}

/// The shortest time between two replies this module makes due (so at most 4 extra 0x17 a second).
const REPLY_MIN_GAP: Duration = Duration::from_millis(250);
/// A wanted list read less than this after the same sender's previous one is off that game's own 5 s timer
/// (CSSessionManager +0x1D8, about 5.0-5.07 s apart): a `sync_now` there (a horse summon or nudge, a join, a load).
const OFF_CADENCE: Duration = Duration::from_millis(4500);
/// The "made due now" lines: every one of the first [`REPLY_FIRST_LINES`] of a session, after that only those answering
/// an off-cadence list (the ones the one-run proof ties to a summon), all within [`REPLY_LINES`]; the 30 s count line
/// counts every one. Routine lists come every 5 s per sender, so a flat cap of 30 ran out about 150 s into a session.
const REPLY_FIRST_LINES: u32 = 10;
const REPLY_LINES: u32 = 300;
const REPLY_REPORT_EVERY: Duration = Duration::from_secs(30);
/// Senders whose last wanted-list read time is kept (a session has at most 3 others; the oldest goes first).
const READ_SENDERS: usize = 8;
/// Set by net_trace's read hook when a wanted-characters list (0x16) was read; taken by [`reply_due`].
static REPLY_DUE: AtomicBool = AtomicBool::new(false);
/// The shortest off-cadence gap (ms) among the lists read since the last reply made due; `u32::MAX` = none.
static OFF_CADENCE_GAP: AtomicU32 = AtomicU32::new(u32::MAX);
/// Per sender (the per-member read's member pointer, a key only, never read): when its last wanted list was read.
/// Only the read hook takes it, with `try_lock` (a missed time only labels one line as routine).
static READ_TIMES: Mutex<Vec<(usize, Instant)>> = Mutex::new(Vec::new());
/// When this module last made the reply due, and since when a read has been waiting for it (the game thread's).
static REPLY_STATE: Mutex<ReplyState> = Mutex::new(ReplyState { last: None, waiting_since: None });
/// Replies made due this session, and the line counter.
static REPLIES: AtomicU32 = AtomicU32::new(0);
static REPLY_LOGS: AtomicU32 = AtomicU32::new(0);
/// When the count line was last considered, and the count it last showed.
static REPLY_REPORT: Mutex<Option<(Instant, u32)>> = Mutex::new(None);

struct ReplyState {
    last: Option<Instant>,
    waiting_since: Option<Instant>,
}

/// From net_trace's per-member read hook: this game read a wanted-characters list (0x16) from `member` (used as a key,
/// never read). Sets the flag; notes the time since that sender's previous list (a `try_lock` on a lock only the hook
/// takes; no game read).
pub fn wanted_list_read(member: usize) {
    REPLY_DUE.store(true, Ordering::Relaxed);
    let Ok(mut times) = READ_TIMES.try_lock() else { return };
    if let Some(gap) = read_gap(&mut times, member, Instant::now())
        && gap < OFF_CADENCE
    {
        OFF_CADENCE_GAP.fetch_min(gap.as_millis().min(u128::from(u32::MAX - 1)) as u32, Ordering::Relaxed);
    }
}

/// The time since `member`'s previous wanted list (pure on its table): `None` for a sender's first list. Notes `now`
/// as its latest; a new sender over [`READ_SENDERS`] replaces the one heard from longest ago.
fn read_gap(times: &mut Vec<(usize, Instant)>, member: usize, now: Instant) -> Option<Duration> {
    if let Some(e) = times.iter_mut().find(|e| e.0 == member) {
        let gap = now.saturating_duration_since(e.1);
        e.1 = now;
        return Some(gap);
    }
    if times.len() >= READ_SENDERS
        && let Some(i) = times.iter().enumerate().min_by_key(|(_, e)| e.1).map(|(i, _)| i)
    {
        times.swap_remove(i);
    }
    times.push((member, now));
    None
}

/// Whether a reply made due gets its line (pure): the `n`th of the session, `off_gap` = the off-cadence gap of the list
/// it answers (`None`: on its sender's cadence, or a sender's first list).
fn reply_logged(n: u32, off_gap: Option<u32>) -> bool {
    n <= REPLY_FIRST_LINES || off_gap.is_some()
}

/// One frame's decision for a read wanted list (pure): `due` = a list was read and not yet answered, `since_last` = the
/// time since this module last made the reply due (`None`: never). Returns (write the timer now, keep the read for a
/// later frame). A read inside [`REPLY_MIN_GAP`] is kept, never dropped.
fn reply_step(due: bool, since_last: Option<Duration>) -> (bool, bool) {
    match (due, since_last) {
        (false, _) => (false, false),
        (true, Some(gap)) if gap < REPLY_MIN_GAP => (false, true),
        (true, _) => (true, false),
    }
}

/// Every frame on the game thread: a read wanted list makes this game's own reply due (live switch
/// `quick_wanted_reply`, in a session as Host or Client).
fn reply_due() {
    report_replies();
    if !REPLY_DUE.swap(false, Ordering::Relaxed) {
        return;
    }
    let session = crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        (s as *const CSSessionManager as usize, matches!(crate::session::read(s).lobby_state, LobbyState::Host | LobbyState::Client))
    });
    // Out of a session or with the switch off the read is dropped (a stale read never fires later).
    let Some((g, true)) = session.filter(|_| crate::solo_rules::live_quick_wanted_reply()) else {
        OFF_CADENCE_GAP.store(u32::MAX, Ordering::Relaxed);
        if let Ok(mut st) = REPLY_STATE.lock() {
            st.waiting_since = None;
        }
        return;
    };
    let Ok(mut st) = REPLY_STATE.lock() else {
        REPLY_DUE.store(true, Ordering::Relaxed);
        return;
    };
    let now = Instant::now();
    let waiting = *st.waiting_since.get_or_insert(now);
    let (write, keep) = reply_step(true, st.last.map(|t| now.duration_since(t)));
    if keep {
        REPLY_DUE.store(true, Ordering::Relaxed);
    }
    if !write {
        return;
    }
    make_reply_due(g);
    st.last = Some(now);
    st.waiting_since = None;
    let n = REPLIES.fetch_add(1, Ordering::Relaxed) + 1;
    let off_gap = Some(OFF_CADENCE_GAP.swap(u32::MAX, Ordering::Relaxed)).filter(|ms| *ms != u32::MAX);
    if reply_logged(n, off_gap) && crate::door_watch::take_line(&REPLY_LOGS, REPLY_LINES, "join_speed: wanted-list replies") {
        let list = match off_gap {
            Some(ms) => format!("off cadence: {ms} ms after that sender's previous list"),
            None => "on its sender's cadence".to_string(),
        };
        log::info!(
            "join_speed: a wanted-characters list was read — reply made due now (reply {n} this session; {list}; held {} ms by the gap)",
            now.duration_since(waiting).as_millis()
        );
    }
}

/// Every [`REPLY_REPORT_EVERY`]: the session's count of early replies, when it changed.
fn report_replies() {
    let n = REPLIES.load(Ordering::Relaxed);
    let Ok(mut g) = REPLY_REPORT.try_lock() else { return };
    let now = Instant::now();
    let (since, shown) = *g.get_or_insert((now, 0));
    if now.duration_since(since) < REPLY_REPORT_EVERY {
        return;
    }
    *g = Some((now, n));
    if n != shown {
        log::info!("join_speed: {n} wanted lists answered early this session");
    }
}

/// This game's own wanted-characters reply (0x17) made due on the session's next 67 ms tick: CSSessionManager +0x1D4
/// (the 3 s timer) only; +0x1D8 (the 5 s timer, among others this game's own wanted list) is left alone.
fn make_reply_due(g: usize) {
    // SAFETY: the live session manager's own 3 s timer (f32 seconds counted up by `0x140CB7EB0`, which zeroes it on a
    // tick once it reached 3.0), on the game thread; set to its period, as make_sync_due does.
    unsafe { ((g + 0x1d4) as *mut f32).write_volatile(3.0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_return_to_title_or_a_destroyed_step_is_not_a_stalled_trip_home() {
        assert!(stall_counts(100_000, None, None));
        assert!(stall_counts(100_000, Some(90_000), Some(60_000)));
        assert!(!stall_counts(100_000, Some(100_500), None));
        assert!(!stall_counts(100_000, None, Some(80_000)));
        assert!(!stall_counts(100_000, None, Some(100_200)));
    }

    #[test]
    fn a_wanted_list_is_answered_at_once_but_not_more_than_every_quarter_second() {
        // Nothing read: nothing to do, nothing kept.
        assert_eq!(reply_step(false, None), (false, false));
        assert_eq!(reply_step(false, Some(Duration::from_millis(10))), (false, false));
        // The first read of the session, or one after the gap: written at once, nothing kept.
        assert_eq!(reply_step(true, None), (true, false));
        assert_eq!(reply_step(true, Some(REPLY_MIN_GAP)), (true, false));
        assert_eq!(reply_step(true, Some(Duration::from_secs(5))), (true, false));
        // A read inside the gap: not written, but kept (never dropped) ...
        assert_eq!(reply_step(true, Some(Duration::from_millis(100))), (false, true));
        assert_eq!(reply_step(true, Some(Duration::ZERO)), (false, true));
        // ... and answered on the first frame once the gap has passed.
        let mut due = true;
        let mut writes = 0;
        for ms in [0u64, 16, 33, 50, 100, 200, 249, 250, 266] {
            let (write, keep) = reply_step(due, Some(Duration::from_millis(ms)));
            if write {
                writes += 1;
                assert_eq!(ms, 250, "answered exactly when the gap ends");
            }
            due = keep;
        }
        assert_eq!(writes, 1);
        assert!(!due);
    }

    #[test]
    fn a_list_off_its_senders_cadence_is_told_apart_per_sender() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut times = Vec::new();
        // A sender's first list: no gap.
        assert_eq!(read_gap(&mut times, 0xa0, at(0)), None);
        // Its 5 s timer: on cadence.
        let routine = read_gap(&mut times, 0xa0, at(5030)).unwrap();
        assert!(routine >= OFF_CADENCE, "a routine list");
        // A second sender in between does not make the first one's next list look early.
        assert_eq!(read_gap(&mut times, 0xb0, at(6000)), None);
        assert_eq!(read_gap(&mut times, 0xb0, at(7000)), Some(Duration::from_millis(1000)));
        // The first sender's sync_now (a horse summon) 1.2 s after its routine list: off cadence.
        let early = read_gap(&mut times, 0xa0, at(6230)).unwrap();
        assert_eq!(early, Duration::from_millis(1200));
        assert!(early < OFF_CADENCE);
        // The table stays small: a new sender over the limit replaces the one heard from longest ago.
        for i in 0..READ_SENDERS as u64 {
            read_gap(&mut times, 0x100 + i as usize, at(8000 + i));
        }
        assert_eq!(times.len(), READ_SENDERS);
        assert_eq!(read_gap(&mut times, 0xa0, at(20_000)), None, "the oldest sender was dropped");
    }

    #[test]
    fn every_off_cadence_reply_is_logged_after_the_first_ten() {
        // The first ten of a session, whatever they answer.
        assert!(reply_logged(1, None) && reply_logged(REPLY_FIRST_LINES, None));
        // After that, routine replies (every 5 s per sender) only in the count line ...
        assert!(!reply_logged(REPLY_FIRST_LINES + 1, None));
        assert!(!reply_logged(500, None));
        // ... and every reply to an off-cadence list (a whistle's) still gets its line.
        assert!(reply_logged(REPLY_FIRST_LINES + 1, Some(1200)));
        assert!(reply_logged(500, Some(0)));
        // A 30-minute session of routine lists from one sender stays under the cap with room for the proof's lines.
        let routine_lines = (1..=360).filter(|n| reply_logged(*n, None)).count() as u32;
        assert!(routine_lines + 100 < REPLY_LINES);
    }

    #[test]
    fn the_load_starts_when_the_world_step_ends() {
        // Start (nothing seen), a load's steps 0..=16, the world (17), the next load's 18, 19 and 0.
        let steps: Vec<u32> = std::iter::once(u32::MAX).chain(0..=16).chain([17, 18, 19, 0]).collect();
        let read: Vec<bool> = steps.iter().map(|s| in_load_at(*s)).collect();
        let mut want = vec![false];
        want.extend([true; 17]);
        want.extend([false, true, true, true]);
        assert_eq!(read, want);
        // The word is sent once per load: on leaving 17 only.
        let leaves: Vec<bool> = steps.windows(2).map(|w| leaves_world_step(w[0], w[1])).collect();
        assert_eq!(leaves.iter().filter(|l| **l).count(), 1);
        assert!(leaves_world_step(17, 18));
        assert!(!leaves_world_step(17, 17) && !leaves_world_step(16, 17) && !leaves_world_step(18, 19));
        assert!(!leaves_world_step(u32::MAX, 0));
    }

    #[test]
    fn the_load_word_goes_out_only_with_its_end_word() {
        // In a session, show_players on: the start word goes out as the load starts.
        assert!(load_word_due(17, 18, true, true));
        // show_players off: no "finished loading" word will follow, so no start word either.
        assert!(!load_word_due(17, 18, true, false));
        // Out of a session, or not the start of a load: never.
        assert!(!load_word_due(17, 18, false, true));
        assert!(!load_word_due(18, 19, true, true) && !load_word_due(16, 17, true, true));
    }
}
