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
//!   its own 128 on it hands her over, in any state (she stands in state 2 or 3). HIDE, 12 s without a SHOW, the
//!   sender gone or the session over: the game's own 129 from her script's update; a hide not finished within
//!   [`rules::HIDE_WAIT`] (this player out of her controller's range) is let go and kept as a leftover. A load: the
//!   instance's destructor deletes her. instant_leave's in-place switch: [`remove_before_switch`] (the mirror or the
//!   leftover). No character pointer is kept: the sender's character is looked up by Steam id inside the placement
//!   call.
//! - The host relays a guest's SHOW / HIDE to the other guests (each message once).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState, PlayerIns, WorldChrMan};
use fromsoftware_shared::Subclass;
use ilhook::x64::{CallbackOption, HookFlags, Registers, hook_closure_jmp_back};
use unseamless_core::melina_mirror::{self as rules, Arm, Create, Hide, Own128, Ready, RemoveStep, Show, Teardown};

use crate::talk_sync::{CTRL_SPAWN_ASKED, CTRL_SPAWNED, CTRL_STATE, MELINA_DISMISS_OFFSET, MELINA_SPAWN_OFFSET, TI_CONTROLLER};

/// `Progress` kind: Melina stands at this player's grace (`id` = sequence, `who` = [`Show::encode`]).
pub const KIND_MELINA_SHOW: u8 = 52;
/// `Progress` kind: she went (`id` = sequence, `who` = [`Hide::encode`]).
pub const KIND_MELINA_HIDE: u8 = 53;

/// The placement `0x140E9F740(controller, &position, &orientation)`: its first 14 bytes are whole instructions with no
/// relative operand (the hook moves them); the guard covers the next instruction too.
const MELINA_PLACE_OFFSET: usize = 0x1_40e9_f740 - 0x1_4000_0000;
const MELINA_PLACE_PROLOGUE: [u8; 21] =
    [0x48, 0x8B, 0xC4, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8D, 0xA8, 0x88, 0xFE, 0xFF, 0xFF];
/// The ChrIns getters Create calls on the main player (`(chr, out16) -> out16`): position and orientation.
const CHR_POS_GETTER_OFFSET: usize = 0x1_403f_0e20 - 0x1_4000_0000;
const CHR_POS_GETTER_PROLOGUE: [u8; 13] = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0x49, 0x58, 0x48, 0x8B, 0xDA];
const CHR_ROT_GETTER_OFFSET: usize = 0x1_403e_eb80 - 0x1_4000_0000;
const CHR_ROT_GETTER_PROLOGUE: [u8; 13] = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0x49, 0x58, 0x48, 0x8B, 0xDA];
/// The controller's Remove step `0x140EA07B0(controller)`.
const TALK_CHR_REMOVE_OFFSET: usize = 0x1_40ea_07b0 - 0x1_4000_0000;
const TALK_CHR_REMOVE_PROLOGUE: [u8; 17] =
    [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x83, 0xB9, 0xA8, 0x00, 0x00, 0x00, 0x00, 0x48, 0x8B, 0xD9];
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
/// Something for the update hook to do (a sent Melina, a pending SHOW, a mirror): the fast path of every update.
static BUSY: AtomicBool = AtomicBool::new(false);
/// The mirrored controller while it is armed (the placement acts only for it) and while the mirror stands (129 skip).
static ARMED_CTRL: AtomicUsize = AtomicUsize::new(0);
static MIRROR_CTRL: AtomicUsize = AtomicUsize::new(0);
/// The mirrored Melina's own talk instance (her ESD 3000 script's), once seen: env 56 on it is refused.
static HER_TI: AtomicUsize = AtomicUsize::new(0);
/// Her talk script is listen-only (a mirror created here).
static LISTEN_ONLY: AtomicBool = AtomicBool::new(false);
/// The grace talk instance that has Melina now (sent or mirrored), for the talk start probe's line.
static GRACE_TI: AtomicUsize = AtomicUsize::new(0);
/// Set around this module's own calls of commands 128 and 129 (their hooks leave them alone).
static OWN_CALL: AtomicBool = AtomicBool::new(false);
/// The sender of the armed mirror (its Steam id, wire only) and its name and spot, for the placement.
static SENDER_STEAM: AtomicU64 = AtomicU64::new(0);
static PLACE_INFO: Mutex<Option<(String, [f32; 3])>> = Mutex::new(None);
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
}

struct Pending {
    show: Show,
    first: Instant,
    last_beat: Instant,
    /// The not-shown reasons already logged for this sequence.
    logged: Vec<&'static str>,
    /// A talk script with its key updated here (its arm was decided at least once).
    seen: bool,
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

#[derive(Default)]
struct St {
    seq: u32,
    load: u32,
    sent: Option<Sent>,
    pending: Vec<Pending>,
    mirror: Option<Mirror>,
    leftover: Option<Leftover>,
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
    // SAFETY: reads of the mapped image's .text at charted function entries.
    (0..expected.len()).all(|i| unsafe { ((site + i) as *const u8).read_volatile() } == expected[i])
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
    if crate::solo_rules::melina_mirror_off_at_start() {
        log::info!("melina_mirror: the placement not hooked (live switch melina_mirror is off in the switch file at start)");
        return;
    }
    GETTERS_OK.store(
        code_reads(base + CHR_POS_GETTER_OFFSET, &CHR_POS_GETTER_PROLOGUE) && code_reads(base + CHR_ROT_GETTER_OFFSET, &CHR_ROT_GETTER_PROLOGUE),
        Ordering::Relaxed,
    );
    let site = base + MELINA_PLACE_OFFSET;
    if !GETTERS_OK.load(Ordering::Relaxed) || !code_reads(site, &MELINA_PLACE_PROLOGUE) {
        log::warn!("melina_mirror: the placement or the character getters differ; a mirrored Melina stands beside this player");
        return;
    }
    // SAFETY: a byte-checked function entry whose 14 moved bytes are whole instructions with no relative operand; the
    // body acts only for the armed controller and writes the two 16-byte locals its single caller passes.
    let hook = unsafe {
        hook_closure_jmp_back(
            site,
            |regs: *mut Registers| {
                let _ = catch_unwind(AssertUnwindSafe(|| on_place(regs)));
            },
            CallbackOption::None,
            HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            PLACE_HOOKED.store(true, Ordering::Relaxed);
            log::info!("melina_mirror: the grace talk character's placement hooked at {site:#x}");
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

/// The placement's entry: for the armed controller, the position and orientation of the sender's character as drawn
/// here go into the caller's two locals (the game's own getters, as Create called them on the main player).
fn on_place(regs: *mut Registers) {
    // SAFETY: ilhook's saved registers of this call (read only).
    let r = unsafe { &*regs };
    let ctrl = r.rcx as usize;
    if ctrl < 0x10000 || ARMED_CTRL.load(Ordering::Relaxed) != ctrl || !crate::solo_rules::live_melina_mirror() {
        return;
    }
    let (pos, rot) = (r.rdx as usize, r.r8 as usize);
    let base = BASE.load(Ordering::Relaxed);
    if pos < 0x10000 || rot < 0x10000 || base == 0 {
        return;
    }
    let (who, spot) = PLACE_INFO.try_lock().ok().and_then(|p| p.clone()).unwrap_or_else(|| ("the other player".to_string(), [0.0; 3]));
    let Some(chr) = sender_chr(SENDER_STEAM.load(Ordering::Relaxed)) else {
        if crate::door_watch::take_line(&PLACE_LINES, PLACE_LINE_MAX, "melina_mirror: placement lines") {
            log::info!("melina_mirror: sender not drawn: left at this player");
        }
        return;
    };
    type Getter = extern "win64" fn(usize, usize) -> usize;
    // SAFETY: the byte-checked ChrIns getters (`(chr, out16) -> out16`) on a fully loaded PlayerIns of this game's
    // player set, writing the caller's own 16-byte locals (Create filled them with the same getters).
    let at = unsafe {
        std::mem::transmute::<usize, Getter>(base + CHR_POS_GETTER_OFFSET)(chr, pos);
        std::mem::transmute::<usize, Getter>(base + CHR_ROT_GETTER_OFFSET)(chr, rot);
        (pos as *const [f32; 4]).read_volatile()
    };
    let d = ((at[0] - spot[0]).powi(2) + (at[1] - spot[1]).powi(2) + (at[2] - spot[2]).powi(2)).sqrt();
    if crate::door_watch::take_line(&PLACE_LINES, PLACE_LINE_MAX, "melina_mirror: placement lines") {
        log::info!(
            "melina_mirror: placement moved to {who} as drawn here ({:.1},{:.1},{:.1}); {d:.1} m from the sender's spot",
            at[0], at[1], at[2]
        );
    }
}

fn busy_now(st: &St) {
    BUSY.store(st.sent.is_some() || !st.pending.is_empty() || st.mirror.is_some() || st.leftover.is_some(), Ordering::Relaxed);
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
    if (key.0, key.1) == (rules::MELINA_TALK_ESD, rules::MELINA_TALK_BLOCK)
        && let Some(m) = st.mirror.as_mut()
        && m.created.is_some()
        && m.her_script.is_none()
    {
        m.her_script = Some(m.frames);
        HER_TI.store(ti, Ordering::Relaxed);
        LISTEN_ONLY.store(true, Ordering::Relaxed);
    }
    if st.mirror.as_ref().is_some_and(|m| m.ti == ti && m.load == load) {
        mirror_update(st, peek::<usize>(ti + TI_CONTROLLER), now);
    } else if st.mirror.is_none() && st.pending.iter().any(|p| (p.show.esd, p.show.block) == key) {
        arm_update(st, ti, peek::<usize>(ti + TI_CONTROLLER), key, load, now);
    }
    busy_now(st);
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
    }
}

fn sender_update(st: &mut St, ti: usize, load: u32, now: Instant) {
    let Some(s) = st.sent.as_mut() else { return };
    if s.ti != ti || s.load != load {
        return;
    }
    let ctrl = peek::<usize>(ti + TI_CONTROLLER);
    s.last_update = now;
    s.frames += 1;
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

/// The sender tells the others she went, and forgets her.
fn send_hide(st: &mut St, anim: i32, seconds: f32, why: &str) {
    let Some(s) = st.sent.take() else { return };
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
        match rules::create_check(now.saturating_duration_since(m.armed_at), spawned != 0) {
            Create::Created => {
                m.created = Some((m.frames, now));
                ARMED_CTRL.store(0, Ordering::Relaxed);
            }
            Create::Unarm => {
                if state == 0 && asked != 0 {
                    // SAFETY: the controller's own spawn request byte (command 128 sets it), on the thread updating it.
                    unsafe { ((ctrl + CTRL_SPAWN_ASKED) as *mut u8).write_volatile(0) };
                }
                line(&format!("melina_mirror: not created within 2 s: state {state} - unarmed"));
                forget_mirror(st);
                return;
            }
            Create::Wait => {}
        }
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
                *info = Some((show.name.clone(), show.pos));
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
            st.pending.remove(i);
            st.done.push((show.origin, show.seq));
            if !taken {
                ARMED_CTRL.store(0, Ordering::Relaxed);
                line(&format!("melina_mirror: {} has Melina (ESD {} block {:#x}) - not shown: controller busy {state}", show.name, show.esd, show.block));
                return;
            }
            line(&format!(
                "melina_mirror: {} has Melina (ESD {} block {:#x}) - armed this game's controller (state None)",
                show.name, show.esd, show.block
            ));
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
    if step == Own128::HandOver {
        line(&format!("melina_mirror: own 128 while mirrored (state {state}) - handed over"));
        forget_mirror(st);
    }
    if lobby().is_none() {
        st.sent = None;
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
    };
    crate::progress::report(KIND_MELINA_SHOW, show.seq, show.encode());
    let shown: Vec<String> = args.iter().enumerate().map(|(i, a)| if i >= 6 { format!("{:.3}", f32::from_bits(*a)) } else { (*a as i32).to_string() }).collect();
    line(&format!(
        "melina_mirror: Melina shown here by talk script {script:#x} (ESD {} block {:#x}) args [{}] - told the other players",
        key.0,
        key.1,
        shown.join(", ")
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
        st.sent = None;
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
        } else if rules::heartbeat_due(s.created, s.last_sent, now) {
            s.last_sent = now;
            crate::progress::report(KIND_MELINA_SHOW, s.show.seq, s.show.encode());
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
            return;
        }
        st.pending.retain(|p| p.show.origin != origin);
        if st.pending.len() < 8 {
            st.pending.push(Pending { show, first: now, last_beat: now, logged: Vec::new(), seen: false });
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

/// Before an in-place switch (instant_leave, in-world, on the game thread): the mirror's (or a let-go mirror's)
/// character goes through the controller's own Remove step, only when its talk script updated in the last 0.5 s of this
/// load; an armed controller that has not created her yet has its spawn request taken back instead.
pub(crate) fn remove_before_switch() {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Ok(mut guard) = ST.lock() else { return };
        let Some(st) = guard.as_mut() else { return };
        // The mirror, else a let-go one whose character may still stand.
        let found = st.mirror.as_ref().map(|m| (m.ctrl, m.ti, m.load, m.last_update)).or(st.leftover.as_ref().map(|l| (l.ctrl, l.ti, l.load, l.last_update)));
        let Some((ctrl, ti, load, last_update)) = found else { return };
        let decision = rules::teardown(true, load == crate::world_load::seq(), last_update.elapsed());
        forget_mirror(st);
        st.leftover = None;
        busy_now(st);
        drop(guard);
        let base = BASE.load(Ordering::Relaxed);
        match decision {
            Teardown::Remove
                if base != 0
                    && code_reads(base + TALK_CHR_REMOVE_OFFSET, &TALK_CHR_REMOVE_PROLOGUE)
                    && peek::<usize>(ti + TI_CONTROLLER) == ctrl =>
            {
                let (state, spawned, asked) = (peek::<u32>(ctrl + CTRL_STATE), peek::<usize>(ctrl + CTRL_SPAWNED), peek::<u8>(ctrl + CTRL_SPAWN_ASKED));
                match rules::remove_step(state, spawned != 0, asked != 0) {
                    RemoveStep::Remove => {
                        // SAFETY: the controller's own byte-checked Remove step `(controller)`, on the game thread, on
                        // the controller of a talk script that updated within the last 0.5 s of this load (alive until a
                        // load).
                        unsafe { std::mem::transmute::<usize, extern "win64" fn(usize)>(base + TALK_CHR_REMOVE_OFFSET)(ctrl) };
                        line("melina_mirror: removed before the in-place switch");
                    }
                    RemoveStep::TakeBack => {
                        // SAFETY: the same live controller's own spawn request byte (command 128 sets it; the Remove
                        // step never clears it): armed, not created, taken back so it never creates her later.
                        unsafe { ((ctrl + CTRL_SPAWN_ASKED) as *mut u8).write_volatile(0) };
                        line("melina_mirror: spawn request taken back before the in-place switch (armed, not created)");
                    }
                    RemoveStep::Nothing => line("melina_mirror: nothing to remove before the in-place switch"),
                }
            }
            Teardown::Nothing => {}
            _ => line("melina_mirror: not touched (stale)"),
        }
    }));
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

    /// The placement's guard covers the 14 bytes the hook moves; the two getters are the same shape.
    #[test]
    fn the_guards_cover_what_the_hooks_move() {
        assert!(MELINA_PLACE_PROLOGUE.len() >= 14);
        assert_eq!(CHR_POS_GETTER_PROLOGUE, CHR_ROT_GETTER_PROLOGUE);
        assert_eq!(TALK_CHR_REMOVE_PROLOGUE.len(), 17);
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
