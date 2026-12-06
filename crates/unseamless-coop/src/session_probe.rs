//! Rung-3 RE prep: instrumentation for the **session create/join initiation** — the one networking
//! gap the SDK doesn't chart (see [`docs/COOP-CONNECTION.md`](../../../docs/COOP-CONNECTION.md) >
//! "What the SDK gives us vs. the RE gap" and [`docs/SDK-COVERAGE.md`](../../../docs/SDK-COVERAGE.md)).
//! The SDK gives us the FSM *state* (`CSSessionManager.{lobby_state, protocol_state}`), the roster,
//! and the transport vtable — but **not** the internal functions that drive
//! `lobby_state None -> TryToCreateSession -> Host` (host) and `None -> TryToJoinSession -> Client`
//! (joiner). Static RE has since charted those entries
//! ([`docs/SESSION-RE-FINDINGS.md`](../../../docs/SESSION-RE-FINDINGS.md)); this module instruments
//! them, so the two-player rig run confirms them live cheaply.
//!
//! It ships **gated** (`[debug.probes] session_probe`, off by default) and splits into two surfaces,
//! both emitting the unique, greppable `session-probe:` prefix so a *batched* rig run (several lanes,
//! one game launch) can `grep session-probe:` and read exactly the create/join story out of the log:
//!
//! 1. **FSM rising-edge logger** ([`SessionFsmProbe`], a frame task) — logs every lobby/protocol
//!    transition with its frame number, plus the live `CSSessionManager` base address once. This half
//!    is **fully exercised solo**: without a peer it just sits at `lobby=None`, but the transition-
//!    detection machinery runs and is correct, ready for the two-player run. Reads through the shared
//!    [`crate::session::read`] (the same path the observer + diag report use) so the probe sees the
//!    session identically and there's one session-read path, not a parallel one to drift.
//! 2. **Create/join entry hooks** ([`install_hooks`]) — a `jmp-back` hook at each charted initiation
//!    entry (the create/join *wrappers*, statically charted 2026-06-27) logs the call and its argument
//!    registers (the candidate `this` pointer + peer SteamID), correlated by frame/timestamp to the
//!    FSM transition the call triggers. Resolved by **fixed offset** from the live exe base like the
//!    gate tracers + [`SessionCreateDriver`] below (no static AOB is derivable — the exe's on-disk
//!    `.text` is Arxan/Steam-encrypted), with a prologue-bytes guard so a drifted offset after a game
//!    update fails safe (warn, no hook) instead of patching the wrong bytes. What remains rig-gated is
//!    only the live *confirm*: watch a real host/join fire these hooks on the two-player run (the
//!    create leg is solo-confirmable — `drive_create` calls the very function the create hook sits on).
//!
//! The hand-off recipe (which two functions, why they're the create/join initiation, what the
//! `session-probe:` lines mean) is [`docs/SESSION-RE-RUNBOOK.md`](../../../docs/SESSION-RE-RUNBOOK.md).
//!
//! ## Game version
//! Every address in this file is for ELDEN RING **2.7.2.0** (image base `0x140000000`). They were
//! charted on 2.6.2.0 and carried over by `scripts/port/` (method, evidence and the full table:
//! [`docs/PORT-2.7.2.0.md`](../../../docs/PORT-2.7.2.0.md)); the design docs still quote the 2.6.2.0
//! values. Short names such as `d560`, `fcdd0` or `84a0` (hook labels, `PHASE_FCDD0_OFFSET`) are the
//! docs' nicknames for those functions, taken from their 2.6.2.0 addresses: names, not addresses.
//! After a game update, run `node scripts/port/check-source.cjs <eldenring.exe>` before trusting a
//! build: it re-checks every byte guard, pattern and address constant against the executable.
//!
//! ## Clean-room
//! Everything here is grounded in the public SDK (the charted FSM enums/fields) or in our own
//! observations; no upstream ERSC code or decompiler output is transcribed (AGENTS.md > Clean-room).
//!
//! ## Lifetime & safety
//! The entry hooks (when live) follow the same invariants as [`crate::saves`]: installed once on the
//! init thread, `mem::forget`-ten (resident for the process lifetime — never unhook a live code
//! path). Observer callbacks are read-only. The explicitly mutating exceptions are the leg-B tracer's
//! slot-array fabrication and the worker-thread peer registrar, both off by default and guarded against
//! the charted object layouts. The registrar runs only at the live manager's own worker entry so vector
//! mutation stays inside its native ownership boundary.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, CSTaskGroupIndex, GameDataMan, LobbyState, ProtocolState};
use ilhook::x64::{CallbackOption, HookFlags, Registers, hook_closure_jmp_back};
use unseamless_core::config::{AutoSession, Config};
use unseamless_core::util::{FrameThrottle, Latch};
use windows::Win32::System::LibraryLoader::GetModuleHandleA;
use windows::core::PCSTR;

use crate::feature::{Feature, Tick};

// ---------------------------------------------------------------------------------------------------
// Create/join initiation entries — CHARTED (static pass 2026-06-27) and wired. Both chains landed
// bottom-up from the `lobby_state` write (docs/SESSION-RE-FINDINGS.md > "Session create/join
// initiation — STATIC chart"):
//   create: driver 0x140a247b0 → wrapper 0x140cb0210 → inner 0x140cb4da0 (store `[this+0xc]=1` @ 0x140cb4ebe)
//   join:   driver 0x1406fbb50 → wrapper 0x140cb1470 → inner 0x140cb52a0 (store `[this+0xc]=4` @ 0x140cb5420)
// What remains rig-gated is only the live *confirm* (a real host/join firing these hooks on the
// two-player run) — the hooks below are that instrument.
//
// Wrapper vs. inner: we hook the WRAPPERS, not the inners, per the findings doc ("hooking the
// wrapper is preferable … and is the right altitude to observe the call + args anyway"). The wrapper
// is the outermost *initiation* entry on each chain — the drivers above it are flow plumbing that
// load `this=[G]` out of a request object — and it owns the failure path: it forwards its registers
// to the inner untouched (so the hook reads the same args the inner gets) and on an inner `false`
// sets `lobby_state = FailedToCreateSession/FailedToJoinSession`, so one hook at this altitude sees
// every initiation attempt, synchronously-rejected ones included. Mechanically it's also the safer
// site: both wrappers open with the clean relocatable prologue `88 54 24 10 / 57 / 48 83 ec ..`
// (plenty of position-independent bytes for ilhook's 14-byte jmp-back), where the inners open a
// large 0x3c0 stack frame.
//
// Resolution is by FIXED OFFSET from the live GetModuleHandle(NULL) base, exactly like the gate
// tracers + SessionCreateDriver below. (Correction 2026-07-05: a static AOB IS derivable for these
// sites — the on-disk bytes at all the session-lifecycle entries are plain, not Arxan-encrypted,
// and extending the shared `88 54 24 10 57 48 83 ec ..` prologue through the `mov qword [rsp+..],-2`
// + first spill makes each wrapper unique in the whole exe; proven by the upstream fromsoftware-rs
// mapper-profile patterns we contributed, which binary-mapper resolves to exactly these offsets.
// We keep fixed offsets + prologue guards here anyway: equally drift-safe and already wired.)
// The guard verifies the entry's charted prologue bytes before patching — after a game update the
// check fails safe (warn + no hook), never hooks
// garbage. Re-derive the offsets per docs/SESSION-RE-FINDINGS.md > "Re-derivation recipe" (scan the
// CSSessionManager method block 0x140cafd50..0x140cb5e30 for the `mov [reg+0xc], imm` setter family;
// the →1/→4 functions are the inners, their sole callers the wrappers).
// ---------------------------------------------------------------------------------------------------

/// Join-initiation entry: the join **wrapper** (`0x140cb1470`), offset from the exe preferred base
/// (`0x140000000`). Signature `join(this /*rcx*/, u8 flag /*dl*/, HostBlob* blob /*r8*/, u32 arg4
/// /*r9d*/, stack arg5)` — the peer/host identity (SteamID64) rides inside the `{begin,end}` blob
/// `r8` points at; the hook logs the pointer value only, never derefs (read-only contract). The
/// create entry needs no twin const: it's the same wrapper the drive probe calls,
/// [`CREATE_WRAPPER_OFFSET`].
const JOIN_WRAPPER_OFFSET: usize = 0x140c_b1470 - 0x1_4000_0000;

/// Charted entry bytes of the create wrapper (`88 54 24 10` = `mov [rsp+0x10], dl` spilling the
/// `flag` arg; `57` = `push rdi`; `48 83 EC 30` = `sub rsp, 0x30`), verified at the resolved address
/// before hooking as the anti-drift guard — the same role `expect` plays in
/// [`crate::patch::resolve_landmark`], but multi-byte: the lead `0x88` alone is one of the most
/// common x64 opcode bytes, so a single byte would wave a drifted offset through. Nine bytes reach
/// the `sub rsp` immediate, which also differs between the two wrappers (`0x30` vs `0x40`), so each
/// guard pins its own wrapper, not just "some wrapper-shaped prologue". Source:
/// docs/SESSION-RE-FINDINGS.md > "Landmark hints for `session_probe.rs`".
const CREATE_WRAPPER_PROLOGUE: [u8; 9] = [0x88, 0x54, 0x24, 0x10, 0x57, 0x48, 0x83, 0xEC, 0x30];
/// The join wrapper's charted entry bytes — same shape as [`CREATE_WRAPPER_PROLOGUE`] but with a
/// `sub rsp, 0x40` frame.
const JOIN_WRAPPER_PROLOGUE: [u8; 9] = [0x88, 0x54, 0x24, 0x10, 0x57, 0x48, 0x83, 0xEC, 0x40];

// ---------------------------------------------------------------------------------------------------
// 2026-12-04: repeatable sessions (docs/plans/2026-12-04/01-session-reopen-and-items.md; the static
// findings are in docs/PORT-2.7.2.0.md). Until now one game process made one create (host) or one
// join (guest). Under the live switch `session_repeat` the two drivers below make another once the
// old session is fully gone, the host withdraws what it published when its session ends, and a hook
// is never placed twice on one entry. What is shared by both drivers lives here: the manager's state
// read whole ([`SessionSnapshot`]), "is the old session gone" ([`session_gone`]), the container's
// state ([`container_state`]), the game's own reset after a failed attempt, and the hand-offs to the
// rest of the mod, which are statics because the drivers are owned by the feature list.
// `G` = CSSessionManager, `C` = the network container `[G+0x60]`, `NS` = the session registry `C+0x710`.
// ---------------------------------------------------------------------------------------------------

/// CSSessionManager's lobby state as the game stores it (`G+0x0C`); the SDK's `LobbyState` has the same
/// values (see the test `the_lobby_numbers_are_the_sdks`).
pub(crate) const LOBBY_NONE: u32 = 0;
pub(crate) const LOBBY_TRY_CREATE: u32 = 1;
pub(crate) const LOBBY_FAILED_CREATE: u32 = 2;
pub(crate) const LOBBY_HOST: u32 = 3;
pub(crate) const LOBBY_TRY_JOIN: u32 = 4;
pub(crate) const LOBBY_FAILED_JOIN: u32 = 5;
pub(crate) const LOBBY_CLIENT: u32 = 6;
pub(crate) const LOBBY_ON_LEAVE: u32 = 7;

/// The session manager's reset `0x140CB69B0(G, flag)`: lobby state 0, the registry closed by handle,
/// `G+8 = 0`. The game's update task calls it itself with flag 1 after a create poll or a join poll
/// that failed, and with flag 0 after a finished leave (static analysis of 2.7.2.0). Only a wrapper's
/// own false return leaves lobby state 2 / 5 behind with nothing to bring it back to 0; then the mod
/// calls it the same way ([`reset_failed_attempt`]).
const SESSION_RESET_OFFSET: usize = 0x1_40cb_69b0 - 0x1_4000_0000;
/// Its entry bytes, read off the 2.7.2.0 executable with `scripts/port/peek.cjs`: a push, the stack frame,
/// the manager kept in a register, one register saved.
const SESSION_RESET_PROLOGUE: [u8; 14] =
    [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0xD9, 0x48, 0x89, 0x6C, 0x24, 0x30];
/// The vtable the holder constructor `0x1423FB130` installs (`[C+0x708]` points at such a holder: vtable,
/// a reference count at `+8`, the wrapped connection at `+0x10`).
const SOCKET_HOLDER_VTABLE_OFFSET: usize = 0x1_431f_e7e0 - 0x1_4000_0000;
/// A byte per protocol state, and a pointer whose `[+8]+0x8A` bit 0 is an event flag: two of the four
/// readings that defer the game's own protocol reset after a session (logged only, see the join driver).
const PROTOCOL_RESET_TABLE_OFFSET: usize = 0x1_42b9_e870 - 0x1_4000_0000;
const PROTOCOL_RESET_EVENT_OFFSET: usize = 0x1_43d6_eed8 - 0x1_4000_0000;

/// The game image's base and size (`SizeOfImage` of its header), stored by [`boot_check`].
static IMAGE: AtomicUsize = AtomicUsize::new(0);
static IMAGE_SIZE: AtomicUsize = AtomicUsize::new(0);
/// Whether the create wrapper, the join wrapper and the reset read as charted at boot, before any hook
/// was placed on them (false until [`boot_check`]). A driver never calls an entry that did not.
static CREATE_OK: AtomicBool = AtomicBool::new(false);
static JOIN_OK: AtomicBool = AtomicBool::new(false);
static RESET_OK: AtomicBool = AtomicBool::new(false);
/// Every address [`place_jmp_back_hook`] placed a hook on.
static HOOKED: Mutex<Vec<usize>> = Mutex::new(Vec::new());
/// The holder [`land_socket_holder`] wrote to `[C+0x708]` (0 = none landed by the mod).
static HOLDER_LANDED: AtomicUsize = AtomicUsize::new(0);
/// The mod itself asked the game to leave the session (a session that then ends did not end "by itself").
static LEFT_BY_MOD: AtomicBool = AtomicBool::new(false);
/// The host opened its world again: the create driver's failure counters start over.
static HOST_REOPENED: AtomicBool = AtomicBool::new(false);
static HAS_CREATE_DRIVER: AtomicBool = AtomicBool::new(false);
static HAS_JOIN_DRIVER: AtomicBool = AtomicBool::new(false);
/// The drivers' states for the rest of the mod ([`CreateState`], [`JoinState`] as their `u8`).
static CREATE_STATE: AtomicU8 = AtomicU8::new(CreateState::NotHost as u8);
static JOIN_STATE: AtomicU8 = AtomicU8::new(JoinState::Idle as u8);
/// The one join request (see [`request_join`]).
static JOIN_INTENT: Mutex<JoinIntent> =
    Mutex::new(JoinIntent { serial: 0, generation: 0, cancelled: false, taken: true });
/// This game was a session's Client at least once.
static EVER_CLIENT: AtomicBool = AtomicBool::new(false);
/// No further join is made in this process (a reading says the game would not survive one).
static JOINS_BLOCKED: AtomicBool = AtomicBool::new(false);
/// This game has been back in its own, quiet world for 60 frames in a row.
static HOME_SETTLED: AtomicBool = AtomicBool::new(false);
/// How many sessions this process joined as Client.
static CLIENT_SESSIONS: AtomicU32 = AtomicU32::new(0);

/// Live switch `session_repeat`.
fn session_repeat() -> bool {
    crate::solo_rules::live(crate::solo_rules::Live::SessionRepeat)
}

/// What the host's create driver is doing, for `session_flow`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(crate) enum CreateState {
    /// No create driver in this game.
    NotHost = 0,
    /// No session; one is made when the gates allow.
    Waiting = 1,
    /// The create call was made, the game is building the session.
    InFlight = 2,
    Up = 3,
    /// No session is made again in this process (or until the host opens its world again).
    Stopped = 4,
}

/// What the guest's join driver is doing, for `session_flow`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(crate) enum JoinState {
    Idle = 0,
    /// A join was asked for and waits for its gates.
    Wanted = 1,
    /// The join call was made.
    Joining = 2,
    /// The join call was made and the request was cancelled since.
    Leaving = 3,
    InSession = 4,
}

pub(crate) fn has_create_driver() -> bool {
    HAS_CREATE_DRIVER.load(Ordering::Relaxed)
}

pub(crate) fn has_join_driver() -> bool {
    HAS_JOIN_DRIVER.load(Ordering::Relaxed)
}

pub(crate) fn create_state() -> CreateState {
    match CREATE_STATE.load(Ordering::Relaxed) {
        1 => CreateState::Waiting,
        2 => CreateState::InFlight,
        3 => CreateState::Up,
        4 => CreateState::Stopped,
        _ => CreateState::NotHost,
    }
}

/// Without a join driver: Idle.
pub(crate) fn join_state() -> JoinState {
    match JOIN_STATE.load(Ordering::Relaxed) {
        1 => JoinState::Wanted,
        2 => JoinState::Joining,
        3 => JoinState::Leaving,
        4 => JoinState::InSession,
        _ => JoinState::Idle,
    }
}

/// Whether this game is back in its own, settled world (without a join driver: true).
pub(crate) fn home_settled() -> bool {
    !HAS_JOIN_DRIVER.load(Ordering::Relaxed) || HOME_SETTLED.load(Ordering::Relaxed)
}

/// The mod asks the game to leave the session now (`features/session_actions.rs`, right before the call).
pub(crate) fn note_mod_leave() {
    LEFT_BY_MOD.store(true, Ordering::Relaxed);
}

/// The host opened its world again (`session_flow::open_world`).
pub(crate) fn host_reopened() {
    HOST_REOPENED.store(true, Ordering::Relaxed);
}

/// This game's world type (`GameMan+0xBCA`; 0 = its own world, also when it cannot be read).
pub(crate) fn world_type() -> u8 {
    let gm = game_man();
    if gm < 0x10000 { 0 } else { peek::<u8>(gm + 0xbca) }
}

/// GameMan, or 0.
fn game_man() -> usize {
    let image = IMAGE.load(Ordering::Relaxed);
    if image == 0 { 0 } else { peek::<usize>(image + GAME_MAN_OFFSET) }
}

/// The one join request, written by [`request_join`] / [`cancel_join`] and taken by the join driver.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct JoinIntent {
    /// Counts requests (0 = none yet).
    serial: u32,
    /// The side-channel generation the request was made in.
    generation: u64,
    cancelled: bool,
    /// The driver has seen this request.
    taken: bool,
}

/// A join of the host's game session is wanted (game thread; `coop::join` calls it with its new
/// generation). One request object, no latch: a new request replaces the one before and drops a leave
/// still held. Returns the request's number.
pub fn request_join(generation: u64) -> u32 {
    let serial = {
        let mut intent = JOIN_INTENT.lock().unwrap_or_else(|e| e.into_inner());
        intent.serial += 1;
        intent.generation = generation;
        intent.cancelled = false;
        intent.taken = false;
        intent.serial
    };
    crate::features::session_actions::clear_held_leave();
    serial
}

/// The current join request is no longer wanted (a leave).
pub fn cancel_join() {
    let mut intent = JOIN_INTENT.lock().unwrap_or_else(|e| e.into_inner());
    if intent.serial != 0 {
        intent.cancelled = true;
    }
}

/// CSSessionManager's own state, the registry and the socket holder, read once (game thread). Nothing
/// here is read through a session object's pointer.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(crate) struct SessionSnapshot {
    /// The manager (not printed).
    pub g: usize,
    /// `G+0x0C`, `G+0x10`.
    pub lobby: u32,
    pub protocol: u32,
    /// `G+0x08`: the session's handle (0 = none).
    pub handle: u32,
    /// `G+0x24`, `G+0x28`, `G+0x2C`: the create, join and leave requests the update task polls.
    pub create_req: u32,
    pub join_req: u32,
    pub leave_req: u32,
    /// The bytes `G+0x1A`, `+0x1C`, `+0x1D`, `+0x1E`, `+0x20` (the deferred leave), `+0x21`.
    pub f1a: u8,
    pub f1c: u8,
    pub f1d: u8,
    pub f1e: u8,
    pub f20: u8,
    pub f21: u8,
    /// `G+0x1C4` (-1.0 from the constructor; negative again once it ran out).
    pub countdown: f32,
    /// The roster: `([G+0x80] - [G+0x78]) / 0x100`.
    pub players: u32,
    /// The registry: `NS+0x10` ready, `NS+0x18` array, `NS+0x20` capacity, `NS+0x24` count, and whether the
    /// array is the game's inline one (`NS+0x28`).
    pub ready: u32,
    pub base: usize,
    pub cap: u32,
    pub count: u32,
    pub inline: bool,
    /// `[C+0x708]` and, when it is set: its vtable is the holder's, its count (`+8`), what it wraps (`+0x10`).
    pub holder: usize,
    pub holder_vt_ok: bool,
    pub holder_refs: u32,
    pub holder_conn: usize,
    /// `C+0x41` (the establish handler returns at once while it is 1) and `C+0x7C0` (bit 2 = established).
    pub est: u8,
    pub status: u32,
}

/// Read the [`SessionSnapshot`]. `None` without the session manager, without its container, or before
/// [`boot_check`].
pub(crate) fn snapshot() -> Option<SessionSnapshot> {
    let image = IMAGE.load(Ordering::Relaxed);
    if image == 0 {
        return None;
    }
    let g = crate::sdk::with_instance::<CSSessionManager, _>(|s| s as *const CSSessionManager as usize)?;
    let c = peek::<usize>(g + 0x60);
    if c < 0x10000 {
        return None;
    }
    let ns = c + 0x710;
    let (begin, end) = (peek::<usize>(g + 0x78), peek::<usize>(g + 0x80));
    let players = if begin >= 0x10000 && end >= begin { ((end - begin) / 0x100) as u32 } else { 0 };
    let base = peek::<usize>(ns + 0x18);
    let holder = peek::<usize>(c + 0x708);
    let (holder_vt_ok, holder_refs, holder_conn) = if holder >= 0x10000 {
        (peek::<usize>(holder) == image + SOCKET_HOLDER_VTABLE_OFFSET, peek::<u32>(holder + 8), peek::<usize>(holder + 0x10))
    } else {
        (false, 0, 0)
    };
    Some(SessionSnapshot {
        g,
        lobby: peek(g + 0x0c),
        protocol: peek(g + 0x10),
        handle: peek(g + 0x08),
        create_req: peek(g + 0x24),
        join_req: peek(g + 0x28),
        leave_req: peek(g + 0x2c),
        f1a: peek(g + 0x1a),
        f1c: peek(g + 0x1c),
        f1d: peek(g + 0x1d),
        f1e: peek(g + 0x1e),
        f20: peek(g + 0x20),
        f21: peek(g + 0x21),
        countdown: peek(g + 0x1c4),
        players,
        ready: peek(ns + 0x10),
        base,
        cap: peek(ns + 0x20),
        count: peek(ns + 0x24),
        inline: base == ns + 0x28,
        holder,
        holder_vt_ok,
        holder_refs,
        holder_conn,
        est: peek(c + 0x41),
        status: peek(c + 0x7c0),
    })
}

impl std::fmt::Display for SessionSnapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "lobby {} protocol {} G+8 {:#x} req {:#x}/{:#x}/{:#x} flags {}/{}/{}/{}/{}/{} countdown {:.1} players {} | \
             registry ready {} inline {} cap {} count {} | holder {:#x} vt_ok {} refs {} conn {:#x} | +0x41 {} +0x7c0 {:#x}",
            self.lobby,
            self.protocol,
            self.handle,
            self.create_req,
            self.join_req,
            self.leave_req,
            self.f1a,
            self.f1c,
            self.f1d,
            self.f1e,
            self.f20,
            self.f21,
            self.countdown,
            self.players,
            self.ready,
            self.inline,
            self.cap,
            self.count,
            self.holder,
            self.holder_vt_ok,
            self.holder_refs,
            self.holder_conn,
            self.est,
            self.status,
        )
    }
}

/// Whether the old session is fully gone: the one place that decides it. The error names the first field
/// still set. A lobby state of 7 (leaving), 2 or 5 (a failed attempt) never passes.
fn session_gone(s: &SessionSnapshot) -> Result<(), &'static str> {
    if s.lobby != LOBBY_NONE {
        Err("lobby")
    } else if s.protocol != 0 {
        Err("protocol")
    } else if s.handle != 0 {
        Err("G+8")
    } else if s.create_req != 0 {
        Err("create request")
    } else if s.join_req != 0 {
        Err("join request")
    } else if s.leave_req != 0 {
        Err("leave request")
    } else if s.f20 != 0 {
        Err("deferred leave")
    } else if s.players != 0 {
        Err("players")
    } else if s.count != 0 {
        Err("registry count")
    } else {
        Ok(())
    }
}

/// The network container, as far as a new session needs it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ContainerState {
    /// A holder with the right vtable and at least one reference, and the established bit: a new session
    /// can be built from it with no lever.
    Established,
    /// No holder yet (nothing was ever established in this process).
    NotBuilt,
    /// Anything else. A new session's init reads through `[C+0x708]` with no check of its own.
    Broken,
}

fn container_state(s: &SessionSnapshot) -> ContainerState {
    if s.holder == 0 {
        ContainerState::NotBuilt
    } else if s.holder >= 0x10000 && s.holder_vt_ok && s.holder_refs >= 1 && s.status & 0x4 != 0 {
        ContainerState::Established
    } else {
        ContainerState::Broken
    }
}

/// The registry's session whose handle (`+0x3C8`) is the manager's (`G+8`): a SessionSteam by its vtable.
fn session_by_handle(s: &SessionSnapshot) -> Option<usize> {
    let image = IMAGE.load(Ordering::Relaxed);
    if image == 0 || s.ready == 0 || s.count > 16 || s.base < 0x10000 || s.handle == 0 {
        return None;
    }
    (0..s.count as usize).map(|i| peek::<usize>(s.base + i * 8)).find(|&entry| {
        entry >= 0x10000
            && peek::<usize>(entry) == image + SESSION_STEAM_VTABLE_OFFSET
            && peek::<u32>(entry + 0x3c8) == s.handle
    })
}

/// Host: this game's live session (lobby Host, the registry's entry of [`session_by_handle`] in state 2 at
/// `+0x3CC`: 24 host leave requests in the logs read exactly that) and its Steam lobby id.
fn live_host_session(s: &SessionSnapshot) -> Option<(usize, u64)> {
    if s.lobby != LOBBY_HOST {
        return None;
    }
    let session = session_by_handle(s)?;
    if peek::<u32>(session + 0x3cc) != 2 {
        return None;
    }
    let id = peek::<u64>(session + SESSION_LOBBY_ID_FIELD);
    is_lobby_steam_id(id).then_some((session, id))
}

/// Whether a hook may be placed at `addr`, whose first six bytes are `head`. Refused: an address this
/// module already hooked (ilhook 2.3.0 makes the second trampoline of one entry jump to itself: the hooked
/// call then never returns), a relative jump that leaves the game image, and ilhook's own absolute jump
/// (`FF 25 00 00 00 00` and an 8-byte target): both mean another hook already owns the entry. A jump that
/// stays inside the image (`image` = base and size; size 0 = not known, only the first test runs) is the
/// game's own code and is hooked as before.
fn hook_allowed(hooked: &[usize], addr: usize, head: [u8; 6], image: (usize, usize)) -> Result<(), &'static str> {
    if hooked.contains(&addr) {
        return Err("already hooked");
    }
    if image.1 == 0 {
        return Ok(());
    }
    if head[0] == 0xE9 {
        let rel = i32::from_le_bytes([head[1], head[2], head[3], head[4]]) as i64;
        let target = addr as i64 + 5 + rel;
        if target < image.0 as i64 || target >= (image.0 + image.1) as i64 {
            return Err("entry is a jump out of the game");
        }
    }
    if head == [0xFF, 0x25, 0, 0, 0, 0] {
        return Err("entry is a jump out of the game");
    }
    Ok(())
}

/// First thing at install, before any hook of any module is placed on these entries: where the game image
/// is and how large, and whether the entries the mod calls by address read as charted (one warning each
/// when not). The leave entry is checked here too, for the mod's own leave (`stay_connected.rs`).
fn boot_check() {
    let image = match unsafe { GetModuleHandleA(PCSTR::null()) } {
        Ok(h) => h.0 as usize,
        Err(e) => {
            log::error!("session-probe: boot check — GetModuleHandle(NULL) failed: {e}; no create, join or leave is driven");
            return;
        }
    };
    IMAGE.store(image, Ordering::Relaxed);
    // SizeOfImage: the optional header's field at +0x38, behind the 0x18 bytes of signature and file header.
    let pe = peek::<u32>(image + 0x3c) as usize;
    IMAGE_SIZE.store(peek::<u32>(image + pe + 0x50) as usize, Ordering::Relaxed);
    CREATE_OK.store(prologue_ok("create wrapper", image + CREATE_WRAPPER_OFFSET, &CREATE_WRAPPER_PROLOGUE), Ordering::Relaxed);
    JOIN_OK.store(prologue_ok("join wrapper", image + JOIN_WRAPPER_OFFSET, &JOIN_WRAPPER_PROLOGUE), Ordering::Relaxed);
    RESET_OK.store(prologue_ok("session reset", image + SESSION_RESET_OFFSET, &SESSION_RESET_PROLOGUE), Ordering::Relaxed);
    crate::stay_connected::check_leave_entry(image);
}

/// After a create or join whose wrapper itself returned false (lobby state 2 / 5, which nothing in the game
/// moves back to 0): call the game's own reset the way its update task does after a failed poll, once, and
/// only when nothing of a session is left (no handle, no request, no player). Returns whether the lobby state
/// reads 0 afterwards; in every other case nothing is called and the answer is whether it reads 0 now.
/// Game thread.
fn reset_failed_attempt(g: usize) -> bool {
    let before = peek::<u32>(g + 0x0c);
    if !session_repeat() || !RESET_OK.load(Ordering::Relaxed) || !(before == LOBBY_FAILED_CREATE || before == LOBBY_FAILED_JOIN) {
        return before == LOBBY_NONE;
    }
    let Some(s) = snapshot() else { return false };
    if s.g != g || s.handle != 0 || s.create_req != 0 || s.join_req != 0 || s.leave_req != 0 || s.players != 0 {
        return false;
    }
    let reset = IMAGE.load(Ordering::Relaxed) + SESSION_RESET_OFFSET;
    // SAFETY: the reset's entry was byte-checked at boot (`RESET_OK`); it takes the live manager and a flag
    // byte, as the game's own update task passes them, on the game thread.
    unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, u8)>(reset)(g, 1) };
    let after = peek::<u32>(g + 0x0c);
    log::info!("session-probe: reset after a failed attempt (lobby {before} -> {after})");
    after == LOBBY_NONE
}

/// Put the per-session log caps back to their start, so the next session of this process is traced like the
/// first. Log caps only: no lever latch is touched (`VETO_FIELD_READ` stays). May run while a hook fires on
/// the game's session thread: every value is an atomic or a mutex, and a lost log line is the worst case.
fn rearm_session_logs() {
    for flag in [&VMETHOD_TARGET_CAPTURED, &GATE2_RET_CAPTURED, &BUILDER_ENTRY_CAPTURED, &HOST_DEST_COMPARED] {
        flag.store(false, Ordering::Relaxed);
    }
    for count in [
        &LEAVE_REQUEST_LOGS,
        &MEMBER_RESET_LOGS,
        &PHASE_STEP_LOGS,
        &STEP_LEAVE_LOGS,
        &SESSION_FAIL_LOGS,
        &WAIT_STATUS_LOGS,
        &CONNECT_INIT_LOGS,
        &P2P_CB_LOGS,
        &P2P_EVT_LOGS,
        &TYPE5_VALIDATOR_LOGS,
        &TYPE5_VALIDATOR_RESULT_LOGS,
        &RELOAD_LOGS,
    ] {
        count.store(0, Ordering::Relaxed);
    }
    LAST_WAIT_STATUS.store(u64::MAX, Ordering::Relaxed);
    JOIN_POLL_COUNT.store(0, Ordering::Relaxed);
    *JOIN_POLL_LAST.lock().unwrap_or_else(|e| e.into_inner()) = (0, u64::MAX);
}

/// Install the create/join initiation hooks and the leg-B gate tracers, each per its own config gate.
/// Mirrors [`crate::saves::install`] / [`crate::app::apply_boot_patches`]: call once, on the init
/// thread, at install. Best-effort throughout — a probe never aborts the game (it's not a
/// `guard::fatal` condition; it's a diagnostic).
pub fn install_hooks(config: &Config) {
    // Before any hook: the image, and the bytes of the entries the mod calls by address.
    boot_check();
    install_initiation_hooks(config);
    // Independently gated on `drive_create` (you only want the gate trace alongside a driven create).
    install_create_gate_trace(config);
    // Host-side admit/roster observation plus the independently gated worker-thread registrar lever.
    install_host_accept_trace(config);
    // Read-only stall-B session-machine + P2P-callback observation (B0/B1 of the stall-B aim sheet).
    install_stall_b_trace(config);
    // ★ Type-5 producer: latch the peer member off the endpoint-set writer + resolve the game's send fn.
    install_type5_trace(config);
    // ★ Receive-side type-5 de-risk: read-only validator hook (fires iff a delivered type-5 reaches the pump).
    install_type5_recv_trace(config);
    // Fork: the joiner's polled connection status (traced, and forced from a set attempt on).
    install_join_poll_trace(config);
}

/// The joiner's connection-status poll in the session-update task (`0x140cb2d41` on 2.6.2.0): `mov
/// edx,[r14+0x28]; mov rcx,rax; call [r8+8]; mov rbx,rax`, then `rbx == 0` => connected (the roster loop
/// and the Client transition), else the join is reset. The same landmark `force_join_poll_connected`
/// patches (app.rs); the hook sits on the `mov rbx,rax` at offset 11, where `rax` holds the status.
const JOIN_POLL_SITE: &[pelite::pattern::Atom] = pelite::pattern!("41 8B 56 28 48 8B C8 41 FF 50 08 48 8B D8");

/// Trace (and, from attempt `join_force_poll_after` on, force to 0) the joiner's polled connection
/// status. Fork, 2026-12-01: the join experiment's joiner reached its connect init and dropped back to
/// `None` ~28 frames later with no leave hook firing, the shape of this poll returning "not connected";
/// upstream forced it with a permanent patch, which crashed its joiner ~30 s later against a host that
/// was not in a session. This shows the natural value first, then tries the forced path, in one run.
/// Joiner only, and only with the site unpatched (`join_keep_poll`): the patch would rewrite the bytes.
fn install_join_poll_trace(config: &Config) {
    let (_, do_join) = rung3_role(config);
    let probes = &config.debug.probes;
    if !do_join || !probes.join_keep_poll {
        return;
    }
    JOIN_FORCE_POLL_AFTER.store(probes.join_force_poll_after, Ordering::Relaxed);
    let Some(site) = crate::patch::resolve_landmark("join-poll", JOIN_POLL_SITE, 11, 0x48) else {
        return; // resolve_landmark logged why
    };
    install_offset_hook("join-poll", site as usize, log_join_poll);
}

/// Last logged (attempt, status), so the trace logs a change, not every frame.
static JOIN_POLL_LAST: Mutex<(u32, u64)> = Mutex::new((0, u64::MAX));
/// Polls seen in the current attempt (a running count goes into each line).
static JOIN_POLL_COUNT: AtomicU64 = AtomicU64::new(0);

fn log_join_poll(_name: &'static str, regs: *mut Registers) {
    let attempt = JOIN_ATTEMPT.load(Ordering::Relaxed);
    // SAFETY: `regs` is ilhook's saved register block for the hooked `mov rbx,rax` (rax = the status
    // the call just returned; rdx = the handle [r14+0x28] passed in, r14 = the session manager).
    let (status, handle) = unsafe { ((*regs).rax, (*regs).rdx as u32) };
    let force_from = JOIN_FORCE_POLL_AFTER.load(Ordering::Relaxed);
    let force = force_from != 0 && attempt >= force_from && status != 0;
    let mut last = JOIN_POLL_LAST.lock().unwrap_or_else(|p| p.into_inner());
    if last.0 != attempt {
        JOIN_POLL_COUNT.store(0, Ordering::Relaxed); // a new attempt: count its polls from 1
    }
    let n = JOIN_POLL_COUNT.fetch_add(1, Ordering::Relaxed) + 1;
    {
        if *last != (attempt, status) {
            *last = (attempt, status);
            log::info!(
                "session-probe: join-poll — attempt {attempt}, poll #{n}: status {status:#x} for handle {handle:#x} \
                 ({}){}",
                if status == 0 { "connected" } else { "not connected: the game resets the join" },
                if force { " — FORCED to 0 (connected)" } else { "" },
            );
        }
    }
    drop(last); // never hold the lock into the game's code
    if force {
        // SAFETY: the original `mov rbx,rax` runs after us with this rax; 0 = the connected branch.
        unsafe { (*regs).rax = 0 };
    }
}

/// Install the peer endpoint-set latch (`0x1420424d0`) when either the retired native type-5 sender or
/// the worker-thread connection registrar needs it. The driver ([`TransportStandupDriver`]) does the
/// type-5 driving; the registrar path copies a stable descriptor here for its worker callback. Best-effort
/// (a failed hook logs).
fn install_type5_trace(config: &Config) {
    let drive_type5 = config.debug.probes.drive_type5;
    let register_peer = config.debug.probes.register_peer_connection;
    if !drive_type5 && !register_peer {
        return;
    }
    let exe_base = match unsafe { GetModuleHandleA(PCSTR::null()) } {
        Ok(h) => h.0 as usize,
        Err(e) => {
            log::error!("session-probe: type5 — GetModuleHandle(NULL) failed: {e}");
            return;
        }
    };
    DRIVE_TYPE5.store(drive_type5, Ordering::Relaxed);
    if drive_type5 {
        TYPE5_SEND_FN.store(exe_base + TYPE5_SEND_OFFSET, Ordering::Relaxed);
    }
    install_offset_hook("type5-endpoint-latch", exe_base + ENDPOINT_SET_OFFSET, latch_type5_peer_member);
    if drive_type5 {
        log::info!(
            "session-probe: type5 producer armed — latch 0x1420424d0 (peer member off the endpoint), drive the \
             game's own send 0x142404da0 on member+0x130 each tick (option b; sets member+0x152 → players=2)"
        );
    }
    if register_peer {
        log::info!(
            "session-probe: peer-register endpoint capture armed at 0x1420424d0 — copy the remote peer's \
             callback descriptor for one worker-thread registrar attempt"
        );
    }
}

/// Place the read-only create/join initiation hooks when `session_probe` is on. No-op otherwise.
///
/// **Call-once / init-thread precondition** (same contract as [`crate::saves::install`]): the only
/// caller is [`install_hooks`] from `app::pre_task_startup`, which runs once on the short-lived init
/// thread before the hooked paths can fire. Like every `ilhook` install this rewrites the entries'
/// first bytes *without suspending other threads* (the unsuspended-install race `saves.rs` documents
/// at length) — safe here because the wrappers are event-driven initiation entries (called once off
/// a host/join action), necessarily idle at boot-time install.
fn install_initiation_hooks(config: &Config) {
    if !config.debug.probes.session_probe {
        return;
    }
    let exe_base = match unsafe { GetModuleHandleA(PCSTR::null()) } {
        Ok(h) => h.0 as usize,
        Err(e) => {
            log::error!("session-probe: initiation hooks — GetModuleHandle(NULL) failed: {e}");
            return;
        }
    };
    // The create entry reuses the drive probe's [`CREATE_WRAPPER_OFFSET`] (`0x140cb0210`): the hook
    // sits on exactly the function `drive_create` calls, so a driven create also fires it — a free
    // solo self-test of the hook before the two-player run.
    install_initiation_hook("create-session", exe_base + CREATE_WRAPPER_OFFSET, &CREATE_WRAPPER_PROLOGUE);
    install_initiation_hook("join-session", exe_base + JOIN_WRAPPER_OFFSET, &JOIN_WRAPPER_PROLOGUE);
}

/// Verify the wrapper's charted prologue bytes at `addr`, then place the read-only
/// [`log_initiation`] `jmp-back` hook there. Logs and returns on any failure — degrade, never abort.
/// `name` is `'static` because the detour closure captures it for the lifetime of the (forgotten,
/// process-resident) hook.
fn install_initiation_hook(name: &'static str, addr: usize, expect: &'static [u8]) {
    // Anti-drift guard: confirm the charted entry is still what we expect before rewriting live
    // code — after a game update a stale offset would land mid-function and patch garbage. The warn
    // line dumps the observed bytes, so a drift report doubles as the first re-chart datum.
    // SAFETY: `addr..addr+expect.len()` is the live exe base + a charted `.text` offset — inside the
    // mapped, readable image (the image is orders of magnitude larger than the offset). Read-only,
    // byte-at-a-time (no reference formed over memory we don't own).
    let seen: Vec<u8> =
        (0..expect.len()).map(|i| unsafe { ((addr + i) as *const u8).read_volatile() }).collect();
    if seen != expect {
        log::warn!(
            "session-probe: {name} entry at {addr:#x} reads {seen:02x?}, expected {expect:02x?} \
             (offset drifted — game update?); hook not placed. Re-chart per docs/SESSION-RE-FINDINGS.md"
        );
        return;
    }
    // jmp-back so the original initiation runs untouched right after we log — we only observe.
    match place_jmp_back_hook(name, addr, log_initiation) {
        Ok(()) => log::info!("session-probe: hooked {name} initiation at {addr:#x}"),
        Err(e) => log::error!("session-probe: failed to hook {name}: {e}"),
    }
}

// --- Leg-B create-gate tracer (pairs with `drive_create`) ---------------------------------------
//
// Static RE (docs/SESSION-DRIVE.md > "Leg-B re-charted") narrowed the offline create failure to two
// synchronous gates inside leg B (the network-create vmethod), both reading fields a real peer/match
// context populates. This tracer reads those fields at runtime on a driven create, so the log says
// exactly WHICH gate stops it and the exact zero fields — the artifact to have before the 2-player run.
// Both targets are clean (non-Arxan) functions reached only during session create, so they stay quiet
// offline outside our one-shot drive. Resolved by fixed offset from the live exe base (like
// SessionCreateDriver), not an AOB — the addresses are charted.
//
// Re-derive after a game update: re-chart leg B per SESSION-DRIVE.md and update the two offsets.

/// Leg-B network-create entry (`0x1423f9bb0`). Its first act tests reject #1 (`[NetworkSession+0x10]`);
/// `rcx` here IS the live `NetworkSession`, so reading `[rcx+0x10]` at this entry resolves the
/// `*(this+0x60)` P-drift caveat the `force_netsession_ready` probe hit.
const LEGB_ENTRY_OFFSET: usize = 0x1_423f_9bb0 - 0x1_4000_0000;
/// The **4th create gate** (`0x142401750` = `[new_obj_vtable+8]`), reached only if rejects #1–3 passed.
/// `rcx` is the freshly-built `0x5f8`-byte session object; the gate vetoes (offline) when its config
/// fields are zero.
const CREATE_GATE4_OFFSET: usize = 0x1_4240_1750 - 0x1_4000_0000;

/// Offsets of the session-slot array's control fields on the `NetworkSession` (`rcx` at leg-B entry),
/// charted static (docs/SESSION-DRIVE.md > "Slot-array allocator charted"). Leg B's tail store is
/// `if (count < capacity) base[count++] = session_obj;` — a bounded, no-grow push, so the array must
/// be pre-sized. Offline all three are zero.
const SLOT_ARRAY_BASE_OFF: usize = 0x18; // `T* base` (array of session-object pointers)
const SLOT_ARRAY_CAP_OFF: usize = 0x20; //  `u32 capacity`
const SLOT_ARRAY_COUNT_OFF: usize = 0x24; // `u32 count`

/// Capacity to fabricate into an empty slot array (see [`FABRICATE_SLOT_ARRAY`]). One seat suffices to
/// land the host's own session object at slot 0 and reach `Host`; we size for a generous co-op party so
/// later peer inserts (each another leg-B push) have room without another fabrication.
const FABRICATED_SLOT_CAPACITY: u32 = 16;

/// Leg-B **cleanup target** (`0x1423f9c82`) — the block reached when create fails, from *either* the
/// finalize-handle test (`je` at `0x1423f9c69`) or the slot-capacity check (`jae`). At this point `esi`
/// still holds the finalize handle from `0x1423f9c65` (`mov esi,eax`), `rdi` = the session object, and
/// `rbx` = the `NetworkSession`. We hook here rather than the mid-branch `0x1423f9c65` because the
/// overwritten bytes are clean `mov`s (no rel8 branch for ilhook to relocate) and it fires exactly on
/// the failure we're studying. `esi==0` ⇒ finalize (`0x1423feaf0`) returned a zero registry-node id;
/// `esi!=0` ⇒ the capacity branch failed instead. See docs/SESSION-DRIVE.md > "Leg B Post-Capacity
/// Tail Charted".
const LEGB_FINALIZE_OFFSET: usize = 0x1_423f_9c82 - 0x1_4000_0000;
/// Charted bytes at [`LEGB_FINALIZE_OFFSET`]: `48 8B 07` = `mov rax,[rdi]`, `48 8B CF` = `mov rcx,rdi`,
/// `FF 50 10` = `call [rax+0x10]`, `48 8B 43 08` = `mov rax,[rbx+8]`. Verified before hooking — this is
/// a mid-function hook, so a drifted offset must not relocate the wrong instructions; a mismatch skips.
const LEGB_FINALIZE_PROLOGUE: [u8; 13] =
    [0x48, 0x8B, 0x07, 0x48, 0x8B, 0xCF, 0xFF, 0x50, 0x10, 0x48, 0x8B, 0x43, 0x08];
/// On the freshly-built session object, `+0x58` holds the pointer copied from `NetworkSession+0x08`;
/// `+0x6b8` off *that* is the registry-node id counter that `0x1423fe0b0` consumes as a new node's id
/// (then increments). Starting at 0 ⇒ the first node's id is 0 ⇒ finalize returns 0. Charted static in
/// docs/SESSION-DRIVE.md > "Leg B Post-Capacity Tail Charted".
const SESSION_OBJ_SUB_OFF: usize = 0x58;
const REGISTRY_NEXT_ID_OFF: usize = 0x6b8;

/// Leg-B **finalize-result site** (`0x1423f9c65`) — the instruction right after `call 0x1423feaf0`
/// (`mov esi,eax`), so `eax` here IS the finalize handle. Unlike [`LEGB_FINALIZE_OFFSET`] (which fires
/// only on the *failure* cleanup path) this fires on **every** leg-B finalize, so it settles whether
/// leg B even reaches its tail and what the handle is — the datum the first cycle left open (the
/// cleanup hook never fired, so create either bailed before the tail or *succeeded* past the store and
/// failed later). Mid-function hook over a rel8 `je`, so a byte-guard gates it and a failed relocate is
/// logged + skipped. See docs/SESSION-DRIVE.md > "Leg B post-capacity tail".
const LEGB_FINHANDLE_OFFSET: usize = 0x1_423f_9c65 - 0x1_4000_0000;
/// Charted bytes at [`LEGB_FINHANDLE_OFFSET`]: `8B F0` = `mov esi,eax`, `85 C0` = `test eax,eax`,
/// `74 17` = `je +0x17` (to the cleanup block), `8B 43 24` = `mov eax,[rbx+0x24]`, `3B 43 20` = `cmp
/// eax,[rbx+0x20]`, `73 0F` = `jae +0xf`. Verified before hooking (mid-function, so drift must not
/// relocate the wrong window); a mismatch skips.
const LEGB_FINHANDLE_PROLOGUE: [u8; 14] = [
    0x8B, 0xF0, 0x85, 0xC0, 0x74, 0x17, 0x8B, 0x43, 0x24, 0x3B, 0x43, 0x20, 0x73, 0x0F,
];

/// **Hook A — create-gate4's read of its helper's return** (`0x142401778`, the `test al,al` right
/// after `call 0x1423fef10` in gate4 `0x142401750`). `al` here is the helper's verdict; `al==0` ⇒ gate4
/// returns false ⇒ leg B skips the finalize path ⇒ create fails. See docs/SESSION-DRIVE.md >
/// "create-gate4 Helper 0x1423fef10 Charted".
const GATE4_HELPER_RET_OFFSET: usize = 0x1_4240_1778 - 0x1_4000_0000;
/// Charted bytes at [`GATE4_HELPER_RET_OFFSET`]: `84 C0` = `test al,al`, `74 EF` = `je 0x14240176b`
/// (the `xor al,al; ret` false-exit), `48 8B 43 58` = `mov rax,[rbx+0x58]`, `BA 28` = `mov edx,0x28…`.
const GATE4_HELPER_RET_PROLOGUE: [u8; 10] =
    [0x84, 0xC0, 0x74, 0xEF, 0x48, 0x8B, 0x43, 0x58, 0xBA, 0x28];
/// **Hook B — the decisive Arxan-encoded vmethod's verdict, inside the helper** (`0x1423fef7c`, the
/// `test al,al` right after `call [container_vtable+8]`). `al` = the encoded vmethod's result; `al==0`
/// proves that vmethod is the in-world veto (the money datum — it's statically undecodable, so only a
/// live read localizes it). `je 0x1423ff17b` on false. See docs/SESSION-DRIVE.md.
const GATE4_VMETHOD_OFFSET: usize = 0x1_423f_ef7c - 0x1_4000_0000;
/// The 18 bytes a hook here moves: the test of the verdict, the branch to the helper's fail exit
/// 0x1423ff17b, the load of the address of the local at [rsp+0x40], the call of 0x141ed90e0.
const GATE4_VMETHOD_PROLOGUE: [u8; 18] = [
    0x84, 0xC0, 0x0F, 0x84, 0xF7, 0x01, 0x00, 0x00, 0x48, 0x8D, 0x4C, 0x24, 0x40, 0xE8, 0x52, 0xA1, 0xAD, 0xFF,
];

/// **L3 capture — the live vmethod target.** The helper calls slot +8 of the container's vtable, and
/// that vtable is loaded at run time from the container (the static vtable `0x1431fd8c0` is *not* the
/// live object's: a trampoline hook keyed off it never fired). Until 2026-12-04 a second hook, five
/// bytes before Hook B at `0x1423fef74`, read the vtable from `rax`; its stolen bytes overlapped Hook
/// B's jump, which only worked in one install order (docs/PORT-2.7.2.0.md item 90). Hook B now reads
/// the same target itself, from the session the helper keeps in `rdi` ([`vmethod_target`]).
/// Latched once the live vmethod target is captured + logged.
static VMETHOD_TARGET_CAPTURED: AtomicBool = AtomicBool::new(false);

/// (container vtable, its slot +8) of the session the helper holds in rdi, or None on a null link.
fn vmethod_target(read: &dyn Fn(usize) -> usize, session: usize) -> Option<(usize, usize)> {
    if session < 0x10000 {
        return None;
    }
    let container = read(session + 0x58);
    if container < 0x10000 {
        return None;
    }
    let vtable = read(container);
    if vtable < 0x10000 {
        return None;
    }
    Some((vtable, read(vtable + 8)))
}

/// **Establish-handler bail localizers.** The handler `0x1423f67d0` returns 0 (failure) offline but its
/// cleanup `0x1423f6ee0` resets `+0x41`/`+0x42` on *every* bail, so those flags can't tell us WHERE it
/// bailed. The flow (own words from disasm) is: gate1 `0x1423f9140` (readiness) → gate2 `call
/// [vtable+0x68]` (= `0x1423f8820`, the session-established handler) at `0x1423f6849` → `[container+0xa0]
/// & 0x40` bit (clear ⇒ copy-descriptor path, returns success WITHOUT building) → builder `call
/// [vtable+0x80]` (= `0x1423f8660`, a plain fn; NOT the Arxan trampoline the base vtable `0x1431fd8c0`
/// pointed at — the *live* derived vtable is `0x1431fdce0`). Two read-only latched localizers pin the
/// bail:
///  - **gate2-ret** at `0x1423f684c` (`test al,al` after `call [rax+0x68]`): `al` = the session-established
///    handler's return. `al==0` ⇒ the handler bails here (before the builder).
///  - **builder-entry** at the builder thunk `0x1423f8660`: fires IFF the handler reaches the builder;
///    `rcx`=container, `rdx`=`&local_struct`, `r8b`=`[desc+0x3d]` (the sub-builder selector). `[rdx]` =
///    `[container+0x48]` (heap ptr) is the builder's first-qword input.
const GATE2_RET_OFFSET: usize = 0x1_423f_684c - 0x1_4000_0000;
/// Charted bytes at [`GATE2_RET_OFFSET`]: `84 C0` = `test al,al`, `0F 84 F0 00 00 00` = `je` (long).
const GATE2_RET_PROLOGUE: [u8; 8] = [0x84, 0xC0, 0x0F, 0x84, 0xF0, 0x00, 0x00, 0x00];
/// Latched once the gate2 (session-established) return is captured + logged.
static GATE2_RET_CAPTURED: AtomicBool = AtomicBool::new(false);
/// The live derived-vtable builder thunk (`container->vtable[0x80]` on the live `ManagerImplSteam` vtable
/// `0x1431fdce0`). `mov rcx,rdx; test r8b,r8b; jne 0x14263b290; jmp 0x14263b3f0` — dispatches on
/// `[desc+0x3d]` between two DLNW3D builders.
const BUILDER_ENTRY_OFFSET: usize = 0x1_423f_8660 - 0x1_4000_0000;
/// Charted bytes at [`BUILDER_ENTRY_OFFSET`]: `48 8B CA` = `mov rcx,rdx`, `45 84 C0` = `test r8b,r8b`.
const BUILDER_ENTRY_PROLOGUE: [u8; 6] = [0x48, 0x8B, 0xCA, 0x45, 0x84, 0xC0];
/// Latched once the builder entry is observed (proves the handler reached the builder).
static BUILDER_ENTRY_CAPTURED: AtomicBool = AtomicBool::new(false);

// NOTE: an earlier "svc-standup" localizer hooked 0x142640e4c (`mov rcx,rax` after the service-standup
// factory 0x14263caf0) to read the factory's return. It is REMOVED because a jmp-back hook mid-way
// through that deep transport function was unstable — it perturbed rax/flags so the sub-init's
// `jne 0x142640e64` misfired into the teardown path, faulting (write to 0x0 at 0x142640e57). Without
// the hook the same drive returns 0 CLEANLY, which is the reliable reading: the SteamServiceImpl
// standup returns null offline (the socket-manager sub-init 0x142640df0 takes its clean failure path).
// If the factory's return must be confirmed again, hook the factory at a FUNCTION BOUNDARY (its entry
// + a return trampoline), not mid-caller. See docs/SESSION-DRIVE.md.

/// **The real create-veto vmethod** (`0x1423f82e0`, live `[container_vtable+8]`). Its first predicate
/// is `mov eax,[rcx+0x7c0]; shr eax,2; test al,1; je return-false` — i.e. **bit 2 of the dword at
/// `[container+0x7c0]`** must be set or the vmethod returns false (create veto). `rcx` at entry = the
/// container (`[session_obj+0x58]`). We hook the entry to read that field and confirm bit 2 is the
/// offline veto. See docs/SESSION-DRIVE.md.
const VETO_VMETHOD_OFFSET: usize = 0x1_423f_82e0 - 0x1_4000_0000;
/// Charted entry bytes at [`VETO_VMETHOD_OFFSET`]: `40 57` = `push rdi` (redundant REX, like leg B's
/// entry), `48 81 EC A0 00 00 00` = `sub rsp,0xa0`.
const VETO_VMETHOD_PROLOGUE: [u8; 8] = [0x40, 0x57, 0x48, 0x81, 0xEC, 0xA0, 0x00, 0x00];
/// Field on the container the veto vmethod reads; bit 2 gates create.
const VETO_FIELD_OFF: usize = 0x7c0;
/// Latched once the veto field is read + logged.
static VETO_FIELD_READ: AtomicBool = AtomicBool::new(false);
/// Armed by `[debug.probes] set_create_veto_bit`: the veto-field hook writes bit 2 set on the live
/// container before the vmethod reads it, to test whether create then passes (the L3 lever).
static SET_CREATE_VETO_BIT: AtomicBool = AtomicBool::new(false);
/// Armed by `[debug.probes] drive_session_established`: call the real container session-established
/// handler (`0x1423f8820`) to populate the container for real, instead of fabricating stubs.
static DRIVE_SESSION_ESTABLISHED: AtomicBool = AtomicBool::new(false);
/// Resolved absolute address of the session-established handler `0x1423f8820` (set at install).
static SESSION_ESTABLISHED_FN: AtomicUsize = AtomicUsize::new(0);
/// `0x1423f8820` = `ManagerImplSteam@DLNR3D`'s session-established handler (vtable slot +0x68).
const SESSION_ESTABLISHED_OFFSET: usize = 0x1_423f_8820 - 0x1_4000_0000;

/// `leave_session 0x140cb1560` — the sole out-of-line writer of `lobby_state=OnLeaveSession(7)` and the
/// game-driven-disconnect chokepoint (see docs/SESSION-LIFECYCLE-FINDINGS.md). We hook it read-only to chart
/// what tears down the driven host, or patch its entry to `ret` (`suppress_leave`) to hold the session.
/// The offset is single-sourced from [`crate::stay_connected::LEAVE_SESSION_OFFSET`] (which also carries the
/// byte-verified prologue drift guard) so a game update re-derives this address in exactly one place.
use crate::stay_connected::LEAVE_SESSION_OFFSET;
/// `0x1423f8680` = the DLNW3D async session teardown handler (`ManagerImplSteam@DLNR3D` vtable slot; 0
/// direct callers, dispatched on a transport connection-down). Hooked read-only to confirm it's what
/// tears down the driven host ~2s after it forms (no real peer → connection-down). See SESSION-LIFECYCLE.
const TEARDOWN_HANDLER_OFFSET: usize = 0x1_423f_8680 - 0x1_4000_0000;
/// `0x140de5b80` — host-setup's final validity gate (reached from `0x140cb5910` via the `0x140de3080` thunk).
/// Reads the online-session availability signal (`[0x143d855c8]+0x10`, a 2.6.2.0 address the 2.7.2.0
/// port did not carry over, / singleton `0x144849de0`); returns
/// false offline, driving `0x140cb5910`'s degraded/reset path. `suppress_leave` force-patches it to `ret true`.
const HOST_VALIDITY_GATE_OFFSET: usize = 0x1_40de_5b80 - 0x1_4000_0000;
/// The gate's first 16 bytes: rsp copied to rax, rbp / r14 / r15 saved, rbp set, and the first
/// five bytes of the 0x80-byte stack reservation.
const HOST_VALIDITY_GATE_PROLOGUE: [u8; 16] =
    [0x48, 0x8B, 0xC4, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8B, 0xEC, 0x48, 0x81, 0xEC, 0x80, 0x00];

/// Armed by `[debug.probes] drive_establish_handler`: at the veto hook, drive the game's own
/// connection-establish handler `0x1423f67d0(container, descriptor)` (which calls the Arxan native builder
/// `container->vtable[0x80]`) to build + wrap + store a connection at `[container+0x708]` natively.
static DRIVE_ESTABLISH_HANDLER: AtomicBool = AtomicBool::new(false);
/// Resolved absolute address of the connection-establish handler `0x1423f67d0` (set at install).
static ESTABLISH_HANDLER_FN: AtomicUsize = AtomicUsize::new(0);
/// The live `SessionSteam@DLNR3D` pointer, captured off the `ADD-MEMBER` hook (`rcx`) the first time the
/// driven establishment builds the member pool. Stable while the host stays up; the add-peer driver reads
/// it to drive `0x142401c30` without re-deriving the container→session chain. 0 until establishment runs.
static LIVE_SESSION: AtomicUsize = AtomicUsize::new(0);
/// Resolved absolute address of the add-peer entry `0x142401c30` (set at install).
static ADD_PEER_FN: AtomicUsize = AtomicUsize::new(0);
/// `0x1423f67d0` = `ManagerImpl@DLNR3D`'s connection-establish handler: `container->vtable[0x80]` builds
/// the raw connection, `0x1423fb130` wraps it, it's stored at `[container+0x708]` + addref'd.
const ESTABLISH_HANDLER_OFFSET: usize = 0x1_423f_67d0 - 0x1_4000_0000;
/// `0x142401ed0` = `SessionSteam@DLNR3D` vtable slot 26, the **member-add**. The live writer-trace
/// (ERSC-LIVE-CAPTURE-FINDINGS > "Writer-trace capture") proved a real join reaches this synchronously
/// inside the establish-handler chain (`0x1423f67d0 → 0x1423fb020 → 0x142401ed0 → member ctor
/// 0x1424041c0 → member+0x80 = peer SteamID64`). Hooked read-only so a DRIVEN establish shows whether it
/// reaches the member-add — the reproduction milestone.
const ADD_MEMBER_OFFSET: usize = 0x1_4240_1ed0 - 0x1_4000_0000;
/// `0x142401c30` = the **add-peer** entry (charted 2026-07-05, docs/SESSION-DRIVE.md > "★★ MEMBER
/// PIPELINE CHARTED"). Distinct from the pre-alloc `0x142401ed0`: this is the per-peer path, reached
/// from the session's per-frame event drain (`SessionSteam` vt[28] `0x1424033f0` → type-1 event →
/// `0x142402300` → here). Given `(rcx=session, rdx=peerInfo, r8=key, r9b=flag)` it looks the peer up by
/// key (dedup `0x1423ffd30`), allocates a session-peer conn (`0x1423ff930`), inits it from `peerInfo`
/// (`0x142406d20`, which writes the peer SteamID64 to the member's `+0x80` via `0x142404430`), and
/// enqueues it on the session's pending-conn queue `[session+0x4f0..+0x4f8]`. Hooking it read-only tells
/// us — on a two-machine run — whether the host ever tries to add the Deck as a peer, and with what
/// identity: if it fires with the Deck's key, the natural producer works and only the handshake pump
/// remains; if it never fires for the Deck, the add-peer *event* was never posted (post it ourselves).
const ADD_PEER_OFFSET: usize = 0x1_4240_1c30 - 0x1_4000_0000;

// --- ★ Type-5 producer — native plaintext send through the captured FsdpConnection -----------------------
//
// Charted by the `type5-chart` lane (docs/SESSION-DRIVE.md > "★ TYPE-5 PRODUCER + INJECTION"): the DLNW3D
// handshake completes when the peer receives a **type-5** message = a real Steam auth ticket the host
// validates (`0x142406e90`/`BeginAuthSession` against `member+0x80`) → sets `member+0x152=1`. With the
// add-peer suppress flag clear, the completed member then posts the type-1 event consumed by the
// CSSessionManager roster. The endpoint's protected send is not callable cold. The registrar captures the
// session-owned `FsdpConnection`; its plain slot-6 send accepts the type-5 payload and owns route + transport
// encoding.
// The older `drive_type5` endpoint probe below remains observe-only documentation of the retired path.
/// `0x142404da0` — the game's own type-5 send. `(rcx = endpoint)`; single arg.
const TYPE5_SEND_OFFSET: usize = 0x1_4240_4da0 - 0x1_4000_0000;
/// `0x1420424d0` — the `member+0x130` endpoint-holder writer. `(rcx = &holder, rdx = &src)`; `[rdx]` = endpoint.
const ENDPOINT_SET_OFFSET: usize = 0x1_4204_24d0 - 0x1_4000_0000;
/// RVA of the `DLNW3D::MTInternalThreadSteamConnection` vtable `0x14327ccd0` (the endpoint's vtable). We only
/// drive the type-5 send on an endpoint whose `[ep] == exe_base + this` — a guard against the pump's
/// build/drop race handing us a half-constructed / freed object (run-13 crash: `call [garbage_vtable+0x70]`).
const ENDPOINT_VTABLE_RVA: usize = 0x327ccd0;
/// `SteamConnectionManager` vtable and its pooled `SteamConnection` vtable. These guards keep the
/// mutating registrar experiment pinned to the two charted object types after a game update.
const CONNECTION_MANAGER_VTABLE_RVA: usize = 0x327d5a0;
const STEAM_CONNECTION_VTABLE_RVA: usize = 0x327d8d8;
/// `FsdpConnection@DLNW3D` vtable and its plaintext send slot. The send prepends the native route byte,
/// encodes the transport frame, and hands it to the connection worker.
const FSDP_CONNECTION_VTABLE_RVA: usize = 0x327dde8;
const FSDP_PLAINTEXT_SEND_OFFSET: usize = 0x1_4264_8b30 - 0x1_4000_0000;
/// Manager vtable slot 1, `0x142643cc0(manager, peer_id, descriptor)`. It pops one free pool slot,
/// initializes it through `0x142647d00`, and appends it to the active vector.
const PEER_REGISTER_OFFSET: usize = 0x1_4264_3cc0 - 0x1_4000_0000;
/// Generic connection initializer `0x1426465a0(connection+0x20, descriptor, mode_a, mode_b)`.
/// Its entry is the deterministic runtime capture point for both native and probe-built descriptors.
const PEER_CONNECTION_INIT_OFFSET: usize = 0x1_4264_65a0 - 0x1_4000_0000;
/// Native descriptor callback four, its route-zero adapter, and the endpoint receiver it invokes.
/// These function-boundary probes localize a framed type-5 between the connection worker and endpoint.
const PEER_NATIVE_DELIVERY_OFFSET: usize = 0x1_4264_85b0 - 0x1_4000_0000;
const PEER_ROUTE_ADAPTER_OFFSET: usize = 0x1_4264_0f00 - 0x1_4000_0000;
const PEER_ENDPOINT_RECV_OFFSET: usize = 0x1_4204_2df0 - 0x1_4000_0000;
/// The callback quartet at the front of the endpoint descriptor. The first three are compatible with
/// the connection manager; the fourth is a five-argument endpoint adapter and must be bridged below.
const PEER_DESCRIPTOR_CALLBACK_RVAS: [usize; 3] = [0x24049d0, 0x24049f0, 0x24049e0];
/// Endpoint delivery adapter `fn(type, payload, len, flag, member) -> bool`. The endpoint constructor
/// at `0x1424050c0` installs it as descriptor callback four. The generic connection worker instead calls
/// callback four as `fn(framed_payload, len, flag, context)`, so [`peer_delivery_bridge`] supplies the
/// missing split type and fifth member argument.
const ENDPOINT_DELIVERY_ADAPTER_OFFSET: usize = 0x1_4240_4a00 - 0x1_4000_0000;
/// Session message callback installed by params builder `0x140cb4f00` together with its delivery-enable
/// byte (`params+0x70 = 1`). In the live endpoint owner those land at `+0xb0` and `+0xb8` respectively.
const SESSION_MESSAGE_CALLBACK_OFFSET: usize = 0x1_40cb_1760 - 0x1_4000_0000;
const PEER_DESCRIPTOR_QWORDS: usize = 0x60 / size_of::<usize>();
/// Resolved absolute `0x142404da0` (set at install when `drive_type5`).
static TYPE5_SEND_FN: AtomicUsize = AtomicUsize::new(0);
/// Latched peer `SessionMemberSteam` (pool slot whose `+0x80` == the peer id). Stable while the session
/// holds; its `+0x130` is the live endpoint, or 0 when the pump has dropped it between rebuilds.
static TYPE5_PEER_MEMBER: AtomicUsize = AtomicUsize::new(0);
/// The peer SteamID64 the endpoint-set hook matches `member+0x80` against (published by the driver).
static TYPE5_PEER_ID: AtomicU64 = AtomicU64::new(0);
/// Armed by `[debug.probes] drive_type5`.
static DRIVE_TYPE5: AtomicBool = AtomicBool::new(false);
/// Armed by `[debug.probes] register_peer_connection`; all mutable manager work remains on the
/// manager's own worker thread.
static REGISTER_PEER_CONNECTION: AtomicBool = AtomicBool::new(false);
/// Resolved executable base and registrar entry for descriptor/vtable guards and the one native call.
static PEER_REGISTER_EXE_BASE: AtomicUsize = AtomicUsize::new(0);
static PEER_REGISTER_FN: AtomicUsize = AtomicUsize::new(0);
/// Attempt latch. A matching timeout retirement clears it only after the registered slot is identified.
static PEER_REGISTER_ATTEMPTED: AtomicBool = AtomicBool::new(false);
/// Most recent unknown sender observed at the manager's admit entry. Registration waits for this fresh
/// liveness signal so staggered two-machine launches do not consume a connection slot for an offline peer.
static PEER_INBOUND_SEEN_ID: AtomicU64 = AtomicU64::new(0);
/// Connection returned by our registrar call. A matching timeout retirement re-arms the experiment and
/// clears the liveness signal; unrelated native connection retirements do not affect it.
static REGISTERED_PEER_CONNECTION: AtomicUsize = AtomicUsize::new(0);
/// Session-owned native transport context retained from the peer's runtime descriptor.
static PEER_NATIVE_FSDP_CONNECTION: AtomicUsize = AtomicUsize::new(0);
/// Once the native connection supplies its live Fsdp context, never replace it with a synthetic slot;
/// the copied context is cleared on native teardown and is not independently reusable.
static PEER_NATIVE_DESCRIPTOR_READY: AtomicBool = AtomicBool::new(false);
/// Suppress per-worker-tick duplicate logs while a native connection temporarily owns the peer key.
static PEER_REGISTER_SKIP_LOGGED: AtomicBool = AtomicBool::new(false);
/// One-shot capture of the game's own connection descriptor, whether it appears before or after ours.
static PEER_NATIVE_DESCRIPTOR_LOGGED: AtomicBool = AtomicBool::new(false);
/// Bounded descriptor-initializer trace. Native traffic can rebuild a connection, so retain a few events.
static PEER_CONNECTION_INIT_LOGS: AtomicU32 = AtomicU32::new(0);
/// Bounded receive-chain trace shared by the three native function-boundary probes.
static PEER_NATIVE_RECEIVE_LOGS: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy)]
struct PendingPeerRegistration {
    peer_id: u64,
    descriptor: [usize; PEER_DESCRIPTOR_QWORDS],
}

/// Cross-thread handoff from the endpoint writer to the connection-manager worker. The descriptor is
/// copied, not borrowed from the transient endpoint, and the lock is never held across the native call.
static PENDING_PEER_REGISTRATION: Mutex<Option<PendingPeerRegistration>> = Mutex::new(None);
/// Frame task publishes plaintext type-5 here; the connection-manager worker consumes and sends it.
static PENDING_NATIVE_TYPE5_PAYLOAD: Mutex<Option<Vec<u8>>> = Mutex::new(None);
/// Log latch for the type-5 drive (fires on a throttle; log the first several, then quiet).
static TYPE5_DRIVE_LOGS: AtomicU32 = AtomicU32::new(0);
/// Log latch for the native plaintext type-5 send (fires on a throttle; log the first several, then quiet).
static TYPE5_SEND_LOGS: AtomicU32 = AtomicU32::new(0);
/// `0x142406e90` — the type-5 **validator** (DLNW3D connection vtable slot 17), called ONLY from the pump's
/// type-5 dispatch case. The receive-side de-risk hook (`instrument_type5_recv`) fires here iff a delivered
/// type-5 reached the pump. Re-derive after a game update: it's the fn reached by `call [rdi+0x88]` in the
/// pump's type-5 case `0x1424048d4` (reads 4B len then `BeginAuthSession`; see SESSION-DRIVE.md > Q2).
const TYPE5_VALIDATOR_OFFSET: usize = 0x1_4240_6e90 - 0x1_4000_0000;
/// Instruction immediately after `BeginAuthSession`, where `eax` is `EBeginAuthSessionResult`.
const TYPE5_VALIDATOR_RESULT_OFFSET: usize = 0x1_4240_6f2e - 0x1_4000_0000;
const TYPE5_VALIDATOR_RESULT_PROLOGUE: [u8; 5] = [0xA9, 0xFD, 0xFF, 0xFF, 0xFF];
/// Log latch for the type-5 validator hook (fires per delivered type-5; log the first several, then quiet).
static TYPE5_VALIDATOR_LOGS: AtomicU32 = AtomicU32::new(0);
static TYPE5_VALIDATOR_RESULT_LOGS: AtomicU32 = AtomicU32::new(0);
/// Bounded trace for the generic-connection to endpoint delivery bridge.
static PEER_DELIVERY_LOGS: AtomicU32 = AtomicU32::new(0);

/// Adapt the generic connection worker's reassembled-frame callback to the endpoint protocol callback.
///
/// Re-derived from the online-peer fault at `0x142404cc4`: `0x142646c6b` passes four arguments to the
/// descriptor callback, while endpoint adapter `0x142404a00` loads its member from a fifth stack argument.
/// Calling that adapter directly therefore consumed stale stack data (`0x19`) as the member. The worker has
/// already removed the two-byte transport header here, so the remaining first byte is the protocol type.
unsafe extern "win64" fn peer_delivery_bridge(
    framed_payload: *const u8,
    len: u32,
    flag: u8,
    member: usize,
) -> u8 {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
        if framed_payload.is_null() || len == 0 || member == 0 {
            return 0;
        }

        let exe_base = PEER_REGISTER_EXE_BASE.load(Ordering::Relaxed);
        if exe_base == 0 {
            return 0;
        }

        let message_type = framed_payload.read_volatile();
        let payload = framed_payload.add(1);
        let payload_len = len - 1;
        let n = PEER_DELIVERY_LOGS.fetch_add(1, Ordering::Relaxed);
        if n < 16 {
            log::info!(
                "session-probe: peer-delivery bridge #{n} — type={message_type} framed_len={len} \
                 payload_len={payload_len} flag={flag} member={member:#x}"
            );
        }
        let deliver: unsafe extern "win64" fn(u8, *const u8, u32, u8, usize) -> u8 =
            std::mem::transmute(exe_base + ENDPOINT_DELIVERY_ADAPTER_OFFSET);
        deliver(message_type, payload, payload_len, flag, member)
    }))
    .unwrap_or_else(|_| {
        log::error!("session-probe: peer-register delivery bridge panicked; dropping frame");
        0
    })
}

/// endpoint-set latch: `0x1420424d0(rcx=&member+0x130 holder, rdx=&src)`. Reads `endpoint=[rdx]`, then the
/// endpoint's member back-ptr `[endpoint+0x50]`, and latches that member iff its `+0x80` == our peer — so the
/// driver can read the member's live `+0x130` and drive the type-5 send on it. Read-only (no game-state write).
fn latch_type5_peer_member(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
        // SAFETY: ilhook entry registers; rdx = &src holder. Every deref bounds-checked for null before use;
        // `endpoint+0x50` (member back-ptr) and `member+0x80` (peer id) are charted in-object fields.
        let r = &*regs;
        let src = r.rdx as usize;
        if src == 0 {
            return;
        }
        let endpoint = (src as *const usize).read_volatile();
        if endpoint == 0 {
            return;
        }
        let member = ((endpoint + 0x50) as *const usize).read_volatile();
        if member == 0 {
            return;
        }
        let mid = ((member + 0x80) as *const u64).read_volatile();
        capture_peer_registration(endpoint, member, mid);

        let peer = TYPE5_PEER_ID.load(Ordering::Relaxed);
        if peer != 0 && mid == peer && TYPE5_PEER_MEMBER.swap(member, Ordering::Relaxed) != member {
            log::info!(
                "session-probe: type5 — latched peer member {member:#x} (endpoint {endpoint:#x}, +0x80={}) \
                 — will drive the game's type-5 send 0x142404da0 on its live +0x130",
                unseamless_core::diagnostics::peer_tag(mid),
            );
        }
    }));
}

/// Form the remote endpoint's registrar descriptor in process-stable storage. The endpoint constructor
/// `0x1424050c0` lays out its callback descriptor at `endpoint+0x20`; the native builder `0x142641010`
/// confirms the tail's non-contiguous field mapping. Callback four needs an ABI adapter: the endpoint's
/// `0x142404a00` expects five arguments, while the generic connection worker at `0x142646c6b` supplies four.
/// [`peer_delivery_bridge`] splits the protocol type from the reassembled payload and supplies the member.
unsafe fn capture_peer_registration(endpoint: usize, member: usize, peer_id: u64) {
    if !REGISTER_PEER_CONNECTION.load(Ordering::Relaxed)
        || PEER_REGISTER_ATTEMPTED.load(Ordering::Relaxed)
        || peer_id == 0
        || crate::steam::self_steam_id().is_none_or(|self_id| peer_id == self_id)
    {
        return;
    }

    let exe_base = PEER_REGISTER_EXE_BASE.load(Ordering::Relaxed);
    if exe_base == 0
        || unsafe { (endpoint as *const usize).read_volatile() } != exe_base + ENDPOINT_VTABLE_RVA
    {
        return;
    }

    let mut descriptor = [0usize; PEER_DESCRIPTOR_QWORDS];
    for (i, word) in descriptor.iter_mut().take(7).enumerate() {
        *word = unsafe {
            ((endpoint + 0x20 + i * size_of::<usize>()) as *const usize).read_volatile()
        };
    }
    let endpoint_delivery_adapter = descriptor[3];
    for (i, endpoint_offset) in [0x40, 0x48, 0x50, 0x60, 0x68].into_iter().enumerate() {
        descriptor[7 + i] = unsafe {
            ((endpoint + endpoint_offset) as *const usize).read_volatile()
        };
    }
    let callbacks_match = PEER_DESCRIPTOR_CALLBACK_RVAS
        .iter()
        .enumerate()
        .all(|(i, rva)| descriptor[i] == exe_base + rva);
    let endpoint_delivery_matches =
        endpoint_delivery_adapter == exe_base + ENDPOINT_DELIVERY_ADAPTER_OFFSET;
    let is_game_code = |address: usize| {
        address >= exe_base && address.wrapping_sub(exe_base) < 0x0300_0000
    };
    let downstream_callbacks_match = (descriptor[4] == 0 && descriptor[5] == 0)
        || (is_game_code(descriptor[4]) && is_game_code(descriptor[5]));
    let optional_pair_matches = (descriptor[10] == 0) == (descriptor[11] == 0);
    // descriptor+0x30 and +0x48 are the member context used by the two callback groups.
    if !callbacks_match
        || !endpoint_delivery_matches
        || !downstream_callbacks_match
        || descriptor[6] != member
        || descriptor[7] != descriptor[4]
        || descriptor[8] != descriptor[5]
        || descriptor[9] != member
        || !optional_pair_matches
    {
        return;
    }

    let delivery_owner = unsafe { ((member + 0x60) as *const usize).read_volatile() };
    if delivery_owner == 0
        || unsafe { ((delivery_owner + 0xb0) as *const usize).read_volatile() }
            != exe_base + SESSION_MESSAGE_CALLBACK_OFFSET
    {
        return;
    }
    let delivery_enabled = (delivery_owner + 0xb8) as *mut u8;
    let delivery_was = unsafe { delivery_enabled.read_volatile() };
    if delivery_was & 1 == 0 {
        // SAFETY: the callback-pointer guard above identifies the exact session params layout. The native
        // builder writes this byte to 1 at `0x140cb5080`; our reproduced establishment omitted that copy.
        unsafe { delivery_enabled.write_volatile(delivery_was | 1) };
        log::info!(
            "session-probe: peer-register restored session delivery-enable byte \
             [{delivery_owner:#x}+0xb8] {delivery_was:#x}->{:#x} (native params+0x70 value)",
            delivery_was | 1,
        );
    }
    descriptor[3] = peer_delivery_bridge as *const () as usize;

    let pending = PendingPeerRegistration { peer_id, descriptor };
    let mut slot = PENDING_PEER_REGISTRATION.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if slot.is_some() {
        return;
    }
    *slot = Some(pending);
    log::info!(
        "session-probe: peer-register captured descriptor from endpoint {endpoint:#x}, member {member:#x}, \
         peer {} — native-builder field mapping valid; delivery callback bridged {endpoint_delivery_adapter:#x}->{:#x}; callbacks ({:#x}, {:#x}), optional pair ({:#x}, {:#x})",
        unseamless_core::diagnostics::peer_tag(peer_id),
        descriptor[3],
        descriptor[7],
        descriptor[8],
        descriptor[10],
        descriptor[11],
    );
}

/// Armed by `[debug.probes] land_socket_holder`: at the veto-vmethod hook, build a real
/// `SocketManagerHolder@DLNR3D` around the standup connection and land it at `[container+0x708]` — the
/// refcounted DLNR3D wrapper the driven create's `ConnectionRefInfo` loop reads + addrefs. Supersedes the
/// hollow `+0x708` fabrication. See docs/SESSION-DRIVE.md > "SEAM CHARTED".
static LAND_SOCKET_HOLDER: AtomicBool = AtomicBool::new(false);
/// The live `SteamConnection@DLNW3D` the transport-standup built (0 until phase 1 runs). The seam wraps
/// exactly this connection in the holder, so `land_socket_holder` needs `stand_up_transport` on too.
static STANDUP_CONNECTION: AtomicUsize = AtomicUsize::new(0);
/// Resolved absolute address of the `SocketManagerHolder@DLNR3D` ctor `0x1423fb130` (set at install).
static HOLDER_CTOR_FN: AtomicUsize = AtomicUsize::new(0);
/// Resolved absolute address of the game allocator `0x141ebd430` (set at install; reused by the seam).
static GAME_ALLOC_FN: AtomicUsize = AtomicUsize::new(0);
/// `SocketManagerHolder@DLNR3D` ctor (`fn(buf, conn) -> holder`; installs vtable `0x1431fe7e0`, sets the
/// refcount `+0x8 = 0` and stores the wrapped connection at `+0x10`). A 5-instruction leaf.
const HOLDER_CTOR_OFFSET: usize = 0x1_423f_b130 - 0x1_4000_0000;
/// The container heap pointer field (`[container+0x48]`) the game's establish handler allocates the
/// 0x18-byte holder from — use the same heap so the game's own deleter matches on teardown.
const CONTAINER_HEAP_OFF: usize = 0x48;
/// The peer SteamID64 offset on a `SteamConnection@DLNW3D` (`+0x128`, docs/FROMNET-LINK-FINDINGS.md §1b),
/// bound on the creator-built connection before it's wrapped. (NB: `+0x8` is NOT the iface on a
/// creator-built connection — it's a lock-bearing DLNW3D sub-object; do not write it. See the wire step.)
const CONN_PEER_OFF: usize = 0x128;

/// Charted first bytes of the leg-B entry (`0x1423f9bb0`): `40 57` = `push rdi` (redundant REX),
/// `48 83 EC 40` = `sub rsp,0x40`, `48 C7 44 24` = the start of `mov qword [rsp+0x20], -2`. Verified at
/// the resolved address before the fabrication lever is armed — the same anti-drift role
/// [`CREATE_WRAPPER_PROLOGUE`] plays for the initiation hooks. The read-only tracers tolerate a drift
/// (a stale offset just logs the wrong bytes), but fabrication *writes* game memory keyed off `rcx`, so
/// a drifted offset there would scribble a base/capacity into an unknown object — this guard refuses to
/// arm the write unless the entry still looks like leg B. Re-chart per docs/SESSION-DRIVE.md if a game
/// update shifts it.
const LEGB_ENTRY_PROLOGUE: [u8; 10] =
    [0x40, 0x57, 0x48, 0x83, 0xEC, 0x40, 0x48, 0xC7, 0x44, 0x24];

/// Armed by [`install_create_gate_trace`] from `[debug.probes] fabricate_slot_array` (only after the
/// leg-B prologue verifies — see [`LEGB_ENTRY_PROLOGUE`]). When set, the leg-B entry tracer
/// ([`log_legb_entry`]) fabricates the session-slot array if it's still empty — the one write the
/// otherwise read-only tracer performs, kept behind this flag so the default tracer stays a pure
/// observer. See the `[debug.probes] fabricate_slot_array` config flag.
static FABRICATE_SLOT_ARRAY: AtomicBool = AtomicBool::new(false);

/// The effective per-machine rung-3 driver role `(do_create, do_join)`. The create driver (host) and the
/// join driver (joiner) are mutually exclusive per machine, but the seed config is SHARED across both
/// machines — so gating them on the standalone `drive_create`/`drive_join` flags alone forces the
/// shared-seed footgun the two-machine runs kept hitting (flip the seed's flags between the rig apply and
/// the Deck apply, whoever cycles last wins). `auto_session` is already the per-machine role knob
/// (`--auto-session host|join`, written into each machine's pushed config, never the shared seed); it
/// drives the rung-3 role too, exactly as it drives the rung-2 side-channel role. `off` (solo / manual)
/// falls back to the explicit flags so the solo host workflow (seed `drive_create=true`) is unchanged.
///
/// Fork (2026-11-30): the drivers are opt-in only. `auto_session` alone used to arm them, and with them
/// ~28 gate-trace hooks on the game's session code (many without a byte guard); on the ported 2.7.2.0
/// build the host's game then crashed at the title screen 14 s after start (an access violation in game
/// code, docs/PORT-2.7.2.0.md > "Session test 1"). `auto_session` now only picks the role when the shared
/// seed asked for a driver (`drive_create` or `drive_join`), as the upstream rig runs did.
fn rung3_role(config: &Config) -> (bool, bool) {
    let probes = &config.debug.probes;
    // Symmetric-peer mode: BOTH machines take the host role (create+establish, no join). The asymmetric
    // join path conflicts with the establish-built session and crashes the joiner (docs/SESSION-DRIVE.md).
    if probes.symmetric_peer {
        return (true, false);
    }
    if !probes.drive_create && !probes.drive_join {
        return (false, false);
    }
    match config.debug.auto_session {
        AutoSession::Host => (true, false),
        AutoSession::Join => (false, true),
        AutoSession::Off => (probes.drive_create, probes.drive_join),
    }
}

/// Place read-only `jmp-back` tracers on leg-B entry and the 4th create gate when this machine drives
/// a rung-3 session (create or join). No-op otherwise. Best-effort: a failed hook logs and is skipped,
/// never aborts (it's a diagnostic).
fn install_create_gate_trace(config: &Config) {
    // Installs for the joiner too: the join driver needs the same veto-vmethod hook (land_socket_holder,
    // session-established, the online-availability gate patch) the host does.
    let (do_create, do_join) = rung3_role(config);
    if !do_create && !do_join {
        return;
    }
    let exe_base = match unsafe { GetModuleHandleA(PCSTR::null()) } {
        Ok(h) => h.0 as usize,
        Err(e) => {
            log::error!("session-probe: gate-trace — GetModuleHandle(NULL) failed: {e}");
            return;
        }
    };
    // Arm the slot-array fabrication (read by the leg-B tracer) — but only if requested AND the leg-B
    // entry still carries its charted prologue. This must run BEFORE the hook is placed (ilhook
    // overwrites the entry bytes we verify), and gating the write on the prologue keeps a post-update
    // offset drift from turning the fabrication into a stray write at an arbitrary address. The
    // read-only trace installs regardless; only the *write* is withheld on drift.
    if config.debug.probes.fabricate_slot_array {
        let arm = legb_prologue_ok(exe_base + LEGB_ENTRY_OFFSET);
        FABRICATE_SLOT_ARRAY.store(arm, Ordering::Relaxed);
        if !arm {
            log::warn!(
                "session-probe: fabricate_slot_array requested but leg-B entry prologue didn't verify \
                 (offset drifted — game update?); NOT arming the slot-array write. Re-chart per \
                 docs/SESSION-DRIVE.md"
            );
        }
    }
    install_offset_hook("legb-entry", exe_base + LEGB_ENTRY_OFFSET, log_legb_entry);
    install_offset_hook("create-gate4", exe_base + CREATE_GATE4_OFFSET, log_create_gate4);
    // legb-finalize (the post-capacity failure cause). Guarded on its charted bytes because it's a
    // *mid-function* hook — a drifted offset there could relocate the wrong instructions — so unlike the
    // two entry hooks above we skip it on a byte mismatch rather than log wrong data.
    let fin = exe_base + LEGB_FINALIZE_OFFSET;
    if prologue_ok("legb-finalize", fin, &LEGB_FINALIZE_PROLOGUE) {
        install_offset_hook("legb-finalize", fin, log_legb_finalize);
    }
    // legb-finhandle: the fires-always finalize-result read (does leg B reach its tail? what handle?).
    let fh = exe_base + LEGB_FINHANDLE_OFFSET;
    if prologue_ok("legb-finhandle", fh, &LEGB_FINHANDLE_PROLOGUE) {
        install_offset_hook("legb-finhandle", fh, log_legb_finhandle);
    }
    // gate4-helper-ret (Hook A): gate4's read of helper 0x1423fef10's return.
    let ga = exe_base + GATE4_HELPER_RET_OFFSET;
    if prologue_ok("gate4-helper-ret", ga, &GATE4_HELPER_RET_PROLOGUE) {
        install_offset_hook("gate4-helper-ret", ga, log_gate4_helper_ret);
    }
    // gate4-vmethod (Hook B): the Arxan-encoded vmethod's verdict inside the helper — the money datum.
    // The one hook in the helper: it also captures the vmethod's live target (the guard is the whole
    // 18-byte window the hook moves).
    let gb = exe_base + GATE4_VMETHOD_OFFSET;
    if prologue_ok("gate4-vmethod", gb, &GATE4_VMETHOD_PROLOGUE) {
        install_offset_hook("gate4-vmethod", gb, log_gate4_vmethod);
    }
    // Establish-handler bail localizers (only meaningful while drive_establish_handler drives 0x1423f67d0):
    // gate2-ret pins whether the handler bails at the session-established gate (before the builder), and
    // builder-entry fires iff it reaches the real builder. Together they localize the offline bail that the
    // cleanup-reset +0x41/+0x42 flags can't. See docs/SESSION-DRIVE.md > "► NEXT STEP".
    let g2 = exe_base + GATE2_RET_OFFSET;
    if prologue_ok("gate2-ret", g2, &GATE2_RET_PROLOGUE) {
        install_offset_hook("gate2-ret", g2, log_gate2_ret);
    }
    let be = exe_base + BUILDER_ENTRY_OFFSET;
    if prologue_ok("builder-entry", be, &BUILDER_ENTRY_PROLOGUE) {
        install_offset_hook("builder-entry", be, log_builder_entry);
    }
    // add-member reach hook (the live-capture reproduction milestone): fires iff a driven establish
    // reaches SessionSteam vt[26] 0x142401ed0 — the synchronous member-add the writer-trace confirmed.
    // Solo/offline it can only fire if our drivers reproduced the establish chain, so it's the "did we
    // get there" signal. Read-only jmp-back (like leave-session/host-admit — no prologue guard).
    install_offset_hook("add-member", exe_base + ADD_MEMBER_OFFSET, log_add_member);
    // Joiner connection-establish localizers (only meaningful with drive_join): the joiner's [G+0x28]
    // handle comes from the registry's connection-from-blob 0x1423fa290; it returns 0 for our synthesized
    // host, stranding the joiner at TryToJoinSession. join-conn-entry confirms it's called + logs the blob;
    // join-blob-parse fires ONLY if 0x1423fa290 got past its registry-ready + descriptor checks and reached
    // the blob parser 0x1423ff210 — so whether it fires localizes the failure (before vs at the blob parse).
    if do_join {
        install_offset_hook("join-conn-entry", exe_base + JOIN_CONN_CREATE_OFFSET, log_join_conn_entry);
        install_offset_hook("join-blob-parse", exe_base + JOIN_BLOB_PARSE_OFFSET, log_join_blob_parse);
    }
    // leave-session (0x140cb1560): the sole out-of-line writer of lobby_state=OnLeaveSession. Our driven
    // host session forms (protocol=Ingame, player added, warp starts) then is torn down ~2s later. With
    // `suppress_leave` off we install a READ-ONLY hook logging when it fires + its caller (does the teardown
    // route through here, or the inlined twin 0x140cb36ec in the update task?). With `suppress_leave` on we
    // raw-patch its entry to `ret` — the doc's "early-return before the lobby_state=7 write" gate — to see
    // if the host then sticks in Host/Ingame. (A jmp-back hook can't early-return, so suppression is a patch.)
    // Read-only diagnostics: leave-session + teardown-handler both proved NOT on the driven-host reset path
    // (neither fires). The leave-session tracer contends for the same entry bytes as stay_connected's
    // site-A gate (whoever installs first wins; the other degrades with a logged byte-check refusal), so
    // it is gated on `session_probe` — an RE/charting run flips that on and owns the site; a validation
    // run with `drive_create` + `stay_connected` leaves it off and the gate installs cleanly.
    if config.debug.probes.session_probe {
        install_offset_hook("leave-session", exe_base + LEAVE_SESSION_OFFSET, log_leave_session);
    }
    install_offset_hook("teardown-handler", exe_base + TEARDOWN_HANDLER_OFFSET, log_teardown_handler);
    // `suppress_leave` (repurposed): the driven host actually resets via host-setup's OWN final validity
    // gate `0x140de5b80` (reached from `0x140cb5910` via `0x140de3080`), which reads the online-session
    // availability signal (`[0x143d855c8]+0x10` on 2.6.2.0 (not carried over to 2.7.2.0), the item-grey
    // singleton `0x144849de0`) and returns false
    // offline → `0x140cb5910` takes its degraded/reset path `0x140cb69b0`. Bypassing that gate is legitimate
    // for our offline co-op by construction. When armed, patch `0x140de5b80` to `mov al,1; ret` (always
    // "online available") to test whether the host then STICKS in Host/Ingame and the warp into the co-op
    // map completes. Bounded rig experiment.
    if config.debug.probes.suppress_leave {
        let gate = exe_base + HOST_VALIDITY_GATE_OFFSET;
        // Written only over the charted entry (a moved gate would otherwise get three stray bytes).
        if prologue_ok("host-validity gate", gate, &HOST_VALIDITY_GATE_PROLOGUE) {
            match patch_bytes(gate, &[0xB0, 0x01, 0xC3]) {
                Ok(()) => log::info!(
                    "session-probe: host-validity gate 0x140de5b80 FORCED true (mov al,1; ret) — bypassing the \
                     online-availability signal; testing whether the driven host sticks + warps in"
                ),
                Err(e) => log::error!("session-probe: host-validity gate force-patch failed: {e}"),
            }
        } else {
            log::error!(
                "session-probe: host-validity gate NOT forced (its entry does not read as charted); a driven host will reset"
            );
        }
    }
    // veto-field: read [container+0x7c0] at the real veto vmethod's entry (bit 2 = the create gate),
    // and — when `set_create_veto_bit` is armed — write bit 2 set to test the L3 lever.
    SET_CREATE_VETO_BIT.store(config.debug.probes.set_create_veto_bit, Ordering::Relaxed);
    DRIVE_SESSION_ESTABLISHED.store(config.debug.probes.drive_session_established, Ordering::Relaxed);
    SESSION_ESTABLISHED_FN.store(exe_base + SESSION_ESTABLISHED_OFFSET, Ordering::Relaxed);
    // Seam (land_socket_holder): resolve the holder ctor + game allocator so the veto-vmethod hook can
    // build a real SocketManagerHolder at [container+0x708]. The connection it wraps comes from the
    // separate `stand_up_transport` feature (STANDUP_CONNECTION), so both must be enabled together.
    LAND_SOCKET_HOLDER.store(config.debug.probes.land_socket_holder, Ordering::Relaxed);
    HOLDER_CTOR_FN.store(exe_base + HOLDER_CTOR_OFFSET, Ordering::Relaxed);
    GAME_ALLOC_FN.store(exe_base + GAME_ALLOC_OFFSET, Ordering::Relaxed);
    // Drive the establish handler on the HOST role only. It's the host's session-build path; on a joiner
    // (do_join) driving `drive_join` toward Client(6), also driving establish toward Host(3) is the FSM
    // conflict that teardown-crashes the joiner (docs/STATE.md > "Next"; the crash `symmetric_peer` sidestepped
    // by making both hosts). The seed is SHARED across both machines, so a joiner would otherwise inherit the
    // host's `drive_establish_handler = true`; gate it on `do_create` so the per-machine role (auto_session)
    // governs — host establishes, client joins, no fight. `symmetric_peer` (both = host role) still drives it
    // on both, as intended.
    DRIVE_ESTABLISH_HANDLER
        .store(do_create && config.debug.probes.drive_establish_handler, Ordering::Relaxed);
    ESTABLISH_HANDLER_FN.store(exe_base + ESTABLISH_HANDLER_OFFSET, Ordering::Relaxed);
    ADD_PEER_FN.store(exe_base + ADD_PEER_OFFSET, Ordering::Relaxed);
    let vv = exe_base + VETO_VMETHOD_OFFSET;
    if prologue_ok("veto-field", vv, &VETO_VMETHOD_PROLOGUE) {
        install_offset_hook("veto-field", vv, log_veto_field);
    }
}

/// True iff the charted `expected` bytes are present at `addr`. Read-only, byte-at-a-time. The
/// anti-drift guard both the fabrication write (leg-B entry) and the mid-function `legb-finalize` hook
/// gate on — a game update that shifts an offset reads different bytes and withholds the risky action.
fn prologue_ok(name: &str, addr: usize, expected: &[u8]) -> bool {
    // SAFETY: `addr` = live exe base + a charted `.text` offset — inside the mapped, readable image
    // (orders of magnitude larger than the offset). Read-only, no reference over foreign memory.
    let seen: Vec<u8> = (0..expected.len())
        .map(|i| unsafe { ((addr + i) as *const u8).read_volatile() })
        .collect();
    if seen != expected {
        log::warn!("session-probe: {name} at {addr:#x} reads {seen:02x?}, expected {expected:02x?}");
        return false;
    }
    true
}

/// True iff the charted [`LEGB_ENTRY_PROLOGUE`] is present at `addr` (the fabrication-write guard).
fn legb_prologue_ok(addr: usize) -> bool {
    prologue_ok("leg-B entry", addr, &LEGB_ENTRY_PROLOGUE)
}

/// Place one `jmp-back` hook at a resolved address, logging the outcome under the `gate-trace` tag.
fn install_offset_hook(name: &'static str, addr: usize, body: fn(&'static str, *mut Registers)) {
    match place_jmp_back_hook(name, addr, body) {
        Ok(()) => log::info!("session-probe: gate-trace hooked {name} at {addr:#x}"),
        Err(e) => log::error!("session-probe: gate-trace failed to hook {name}: {e}"),
    }
}

/// Place one read-only `jmp-back` hook at a resolved address, `mem::forget`ing the handle (resident
/// for the process lifetime, like every hook here — never unhook a live code path). Outcome logging
/// is the caller's (each hook surface has its own log-line contract); a failure comes back with the
/// ilhook error pre-rendered.
fn place_jmp_back_hook(
    name: &'static str,
    addr: usize,
    body: fn(&'static str, *mut Registers),
) -> Result<(), String> {
    // One hook per entry, and never on top of another hook's jump (see `hook_allowed`).
    // SAFETY: `addr` is a charted code address inside the mapped image; six bytes are read.
    let head: [u8; 6] = std::array::from_fn(|i| unsafe { ((addr + i) as *const u8).read_volatile() });
    let image = (IMAGE.load(Ordering::Relaxed), IMAGE_SIZE.load(Ordering::Relaxed));
    let allowed = hook_allowed(&HOOKED.lock().unwrap_or_else(|e| e.into_inner()), addr, head, image);
    if let Err(why) = allowed {
        log::warn!("session-probe: hook refused — {name} at {addr:#x}: {why}");
        return Err(why.to_string());
    }
    // SAFETY: `addr` is a charted, clean function entry (exe base + a fixed offset; the initiation
    // sites are additionally prologue-verified by their caller); the detour bodies are panic-firewalled
    // and panic-firewalled. Mutating bodies are separately opt-in: leg-B fabrication is prologue-
    // guarded, and peer registration validates the manager/pool layout and runs on its worker thread.
    let hook = unsafe {
        hook_closure_jmp_back(
            addr,
            move |regs: *mut Registers| body(name, regs),
            CallbackOption::None,
            HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            HOOKED.lock().unwrap_or_else(|e| e.into_inner()).push(addr);
            Ok(())
        }
        Err(e) => Err(format!("{e:?}")),
    }
}

/// leave-session tracer: fires when `leave_session 0x140cb1560` runs (the game deciding to end the
/// session). Logs the `CSSessionManager*` (rcx), the current `lobby_state`, and the caller's return
/// address (`[rsp]` at a function-entry hook) so we can chart WHO tears down the driven host. Read-only.
fn log_leave_session(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook hands us the saved registers at the entry; rcx = the CSSessionManager, and [rsp]
        // is the return address the `call` pushed (the caller). All reads are bounded and null-guarded.
        let r = unsafe { &*regs };
        let this = r.rcx as usize;
        let caller = if r.rsp != 0 { unsafe { (r.rsp as *const usize).read_volatile() } } else { 0 };
        let lobby = if this != 0 { unsafe { ((this + 0xc) as *const u32).read_volatile() } } else { 0xffff_ffff };
        log::info!(
            "session-probe: leave-session — 0x140cb1560(this={this:#x}) lobby_state={lobby} caller={caller:#x} \
             (the game is ending the session; caller-ImageBase offset = caller-0x140000000)",
        );
    }));
}

/// add-member reach hook: `0x142401ed0` = `SessionSteam@DLNR3D` vt[26]. Fires iff a driven establish
/// reaches the member-add (the live-capture milestone). Logs the session (rcx), the two handle args
/// (rdx/r8 = the future `member+0x70`/`+0x78`), and the caller so we can confirm it came via the
/// establish-handler chain. Read-only.
fn log_add_member(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: entry registers from ilhook; rcx = the SessionSteam, rdx/r8 = the two handle args,
        // [rsp] = the return address. All reads bounded/null-guarded.
        let r = unsafe { &*regs };
        let session = r.rcx as usize;
        let arg1 = r.rdx as usize;
        let arg2 = r.r8 as usize;
        // Capture the live SessionSteam so the add-peer driver can reach it without the container chain.
        if session != 0 {
            LIVE_SESSION.store(session, Ordering::Relaxed);
        }
        let caller = if r.rsp != 0 { unsafe { (r.rsp as *const usize).read_volatile() } } else { 0 };
        log::info!(
            "session-probe: ★ ADD-MEMBER REACHED — 0x142401ed0(session={session:#x}, arg1={arg1:#x}, \
             arg2={arg2:#x}) caller={caller:#x} — a driven establish reached SessionSteam vt[26]; the \
             member's +0x80 gets the peer SteamID64 (live-capture chain reproduced this far)",
        );
    }));
}

/// add-peer reach hook: `0x142401c30(rcx=session, rdx=peerInfo, r8=key, r9b=flag)`. Fires when the session
/// event-drain dispatches a type-1 (add-peer) event — i.e. the game decided to bring a peer into the
/// session. Logs the session, the peer key it read from `[peerInfo]` and `[key]` (formatted both raw and as
/// a SteamID64 tag, so we can see which field carries the identity), the flag, and the caller. Read-only.
/// On the host, this firing for the Deck's SteamID means the producer works and the remaining gap is the
/// handshake pump; its NOT firing for the Deck means the add-peer event was never posted for it.
fn log_add_peer(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers. rcx=session, rdx=peerInfo (a small stack struct), r8=key (ptr to a
        // resolved key), r9b=flag, [rsp]=return addr. peerInfo[0]/key[0] are single bounded qword reads,
        // null-guarded; we only read scalars and log them, never deref deeper.
        let r = unsafe { &*regs };
        let session = r.rcx as usize;
        let peer_info = r.rdx as usize;
        let key = r.r8 as usize;
        let pi0 = if peer_info != 0 { unsafe { (peer_info as *const u64).read_volatile() } } else { 0 };
        let key0 = if key != 0 { unsafe { (key as *const u64).read_volatile() } } else { 0 };
        let flag = r.r9 as u8;
        let caller = if r.rsp != 0 { unsafe { (r.rsp as *const usize).read_volatile() } } else { 0 };
        log::info!(
            "session-probe: ★ ADD-PEER — 0x142401c30(session={session:#x}, peerInfo={peer_info:#x}, key={key:#x}, \
             flag={flag}) [peerInfo]=({}) [key]=({}) caller={caller:#x} — the session is \
             bringing a peer in; if the id is the Deck's, the natural producer works",
            unseamless_core::diagnostics::peer_tag(pi0),
            unseamless_core::diagnostics::peer_tag(key0),
        );
    }));
}

/// Registry connection-from-blob `0x1423fa290(registry, descriptor, blob_begin, blob_len)` — the joiner's
/// [G+0x28] handle source. Hooked read-only to confirm it's called and log the blob range.
const JOIN_CONN_CREATE_OFFSET: usize = 0x1_423f_a290 - 0x1_4000_0000;
/// Blob parser `0x1423ff210(conn, blob_begin, blob_len, arg)` — reached only if `0x1423fa290` passed its
/// registry-ready + descriptor checks + created the connection. Whether it fires localizes the failure.
const JOIN_BLOB_PARSE_OFFSET: usize = 0x1_423f_f210 - 0x1_4000_0000;

/// join-conn-entry tracer: `0x1423fa290(rcx=registry, rdx=descriptor, r8=blob_begin, r9d=blob_len)`.
fn log_join_conn_entry(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; args are by-value / bounded reads, all logged not derefed deeply.
        let r = unsafe { &*regs };
        log::info!(
            "session-probe: join-conn-entry — 0x1423fa290(registry={:#x}, descriptor={:#x}, blob_begin={:#x}, \
             blob_len={}) — the joiner's [G+0x28] handle source (returns 0 => joiner stuck at TryToJoinSession)",
            r.rcx,
            r.rdx,
            r.r8,
            r.r9 as u32,
        );
    }));
}

/// join-blob-parse tracer: `0x1423ff210(rcx=conn, rdx=blob_begin, r8d=blob_len, r9d=arg)`. If this fires, the
/// connection WAS created (0x1423fa290's earlier checks passed) and the failure (if any) is at/after the blob
/// parse; if it never fires, the failure is earlier (registry-ready or descriptor validation).
fn log_join_blob_parse(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; conn+0x58 is a bounded read, null-guarded.
        let r = unsafe { &*regs };
        let conn = r.rcx as usize;
        let c58 = if conn != 0 { unsafe { ((conn + 0x58) as *const usize).read_volatile() } } else { 0 };
        log::info!(
            "session-probe: join-blob-parse REACHED — 0x1423ff210(conn={conn:#x}, blob_begin={:#x}, \
             blob_len={}, arg={}); [conn+0x58]={c58:#x} (connection WAS created; failure is at/after the parse)",
            r.rdx,
            r.r8 as u32,
            r.r9 as u32,
        );
    }));
}

// --- Host-side admit / roster observation (read-only) -------------------------------------------
//
// The receiving (host) machine's inbound path, charted 2026-07-04 (docs/SESSION-DRIVE.md > "HOST-SIDE
// ADMIT/ROSTER"). The socket-manager worker thread `0x142644b70` drains ISteamNetworking006 packets;
// for a datagram whose sender SteamID64 matches no existing connection it calls the **admit-new-peer**
// helper `0x142644de0(this=socketmgr, sender=rdx, buf=r8, msgSize=r9d)` — which admits the peer only if
// the datagram is a real DLNW3D SYN (size + control-type gate). Separately, the session-update task
// promotes drained connection messages into `players` (the roster) via `0x140cb5fe0(this=CSSessionManager,
// msg=rdx)` — the append happens (no offline gate) when the peer isn't already a `players` entry,
// `lobby_state==Host`, and it's not us. Hooking both read-only tells us, on a two-machine run, whether the
// joiner's game-P2P reaches the host's admit path at all (and with what packet shape), and whether a
// roster-add is ever attempted. Pure observers — they log and jmp back, never touch the args.
/// Host admit-new-peer helper `0x142644de0` (socket-manager worker thread; sender SteamID64 in rdx).
const HOST_ADMIT_OFFSET: usize = 0x1_4264_4de0 - 0x1_4000_0000;
/// Session-layer roster-add `0x140cb5fe0` (main-thread update task; `msg` in rdx, `CSSessionManager` in rcx).
const HOST_ROSTER_ADD_OFFSET: usize = 0x1_40cb_5fe0 - 0x1_4000_0000;
/// Admit gate-c result `0x142644e7d` (`test eax,eax` right after `call [socketmgr+0x40]`): the identity
/// callback's verdict — `eax==0` accepts, non-zero rejects. Localizes whether a SYN that reached the admit
/// entry passes the one identity-keyed gate.
const HOST_ADMIT_GATEC_OFFSET: usize = 0x1_4264_4e7d - 0x1_4000_0000;
/// Admit SUCCESS `0x142644e94` (past all gates): the host is creating a connection object for the new peer
/// (`call [socketmgr_vtable+8]`). If this fires, the host ADMITTED the joiner — a host-side connection exists.
const HOST_ADMIT_SUCCESS_OFFSET: usize = 0x1_4264_4e94 - 0x1_4000_0000;
/// Socket-manager worker-thread P2P drain loop `0x142644b70` (`this=socketmgr` in rcx). Hooking its entry
/// confirms the worker actually runs offline and reveals the channel it reads (`[this+0x50]`) + how many
/// connections it services (`([this+0xc0]-[this+0xb8])/entry`) — the linchpin for whether a joiner SYN on
/// our probe channel is even seen. Throttled (the loop runs every worker tick).
const HOST_WORKER_DRAIN_OFFSET: usize = 0x1_4264_4b70 - 0x1_4000_0000;
/// Connection-retire event dispatch inside `0x142645180`: `rdi=connection`, `rsi=peer_id`,
/// `rbp=reason`. It fires immediately before the manager removes the connection through `0x142644ed0`.
const PEER_CONNECTION_RETIRE_OFFSET: usize = 0x1_4264_5269 - 0x1_4000_0000;
/// Throttle for [`log_host_worker_drain`] — the drain loop fires every worker tick, so log only the first
/// few to confirm it runs + capture the channel, then go silent.
static WORKER_DRAIN_LOGS: AtomicU32 = AtomicU32::new(0);
static PEER_CONNECTION_RETIRE_LOGS: AtomicU32 = AtomicU32::new(0);
/// The exe base, latched at `install_host_accept_trace`, so [`log_host_admit`] can convert the live
/// member-resolve pointers into RVAs to name them (is `[S+0x168]` the stub `0x142401eb0`, or a real lookup?).
static ADMIT_EXE_BASE: AtomicUsize = AtomicUsize::new(0);
/// Throttle for the S-chain detail in [`log_host_admit`] — the admit fires on every retried SYN, so log the
/// member-manager/lookup/collection dump only the first few times, then let the plain admit line stand alone.
static ADMIT_SCHAIN_LOGS: AtomicU32 = AtomicU32::new(0);
/// The stub `0x142401eb0` (`mov eax,1; ret`, always "not found"). If the live `[S+0x168]` lookup vmethod
/// equals this RVA, aim-sheet lever 3a (register a member) is inert and we need a fuller service/context
/// init (lever 3b). Charted 2026-07-04 (SESSION-DRIVE.md > host-side admit); confirmed real-vs-stub live here.
const MEMBER_LOOKUP_STUB_RVA: usize = 0x1_4240_1eb0 - 0x1_4000_0000;
/// The real member-resolve `0x14263dcb0` (`[socketmgr+0x40]`) — sanity-check the callback we deref through.
const MEMBER_RESOLVE_RVA: usize = 0x1_4263_dcb0 - 0x1_4000_0000;

/// host-admit tracer: `0x142644de0(rcx=socketmgr, rdx=senderSteamID64, r8=buf, r9d=msgSize)`. Fires on the
/// worker thread when a datagram from an UNKNOWN peer reaches the admit path — so it firing at all means the
/// joiner's game-P2P crossed to the host's game layer; the size tells us whether it's a real 14-byte SYN
/// (admitted) or our raw probe ping (rejected by the shape gate).
fn log_host_admit(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rdx/r9d are by-value scalars (sender id, size), logged not derefed.
        let r = unsafe { &*regs };
        if REGISTER_PEER_CONNECTION.load(Ordering::Relaxed) {
            PEER_INBOUND_SEEN_ID.store(r.rdx, Ordering::Relaxed);
        }
        log::info!(
            "session-probe: host-admit — 0x142644de0 admit-new-peer from sender {} (msgSize={}) \
             — the joiner's game-P2P REACHED the host admit path (size 14 => real SYN; else rejected by the shape gate)",
            unseamless_core::diagnostics::peer_tag(r.rdx),
            r.r9 as u32,
        );
        // ★ REAL-VS-STUB probe (aim-sheet lever 3a gate, 2026-07-06): at admit entry rcx = socketmgr = mgr,
        // so we can walk the member-resolve chain the gate rejects on and name its pieces by RVA. Answers:
        // is the lookup vmethod `[S+0x168]` a REAL lookup over the collection, or the stub 0x142401eb0 (which
        // makes registering a member inert)? And is the collection actually empty? Throttled to the first few.
        let n = ADMIT_SCHAIN_LOGS.fetch_add(1, Ordering::Relaxed);
        if n >= 4 {
            return;
        }
        let base = ADMIT_EXE_BASE.load(Ordering::Relaxed);
        let mgr = r.rcx as usize;
        // SAFETY: mgr = socketmgr (rcx at entry). `+0x40` (resolve cb), `+0x48` (context S) are in-bounds
        // fields; S's `+0x168` (lookup vmethod ptr), `+0x98`/`+0xa0` (collection begin/end), `+0x170`
        // (collection root) are the charted ManagerImpl fields. Every deref null-guarded; read-only.
        let rva = |p: usize| if base != 0 && p >= base { p - base } else { usize::MAX };
        unsafe {
            let rd = |p: usize| (p as *const usize).read_volatile();
            if mgr == 0 {
                return;
            }
            let resolve_cb = rd(mgr + 0x40);
            let s = rd(mgr + 0x48);
            if s == 0 {
                log::info!(
                    "session-probe: host-admit S-chain #{n} — mgr={mgr:#x} resolve_cb rva={:#x} (want {MEMBER_RESOLVE_RVA:#x}); S=[mgr+0x48] is NULL",
                    rva(resolve_cb)
                );
                return;
            }
            let lookup_fn = rd(s + 0x168);
            let begin = rd(s + 0x98);
            let end = rd(s + 0xa0);
            let root = rd(s + 0x170);
            let lookup_rva = rva(lookup_fn);
            let is_stub = lookup_rva == MEMBER_LOOKUP_STUB_RVA;
            let coll_bytes = end.saturating_sub(begin);
            log::info!(
                "session-probe: ★ host-admit S-chain #{n} — mgr={mgr:#x} resolve_cb rva={:#x}(want {MEMBER_RESOLVE_RVA:#x}) \
                 S=[mgr+0x48]={s:#x} lookup[S+0x168] rva={lookup_rva:#x} => {} | collection[S+0x98..0xa0]={begin:#x}..{end:#x} \
                 span={coll_bytes:#x}B ({}) root[S+0x170]={root:#x} — {}",
                rva(resolve_cb),
                if is_stub {
                    "STUB 0x142401eb0 (always not-found)"
                } else {
                    "REAL lookup"
                },
                if coll_bytes == 0 {
                    "EMPTY"
                } else {
                    "has members"
                },
                if is_stub {
                    "⇒ lever 3a INERT: registering a member won't help; need a fuller service/context init (3b)"
                } else {
                    "⇒ lever 3a VIABLE: register the peer in [S+0x170]/[S+0x98] and the resolve should find it"
                },
            );
        }
    }));
}

/// host-roster-add tracer: `0x140cb5fe0(rcx=CSSessionManager, rdx=connectionMessage)`. Fires per drained
/// connection message on the update task; logs the live `players` count (`([G+0x80]-[G+0x78])/0x100`) and
/// `lobby_state` so a growth from 1→2 is visible right at the append site.
fn log_host_roster_add(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rcx = CSSessionManager. `+0x78/+0x80` (players vector first/last) and
        // `+0xc` (lobby_state) are in-bounds fields; all reads null-guarded.
        let r = unsafe { &*regs };
        let g = r.rcx as usize;
        let (count, lobby) = if g != 0 {
            unsafe {
                let first = ((g + 0x78) as *const usize).read_volatile();
                let last = ((g + 0x80) as *const usize).read_volatile();
                let count = if last >= first && first != 0 { (last - first) / 0x100 } else { 0 };
                (count, ((g + 0xc) as *const u32).read_volatile())
            }
        } else {
            (0, 0xffff_ffff)
        };
        log::info!(
            "session-probe: host-roster-add — 0x140cb5fe0(msg={:#x}) on CSSessionManager={g:#x} \
             players_count={count} lobby_state={lobby} (a remote peer becoming a roster entry grows this 1->2)",
            r.rdx,
        );
    }));
}

/// Throttle for [`log_host_admit_gatec`] — a rejected SYN retries every ~2s, so cap the verdict logging.
static ADMIT_GATEC_LOGS: AtomicU32 = AtomicU32::new(0);
/// Armed by `[debug.probes] force_gatec_accept`: force the host admit gate-c verdict to ACCEPT (rax=0) so an
/// inbound not-yet-a-member peer's SYN passes the gate that otherwise rejects it. Set at install.
static FORCE_GATEC_ACCEPT: AtomicBool = AtomicBool::new(false);

/// host-admit-gate-c tracer: `0x142644e7d` (`test eax,eax` after the identity callback). `eax==0` => the
/// gate ACCEPTS and admit proceeds; non-zero => REJECT (the identity-keyed offline wall, if any). When
/// `force_gatec_accept` is armed it also **writes `rax=0`** (every call, ahead of the log throttle) so the
/// following `test eax,eax; jne reject` falls through to ACCEPT — the joiner-admit lever. Throttled logging.
fn log_host_admit_gatec(_name: &'static str, regs: *mut Registers) {
    // SAFETY: ilhook entry registers; capture the callback's real verdict (low 32 of rax) before any force.
    let orig = unsafe { (*regs).rax as u32 };
    let forced = FORCE_GATEC_ACCEPT.load(Ordering::Relaxed);
    if forced {
        // SAFETY: writing rax=0 into the saved context; ilhook restores it before the stolen `test eax,eax`,
        // so the gate sees ACCEPT. Done on every call (not throttled) so every retried SYN is accepted.
        unsafe { (*regs).rax = 0 };
    }
    let n = ADMIT_GATEC_LOGS.fetch_add(1, Ordering::Relaxed);
    if n >= 6 {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        log::info!(
            "session-probe: host-admit-gate-c #{n} — identity callback [socketmgr+0x40] returned {orig} \
             ({}){} — 0 ACCEPTS (admit proceeds), non-zero REJECTS the new peer",
            if orig == 0 { "ACCEPT" } else { "REJECT" },
            if forced {
                " -> FORCED to ACCEPT (rax=0)"
            } else {
                ""
            },
        );
    }));
}

/// host-admit-success tracer: `0x142644e94` (past all admit gates). If this fires the host is CREATING a
/// connection object for the joiner — the host admitted us. The decisive signal that the joiner's SYN
/// produced a real host-side connection (the step before it can become a `players` roster entry).
fn log_host_admit_success(_name: &'static str, _regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        log::info!(
            "session-probe: host-admit-SUCCESS — 0x142644e94 the host is CREATING a connection for the \
             admitted peer (all admit gates passed; a host-side connection now exists — the step before roster)",
        );
    }));
}

/// Host-worker callback: `0x142644b70(rcx=socketmgr)`. It remains a throttled observer unless the
/// independent peer-registration flag is armed; then it first attempts the guarded one-shot registrar
/// call on this owning worker thread. The observer reports the channel and active connection vector.
fn log_host_worker_drain(_name: &'static str, regs: *mut Registers) {
    let sm = unsafe { (&*regs).rcx as usize };
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
        log_native_peer_descriptor(sm);
        try_send_native_type5_on_worker();
        try_register_peer_connection(sm);
    }));

    let n = WORKER_DRAIN_LOGS.fetch_add(1, Ordering::Relaxed);
    // Dump the first few ticks (startup, table empty) AND periodically thereafter (~every 300 worker ticks)
    // so the table state is captured AFTER the peer connects + starts sending type-5s — the moment that
    // matters for path B. Hard-capped so a long session doesn't flood the log.
    if n > 9000 || !(n < 3 || n.is_multiple_of(300)) {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rcx = socketmgr. `+0x50` (channel), `+0xb8/+0xc0` (connection
        // vector begin/end) are in-bounds fields; all reads null-guarded.
        let (channel, begin, end) = if sm != 0 {
            unsafe {
                (
                    ((sm + 0x50) as *const i32).read_volatile(),
                    ((sm + 0xb8) as *const usize).read_volatile(),
                    ((sm + 0xc0) as *const usize).read_volatile(),
                )
            }
        } else {
            (-1, 0, 0)
        };
        // The connection vector is an array of `SteamConnection*` (8-byte stride), each keyed at `[conn+0x138]`
        // == the peer SteamID64 (charted from recv 0x142644b70's search loop). Report the entry count + walk
        // each entry's vtable + key, so a two-machine run shows EMPIRICALLY whether the table is empty (why
        // recv falls to admit) and, once we register, what a valid entry looks like. This is the path-B target.
        let span = end.saturating_sub(begin);
        let count = if begin != 0 && end >= begin && span.is_multiple_of(8) { span / 8 } else { usize::MAX };
        log::info!(
            "session-probe: host-worker-drain #{n} — 0x142644b70 socketmgr={sm:#x} reads channel={channel} \
             conn_table[sm+0xb8..0xc0]={begin:#x}..{end:#x} entries={} (worker RUNS offline; recv delivers to a \
             table entry whose [conn+0x138]==senderID, else falls to admit)",
            if count == usize::MAX {
                -1i64
            } else {
                count as i64
            },
        );
        // Walk the table entries (bounded to 32) — the empirical picture of what's registered.
        if count != usize::MAX && count > 0 && count <= 32 {
            unsafe {
                let mut slot = begin;
                let mut i = 0usize;
                while slot < end {
                    let conn = (slot as *const usize).read_volatile();
                    let (vt, key) = if conn != 0 {
                        (
                            (conn as *const usize).read_volatile(),
                            ((conn + 0x138) as *const u64).read_volatile(),
                        )
                    } else {
                        (0, 0)
                    };
                    log::info!(
                        "session-probe:   conn-table[{i}] @{slot:#x} -> conn={conn:#x} vtable={vt:#x} [conn+0x138](key)={}",
                        unseamless_core::diagnostics::peer_tag(key),
                    );
                    slot += 8;
                    i += 1;
                }
            }
        }
        // The PENDING-connection queue [sm+0xd8..0xe0] (0x80-byte entries) that 0x142644fa0 drains + promotes
        // into the table — the game's natural registrar. A non-empty pending queue means a register is in
        // flight; empty means nothing is queued to become a connection.
        unsafe {
            let pbegin = ((sm + 0xd8) as *const usize).read_volatile();
            let pend = ((sm + 0xe0) as *const usize).read_volatile();
            let has_pending = ((sm + 0xf0) as *const u8).read_volatile();
            let pspan = pend.saturating_sub(pbegin);
            log::info!(
                "session-probe:   pending-queue[sm+0xd8..0xe0]={pbegin:#x}..{pend:#x} span={pspan:#x}B (0x80B entries) has_pending[sm+0xf0]={has_pending} \
                 (0x142644fa0 drains this into the conn table — the natural registrar)",
            );
        }
    }));
}

/// Observe why the manager retires a registered peer connection. The event's second qword is preserved
/// in `rbp` by `0x142645180` before it marks and removes the connection. A timeout for the connection this
/// probe registered clears its liveness signal and re-arms the guarded registrar for a later fresh packet.
fn log_peer_connection_retire(_name: &'static str, regs: *mut Registers) {
    let n = PEER_CONNECTION_RETIRE_LOGS.fetch_add(1, Ordering::Relaxed);
    if n >= 8 {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let r = unsafe { &*regs };
        let reason_name = match r.rbp {
            4 => "Steam P2P timeout (remote not responding)",
            _ => "unclassified",
        };
        log::info!(
            "session-probe: peer-register RETIRE event — connection={:#x}, peer={}, reason={:#x} ({reason_name}); \
             manager will remove it through 0x142644ed0",
            r.rdi,
            unseamless_core::diagnostics::peer_tag(r.rsi),
            r.rbp,
        );
        if r.rbp == 4
            && REGISTERED_PEER_CONNECTION
                .compare_exchange(r.rdi as usize, 0, Ordering::AcqRel, Ordering::Relaxed)
                .is_ok()
        {
            PEER_INBOUND_SEEN_ID.store(0, Ordering::Relaxed);
            PEER_REGISTER_ATTEMPTED.store(false, Ordering::Release);
            log::info!(
                "session-probe: peer-register re-armed after timeout; waiting for a fresh inbound datagram"
            );
        }
    }));
}

/// Run the one mutating experiment at the receive manager's worker entry. Every object/vector check
/// happens before the latch flips. A successful connection can retry only after its own timeout hook sees
/// retirement and a fresh inbound datagram restores peer liveness.
unsafe fn try_register_peer_connection(manager: usize) {
    if !REGISTER_PEER_CONNECTION.load(Ordering::Relaxed)
        || PEER_REGISTER_ATTEMPTED.load(Ordering::Relaxed)
        || PEER_NATIVE_DESCRIPTOR_READY.load(Ordering::Acquire)
        || manager == 0
    {
        return;
    }
    let pending = {
        let slot = PENDING_PEER_REGISTRATION.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *slot
    };
    let Some(pending) = pending else { return };
    if PEER_INBOUND_SEEN_ID.load(Ordering::Relaxed) != pending.peer_id {
        return;
    }

    let exe_base = PEER_REGISTER_EXE_BASE.load(Ordering::Relaxed);
    let register_fn = PEER_REGISTER_FN.load(Ordering::Relaxed);
    if exe_base == 0
        || register_fn == 0
        || pending.descriptor[3] != peer_delivery_bridge as *const () as usize
        || unsafe { (manager as *const usize).read_volatile() }
            != exe_base + CONNECTION_MANAGER_VTABLE_RVA
    {
        return;
    }

    let free_begin = unsafe { ((manager + 0x90) as *const usize).read_volatile() };
    let free_end = unsafe { ((manager + 0x98) as *const usize).read_volatile() };
    let active_begin = unsafe { ((manager + 0xb8) as *const usize).read_volatile() };
    let active_end = unsafe { ((manager + 0xc0) as *const usize).read_volatile() };
    let Some(free_count) = pointer_vector_count(free_begin, free_end, 32) else { return };
    let Some(active_count) = pointer_vector_count(active_begin, active_end, 32) else { return };

    for i in 0..active_count {
        let connection = unsafe {
            ((active_begin + i * size_of::<usize>()) as *const usize).read_volatile()
        };
        if connection != 0
            && unsafe { ((connection + 0x138) as *const u64).read_volatile() } == pending.peer_id
        {
            if !PEER_REGISTER_SKIP_LOGGED.swap(true, Ordering::Relaxed) {
                log::info!(
                    "session-probe: peer-register skipped — manager {manager:#x} already has active connection \
                     {connection:#x} for peer {}; retained descriptor will remain eligible if it retires",
                    unseamless_core::diagnostics::peer_tag(pending.peer_id),
                );
            }
            return;
        }
    }
    PEER_REGISTER_SKIP_LOGGED.store(false, Ordering::Relaxed);
    if free_count == 0 {
        return;
    }

    let selected = unsafe { ((free_end - size_of::<usize>()) as *const usize).read_volatile() };
    if selected == 0
        || unsafe { (selected as *const usize).read_volatile() }
            != exe_base + STEAM_CONNECTION_VTABLE_RVA
        || unsafe { ((selected + 0x18) as *const usize).read_volatile() } != manager
        || unsafe { ((selected + 0x138) as *const u64).read_volatile() } != 0
    {
        return;
    }

    if PEER_REGISTER_ATTEMPTED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
        .is_err()
    {
        return;
    }
    let mode_a = unsafe { ((manager + 0x61) as *const u8).read_volatile() };
    let mode_b = unsafe { ((manager + 0x62) as *const u8).read_volatile() };
    log::info!(
        "session-probe: peer-register ATTEMPT — 0x142643cc0(manager={manager:#x}, peer={}, descriptor=stable) \
         on worker thread; free={free_count}, active={active_count}, selected={selected:#x}, modes=({mode_a},{mode_b})",
        unseamless_core::diagnostics::peer_tag(pending.peer_id),
    );

    let register: extern "win64" fn(usize, u64, *const usize) -> usize =
        unsafe { std::mem::transmute(register_fn) };
    let connection = register(manager, pending.peer_id, pending.descriptor.as_ptr());

    let free_after_end = unsafe { ((manager + 0x98) as *const usize).read_volatile() };
    let active_after_end = unsafe { ((manager + 0xc0) as *const usize).read_volatile() };
    let free_after = pointer_vector_count(free_begin, free_after_end, 32);
    let active_after = pointer_vector_count(active_begin, active_after_end, 32);
    let appended = if active_after_end >= active_begin + size_of::<usize>() {
        unsafe { ((active_after_end - size_of::<usize>()) as *const usize).read_volatile() }
    } else {
        0
    };
    let (vtable, owner, key) = if connection != 0 {
        (
            unsafe { (connection as *const usize).read_volatile() },
            unsafe { ((connection + 0x18) as *const usize).read_volatile() },
            unsafe { ((connection + 0x138) as *const u64).read_volatile() },
        )
    } else {
        (0, 0, 0)
    };
    let success = connection == selected
        && free_after == Some(free_count - 1)
        && active_after == Some(active_count + 1)
        && appended == connection
        && vtable == exe_base + STEAM_CONNECTION_VTABLE_RVA
        && owner == manager
        && key == pending.peer_id;
    if success {
        REGISTERED_PEER_CONNECTION.store(connection, Ordering::Release);
        log::info!(
            "session-probe: peer-register SUCCESS — connection={connection:#x}, free {free_count}->{}, \
             active {active_count}->{}, appended={appended:#x}, vtable={vtable:#x}, owner={owner:#x}, peer={} \
             (worker-thread registrar acceptance predicate passed)",
            free_after.unwrap_or(usize::MAX),
            active_after.unwrap_or(usize::MAX),
            unseamless_core::diagnostics::peer_tag(key),
        );
    } else {
        log::error!(
            "session-probe: peer-register FAILED — returned={connection:#x} selected={selected:#x}, \
             free {free_count}->{free_after:?}, active {active_count}->{active_after:?}, appended={appended:#x}, \
             vtable={vtable:#x}, owner={owner:#x}, key={}",
            unseamless_core::diagnostics::peer_tag(key),
        );
    }
}

/// Capture the descriptor copied into a native connection for our peer. `0x1426465a0` stores the
/// twelve-word descriptor at `connection+0x28`; unlike the endpoint's high-level bundle, this is the
/// exact lower-level callback contract consumed by the generic receive worker.
unsafe fn log_native_peer_descriptor(manager: usize) {
    if PEER_NATIVE_DESCRIPTOR_LOGGED.load(Ordering::Relaxed) || manager == 0 {
        return;
    }
    let pending = {
        let slot = PENDING_PEER_REGISTRATION
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *slot
    };
    let Some(pending) = pending else { return };
    let active_begin = unsafe { ((manager + 0xb8) as *const usize).read_volatile() };
    let active_end = unsafe { ((manager + 0xc0) as *const usize).read_volatile() };
    let Some(active_count) = pointer_vector_count(active_begin, active_end, 32) else {
        return;
    };
    let registered = REGISTERED_PEER_CONNECTION.load(Ordering::Relaxed);
    for index in 0..active_count {
        let connection = unsafe {
            ((active_begin + index * size_of::<usize>()) as *const usize).read_volatile()
        };
        if connection == 0
            || connection == registered
            || unsafe { ((connection + 0x138) as *const u64).read_volatile() } != pending.peer_id
        {
            continue;
        }
        let mut descriptor = [0usize; PEER_DESCRIPTOR_QWORDS];
        for (word_index, word) in descriptor.iter_mut().enumerate() {
            *word = unsafe {
                ((connection + 0x28 + word_index * size_of::<usize>()) as *const usize)
                    .read_volatile()
            };
        }
        let retained = unsafe { retain_native_peer_descriptor(pending.peer_id, descriptor) };
        if !PEER_NATIVE_DESCRIPTOR_LOGGED.swap(true, Ordering::Relaxed) {
            log::info!(
                "session-probe: peer-register native descriptor — connection={connection:#x} \
                 peer={} retained={retained} words=[{}]",
                unseamless_core::diagnostics::peer_tag(pending.peer_id),
                descriptor_words(&descriptor),
            );
        }
        return;
    }
}

/// Validate and retain the game's own lower-level descriptor. Its context is a session-owned
/// `FsdpConnection`, whose plaintext send method also becomes the type-5 producer.
unsafe fn retain_native_peer_descriptor(
    peer_id: u64,
    descriptor: [usize; PEER_DESCRIPTOR_QWORDS],
) -> bool {
    let exe_base = PEER_REGISTER_EXE_BASE.load(Ordering::Relaxed);
    let context = descriptor[6];
    if exe_base == 0
        || context == 0
        || unsafe { (context as *const usize).read_volatile() }
            != exe_base + FSDP_CONNECTION_VTABLE_RVA
    {
        return false;
    }
    let mut retained = false;
    {
        let mut slot = PENDING_PEER_REGISTRATION
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(pending) = slot.as_mut()
            && pending.peer_id == peer_id
        {
            pending.descriptor = descriptor;
            retained = true;
        }
    }
    if retained || TYPE5_PEER_ID.load(Ordering::Relaxed) == peer_id {
        PEER_NATIVE_FSDP_CONNECTION.store(context, Ordering::Release);
        PEER_NATIVE_DESCRIPTOR_READY.store(true, Ordering::Release);
    }
    retained
}

/// Consume one frame-task-published type-5 payload on the connection manager's worker thread. This is
/// the native ownership boundary for `FsdpConnection`; its lower transport pointer can be cleared during
/// teardown, so a frame-thread call races and is unsafe.
unsafe fn try_send_native_type5_on_worker() {
    let payload = {
        let mut slot = PENDING_NATIVE_TYPE5_PAYLOAD
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        slot.take()
    };
    let Some(payload) = payload else { return };
    let context = PEER_NATIVE_FSDP_CONNECTION.load(Ordering::Acquire);
    let exe_base = PEER_REGISTER_EXE_BASE.load(Ordering::Relaxed);
    let state = if context != 0 {
        unsafe { ((context + 0x78) as *const u32).read_volatile() }
    } else {
        0
    };
    let ready = context != 0
        && exe_base != 0
        && unsafe { (context as *const usize).read_volatile() }
            == exe_base + FSDP_CONNECTION_VTABLE_RVA
        && unsafe { ((context + 0x10) as *const usize).read_volatile() } != 0;
    let ready = ready && state == 3;
    if !ready {
        let mut slot = PENDING_NATIVE_TYPE5_PAYLOAD
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *slot = Some(payload);
        return;
    }
    let send: extern "win64" fn(usize, *const u8, u32, u8) -> u8 =
        unsafe { std::mem::transmute(exe_base + FSDP_PLAINTEXT_SEND_OFFSET) };
    let ok = send(context, payload.as_ptr(), payload.len() as u32, 0);
    let n = TYPE5_SEND_LOGS.fetch_add(1, Ordering::Relaxed);
    if n < 16 {
        log::info!(
            "session-probe: type5-native — worker FsdpConnection {context:#x} sent {}B plaintext \
             type-5 to peer {} = {ok} at state={state} (native encoder owns route + transport framing)",
            payload.len(),
            unseamless_core::diagnostics::peer_tag(TYPE5_PEER_ID.load(Ordering::Relaxed)),
        );
    }
}

/// Observe the exact descriptor passed to the generic connection initializer. At this entry `rcx` is
/// `connection+0x20` and `rdx` points at the twelve-word descriptor that will be copied to `connection+0x28`.
fn log_peer_connection_init(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
        let r = &*regs;
        let connection_body = r.rcx as usize;
        let descriptor_ptr = r.rdx as usize;
        if connection_body < 0x20 || descriptor_ptr == 0 {
            return;
        }
        let n = PEER_CONNECTION_INIT_LOGS.fetch_add(1, Ordering::Relaxed);
        if n >= 12 {
            return;
        }
        let connection = connection_body - 0x20;
        let peer_id = ((connection + 0x138) as *const u64).read_volatile();
        let mut descriptor = [0usize; PEER_DESCRIPTOR_QWORDS];
        for (word_index, word) in descriptor.iter_mut().enumerate() {
            *word = ((descriptor_ptr + word_index * size_of::<usize>()) as *const usize)
                .read_volatile();
        }
        let is_probe = descriptor[3] == peer_delivery_bridge as *const () as usize;
        let source = if is_probe { "probe" } else { "native" };
        let retained = !is_probe && retain_native_peer_descriptor(peer_id, descriptor);
        log::info!(
            "session-probe: peer-connection-init #{n} source={source} connection={connection:#x} \
             peer={} modes=({},{}) retained={retained} descriptor=[{}]",
            unseamless_core::diagnostics::peer_tag(peer_id),
            r.r8 as u8,
            r.r9 as u8,
            descriptor_words(&descriptor),
        );
    }));
}

/// A connection descriptor's words for a log line: each as hex, a word that is a player id as its tag
/// (`privacy::word`), joined by `, `.
fn descriptor_words(descriptor: &[usize]) -> String {
    descriptor.iter().map(|w| crate::privacy::word(*w as u64)).collect::<Vec<_>>().join(", ")
}

/// Trace one boundary of the native receive chain. The hook name identifies the ABI: native delivery
/// and route adapter receive `(bytes, len, flag, context)`, while endpoint receive gets
/// `(endpoint, bytes, len, flag, ...)`.
fn log_native_receive_boundary(name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
        let n = PEER_NATIVE_RECEIVE_LOGS.fetch_add(1, Ordering::Relaxed);
        if n >= 24 {
            return;
        }
        let r = &*regs;
        let (bytes_ptr, len, owner) = if name == "peer-endpoint-recv" {
            (r.rdx as usize, r.r8 as u32, r.rcx as usize)
        } else {
            (r.rcx as usize, r.rdx as u32, r.r9 as usize)
        };
        if bytes_ptr == 0 || len == 0 {
            return;
        }
        // 8 bytes are shown; up to 7 more of the same message are read (never past its length), so an
        // id that starts inside the shown bytes is seen whole and masked (`scrub::hex_head`).
        let read_len = usize::min(len as usize, 8 + 7);
        let bytes: Vec<u8> = (0..read_len)
            .map(|offset| ((bytes_ptr + offset) as *const u8).read_volatile())
            .collect();
        log::info!(
            "session-probe: native-receive #{n} {name} len={len} owner/context={owner:#x} \
             first=[{}]",
            unseamless_core::scrub::hex_head(&bytes, 8),
        );
    }));
}

/// Validate a pointer-vector span before the registrar experiment reads an entry from it.
fn pointer_vector_count(begin: usize, end: usize, max: usize) -> Option<usize> {
    if begin == 0 || end < begin {
        return None;
    }
    let bytes = end - begin;
    if !bytes.is_multiple_of(size_of::<usize>()) {
        return None;
    }
    let count = bytes / size_of::<usize>();
    (count <= max).then_some(count)
}

/// Install host-admit/roster tracers and/or the independently gated worker-thread registrar. The
/// observer hooks remain read-only; the registrar mutates only after its full manager/pool validation at
/// `0x142644b70`, keeping the active-vector write on the manager's owning thread. Best-effort throughout.
fn install_host_accept_trace(config: &Config) {
    let instrument = config.debug.probes.instrument_host_accept;
    let register_peer = config.debug.probes.register_peer_connection;
    if !instrument && !register_peer {
        return;
    }
    let exe_base = match unsafe { GetModuleHandleA(PCSTR::null()) } {
        Ok(h) => h.0 as usize,
        Err(e) => {
            log::error!("session-probe: host-accept trace — GetModuleHandle(NULL) failed: {e}");
            return;
        }
    };
    if register_peer {
        REGISTER_PEER_CONNECTION.store(true, Ordering::Relaxed);
        PEER_REGISTER_EXE_BASE.store(exe_base, Ordering::Relaxed);
        PEER_REGISTER_FN.store(exe_base + PEER_REGISTER_OFFSET, Ordering::Relaxed);
    }
    if instrument || register_peer {
        install_offset_hook("host-admit", exe_base + HOST_ADMIT_OFFSET, log_host_admit);
    }
    if instrument {
        ADMIT_EXE_BASE.store(exe_base, Ordering::Relaxed);
        FORCE_GATEC_ACCEPT.store(config.debug.probes.force_gatec_accept, Ordering::Relaxed);
        if config.debug.probes.force_gatec_accept {
            log::info!(
                "session-probe: host-admit gate-c FORCE-ACCEPT armed (joiner-admit lever) — inbound SYNs pass gate-c"
            );
        }
        install_offset_hook("host-admit-gate-c", exe_base + HOST_ADMIT_GATEC_OFFSET, log_host_admit_gatec);
        install_offset_hook("host-admit-success", exe_base + HOST_ADMIT_SUCCESS_OFFSET, log_host_admit_success);
        install_offset_hook("host-roster-add", exe_base + HOST_ROSTER_ADD_OFFSET, log_host_roster_add);
        install_offset_hook("add-peer", exe_base + ADD_PEER_OFFSET, log_add_peer);
    }
    install_offset_hook("host-worker-drain", exe_base + HOST_WORKER_DRAIN_OFFSET, log_host_worker_drain);
    if instrument {
        log::info!(
            "session-probe: host-accept trace installed (host-admit 0x142644de0 + gate-c 0x142644e7d + success \
             0x142644e94 + host-roster-add 0x140cb5fe0 + host-worker-drain 0x142644b70 + add-peer 0x142401c30)"
        );
    }
    if register_peer {
        install_offset_hook(
            "peer-connection-retire",
            exe_base + PEER_CONNECTION_RETIRE_OFFSET,
            log_peer_connection_retire,
        );
        install_offset_hook(
            "peer-connection-init",
            exe_base + PEER_CONNECTION_INIT_OFFSET,
            log_peer_connection_init,
        );
        install_offset_hook(
            "peer-native-delivery",
            exe_base + PEER_NATIVE_DELIVERY_OFFSET,
            log_native_receive_boundary,
        );
        install_offset_hook(
            "peer-route-adapter",
            exe_base + PEER_ROUTE_ADAPTER_OFFSET,
            log_native_receive_boundary,
        );
        install_offset_hook(
            "peer-endpoint-recv",
            exe_base + PEER_ENDPOINT_RECV_OFFSET,
            log_native_receive_boundary,
        );
        log::info!(
            "session-probe: peer-register worker lever armed — 0x142644b70 will call registrar \
             0x142643cc0 once after a guarded remote endpoint descriptor is captured; \
             0x1426465a0 descriptor initializer trace armed"
        );
    }
}

// --- Receive-side type-5 validator observation (read-only, run-16 de-risk) ----------------------
//
// Charted 2026-07-06 (SESSION-DRIVE.md > "★ TYPE-5 PRODUCER + INJECTION" > Q2). The type-5 validator
// `0x142406e90(rcx=conn, rdx=reader)` is the DLNW3D connection's vtable slot 17, reached ONLY from the
// pump's type-5 dispatch case `0x1424048d4` (`call [rdi+0x88]`). So a hook on its entry fires iff a
// delivered type-5 reached the pump AND was dispatched. The result hook below distinguishes Steam auth
// acceptance from rejection; the caller sets `member+0x152` only when the validator returns true. Read-only.

/// type-5 validator tracer: `0x142406e90(rcx=conn, rdx=reader)`. Fires per delivered+dispatched type-5.
/// Logs `conn`, the reader, and `conn+0x80` (the identity `BeginAuthSession` validates the ticket against —
/// the run-16 watch-item: it must be the sender's real SteamID64, not a handle/zero). Throttled.
fn log_type5_validator(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rcx = conn (DLNW3D connection), rdx = reader. `conn+0x80` is the
        // charted identity field (a single bounded qword read, null-guarded); we only read + log scalars.
        let r = unsafe { &*regs };
        let conn = r.rcx as usize;
        let reader = r.rdx as usize;
        let identity = if conn != 0 { unsafe { ((conn + 0x80) as *const u64).read_volatile() } } else { 0 };
        let n = TYPE5_VALIDATOR_LOGS.fetch_add(1, Ordering::Relaxed);
        if n < 16 {
            log::info!(
                "session-probe: ★★ TYPE5-VALIDATOR FIRED #{n} — 0x142406e90(conn={conn:#x}, reader={reader:#x}) \
                 [conn+0x80](identity) {} — a type-5 WAS DELIVERED + dispatched to the pump; \
                 TYPE5-AUTH-RESULT records whether Steam accepted it",
                identity_text(identity),
            );
        }
    }));
}

/// A player identity read from a game object, for a log line: its keyed tag, or `0 (none)` when the field is empty
/// (the run-16 watch item was "a real id, not a handle or zero"). The raw value is never printed (2026-12-05 spec 05
/// item 1: build 19's final dumps caught it once at this tracer's source).
fn identity_text(identity: u64) -> String {
    if identity == 0 { "0 (none)".to_string() } else { unseamless_core::diagnostics::peer_tag(identity) }
}

/// Post-call validator tracer. `eax` is the Steam auth result and `rdi` is still the peer member.
fn log_type5_validator_result(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let r = unsafe { &*regs };
        let result = r.rax as u32;
        let result_name = match result {
            0 => "OK",
            1 => "InvalidTicket",
            2 => "DuplicateRequest",
            3 => "InvalidVersion",
            4 => "GameMismatch",
            5 => "ExpiredTicket",
            _ => "Unknown",
        };
        let n = TYPE5_VALIDATOR_RESULT_LOGS.fetch_add(1, Ordering::Relaxed);
        if n < 16 {
            log::info!(
                "session-probe: TYPE5-AUTH-RESULT #{n} — member={:#x} BeginAuthSession returned \
                 {result} ({result_name}); 0 or 2 completes validation",
                r.rdi,
            );
        }
    }));
}

/// Install the read-only receive-side type-5 validator tracer when `[debug.probes] instrument_type5_recv`
/// is on. Role-independent (both machines receive type-5s). Best-effort; a failed hook logs and is skipped.
fn install_type5_recv_trace(config: &Config) {
    if !config.debug.probes.instrument_type5_recv {
        return;
    }
    let exe_base = match unsafe { GetModuleHandleA(PCSTR::null()) } {
        Ok(h) => h.0 as usize,
        Err(e) => {
            log::error!("session-probe: type5-recv trace — GetModuleHandle(NULL) failed: {e}");
            return;
        }
    };
    install_offset_hook("type5-validator", exe_base + TYPE5_VALIDATOR_OFFSET, log_type5_validator);
    let result_site = exe_base + TYPE5_VALIDATOR_RESULT_OFFSET;
    if prologue_ok(
        "type5-validator-result",
        result_site,
        &TYPE5_VALIDATOR_RESULT_PROLOGUE,
    ) {
        install_offset_hook(
            "type5-validator-result",
            result_site,
            log_type5_validator_result,
        );
    }
    log::info!(
        "session-probe: type5-recv trace installed (validator 0x142406e90 + auth result 0x142406f2e) — \
         fires iff a delivered type-5 reaches the pump"
    );
}

// --- Stall-B session-machine observation (B0/B1, read-only) --------------------------------------
//
// Charted 2026-07-05 (docs/SESSION-DRIVE.md > "★ STALL-B HANDSHAKE AIM SHEET"): there are TWO phase
// machines sharing one driver, and the client's `WaitInitData` park is the SESSION machine (state
// `SessionSteam+0x3cc`) waiting for the host's init-data — one level above the member/type-5 machine.
// The host moves first, but only once a real joiner `SteamConnection` exists, and that connection is
// created by the DLNW3D socket's three Steam P2P callbacks on a real inbound connect (drive_add_peer
// builds only the identity handle). So the two decisive observations on a two-machine run are:
//   B0 (client): does the session state (+0x3cc) ever reach 2 (established)? does the pending-conn
//       span (+0x4f0..+0x4f8) ever hold a connection? which wait status is it parked in?
//   B1 (host):  do the P2P socket callbacks EVER fire when the Deck connects? If none fire, the
//       Deck's transport connect never reaches the host's DLNW3D socket (a transport-layer problem
//       upstream of the session), the host builds no connection, sends no init-data, and the client
//       waits forever — the whole stall in one latch.
// All read-only, log-on-change / first-N throttled, panic-firewalled. Addresses re-derivable from the
// aim sheet (each was verified by an independent static pass on the clean exe, 2026-07-05).

// ⚠ DO NOT HOOK `0x1423ff634` (the charted "per-tick session update"). It is a MID-FUNCTION label
// inside the client-side update path, not a call boundary: hooking it (2026-07-05 run) crashed the
// Deck client within ~2 frames of its join — the main thread died with no crashdump, exactly when the
// joined session's pump first executed through the patched bytes — while the host, which never runs
// that branch, stayed alive with the identical hook and its tracer logged NOTHING on either machine
// (rcx there is not a SessionSteam). The session state + pending-conn span are watched by POLLING
// instead: the init-gate and `Fail(code)` hooks (real vtable-dispatched entries) capture the live SessionSteam
// pointer into [`STALLB_SESSION`], and [`SessionFsmProbe::on_frame`] reads `+0x3cc/+0x3d0/+0x4f0/
// +0x4f8` from our own frame task, logging on change.
/// The session INIT gate `0x1423ffdc0` (`session_vtable[0x120]`): returns `session+0x48 > threshold`
/// (threshold = `[phaseblock+0x10]`, phaseblock = `[[[session+0x18]]+0x10]`). Returning 1 = still
/// waiting for the host's init-data (the stall-B park condition); flipping to 0 = init-data received.
const SESSION_INIT_GATE_OFFSET: usize = 0x1_423f_fdc0 - 0x1_4000_0000;
/// The three DLNW3D socket P2P-callback REGISTRARS. The 2026-07-05 two-machine run corrected the aim
/// sheet's reading: these fire once at the session's own standup (host establish / client join), each
/// passed the REAL runtime callback target as a function pointer in rdx — `0x142401500/510/520`,
/// identical on both machines. They are registration observers; the connect-event tracers are the
/// `P2P_EVT_*` hooks on the observed targets below.
const P2P_CB_A_OFFSET: usize = 0x1_423f_c450 - 0x1_4000_0000;
/// Second P2P callback registrar (see [`P2P_CB_A_OFFSET`]).
const P2P_CB_B_OFFSET: usize = 0x1_423f_c3d0 - 0x1_4000_0000;
/// Third P2P callback registrar (see [`P2P_CB_A_OFFSET`]).
const P2P_CB_C_OFFSET: usize = 0x1_423f_c5d0 - 0x1_4000_0000;
/// The REAL runtime P2P callbacks — the fn-pointer values the registrars were observed passing (rdx)
/// live on both machines, 2026-07-05. Genuine function entries by construction (they're stored and
/// invoked as pointers). ANY fire on the host after a joiner connects is the B1 money signal: an
/// inbound P2P connect event reached the DLNW3D socket layer (the connection-creation door).
const P2P_EVT_A_OFFSET: usize = 0x1_4240_1500 - 0x1_4000_0000;
/// Second real P2P callback (see [`P2P_EVT_A_OFFSET`]).
const P2P_EVT_B_OFFSET: usize = 0x1_4240_1510 - 0x1_4000_0000;
/// Third real P2P callback (see [`P2P_EVT_A_OFFSET`]).
const P2P_EVT_C_OFFSET: usize = 0x1_4240_1520 - 0x1_4000_0000;

/// The live `SessionSteam` pointer, captured from rcx at the init-gate and `Fail(code)` hooks (real
/// vtable entries), read by [`SessionFsmProbe::on_frame`]'s stall-B state poll. Cleared when the FSM
/// returns to `None` (the object is torn down with the session — don't read a dangling pointer).
static STALLB_SESSION: AtomicUsize = AtomicUsize::new(0);
/// Last-seen packed session state at the poll: `+0x3cc | (+0x3d0 << 32)`. Sentinel = never seen.
static LAST_SESSION_STATE: AtomicU64 = AtomicU64::new(u64::MAX);
/// Last-seen pending-conn span (raw bytes between `+0x4f0` and `+0x4f8`). Sentinel = never seen.
static LAST_PENDING_SPAN: AtomicUsize = AtomicUsize::new(usize::MAX);
/// Last-seen INIT-gate verdict (0/1); 2 = never seen. Logged on flip (plus the first few samples).
static LAST_INIT_GATE_VERDICT: AtomicU32 = AtomicU32::new(2);
/// Sample counter for [`log_session_init_gate`] — the gate runs per tick while parked, so log the
/// first few (to capture counter/threshold) then only verdict flips.
static INIT_GATE_LOGS: AtomicU32 = AtomicU32::new(0);
/// Last-seen `Fail(code)` code (rdx). Sentinel = never seen; logged on change, capped.
static LAST_WAIT_STATUS: AtomicU64 = AtomicU64::new(u64::MAX);
/// Distinct-status log cap for [`log_session_wait_handler`].
static WAIT_STATUS_LOGS: AtomicU32 = AtomicU32::new(0);
/// Shared log cap across the three P2P-callback tracers (each fire is a ★ event; cap the retries).
static P2P_CB_LOGS: AtomicU32 = AtomicU32::new(0);

// --- B4: the client connect chain + the host tag-handlers (2026-07-05 evening chart) --------------
// From SESSION-DRIVE.md > "★ P2P-EVENT + CLIENT-CONNECT AIM SHEET". The client's transport connect is
// a state-4 session-phase chain (fc400 → faa00 → fcfc0 → fcdd0 → vt[0xf8] = 0x142405e30, the actual
// Steam connect); the host's connection-creator is the tag-1 event handler 0x142402300. NB: the event
// DRAIN 0x1424033f6 from B4-e is deliberately NOT hooked — another unaligned mid-region address in the
// same update path where 0x1423ff634 crashed the client; the entry latches below decide the fork
// without it.

/// The client connect-init `0x142405e30` (`SessionSteam` vt[0xf8]): resolves the Steam networking
/// interface `0x143b4fa70` and calls its `vtable[0x40]` (the actual transport open/connect), clearing
/// `[(session+0x5a8)+0x12]` on completion. THE decisive B4-a latch: fires = the client attempted the
/// connect (wall downstream); never = the phase chain stalls upstream.
const CLIENT_CONNECT_INIT_OFFSET: usize = 0x1_4240_5e30 - 0x1_4000_0000;
/// State-4 phase-chain step `0x142400d80` (the step that dispatches vt[0xf8]). Latch: how far the
/// chain walks.
const PHASE_FCDD0_OFFSET: usize = 0x1_4240_0d80 - 0x1_4000_0000;
/// State-4 phase-chain step `0x142400f70` (vt[0xa0], upstream of fcdd0). Latch: chain progress.
const PHASE_FCFC0_OFFSET: usize = 0x1_4240_0f70 - 0x1_4000_0000;
/// The host tag-1 event handler `0x142402300` (ConnectionStatusChanged — the REAL connection-creator:
/// host-accept `0x142402140` + add-peer `0x142401c30`). B4-d latch: it firing on the host = the
/// client's connect reached the host = stall B moved.
const TAG1_HANDLER_OFFSET: usize = 0x1_4240_2300 - 0x1_4000_0000;
/// The tag-0 handler's bail site `0x1424024da` (`test rax,rax; je <return>` right after the
/// connection lookup `0x1423ffd30`). Mid-function — hooked only under the prologue guard below.
/// rax==0 here = d560 bailed on "no existing connection for this peer" (B4-c).
const TAG0_BAIL_OFFSET: usize = 0x1_4240_24da - 0x1_4000_0000;
/// Charted bytes at [`TAG0_BAIL_OFFSET`]: `48 85 C0` = `test rax,rax`, `0F 84` = the NEAR `je`
/// (rel32 target left unpinned; run 5's guard refusal showed the on-disk form is near, not rel8).
/// Mid-function hook ⇒ guard or skip, per the legb-finalize precedent.
const TAG0_BAIL_PROLOGUE: [u8; 5] = [0x48, 0x85, 0xC0, 0x0F, 0x84];

// --- B5: the host SEND phase + the real game SendP2PPacket (2026-07-05 night) --------------------
// The peerwire chart's B5 lever is "prime session+0x4f0 so the host's send phase 0x142403290 emits the
// first SendP2PPacket(joinerID)". BUT the run-4/6 logs show our drive_add_peer ALREADY enqueues the
// joiner member (queue 600..608 → 600..610, returns 1) and it persists the whole session, yet no send
// leaves. So the real wall is the send phase not firing on a queued member. These two entry latches
// answer it directly: does the game's own type-6 send phase run, and does ANY real SendP2PPacket leave
// (and to whom)? Both are clean fn entries.
/// Host session type-6 send phase `0x142403290` (finds the queued member via `0x1423ffd30`, sends
/// init-data). B5: does it EVER run on the host despite a persistently-queued joiner member?
const HOST_SEND_PHASE_OFFSET: usize = 0x1_4240_3290 - 0x1_4000_0000;
/// The game's own `SendP2PPacket` wrapper `0x142644ad0(mgr, steamID, data, len, sendtype, chan)` in the
/// socket-manager region — distinct from our probe's direct iface call. B5 decisive: any fire = the
/// GAME emitted a real DLNW3D packet; `rdx` = the target SteamID64 (is it the joiner?).
const GAME_SEND_OFFSET: usize = 0x1_4264_4ad0 - 0x1_4000_0000;
/// Latch for the host send-phase tracer.
static HOST_SEND_LOGS: AtomicU32 = AtomicU32::new(0);
/// Latch for the game SendP2PPacket tracer.
static GAME_SEND_LOGS: AtomicU32 = AtomicU32::new(0);

/// B5: host type-6 send-phase entry latch. ★ Firing = the host session machine reached its init-data
/// send step (so a queued member IS being serviced); never = the send phase is parked/unreached.
fn log_host_send_phase(_name: &'static str, regs: *mut Registers) {
    let n = HOST_SEND_LOGS.fetch_add(1, Ordering::Relaxed);
    if n >= 8 {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rcx logged as an opaque value.
        let r = unsafe { &*regs };
        log::info!(
            "session-probe: ★ HOST-SEND-PHASE #{n} — 0x142403290(rcx={:#x}) — the host session's type-6 \
             init-data send step RAN (it searches the pending-conn queue for the joiner member and \
             sends); if this fires but no SendP2PPacket follows, the member lookup/endpoint is the gate",
            r.rcx,
        );
    }));
}

/// B5: the game's own `SendP2PPacket` entry latch — THE decisive probe. Distinct from our probe's
/// direct iface call, so a fire here means the GAME's session/transport code emitted a real DLNW3D
/// packet. `rdx` = the destination SteamID64.
fn log_game_send(_name: &'static str, regs: *mut Registers) {
    // Fork (2026-12-02): every game packet is counted per player (net_watch).
    // SAFETY: ilhook entry registers (read only): rdx = the destination Steam id, r9d = the length.
    let _ = std::panic::catch_unwind(|| unsafe { crate::net_watch::on_send((*regs).rdx, (*regs).r9 as u32) });
    let n = GAME_SEND_LOGS.fetch_add(1, Ordering::Relaxed);
    if n >= 12 {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rdx = a by-value SteamID64, r8 points at the `r9d`-byte
        // packet for the duration of this call. The byte dump is debug-only (an RE artifact); a player
        // id in it prints masked.
        let r = unsafe { &*regs };
        let len = r.r9 as u32;
        log::info!(
            "session-probe: ★ GAME-SENDP2P #{n} — 0x142644ad0 to {} (len={}) — the GAME emitted a real \
             DLNW3D packet (NOT our probe's synthetic send); target = the joiner ⇒ the send phase works \
             and the bootstrap is downstream (joiner recv)",
            unseamless_core::diagnostics::peer_tag(r.rdx),
            len,
        );
        if r.r8 != 0 {
            // 32 bytes are shown; up to 7 more of the same packet are read (never past its length),
            // so an id that starts inside the shown bytes is seen whole and masked.
            let dump_len = usize::min(len as usize, 32);
            let read_len = usize::min(len as usize, 32 + 7);
            let bytes: Vec<u8> = (0..read_len)
                .map(|offset| unsafe { ((r.r8 as usize + offset) as *const u8).read_volatile() })
                .collect();
            log::debug!(
                "session-probe: GAME-SENDP2P #{n} first {dump_len} byte(s) = [{}] \
                 (RE-only; ids print masked)",
                unseamless_core::scrub::hex_head(&bytes, 32),
            );
        }
    }));
}

/// One-shot latches for the B4 entry tracers (log the first few fires each, then quiet).
static CONNECT_INIT_LOGS: AtomicU32 = AtomicU32::new(0);
/// Latch for the fcdd0/fcfc0 phase-step tracers (shared cap; the name disambiguates).
static PHASE_STEP_LOGS: AtomicU32 = AtomicU32::new(0);
/// Latch for the tag-1 handler tracer.
static TAG1_LOGS: AtomicU32 = AtomicU32::new(0);
/// Throttle for the tag-0 bail tracer (a busy host can hit it per inbound event).
static TAG0_BAIL_LOGS: AtomicU32 = AtomicU32::new(0);
/// Last-seen client connect-completion flag `[(session+0x5a8)+0x12]` (B4-a poll; 0xff = never seen).
static LAST_CONNECT_FLAG: AtomicU32 = AtomicU32::new(0xff00);

/// B4-a: client connect-init entry tracer. ★ Firing at all = the phase chain reached the actual
/// transport connect.
fn log_client_connect_init(_name: &'static str, regs: *mut Registers) {
    let n = CONNECT_INIT_LOGS.fetch_add(1, Ordering::Relaxed);
    if n >= 6 {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rcx/rdx logged as opaque values.
        let r = unsafe { &*regs };
        log::info!(
            "session-probe: ★ CLIENT-CONNECT-INIT #{n} — 0x142405e30(rcx={:#x}, rdx={:#x}) — the \
             state-4 phase chain REACHED the transport connect (wall is downstream: the Steam \
             vtable[0x40] call or its target)",
            r.rcx, r.rdx,
        );
    }));
}

/// B4-a: state-4 phase-chain step latches (how far the chain walks before stalling).
fn log_phase_step(name: &'static str, regs: *mut Registers) {
    let n = PHASE_STEP_LOGS.fetch_add(1, Ordering::Relaxed);
    if n >= 10 {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rcx logged as an opaque value; [rsp] = the return address.
        let r = unsafe { &*regs };
        let (caller_rva, trail) = caller_of(r);
        // Fork (2026-12-01, static analysis of 2.7.2.0): this "connect chain" is the network session's
        // LEAVE chain — phase-fcfc0 0x142400f70 is `Session::Leave()` (vtable slot +0xa0 of
        // Session@DLNR3D / SessionSteam@DLNR3D), phase-fcdd0 0x142400d80 stops voice and waits, then
        // 0x142400e90 closes every member with 0x8104000500000000. The caller names who leaves.
        log::info!(
            "session-probe: phase-step {name} #{n} — rcx={:#x} caller rva={caller_rva:#x} (fcfc0 = \
             Session::Leave(), fcdd0 = its voice-stop step; the old 'connect chain') stack code rvas:{trail}",
            r.rcx,
        );
    }));
}

/// B4-d: host tag-1 (ConnectionStatusChanged) handler latch — the REAL connection-creator. ★ Firing
/// on the host = the client's transport connect arrived = stall B has moved.
fn log_tag1_handler(_name: &'static str, regs: *mut Registers) {
    let n = TAG1_LOGS.fetch_add(1, Ordering::Relaxed);
    if n >= 8 {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rcx/rdx logged as opaque values.
        let r = unsafe { &*regs };
        log::info!(
            "session-probe: ★ TAG1-CONNSTATUS #{n} — 0x142402300(rcx={:#x}, rdx={:#x}) — the \
             connection-creating event handler ran (host-accept 0x142402140 + add-peer follow); a \
             peer's REAL transport connect reached the session",
            r.rcx, r.rdx,
        );
    }));
}

/// B4-c: tag-0 handler bail-site tracer (`0x1424024da`, guarded mid-function). Reads rax = the
/// connection-lookup result: 0 = d560 is bailing on "no existing connection" (the expected cause of
/// "d560 fires but nothing happens").
fn log_tag0_bail(_name: &'static str, regs: *mut Registers) {
    let n = TAG0_BAIL_LOGS.fetch_add(1, Ordering::Relaxed);
    if n >= 8 {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook saved registers at the guarded test site; rax is a by-value scalar.
        let r = unsafe { &*regs };
        log::info!(
            "session-probe: tag0-lookup #{n} — 0x1424024da rax={:#x} ({}) — the tag-0 (peer-name) \
             handler's connection lookup; 0 = bail (no connection exists for the peer, as charted)",
            r.rax,
            if r.rax == 0 { "BAIL" } else { "found" },
        );
    }));
}

/// Stall-B session-state poll, called each frame from [`SessionFsmProbe::on_frame`] (our own task —
/// no game-code patch; see the DO-NOT-HOOK note above [`SESSION_INIT_GATE_OFFSET`]). Reads the
/// captured `SessionSteam`'s state (`+0x3cc`/`+0x3d0`) and pending-conn span (`+0x4f0..+0x4f8`),
/// logging on change. `session_alive` = the FSM still reports a session (lobby != None); when it
/// drops, the pointer is cleared instead of read (the object dies with the session).
fn poll_stall_b_session(session_alive: bool) {
    let session = STALLB_SESSION.load(Ordering::Relaxed);
    if session == 0 {
        return;
    }
    if !session_alive {
        STALLB_SESSION.store(0, Ordering::Relaxed);
        LAST_SESSION_STATE.store(u64::MAX, Ordering::Relaxed);
        LAST_PENDING_SPAN.store(usize::MAX, Ordering::Relaxed);
        log::info!("session-probe: stall-B poll — session gone (FSM back to None); pointer cleared");
        return;
    }
    // SAFETY: `session` was rcx at a live init-gate/wait call this session (a real SessionSteam),
    // and it's only read while the FSM still reports the session alive. `+0x3cc/+0x3d0` (states) and
    // `+0x4f0/+0x4f8` (pending-conn vector begin/end) are in-bounds fields; bounded scalar reads.
    let (state, state2, begin, end) = unsafe {
        (
            ((session + 0x3cc) as *const u32).read_volatile(),
            ((session + 0x3d0) as *const u32).read_volatile(),
            ((session + 0x4f0) as *const usize).read_volatile(),
            ((session + 0x4f8) as *const usize).read_volatile(),
        )
    };
    let span = end.saturating_sub(begin);
    // B4-a (corrected run 5): the `+0x5a8` connect object is EMBEDDED in the SessionSteam (the
    // connect-init's rcx was literally session+0x5a8), so the completion flag is the byte at
    // session+0x5ba — no deref. The connect-init body clears it unconditionally (`mov byte
    // [rbx+0x12],0` at 0x142405e5f).
    // SAFETY: same live-session guard as above; in-bounds byte reads on the embedded object.
    let connect_flag = u32::from(unsafe { ((session + 0x5a8 + 0x12) as *const u8).read_volatile() });
    let packed = (state as u64) | ((state2 as u64) << 32);
    let prev_state = LAST_SESSION_STATE.swap(packed, Ordering::Relaxed);
    let prev_span = LAST_PENDING_SPAN.swap(span, Ordering::Relaxed);
    let prev_flag = LAST_CONNECT_FLAG.swap(connect_flag, Ordering::Relaxed);
    if prev_state == packed && prev_span == span && prev_flag == connect_flag {
        return;
    }
    // Dump the embedded connect object on change — if a per-peer connect target (e.g. the host's
    // SteamID64) is supposed to live here and it's all zero, the vt[0x40] connect had no target.
    // SAFETY: 0x20 in-bounds bytes of the live SessionSteam. Exactly these are read (no look-ahead for
    // the id masking: the window starts on an 8-byte boundary of the object and a 64-bit field of it is
    // 8-byte aligned, so an id lies wholly inside the window or wholly outside).
    let obj: Vec<u8> =
        (0..0x20).map(|i| unsafe { ((session + 0x5a8 + i) as *const u8).read_volatile() }).collect();
    log::info!(
        "session-probe: stall-B poll — session={session:#x} state(+0x3cc)={state} state2(+0x3d0)={state2} \
         pending_conn_span={span:#x}B (~{} ptrs) connect_flag(+0x5ba)={connect_flag:#x} \
         connect_obj[+0x5a8..+0x5c8]=[{}] — state 2 = ESTABLISHED; span 0 = no connection ever \
         landed; connect_flag 0 = connect-init ran to completion",
        span / 8,
        unseamless_core::scrub::hex_head(&obj, 0x20),
    );
}

/// session-init-gate tracer: `0x1423ffdc0(rcx=session)` — the INIT gate the session machine parks on.
/// Logs the receive counter (`session+0x48`) vs the phase-block threshold; verdict 1 (counter >
/// threshold) = still waiting for the host's init-data. First few samples + every verdict flip.
fn log_session_init_gate(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rcx = the session. The threshold chain
        // `[[[session+0x18]]+0x10]+0x10` is walked one bounded, null-guarded qword read at a time.
        let r = unsafe { &*regs };
        let session = r.rcx as usize;
        if session == 0 {
            return;
        }
        // Capture the live SessionSteam for the frame-task stall-B poll (see poll_stall_b_session).
        STALLB_SESSION.store(session, Ordering::Relaxed);
        let counter = unsafe { ((session + 0x48) as *const u64).read_volatile() };
        let p1 = unsafe { ((session + 0x18) as *const usize).read_volatile() };
        let p2 = if p1 != 0 { unsafe { (p1 as *const usize).read_volatile() } } else { 0 };
        let pb = if p2 != 0 { unsafe { ((p2 + 0x10) as *const usize).read_volatile() } } else { 0 };
        let threshold = if pb != 0 { unsafe { ((pb + 0x10) as *const u64).read_volatile() } } else { 0 };
        let verdict = u32::from(counter > threshold);
        let prev = LAST_INIT_GATE_VERDICT.swap(verdict, Ordering::Relaxed);
        let n = INIT_GATE_LOGS.fetch_add(1, Ordering::Relaxed);
        if prev == verdict && n >= 4 {
            return;
        }
        log::info!(
            "session-probe: session-init-gate #{n} — 0x1423ffdc0 counter(+0x48)={counter:#x} \
             threshold={threshold:#x} => returns {verdict} (1 = still WAITING for the host's init-data; \
             a flip to 0 = init-data received, the session machine advances)",
        );
    }));
}

/// The first half of the `Fail(code)` hook (`0x1423ff8b0(rcx=session, rdx=code)`, see
/// [`on_fail_call`]): it remembers the session and logs a failure code the first time it is seen.
fn log_session_wait_handler(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rdx is a by-value packed status code, logged not derefed.
        let r = unsafe { &*regs };
        if r.rcx != 0 {
            STALLB_SESSION.store(r.rcx as usize, Ordering::Relaxed);
        }
        let status = r.rdx;
        let prev = LAST_WAIT_STATUS.swap(status, Ordering::Relaxed);
        if prev == status || WAIT_STATUS_LOGS.fetch_add(1, Ordering::Relaxed) >= 8 {
            return;
        }
        log::info!(
            "session-probe: session-wait — 0x1423ff8b0 status={status:#x} (Fail(code): the session's \
             failure code; the SESSION-FAIL line follows)",
        );
    }));
}

/// P2P callback-REGISTRAR tracer (shared by all three; `name` disambiguates). Fires once at the
/// session's own standup with the REAL runtime callback target in rdx — the observation that pinned
/// `0x142401500/510/520` as the actual connect-event callbacks (2026-07-05). Read-only.
fn log_p2p_socket_callback(name: &'static str, regs: *mut Registers) {
    let n = P2P_CB_LOGS.fetch_add(1, Ordering::Relaxed);
    if n >= 12 {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rcx/rdx are logged as opaque values, never derefed.
        let r = unsafe { &*regs };
        log::info!(
            "session-probe: P2P-CALLBACK-REGISTRAR {name} #{n} — ctx={:#x} callback_fn={:#x} — the \
             session standup registering its P2P callback (the fn pointer is the REAL connect-event \
             target; the p2p-evt-* hooks watch those)",
            r.rcx,
            r.rdx,
        );
    }));
}

/// Shared log cap across the three REAL P2P callback tracers.
static P2P_EVT_LOGS: AtomicU32 = AtomicU32::new(0);

/// Real P2P callback tracer (shared by the three observed targets; `name` disambiguates). ANY fire on
/// the host after a joiner connects is the B1 money signal: an inbound P2P connect event reached the
/// DLNW3D socket layer — the connection-creation door that builds the joiner's `SteamConnection` and
/// lets the host's session send init-data. Read-only.
fn log_p2p_event_callback(name: &'static str, regs: *mut Registers) {
    let n = P2P_EVT_LOGS.fetch_add(1, Ordering::Relaxed);
    if n >= 12 {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rcx/rdx/r8 are logged as opaque values, never derefed.
        let r = unsafe { &*regs };
        log::info!(
            "session-probe: ★ P2P-EVENT {name} #{n} — rcx={} rdx={} r8={} — a REAL P2P \
             connect/session event reached the DLNW3D socket layer (the connection-creation door; \
             on the host this is what builds the joiner's connection so init-data can be sent)",
            crate::privacy::word(r.rcx),
            crate::privacy::word(r.rdx),
            crate::privacy::word(r.r8),
        );
    }));
}

/// Install the read-only stall-B tracers (B0: the client session machine; B1: the host P2P socket
/// callbacks) whenever this machine drives a rung-3 session in either role. Both blocks install on
/// both machines — the tick/gate/wait tracers watch whichever session this machine builds, and the
/// P2P callbacks only fire when a real inbound connect arrives (the host, in the current shape).
/// Best-effort like every probe: a failed hook logs and is skipped.
/// `0x140cb71e0(rcx = CSSessionManager, rdx = &SteamID64, r8 = a reason/value)` — the session manager's
/// "a member left" handler (fork, 2026-12-01, static analysis of 2.7.2.0): it ignores our own id, then
/// either removes the roster entry now (via the player-left handler `0x140cb5470`, which leaves the
/// session when one player or fewer remain) or marks it `+0xEC = 1` for the update task `0x140cb2b40` to
/// remove later. The only setter of that flag.
const MEMBER_LEFT_OFFSET: usize = 0x1_40cb_71e0 - 0x1_4000_0000;

/// Read-only trace of [`MEMBER_LEFT_OFFSET`]: which member, the third argument, the caller, and this
/// game's lobby/protocol state at that moment.
fn log_member_left(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rdx = a pointer to the leaving member's SteamID64 (read once,
        // null-guarded), r8 = a by-value argument, [rsp] = the return address.
        let r = unsafe { &*regs };
        let id = if r.rdx != 0 { unsafe { (r.rdx as *const u64).read_volatile() } } else { 0 };
        let caller = if r.rsp != 0 { unsafe { (r.rsp as *const usize).read_volatile() } } else { 0 };
        let base = ADMIT_EXE_BASE.load(Ordering::Relaxed);
        let caller_rva = if base != 0 && caller >= base { caller - base } else { usize::MAX };
        let state = crate::sdk::with_instance::<CSSessionManager, _>(|s| {
            let st = crate::session::read(s);
            format!("lobby={:?} protocol={:?}", st.lobby_state, st.protocol_state)
        })
        .unwrap_or_default();
        log::info!(
            "session-probe: ★ MEMBER-LEFT — 0x140cb71e0 told {} left (r8={:#x}) caller rva={caller_rva:#x} | {state}",
            unseamless_core::diagnostics::peer_tag(id),
            r.r8,
        );
    }));
}

/// The DLNR3D session task's step setter `0x142403c10(task, step_fn)`: `[[[task+0x18]]+0x10]+8 =
/// step_fn` (the runner `0x142403cb0` calls that slot each tick), and the task-record push
/// `0x142403c30(list, record)` (fork, 2026-12-01, static analysis of 2.7.2.0).
const STEP_SET_OFFSET: usize = 0x1_4240_3c10 - 0x1_4000_0000;
const STEP_PUSH_OFFSET: usize = 0x1_4240_3c30 - 0x1_4000_0000;
/// Logs per run (a bound for a hook on a hot path that only logs on a match).
static STEP_LEAVE_LOGS: AtomicU32 = AtomicU32::new(0);

/// The return address's rva, plus every other game-code-looking value in the next 40 stack slots
/// (a rough backtrace, so one run names the decider behind the caller).
fn caller_of(regs: &Registers) -> (usize, String) {
    let base = ADMIT_EXE_BASE.load(Ordering::Relaxed);
    if regs.rsp == 0 || base == 0 {
        return (usize::MAX, String::new());
    }
    // SAFETY: reads of the hooked thread's own stack, at and just above its stack pointer.
    let slot = |i: usize| unsafe { ((regs.rsp as usize + i * 8) as *const usize).read_volatile() };
    let caller = slot(0);
    let rva = if caller >= base { caller - base } else { usize::MAX };
    let mut trail = String::new();
    for i in 1..40 {
        let v = slot(i);
        if v > base + 0x1000 && v < base + 0x0300_0000 {
            trail.push_str(&format!(" {:#x}", v - base));
        }
    }
    (rva, trail)
}

/// [`STEP_SET_OFFSET`] trace: log only when the step being set is `Session::Leave()`
/// ([`PHASE_FCFC0_OFFSET`]). join6: it never was (the leave step is the vcall thunk `0x1423fe9b0`).
fn log_step_set(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rdx = the step function pointer (compared, not called).
        let r = unsafe { &*regs };
        let base = ADMIT_EXE_BASE.load(Ordering::Relaxed);
        if base == 0 || r.rdx as usize != base + PHASE_FCFC0_OFFSET {
            return;
        }
        if STEP_LEAVE_LOGS.fetch_add(1, Ordering::Relaxed) >= 20 {
            return;
        }
        let (rva, trail) = caller_of(r);
        log::info!(
            "session-probe: ★ LEAVE-SCHEDULED (step-set) — task={:#x} step=Session::Leave() caller rva={rva:#x} \
             stack code rvas:{trail}",
            r.rcx,
        );
    }));
}

/// [`STEP_PUSH_OFFSET`] trace: log only when the queued record's step (`[record+8]`) is `Leave()`.
fn log_step_push(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rdx = the record being queued; its +8 is read once (null-guarded).
        let r = unsafe { &*regs };
        let base = ADMIT_EXE_BASE.load(Ordering::Relaxed);
        if base == 0 || r.rdx == 0 {
            return;
        }
        let step = unsafe { ((r.rdx + 8) as *const usize).read_volatile() };
        if step != base + PHASE_FCFC0_OFFSET {
            return;
        }
        if STEP_LEAVE_LOGS.fetch_add(1, Ordering::Relaxed) >= 20 {
            return;
        }
        let (rva, trail) = caller_of(r);
        log::info!(
            "session-probe: ★ LEAVE-SCHEDULED (step-push) — list={:#x} record={:#x} caller rva={rva:#x} \
             stack code rvas:{trail}",
            r.rcx,
            r.rdx,
        );
    }));
}

/// The DLNR3D session's `Fail(code)` method `0x1423ff8b0` (vtable slot +0x118 of Session@DLNR3D and
/// SessionSteam@DLNR3D): keeps the first error code at `[step holder+0x28]`, then sets the step
/// `0x1424003b0`, which sets `[session+0x3cc] = 4` and runs vtable slot +0xa0 = `Session::Leave()`
/// through the vcall thunk `0x1423fe9b0` (fork, 2026-12-01, static analysis of 2.7.2.0).
///
/// One hook sits here, byte-checked, and it only logs ([`on_fail_call`]). Until 2026-12-04 two
/// unguarded hooks shared this address (a "wait handler" tracer and a tracer that could swallow the
/// failure): the second install either failed or rebuilt the first hook's jump so that the first
/// call of `Fail` never returned (docs/PORT-2.7.2.0.md item 90). No log ever showed the swallow
/// running; it, its stand-in session and (2026-12-04) the leave-by-id swap that was left of
/// `join_swallow_fail` are gone.
const SESSION_FAIL_OFFSET: usize = 0x1_423f_f8b0 - 0x1_4000_0000;
/// The first four instructions of Fail(code) (16 bytes, none relative): exactly what a hook moves.
const SESSION_FAIL_PROLOGUE: [u8; 16] =
    [0x48, 0x8B, 0x41, 0x18, 0x48, 0x8B, 0x00, 0x4C, 0x8B, 0x40, 0x10, 0x49, 0x83, 0x78, 0x28, 0x00];
static SESSION_FAIL_LOGS: AtomicU32 = AtomicU32::new(0);

/// Whether this game is the joiner (CSSessionManager lobby state TryToJoinSession or Client).
fn this_game_joins() -> bool {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        matches!(crate::session::read(s).lobby_state, LobbyState::TryToJoinSession | LobbyState::Client)
    })
    .unwrap_or(false)
}

/// The session's step holder `[[session+0x18]]+0x10` (its `+8` = the running step function, its
/// `+0x28` = the first error code), or 0. Null-guarded reads only.
fn step_holder(session: usize) -> usize {
    if session < 0x10000 {
        return 0;
    }
    // SAFETY: a live DLNR3D session (hook argument); each link is null-checked before the next read.
    unsafe {
        let p1 = ((session + 0x18) as *const usize).read_volatile();
        if p1 < 0x10000 {
            return 0;
        }
        let p2 = (p1 as *const usize).read_volatile();
        if p2 < 0x10000 {
            return 0;
        }
        ((p2 + 0x10) as *const usize).read_volatile()
    }
}

/// The one hook on `Fail(code)` ([`SESSION_FAIL_OFFSET`], label `session-wait`), on whichever game
/// thread calls it (the session's task thread). It reads and logs, nothing else: the session is
/// remembered and a new code noted, then the failure itself is traced.
fn on_fail_call(name: &'static str, regs: *mut Registers) {
    log_session_wait_handler(name, regs);
    log_session_fail(name, regs);
}

/// [`SESSION_FAIL_OFFSET`] trace: the error code, the session's state, the step that failed (rva).
/// Read-only.
fn log_session_fail(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rcx = the session (fields read once), rdx = the code (by value).
        let r = unsafe { &*regs };
        let session = r.rcx as usize;
        if SESSION_FAIL_LOGS.fetch_add(1, Ordering::Relaxed) >= 80 {
            return;
        }
        let base = ADMIT_EXE_BASE.load(Ordering::Relaxed);
        let state = if session >= 0x10000 { unsafe { ((session + 0x3cc) as *const u32).read_volatile() } } else { 0 };
        let holder = step_holder(session);
        let (step, first) = if holder >= 0x10000 {
            unsafe { (((holder + 8) as *const usize).read_volatile(), ((holder + 0x28) as *const u64).read_volatile()) }
        } else {
            (0, 0)
        };
        let step_rva = if base != 0 && step >= base { step - base } else { usize::MAX };
        let (rva, trail) = caller_of(r);
        log::info!(
            "session-probe: ★ SESSION-FAIL — session={session:#x} code={:#018x} state(+0x3cc)={state} \
             running step rva={step_rva:#x} first code so far={first:#018x} caller rva={rva:#x} \
             stack code rvas:{trail} (logged only: Fail -> state 4 -> Session::Leave() runs)",
            r.rdx,
        );
    }));
}

/// The DLNR3D session's leave requests (fork, 2026-12-01, static analysis of 2.7.2.0; join7 showed
/// Leave() running with no `Fail`): `0x1423ff380(session, code)` queues a task whose step
/// `0x142400e00` sets `[session+0x3cc] = 3` and runs `Session::Leave()` (callers pass 0x81040006
/// timeouts, 0x81020004, 0x81040603, 0x81040007); `0x1423ff320(session, code, n)` does the same
/// through `0x1423fe160`, called only by the network manager's `LeaveSession(id, n)` virtual
/// `0x1423fa4a0` (vtables at 0x1431fe560 / 0x1431fe6b8), which finds the session whose `+0x3c8`
/// equals `id` and passes 0x8104000500000000: a leave asked for by the game's upper layer.
/// join7: every joiner attempt queued 0x8102000400000000 from the session's vtable `+0xe0` update
/// (`[container+0x7c0]` bit 0x8 clear; see `join_set_online_bit`).
const LEAVE_REQUEST_OFFSET: usize = 0x1_423f_f380 - 0x1_4000_0000;
const LEAVE_REQUEST_NOW_OFFSET: usize = 0x1_423f_f320 - 0x1_4000_0000;
const LEAVE_BY_ID_OFFSET: usize = 0x1_423f_a4a0 - 0x1_4000_0000;
/// Fork (2026-12-02, two-PC run): a session member's connection reset `0x142404A30` (writes the state
/// `[member+0x68] = 0`; called by the member's constructor and by its `Reset` virtual `0x142404410`, which the
/// Steam member's `0x142406CF0` reaches after ending its auth session). A joiner leaves with the timeout code
/// 0x81040006 once the host's member (`+0x150`) reads state 0 (`0x1423FF6DF`): the guest left 17 s after both
/// games began Steam's ticket check, with traffic still flowing. Log-only, with the caller trail, to name what
/// reset the host's member.
const MEMBER_RESET_OFFSET: usize = 0x1_4240_4a30 - 0x1_4000_0000;
static MEMBER_RESET_LOGS: AtomicU32 = AtomicU32::new(0);

fn log_member_reset(_name: &'static str, regs: *mut Registers) {
    if MEMBER_RESET_LOGS.fetch_add(1, Ordering::Relaxed) >= 40 {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rcx = the member (its fields read only).
        let r = unsafe { &*regs };
        let member = r.rcx as usize;
        let (state, owner, identity, authed) = if member >= 0x10000 {
            (peek::<u32>(member + 0x68), peek::<u8>(member + 0x150), peek::<u64>(member + 0x80), peek::<u8>(member + 0x168))
        } else {
            (0, 0, 0, 0)
        };
        let (rva, trail) = caller_of(r);
        log::info!(
            "session-probe: ★ MEMBER-RESET — member={member:#x} state(+0x68)={state} host member(+0x150)={owner} identity(+0x80)={} authed(+0x168)={authed} caller rva={rva:#x} stack code rvas:{trail}",
            identity_text(identity)
        );
        crate::net_watch::log_links_now("a session member's connection was reset");
    }));
}
static LEAVE_REQUEST_LOGS: AtomicU32 = AtomicU32::new(0);

/// [`LEAVE_REQUEST_OFFSET`] / [`LEAVE_REQUEST_NOW_OFFSET`] trace: the reason code and who asked.
fn log_leave_request(name: &'static str, regs: *mut Registers) {
    if LEAVE_REQUEST_LOGS.fetch_add(1, Ordering::Relaxed) >= 40 {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rcx = the session (two fields read), rdx = the code (by value).
        let r = unsafe { &*regs };
        let session = r.rcx as usize;
        let state = if session >= 0x10000 { unsafe { ((session + 0x3cc) as *const u32).read_volatile() } } else { 0 };
        let id = if session >= 0x10000 { unsafe { ((session + 0x3c8) as *const u32).read_volatile() } } else { 0 };
        let (rva, trail) = caller_of(r);
        log::info!(
            "session-probe: ★ LEAVE-REQUEST ({name}) — session={session:#x} id(+0x3c8)={id:#x} code={:#018x} \
             state(+0x3cc)={state} joiner={} caller rva={rva:#x} stack code rvas:{trail}",
            r.rdx,
            this_game_joins(),
        );
        // Fork (2026-12-02): each link's last packets and Steam's view, at the moment of the leave.
        crate::net_watch::log_links_now("a session leave was requested");
    }));
}

/// [`LEAVE_BY_ID_OFFSET`] trace: the network manager's `LeaveSession(id, n)` (the upper layer's
/// request). Read-only (the id swap of `join_swallow_fail` is retired).
fn log_leave_by_id(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rdx = the session id, r8 = a count (by value).
        let r = unsafe { &*regs };
        let joins = this_game_joins();
        let (rva, trail) = caller_of(r);
        if LEAVE_REQUEST_LOGS.fetch_add(1, Ordering::Relaxed) < 40 {
            log::info!(
                "session-probe: ★ LEAVE-BY-ID — manager={:#x} id={:#x} n={} joiner={joins} caller rva={rva:#x} \
                 stack code rvas:{trail}",
                r.rcx,
                r.rdx,
                r.r8,
            );
        }
    }));
}

/// The joiner's reload into the host's world (fork, 2026-12-01, static analysis of 2.7.2.0; join8 held
/// `Client/WaitReloadWait` with nothing on screen). `0x140cb29f0(G, dl)` sets protocol 3 (WaitReloadWait)
/// and calls `0x140A05310` on the reload controller `[[0x143D61EE0]+0xa8]`; `0x140A052E0` (called by the
/// update task at WaitInitData) sets that controller's `+0xe0` request flag unless the mode table entry
/// `0x143B18230 + 64*byte[ctrl]` has `+0x14 == 2`. A map-move machine (state at `+0x174`) is armed by
/// `0x1409fc780` (state 1), fired by `0x1409fecf0` (calls `0x140cb29f0`, state 2), and run on by
/// `0x1409fc150` (protocol 4 / 7). `0x140a45390` polls `[[rcx+0xa8]+0x24] == 1` and `[rcx+0xda]`.
const SET_WAIT_RELOAD_WAIT_OFFSET: usize = 0x1_40cb_29f0 - 0x1_4000_0000;
const RELOAD_REQUEST_OFFSET: usize = 0x1_40a0_52e0 - 0x1_4000_0000;
const MOVE_ARM_OFFSET: usize = 0x1_409f_c780 - 0x1_4000_0000;
const MOVE_FIRE_OFFSET: usize = 0x1_409f_ecf0 - 0x1_4000_0000;
const MOVE_RUN_OFFSET: usize = 0x1_409f_c150 - 0x1_4000_0000;
const RELOAD_POLL_OFFSET: usize = 0x1_40a4_5390 - 0x1_4000_0000;
const RELOAD_MODE_TABLE_OFFSET: usize = 0x1_43b1_8230 - 0x1_4000_0000;
static RELOAD_LOGS: AtomicU32 = AtomicU32::new(0);
/// Last logged value per per-frame hook (log on change only): fire, run, poll.
static MOVE_FIRE_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
static MOVE_RUN_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
static RELOAD_POLL_LAST: AtomicU64 = AtomicU64::new(u64::MAX);

/// A null-guarded read of `T` at `addr`.
fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects (hook arguments or their pointer fields).
    unsafe { (addr as *const T).read_volatile() }
}

fn reload_log(line: std::fmt::Arguments) {
    if RELOAD_LOGS.fetch_add(1, Ordering::Relaxed) < 200 {
        log::info!("session-probe: reload — {line}");
    }
}

fn log_set_wait_reload_wait(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers (read only).
        let r = unsafe { &*regs };
        let (rva, trail) = caller_of(r);
        let (step, d84) = game_step();
        reload_log(format_args!(
            "0x140cb29f0 sets WaitReloadWait (dl={}) step(+0xd88)={step:#x} join type(+0xd84)={d84} caller rva={rva:#x} \
             stack code rvas:{trail}",
            r.rdx & 0xff
        ));
        // The reload's destination as GameMan holds it now (an unmodded join's 0x1406FC820 writes these
        // from its join info: +0xac8 map, +0xacc/+0xad0/+0xad4 position, +0xae0 angle, +0xaf0 = 0,
        // +0xaf4 = -1).
        let base = ADMIT_EXE_BASE.load(Ordering::Relaxed);
        let gm = if base != 0 { peek::<usize>(base + GAME_MAN_OFFSET) } else { 0 };
        reload_log(format_args!(
            "destination now: map(+0xac8)={:#x} pos=({:.1}, {:.1}, {:.1}) angle(+0xae0)={:.2} +0xaf0={} +0xaf4={}; host's place={:?}",
            peek::<i32>(gm + 0xac8),
            peek::<f32>(gm + 0xacc),
            peek::<f32>(gm + 0xad0),
            peek::<f32>(gm + 0xad4),
            peek::<f32>(gm + 0xae0),
            peek::<i32>(gm + 0xaf0),
            peek::<i32>(gm + 0xaf4),
            host_dest()
        ));
        if JOIN_DEST_FROM_HOST.load(Ordering::Relaxed)
            && (r.rdx & 0xff) != 0
            && gm >= 0x10000
            && this_game_joins()
            && let Some((block, x, y, z, yaw)) = host_dest()
        {
            // SAFETY: GameMan is the game's live singleton; these are the fields 0x1406FC820 writes for
            // an unmodded join (load_target_block_id, multiplay_join_block_pos, the orientation vector,
            // the ceremony entity/target and the entryfilelist id), with the same types. +0xaf0 must be
            // 0 (anything else takes the ceremony path); +0xaf8 -1 = no entryfilelist (the guest's
            // preload is skipped). y is lifted 0.5 m so the spawn is not inside the floor.
            unsafe {
                ((gm + 0xac8) as *mut i32).write_volatile(block);
                ((gm + 0xacc) as *mut f32).write_volatile(x);
                ((gm + 0xad0) as *mut f32).write_volatile(y + 0.5);
                ((gm + 0xad4) as *mut f32).write_volatile(z);
                ((gm + 0xae0) as *mut [f32; 4]).write_volatile([0.0, yaw, 0.0, 0.0]);
                ((gm + 0xaf0) as *mut i32).write_volatile(0);
                ((gm + 0xaf4) as *mut i32).write_volatile(-1);
                ((gm + 0xaf8) as *mut i32).write_volatile(-1);
                ((gm + 0xafc) as *mut i32).write_volatile(0);
            }
            reload_log(format_args!(
                "join_dest_from_host: destination set to the host's place block={block:#x} pos=({x:.1}, {:.1}, {z:.1}) yaw={yaw:.2}",
                y + 0.5
            ));
        }
        // join_type_fix: give the joiner a join type before 0x14058E010 (called next) reads it.
        let fix = JOIN_TYPE_FIX.load(Ordering::Relaxed);
        if session_repeat() {
            // A later join of the same process finds the type of the join before still there: the fix no
            // longer needs it to read 0, and each of the two values is written only when it differs. On a
            // first join both writes are the ones of before.
            if fix != 0 && (r.rdx & 0xff) != 0 && this_game_joins() {
                let base = ADMIT_EXE_BASE.load(Ordering::Relaxed);
                let gm = if base != 0 { peek::<usize>(base + GAME_MAN_OFFSET) } else { 0 };
                if gm >= 0x10000 {
                    if d84 != fix {
                        // SAFETY: GameMan is the game's live singleton; +0xd84 is its i32 join type, which
                        // the game's own setter 0x14067BE90 writes the same way.
                        unsafe { ((gm + 0xd84) as *mut i32).write_volatile(fix) };
                    }
                    reload_log(format_args!("join_type_fix: join type (GameMan+0xd84) {d84} -> {fix} before the reload event"));
                    let pgd = peek::<usize>(peek::<usize>(base + GAME_DATA_MAN_OFFSET) + 8);
                    if pgd >= 0x10000 {
                        let before = peek::<u8>(pgd + 0xe5);
                        if before != 1 {
                            // SAFETY: our own live PlayerGameData; +0xE5 is its one-byte multiplay role.
                            unsafe { ((pgd + 0xe5) as *mut u8).write_volatile(1) };
                        }
                        reload_log(format_args!("join_type_fix: multiplay role (PlayerGameData+0xe5) {before} -> 1 (WhiteSummon)"));
                    }
                }
            }
        } else if fix != 0 && d84 == 0 && (r.rdx & 0xff) != 0 && this_game_joins() {
            let base = ADMIT_EXE_BASE.load(Ordering::Relaxed);
            let gm = peek::<usize>(base + GAME_MAN_OFFSET);
            if gm >= 0x10000 {
                // SAFETY: GameMan is the game's live singleton; +0xd84 is its i32 join type, which
                // the game's own setter 0x14067BE90 writes the same way.
                unsafe { ((gm + 0xd84) as *mut i32).write_volatile(fix) };
                reload_log(format_args!("join_type_fix: join type (GameMan+0xd84) 0 -> {fix} before the reload event"));
                // Fork (2026-12-01): the multiplay role too. An unmodded summon makes the joiner a
                // WhiteSummon (role 1); the driven join left it 0 = Host, so when the guest left, the
                // host's OnLeavePlayer (0x14058E880, which reads the leaving player's
                // PlayerGameData+0xE5) took it for "the session host left" and ran OnLeave_Limit -> the
                // go-home action -> the host's main menu. Set our own PlayerGameData ([GameDataMan+8])
                // role before our character data (0x08) goes to the host at HorseWait.
                let pgd = peek::<usize>(peek::<usize>(base + GAME_DATA_MAN_OFFSET) + 8);
                if pgd >= 0x10000 {
                    let before = peek::<u8>(pgd + 0xe5);
                    // SAFETY: our own live PlayerGameData; +0xE5 is its one-byte multiplay role.
                    unsafe { ((pgd + 0xe5) as *mut u8).write_volatile(1) };
                    reload_log(format_args!("join_type_fix: multiplay role (PlayerGameData+0xe5) {before} -> 1 (WhiteSummon)"));
                }
            }
        }
    }));
}

fn log_reload_request(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rcx = the reload controller (fields read, null-guarded).
        let r = unsafe { &*regs };
        let ctrl = r.rcx as usize;
        let base = ADMIT_EXE_BASE.load(Ordering::Relaxed);
        let idx = peek::<i8>(ctrl) as isize;
        let entry = (base + RELOAD_MODE_TABLE_OFFSET).wrapping_add_signed(idx * 64);
        let mode = if base != 0 { peek::<u32>(entry + 0x14) } else { 0 };
        let (rva, _) = caller_of(r);
        reload_log(format_args!(
            "0x140A052E0 reload request on ctrl={ctrl:#x} byte0={idx} mode(+0x14)={mode} (2 = request dropped) \
             e0 before={} caller rva={rva:#x}",
            peek::<u32>(ctrl + 0xe0)
        ));
    }));
}

fn log_move_arm(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rcx = the map-move machine, rdx = the request (fields read).
        let r = unsafe { &*regs };
        let (m, q) = (r.rcx as usize, r.rdx as usize);
        let (rva, trail) = caller_of(r);
        reload_log(format_args!(
            "0x1409fc780 arms map-move machine={m:#x} state(+0x174)={} req={q:#x} [+0x21]={} [+0x24]={:#x} \
             [+0x2c]={:#x} caller rva={rva:#x} stack code rvas:{trail}",
            peek::<u32>(m + 0x174),
            peek::<u8>(q + 0x21),
            peek::<u32>(q + 0x24),
            peek::<u32>(q + 0x2c)
        ));
    }));
}

/// Shared by the two per-frame map-move hooks: log when (state, +0x178, +0x188) changes.
fn log_move_state(which: &str, last: &AtomicU64, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rcx = the map-move machine (fields read, null-guarded).
        let r = unsafe { &*regs };
        let m = r.rcx as usize;
        let (state, f178, f188) = (peek::<u32>(m + 0x174), peek::<u32>(m + 0x178), peek::<u32>(m + 0x188));
        let key = (state as u64) | ((f178 as u64 & 0xffff) << 32) | ((f188 as u64 & 0xffff) << 48);
        if last.swap(key, Ordering::Relaxed) != key {
            reload_log(format_args!(
                "{which} machine={m:#x} state(+0x174)={state:#x} +0x178={f178:#x} +0x188={f188:#x} +0x1a1={} +0x1a2={}",
                peek::<u8>(m + 0x1a1),
                peek::<u8>(m + 0x1a2)
            ));
        }
    }));
}

fn log_move_fire(_name: &'static str, regs: *mut Registers) {
    log_move_state("0x1409fecf0 (fire)", &MOVE_FIRE_LAST, regs);
}

fn log_move_run(_name: &'static str, regs: *mut Registers) {
    log_move_state("0x1409fc150 (run)", &MOVE_RUN_LAST, regs);
}

fn log_reload_poll(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rcx = the poller's object (fields read, null-guarded).
        let r = unsafe { &*regs };
        let o = r.rcx as usize;
        let a8 = peek::<usize>(o + 0xa8);
        let (s24, da) = (peek::<u32>(a8 + 0x24), peek::<u8>(o + 0xda));
        let key = (s24 as u64) | ((da as u64) << 32) | (((a8 != 0) as u64) << 40);
        if RELOAD_POLL_LAST.swap(key, Ordering::Relaxed) != key {
            reload_log(format_args!(
                "0x140a45390 poll obj={o:#x} [+0xa8]={a8:#x} [[+0xa8]+0x24]={s24} [+0xda]={da} (runs the reload when 1 and set)"
            ));
        }
    }));
}

/// The join process's reload-ready handler `0x140a48ca0(Y, ..)` (fork, 2026-12-01, static analysis of
/// 2.7.2.0; join8 + reload trace: the client sat in WaitReloadWait with `0x140a45390` never running).
/// It sets `[Y+0xda] = 1` (the reload may start) only once every other member's entry in the list at
/// `[[Y+0xa8]+0x88]` (a ring; byte `+0x44` = that member's status) reads 2. Logged on change.
const RELOAD_READY_OFFSET: usize = 0x1_40a4_8ca0 - 0x1_4000_0000;
static RELOAD_READY_LAST: Mutex<String> = Mutex::new(String::new());

fn log_reload_ready(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rcx = the join process (fields and its member ring read,
        // null-guarded, at most 8 nodes).
        let r = unsafe { &*regs };
        let y = r.rcx as usize;
        let a8 = peek::<usize>(y + 0xa8);
        let head = peek::<usize>(a8 + 0x88);
        let mut members = String::new();
        let mut node = peek::<usize>(head);
        let mut n = 0;
        while node >= 0x10000 && node != head && n < 8 {
            members.push_str(&format!(" [{n}: +0x44={} +0x40={:#x}]", peek::<u8>(node + 0x44), peek::<u32>(node + 0x40)));
            node = peek::<usize>(node);
            n += 1;
        }
        let line = format!(
            "0x140a48ca0 reload-ready check Y={y:#x} d3={} d7={} d9={} da={} [+0xa8]={a8:#x} +0x99={} members={n}:{members}",
            peek::<u8>(y + 0xd3),
            peek::<u8>(y + 0xd7),
            peek::<u8>(y + 0xd9),
            peek::<u8>(y + 0xda),
            peek::<u8>(a8 + 0x99)
        );
        let Ok(mut last) = RELOAD_READY_LAST.lock() else { return };
        if *last != line {
            reload_log(format_args!("{line}"));
            *last = line;
        }
    }));
}

/// The reload/restart object at `[0x143D6EED8]` that a client's `WaitReloadWait` hands over to (fork,
/// 2026-12-01, static analysis of 2.7.2.0): `0x14058E010(obj)` (from `0x140cb29f0` with `dl = 1`, and from
/// the map-move arm), `0x14058e400()` (from the update task at `0xcb2ef4`: by game step, the reload
/// request `0x140A052E0` or `0x1401D34B0(1)`), `0x14058e530(obj, reason)` (a 7-way switch whose cases may
/// arm the map move through `0x140596470(obj+8, &req)`). The game step is `byte [GameMan+0xd88]`
/// (`0x14067A280`; GameMan at `0x143D709A8`), and `0x14067A600` reads `i32 [GameMan+0xd84]`.
const RESTART_KICK_OFFSET: usize = 0x1_4058_e010 - 0x1_4000_0000;
const RELOAD_BY_STEP_OFFSET: usize = 0x1_4058_e400 - 0x1_4000_0000;
const RESTART_REASON_OFFSET: usize = 0x1_4058_e530 - 0x1_4000_0000;
const MOVE_REQUEST_OFFSET: usize = 0x1_4059_6470 - 0x1_4000_0000;
const GAME_MAN_OFFSET: usize = 0x1_43d7_09a8 - 0x1_4000_0000;
static RESTART_REASON_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
/// The script side of the reload (fork, 2026-12-01, static analysis of 2.7.2.0): the Lua binding
/// `OnBeJoinStart_White` `0x14059C800` (needs the local player alive; queues the `SummonReloadStart`
/// event 4059), the `SummonReloadStart` binding `0x1405A1710`, and the function it calls,
/// `0x1405F83A0`, which sets protocol 4 (tail jump to `0x140CB29E0`) or 7.
const SCRIPT_JOIN_WHITE_OFFSET: usize = 0x1_4059_c800 - 0x1_4000_0000;
const SCRIPT_SUMMON_RELOAD_OFFSET: usize = 0x1_405a_1710 - 0x1_4000_0000;
const SUMMON_RELOAD_START_OFFSET: usize = 0x1_405f_83a0 - 0x1_4000_0000;

fn log_script_step(name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers (read only).
        let r = unsafe { &*regs };
        let (step, d84) = game_step();
        let (rva, _) = caller_of(r);
        reload_log(format_args!("script step {name} ran: step(+0xd88)={step:#x} join type(+0xd84)={d84} caller rva={rva:#x}"));
    }));
}

/// The map load's steps before `STEP_CreateDrawPlan` (which moves protocol 4 -> 5), from the
/// `MoveMapStep` state table built by `0x1400a40c0` (fork, 2026-12-01; join9 sat in WaitReload behind a
/// loading screen). Each is logged on its first call and every 600th call after, so the step the load
/// waits in shows.
const MOVE_MAP_STEPS: [(&str, usize); 10] = [
    ("MoveMapStep::STEP_BeginInit", 0x1_40af_6910),
    ("MoveMapStep::STEP_MsbLoad", 0x1_40af_a6e0),
    ("MoveMapStep::STEP_MsbLoadWait", 0x1_40af_ac60),
    ("MoveMapStep::STEP_WorldResWait", 0x1_40af_b4d0),
    ("MoveMapStep::STEP_CurrentLodBlockWait", 0x1_40af_70d0),
    ("MoveMapStep::STEP_LeaveSessionWait", 0x1_40af_9450),
    ("MoveMapStep::STEP_SignIn", 0x1_40af_ad90),
    ("MoveMapStep::STEP_SignInWaitAndLogIn", 0x1_40af_adc0),
    ("MoveMapStep::STEP_WaitChrTypeSyncReady_forInvadeNpcWorld", 0x1_40af_b360),
    ("MoveMapStep::STEP_CreateDrawPlan", 0x1_40af_6f90),
];
static MOVE_MAP_STEP_CALLS: Mutex<Vec<(&'static str, u32)>> = Mutex::new(Vec::new());

fn log_move_map_step(name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let Ok(mut calls) = MOVE_MAP_STEP_CALLS.lock() else { return };
        let n = match calls.iter_mut().find(|(s, _)| *s == name) {
            Some(entry) => {
                entry.1 += 1;
                entry.1
            }
            None => {
                calls.push((name, 1));
                1
            }
        };
        if n == 1 || n.is_multiple_of(600) {
            // SAFETY: ilhook entry registers (read only).
            let r = unsafe { &*regs };
            let (rva, _) = caller_of(r);
            let protocol = crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).protocol_state);
            reload_log(format_args!("{name} call #{n} (protocol {protocol:?}) caller rva={rva:#x}"));
        }
    }));
}

/// `[debug.probes] join_type_fix` (0 = off).
static JOIN_TYPE_FIX: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
/// `[debug.probes] join_dest_from_host`.
static JOIN_DEST_FROM_HOST: AtomicBool = AtomicBool::new(false);

/// `(byte [GameMan+0xd88], i32 [GameMan+0xd84])`: the game step and its companion value.
fn game_step() -> (u8, i32) {
    let base = ADMIT_EXE_BASE.load(Ordering::Relaxed);
    if base == 0 {
        return (0xff, 0);
    }
    let gm = peek::<usize>(base + GAME_MAN_OFFSET);
    (peek::<u8>(gm + 0xd88), peek::<i32>(gm + 0xd84))
}

fn log_restart_kick(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rcx = the reload object (one field read).
        let r = unsafe { &*regs };
        let (step, d84) = game_step();
        let (rva, trail) = caller_of(r);
        reload_log(format_args!(
            "0x14058E010 restart kick obj={:#x} [+8]={:#x} step(+0xd88)={step:#x} +0xd84={d84} caller rva={rva:#x} \
             stack code rvas:{trail}",
            r.rcx,
            peek::<usize>(r.rcx as usize + 8)
        ));
    }));
}

fn log_reload_by_step(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers (read only).
        let r = unsafe { &*regs };
        let (step, d84) = game_step();
        let (rva, _) = caller_of(r);
        reload_log(format_args!("0x14058e400 reload by step: step(+0xd88)={step:#x} +0xd84={d84} caller rva={rva:#x}"));
    }));
}

fn log_restart_reason(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rcx = the reload object, edx = the reason (by value).
        let r = unsafe { &*regs };
        let (step, d84) = game_step();
        let reason = r.rdx as u32;
        let key = (reason as u64) | ((step as u64) << 32) | (((d84 as u32 as u64) & 0xffff) << 40);
        if RESTART_REASON_LAST.swap(key, Ordering::Relaxed) != key {
            let (rva, trail) = caller_of(r);
            reload_log(format_args!(
                "0x14058e530 restart reason={reason} obj={:#x} [+8]={:#x} step(+0xd88)={step:#x} +0xd84={d84} \
                 caller rva={rva:#x} stack code rvas:{trail}",
                r.rcx,
                peek::<usize>(r.rcx as usize + 8)
            ));
        }
    }));
}

fn log_move_request(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook entry registers; rdx = a pointer to the request (its first dword read).
        let r = unsafe { &*regs };
        let (step, _) = game_step();
        let (rva, trail) = caller_of(r);
        reload_log(format_args!(
            "0x140596470 map-move request rcx={:#x} [rdx]={:#x} step(+0xd88)={step:#x} caller rva={rva:#x} \
             stack code rvas:{trail}",
            r.rcx,
            peek::<u32>(r.rdx as usize)
        ));
    }));
}

fn install_stall_b_trace(config: &Config) {
    let (do_create, do_join) = rung3_role(config);
    if !do_create && !do_join {
        return;
    }
    let exe_base = match unsafe { GetModuleHandleA(PCSTR::null()) } {
        Ok(h) => h.0 as usize,
        Err(e) => {
            log::error!("session-probe: stall-B trace — GetModuleHandle(NULL) failed: {e}");
            return;
        }
    };
    install_offset_hook("session-init-gate", exe_base + SESSION_INIT_GATE_OFFSET, log_session_init_gate);
    // One byte-checked, log-only hook on Fail(code) (two hooks on one site decode each other).
    let fail = exe_base + SESSION_FAIL_OFFSET;
    if prologue_ok("session-wait", fail, &SESSION_FAIL_PROLOGUE) {
        install_offset_hook("session-wait", fail, on_fail_call);
    }
    install_offset_hook("p2p-cb-84a0", exe_base + P2P_CB_A_OFFSET, log_p2p_socket_callback);
    install_offset_hook("p2p-cb-8420", exe_base + P2P_CB_B_OFFSET, log_p2p_socket_callback);
    install_offset_hook("p2p-cb-8620", exe_base + P2P_CB_C_OFFSET, log_p2p_socket_callback);
    install_offset_hook("p2p-evt-d550", exe_base + P2P_EVT_A_OFFSET, log_p2p_event_callback);
    install_offset_hook("p2p-evt-d560", exe_base + P2P_EVT_B_OFFSET, log_p2p_event_callback);
    install_offset_hook("p2p-evt-d570", exe_base + P2P_EVT_C_OFFSET, log_p2p_event_callback);
    // B4 (the client connect chain + host tag-handlers; SESSION-DRIVE.md > "P2P-EVENT + CLIENT-CONNECT
    // AIM SHEET"). All fn entries except tag0-bail, which is mid-function and prologue-guarded.
    install_offset_hook("connect-init", exe_base + CLIENT_CONNECT_INIT_OFFSET, log_client_connect_init);
    install_offset_hook("phase-fcdd0", exe_base + PHASE_FCDD0_OFFSET, log_phase_step);
    install_offset_hook("phase-fcfc0", exe_base + PHASE_FCFC0_OFFSET, log_phase_step);
    install_offset_hook("tag1-connstatus", exe_base + TAG1_HANDLER_OFFSET, log_tag1_handler);
    // Fork: who tells this game's session a member left (join5/6: at WaitInitData the joiner's session
    // is told the host left, and both rosters drop each other).
    ADMIT_EXE_BASE.store(exe_base, Ordering::Relaxed);
    install_offset_hook("member-left", exe_base + MEMBER_LEFT_OFFSET, log_member_left);
    // Fork: why the joiner's network session leaves (join6/7/8, docs/PORT-2.7.2.0.md item 11). Every
    // hook below only logs.
    install_offset_hook("step-set", exe_base + STEP_SET_OFFSET, log_step_set);
    install_offset_hook("step-push", exe_base + STEP_PUSH_OFFSET, log_step_push);
    if config.debug.probes.join_swallow_fail {
        log::info!("session-probe: join_swallow_fail is retired (ignored)");
    }
    install_offset_hook("leave-request", exe_base + LEAVE_REQUEST_OFFSET, log_leave_request);
    install_offset_hook("leave-request-now", exe_base + LEAVE_REQUEST_NOW_OFFSET, log_leave_request);
    install_offset_hook("leave-by-id", exe_base + LEAVE_BY_ID_OFFSET, log_leave_by_id);
    install_offset_hook("member-reset", exe_base + MEMBER_RESET_OFFSET, log_member_reset);
    // Fork: the reload into the host's world (join9). Log-only, per-frame ones log on change.
    JOIN_TYPE_FIX.store(config.debug.probes.join_type_fix, Ordering::Relaxed);
    JOIN_DEST_FROM_HOST.store(config.debug.probes.join_dest_from_host, Ordering::Relaxed);
    install_offset_hook("set-wait-reload-wait", exe_base + SET_WAIT_RELOAD_WAIT_OFFSET, log_set_wait_reload_wait);
    install_offset_hook("reload-request", exe_base + RELOAD_REQUEST_OFFSET, log_reload_request);
    // The arm and run sites are also pseudo_multi's ceremony start and cleanup (one hook per site): with
    // `gameplay.solo_rules` on, pseudo_multi hooks them (after this function) and passes each call on to
    // `on_move_arm` / `on_move_run`; with it off pseudo_multi is not installed and the tracers sit here,
    // byte-checked with pseudo_multi's guards.
    if config.gameplay.solo_rules {
        log::info!(
            "session-probe: move-arm and move-run are traced through pseudo_multi's hooks (gameplay.solo_rules is on)"
        );
    } else {
        let arm = exe_base + MOVE_ARM_OFFSET;
        if prologue_ok("move-arm", arm, &crate::pseudo_multi::CEREMONY_START_PROLOGUE) {
            install_offset_hook("move-arm", arm, log_move_arm);
        }
    }
    install_offset_hook("move-fire", exe_base + MOVE_FIRE_OFFSET, log_move_fire);
    if !config.gameplay.solo_rules {
        let run = exe_base + MOVE_RUN_OFFSET;
        if prologue_ok("move-run", run, &crate::pseudo_multi::CLEANUP_PROLOGUE) {
            install_offset_hook("move-run", run, log_move_run);
        }
    }
    install_offset_hook("reload-poll", exe_base + RELOAD_POLL_OFFSET, log_reload_poll);
    install_offset_hook("reload-ready", exe_base + RELOAD_READY_OFFSET, log_reload_ready);
    install_offset_hook("restart-kick", exe_base + RESTART_KICK_OFFSET, log_restart_kick);
    install_offset_hook("reload-by-step", exe_base + RELOAD_BY_STEP_OFFSET, log_reload_by_step);
    install_offset_hook("restart-reason", exe_base + RESTART_REASON_OFFSET, log_restart_reason);
    install_offset_hook("move-request", exe_base + MOVE_REQUEST_OFFSET, log_move_request);
    install_offset_hook("OnBeJoinStart_White", exe_base + SCRIPT_JOIN_WHITE_OFFSET, log_script_step);
    install_offset_hook("SummonReloadStart", exe_base + SCRIPT_SUMMON_RELOAD_OFFSET, log_script_step);
    install_offset_hook("summon-reload-start", exe_base + SUMMON_RELOAD_START_OFFSET, log_script_step);
    RIG_SAME_CHARACTER_OK.store(config.debug.probes.rig_same_character_ok, Ordering::Relaxed);
    install_offset_hook("base-data-id-check", exe_base + BASE_DATA_ID_CHECK_OFFSET, rig_base_data_id);
    // (The go-home wrapper 0x140596450 and, run 33, the warp core 0x1405F8E70 itself belong to solo_rules'
    // hooks, which refuse to stack on another hook: this log-only trace took the warp core first and
    // solo_rules' gate never installed — no guest travel, no trip reports. solo_rules logs its callers.)
    if !config.gameplay.solo_rules {
        install_offset_hook("return-home", exe_base + RETURN_HOME_OFFSET, log_return_home);
        install_offset_hook("return-home-event", exe_base + RETURN_HOME_EVENT_OFFSET, log_return_home);
    }
    install_offset_hook("send-character", exe_base + SEND_CHR_OFFSET, log_spawn_step);
    // (No hook at SEND_CHR_DONE_OFFSET 0x140CA1DB4: eight branches of 0x140CA1B40 jump to 0x140CA1DBB,
    // inside the bytes a hook there steals; the guest crashed with ILLEGAL_INSTRUCTION at +0xca1dbe the
    // first time one of them ran, 2026-12-01. Mid-function hooks need a branch-target check first.)
    install_offset_hook("send-character-all", exe_base + SEND_CHR_ALL_OFFSET, log_spawn_step);
    install_offset_hook("create-remote-player", exe_base + CREATE_REMOTE_OFFSET, log_spawn_step);
    for (name, addr) in MOVE_MAP_STEPS {
        install_offset_hook(name, exe_base + addr - 0x1_4000_0000, log_move_map_step);
    }
    let tb = exe_base + TAG0_BAIL_OFFSET;
    if prologue_ok("tag0-bail", tb, &TAG0_BAIL_PROLOGUE) {
        install_offset_hook("tag0-bail", tb, log_tag0_bail);
    }
    // B5: the host send phase + the real game SendP2PPacket (does the game emit any real packet?).
    install_offset_hook("host-send-phase", exe_base + HOST_SEND_PHASE_OFFSET, log_host_send_phase);
    install_offset_hook("game-sendp2p", exe_base + GAME_SEND_OFFSET, log_game_send);
    log::info!(
        "session-probe: stall-B trace installed (init gate 0x1423ffdc0 + Fail(code) 0x1423ff8b0 + \
         P2P registrars 0x1423fc450/c3d0/c5d0 + REAL P2P callbacks 0x142401500/510/520; session state \
         polled per-frame from the FSM probe) — B0/B1 of docs/SESSION-DRIVE.md > \"STALL-B HANDSHAKE \
         AIM SHEET\""
    );
    STALL_B_ON.store(true, Ordering::Relaxed);
}

/// The stall-B trace is installed: pseudo_multi's hooks on the two shared sites pass their calls on.
static STALL_B_ON: AtomicBool = AtomicBool::new(false);

/// From pseudo_multi's hook on the ceremony start `0x1409fc780` (the map-move arm): the reload trace.
pub(crate) fn on_move_arm(regs: *mut Registers) {
    if STALL_B_ON.load(Ordering::Relaxed) {
        log_move_arm("move-arm", regs);
    }
}

/// From pseudo_multi's hook on the ceremony cleanup `0x1409fc150` (the map-move run): the reload trace.
pub(crate) fn on_move_run(regs: *mut Registers) {
    if STALL_B_ON.load(Ordering::Relaxed) {
        log_move_run("move-run", regs);
    }
}

/// teardown-handler tracer: fires when the DLNW3D async teardown handler `0x1423f8680` runs (the transport
/// reacting to a connection-down). Logs rcx (the container) + `lobby_state`/`[container+0x7c0]` status, so
/// we can confirm this is what tears the driven host down. Read-only.
fn log_teardown_handler(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook hands us the entry registers; rcx = the container (`ManagerImplSteam@DLNR3D`),
        // and `+0x7c0` is its in-bounds status bitfield. Both reads are null-guarded.
        let r = unsafe { &*regs };
        let container = r.rcx as usize;
        let status = if container != 0 {
            unsafe { ((container + 0x7c0) as *const u32).read_volatile() }
        } else {
            0
        };
        log::info!(
            "session-probe: teardown-handler — 0x1423f8680(container={container:#x}) [+0x7c0]={status:#x} \
             (async connection-down teardown; if this fires at the ~2s teardown, the solo host has no real peer)",
        );
    }));
}

/// Raw-patch `bytes` over a charted function entry (e.g. `[0xC3]` = `ret`, or `[0xB0,0x01,0xC3]` =
/// `mov al,1; ret`). Flips the page to RWX, writes, restores protection, flushes the icache. Returns the
/// error string on failure. Used by `suppress_leave` to force host-setup's online-availability gate true.
fn patch_bytes(addr: usize, bytes: &[u8]) -> Result<(), String> {
    use windows::Win32::System::Memory::{
        PAGE_EXECUTE_READWRITE, PAGE_PROTECTION_FLAGS, VirtualProtect,
    };
    // SAFETY: `addr` is a charted, resident function entry in our own process image. We flip its page(s) to
    // RWX, overwrite the leading bytes, restore the old protection, and flush the icache — the standard
    // in-process code patch. The caller supplies a self-contained instruction sequence ending in `ret`.
    unsafe {
        let n = bytes.len();
        let mut old = PAGE_PROTECTION_FLAGS(0);
        VirtualProtect(addr as *const _, n, PAGE_EXECUTE_READWRITE, &mut old)
            .map_err(|e| format!("VirtualProtect(RWX) failed: {e}"))?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), addr as *mut u8, n);
        let _ = VirtualProtect(addr as *const _, n, old, &mut old);
        let _ = windows::Win32::System::Diagnostics::Debug::FlushInstructionCache(
            windows::Win32::System::Threading::GetCurrentProcess(),
            Some(addr as *const _),
            n,
        );
    }
    Ok(())
}

/// Leg-B entry tracer: confirms we reach leg B and reads reject #1's readiness flag (`[NetworkSession
/// +0x10]`) at the real call site. Read-only **except** the opt-in [`fabricate_slot_array`] write when
/// `fabricate_slot_array` is armed. Firewalled against unwind across the FFI boundary.
fn log_legb_entry(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook hands us the saved registers; rcx is the NetworkSession the game just passed
        // to leg B, so `+0x10` is an in-bounds read of that live object.
        let r = unsafe { &*regs };
        let ns = r.rcx as usize;
        if ns == 0 {
            log::info!("session-probe: gate-trace legb-entry — NetworkSession (rcx) null");
            return;
        }
        let rd = |off: usize| unsafe { ((ns + off) as *const u32).read_volatile() };
        // [+0x10] = reject #1 readiness flag. [+0x20]/[+0x24] = the session-slot array's capacity/count
        // on the NetworkSession itself: leg B's *tail* stores the new session object at array[count] only
        // if count < capacity (`cmp [+0x24],[+0x20]; jae fail`). If capacity (+0x20) is 0 offline, the
        // store can't happen even after a successful finalize → FailedToCreateSession (the capacity-0
        // hypothesis). See docs/SESSION-DRIVE.md > "Rig result (2026-06-29 …)".
        // NB: rig-guide `rung3-create-drive`'s drive-watch branch matches the `cap=0 ` token below (the
        // trailing space is load-bearing — it pins the exact zero); keep the `[+0x20]cap={}` rendering.
        log::info!(
            "session-probe: gate-trace legb-entry REACHED — NetworkSession={ns:#x} reject#1 [+0x10]={} \
             slot-array [+0x20]cap={} [+0x24]count={} (cap 0 => leg B tail can't store the session)",
            rd(0x10),
            rd(SLOT_ARRAY_CAP_OFF),
            rd(SLOT_ARRAY_COUNT_OFF),
        );
        // Slot-array fabrication (only when armed by `fabricate_slot_array`). We're at leg-B entry, so
        // `ns` (rcx) is the exact NetworkSession leg B will store into and we run BEFORE its tail
        // `cmp count,capacity`; sizing the array here is what lets the tail push succeed offline.
        if FABRICATE_SLOT_ARRAY.load(Ordering::Relaxed) {
            fabricate_slot_array(ns);
        }
    }));
}

/// Fabricate an empty session-slot array on the `NetworkSession` at `ns` (rcx at leg-B entry) so leg
/// B's tail store has room. No-op unless the array is still unallocated (both `capacity @+0x20` and
/// `base @+0x18` read 0), so we never clobber one a real session set up. Points `base` at a leaked,
/// zero-filled pointer buffer, sets `capacity` = [`FABRICATED_SLOT_CAPACITY`], and explicitly zeroes
/// `count @+0x24` so the buffer is indexed from slot 0 (leg B's tail store is `base[count++]`, so a
/// stale nonzero count would store past slot 0 / past the buffer — offline `count` is 0, but we don't
/// rely on that).
///
/// The buffer is process-**leaked** on purpose: leg B stores raw pointers into it and the session then
/// reads them, so it must outlive the session, and we have no clean unhook point. The tradeoff (the
/// game may try to free this foreign pointer on teardown) is documented on the
/// `[debug.probes] fabricate_slot_array` config flag and is acceptable for a one-shot *does-create-
/// reach-Host?* proof — the free would be at disconnect, after the transition we measure.
fn fabricate_slot_array(ns: usize) {
    // SAFETY: `ns` is the live NetworkSession leg B was just handed (rcx); `+0x18/+0x20/+0x24` are its
    // slot-array control fields, well within the object. Read the current capacity/base to decide, then
    // (only if empty) write the fabricated base+capacity. Data writes on a heap object — no code patch,
    // no VirtualProtect needed.
    let cap_ptr = (ns + SLOT_ARRAY_CAP_OFF) as *mut u32;
    let base_ptr = (ns + SLOT_ARRAY_BASE_OFF) as *mut usize;
    let count_ptr = (ns + SLOT_ARRAY_COUNT_OFF) as *mut u32;
    let cap = unsafe { cap_ptr.read_volatile() };
    let base = unsafe { base_ptr.read_volatile() };
    if cap != 0 || base != 0 {
        log::info!(
            "session-probe: fabricate-slot-array — already sized (cap={cap} base={base:#x}); leaving intact",
        );
        return;
    }
    // Leaked, zero-filled backing store of `FABRICATED_SLOT_CAPACITY` pointer slots. `Vec::leak` gives
    // a `'static` slice whose storage is never reclaimed by us — a stable base for the process lifetime.
    let buf: &'static mut [usize] = vec![0usize; FABRICATED_SLOT_CAPACITY as usize].leak();
    let new_base = buf.as_mut_ptr() as usize;
    // Write base first, then count=0, then capacity last: capacity is the field leg B's tail gates on
    // (`cmp count,capacity`), so publishing it last means any reader that sees a nonzero capacity also
    // sees the matching base + a from-zero count. Zeroing count makes the "indexed from slot 0"
    // postcondition real rather than assumed (offline it's already 0). All are `NetworkSession`-thread
    // sequential (leg B is driven synchronously on the main thread), so there's no cross-thread reader.
    unsafe {
        base_ptr.write_volatile(new_base);
        count_ptr.write_volatile(0);
        cap_ptr.write_volatile(FABRICATED_SLOT_CAPACITY);
    }
    log::info!(
        "session-probe: fabricate-slot-array — sized empty array on NetworkSession={ns:#x}: \
         base(+0x18)={new_base:#x} capacity(+0x20)={FABRICATED_SLOT_CAPACITY} count(+0x24)=0 \
         (leg B tail can now store the session; buffer is process-leaked — teardown caveat applies)",
    );
}

/// 4th-gate tracer: reaching here means rejects #1–3 passed. Reads the session-object config fields the
/// gate (`0x142401750`) + its helper (`0x1423fef10`) require nonzero — all-zero is the offline veto.
/// Read-only; firewalled against unwind across the FFI boundary.
fn log_create_gate4(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: rcx is the freshly-built `0x5f8`-byte session object; every offset read below is
        // well within its bounds. Read-only.
        let r = unsafe { &*regs };
        let o = r.rcx as usize;
        if o == 0 {
            log::info!("session-probe: gate-trace create-gate4 — session obj (rcx) null");
            return;
        }
        let rd = |off: usize| unsafe { ((o + off) as *const u32).read_volatile() };
        log::info!(
            "session-probe: gate-trace create-gate4 REACHED (rejects #1-3 passed) — obj={o:#x} \
             gate[+0x3b0]={} gate[+0x3b4]={} helper[+0x68..0x78]=[{},{},{},{},{}] \
             (gate vetoes iff +0x3b0==0 && +0x3b4==0; helper bails if any of the five is 0)",
            rd(0x3b0),
            rd(0x3b4),
            rd(0x68),
            rd(0x6c),
            rd(0x70),
            rd(0x74),
            rd(0x78),
        );
    }));
}

/// legb-finalize tracer: fires at leg B's cleanup block (`0x1423f9c82`, the create-failure path).
/// Reports the finalize handle (`esi`), the registry-id counter *after* finalize, and the slot-array
/// cap/count — the datum that distinguishes *why* the fabricate+peer drive still fails
/// (docs/SESSION-DRIVE.md > "Leg B Post-Capacity Tail Charted"): `handle=0` means finalize
/// (`0x1423feaf0`) returned a zero registry-node id, and `post-next-id=1` with fabrication armed means
/// id `0` was consumed pre-store — i.e. the counter at `[[NetworkSession+0x08]+0x6b8]` started at 0.
/// `handle!=0` would instead point at the capacity branch (fabrication not landing on the object leg B
/// used). Read-only; unwind-firewalled.
fn log_legb_finalize(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: at this charted cleanup block `esi` = the finalize handle, `rdi` = the session object,
        // `rbx` = the NetworkSession (all set upstream in leg B). The field reads below are in-bounds on
        // those live objects; all read-only.
        let r = unsafe { &*regs };
        let handle = r.rsi as u32;
        let session_obj = r.rdi as usize;
        let ns = r.rbx as usize;
        let (cap, count) = if ns != 0 {
            unsafe {
                (
                    ((ns + SLOT_ARRAY_CAP_OFF) as *const u32).read_volatile(),
                    ((ns + SLOT_ARRAY_COUNT_OFF) as *const u32).read_volatile(),
                )
            }
        } else {
            (0, 0)
        };
        // post-finalize registry-id counter: `*(*(session_obj+0x58)+0x6b8)`. If finalize consumed id 0
        // (the zero-handle model), the post-increment read is 1. `None` if a pointer link is null.
        let next_id = if session_obj != 0 {
            let sub = unsafe { ((session_obj + SESSION_OBJ_SUB_OFF) as *const usize).read_volatile() };
            (sub != 0).then(|| unsafe { ((sub + REGISTRY_NEXT_ID_OFF) as *const u32).read_volatile() })
        } else {
            None
        };
        log::info!(
            "session-probe: gate-trace legb-finalize REACHED (create failed) — handle(esi)={handle} \
             post-next-id={next_id:?} slot-array cap={cap} count={count} \
             (handle 0 => finalize 0x1423feaf0 returned a zero registry-node id; post-next-id 1 with \
             fabricate armed => id 0 was consumed before the slot store)",
        );
    }));
}

/// legb-finhandle tracer: fires at `0x1423f9c65` on **every** leg-B finalize (the instruction after
/// `call 0x1423feaf0`, so `eax` = the finalize handle, before the `je` to cleanup). Reports the handle
/// plus the registry-id counter and slot cap/count — read *before* the capacity check/store. Its value
/// vs. [`log_legb_finalize`] (the failure-only cleanup hook): if this fires with `handle!=0` and
/// `cap>0` but the cleanup hook does NOT and create still fails, leg B stored successfully and the
/// veto is post-leg-B (create-gate4 or later); `handle=0` confirms the zero registry-node id model.
/// Read-only; unwind-firewalled.
fn log_legb_finhandle(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: at this charted post-finalize site `eax` = the finalize handle, `rbx` = the
        // NetworkSession, `rdi` = the session object. In-bounds field reads on live objects; read-only.
        let r = unsafe { &*regs };
        let handle = r.rax as u32;
        let session_obj = r.rdi as usize;
        let ns = r.rbx as usize;
        let (cap, count) = if ns != 0 {
            unsafe {
                (
                    ((ns + SLOT_ARRAY_CAP_OFF) as *const u32).read_volatile(),
                    ((ns + SLOT_ARRAY_COUNT_OFF) as *const u32).read_volatile(),
                )
            }
        } else {
            (0, 0)
        };
        let next_id = if session_obj != 0 {
            let sub = unsafe { ((session_obj + SESSION_OBJ_SUB_OFF) as *const usize).read_volatile() };
            (sub != 0).then(|| unsafe { ((sub + REGISTRY_NEXT_ID_OFF) as *const u32).read_volatile() })
        } else {
            None
        };
        log::info!(
            "session-probe: gate-trace legb-finhandle REACHED (leg B reached its tail) — \
             handle(eax)={handle} post-next-id={next_id:?} slot-array cap={cap} count={count} \
             (fires pre-store; handle!=0 && cap>0 => store should succeed => any failure is post-leg-B)",
        );
    }));
}

/// Hook A tracer: at gate4's `test al,al` after `call 0x1423fef10`, so `al` is the helper's return.
/// `al==0` ⇒ gate4 returns false ⇒ the confirmed rung-3 create veto. Read-only; unwind-firewalled.
fn log_gate4_helper_ret(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let al = unsafe { &*regs }.rax as u8;
        log::info!(
            "session-probe: gate-trace gate4-helper-ret — helper 0x1423fef10 returned al={al} \
             (0 => create-gate4 returns false => leg B skips finalize => create fails)",
        );
    }));
}

/// Hook B tracer: at the helper's `test al,al` after `call [container_vtable+8]`, so `al` is the
/// Arxan-encoded vmethod's verdict — the money datum. `al==0` proves that encoded vmethod is the sole
/// in-world veto (it's statically undecodable). It also captures that vmethod's live target, once
/// ([`vmethod_target`]): the function whose predicate is the create veto. Read-only; unwind-firewalled.
fn log_gate4_vmethod(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook's saved registers at the hook. rdi is callee-saved and still holds the session,
        // whose three links the helper itself read a few instructions earlier: reads of live memory.
        let r = unsafe { &*regs };
        if !VMETHOD_TARGET_CAPTURED.load(Ordering::Relaxed)
            && let Some((vtable, target)) = vmethod_target(&peek::<usize>, r.rdi as usize)
        {
            VMETHOD_TARGET_CAPTURED.store(true, Ordering::Relaxed);
            log::info!(
                "session-probe: vmethod-target CAPTURED — live container vtable={vtable:#x}, create-veto \
                 vmethod [vtable+8]={target:#x} (read from the session in rdi at the verdict hook)",
            );
        }
        let al = r.rax as u8;
        log::info!(
            "session-probe: gate-trace gate4-vmethod — Arxan-encoded vmethod [[session_obj+0x58]+8] \
             returned al={al} (0 => THIS is the create veto; the decisive predicate is inside the \
             encoded vmethod, so seed its input / capture its decoded target per L3)",
        );
    }));
}

/// gate2-ret localizer: at `0x1423f684c` (`test al,al` after the establish handler's `call
/// [vtable+0x68]` = the session-established handler `0x1423f8820`), `al` = that handler's return. The
/// handler bails to cleanup (and returns 0) if `al==0`, so this pins whether the bail is gate2 (before
/// the builder). Latch once; read-only; unwind-firewalled.
fn log_gate2_ret(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if GATE2_RET_CAPTURED.swap(true, Ordering::Relaxed) {
            return;
        }
        let al = unsafe { &*regs }.rax as u8;
        log::info!(
            "session-probe: gate2-ret — establish handler's [vtable+0x68] (session-established 0x1423f8820) \
             returned al={al} (0 => handler bails HERE, before the builder; nonzero => proceeds to the \
             [container+0xa0]&0x40 build/copy branch)",
        );
    }));
}

/// builder-entry localizer: fires IFF the establish handler reaches the connection builder thunk
/// `0x1423f8660` (`container->vtable[0x80]` on the live `ManagerImplSteam` vtable). Proves the handler
/// got past gate1/gate2 and the `[container+0xa0]&0x40` bit into the build path. `rcx`=container,
/// `rdx`=`&local_struct` (built from our descriptor), `r8b`=`[desc+0x3d]` (sub-builder selector:
/// nonzero→`0x14263b290`, zero→`0x14263b3f0`). `[rdx]`=`[container+0x48]` (heap ptr) is the first-qword
/// input the builder null-checks. Latch once; read-only; unwind-firewalled.
fn log_builder_entry(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if BUILDER_ENTRY_CAPTURED.swap(true, Ordering::Relaxed) {
            return;
        }
        let r = unsafe { &*regs };
        let (container, local, sel) = (r.rcx as usize, r.rdx as usize, r.r8 as u8);
        // SAFETY: `local` = `&[rbp-0x49]` the handler just filled; its first qword is `[container+0x48]`.
        let first = if local != 0 { unsafe { (local as *const usize).read_volatile() } } else { 0 };
        log::info!(
            "session-probe: builder-entry REACHED — vtable[0x80] builder thunk 0x1423f8660 \
             (container={container:#x}, &local={local:#x}, [local]={first:#x}, selector [desc+0x3d]={sel} => \
             {}) — the handler passed gate1+gate2+the 0xa0 bit; any create failure now is builder-internal",
            if sel != 0 {
                "0x14263b290"
            } else {
                "0x14263b3f0"
            },
        );
    }));
}

/// veto-field tracer: at the real veto vmethod entry (`0x1423f82e0`), `rcx` = the container. Reads
/// `[container+0x7c0]` and reports bit 2 — the vmethod returns false when it's clear (the offline
/// create veto). Confirms the field + points at the lever (set bit 2 before create). Read-only.
fn log_veto_field(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if VETO_FIELD_READ.load(Ordering::Relaxed) {
            return;
        }
        // SAFETY: `rcx` at this entry = the container object; `+0x7c0` is an in-bounds dword field
        // (the object is ~0x800+ bytes). Read-only.
        let r = unsafe { &*regs };
        let container = r.rcx as usize;
        if container == 0 {
            return;
        }
        let field_ptr = (container + VETO_FIELD_OFF) as *mut u32;
        let field = unsafe { field_ptr.read_volatile() };
        // Real-init lever: drive the container's session-established handler 0x1423f8820(this=container)
        // so it populates +0x7c0 bit2, +0x7f8 identity, and the +0x708 connection FOR REAL (past its
        // live-Steam-context gate), instead of fabricating stubs. One-shot (reuses VETO_FIELD_READ's
        // latch below is separate — guard here so we only drive once).
        if DRIVE_SESSION_ESTABLISHED.load(Ordering::Relaxed) && !VETO_FIELD_READ.load(Ordering::Relaxed) {
            let fn_addr = SESSION_ESTABLISHED_FN.load(Ordering::Relaxed);
            let before_bit2 = (field >> 2) & 1;
            let before_708 = unsafe { ((container + 0x708) as *const usize).read_volatile() };
            if fn_addr != 0 {
                // SAFETY: 0x1423f8820 is ManagerImplSteam's session-established handler; win64 ABI, rcx =
                // this = the live container. It self-inits its Steam contexts and returns; a fault inside
                // is caught by the crashdump SEH handler (this catch_unwind can't catch a SIGSEGV).
                let handler: extern "win64" fn(usize) = unsafe { std::mem::transmute(fn_addr) };
                log::info!(
                    "session-probe: veto-field — DRIVING session-established handler 0x1423f8820(container={container:#x}) \
                     [before: bit2={before_bit2} +0x708={before_708:#x}]",
                );
                handler(container);
                let after = unsafe { field_ptr.read_volatile() };
                let after_708 = unsafe { ((container + 0x708) as *const usize).read_volatile() };
                let after_7f8 = unsafe { ((container + 0x7f8) as *const usize).read_volatile() };
                log::info!(
                    "session-probe: veto-field — handler returned; container now [+0x7c0]={after:#x} \
                     bit2={} +0x708={after_708:#x} +0x7f8={} (nonzero => REAL init worked)",
                    (after >> 2) & 1,
                    crate::privacy::word(after_7f8 as u64),
                );
            }
        }
        // NATIVE-BUILDER experiment: drive the game's own connection-establish handler 0x1423f67d0 to
        // build + wrap + store a connection at [container+0x708] the game's way (via the Arxan native
        // builder container->vtable[0x80]). Answers whether the DLNW3D builder runs offline at all.
        if DRIVE_ESTABLISH_HANDLER.load(Ordering::Relaxed) {
            drive_establish_handler(container);
        }
        // SEAM: build a real SocketManagerHolder@DLNR3D around our standup connection and land it at
        // [container+0x708], so the driven create's ConnectionRefInfo loop reads a valid refcountable
        // object (refcount at +8) instead of null. This is the charted replacement for the hollow
        // fabrication below. We're at the veto vmethod entry (rcx=container) — the same container create
        // uses ([SessionSteam+0x58]) — and this fires before the +0x708 read in the gate4 helper.
        if LAND_SOCKET_HOLDER.load(Ordering::Relaxed) {
            land_socket_holder(container);
        }
        // L3 lever: set bit 2 before the vmethod reads it (a few instructions ahead at 0x1423f82fb),
        // so its `test bit2; je return-false` first predicate passes. Only writes when armed + clear.
        if SET_CREATE_VETO_BIT.load(Ordering::Relaxed) {
            if (field >> 2) & 1 == 0 {
                unsafe { field_ptr.write_volatile(field | 0b100) };
                log::info!(
                    "session-probe: veto-field — LEVER set bit2 on container={container:#x} \
                     [+0x7c0] {field:#x} -> {:#x} (testing whether create now passes)",
                    field | 0b100,
                );
            }
            // Also fabricate the null sibling sub-object at [container+0x708]: the helper reads it as
            // ctor arg (rdx), which is stored at new_obj+0x18 and refcounted (lock xadd [rdx+8]). A
            // leaked zeroed buffer with refcount=1 at +8 lets the ctor complete; further use of it will
            // fault next (the backtrace then localizes the next missing field). Whack-a-mole toward a
            // working create, one crash at a time.
            let sub_ptr = (container + 0x708) as *mut usize;
            if unsafe { sub_ptr.read_volatile() } == 0 {
                let buf: &'static mut [usize] = vec![0usize; 0x100].leak(); // 0x800 bytes, generous
                let obj = buf.as_mut_ptr() as usize;
                unsafe { ((obj + 8) as *mut u32).write_volatile(1) }; // refcount = 1
                unsafe { sub_ptr.write_volatile(obj) };
                log::info!(
                    "session-probe: veto-field — LEVER fabricated [container+0x708]={obj:#x} \
                     (leaked 0x800B, refcount=1) to get past ctor 0x1423f71e0",
                );
            }
        }
        if !VETO_FIELD_READ.swap(true, Ordering::Relaxed) {
            log::info!(
                "session-probe: veto-field — container={container:#x} [+0x7c0]={field:#x} bit2={} \
                 (vmethod returns false when bit2==0 => the create veto; lever: set bit2 before create)",
                (field >> 2) & 1,
            );
        }
    }));
}

/// The DLNW3D singleton cell the establish handler's readiness gate reads (its helper `0x1423f8f50`
/// loads it), and the readiness byte right after it. Offsets from the image base, as every address here.
const DLNW3D_SINGLETON_OFFSET: usize = 0x1_4485_9ef0 - 0x1_4000_0000;
const DLNW3D_SINGLETON_READY_OFFSET: usize = 0x1_4485_9ef8 - 0x1_4000_0000;

/// Drive the game's own connection-establish handler `0x1423f67d0(container, descriptor)` — the native
/// path that calls the Arxan builder `container->vtable[0x80]` to construct a fully-wired `SteamConnection`,
/// wraps it in a `SocketManagerHolder`, and stores it at `[container+0x708]` + addrefs. This is the
/// experiment: does the DLNW3D builder run offline? No-op if `+0x708` is already populated. Sets the
/// handler's entry preconditions (`[container+0x40]=1`, `[container+0x41]=0`) and hands it a leaked, mostly
/// zeroed descriptor with a guessed connection-count field (`desc+0 = 1` — the field that, if the stack
/// struct flows to the connection-creator as its params, becomes `params+0x18` = count).
fn drive_establish_handler(container: usize) {
    // SAFETY: `container` = the veto vmethod's live `ManagerImpl@DLNR3D`; `+0x708` is an in-bounds qword.
    let slot = (container + 0x708) as *mut usize;
    if unsafe { slot.read_volatile() } != 0 {
        return; // already populated — don't double-drive
    }
    let fn_addr = ESTABLISH_HANDLER_FN.load(Ordering::Relaxed);
    if fn_addr == 0 {
        return;
    }
    // Preconditions: the handler bails at entry unless [container+0x40]==1 and [container+0x41]==0.
    // SAFETY: both are in-bounds byte flags on the container.
    let p40 = (container + 0x40) as *mut u8;
    let p41 = (container + 0x41) as *mut u8;
    let (before40, before41) = unsafe { (p40.read_volatile(), p41.read_volatile()) };
    unsafe {
        p40.write_volatile(1);
        p41.write_volatile(0);
    }
    // Leaked descriptor. The handler copies dwords [desc+0..0x34] into the builder's local[0x18..], which
    // the socketmgr sub-init then copies into socketmgr[0x58..0xa0] — the config region a ZEROED input
    // clobbers (2026-07-05 finding: the builder's socketmgr init fails for this reason while
    // land_socket_holder's succeeds). PATH A: seed [desc+0..0x48] from the stood-up socketmgr's post-ctor
    // defaults (socketmgr[0x58..0xa0]) so the builder builds a configured socketmgr. Caveat: the handler's
    // input→local copy has GAPS (local[0x30/0x34/0x4c] aren't sourced from input → some defaults stay stack
    // garbage), so this cycle tests empirically whether that's fatal (→ path B) or the build proceeds.
    let desc: &'static mut [u8] = vec![0u8; 0x140].leak();
    let desc_ptr = desc.as_mut_ptr() as usize;
    let standup = STANDUP_CONNECTION.load(Ordering::Relaxed);
    if standup != 0 {
        // SAFETY: `standup` is the published socket-manager wrapper; [+8] is its socketmgr, whose
        // [0x58..0xa0] config region is in-bounds (the object is 0x150 bytes). Read-only copy into our buf.
        let socketmgr = unsafe { ((standup + 8) as *const usize).read_volatile() };
        if socketmgr != 0 {
            // Fork (2026-12-01, static analysis of 2.7.2.0): the handler maps the descriptor with gaps
            // (0x1423f688b..0x1423f68e2): desc[0x00..0x18] -> socketmgr[0x58..0x70], (constants 0 and
            // 0x478 -> [0x70]/[0x74]), desc[0x18..0x2c] -> [0x78..0x8c], (constant 0xC8 -> [0x8c]),
            // desc[0x2c..0x38] -> [0x90..0x9c], byte desc[0x3c] -> [0x9c]. The old straight 0x48-byte
            // copy shifted every setting from [0x78] on by 8 bytes on the host (its timeouts/keepalive
            // values among them); the joiner, whose holder land_socket_holder copies whole, timed the
            // host out ~25 s after the last traffic. Seed each run where the handler reads it.
            let src = socketmgr as *const u8;
            let dst = desc_ptr as *mut u8;
            unsafe {
                std::ptr::copy_nonoverlapping(src.add(0x58), dst, 0x18);
                std::ptr::copy_nonoverlapping(src.add(0x78), dst.add(0x18), 0x14);
                std::ptr::copy_nonoverlapping(src.add(0x90), dst.add(0x2c), 0x0c);
                dst.add(0x3c).write(src.add(0x9c).read());
            }
            log::info!(
                "session-probe: drive-establish — seeded input desc from standup socketmgr {socketmgr:#x} \
                 in the handler's own layout ([0x58..0x70], [0x78..0x8c], [0x90..0x9c], [0x9c])",
            );
        }
    }
    // Instrument the DLNW3D singleton (0x144859ef0 ptr + 0x144859ef8 readiness byte) that the handler's
    // internal readiness gate (0x1423f9140 -> 0x1423f8f50) reads, across the drive. The gate returns 0
    // offline because this singleton is a self-referential empty sentinel (0x144859f00 = &cell+0x10),
    // not a stood-up service — so the handler bails at +0x42=0 before the builder. Log the state before
    // the standalone gate call, after it (does the gate mutate/create the singleton?), and after the
    // handler, to chart exactly what the offline gate does. SAFETY: both are global cells in the mapped
    // image, at the image's real base plus their offsets. Fork (2026-12-01): these were absolute
    // addresses (assuming the preferred base 0x140000000); the game is ASLR-relocated (join experiment:
    // base 0x7ff738180000), so the read hit unmapped memory and crashed the host as the drive ran. The
    // cell is unchanged on 2.7.2.0: the gate's helper 0x1423f8f50 reads 0x144859ef0 (static check).
    let image = match unsafe { GetModuleHandleA(PCSTR::null()) } {
        Ok(h) => h.0 as usize,
        Err(e) => {
            log::error!("session-probe: drive-establish — GetModuleHandle(NULL) failed: {e}; not driving");
            return;
        }
    };
    let sing = || unsafe { ((image + DLNW3D_SINGLETON_OFFSET) as *const usize).read_volatile() };
    let ready = || unsafe { ((image + DLNW3D_SINGLETON_READY_OFFSET) as *const u8).read_volatile() };
    let (s0, r0) = (sing(), ready());
    let gate_fn = fn_addr.wrapping_add(0x2970);
    let gate: extern "win64" fn(usize) -> u8 = unsafe { std::mem::transmute(gate_fn) };
    let gate_ret = gate(container);
    let (s1, r1) = (sing(), ready());
    log::info!(
        "session-probe: drive-establish — readiness gate 0x1423f9140 = {gate_ret}; singleton \
         [0x144859ef0] {s0:#x}->{s1:#x} readiness [0x144859ef8] {r0}->{r1} (self-ref 0x144859f00 = empty \
         sentinel; a stood-up service would be a distinct heap ptr)",
    );
    log::info!(
        "session-probe: drive-establish — calling 0x1423f67d0(container={container:#x}, desc={desc_ptr:#x}) \
         [pre: +0x40={before40} +0x41={before41} +0x708=0; forced +0x40=1 +0x41=0, desc+0=1]",
    );
    // SAFETY: win64 ABI; rcx=container, rdx=descriptor. Builds the connection via the container's Arxan
    // vtable[0x80], wraps + stores at +0x708. A hard fault surfaces via the crashdump SEH handler; the
    // caller (log_veto_field) is unwind-firewalled.
    let handler: extern "win64" fn(usize, usize) -> u8 = unsafe { std::mem::transmute(fn_addr) };
    let ret = handler(container, desc_ptr);
    let after_708 = unsafe { slot.read_volatile() };
    // NB: +0x41/+0x42 are UNRELIABLE bail localizers — the handler's cleanup 0x1423f6ee0 resets BOTH to 0
    // on every bail (0x1423f6f55/0x1423f6f87), so +0x42=0 here does NOT mean "bailed at the readiness
    // gate" (the old reading). Use the gate2-ret + builder-entry HOOK localizers instead: gate2-ret pins
    // the session-established gate, builder-entry proves the builder was reached. Rig-charted 2026-07-04:
    // with the double session-established drive removed, gate2 passes and the handler REACHES the builder
    // (0x14263b3f0), which fails offline because the SteamServiceImpl standup (0x14263caf0) returns null.
    // We still log +0x8ac (set once at entry, not reset) + the raw +0x41/+0x42 for reference.
    let (a41, a42, a8ac) = unsafe {
        (
            ((container + 0x41) as *const u8).read_volatile(),
            ((container + 0x42) as *const u8).read_volatile(),
            ((container + 0x8ac) as *const u8).read_volatile(),
        )
    };
    let (s2, r2) = (sing(), ready());
    log::info!(
        "session-probe: drive-establish — 0x1423f67d0 returned {ret}; [container+0x708]={after_708:#x} \
         [+0x41={a41} +0x42={a42} +0x8ac={a8ac} (cleanup-reset; see gate2-ret/builder-entry)] singleton \
         {s2:#x} readiness {r2} (non-null +0x708 => the native build succeeded and wrapped a connection)",
    );
    if after_708 != 0 {
        // Peek the wrapped connection (holder+0x10) + its vtable, to confirm it's a real SteamConnection.
        let conn = unsafe { ((after_708 + 0x10) as *const usize).read_volatile() };
        let vt = if conn != 0 { unsafe { (conn as *const usize).read_volatile() } } else { 0 };
        log::info!(
            "session-probe: drive-establish — holder[+0x10]=connection={conn:#x} vtable={vt:#x} \
             (SteamConnection@DLNW3D static vtable = 0x14327d8d8/0x14327d8f0)",
        );
    }
}

/// Build a real `SocketManagerHolder@DLNR3D` around the transport-standup connection and write it to
/// `[container+0x708]` if that slot is still null — the seam that lets the driven create's
/// `ConnectionRefInfo` loop wrap a valid refcountable object instead of null-derefing (see the
/// "SEAM CHARTED" section of docs/SESSION-DRIVE.md). Called from the veto-vmethod hook with the live
/// container. No-op unless armed and the standup connection exists; never clobbers a `+0x708` a real
/// session set up.
fn land_socket_holder(container: usize) {
    // SAFETY: `container` is the veto vmethod's `rcx` — the live `ManagerImpl@DLNR3D`; `+0x708` is an
    // in-bounds qword field (the object is ~0x820+ bytes). Read-then-maybe-write of that one slot.
    let slot = (container + 0x708) as *mut usize;
    if unsafe { slot.read_volatile() } != 0 {
        return; // a real session already populated it — never clobber
    }
    let conn = STANDUP_CONNECTION.load(Ordering::Relaxed);
    if conn == 0 {
        log::warn!(
            "session-probe: land-socket-holder — no standup connection yet (need stand_up_transport built \
             first); leaving [container+0x708] null",
        );
        return;
    }
    let ctor_fn = HOLDER_CTOR_FN.load(Ordering::Relaxed);
    let alloc_fn = GAME_ALLOC_FN.load(Ordering::Relaxed);
    if ctor_fn == 0 || alloc_fn == 0 {
        return;
    }
    // Allocate the 0x18-byte holder off the container's own heap ([container+0x48]) — the heap the game's
    // establish handler (0x1423f67d0) uses for exactly this wrapper — so the game's own deleter matches on
    // teardown rather than freeing a foreign pointer.
    // SAFETY: `container+0x48` is the in-bounds heap-pointer field; read-only.
    let heap = unsafe { ((container + CONTAINER_HEAP_OFF) as *const usize).read_volatile() };
    if heap == 0 {
        log::warn!("session-probe: land-socket-holder — container heap [+0x48] null; skipping");
        return;
    }
    // SAFETY: win64 ABI game fns resolved from the live exe base at install. `alloc(size, align, heap)` is
    // the game allocator; `ctor(buf, conn)` is the 5-instruction holder ctor (installs vtable, +8=0,
    // +0x10=conn). A hard fault surfaces via the crashdump SEH handler; the caller is unwind-firewalled.
    let alloc: extern "win64" fn(usize, usize, usize) -> usize = unsafe { std::mem::transmute(alloc_fn) };
    let buf = alloc(0x18, 8, heap);
    if buf == 0 {
        log::warn!(
            "session-probe: land-socket-holder — 0x18B alloc off container heap returned null; skipping"
        );
        return;
    }
    // Run the socket-manager's FULL init (`0x14263e980`) so its service stands up the game's way — the
    // sub-init `0x142640df0` (charted 2026-07-04 pm) null-checks descriptor[0] (owner) + descriptor[8],
    // copies descriptor[0..0x60] → socketmgr[0x40..0xa0], then calls the service standup `0x14263caf0`
    // with owner=descriptor[0]. KEY FINDING: the service init check `0x142643400` ALWAYS returns true, so
    // the standup only returns null if owner==0 — the prior "standup null offline" was likely the removed
    // svc-standup probe perturbing flags, NOT an online gate. Descriptor from the native trace:
    // [0]=owner=[container+0x48], [8]=0x1423f6d20 (non-null, satisfies the 2nd check), [0x10]=container,
    // [0x1c]=ring size. `conn` is the wrapper; [conn+8]=socketmgr. Do NOT pre-set [socketmgr+0x40] (the
    // sub-init bails if it's already non-null). SAFETY: descriptor is a leaked 0x60-byte buffer; init is a
    // win64 game fn resolved from the live exe base; a hard fault surfaces via the crashdump SEH handler.
    let socketmgr = unsafe { ((conn + 8) as *const usize).read_volatile() };
    if socketmgr != 0 {
        let exe_base = match unsafe { GetModuleHandleA(PCSTR::null()) } {
            Ok(h) => h.0 as usize,
            Err(_) => 0,
        };
        if exe_base != 0 {
            let desc: &'static mut [u8] = vec![0u8; 0x60].leak();
            let dp = desc.as_mut_ptr() as usize;
            // Seed the descriptor from the socket-manager's POST-CTOR state (socketmgr[0x40..0xa0]) so the
            // sub-init's copy (descriptor[0..0x60] → socketmgr[0x40..0xa0]) PRESERVES the config defaults the
            // base ctor 0x142640b20 set there (ring sizes/timeouts at +0x58/0x5c/0x60/0x74..0x9c) — a
            // mostly-zero descriptor clobbered them and the socket-manager's worker thread then spun up
            // misconfigured and jumped to garbage (fault #4, 2026-07-04 pm). Then override only the three
            // init pointers the ctor left null: [0]=owner, [8]=local8 (non-null 2nd check), [0x10]=container.
            // SAFETY: `dp` is a freshly-leaked 0x60-byte buffer; source is the in-bounds socketmgr config region.
            unsafe {
                std::ptr::copy_nonoverlapping((socketmgr + 0x40) as *const u8, dp as *mut u8, 0x60);
                (dp as *mut usize).write_volatile(heap); // descriptor[0] = owner (the container heap)
                ((dp + 8) as *mut usize).write_volatile(exe_base + SOCKMGR_LOCAL8_OFFSET); // [8] non-null
                ((dp + 0x10) as *mut usize).write_volatile(container); // [0x10] = container
            }
            let init: extern "win64" fn(usize, usize) -> u8 =
                unsafe { std::mem::transmute(exe_base + SOCKMGR_INIT_OFFSET) };
            log::info!(
                "session-probe: land-socket-holder — driving socketmgr init 0x14263e980({socketmgr:#x}, \
                 desc{{owner={heap:#x}, [8]={:#x}, container={container:#x}}}) — standup owner=[container+0x48]",
                exe_base + SOCKMGR_LOCAL8_OFFSET,
            );
            let ok = init(socketmgr, dp);
            let svc = unsafe { ((socketmgr + 0x38) as *const usize).read_volatile() };
            let f40 = unsafe { ((socketmgr + 0x40) as *const usize).read_volatile() };
            log::info!(
                "session-probe: land-socket-holder — socketmgr init returned {ok} — [+0x38]service={svc:#x} \
                 [+0x40]owner={f40:#x} (nonzero service => the standup SUCCEEDED offline!)",
            );
        }
    }
    let ctor: extern "win64" fn(usize, usize) -> usize = unsafe { std::mem::transmute(ctor_fn) };
    let holder = ctor(buf, conn);
    // refcount (+8) = 1: the game's establish handler addrefs 0->1 right after building the holder, so
    // mirror it — the driven create's ConnectionRefInfo ctor then addrefs onto a live 1, not a stale 0.
    unsafe { ((holder + 8) as *mut u32).write_volatile(1) };
    unsafe { slot.write_volatile(holder) };
    // Remembered: a later join of this process checks that the holder in the slot is still this one.
    HOLDER_LANDED.store(holder, Ordering::Relaxed);
    log::info!(
        "session-probe: land-socket-holder — built SocketManagerHolder @ {holder:#x} \
         (wraps SteamConnection {conn:#x}, refcount=1) and wrote [container+0x708] on container={container:#x} \
         (create's ConnectionRefInfo loop now has a real refcountable object; drive create to test Host)",
    );
    dump_conn_graph(conn);
}

/// Read-only dump of the `SteamConnection@DLNW3D` sub-object graph the host-setup path walks, so a rig
/// run pins exactly which sub-object/vtable slot is null before we wire it. Host-setup fault #1
/// (2026-07-04 pm): `0x1423faba2` reads `[container+0x708]`→holder→`conn`, then `0x142042750` does
/// `rcx=[conn+8]; rax=[rcx]; jmp [rax+0x18]` — a vtable dispatch on the `[conn+8]` sub-object. A solo
/// stood-up connection faults there (execute-null: `[[conn+8]]+0x18 == 0`). This logs the whole chain
/// (`[conn+0]` main vtable, `[conn+8]` sub-object ptr, its vtable, and slots +0x10/+0x18/+0x20 of that
/// vtable) so we can identify the sub-object's class + which method the host expects. All reads are
/// guarded (a null link stops the walk); never writes.
fn dump_conn_graph(conn: usize) {
    if conn == 0 {
        return;
    }
    // SAFETY: `conn` is the live standup `SteamConnection` just wrapped into the holder; every read below
    // is a bounded qword deref of an in-bounds field, and each link is null-checked before it's followed.
    unsafe {
        let rd = |p: usize| -> usize {
            if p == 0 { 0 } else { (p as *const usize).read_volatile() }
        };
        let conn_vt = rd(conn);
        let sub = rd(conn + 0x8); // [conn+8] — the sub-object the host-setup dispatches on
        let sub_vt = rd(sub); // [[conn+8]] — its vtable
        let slot10 = if sub_vt != 0 { rd(sub_vt + 0x10) } else { 0 };
        let slot18 = if sub_vt != 0 { rd(sub_vt + 0x18) } else { 0 }; // the null the host-setup jumps to
        let slot20 = if sub_vt != 0 { rd(sub_vt + 0x20) } else { 0 };
        let sub_is_embedded = sub == conn + 0x20;
        let vt10 = rd(conn + 0x10); // second vtable the ctor installs
        let f120 = rd(conn + 0x120); // iface-holder sub-object (real established conn has this)
        let peer = rd(conn + 0x128);
        log::info!(
            "session-probe: conn-graph {conn:#x} — [+0]vt={conn_vt:#x} [+0x10]vt={vt10:#x} \
             [+8]sub={sub:#x}{} sub.vtable={sub_vt:#x} sub.vt[+0x10]={slot10:#x} \
             sub.vt[+0x18]={slot18:#x} (host-setup jmps HERE; 0 => the fault) sub.vt[+0x20]={slot20:#x} \
             [+0x120]ifaceholder={f120:#x} [+0x128]peer={}",
            if sub_is_embedded {
                " (=conn+0x20 embedded)"
            } else {
                " (separate obj)"
            },
            crate::privacy::word(peer as u64),
        );
    }
}

/// `jmp-back` detour body for a session create/join initiation call, shared by both entries (they
/// differ only in `name`). Logs the call and the four integer-arg registers (win64 ABI: `rcx`=`this`,
/// then `rdx`/`r8`/`r9`) so the rig RE can read off the candidate `CSSessionManager` pointer (matches
/// the base the FSM logger prints) and the peer SteamID argument.
///
/// Two load-bearing safety properties this body keeps:
/// 1. **No unwind across the FFI boundary.** `ilhook` invokes this from an `extern "win64"` trampoline
///    with no `catch_unwind` of its own; a panic unwinding into game code is UB — the same reason the
///    task-tick path is wrapped in `app::install`. Every shipped profile is now `panic = "unwind"`
///    (release and `diag` alike — see docs/FFI-UNWIND-AUDIT.md), so this firewall is load-bearing in
///    the player's build, not just the rig's diag build; we wrap the body in `catch_unwind` here.
/// 2. **Read-only.** It only reads scalar register values; it never dereferences a handed pointer or
///    writes game memory, so it can't perturb the session it observes.
///
/// One of the registers carries a **peer SteamID64** once live (a raw SteamID resolves straight to a
/// Steam profile — see [`unseamless_core::diagnostics::peer_tag`]), and at discovery time we don't yet
/// know *which*. So every register goes through `privacy::word`: a value that is a player id prints as
/// its tag, anything else as hex. The log's privacy sink (privacy.rs) would catch a raw id as well. The
/// dump stays at `debug!` (it is an RE line, not a milestone).
fn log_initiation(name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `regs` points at the saved registers at the hook site (ilhook's contract); we only
        // read scalar fields, never deref a pointer they hold.
        let r = unsafe { &*regs };
        log::debug!(
            "session-probe: {name} initiated | rcx={} rdx={} r8={} r9={} \
             (a peer id prints as its tag)",
            crate::privacy::word(r.rcx),
            crate::privacy::word(r.rdx),
            crate::privacy::word(r.r8),
            crate::privacy::word(r.r9)
        );
    }));
}

/// The frame task that logs every `CSSessionManager` lobby/protocol FSM transition under the
/// `session-probe:` prefix. Registered only when the probe is enabled (see
/// [`crate::app::build_features`]). Distinct from the always-on [`crate::features::observer`], which
/// logs the broader session snapshot (roster, tether, scaling): this one is the tight, greppable FSM
/// trace for a create/join RE run.
pub struct SessionFsmProbe {
    /// Fires only when the lobby/protocol pair changes, so we log transitions, not every frame.
    state: Latch<Fsm>,
    /// "Still alive, no session yet" heartbeat (~30s at 60fps) while idle pre-session.
    heartbeat: FrameThrottle,
}

/// The discrete FSM pair we diff on. Both are `Copy` `repr(u32)` SDK enums, so we keep the named
/// values (for readable `lobby Host->Client` log lines) rather than folding to ints.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Fsm {
    lobby: LobbyState,
    protocol: ProtocolState,
}

impl SessionFsmProbe {
    fn new() -> Self {
        Self { state: Latch::new(), heartbeat: FrameThrottle::every(1800) }
    }
}

impl Feature for SessionFsmProbe {
    fn name(&self) -> &'static str {
        "session-fsm-probe"
    }

    fn phase(&self) -> CSTaskGroupIndex {
        CSTaskGroupIndex::FrameBegin
    }

    fn on_frame(&mut self, tick: Tick) {
        // Read through the shared `crate::session::read` (the same path the observer + diag use, so
        // the probe can't drift from them), taking only the FSM pair from the view, and grab the live
        // base address alongside it for the RE correlation (matching a hooked call's `rcx`).
        let observed = crate::sdk::with_instance::<CSSessionManager, _>(|s| {
            let base = s as *const CSSessionManager as usize;
            let view = crate::session::read(s);
            (base, Fsm { lobby: view.lobby_state, protocol: view.protocol_state })
        });
        let Some((base, fsm)) = observed else {
            // Session not up (or torn down). Re-arm the latch so a later reconnect reprints the
            // baseline line *with the base address* — the `rcx`-correlation anchor a create/join RE run
            // depends on — instead of a bare `lobby A->B` with no fresh base. Reconnect cycling is the
            // target scenario, so don't let a stale terminal pair suppress the re-baseline.
            self.state = Latch::new();
            poll_stall_b_session(false);
            if self.heartbeat.tick() {
                log::info!("session-probe: live, no CSSessionManager yet (frame {})", tick.frame);
            }
            return;
        };

        // Stall-B: watch the captured SessionSteam's state/pending-conn span while a session exists
        // (the SessionSteam dies with the lobby, so a None FSM clears the pointer instead of reading).
        poll_stall_b_session(fsm.lobby != LobbyState::None);

        // Capture the prior pair before the latch overwrites it, so we can render old->new.
        let prev = self.state.last().copied();
        if !self.state.changed(&fsm) {
            return;
        }
        match prev {
            // First live read: announce the baseline + the base address (so a hooked call's `rcx` can
            // be matched against this known `CSSessionManager` pointer).
            None => log::info!(
                "session-probe: FSM live @frame {} — CSSessionManager @{:#x} lobby={:?} protocol={:?}",
                tick.frame,
                base,
                fsm.lobby,
                fsm.protocol,
            ),
            Some(old) => log::info!(
                "session-probe: FSM @frame {} lobby {:?}->{:?} protocol {:?}->{:?}",
                tick.frame,
                old.lobby,
                fsm.lobby,
                old.protocol,
                fsm.protocol,
            ),
        }
    }
}

// --- Rung-3 DIRECT-DRIVE probe (experimental) ---------------------------------------------------
//
// Where the FSM logger + entry hooks OBSERVE the create/join initiation, this DRIVES it: a one-shot
// that CALLS the charted create-session wrapper on `[G]` to confirm we can move
// `lobby_state None -> TryToCreateSession` with no in-game item (the pivot to driving
// `CSSessionManager` directly — docs/SESSION-DRIVE.md + the create chart in docs/SESSION-RE-FINDINGS.md).
// It fires only once the rung-2 side-channel is linked (+ a settle), so the two-machine rung-3 run
// drives create with a real peer present — see docs/RUNG3-DRIVE-RUNBOOK.md.
//
// Target: the create WRAPPER `bool 0x140cb0210(this, u8 flag, u32 mode, void* settings)` — chosen over
// the inner because it owns the failure path (sets `lobby_state = 2` + cleanup) so a rejected call
// degrades cleanly instead of leaving half-state. Args are the near-constants the sign/host template
// passes: `mode = 4`, `settings = {u16@0 = 0, u32@4 = 2}`; `flag` comes from sign data in the natural
// path, so we try `0` (tweak [`DRIVE_FLAG`] if a run rejects). The request builder (`0x140cb4f00`)
// calls `is_offline()` twice, so this is meant to run WITH `gameplay.enable_offline_multiplayer = true`.
//
// Re-derive after a game update: the wrapper offset is from the exe's preferred base `0x140000000`; if
// the create chart in docs/SESSION-RE-FINDINGS.md shifts, update [`CREATE_WRAPPER_OFFSET`].

/// Offset of the create wrapper (`0x140cb0210`) from the exe preferred base (`0x140000000`). Resolved
/// against the live `GetModuleHandle(NULL)` base so it survives a rebase, rather than a hardcoded VA.
/// Shared with the create-initiation hook ([`install_initiation_hooks`]): observer and driver point
/// at the same charted function, so they can't drift apart.
const CREATE_WRAPPER_OFFSET: usize = 0x140c_b0210 - 0x1_4000_0000;
/// `flag` arg (`dl`). Sign data supplies this in the natural path; `0` is the first guess for a driven
/// create — change here and rebuild if a run lands on `FailedToCreate`.
const DRIVE_FLAG: u8 = 0;
/// `mode` arg (`r8d`) — the constant the sign/host create path passes.
const DRIVE_MODE: u32 = 4;

/// Offset of the Host-transition fn `0x140cb5910` — the **sole** writer of `lobby_state=Host(3)` (it also
/// sets `protocol_state=Ingame(6)` and runs the host setup). Normally reached by the session-update task
/// `0x140cb2b40` after the create-connection setup completes; that setup is what crashes on our incomplete
/// connection, so `force_host_transition` calls this directly to jump the update task past it.
const HOST_TRANSITION_OFFSET: usize = 0x140c_b5910 - 0x1_4000_0000;
/// The Host-transition fn's signature: `fn(this /*rcx = CSSessionManager*/)`.
type HostTransitionFn = unsafe extern "system" fn(*mut CSSessionManager);

/// The 8-byte `settings` blob the create path points `r9` at: `{ u16@+0 = 0; u32@+4 = 2 }`. `repr(C)`
/// gives `u16` at 0 (pad 2..4) and `u32` at 4, matching the charted layout. Consumed synchronously by
/// the param builder, so a stack local outlives the call.
// Fields are read by the game through the `r9` pointer (FFI), never by Rust — so they read as dead.
#[allow(dead_code)]
#[repr(C)]
struct CreateSettings {
    a: u16,
    b: u32,
}

/// The create wrapper's win64 signature: `this`(rcx), `flag`(dl), `mode`(r8d), `settings`(r9).
type CreateFn =
    unsafe extern "system" fn(*mut CSSessionManager, u8, u32, *const CreateSettings) -> bool;

/// How long the driver holds fire after the side-channel link is first observed (~1.5s at 60fps),
/// so the Steam lobby + roster behind the link are fully live before the driven create reads them.
/// See docs/RUNG3-DRIVE-RUNBOOK.md > "Prerequisite — re-time the driver".
const LINK_SETTLE_FRAMES: u64 = 90;

/// One-shot driver: when in-game with the rung-2 side-channel linked (plus a short settle) and
/// `lobby_state == None`, call the create wrapper once and log the before/return/after under the
/// `session-probe:` prefix (the FSM logger then traces the transition). The link precondition is the
/// point of the two-machine rung-3 run: a live peer is what is hypothesized to size leg B's
/// session-slot array, so a create driven *before* any peer exists (the old first-in-game-frame
/// timing) only reproduces the solo capacity-0 failure.
///
/// 2026-12-04, live switch `session_repeat`: no longer one-shot. The first create runs the path of
/// before; after a session ended the driver waits until it is fully gone ([`session_gone`]) and makes
/// another under the re-fire gates ([`create_step`], which holds every decision as a pure function;
/// `on_frame_repeat` reads the game, asks it and carries out the answer). With the switch off the body
/// of before runs (`fired`).
pub struct SessionCreateDriver {
    /// Body of before `session_repeat`: the one create of this process was made (or skipped).
    fired: bool,
    /// `session_repeat`: the phase and its counters.
    core: CreateCore,
    /// The last "create #n waits" reason logged (logged again only when it changes).
    last_wait: String,
    /// This session's lobby id was handed to the co-op link; the "not found in the registry" line was logged.
    published: bool,
    miss_logged: bool,
    /// Frame the side-channel link was first observed on (with the in-game preconditions above it
    /// already met), anchoring the [`LINK_SETTLE_FRAMES`] delay. Cleared if the link drops
    /// mid-settle, so the settle restarts against a recovered link.
    linked_since: Option<u64>,
    /// When true, satisfy leg B's reject #1 by writing `NetworkSession+0x10` nonzero just before the
    /// create call (`force_netsession_ready` probe). The flag's pre-call value is logged either way.
    force_ready: bool,
    /// When true (`[debug.probes] drive_fire_solo`), this is a **solo** run: fire once the in-game
    /// preconditions are met, without waiting for a rung-2 link (a solo `fabricate_slot_array` proof
    /// has no peer to link). Without it, the drive holds for a linked peer (the two-machine run).
    /// Decoupled from `fabricate_slot_array` itself so fabricate+peer can be tested together.
    fire_solo: bool,
    /// When true (`[debug.probes] force_host_transition`), after the driven create reaches
    /// `TryToCreateSession`, call the game's Host-transition fn `0x140cb5910` directly to jump the
    /// session-update task past its crashing connection-activation path straight to `Host`.
    force_host: bool,
}

impl SessionCreateDriver {
    fn new(force_ready: bool, fire_solo: bool, force_host: bool) -> Self {
        Self {
            fired: false,
            core: CreateCore::default(),
            last_wait: String::new(),
            published: false,
            miss_logged: false,
            linked_since: None,
            force_ready,
            fire_solo,
            force_host,
        }
    }
}

/// Resolve the embedded `NetworkSession`'s readiness flag `&*([G]+0x60)+0x710 + 0x10` from the live
/// `CSSessionManager*` — the dword the charted leg-B vmethod (`0x1423f9bb0`) tests first (reject #1).
/// Returns `None` if the `*(this+0x60)` pointer is null (manager not fully wired). The chain was
/// charted live (`this->*(this+0x60)->+0x710 = NetworkSession`, vtable slot 1 = leg B) — see
/// `docs/SESSION-DRIVE.md` > "Leg B charted".
fn netsession_ready_flag(base: usize) -> Option<*mut u32> {
    // SAFETY: `base` is the live `CSSessionManager*` (just read from the SDK singleton); `+0x60` holds a
    // pointer `P` into a `.data` singleton. Read it as a pointer, and if non-null, `P+0x710+0x10` is the
    // `NetworkSession` readiness dword. Read-only deref of `base+0x60` here; the caller does any write.
    let p = unsafe { *((base + 0x60) as *const usize) };
    if p == 0 {
        return None;
    }
    Some((p + 0x710 + 0x10) as *mut u32)
}

impl Feature for SessionCreateDriver {
    fn name(&self) -> &'static str {
        "session-create-driver"
    }

    fn phase(&self) -> CSTaskGroupIndex {
        // Main thread, same context the natural host path runs in — the create issues async work via a
        // vtable call, so it must be driven from the game thread, not our init thread.
        CSTaskGroupIndex::FrameBegin
    }

    fn on_frame(&mut self, tick: Tick) {
        if tick.frame.is_multiple_of(60) {
            spawn_status();
        }
        if session_repeat() {
            self.on_frame_repeat(tick);
            return;
        }
        // The body of before `session_repeat`: one create per process.
        let lobby_now = crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state as u32);
        // (A create the `session_repeat` body made, or a stop it reached, is this body's one create too.)
        let fired = one_shot_create_done(self.fired, &self.core);
        CREATE_STATE.store(one_shot_create_state(fired, lobby_now) as u8, Ordering::Relaxed);
        if fired {
            // Fork: once the driven session is Host, publish its Steam lobby id for the joiner (about
            // once a second; cheap, and it re-publishes if the session's lobby ever changes).
            if tick.frame.is_multiple_of(60)
                && crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
                    == Some(LobbyState::Host)
            {
                publish_host_game_lobby();
                publish_host_dest();
            }
            return;
        }
        // Need a loaded world (the create touches player/world context) — don't fire at the title.
        if !crate::playstate::current().in_game() {
            return;
        }
        // `in_game()` flips true at the load *transition*, before WorldChrMan is populated; driving the
        // create then bails before leg B is even dispatched (rig-observed 2026-06-29: drive fired with
        // bypass+force yet neither gate-trace hook fired). Require the active main player present so the
        // create runs with real world context (matches the create wrapper's own player/world needs).
        if crate::sdk::with_active_main_player(|_| ()).is_none() {
            return;
        }
        // Hold fire until the rung-2 side-channel is LINKED, plus a short settle: the whole point of
        // the two-machine run is driving create WITH a peer present, and Open/Join (the rung-4 lobby +
        // rung-2 link) only come up after the in-game conditions above — firing on the first in-game
        // frame would always beat them (docs/RUNG3-DRIVE-RUNBOOK.md > "Prerequisite"). The link is a
        // separate Steam lobby, not the game's session FSM, so `lobby_state` stays None here and the
        // None precondition below remains correct.
        //
        // EXCEPT a `drive_fire_solo` run (e.g. a solo fabricate_slot_array proof): there's no link to
        // wait for — fire once the in-game preconditions are met (settle anchored off the first
        // eligible frame instead of a link edge).
        if !self.fire_solo && !crate::coop::is_linked() {
            // Link dropped (or never came up): restart the settle from the next link edge.
            self.linked_since = None;
            return;
        }
        let linked_since = *self.linked_since.get_or_insert_with(|| {
            let trigger = if self.fire_solo { "solo (drive_fire_solo)" } else { "side-channel linked" };
            log::info!(
                "session-probe: drive-create armed @frame {} — {trigger}; firing after \
                 {LINK_SETTLE_FRAMES}-frame settle",
                tick.frame,
            );
            tick.frame
        });
        if tick.frame.saturating_sub(linked_since) < LINK_SETTLE_FRAMES {
            return;
        }
        // Need the live manager AND lobby_state == None (the inner guards on None; we also want a clean
        // baseline for the FSM logger's transition line).
        let Some((base, lobby)) =
            crate::sdk::with_instance::<CSSessionManager, _>(|s| {
                (s as *const CSSessionManager as usize, crate::session::read(s).lobby_state)
            })
        else {
            return;
        };
        if lobby != LobbyState::None {
            // rig-guide `rung3-create-drive`'s drive-watch also finishes on `drive-create skipped`
            // (routes to its inspect step) — keep that substring.
            log::info!(
                "session-probe: drive-create skipped — lobby_state is {:?}, need None (already in/at a session)",
                lobby,
            );
            self.fired = true;
            return;
        }

        self.fired = true; // one-shot: set BEFORE the call so a crash/hang can't re-fire it
        if !CREATE_OK.load(Ordering::Relaxed) {
            log::warn!("session-probe: drive-create — the create wrapper does not read as expected; not called");
            return;
        }
        self.call_create(tick, base);
    }
}

impl SessionCreateDriver {
    /// The create call itself: the wrapper with the arguments the natural host path uses, the reject #1
    /// flag, the forced Host transition (rig lever), and their log lines. Returns the wrapper's answer
    /// (false too when the image base cannot be read). Game thread, lobby state None.
    fn call_create(&self, tick: Tick, base: usize) -> bool {
        let exe_base = match unsafe { GetModuleHandleA(PCSTR::null()) } {
            Ok(h) => h.0 as usize,
            Err(e) => {
                log::error!("session-probe: drive-create — GetModuleHandle(NULL) failed: {e}");
                return false;
            }
        };
        let fn_addr = exe_base + CREATE_WRAPPER_OFFSET;
        // SAFETY: `fn_addr` is the create wrapper resolved from the live exe base + its charted offset;
        // we call it with this=[G] (the live, non-null singleton just read) and the constant args the
        // natural host path uses, on the main thread, with lobby_state == None (its precondition).
        let create: CreateFn = unsafe { std::mem::transmute::<usize, CreateFn>(fn_addr) };
        let settings = CreateSettings { a: 0, b: 2 };

        // Reject #1 (rung-3): leg B (the network-create vmethod 0x1423f9bb0) fails offline iff the dword
        // at NetworkSession+0x10 is 0. Log its pre-call value for confirmation, and — when the
        // force_netsession_ready probe is on — write it nonzero to see if create then proceeds past leg B.
        if let Some(flag) = netsession_ready_flag(base) {
            let before = unsafe { flag.read_volatile() };
            log::info!(
                "session-probe: drive-create — NetworkSession+0x10 (reject#1 flag) = {before} before create",
            );
            if self.force_ready {
                unsafe { flag.write_volatile(1) };
                log::info!(
                    "session-probe: drive-create — forced NetworkSession+0x10 = 1 (satisfy reject #1)",
                );
            }
        } else {
            log::info!(
                "session-probe: drive-create — NetworkSession ptr (*(this+0x60)) null; skipping reject#1 probe"
            );
        }

        log::info!(
            "session-probe: drive-create @frame {} — calling create wrapper {:#x}(this={:#x}, flag={}, mode={}, settings={{0,2}}); lobby was None",
            tick.frame,
            fn_addr,
            base,
            DRIVE_FLAG,
            DRIVE_MODE,
        );
        let ret = unsafe { create(base as *mut CSSessionManager, DRIVE_FLAG, DRIVE_MODE, &settings) };
        let after = crate::sdk::with_instance::<CSSessionManager, _>(|s| {
            crate::session::read(s).lobby_state
        });
        // rig-guide `rung3-create-drive`'s drive-watch auto-finishes on `drive-create returned` and
        // branches on `drive-create returned true` / `... false` — keep those substrings verbatim.
        log::info!(
            "session-probe: drive-create returned {} — lobby_state now {:?} (TryToCreateSession=driven OK; FailedToCreateSession=internal gate rejected)",
            ret,
            after,
        );

        // Force the Host transition: the session-update task (0x140cb2b40) reaches Host only after the
        // create-connection setup completes, and that setup crashes on our incomplete connection. Calling
        // the game's own Host writer 0x140cb5910 directly sets lobby_state=Host(3) + protocol=Ingame(6) +
        // runs the host setup, so the update task then takes the host-maintenance branch instead of the
        // crashing connection-activation branch. Only meaningful once create built the session object.
        if self.force_host && after == Some(LobbyState::TryToCreateSession) {
            let host_fn = exe_base + HOST_TRANSITION_OFFSET;
            // SAFETY: `host_fn` is the charted Host-transition entry resolved from the live exe base; called
            // with this=[G] (the live singleton) on the main thread, right after create set TryToCreateSession.
            let host: HostTransitionFn = unsafe { std::mem::transmute::<usize, HostTransitionFn>(host_fn) };
            log::info!(
                "session-probe: drive-create — forcing Host transition via {host_fn:#x}(this={base:#x})",
            );
            unsafe { host(base as *mut CSSessionManager) };
            let after_host =
                crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state);
            log::info!(
                "session-probe: drive-create — after Host transition, lobby_state now {after_host:?} \
                 (Host => rung-3 create reached Host!)",
            );
        }
        ret
    }

    /// One frame under `session_repeat`: read the game, ask [`create_step`], carry out its answer.
    fn on_frame_repeat(&mut self, tick: Tick) {
        let manager = crate::sdk::with_instance::<CSSessionManager, _>(|s| {
            (s as *const CSSessionManager as usize, crate::session::read(s).lobby_state)
        });
        let lobby = manager.map(|(_, lobby)| lobby as u32);
        if self.fired && self.core.fires == 0 && self.core.phase == CreatePhase::Idle {
            // The one-shot body fired before the switch was turned on.
            self.core = carried_from_one_shot(self.core, lobby);
        }
        let reopened = HOST_REOPENED.swap(false, Ordering::Relaxed);
        // The readings only a later create or a drain needs are made only then (a stop that opening the world
        // again undoes is a later create on this very frame).
        let idle = self.core.phase == CreatePhase::Idle
            || (reopened && matches!(self.core.phase, CreatePhase::Stopped(STOP_CREATES_FAILED | STOP_SELF_ENDED)));
        let again = idle && self.core.fires > 0;
        let draining = matches!(self.core.phase, CreatePhase::Draining { .. });
        let snap = if again || draining { snapshot() } else { None };
        let inputs = CreateInputs {
            frame: tick.frame,
            reopened,
            lobby,
            in_game: crate::playstate::current().in_game(),
            active_player: crate::sdk::with_active_main_player(|_| ()).is_some(),
            create_ok: CREATE_OK.load(Ordering::Relaxed),
            world_closed: crate::session_flow::world_closed(),
            fire_solo: self.fire_solo,
            linked: crate::coop::is_linked(),
            gone: snap.as_ref().map(session_gone),
            quiet: if again { create_quiet() } else { None },
            container: snap.as_ref().map(container_state),
            left_by_mod: LEFT_BY_MOD.load(Ordering::Relaxed),
        };
        let before = self.core.phase;
        let (core, what) = create_step(self.core, &inputs);
        self.core = core;
        let trigger = if self.fire_solo { "solo (drive_fire_solo)" } else { "side-channel linked" };
        match what {
            CreateDo::Nothing => {}
            CreateDo::Armed => {
                self.last_wait.clear();
                log::info!(
                    "session-probe: drive-create armed @frame {} — {trigger}; firing after \
                     {LINK_SETTLE_FRAMES}-frame settle",
                    tick.frame,
                );
            }
            CreateDo::Wait(reason) => {
                if reason != self.last_wait {
                    log::info!("session-probe: rehost — create #{} waits: {reason}", self.core.fires + 1);
                    self.last_wait = reason;
                }
            }
            CreateDo::Skipped => {
                // rig-guide `rung3-create-drive`'s drive-watch also finishes on `drive-create skipped`
                // (routes to its inspect step) — keep that substring.
                log::info!(
                    "session-probe: drive-create skipped — lobby_state is {}, need None (already in/at a session)",
                    manager.map_or("?".to_string(), |(_, lobby)| format!("{lobby:?}")),
                );
            }
            CreateDo::Fire => {
                self.last_wait.clear();
                self.published = false;
                self.miss_logged = false;
                // (`fires` already counts this call: set before it, so a crash or hang cannot fire it again.)
                if let Some((base, _)) = manager {
                    if self.core.fires > 1 {
                        log::info!(
                            "session-probe: rehost — create #{} preflight: container established | {}",
                            self.core.fires,
                            snap.map(|s| s.to_string()).unwrap_or_default(),
                        );
                    }
                    let ret = self.call_create(tick, base);
                    let reset_ok = ret || reset_failed_attempt(base);
                    self.core = create_after_fire(self.core, tick.frame, ret, reset_ok);
                } else {
                    self.core = create_after_fire(self.core, tick.frame, false, true);
                }
            }
            CreateDo::Publish { host_frames } => {
                // Fork: once the driven session is Host, publish its Steam lobby id for the joiner (about
                // once a second; cheap, and it re-publishes if the session's lobby ever changes).
                if publish_host_game_lobby() {
                    self.published = true;
                } else if host_frames >= 300 && !self.published && !self.miss_logged {
                    self.miss_logged = true;
                    let s = snapshot().unwrap_or_default();
                    let states: Vec<String> = (0..s.count.min(16) as usize)
                        .map(|i| peek::<usize>(if s.base >= 0x10000 { s.base + i * 8 } else { 0 }))
                        .map(|e| if e >= 0x10000 { peek::<u32>(e + 0x3cc).to_string() } else { "-".to_string() })
                        .collect();
                    log::warn!(
                        "session-probe: host session not found in the registry (count {}, handle {:#x}, states [{}])",
                        s.count,
                        s.handle,
                        states.join(", "),
                    );
                }
                publish_host_dest();
            }
            CreateDo::SessionEnded { by_mod } => {
                // The session object is gone with its session: nothing may read it or publish it any more.
                LIVE_SESSION.store(0, Ordering::Relaxed);
                crate::steam::host_session_ended();
                HOST_DEST_COMPARED.store(false, Ordering::Relaxed);
                LEFT_BY_MOD.store(false, Ordering::Relaxed);
                log::info!(
                    "session-probe: rehost — session #{} ended (lobby {}, by the mod: {by_mod})",
                    self.core.fires,
                    manager.map_or("?".to_string(), |(_, lobby)| format!("{lobby:?}")),
                );
            }
            CreateDo::Gone { frames } => {
                log::info!(
                    "session-probe: rehost — old session fully gone {frames} frame(s) after its end | {}",
                    snap.map(|s| s.to_string()).unwrap_or_default(),
                );
                rearm_session_logs();
            }
            CreateDo::StillWaiting(field) => {
                log::info!(
                    "session-probe: rehost — still waiting: {field} | {}",
                    snap.map(|s| s.to_string()).unwrap_or_default(),
                );
            }
        }
        // A stop is logged once, when it is entered ("skipped" keeps only its own line). Nothing else is
        // called: session_flow reads `create_state()` and says it on screen.
        if let Some(why) = stop_entered(before, self.core.phase) {
            if why == STOP_CONTAINER {
                log::warn!(
                    "session-probe: rehost — stopped: {why} | {}",
                    snapshot().map(|s| s.to_string()).unwrap_or_default(),
                );
            } else {
                log::warn!("session-probe: rehost — stopped: {why}");
            }
        }
        let state = match self.core.phase {
            CreatePhase::Idle | CreatePhase::Draining { .. } => CreateState::Waiting,
            CreatePhase::Up { .. } if lobby == Some(LOBBY_TRY_CREATE) => CreateState::InFlight,
            CreatePhase::Up { .. } => CreateState::Up,
            CreatePhase::Stopped(_) => CreateState::Stopped,
        };
        CREATE_STATE.store(state as u8, Ordering::Relaxed);
    }
}

/// The stop to log after a frame that began in `before` and ended in `after`: any stop that was not there
/// before, also one that replaces another stop within the frame (the host opened its world again, which undoes
/// "three creates failed", and the container gate stopped the driver on the same frame). "skipped" keeps
/// only its own line.
fn stop_entered(before: CreatePhase, after: CreatePhase) -> Option<&'static str> {
    match after {
        CreatePhase::Stopped(why) if before != after && why != STOP_SKIPPED => Some(why),
        _ => None,
    }
}

/// Whether the one-shot body counts its one create as made: its own latch, or anything the `session_repeat`
/// body did before the switch was turned off (a create call, or a stop). Without this the one-shot body would
/// make another create with none of the re-fire gates.
fn one_shot_create_done(fired: bool, core: &CreateCore) -> bool {
    fired || core.fires > 0 || matches!(core.phase, CreatePhase::Stopped(_))
}

/// The other way round: the `session_repeat` body takes over from a one-shot body that had fired (the switch
/// was turned on in the middle of a process). The create of before counts as call #1, so every later one runs
/// under the re-fire gates; a session still there is followed like one of its own.
fn carried_from_one_shot(mut c: CreateCore, lobby: Option<u32>) -> CreateCore {
    c.fires = 1;
    c.phase = match lobby {
        Some(LOBBY_TRY_CREATE | LOBBY_HOST) => CreatePhase::Up { host_frames: 0 },
        _ => CreatePhase::Idle,
    };
    c
}

/// Whether the join driver's one-shot body is done for this process because of what the `session_repeat` body
/// did before the switch was turned off: a join call, or a session as Client. (Its own latches are
/// `JOINING_STOPPED` and `WAS_CLIENT`.)
fn one_shot_join_done(calls: u32, ever_client: bool) -> bool {
    calls > 0 || ever_client
}

/// What the one-shot body's driver reads as for `session_flow`: it can never make a second session.
fn one_shot_create_state(fired: bool, lobby: Option<u32>) -> CreateState {
    match (fired, lobby) {
        (false, _) => CreateState::Waiting,
        (true, Some(LOBBY_TRY_CREATE)) => CreateState::InFlight,
        (true, Some(LOBBY_HOST)) => CreateState::Up,
        (true, _) => CreateState::Stopped,
    }
}

const STOP_SKIPPED: &str = "skipped";
const STOP_WRAPPER: &str = "the create wrapper does not read as expected";
const STOP_CONTAINER: &str = "the network container is not established";
const STOP_NEVER_GONE: &str = "the old session never fully ended";
const STOP_NO_RESET: &str = "a failed create cannot be reset";
const STOP_CREATES_FAILED: &str = "three creates failed";
const STOP_SELF_ENDED: &str = "three sessions in a row ended by themselves";
/// Frames a drain may take before it is warned about, and before the driver stops.
const DRAIN_WARN_FRAMES: u64 = 600;
const DRAIN_STOP_FRAMES: u64 = 1800;
/// Frames before a create that returned false is tried again.
const CREATE_RETRY_FRAMES: u64 = 600;
/// Frames as Host after which earlier sessions that ended by themselves no longer count.
const HOST_STEADY_FRAMES: u32 = 3600;

/// Where the host's create driver is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum CreatePhase {
    /// No session, none being made.
    #[default]
    Idle,
    /// The create was called (lobby TryToCreateSession, then Host for `host_frames` frames).
    Up { host_frames: u32 },
    /// The session ended on frame `since`; nothing is made until it is fully gone.
    Draining { since: u64, warned: bool },
    /// No further create (until the host opens its world again, for the two counted reasons).
    Stopped(&'static str),
}

/// The create driver's phase and counters.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct CreateCore {
    phase: CreatePhase,
    /// Wrapper calls made.
    fires: u32,
    /// Wrapper calls in a row that returned false.
    fails: u32,
    /// Sessions in a row that ended without the mod asking.
    self_ended: u32,
    /// First call: the frame the side-channel link (or the solo start) was first seen on.
    linked_since: Option<u64>,
    /// Later calls: the first frame of the current run of eligible frames.
    settle_from: Option<u64>,
    /// No call before this frame (after one that returned false).
    retry_after: u64,
}

/// One frame's readings for [`create_step`].
#[derive(Clone, Copy, Debug)]
struct CreateInputs {
    frame: u64,
    /// The host opened its world again since the last frame.
    reopened: bool,
    /// The lobby state (`None`: no session manager).
    lobby: Option<u32>,
    in_game: bool,
    active_player: bool,
    create_ok: bool,
    world_closed: bool,
    fire_solo: bool,
    linked: bool,
    /// [`session_gone`] (`None`: no snapshot). Read while draining and before a later create.
    gone: Option<Result<(), &'static str>>,
    /// [`create_quiet`]. Read before a later create.
    quiet: Option<&'static str>,
    /// [`container_state`]. Read before a later create.
    container: Option<ContainerState>,
    /// The mod asked the game to leave since the session came up.
    left_by_mod: bool,
}

/// What `on_frame_repeat` does with a step's answer.
#[derive(Clone, PartialEq, Eq, Debug)]
enum CreateDo {
    Nothing,
    /// The settle before a call began: log the `drive-create armed` line.
    Armed,
    /// A later create is held (logged when the reason changes).
    Wait(String),
    /// The first call found a lobby state other than None: log `drive-create skipped`.
    Skipped,
    /// Call the create wrapper (`fires` already counts it), then [`create_after_fire`].
    Fire,
    /// Host: hand the session's lobby id and the host's place to the co-op link.
    Publish { host_frames: u32 },
    /// The session ended: withdraw what was published, log it.
    SessionEnded { by_mod: bool },
    /// The old session is fully gone: log it, re-arm the log caps.
    Gone { frames: u64 },
    /// A drain takes long: log the field still set (once).
    StillWaiting(&'static str),
}

/// One frame of the create driver, as a pure function of its state and the frame's readings.
fn create_step(mut c: CreateCore, i: &CreateInputs) -> (CreateCore, CreateDo) {
    if i.reopened {
        c.fails = 0;
        c.self_ended = 0;
        c.retry_after = 0;
        if matches!(c.phase, CreatePhase::Stopped(STOP_CREATES_FAILED | STOP_SELF_ENDED)) {
            c.phase = CreatePhase::Idle;
        }
    }
    let what = match c.phase {
        // A first call that was skipped found a session this driver did not make. While that one is Host its
        // lobby id and the host's place are still handed to the co-op link, as the body of before did after a
        // skip (without it a guest waits on "the host has published no game session" and gives up).
        CreatePhase::Stopped(STOP_SKIPPED) if i.lobby == Some(LOBBY_HOST) && i.frame.is_multiple_of(60) => {
            CreateDo::Publish { host_frames: 0 }
        }
        CreatePhase::Stopped(_) => CreateDo::Nothing,
        CreatePhase::Up { host_frames } => match i.lobby {
            None | Some(LOBBY_TRY_CREATE) => CreateDo::Nothing,
            Some(LOBBY_HOST) => {
                let host_frames = host_frames.saturating_add(1);
                if host_frames >= HOST_STEADY_FRAMES {
                    c.self_ended = 0;
                }
                c.phase = CreatePhase::Up { host_frames };
                if i.frame.is_multiple_of(60) { CreateDo::Publish { host_frames } } else { CreateDo::Nothing }
            }
            Some(_) => {
                let by_mod = i.left_by_mod;
                c.self_ended = if by_mod { 0 } else { c.self_ended + 1 };
                c.phase = if c.self_ended >= 3 {
                    CreatePhase::Stopped(STOP_SELF_ENDED)
                } else {
                    CreatePhase::Draining { since: i.frame, warned: false }
                };
                CreateDo::SessionEnded { by_mod }
            }
        },
        CreatePhase::Draining { since, warned } => match i.gone {
            Some(Ok(())) => {
                c.settle_from = None;
                c.phase = CreatePhase::Idle;
                CreateDo::Gone { frames: i.frame.saturating_sub(since) }
            }
            other => {
                let field = match other {
                    Some(Err(field)) => field,
                    _ => "no session manager",
                };
                let waited = i.frame.saturating_sub(since);
                if waited >= DRAIN_STOP_FRAMES {
                    c.phase = CreatePhase::Stopped(STOP_NEVER_GONE);
                    CreateDo::Nothing
                } else if waited >= DRAIN_WARN_FRAMES && !warned {
                    c.phase = CreatePhase::Draining { since, warned: true };
                    CreateDo::StillWaiting(field)
                } else {
                    CreateDo::Nothing
                }
            }
        },
        CreatePhase::Idle if c.fires == 0 => first_create(&mut c, i),
        CreatePhase::Idle => later_create(&mut c, i),
    };
    (c, what)
}

/// The first create of a process: the gates and the order of before (in game, active player, the link or the
/// solo start, a 90-frame settle, lobby None), plus the wrapper's byte check and a world that is not closed.
fn first_create(c: &mut CreateCore, i: &CreateInputs) -> CreateDo {
    if !i.in_game || !i.active_player {
        return CreateDo::Nothing;
    }
    if !i.create_ok {
        c.phase = CreatePhase::Stopped(STOP_WRAPPER);
        return CreateDo::Nothing;
    }
    if i.world_closed || (!i.fire_solo && !i.linked) {
        // Closed, or the link dropped (or never came up): the settle starts again from the next edge.
        c.linked_since = None;
        return CreateDo::Nothing;
    }
    let Some(since) = c.linked_since else {
        c.linked_since = Some(i.frame);
        return CreateDo::Armed;
    };
    if i.frame.saturating_sub(since) < LINK_SETTLE_FRAMES {
        return CreateDo::Nothing;
    }
    match i.lobby {
        None => CreateDo::Nothing,
        Some(LOBBY_NONE) => {
            c.fires += 1;
            CreateDo::Fire
        }
        Some(_) => {
            c.phase = CreatePhase::Stopped(STOP_SKIPPED);
            CreateDo::Skipped
        }
    }
}

/// A later create: every gate must hold for 90 frames in a row; the first one that fails is the reason.
fn later_create(c: &mut CreateCore, i: &CreateInputs) -> CreateDo {
    let reason: Option<String> = if !i.in_game {
        Some("not in the game world".into())
    } else if !i.active_player {
        Some("no active player".into())
    } else if !i.create_ok {
        c.phase = CreatePhase::Stopped(STOP_WRAPPER);
        return CreateDo::Nothing;
    } else if i.world_closed {
        Some("the world is closed".into())
    } else if !(i.fire_solo || i.linked) {
        Some("the side channel is not linked".into())
    } else if i.frame < c.retry_after {
        Some("a create that failed is tried again later".into())
    } else {
        match i.gone {
            None => Some("no session manager".into()),
            Some(Err(field)) => Some(format!("old session: {field}")),
            Some(Ok(())) => match (i.quiet, i.container) {
                (Some(quiet), _) => Some(quiet.into()),
                (None, Some(ContainerState::Established)) => None,
                (None, _) => {
                    c.phase = CreatePhase::Stopped(STOP_CONTAINER);
                    return CreateDo::Nothing;
                }
            },
        }
    };
    if let Some(reason) = reason {
        c.settle_from = None;
        return CreateDo::Wait(reason);
    }
    let Some(from) = c.settle_from else {
        c.settle_from = Some(i.frame);
        return CreateDo::Armed;
    };
    if i.frame.saturating_sub(from) < LINK_SETTLE_FRAMES {
        return CreateDo::Nothing;
    }
    c.settle_from = None;
    c.fires += 1;
    CreateDo::Fire
}

/// After the wrapper call of a [`CreateDo::Fire`]: `ret` is its answer, `reset_ok` whether the lobby state
/// reads None again after a false one ([`reset_failed_attempt`]).
fn create_after_fire(mut c: CreateCore, frame: u64, ret: bool, reset_ok: bool) -> CreateCore {
    if ret {
        c.phase = CreatePhase::Up { host_frames: 0 };
        c.fails = 0;
        return c;
    }
    c.fails += 1;
    c.retry_after = frame + CREATE_RETRY_FRAMES;
    c.phase = if !reset_ok {
        CreatePhase::Stopped(STOP_NO_RESET)
    } else if c.fails >= 3 {
        CreatePhase::Stopped(STOP_CREATES_FAILED)
    } else {
        CreatePhase::Idle
    };
    c
}

/// Why a later create should not run on this frame (first hit), or `None`. The module readings are made only
/// with the co-op modules installed (without them their gates read as quiet). Game thread.
fn create_quiet() -> Option<&'static str> {
    let gm = game_man();
    let modules = crate::solo_rules::modules_installed();
    if gm >= 0x10000 && peek::<u8>(gm + 0x10) != 0 {
        Some("a load is requested")
    } else if modules && crate::join_speed::loading() {
        Some("a load is running")
    } else if crate::solo_rules::player_alive() != Some(true) {
        Some("the player is dead or not active")
    } else if crate::sdk::with_instance::<GameDataMan, _>(|g| g.boss_fight_active).unwrap_or(false)
        || (modules && crate::boss_rules::held())
    {
        Some("a boss fight")
    } else if modules && crate::cutscene_watch::playing() {
        Some("a cutscene")
    } else if modules && crate::pseudo_multi::ceremony_on() {
        Some("an NPC fight")
    } else if crate::ending::requested() {
        Some("an ending is requested")
    } else if modules && crate::instant_leave::riding() {
        Some("riding")
    } else {
        None
    }
}

// --- Rung-3 JOIN driver (the joiner counterpart to SessionCreateDriver) -------------------------
//
// Drives the join wrapper 0x140cb1470(this, flag, a, b, c) so a second machine goes
// None -> TryToJoinSession -> Client and joins the driven host. Charted (docs/SESSION-DRIVE.md):
//   wrapper 0x140cb1470 -> inner 0x140cb52a0: past the availability gate 0x140cb7980 (bypassed by
//   bypass_session_create_gate), the inner reads the payload `a` as {begin=[a+0], end=[a+8]} (a byte
//   range), passes [begin,end) to a deserializer vmethod whose result lands at [this+0x28]; nonzero =>
//   lobby_state=4 (TryToJoinSession). Our synthesized host produces no real matchmaker blob, so we feed a
//   minimal blob (the host SteamID64) and — since the parse likely rejects it — the JOIN_FORCE_RESULT
//   hook forces [this+0x28] nonzero at the inner's result check so the FSM still advances (the same
//   "bypass the gate" approach that made the host stick). Fires like the create driver (in-world; holds
//   for the rung-2 link unless drive_fire_solo). Reuses stand_up_transport + land_socket_holder +
//   suppress_leave (the online-availability gate) exactly as the host does.

/// The join wrapper's win64 signature: `this`(rcx), `flag`(dl), `a`(r8), `b`(r9d), `c`(5th, stack).
/// (`JOIN_WRAPPER_OFFSET` is defined near the create-initiation hook — reused here.)
type JoinFn = unsafe extern "system" fn(*mut CSSessionManager, u8, *const JoinBlobDesc, u32, usize) -> bool;

/// The payload descriptor the join inner reads: `{ begin, end }` — a byte range `[begin, end)` (the host
/// join blob). The inner computes `len = end - begin` and hands `[begin, end)` to the deserializer.
#[repr(C)]
struct JoinBlobDesc {
    begin: usize,
    end: usize,
}

/// RTTI vtable of `SessionSteam@DLNR3D` (the object `LIVE_SESSION` holds). The game-lobby read checks
/// it before touching the field, so a stale or wrong pointer reads nothing.
const SESSION_STEAM_VTABLE_OFFSET: usize = 0x1_431f_f7a8 - 0x1_4000_0000;
/// `SessionSteam+0x568`: the session's Steam lobby id (fork, 2026-12-01, static analysis of 2.7.2.0):
/// the create step `0x142402a20` calls `ISteamMatchmaking::CreateLobby(public, n)`, and its completion
/// `0x142402a70` stores `LobbyCreated_t.m_ulSteamIDLobby` here; the join step `0x142403090` requires
/// 8 bytes of join data, stores them here and calls `JoinLobby` on them (`0x142403120` then reports a
/// failed call as `0x81140002_00000000 | ESteamAPICallFailure`). So the join data is a lobby id.
const SESSION_LOBBY_ID_FIELD: usize = 0x568;

/// A Steam lobby id: public universe (1) and the chat account type (8) in the top bits.
fn is_lobby_steam_id(id: u64) -> bool {
    (id >> 56) == 1 && ((id >> 52) & 0xF) == 8
}

/// Host: read the game session's Steam lobby id (once the session is `Host`) and hand it to the co-op
/// driver for publishing ([`crate::steam::GAME_LOBBY_TO_PUBLISH`]). Returns whether one is published.
///
/// Under `session_repeat` the session is found through the registry ([`live_host_session`]: the entry whose
/// handle is the manager's), not through the pointer the add-member hook kept: that pointer is the session
/// of the first create and dangles once it ended. Same object, same field on a first session.
fn publish_host_game_lobby() -> bool {
    if session_repeat() {
        let Some((session, id)) = snapshot().as_ref().and_then(live_host_session) else {
            return false;
        };
        if crate::steam::GAME_LOBBY_TO_PUBLISH.swap(id, Ordering::Relaxed) != id {
            log::info!(
                "session-probe: host game session lobby read (SessionSteam {session:#x} +0x568, a lobby id) — \
                 handing it to the co-op link for the joiner"
            );
        }
        return true;
    }
    let session = LIVE_SESSION.load(Ordering::Relaxed);
    if session == 0 {
        return false;
    }
    let image = match unsafe { GetModuleHandleA(PCSTR::null()) } {
        Ok(h) => h.0 as usize,
        Err(_) => return false,
    };
    // SAFETY: `session` is the SessionSteam the add-member hook saw, read only while this game's
    // lobby_state is Host (the session is alive); the vtable is checked before the field is read.
    let vt = unsafe { (session as *const usize).read_volatile() };
    if vt != image + SESSION_STEAM_VTABLE_OFFSET {
        return false;
    }
    let id = unsafe { ((session + SESSION_LOBBY_ID_FIELD) as *const u64).read_volatile() };
    if !is_lobby_steam_id(id) {
        return false;
    }
    if crate::steam::GAME_LOBBY_TO_PUBLISH.swap(id, Ordering::Relaxed) != id {
        log::info!(
            "session-probe: host game session lobby read (SessionSteam {session:#x} +0x568, a lobby id) — \
             handing it to the co-op link for the joiner"
        );
    }
    true
}

/// Host: the local player's place in the form a join's destination takes, handed to the co-op driver
/// for publishing ([`crate::steam::HOST_DEST_TO_PUBLISH`], "usc_dest" = `block:x:y:z:yaw`). Rounded to
/// 0.1 so a player standing still does not republish.
///
/// Fork (2026-12-01, static analysis of 2.7.2.0, docs/PORT-2.7.2.0.md item 16): the join info's map is a
/// **level-00 block** and its position is **local to that block** (`BlockPosition`, x/z within the tile,
/// y absolute). `PlayerIns.current_block_id` / `block_position` hold exactly that, refreshed by the game
/// every frame (`0x14065B1B0`: Havok -> block-local through `0x14061F570`). join9 sent the character's
/// `block_id` (a level-02 open-world tile, `m60_10_09_02`) with its Havok position: the joiner's load sat
/// in `STEP_WorldResWait` forever.
fn publish_host_dest() {
    let place = crate::sdk::with_instance::<eldenring::cs::WorldChrMan, _>(|wcm| {
        wcm.main_player.as_ref().and_then(|p| {
            use fromsoftware_shared::Subclass;
            let player = &**p;
            // The guard the presence probe uses: skip a half-wired ChrIns mid-load/teardown.
            player.superclass().chr_flags1c8.is_active().then(|| {
                let bp = &player.block_position;
                (i32::from(player.current_block_id), bp.x, bp.y, bp.z, bp.yaw, i32::from(player.superclass().block_id))
            })
        })
    })
    .flatten();
    let Some((block, x, y, z, yaw, chr_block)) = place else { return };
    // An open-world tile (areas 50..88) must be level 00 (low byte 0): the reload streams that tile.
    let area = (block as u32 >> 24) as u8;
    let open_world_level = block as u32 & 0xff;
    if block == -1 || block == 0 || ((50..=88).contains(&area) && open_world_level != 0) {
        if !HOST_DEST_COMPARED.swap(true, Ordering::Relaxed) {
            log::warn!(
                "session-probe: host place not usable — current_block_id={block:#x} (character block {chr_block:#x}); \
                 not published"
            );
        }
        return;
    }
    if !HOST_DEST_COMPARED.swap(true, Ordering::Relaxed) {
        log::info!(
            "session-probe: host place — current_block_id={block:#x} block_position=({x:.1}, {y:.1}, {z:.1}) \
             yaw={yaw:.2} (character block {chr_block:#x})"
        );
    }
    let text = format!("{block:x}:{x:.1}:{y:.1}:{z:.1}:{yaw:.2}");
    if let Ok(mut d) = crate::steam::HOST_DEST_TO_PUBLISH.lock()
        && d.as_deref() != Some(text.as_str())
    {
        *d = Some(text);
    }
}

/// The remote character's spawn (fork, 2026-12-01, static analysis of 2.7.2.0; docs/PORT-2.7.2.0.md item
/// 17). Each game builds the other player's PlayerIns only after receiving that player's packets 0x08
/// (base data), 0x0B (chr type) and 0x0C (equipment): `GameDataMan` (`[0x143D64FB8]`) keeps a byte per
/// game-data slot at `[+0x20][idx]` (bit 1 roster-add, 2 = 0x08, 8 = 0x0B, 4 = 0x0C; 0xF = complete), and
/// `TestNetStep` (`0x140CB1AC0` -> `0x140B091A0`) then creates it and clears the roster entry's join_wait
/// (+0xEA). A game sends its own character (`0x140CA1B40`, once per member: +0xEF) only with a valid local
/// character id `[[GameDataMan+8]+8]` (1..9997), which a joiner gets from the host's packet 0x07 at
/// protocol 1/2. Roster entries: 0x100 bytes at `[G+0x78..G+0x80)`; +0xD0 game-data index, +0xD4 cid,
/// +0xEA join_wait, +0xEF sent our character, +0xF0 got its 0x08. Logged on change, ~1/s.
const GAME_DATA_MAN_OFFSET: usize = 0x1_43d6_4fb8 - 0x1_4000_0000;
static SPAWN_STATUS_LAST: Mutex<String> = Mutex::new(String::new());

fn spawn_status() {
    let base = ADMIT_EXE_BASE.load(Ordering::Relaxed);
    if base == 0 {
        return;
    }
    let Some(g) = crate::sdk::with_instance::<CSSessionManager, _>(|s| s as *const CSSessionManager as usize) else {
        return;
    };
    let gdm = peek::<usize>(base + GAME_DATA_MAN_OFFSET);
    let local_cid = peek::<i32>(peek::<usize>(gdm + 8) + 8);
    let states = peek::<usize>(gdm + 0x20);
    let gm = peek::<usize>(base + GAME_MAN_OFFSET);
    let pim = peek::<usize>(gm + 0xd90);
    let (first, end) = (peek::<usize>(g + 0x78), peek::<usize>(g + 0x80));
    let mut entries = String::new();
    if first >= 0x10000 && end >= first && end - first <= 0x100 * 8 {
        let mut e = first;
        while e < end {
            let idx = peek::<i32>(e + 0xd0);
            let state = if states >= 0x10000 && (0..64).contains(&idx) { peek::<u8>(states + idx as usize) } else { 0xff };
            entries.push_str(&format!(
                " [idx={idx} cid={} join_wait={} sent_ours={} got_08={} data_state={state:#x}]",
                peek::<i32>(e + 0xd4),
                peek::<u8>(e + 0xea),
                peek::<u8>(e + 0xef),
                peek::<u8>(e + 0xf0)
            ));
            e += 0x100;
        }
    }
    // (A socket-manager settings readout here followed a wrong pointer chain into garbage during a join
    // and crashed the joiner in this DLL, 2026-12-01; removed.)
    // Our own PlayerGameData ([GameDataMan+8]): chr type (+0x98; what packet 0x0B sends the others, and
    // what decides the phantom glow) and multiplay role (+0xE5).
    let own = peek::<usize>(gdm + 8);
    entries.push_str(&format!(" | own chr_type={} role={}", peek::<i32>(own + 0x98), peek::<u8>(own + 0xe5)));
    let line = format!(
        "lobby={} protocol={} G+8={:#x} local cid={local_cid} PIM+0x174={} PIM+0x1a2={} entries:{entries}",
        peek::<u32>(g + 0xc),
        peek::<u32>(g + 0x10),
        peek::<u64>(g + 0x8),
        peek::<u32>(pim + 0x174),
        peek::<u8>(pim + 0x1a2)
    );
    let Ok(mut last) = SPAWN_STATUS_LAST.lock() else { return };
    if *last != line {
        log::info!("session-probe: spawn status — {line}");
        *last = line;
    }
}

/// The character-data senders and the creator (log-only): `0x140CA1B40(member)` sends this game's
/// character to one member, `0x140CA1DB4` is past its gates (it marks the member sent), `0x140CA1DD0`
/// sends to every member (the joiner at `STEP_HorseWait`), `0x140B091A0` creates a remote PlayerIns.
const SEND_CHR_OFFSET: usize = 0x1_40ca_1b40 - 0x1_4000_0000;
const SEND_CHR_ALL_OFFSET: usize = 0x1_40ca_1dd0 - 0x1_4000_0000;
const CREATE_REMOTE_OFFSET: usize = 0x1_40b0_91a0 - 0x1_4000_0000;
static SPAWN_HOOK_LOGS: AtomicU32 = AtomicU32::new(0);

fn log_spawn_step(name: &'static str, regs: *mut Registers) {
    if SPAWN_HOOK_LOGS.fetch_add(1, Ordering::Relaxed) >= 60 {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook registers (read only); rcx/rdi are logged as opaque values.
        let r = unsafe { &*regs };
        let base = ADMIT_EXE_BASE.load(Ordering::Relaxed);
        let gdm = peek::<usize>(base + GAME_DATA_MAN_OFFSET);
        let local_cid = peek::<i32>(peek::<usize>(gdm + 8) + 8);
        let (rva, _) = caller_of(r);
        reload_log(format_args!(
            "spawn step {name}: rcx={:#x} rdi={:#x} local cid={local_cid} caller rva={rva:#x}",
            r.rcx, r.rdi
        ));
    }));
}

/// The base-data packet 0x08 check `0x140CA5220` rejects a sender whose id (`[packet+4]`) equals this
/// game's own (`0x140A1D500([0x143D74F28])`, at `0x140CA52B2: cmp [rsi+4],eax`). In join10 that id read
/// 0 on both games (offline mode), so each game threw the other's base data away (data state stuck at
/// 0xD on both sides). `[debug.probes] rig_same_character_ok` (named after a first, wrong, copied-save
/// guess): at that compare, when the ids are equal, hand the check a different local id so the packet is
/// accepted. Real players in offline mode hit this too, so equal ids of 0 (offline) are always accepted.
const BASE_DATA_ID_CHECK_OFFSET: usize = 0x1_40ca_52b2 - 0x1_4000_0000;
static RIG_SAME_CHARACTER_OK: AtomicBool = AtomicBool::new(false);
static RIG_SAME_CHARACTER_LOGS: AtomicU32 = AtomicU32::new(0);

fn rig_base_data_id(_name: &'static str, regs: *mut Registers) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook registers at 0x140CA52B2: rsi = the packet (its +4 dword read), eax = the local id.
        let r = unsafe { &mut *regs };
        let sender = peek::<u32>(r.rsi as usize + 4);
        let local = r.rax as u32;
        if sender != local {
            return;
        }
        // Both ids read 0 when the games run offline (every Unseamless game does): that is not this game's
        // own packet, so it is always accepted (2026-12-02 two-PC run: the guest's settings lacked the
        // switch, rejected the host's base data and never built the host's character).
        let swap = RIG_SAME_CHARACTER_OK.load(Ordering::Relaxed) || local == 0;
        if RIG_SAME_CHARACTER_LOGS.fetch_add(1, Ordering::Relaxed) < 10 {
            log::info!(
                // Not the value: in a session it is the low half of a Steam ID, which is the account
                // number, and a bare 32-bit number has no shape the log's privacy sink could catch.
                "session-probe: base-data 0x08 sender id {} == own id ({}): {}",
                if sender == 0 { "0" } else { "nonzero" },
                if local == 0 { "offline: both 0" } else if swap { "rig_same_character_ok" } else { "rejected by the game" },
                if swap { "accepted" } else { "set rig_same_character_ok" }
            );
        }
        if swap {
            r.rax = (local ^ 0xffff_ffff) as u64;
        }
    }));
}

/// The guest's return-to-own-world routine `0x1405F8E70` (sets GameMan `warp_requested` +0x10, a warp
/// target, then `leave_session` unless protocol 7) and its script-event wrapper `0x140596450` (fork,
/// 2026-12-01): the joiner runs it right after reaching Ingame; stay_connected blocks only its last step.
/// Log-only, with the stack, to name the script event behind it.
const RETURN_HOME_OFFSET: usize = 0x1_405f_8e70 - 0x1_4000_0000;
const RETURN_HOME_EVENT_OFFSET: usize = 0x1_4059_6450 - 0x1_4000_0000;
static RETURN_HOME_LOGS: AtomicU32 = AtomicU32::new(0);

fn log_return_home(name: &'static str, regs: *mut Registers) {
    if RETURN_HOME_LOGS.fetch_add(1, Ordering::Relaxed) >= 20 {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: ilhook registers (read only).
        let r = unsafe { &*regs };
        let base = ADMIT_EXE_BASE.load(Ordering::Relaxed);
        let gm = peek::<usize>(base + GAME_MAN_OFFSET);
        let (rva, trail) = caller_of(r);
        reload_log(format_args!(
            "RETURN-HOME {name}: rcx={:#x} rdx={:#x} GameMan+0x10={} +0xbca={} caller rva={rva:#x} stack code rvas:{trail}",
            r.rcx,
            r.rdx,
            peek::<u8>(gm + 0x10),
            peek::<u8>(gm + 0xbca)
        ));
    }));
}

/// Set when the player leaves the session on purpose (the leave-session key): the join driver makes no
/// further attempts this run, so the joiner does not join straight back in.
static JOINING_STOPPED: AtomicBool = AtomicBool::new(false);

/// Stop the join driver for the rest of this run (see [`JOINING_STOPPED`]).
pub fn stop_joining() {
    JOINING_STOPPED.store(true, Ordering::Relaxed);
}

/// Set once this game has been a session's Client: after that, a session that ends (either side left)
/// stops the join driver ([`JOINING_STOPPED`]). join11 run 4 (2026-12-01): the host left with the leave
/// key, the guest drove a second join to the gone host and the guest's game hung. No log has a swallowed
/// `Fail`, so the hang fits the two hooks that then shared `Fail(code)` (see [`SESSION_FAIL_OFFSET`]).
/// Read only by the join driver's body of before `session_repeat`.
static WAS_CLIENT: AtomicBool = AtomicBool::new(false);

/// Logged the host's place reading once.
static HOST_DEST_COMPARED: AtomicBool = AtomicBool::new(false);

/// Joiner: the host's place ([`crate::steam::host_dest_from_host`]), parsed: (block, x, y, z, yaw).
fn host_dest() -> Option<(i32, f32, f32, f32, f32)> {
    let text = crate::steam::host_dest_from_host()?;
    let mut it = text.split(':');
    let block = u32::from_str_radix(it.next()?, 16).ok()? as i32;
    let x = it.next()?.parse().ok()?;
    let y = it.next()?.parse().ok()?;
    let z = it.next()?.parse().ok()?;
    let yaw = it.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
    Some((block, x, y, z, yaw))
}

/// Frames between driven join attempts (fork, 2026-12-01: ~20 s at 60 fps). A join that ends back at
/// `None` (the 2026-12-01 run dropped `TryToJoinSession -> None` ~28 frames after its connect init) is
/// retried after this long, up to `[debug.probes] join_attempts`, so one run gives several attempts.
const JOIN_RETRY_FRAMES: u64 = 1200;
/// How long the joiner waits (after the link) for the host game's lobby id before joining without it.
const GAME_LOBBY_WAIT_FRAMES: u64 = 1800;

/// The join attempt in flight (1-based; 0 = none yet), read by the `join-poll` trace to decide whether
/// to force the polled status (`[debug.probes] join_force_poll_after`).
static JOIN_ATTEMPT: AtomicU32 = AtomicU32::new(0);
/// `[debug.probes] join_force_poll_after` (0 = never force).
static JOIN_FORCE_POLL_AFTER: AtomicU32 = AtomicU32::new(0);

/// Join driver: mirrors [`SessionCreateDriver`]'s fire gating; builds a minimal blob from the host
/// SteamID64 and calls the join wrapper. Upstream's was one-shot; the fork retries (see
/// [`JOIN_RETRY_FRAMES`]). See the module comment above.
///
/// 2026-12-04, live switch `session_repeat` (not on a `drive_fire_solo` joiner, a rig-only setup): a join
/// is made for a **request** ([`request_join`], one per `coop::join`), as often as wanted in one process.
/// [`join_step`] holds every decision as a pure function; `on_frame_repeat` reads the game, asks it and
/// carries out the answer. Request 1 keeps the gates of before plus the inner join's own tests; after the
/// first Client a join also needs the old session fully gone and this game settled at home. Two attempts
/// per request, 3 s apart, always with the host game's session lobby id.
pub struct SessionJoinDriver {
    /// `session_repeat`: where the driver is.
    phase: JoinPhase,
    /// Frames in a row this game read as settled at home ([`home_unsettled`]).
    settled_frames: u32,
    /// The last "waiting" reason logged (logged again only when it changes).
    last_wait: String,
    /// Wrapper calls made in this process (the join-poll trace's attempt number).
    calls: u32,
    /// A failed attempt's lobby state could not be reset.
    lobby_stuck: bool,
    /// The "still joining after 45 s" line was logged for the join in flight.
    joining_diag: bool,
    /// The "protocol reset deferred" lines of this request, and when the last one was logged.
    defer_logs: u8,
    defer_at: Option<Instant>,
    /// Attempts made so far, and the most this run may make.
    attempts: u32,
    max_attempts: u32,
    /// Frame of the last attempt (the retry gap counts from it).
    last_attempt: Option<u64>,
    /// Logged "waiting for the host game's lobby id" once.
    lobby_wait_logged: bool,
    /// `[debug.probes] join_write_identity`.
    write_identity: bool,
    linked_since: Option<u64>,
    fire_solo: bool,
    /// Two-machine host-id override (both machines' SteamID64s; the joiner picks whichever isn't its own).
    peer_override: [u64; 2],
    /// Set the container's session-established bit (`container+0x7c0` bit 2) before the join, so the
    /// join-created session passes the readiness gate `0x142401750` and builds the emitter connection.
    /// See [`crate::config`] `join_set_established_bit` + docs/SESSION-DRIVE.md > "★ CLIENT-JOIN AIM SHEET".
    set_established_bit: bool,
    /// `[debug.probes] join_set_online_bit`: also OR in `container+0x7c0` bit 0x8 (signed in to Steam).
    set_online_bit: bool,
}

impl SessionJoinDriver {
    fn new(
        fire_solo: bool,
        peer_a: u64,
        peer_b: u64,
        set_established_bit: bool,
        max_attempts: u32,
        write_identity: bool,
        set_online_bit: bool,
    ) -> Self {
        Self {
            phase: JoinPhase::Idle,
            settled_frames: 0,
            last_wait: String::new(),
            calls: 0,
            lobby_stuck: false,
            joining_diag: false,
            defer_logs: 0,
            defer_at: None,
            set_online_bit,
            attempts: 0,
            max_attempts: max_attempts.max(1),
            last_attempt: None,
            lobby_wait_logged: false,
            write_identity,
            linked_since: None,
            fire_solo,
            peer_override: [peer_a, peer_b],
            set_established_bit,
        }
    }

    /// The host SteamID64 to join: the rung-2-linked partner if present, else the config peer override
    /// that isn't our own (the autonomous two-machine path — the joiner picks the host's id).
    fn host_steam_id(&self) -> Option<u64> {
        if let Some(p) = crate::coop::linked_peer() {
            return Some(p);
        }
        let self_id = crate::steam::self_steam_id();
        self.peer_override.into_iter().find(|&id| id != 0 && Some(id) != self_id)
    }
}

impl Feature for SessionJoinDriver {
    fn name(&self) -> &'static str {
        "session-join-driver"
    }

    fn phase(&self) -> CSTaskGroupIndex {
        CSTaskGroupIndex::FrameBegin
    }

    fn on_frame(&mut self, tick: Tick) {
        if tick.frame.is_multiple_of(60) {
            spawn_status();
        }
        // Whether this game sits settled in its own world (read by session_flow in either body).
        let snap = snapshot();
        if let Some(s) = &snap {
            self.settled_frames = if home_unsettled(s).is_none() { self.settled_frames.saturating_add(1) } else { 0 };
            HOME_SETTLED.store(self.settled_frames >= HOME_SETTLE_FRAMES, Ordering::Relaxed);
        }
        if session_repeat() && !self.fire_solo {
            if let Some(s) = snap {
                self.on_frame_repeat(tick, s);
            }
            return;
        }
        // The body of before `session_repeat`.
        // One session per run: once this game has been a Client, the session ending stops the driver.
        let lobby_now = crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state);
        if lobby_now == Some(LobbyState::Client) && !WAS_CLIENT.swap(true, Ordering::Relaxed) {
            log::info!("session-probe: joined as Client — failures are no longer swallowed; no rejoin after this session");
        }
        if WAS_CLIENT.load(Ordering::Relaxed)
            && lobby_now == Some(LobbyState::None)
            && !JOINING_STOPPED.swap(true, Ordering::Relaxed)
        {
            log::info!("session-probe: the session ended — the join driver stops (no automatic rejoin)");
        }
        if JOINING_STOPPED.load(Ordering::Relaxed) {
            return;
        }
        // A join the `session_repeat` body made before the switch was turned off is this body's one join too:
        // it has none of that body's gates (the old session gone, the holder, home settled).
        if one_shot_join_done(self.calls, EVER_CLIENT.load(Ordering::Relaxed)) {
            if lobby_now == Some(LobbyState::None) && !JOINING_STOPPED.swap(true, Ordering::Relaxed) {
                log::info!("session-probe: a join was already made in this process — the join driver stops (no automatic rejoin)");
            }
            return;
        }
        if self.attempts >= self.max_attempts {
            return;
        }
        if self.last_attempt.is_some_and(|f| tick.frame.saturating_sub(f) < JOIN_RETRY_FRAMES) {
            return;
        }
        if !crate::playstate::current().in_game() {
            return;
        }
        if crate::sdk::with_active_main_player(|_| ()).is_none() {
            return;
        }
        if !self.fire_solo && !crate::coop::is_linked() {
            self.linked_since = None;
            return;
        }
        let linked_since = *self.linked_since.get_or_insert_with(|| {
            let trigger = if self.fire_solo { "solo (drive_fire_solo)" } else { "side-channel linked" };
            log::info!(
                "session-probe: drive-join armed @frame {} — {trigger}; firing once the host game's session lobby id is known",
                tick.frame,
            );
            tick.frame
        });
        // Fork (2026-12-02): no fixed settle before a join (it cost ~3 s at 30 fps; owner: the guest's
        // load is too long). The join needs the side-channel link (the password check) and the host
        // game's session lobby id, which the wait below already gates on.
        let Some((base, lobby)) = crate::sdk::with_instance::<CSSessionManager, _>(|s| {
            (s as *const CSSessionManager as usize, crate::session::read(s).lobby_state)
        }) else {
            return;
        };
        if lobby != LobbyState::None {
            // Still in (or leaving) the last attempt's session: wait, and count the gap from now, so a
            // retry starts a full gap after the session ended.
            if self.attempts > 0 {
                self.last_attempt = Some(tick.frame);
            } else {
                log::info!("session-probe: drive-join skipped — lobby_state is {lobby:?}, need None");
                self.attempts = self.max_attempts;
            }
            return;
        }
        // Fork: the join data is the host game's session LOBBY id (the join step hands its 8 bytes to
        // `JoinLobby`; the host's SteamID made every attempt fail with InvalidHandle). Wait for the host
        // to publish it over our lobby (up to GAME_LOBBY_WAIT_FRAMES after the link), then use it; if it
        // never comes, fall back to the old host-SteamID join so the log still compares the two.
        let game_lobby = crate::steam::game_lobby_from_host();
        if game_lobby == 0 && tick.frame.saturating_sub(linked_since) < GAME_LOBBY_WAIT_FRAMES {
            if !self.lobby_wait_logged {
                self.lobby_wait_logged = true;
                log::info!("session-probe: drive-join waiting for the host game's session lobby id (over our lobby)");
            }
            return;
        }
        if !JOIN_OK.load(Ordering::Relaxed) {
            log::warn!("session-probe: drive-join — the join wrapper does not read as expected; not called");
            self.attempts = self.max_attempts;
            return;
        }
        self.attempts += 1;
        self.last_attempt = Some(tick.frame);
        JOIN_ATTEMPT.store(self.attempts, Ordering::Relaxed);
        if game_lobby == 0 {
            log::warn!(
                "session-probe: drive-join — no game lobby id from the host after {}s; joining with the host's \
                 SteamID as before (expect InvalidHandle)",
                GAME_LOBBY_WAIT_FRAMES / 60,
            );
        }
        let join_id = if game_lobby != 0 { game_lobby } else { self.host_steam_id().unwrap_or(0) };
        self.call_join(tick, base, join_id, game_lobby != 0, self.attempts, self.max_attempts);
    }
}

impl SessionJoinDriver {
    /// The join call itself: the registry init, the container's bits and identity, the 8-byte join data
    /// (`join_id`; `lobby_id_known`: it is the host game's session lobby id) and the wrapper call, with their
    /// log lines. `attempt` / `of` are the numbers the attempt line shows. Returns the lobby state after the
    /// call (`None` when it could not be made or read). Game thread, lobby state None.
    fn call_join(&self, tick: Tick, base: usize, join_id: u64, lobby_id_known: bool, attempt: u32, of: u32) -> Option<u32> {
        let force_from = JOIN_FORCE_POLL_AFTER.load(Ordering::Relaxed);
        log::info!(
            "session-probe: drive-join attempt {}/{} @frame {}{}",
            attempt,
            of,
            tick.frame,
            if force_from != 0 && JOIN_ATTEMPT.load(Ordering::Relaxed) >= force_from {
                " — join-poll status FORCED to connected this attempt"
            } else {
                " — join-poll status traced, not forced"
            },
        );

        let exe_base = match unsafe { GetModuleHandleA(PCSTR::null()) } {
            Ok(h) => h.0 as usize,
            Err(e) => {
                log::error!("session-probe: drive-join — GetModuleHandle(NULL) failed: {e}");
                return None;
            }
        };
        // Build a minimal blob = the host SteamID64 (8 bytes). The parse likely needs more, but the
        // JOIN_FORCE_RESULT hook forces the result gate so the FSM advances regardless (see module comment).
        let host_id = self.host_steam_id().unwrap_or(0);
        let blob: &'static mut [u8] = vec![0u8; 8].leak();
        blob.copy_from_slice(&join_id.to_le_bytes());
        log::info!(
            "session-probe: drive-join — join data = {}",
            if lobby_id_known { "the host game's session lobby id (lobby-type SteamID)" } else { "the host's SteamID (fallback)" },
        );
        let bp = blob.as_ptr() as usize;
        let desc = JoinBlobDesc { begin: bp, end: bp + 8 };
        let fn_addr = exe_base + JOIN_WRAPPER_OFFSET;
        // SAFETY: `fn_addr` is the join wrapper at the live exe base; called with this=[G] (live singleton),
        // a minimal {begin,end} blob descriptor that outlives the call, and guessed scalar args, on the main
        // thread with lobby_state==None. A fault surfaces via the crashdump SEH handler.
        // Initialize the connection registry the join needs. The join's connection-from-blob 0x1423fa290
        // bails at its FIRST check (registry-ready 0x141ebd770 = `return [registry+0x10]`) because on the
        // joiner the registry (*(G+0x60)+0x710) is fully uninitialized ([+0x10]=0, array/cap/count=0) — the
        // host's create inits it, the join expects it pre-inited. Wire it: a leaked slot array at +0x18, a
        // capacity at +0x20, count 0 at +0x24, and the ready flag +0x10=1. Then 0x1423fa290 passes the ready
        // check and proceeds to create + register the host connection (next fault, if any, localizes further).
        // SAFETY: `base` is the live CSSessionManager; +0x60 is in-bounds; the registry is a live sub-object.
        unsafe {
            let netman = ((base + 0x60) as *const usize).read_volatile();
            if netman != 0 {
                let reg = netman + 0x710;
                if ((reg + 0x10) as *const u32).read_volatile() == 0 {
                    let slots: &'static mut [usize] = vec![0usize; 16].leak(); // 16 connection slots
                    ((reg + 0x18) as *mut usize).write_volatile(slots.as_mut_ptr() as usize);
                    ((reg + 0x20) as *mut u32).write_volatile(16); // capacity
                    ((reg + 0x24) as *mut u32).write_volatile(0); // count
                    ((reg + 0x10) as *mut u32).write_volatile(1); // ready
                    log::info!(
                        "session-probe: drive-join — initialized empty registry {reg:#x} (ready[+0x10]=1, \
                         array[+0x18]={:#x} cap=16) so 0x1423fa290 passes its ready check",
                        slots.as_ptr() as usize,
                    );
                }

                // Readiness pre-wire (the CLIENT-JOIN AIM SHEET fix). The join creates a fresh SessionSteam
                // and gates it on readiness 0x142401750, whose container sub-predicate 0x1423f82e0 returns
                // false unless container+0x7c0 bit 2 (the session-established bit) is set. `netman` (=*(G+0x60))
                // IS that container (the registry above is netman+0x710, and create allocs the fresh session
                // from [[registry+8]+0x48] = container+0x48, so [registry+8]==container==netman). A join-only
                // client never set the bit → readiness fails → 0x1423fa290 destroys the session and bails
                // before the blob-parse ([G+0x28]=0, no emitter).
                //
                // SET IT WITH A DIRECT OR — NOT by calling the session-established handler 0x1423f8820. The
                // 2026-07-05 run PROVED calling that handler passes readiness + builds the emitter + reaches
                // Client/JoinCheck, but it ALSO builds a real +0x708 establish-session connection, and ~30s
                // later the joiner crashed at eldenring.exe+0x3f4860 reading 0x1c5 — the exact null-session
                // signature of the establish-vs-join FSM conflict (config.rs `symmetric_peer` / drive_join
                // notes). The readiness socket-service step doesn't need the handler: `land_socket_holder`
                // already lands a real holder at [container+0x708] on the client (rig-confirmed same run,
                // "socketmgr init returned 1 … wrote [container+0x708]"). So OR-in bit 2 alone — exactly what
                // the container predicate 0x1423f82e0 tests, nothing else — and let stand_up_transport +
                // land_socket_holder (already on) provide the socket layer readiness allocs after the bit.
                // (join-aim /ultracheck correction, 2026-07-05.)
                if self.set_established_bit {
                    let field_ptr = (netman + 0x7c0) as *mut usize;
                    let before = field_ptr.read_volatile();
                    // Fork (join7, 2026-12-01): bit 0x8 = signed in to Steam. The real established handler
                    // 0x1423f8820 sets it after `ISteamUser::BLoggedOn()` (else it fails 0x8102000400000000),
                    // and 0x1423f8a80 follows Steam's server connect/disconnect events. With it clear, a
                    // session whose container needs it (`[container+0xa8]`) queues its own leave with
                    // 0x8102000400000000 the moment it starts (vtable +0xe0 -> 0x1423ff380), and that leave
                    // ran at JoinCheck in every join6/join7 attempt. We are signed in (we are in a Steam lobby).
                    let bits = if self.set_online_bit { 0b1100 } else { 0b100 };
                    field_ptr.write_volatile(before | bits);
                    // Fork: the container's identity (`+0x7f8`) — the LOCAL player's own SteamID (the final
                    // join step looks the member up by it: `0x1423feed0` reads it, `0x1423ffd30` finds the
                    // member). join4 settled it: with the host's id the joiner's roster marked the HOST as
                    // local; with our own it read host = remote host, us = local, and the join went Client.
                    if self.write_identity {
                        let (which, id) = ("our own", crate::steam::self_steam_id().unwrap_or(0));
                        if id != 0 {
                            ((netman + 0x7f8) as *mut u64).write_volatile(id);
                            log::info!(
                                "session-probe: drive-join attempt {} — container identity [+0x7f8] set to {which} SteamID",
                                attempt,
                            );
                        }
                    }
                    let identity = ((netman + 0x7f8) as *const usize).read_volatile();
                    log::info!(
                        "session-probe: drive-join — session-established bit OR-in on container={netman:#x}: \
                         [+0x7c0] {before:#x} -> {:#x} (bit2{}); +0x7f8 identity={} \
                         (bit2 set => readiness 0x142401750 container-predicate 0x1423f82e0 should pass; \
                         no handler call => no +0x708 establish artifact / +0x3f4860 crash)",
                        before | bits,
                        if self.set_online_bit { " + 0x8 signed in" } else { "" },
                        crate::privacy::word(identity as u64),
                    );
                }
            }
        }
        let join: JoinFn = unsafe { std::mem::transmute::<usize, JoinFn>(fn_addr) };
        log::info!(
            "session-probe: drive-join @frame {} — calling join wrapper {fn_addr:#x}(this={base:#x}, flag=0, \
             blob={{{bp:#x}..+8 = host {}}}, b=0, c=0); lobby was None",
            tick.frame,
            unseamless_core::diagnostics::peer_tag(host_id),
        );
        let ret = unsafe { join(base as *mut CSSessionManager, 0, &desc, 0, 0) };
        let after = crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state);
        log::info!(
            "session-probe: drive-join returned {ret} — lobby_state now {after:?} \
             (TryToJoinSession/Client=driven OK; FailedToJoinSession=internal gate rejected)",
        );
        // Chart the connection-handle registry the update task polls. The joiner path (0x140cb2d41) polls
        // [G+0x28]; the registry is *(G+0x60)+0x710 (via 0x1423f58e0), and its vtable slot +0x10 is the
        // blob→connection method (create uses +8 → [G+0x24]). Log [G+0x24]/[G+0x28] + the registry vtable +
        // slot +0x10/+8 addresses so we can disassemble the blob parser and build a valid blob (a real
        // handle in [G+0x28] is what advances the joiner to Client).
        // SAFETY: `base` is the live CSSessionManager; +0x24/+0x28/+0x60 are in-bounds; the registry chain
        // is null-guarded before each deref.
        unsafe {
            let h24 = ((base + 0x24) as *const u32).read_volatile();
            let h28 = ((base + 0x28) as *const u32).read_volatile();
            let netman = ((base + 0x60) as *const usize).read_volatile();
            let (reg, reg_vt, slot8, slot10) = if netman != 0 {
                let reg = netman + 0x710;
                let vt = (reg as *const usize).read_volatile();
                let s8 = if vt != 0 { ((vt + 8) as *const usize).read_volatile() } else { 0 };
                let s10 = if vt != 0 { ((vt + 0x10) as *const usize).read_volatile() } else { 0 };
                (reg, vt, s8, s10)
            } else {
                (0, 0, 0, 0)
            };
            // The registry-ready check 0x141ebd770 just returns [registry+0x10]; 0x1423fa290 fails there if
            // it's 0. Also read the connection array [registry+0x18], capacity [+0x20], count [+0x24].
            let (r10, r18, r20, r24) = if reg != 0 {
                (
                    ((reg + 0x10) as *const u32).read_volatile(),
                    ((reg + 0x18) as *const usize).read_volatile(),
                    ((reg + 0x20) as *const u32).read_volatile(),
                    ((reg + 0x24) as *const u32).read_volatile(),
                )
            } else {
                (0, 0, 0, 0)
            };
            log::info!(
                "session-probe: drive-join — handles [G+0x24]={h24:#x} (create/host) [G+0x28]={h28:#x} \
                 (join/client — update task polls THIS); registry {reg:#x} vtable={reg_vt:#x} \
                 create-slot[+8]={slot8:#x} join-slot[+0x10]={slot10:#x} | registry-ready[+0x10]={r10:#x} \
                 (0 => 0x1423fa290 fails the ready check) array[+0x18]={r18:#x} cap[+0x20]={r20} count[+0x24]={r24}",
            );
        }
        after.map(|lobby| lobby as u32)
    }

    /// One frame under `session_repeat`: read the game, ask [`join_step`], carry out its answer.
    fn on_frame_repeat(&mut self, tick: Tick, snap: SessionSnapshot) {
        let now = Instant::now();
        // (`WAS_CLIENT`: the one-shot body saw a Client session before the switch was turned on.)
        if snap.lobby == LOBBY_CLIENT || WAS_CLIENT.load(Ordering::Relaxed) {
            EVER_CLIENT.store(true, Ordering::Relaxed);
        }
        let modules = crate::solo_rules::modules_installed();
        let inputs = JoinInputs {
            now,
            lobby: snap.lobby,
            intent: *JOIN_INTENT.lock().unwrap_or_else(|e| e.into_inner()),
            coop_generation: crate::coop::generation(),
            coop_in_session: crate::coop::session_flags().in_session,
            joins_blocked: JOINS_BLOCKED.load(Ordering::Relaxed),
            join_ok: JOIN_OK.load(Ordering::Relaxed),
            in_game: crate::playstate::current().in_game(),
            active_player: crate::sdk::with_active_main_player(|_| ()).is_some(),
            linked: crate::coop::is_linked(),
            handle: snap.handle,
            f1a: snap.f1a,
            ceremony: modules && crate::pseudo_multi::ceremony_on(),
            lobby_stuck: self.lobby_stuck,
            holder: holder_gate(
                &snap,
                VETO_FIELD_READ.load(Ordering::Relaxed),
                HOLDER_LANDED.load(Ordering::Relaxed),
                STANDUP_CONNECTION.load(Ordering::Relaxed),
            ),
            ever_client: EVER_CLIENT.load(Ordering::Relaxed),
            gone: session_gone(&snap),
            unsettled: if HOME_SETTLED.load(Ordering::Relaxed) {
                None
            } else {
                Some(home_unsettled(&snap).unwrap_or("its own world has not been quiet for 60 frames yet"))
            },
            id: crate::steam::game_lobby_from_host(),
        };
        self.log_deferred_reset(&snap, now);
        let (phase, effects) = join_step(self.phase, &inputs);
        self.phase = phase;
        let mut queue: std::collections::VecDeque<JoinFx> = effects.into();
        while let Some(fx) = queue.pop_front() {
            match fx {
                JoinFx::BecameClient { id } => {
                    let k = CLIENT_SESSIONS.fetch_add(1, Ordering::Relaxed) + 1;
                    let same = id != 0
                        && session_by_handle(&snap).is_some_and(|session| peek::<u64>(session + SESSION_LOBBY_ID_FIELD) == id);
                    log::info!(
                        "session-probe: rejoin — Client, session #{k} of this process (joined lobby equals the published lobby: {same})"
                    );
                }
                JoinFx::Taken { serial, generation, adopted } => {
                    {
                        let mut intent = JOIN_INTENT.lock().unwrap_or_else(|e| e.into_inner());
                        if intent.serial == serial {
                            intent.taken = true;
                        }
                    }
                    self.last_wait.clear();
                    self.defer_logs = 0;
                    log::info!(
                        "session-probe: rejoin — join requested #{serial} (side-channel generation {generation}){}",
                        if adopted { " — adopts the join in flight" } else { "" },
                    );
                }
                JoinFx::Rearm => rearm_session_logs(),
                JoinFx::Waiting(reason) => {
                    if reason != self.last_wait {
                        log::info!("session-probe: rejoin — waiting: {reason}");
                        self.last_wait = reason;
                    }
                }
                JoinFx::RequestEnded { serial, why } => {
                    self.last_wait.clear();
                    log::info!("session-probe: rejoin — request #{serial} ended: {why}");
                }
                JoinFx::Say(what) => match what {
                    JoinSay::NotOpenYet => crate::session_flow::not_open_yet(),
                    JoinSay::JoinWaits => crate::session_flow::join_waits(),
                    JoinSay::JoinFailed => crate::session_flow::join_failed(),
                    JoinSay::CannotJoin => crate::session_flow::guest_cannot_join(),
                },
                JoinFx::Block(why) => {
                    JOINS_BLOCKED.store(true, Ordering::Relaxed);
                    log::warn!("session-probe: rejoin — joins blocked: {why} | {snap}");
                    crate::session_flow::guest_cannot_join();
                }
                JoinFx::LeaveQuiet => crate::coop::leave_quiet(),
                JoinFx::TryReset => {
                    if !reset_failed_attempt(snap.g) {
                        self.lobby_stuck = true;
                    }
                }
                JoinFx::ClearToJoin { serial } => {
                    log::info!(
                        "session-probe: rejoin — clear to join #{serial} | {snap} | world {} instant_leave {} | holder {}",
                        world_type(),
                        if !modules || crate::instant_leave::idle() { "idle" } else { "busy" },
                        inputs.holder,
                    );
                }
                JoinFx::Attempt { id, attempt } => {
                    self.calls += 1;
                    self.joining_diag = false;
                    JOIN_ATTEMPT.store(self.calls, Ordering::Relaxed);
                    let after = self.call_join(tick, snap.g, id, true, attempt as u32, JOIN_ATTEMPTS_PER_REQUEST as u32);
                    if let JoinPhase::Wanted(req) = self.phase {
                        let (phase, more) = join_after_call(req, id, after.unwrap_or(LOBBY_NONE), &inputs);
                        self.phase = phase;
                        queue.extend(more);
                    }
                }
                JoinFx::AttemptFailed { attempt, why } => {
                    reset_failed_attempt(snap.g);
                    let status = JOIN_POLL_LAST.lock().unwrap_or_else(|e| e.into_inner()).1;
                    log::info!(
                        "session-probe: rejoin — attempt {attempt} failed ({why}; join-poll status {status:#x}; lobby now {})",
                        peek::<u32>(snap.g + 0x0c),
                    );
                }
                JoinFx::StillJoining => {
                    if !self.joining_diag {
                        self.joining_diag = true;
                        log::info!("session-probe: rejoin — still joining after 45 s | {snap}");
                    }
                }
                JoinFx::SessionEnded { since } => {
                    log::info!(
                        "session-probe: rejoin — session #{} ended ({}) after {} s | {snap}",
                        CLIENT_SESSIONS.load(Ordering::Relaxed),
                        if crate::session_flow::own_leave_within(Duration::from_secs(10)) { "own leave" } else { "ended by the game" },
                        now.saturating_duration_since(since).as_secs(),
                    );
                }
            }
        }
        let state = match self.phase {
            JoinPhase::Idle => JoinState::Idle,
            JoinPhase::Wanted(_) => JoinState::Wanted,
            JoinPhase::Joining(req, _, _) if req.cancelled => JoinState::Leaving,
            JoinPhase::Joining(..) => JoinState::Joining,
            JoinPhase::InSession { .. } => JoinState::InSession,
        };
        JOIN_STATE.store(state as u8, Ordering::Relaxed);
    }

    /// After a session, while a join waits with lobby None and a protocol state the game has not put back
    /// to 0 yet: the four readings that defer the game's own reset, once a second, ten lines per request
    /// (2026-12-03: a guest sat at "lobby None, protocol Ingame" for 25.7 s and no log said why).
    fn log_deferred_reset(&mut self, snap: &SessionSnapshot, now: Instant) {
        let image = IMAGE.load(Ordering::Relaxed);
        if !matches!(self.phase, JoinPhase::Wanted(_))
            || !EVER_CLIENT.load(Ordering::Relaxed)
            || image == 0
            || snap.lobby != LOBBY_NONE
            || snap.protocol == 0
            || snap.protocol > 0x20
            || self.defer_logs >= 10
            || self.defer_at.is_some_and(|t| now.saturating_duration_since(t) < Duration::from_secs(1))
        {
            return;
        }
        self.defer_logs += 1;
        self.defer_at = Some(now);
        let table = peek::<u8>(image + PROTOCOL_RESET_TABLE_OFFSET + snap.protocol as usize);
        let cutscene = crate::solo_rules::modules_installed() && crate::cutscene_watch::playing();
        let event = peek::<usize>(image + PROTOCOL_RESET_EVENT_OFFSET);
        let inner = if event >= 0x10000 { peek::<usize>(event + 8) } else { 0 };
        let bit = if inner >= 0x10000 { peek::<u8>(inner + 0x8a) & 1 } else { 0 };
        log::info!(
            "session-probe: rejoin — protocol reset deferred: table[{}]={table} cutscene={cutscene} [G+0x1E]={} event bit={bit}",
            snap.protocol,
            snap.f1e,
        );
    }
}

/// Frames in a row at home before a game counts as settled there.
const HOME_SETTLE_FRAMES: u32 = 60;
/// Join attempts per request, and the pause between them.
const JOIN_ATTEMPTS_PER_REQUEST: u8 = 2;
const JOIN_RETRY_GAP: Duration = Duration::from_secs(3);
/// A request that was linked but has not joined this long after its first link ends, linked still or not.
const JOIN_LINKED_MAX: Duration = Duration::from_secs(60);
/// How long a join waits before it says so on screen: for its gates, and for the host's lobby id.
const JOIN_GATE_SAY: Duration = Duration::from_secs(3);
const JOIN_ID_SAY: Duration = Duration::from_secs(5);
/// A join in flight gets one diagnostic line after this long (nothing is forced).
const JOINING_DIAG_AFTER: Duration = Duration::from_secs(45);

/// Why this game is not settled in its own world right now (the first of seven readings that fails), or
/// `None`: the world type, a requested load, a running load, the in-place return, the two session bytes
/// `G+0x1C` / `G+0x1D`, the session countdown `G+0x1C4` (negative when idle). The two module readings are
/// made only with the co-op modules installed. Game thread.
fn home_unsettled(s: &SessionSnapshot) -> Option<&'static str> {
    let gm = game_man();
    let modules = crate::solo_rules::modules_installed();
    if gm >= 0x10000 && peek::<u8>(gm + 0xbca) != 0 {
        Some("this game is not in its own world yet")
    } else if gm >= 0x10000 && peek::<u8>(gm + 0x10) != 0 {
        Some("a load is requested")
    } else if modules && crate::join_speed::loading() {
        Some("a load is running")
    } else if modules && !crate::instant_leave::idle() {
        Some("the return to its own world is running")
    } else if s.f1c != 0 {
        Some("G+0x1C")
    } else if s.f1d != 0 {
        Some("G+0x1D")
    } else if s.countdown >= 0.0 || s.countdown.is_nan() {
        Some("the session countdown")
    } else {
        None
    }
}

/// The socket holder `[C+0x708]` before a join. The game builds a new session from it with no null check, and
/// never writes it at a session's end; the mod never writes it either after the first lever.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HolderGate {
    /// Null, and the first lever has not run: the first join lands it.
    NotLanded,
    /// The holder the mod landed (or, with none landed by the mod, any real holder), with `refs` references.
    Ok { refs: u32 },
    /// Set, but not what is expected: allowed (and printed) before the first Client, blocking after it.
    Unexpected { vt_ok: bool, refs: u32, landed: bool, conn: bool },
    /// Null after the first lever ran: a join would make the game read through null. Always blocking.
    NullAfterLever,
}

impl std::fmt::Display for HolderGate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HolderGate::NotLanded => write!(f, "not landed yet"),
            HolderGate::Ok { refs } => write!(f, "ok refs={refs} wraps standup"),
            HolderGate::Unexpected { vt_ok, refs, landed, conn } => {
                write!(f, "UNEXPECTED vt_ok={vt_ok} refs={refs} landed={landed} conn={conn}")
            }
            HolderGate::NullAfterLever => write!(f, "NULL after the first lever"),
        }
    }
}

/// `veto_read`: the first lever ran (`VETO_FIELD_READ`); `landed`: the holder the mod landed (0 = none);
/// `standup`: the connection the mod stood up (what a landed holder wraps).
fn holder_gate(s: &SessionSnapshot, veto_read: bool, landed: usize, standup: usize) -> HolderGate {
    if s.holder == 0 {
        return if veto_read { HolderGate::NullAfterLever } else { HolderGate::NotLanded };
    }
    let is_landed = landed == 0 || s.holder == landed;
    let conn = landed == 0 || s.holder_conn == standup;
    if s.holder_vt_ok && s.holder_refs >= 1 && is_landed && conn {
        HolderGate::Ok { refs: s.holder_refs }
    } else {
        HolderGate::Unexpected { vt_ok: s.holder_vt_ok, refs: s.holder_refs, landed: is_landed, conn }
    }
}

/// One join request as the driver follows it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Req {
    serial: u32,
    /// The side-channel generation the request belongs to.
    generation: u64,
    /// When the side channel was first seen linked for this request.
    linked_at: Option<Instant>,
    /// Wrapper calls made for this request.
    attempt: u8,
    failed_at: Option<Instant>,
    cancelled: bool,
    /// Since when a gate holds the join, and since when the host's lobby id is missing.
    gate_since: Option<Instant>,
    id_since: Option<Instant>,
    /// The two on-screen "waiting" sentences were said for this request.
    told_wait: bool,
    told_id: bool,
}

impl Req {
    fn new(serial: u32, generation: u64) -> Self {
        Req {
            serial,
            generation,
            linked_at: None,
            attempt: 0,
            failed_at: None,
            cancelled: false,
            gate_since: None,
            id_since: None,
            told_wait: false,
            told_id: false,
        }
    }
}

/// Where the guest's join driver is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum JoinPhase {
    Idle,
    /// A join is wanted and waits for its gates.
    Wanted(Req),
    /// The wrapper was called with this lobby id at this moment.
    Joining(Req, u64, Instant),
    /// This game is a session's Client (`serial` / `generation` of the request it came from, `id` of the
    /// lobby it joined; 0 when unknown).
    InSession { serial: u32, generation: u64, id: u64, since: Instant },
}

/// One frame's readings for [`join_step`].
#[derive(Clone, Copy, Debug)]
struct JoinInputs {
    now: Instant,
    lobby: u32,
    intent: JoinIntent,
    /// `coop::generation()` and whether the side channel is in a session at all, and linked.
    coop_generation: u64,
    coop_in_session: bool,
    linked: bool,
    joins_blocked: bool,
    join_ok: bool,
    in_game: bool,
    active_player: bool,
    /// `G+8`, `G+0x1A`, a ceremony: the inner join's own tests besides the lobby state.
    handle: u32,
    f1a: u8,
    ceremony: bool,
    /// A failed attempt's lobby state could not be reset.
    lobby_stuck: bool,
    holder: HolderGate,
    ever_client: bool,
    /// [`session_gone`], and why this game is not settled at home (`None`: it is).
    gone: Result<(), &'static str>,
    unsettled: Option<&'static str>,
    /// The host game's session lobby id (0 = none published).
    id: u64,
}

/// A sentence the join driver has session_flow say.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum JoinSay {
    NotOpenYet,
    JoinWaits,
    JoinFailed,
    CannotJoin,
}

/// What `on_frame_repeat` carries out for a step, in order.
#[derive(Clone, PartialEq, Eq, Debug)]
enum JoinFx {
    /// Lobby Client outside `InSession`: count and log the session (`id` = the lobby joined, 0 unknown).
    BecameClient { id: u64 },
    /// The request in [`JOIN_INTENT`] was taken: mark it, log it.
    Taken { serial: u32, generation: u64, adopted: bool },
    /// A new request with no join in flight: the per-session log caps start over.
    Rearm,
    /// Logged when the reason changes.
    Waiting(String),
    RequestEnded { serial: u32, why: &'static str },
    Say(JoinSay),
    /// No further join in this process: set the flag, log the snapshot, say it.
    Block(&'static str),
    /// `coop::leave_quiet()`.
    LeaveQuiet,
    /// Lobby 2 / 5 before a join: call [`reset_failed_attempt`].
    TryReset,
    /// Log every reading of the gates.
    ClearToJoin { serial: u32 },
    /// Call the join wrapper with this lobby id, then [`join_after_call`].
    Attempt { id: u64, attempt: u8 },
    /// Reset the lobby state and log the failure.
    AttemptFailed { attempt: u8, why: &'static str },
    /// Lobby TryToJoinSession for 45 s (logged once per join).
    StillJoining,
    /// The session this game was a Client of ended.
    SessionEnded { since: Instant },
}

/// One frame of the join driver, as a pure function of its phase and the frame's readings.
fn join_step(phase: JoinPhase, i: &JoinInputs) -> (JoinPhase, Vec<JoinFx>) {
    let mut fx = Vec::new();
    let mut phase = phase;
    // Any frame with lobby Client puts the driver in InSession, whatever it was doing.
    if i.lobby == LOBBY_CLIENT && !matches!(phase, JoinPhase::InSession { .. }) {
        let (serial, generation, id) = match phase {
            JoinPhase::Wanted(req) => (req.serial, req.generation, 0),
            JoinPhase::Joining(req, id, _) => (req.serial, req.generation, id),
            _ => (0, i.coop_generation, 0),
        };
        phase = JoinPhase::InSession { serial, generation, id, since: i.now };
        fx.push(JoinFx::BecameClient { id });
    }
    // A new request.
    if !i.intent.taken {
        let new = Req::new(i.intent.serial, i.intent.generation);
        let adopted = matches!(phase, JoinPhase::Joining(..));
        phase = match phase {
            JoinPhase::Idle | JoinPhase::Wanted(_) => JoinPhase::Wanted(new),
            // A join is in flight: the new request adopts it (and its attempt count).
            JoinPhase::Joining(old, id, since) => JoinPhase::Joining(Req { attempt: old.attempt, ..new }, id, since),
            JoinPhase::InSession { id, since, .. } => {
                JoinPhase::InSession { serial: new.serial, generation: new.generation, id, since }
            }
        };
        fx.push(JoinFx::Taken { serial: new.serial, generation: new.generation, adopted });
        if matches!(phase, JoinPhase::Wanted(_)) {
            fx.push(JoinFx::Rearm);
        }
    }
    if i.intent.cancelled {
        match &mut phase {
            JoinPhase::Wanted(req) | JoinPhase::Joining(req, _, _) if req.serial == i.intent.serial => req.cancelled = true,
            _ => {}
        }
    }
    let phase = match phase {
        JoinPhase::Idle => JoinPhase::Idle,
        JoinPhase::Wanted(req) => wanted_step(req, i, &mut fx),
        JoinPhase::Joining(req, id, since) => match i.lobby {
            LOBBY_NONE | LOBBY_FAILED_JOIN => failed_attempt(req, "the join ended without a session", i, &mut fx),
            LOBBY_TRY_JOIN => {
                if i.now.saturating_duration_since(since) >= JOINING_DIAG_AFTER {
                    fx.push(JoinFx::StillJoining);
                }
                JoinPhase::Joining(req, id, since)
            }
            _ => JoinPhase::Joining(req, id, since),
        },
        JoinPhase::InSession { serial, generation, id, since } => {
            if i.lobby == LOBBY_NONE {
                fx.push(JoinFx::SessionEnded { since });
                // After an own leave the generation has moved on and nothing is called; after the host's
                // close the side channel is dropped here, so a new join can be asked for at once.
                if i.coop_generation == generation {
                    fx.push(JoinFx::LeaveQuiet);
                }
                JoinPhase::Idle
            } else {
                JoinPhase::InSession { serial, generation, id, since }
            }
        }
    };
    (phase, fx)
}

/// A wanted join: its gates in order; the first that fails is the reason it waits (or ends).
fn wanted_step(mut req: Req, i: &JoinInputs, fx: &mut Vec<JoinFx>) -> JoinPhase {
    let serial = req.serial;
    // 1. Is the request still wanted?
    let over = if req.cancelled {
        Some("cancelled")
    } else if i.coop_generation != req.generation {
        Some("a newer side-channel session")
    } else if !i.coop_in_session {
        Some("the side channel is off")
    } else {
        None
    };
    if let Some(why) = over {
        fx.push(JoinFx::RequestEnded { serial, why });
        return JoinPhase::Idle;
    }
    // 2. May this process join at all?
    if i.joins_blocked || !i.join_ok {
        let why = if i.joins_blocked { "joins are blocked in this game process" } else { "the join wrapper does not read as expected" };
        fx.push(JoinFx::RequestEnded { serial, why });
        fx.push(JoinFx::Say(JoinSay::CannotJoin));
        return JoinPhase::Idle;
    }
    // 3. The gates of before: in the world, with a player, the side channel linked.
    let early = if !i.in_game {
        Some("not in the game world")
    } else if !i.active_player {
        Some("no active player")
    } else if !i.linked {
        Some("the side channel is not linked yet")
    } else {
        None
    };
    if early.is_none() {
        req.linked_at.get_or_insert(i.now);
    }
    // Tested before the early gates once the request was linked: a link that went silent reads "not linked" for
    // good (the guest's side channel never ends by itself on a silent host), and the request would wait for ever
    // in a view where the connect key does nothing.
    if req.linked_at.is_some_and(|at| i.now.saturating_duration_since(at) >= JOIN_LINKED_MAX) {
        fx.push(JoinFx::RequestEnded { serial, why: "not joined 60 s after the link" });
        fx.push(JoinFx::LeaveQuiet);
        fx.push(JoinFx::Say(JoinSay::JoinFailed));
        return JoinPhase::Idle;
    }
    if let Some(reason) = early {
        fx.push(JoinFx::Waiting(reason.to_string()));
        return JoinPhase::Wanted(req);
    }
    // 4. The inner join's own tests (it answers "true" without acting in some of these states).
    if i.lobby == LOBBY_FAILED_CREATE || i.lobby == LOBBY_FAILED_JOIN {
        if i.lobby_stuck {
            fx.push(JoinFx::Block("a failed attempt's lobby state cannot be reset"));
            fx.push(JoinFx::RequestEnded { serial, why: "joins are blocked in this game process" });
            return JoinPhase::Idle;
        }
        fx.push(JoinFx::TryReset);
        return gate_wait(req, i, format!("lobby {} of a failed attempt", i.lobby), fx);
    }
    let inner = if i.lobby != LOBBY_NONE {
        Some(format!("lobby {}", i.lobby))
    } else if i.handle != 0 {
        Some("G+8".to_string())
    } else if i.f1a != 0 {
        Some("G+0x1A".to_string())
    } else if i.ceremony {
        Some("an NPC fight".to_string())
    } else {
        None
    };
    if let Some(reason) = inner {
        return gate_wait(req, i, reason, fx);
    }
    // 5. The socket holder.
    let blocked = match i.holder {
        HolderGate::NullAfterLever => Some("the socket holder is null after the first lever"),
        HolderGate::Unexpected { .. } if i.ever_client => Some("the socket holder is not the one the first join left"),
        _ => None,
    };
    if let Some(why) = blocked {
        fx.push(JoinFx::Block(why));
        fx.push(JoinFx::RequestEnded { serial, why: "joins are blocked in this game process" });
        return JoinPhase::Idle;
    }
    // 6. After a session: the old one fully gone, this game settled at home.
    if i.ever_client {
        if let Err(field) = i.gone {
            return gate_wait(req, i, format!("old session: {field}"), fx);
        }
        if let Some(reason) = i.unsettled {
            return gate_wait(req, i, reason.to_string(), fx);
        }
    }
    req.gate_since = None;
    // 7. The host game's session lobby id.
    if i.id == 0 {
        let since = *req.id_since.get_or_insert(i.now);
        if i.now.saturating_duration_since(since) >= JOIN_ID_SAY && !req.told_id {
            req.told_id = true;
            fx.push(JoinFx::Say(JoinSay::NotOpenYet));
        }
        fx.push(JoinFx::Waiting("the host has published no game session".to_string()));
        return JoinPhase::Wanted(req);
    }
    // 8. The pause after a failed attempt.
    if req.failed_at.is_some_and(|at| i.now.saturating_duration_since(at) < JOIN_RETRY_GAP) {
        fx.push(JoinFx::Waiting("3 s after a failed attempt".to_string()));
        return JoinPhase::Wanted(req);
    }
    fx.push(JoinFx::ClearToJoin { serial });
    req.attempt += 1;
    fx.push(JoinFx::Attempt { id: i.id, attempt: req.attempt });
    JoinPhase::Wanted(req)
}

/// A gate of steps 4 or 6 holds the join: note since when, and say so on screen once after 3 s.
fn gate_wait(mut req: Req, i: &JoinInputs, reason: String, fx: &mut Vec<JoinFx>) -> JoinPhase {
    let since = *req.gate_since.get_or_insert(i.now);
    if i.now.saturating_duration_since(since) >= JOIN_GATE_SAY && !req.told_wait {
        req.told_wait = true;
        fx.push(JoinFx::Say(JoinSay::JoinWaits));
    }
    fx.push(JoinFx::Waiting(reason));
    JoinPhase::Wanted(req)
}

/// After the wrapper call of a [`JoinFx::Attempt`]: lobby TryToJoinSession or Client is a join in flight,
/// anything else a failed attempt.
fn join_after_call(req: Req, id: u64, lobby_after: u32, i: &JoinInputs) -> (JoinPhase, Vec<JoinFx>) {
    if lobby_after == LOBBY_TRY_JOIN || lobby_after == LOBBY_CLIENT {
        return (JoinPhase::Joining(req, id, i.now), Vec::new());
    }
    let mut fx = Vec::new();
    let phase = failed_attempt(req, "the join call was refused", i, &mut fx);
    (phase, fx)
}

/// A failed attempt: a cancelled request ends, the second failure ends the request (and drops the side
/// channel of its generation), the first waits 3 s for the next attempt.
fn failed_attempt(req: Req, why: &'static str, i: &JoinInputs, fx: &mut Vec<JoinFx>) -> JoinPhase {
    fx.push(JoinFx::AttemptFailed { attempt: req.attempt, why });
    if req.cancelled {
        fx.push(JoinFx::RequestEnded { serial: req.serial, why: "cancelled" });
        return JoinPhase::Idle;
    }
    if req.attempt >= JOIN_ATTEMPTS_PER_REQUEST {
        fx.push(JoinFx::RequestEnded { serial: req.serial, why: "two attempts failed" });
        if i.coop_generation == req.generation {
            fx.push(JoinFx::LeaveQuiet);
        }
        fx.push(JoinFx::Say(JoinSay::JoinFailed));
        return JoinPhase::Idle;
    }
    JoinPhase::Wanted(Req { failed_at: Some(i.now), ..req })
}

// --- Rung-3 TRANSPORT-STANDUP driver (ERSC path C, experimental) --------------------------------
//
// The transport leg of the ERSC-faithful connection (docs/COOP-CONNECTION.md > "THE PLAN" +
// docs/FROMNET-LINK-FINDINGS.md). The game's DLNW3D Steam-P2P transport is DORMANT offline
// (scan-vtable.py: 0 SteamServiceImpl/Manager/Connection), so `[container+0x708]` — the SteamConnection
// the driven create needs — is never built. Path C stands the transport up ourselves; because ER's
// transport is the LEGACY `ISteamNetworking006` P2P API (addressed by CSteamID alone, Steam relay does
// NAT), the whole connection needs only the rung-4 peer SteamID64 — no server-brokered `join_data`.
//
// This is the FIRST, lowest-risk increment: resolve `ISteamNetworking006` and construct a
// `SteamServiceImpl@DLNW3D` via its charted base ctor, logging each step. A `scan-vtable.py` run then
// confirms whether a SteamServiceImpl exists offline — i.e. whether we can construct DLNW3D objects at
// all without the game's online flow. The manager + connection + peer-bind + Accept come in later
// increments (synthesized params; the connect itself needs a two-machine peer).
//
// Addresses (from the exe preferred base 0x140000000; docs/SESSION-DRIVE.md > "TRANSPORT CHARTED"):
// iface resolver 0x142644b40 stores the interface at holder 0x143c67320; allocator 0x141ebd430(size,
// align); SteamServiceImpl base ctor 0x14263f660(this)->this installs vtable 0x14327c7f0 (sub-ctor
// 0x142643190). Re-derive after a game update via the RTTI/vtable walk in SESSION-DRIVE.md.

// NB: the raw resolver `0x142644b40` is NO LONGER called directly — doing so with the holder base stored
// the iface over the SteamInternal `pFn` slot and crashed the socketmgr worker (fault #4). We now resolve
// via `SteamInternal_ContextInit` (the IAT import at `0x144c150a4`), the same idempotent path the game uses.
/// Offset of the ISteamNetworking006 interface-context holder `0x143c67320` (resolver stores the
/// interface pointer at `[holder]`).
const ISTEAM_HOLDER_OFFSET: usize = 0x3c67320;
/// Offset of the `SteamServiceImpl@DLNW3D` base ctor `0x14263f660` (`fn(this) -> this`; installs
/// vtable `0x14327c7f0`).
const SVC_BASE_CTOR_OFFSET: usize = 0x263f660;
/// Bytes the factory allocates for a `SteamServiceImpl` before base-ctoring it.
const SVC_SIZE: usize = 0x18;

/// Offset of the DLNR3D/container global heap pointer `0x144849dd8` (lazily created — the heap the
/// container itself is allocated from, so the natural heap for the DLNW3D service/manager).
const HEAP_GLOBAL_OFFSET: usize = 0x4849dd8;
/// Offset of the heap creator `0x141ec9730` (`fn() -> heap`; only called if the global is still null).
const HEAP_CREATE_OFFSET: usize = 0x1ec9730;
/// Offset of the game allocator `0x141ebd430` (`fn(size, align, heap) -> ptr`; tail-calls
/// `[[r8=heap]+0x50]`).
const GAME_ALLOC_OFFSET: usize = 0x1ebd430;
/// Offset of the `SteamConnectionManager@DLNW3D` ctor `0x1426436b0` (`fn(this, heap) -> this`; installs
/// vtable `0x14327d5a0`, allocates sub-buffers off `heap`).
const MANAGER_CTOR_OFFSET: usize = 0x26436b0;
/// Bytes the connect thunk allocates for a `SteamConnectionManager` before ctoring it.
const MANAGER_SIZE: usize = 0x1b8;
/// Offset of the connection-creator `0x142644510` (`fn(manager, params) -> bool`; allocates the manager's
/// ring buffers + a `SteamConnection` array at `[manager+0x78]` (`params.count` slots of 0x140 bytes each,
/// ctored via `0x142647b00`) and registers the P2P callbacks (`0x142647f90`). This is the **full** wire-up
/// a bare standalone ctor skips — without the manager ring buffers, the session's activate faults
/// (INVALID_HANDLE). Called by the connect thunk `0x14263f6d0`.
const CONN_CREATOR_OFFSET: usize = 0x2644510;
/// Offset on the manager of the pointer to its `SteamConnection` array (`slot i = [manager+0x78] + i*0x140`).
const CONN_ARRAY_PTR_OFF: usize = 0x78;
/// Params bytes copied to `[manager+0x40..0x70]`: only `[params]!=0` and `[params+0x18]=count!=0` are
/// guarded; `[params+0x1c]=ring size` (0 → default `0x4b0`). We pass `{ [0]=1, count=1 }`, rest 0.
const CONN_PARAMS_WORDS: usize = 0x30 / 4;
const CONN_PARAMS_COUNT_WORD: usize = 0x18 / 4;

// --- Socket-manager wrapper (the object [container+0x708]'s holder actually holds) ---------------
//
// CHART (2026-07-04 pm): the SocketManagerHolder@DLNR3D at [container+0x708] holds — at holder+0x10 —
// NOT a raw SteamConnection but the game builder's return: a 0x10-byte WRAPPER
// `{ vtable=0x14327bf80, [+8]=socketmgr }` around an `MTInternalThreadSteamSocketManager@DLNW3D`
// (0x150 bytes, vtable 0x14327c238). Host-setup (`0x142042750`) does `wrapper->[+8]socketmgr->vtable[3]`
// (slot +0x18) — so landing a SteamConnection there made it read a connection data field as a vtable
// (garbage 0x100000000 → fault). We build the socket-manager via its CTOR ONLY (`0x14263c0f0`; the ctor
// chain 0x14263e060→0x142640b20 needs no service/heap — only the *init* 0x14263e980 hits the null
// SteamServiceImpl standup, which we skip), then the wrapper via `0x142042660` + overwrite its vtable
// with 0x14327bf80 exactly as the builder does. Re-derive: builder body `0x14263b3f0` (alloc 0x150 →
// ctor 0x14263c0f0 → init [vt+8] → on success alloc 0x10 → 0x142042660(wrap, sm) → [wrap]=0x14327bf80).
/// Socket-manager ctor `0x14263c0f0` (`fn(this)`; installs vtable `0x14327c238`, no service/heap needed).
const SOCKMGR_CTOR_OFFSET: usize = 0x263c0f0;
/// Bytes the builder allocates for the socket-manager.
const SOCKMGR_SIZE: usize = 0x150;
/// Wrapper init `0x142042660` (`fn(this, socketmgr)`; sets `[this+8]=socketmgr`, `[this]=0x1430ef980`).
const WRAPPER_INIT_OFFSET: usize = 0x2042660;
/// Bytes the builder allocates for the 0x10-byte wrapper.
const WRAPPER_SIZE: usize = 0x10;
/// The wrapper's final vtable `0x14327bf80` (the builder overwrites the init's 0x1430ef980 with this).
const WRAPPER_VTABLE_OFFSET: usize = 0x327bf80;
/// Socket-manager init vmethod `0x14263e980` (`fn(this, descriptor) -> bool`; sub-init 0x142640df0 copies
/// descriptor[0..0x60] → this[0x40..0xa0] then stands up the service via 0x14263caf0(owner=descriptor[0])).
const SOCKMGR_INIT_OFFSET: usize = 0x263e980;
/// Native descriptor `local[8]` value `0x1423f6d20` — a non-null the sub-init's 2nd null-check requires.
const SOCKMGR_LOCAL8_OFFSET: usize = 0x23f6d20;

/// One-shot: stand up a DLNW3D `SteamServiceImpl` offline (path C, first increment). Fires once in-world
/// (active main player present, same world gate as the create driver). Gated on
/// `[debug.probes] stand_up_transport`.
pub struct TransportStandupDriver {
    /// Phase 1 done: the transport (service/manager/connection) has been constructed.
    built: bool,
    /// The resolved `ISteamNetworking006` interface pointer (0 until phase 1 resolves it).
    iface: usize,
    /// Phase 2: the peer `AcceptP2PSessionWithUser` was called for (0 = none yet): once per peer, and again
    /// for another peer.
    accepted_for: u64,
    /// Throttle the outbound game-P2P ping (~2s at 60fps) so the log stays legible.
    ping_throttle: FrameThrottle,
    /// Outbound ping sequence number (so a received ping shows which send it answers).
    ping_seq: u32,
    /// Two-machine test peer override (both machines' SteamID64s; `0` = unset). Used when no rung-2
    /// link is present — each machine picks whichever isn't its own. See `p2p_test_peer_a` in config.
    peer_override: [u64; 2],
    /// This machine is the host (rung-3 create role). The host lets the game's own socket-manager worker
    /// thread service inbound P2P (so the joiner's SYN reaches the admit path `0x142644de0`); the joiner
    /// emits a real DLNW3D SYN to the host. Derived from `auto_session` (see [`rung3_role`]).
    is_host: bool,
    /// Skip our own inbound P2P drain so the game's worker thread receives the packets instead (our drain
    /// otherwise steals every channel-0 datagram before the worker sees it). On when host-accept
    /// instrumentation is armed — the worker-drain / host-admit hooks are the signal then, not our RECV log.
    suppress_drain: bool,
    /// Host-side: drive the session-layer add-peer entry `0x142401c30` for the two-machine peer once the
    /// host session is up (`drive_add_peer` config). Off = leave the joiner-member to a natural producer.
    drive_add_peer: bool,
    /// Re-fire throttle for the add-peer drive. NOT a one-shot: an incomplete member (no packets yet) is
    /// dropped by the per-frame pump, so we re-drive on a throttle while the peer is linked — add-peer
    /// dedups (0x1423ffd30) once a member persists, so this is a no-op after the endpoint completes. This
    /// keeps a member in the pending-conn queue for the pump to build the endpoint on once the Deck's real
    /// handshake packets arrive (ERSC capture: the pump 0x142404790 builds member+0x130 during the handshake).
    add_peer_throttle: FrameThrottle,
    /// Log the drive only on the first fire + on result changes (avoid spamming the re-fire throttle).
    add_peer_logged: bool,
    /// Symmetric-peer mode: send the DLNW3D SYN even as host role (both peers send, so both worker threads
    /// receive and both pumps build the other's endpoint). See `symmetric_peer` in config.
    symmetric: bool,
    /// Host-side accept-unmask: skip our own `AcceptP2PSessionWithUser` on the host role so the peer's
    /// first packet raises the game's `P2PSessionRequest` event for its registered callbacks
    /// (`0x142401500/510/520`) instead of being pre-accepted by us. See `host_skip_p2p_accept` in config.
    skip_accept: bool,
    /// Symmetric add-peer: the JOINER also drives add-peer (queuing the host in its Client session) so its
    /// game emits real SYNs too and the handshake can close both ways. See `drive_add_peer_joiner` in config.
    add_peer_joiner: bool,
    /// ★ Option-(a) experiment (2026-07-06): suppress our fabricated 14-byte SYN on channel 30. That SYN is
    /// ignored by the pump (`buf[0]=0x0e`=14 is out of the type-1..8 range) AND its stated purpose (tripping
    /// host-admit `0x142644de0`) is a confirmed red herring — so it does nothing useful and its channel-30
    /// spam may crowd out / desync the game's own connect flow, which owns the built endpoint's real send/recv.
    /// On = stop it and let the game's own endpoints talk. See STATE.md > Next (a). Default off.
    suppress_syn: bool,
    /// ★ Type-5 producer (option b): drive the game's own send `0x142404da0` on the peer member's built
    /// endpoint to complete the handshake (`member+0x152=1`). See `drive_type5` in config.
    drive_type5: bool,
    /// Last endpoint pointer seen at `member+0x130` — the type-5 drive only fires on an endpoint that was
    /// stable across two ticks (skips the pump's mid-build transients that crashed run 13).
    last_type5_ep: usize,
    /// ★ Primary type-5 producer: frame `[5][token][len][ticket]` and hand it to the peer's captured
    /// `FsdpConnection`, which performs the protected transport encoding. See `send_type5`.
    send_type5: bool,
    /// Cached Steam auth ticket (the type-5 blob). `GetAuthSessionTicket` allocates a handle per call, so we
    /// fetch once and retry the send — the ticket only goes valid after Steam's async callback, not on fetch.
    type5_ticket: Option<Vec<u8>>,
    /// Throttle the native type-5 send (~1s) so a run's log stays legible and we don't flood the peer.
    type5_send_throttle: FrameThrottle,
}

impl TransportStandupDriver {
    #[allow(clippy::too_many_arguments)]
    fn new(
        peer_a: u64,
        peer_b: u64,
        is_host: bool,
        suppress_drain: bool,
        drive_add_peer: bool,
        symmetric: bool,
        skip_accept: bool,
        add_peer_joiner: bool,
        suppress_syn: bool,
        drive_type5: bool,
        send_type5: bool,
    ) -> Self {
        Self {
            built: false,
            iface: 0,
            accepted_for: 0,
            ping_throttle: FrameThrottle::every(120),
            ping_seq: 0,
            peer_override: [peer_a, peer_b],
            is_host,
            suppress_drain,
            drive_add_peer,
            add_peer_throttle: FrameThrottle::every(60),
            add_peer_logged: false,
            symmetric,
            skip_accept,
            add_peer_joiner,
            suppress_syn,
            drive_type5,
            last_type5_ep: 0,
            send_type5,
            type5_ticket: None,
            type5_send_throttle: FrameThrottle::every(60),
        }
    }

    /// The peer SteamID64 to drive game-P2P at: the rung-2-linked partner if present, else the config
    /// override that isn't our own SteamID (the autonomous two-machine path — the link needs a menu action).
    fn target_peer(&self) -> Option<u64> {
        if let Some(p) = crate::coop::linked_peer() {
            return Some(p);
        }
        let self_id = crate::steam::self_steam_id();
        self.peer_override
            .into_iter()
            .find(|&id| id != 0 && Some(id) != self_id)
    }
}

/// ISteamNetworking006 flat-vtable slots (the legacy P2P API): `SendP2PPacket` (+0),
/// `IsP2PPacketAvailable` (+8), `ReadP2PPacket` (+0x10), `AcceptP2PSessionWithUser` (+0x18).
const ISTEAM_SEND_SLOT: usize = 0x0;
const ISTEAM_ISAVAIL_SLOT: usize = 0x8;
const ISTEAM_READ_SLOT: usize = 0x10;
const ISTEAM_ACCEPT_SLOT: usize = 0x18;
/// `GetP2PSessionState` (+0x30; after `CloseP2PSessionWithUser` +0x20 and `CloseP2PChannelWithUser` +0x28).
const ISTEAM_STATE_SLOT: usize = 0x30;

/// The game's own Steam P2P link to the partner, as Steam reports it: (peer, linked at, last state, lines logged).
type P2pLinkState = (u64, std::time::Instant, [u8; 4], u32);
static P2P_STATE: Mutex<Option<P2pLinkState>> = Mutex::new(None);

/// Log every change of the game's legacy Steam P2P session with the partner (active, connecting, error, relay),
/// timed from our side-channel link. 2026-12-02 two-PC run: F9 to in the world took ~5 s, and both games sent
/// their first game packet at once and got no answer for ~4.5 s; this tells whether that is Steam setting up the
/// link or the host's game not yet accepting it. Read-only (a query; it opens nothing).
fn log_p2p_state(iface: usize, peer: u64) {
    let Ok(mut guard) = P2P_STATE.lock() else {
        return;
    };
    if guard.as_ref().is_none_or(|g| g.0 != peer) {
        *guard = Some((peer, std::time::Instant::now(), [0xff; 4], 0));
    }
    let Some(entry) = guard.as_mut() else {
        return;
    };
    if entry.3 >= 40 {
        return;
    }
    let mut st = [0u8; 32];
    // SAFETY: `iface` is the resolved ISteamNetworking006; slot +0x30 is
    // `bool GetP2PSessionState(CSteamID, P2PSessionState_t*)` (20-byte struct; the buffer is larger).
    let got = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
        let vtable = (iface as *const usize).read_volatile();
        let f: extern "win64" fn(usize, u64, *mut u8) -> bool =
            std::mem::transmute(((vtable + ISTEAM_STATE_SLOT) as *const usize).read_volatile());
        f(iface, peer, st.as_mut_ptr())
    }))
    .unwrap_or(false);
    let now = if got { [st[0], st[1], st[2], st[3]] } else { [0xfe; 4] };
    if now == entry.2 {
        return;
    }
    entry.2 = now;
    entry.3 += 1;
    let queued = i32::from_le_bytes([st[4], st[5], st[6], st[7]]);
    log::info!(
        "game-p2p link: {} ms after our link — session {} active {} connecting {} error {} relay {} queued {queued} B",
        entry.1.elapsed().as_millis(),
        if got { "known" } else { "none" },
        now[0],
        now[1],
        now[2],
        now[3],
    );
}
/// `k_EP2PSendReliable`.
const P2P_SEND_RELIABLE: u32 = 2;
/// P2P channel for our game-transport probe pings (0; the game's own transport is dormant offline).
const P2P_PROBE_CHANNEL: i32 = 0;
/// The channel the game's socket-manager worker thread actually reads (`ReadP2PPacket(nChannel=
/// [socketmgr+0x50])` in `0x142644b70`). Rig-observed live = **30** (the worker-drain probe logs it). A
/// joiner SYN must land on THIS channel or the host worker never sees it. Re-derive after a game update
/// from the `host-worker-drain` log line (`instrument_host_accept`).
const GAME_WORKER_CHANNEL: i32 = 30;

impl Feature for TransportStandupDriver {
    fn name(&self) -> &'static str {
        "transport-standup-driver"
    }

    fn phase(&self) -> CSTaskGroupIndex {
        // Main thread — the ctors/interface resolve run in the game's own context, like the create driver.
        CSTaskGroupIndex::FrameBegin
    }

    fn on_frame(&mut self, _tick: Tick) {
        if self.built {
            self.drive_p2p();
            return;
        }
        // Same world gate as the create driver: a loaded world with the active main player present,
        // not the title/load-transition (the ctors touch game heap/context).
        if !crate::playstate::current().in_game() {
            return;
        }
        if crate::sdk::with_active_main_player(|_| ()).is_none() {
            return;
        }
        self.built = true;
        let exe_base = match unsafe { GetModuleHandleA(PCSTR::null()) } {
            Ok(h) => h.0 as usize,
            Err(e) => {
                log::error!("session-probe: transport-standup — GetModuleHandle(NULL) failed: {e}");
                return;
            }
        };
        // Captured out of the build closure so phase 2 (drive_p2p) can drive the resolved interface.
        let mut resolved_iface = 0usize;
        // Captured for the SEAM: the built SteamConnection, and the peer we bind onto it (+0x128) so a
        // SocketManagerHolder wrapping it carries a real {iface,peer}. Peer resolved before the closure
        // (config override or rung-2 link) so the borrow-checker stays happy with the non-move closure.
        let mut conn_out = 0usize;
        let peer_for_conn = self.target_peer().unwrap_or(0);
        // SAFETY: each address is exe base + a charted `.text`/`.data` offset (win64 ABI). A Rust panic
        // is caught here; a hard fault inside a game call surfaces via the crashdump SEH handler
        // (catch_unwind can't catch SIGSEGV). Each step logs before/after so a crash localizes to the
        // last line printed. The constructed object is intentionally leaked (process-lifetime probe).
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
            // 1. Resolve ISteamNetworking006 into its holder — the CORRECT way, via SteamInternal_ContextInit.
            // The holder 0x143c67320 is a SteamInternal context-init struct `{ pFn@+0, resolved-iface@+8 }`
            // where pFn = the resolver 0x142644b40. Calling that resolver DIRECTLY with the holder base (what
            // we used to do) stores the iface at [holder+0], OVERWRITING pFn — and the socket-manager's worker
            // thread later calls SteamInternal_ContextInit(holder), reads the corrupted pFn (now the iface),
            // and calls the iface as a function → crash (host-setup fault #4, 2026-07-04 pm). ContextInit is
            // the idempotent API the game itself uses: it invokes pFn(ctx-slot) once (guarded) so the iface
            // lands in the ctx slot without clobbering pFn. Call it through its IAT import [0x144c150a4].
            let holder = exe_base + ISTEAM_HOLDER_OFFSET;
            let before = (holder as *const usize).read_volatile();
            let ctxinit_ptr = ((exe_base + 0x4c150a4) as *const usize).read_unaligned();
            log::info!(
                "session-probe: transport-standup — resolving ISteamNetworking006 via SteamInternal_ContextInit \
                 {ctxinit_ptr:#x} (holder {holder:#x}, before[+0]={before:#x})",
            );
            let ctxinit: extern "win64" fn(usize) -> usize = std::mem::transmute(ctxinit_ptr);
            let ret = ctxinit(holder);
            let h0 = (holder as *const usize).read_volatile();
            let h8 = ((holder + 8) as *const usize).read_volatile();
            // Layout confirmed live: [holder+0]=pFn (stays 0x142644b40), [holder+8]=counter, and pFn stores
            // the iface at pCtx = ret = holder+0x10, so the resolved iface is *[holder+0x10] (= *ret).
            let iface = if ret != 0 { (ret as *const usize).read_volatile() } else { 0 };
            resolved_iface = iface; // hand to phase 2 (drive_p2p) even if a later build step bails
            log::info!(
                "session-probe: transport-standup — ContextInit ret={ret:#x} holder[+0]={h0:#x} (should stay \
                 pFn 0x142644b40) holder[+8]={h8:#x} => ISteamNetworking006 = {iface:#x} ({})",
                if iface == 0 {
                    "NULL — P2P interface unavailable offline!"
                } else {
                    "resolved OK"
                },
            );

            // DIAGNOSTIC (2026-07-04 pm): the socketmgr worker thread crashes calling the Steam import at
            // IAT slot 0x144c150a4 (SteamInternal_ContextInit) → garbage. The resolver above uses the sibling
            // slots 0x144c1509c/0x144c150ac successfully, so read all three to see if 0x144c150a4 alone is
            // unbound/garbage (a delay-load import the game never touches offline). If so, GetProcAddress on
            // steam_api64.dll + patch the slot is the fix. All are fixed .data addresses (no ASLR).
            // These slots are 4-aligned (not 8), so use unaligned reads (x86 qword read is fine; Rust's
            // debug-assert would otherwise panic on the misalignment).
            let iat9c = ((exe_base + 0x4c1509c) as *const usize).read_unaligned();
            let iata4 = ((exe_base + 0x4c150a4) as *const usize).read_unaligned();
            let iatac = ((exe_base + 0x4c150ac) as *const usize).read_unaligned();
            log::info!(
                "session-probe: transport-standup — Steam IAT slots: [0x144c1509c]={iat9c:#x} \
                 [0x144c150a4]={iata4:#x} (SteamInternal_ContextInit — worker crashes here) [0x144c150ac]={iatac:#x}",
            );

            // 2. Construct a SteamServiceImpl@DLNW3D via its base ctor (bypasses the factory's `owner`).
            // The game allocator `0x141ebd430(size, align, heap)` tail-calls `[[r8=heap]+0x50]` — it needs
            // a DLNew heap object in r8 that the factory sources from its `owner` (dormant offline). For
            // this construct-and-scan test we hand the base ctor a leaked, 8-aligned zeroed buffer instead
            // (the service is a process-lifetime probe, never freed). If the sub-ctor `0x142643190` tries
            // to allocate off a heap wired into the object, the next crash localizes that — then we source
            // the game's default heap. `SVC_SIZE`/8 words = the factory's 0x18-byte alloc.
            let buf_vec: &'static mut [usize] = vec![0usize; SVC_SIZE / 8].leak();
            let buf = buf_vec.as_mut_ptr() as usize;
            log::info!("session-probe: transport-standup — service buf (leaked {SVC_SIZE:#x}B) = {buf:#x}");
            let ctor: extern "win64" fn(usize) -> usize =
                std::mem::transmute(exe_base + SVC_BASE_CTOR_OFFSET);
            let svc = ctor(buf);
            let vtable = (svc as *const usize).read_volatile();
            log::info!(
                "session-probe: transport-standup — SteamServiceImpl constructed @ {svc:#x} vtable={vtable:#x} \
                 (SteamServiceImpl vtable static = 0x14327c7f0 + exe rebase; scan-vtable.py to confirm it's live)",
            );

            // 3. The game's DLNR3D heap (the container's own heap, global 0x144849dd8 lazily made by
            // 0x141ec9730). Wire it into [service+8] — the connect thunk sources the heap from there —
            // and use it to allocate the manager. Since the container is live, the heap already exists.
            let heap_global = (exe_base + HEAP_GLOBAL_OFFSET) as *mut usize;
            let mut heap = heap_global.read_volatile();
            if heap == 0 {
                let make_heap: extern "win64" fn() -> usize =
                    std::mem::transmute(exe_base + HEAP_CREATE_OFFSET);
                heap = make_heap();
                heap_global.write_volatile(heap);
                log::info!("session-probe: transport-standup — created DLNR3D heap = {heap:#x}");
            }
            log::info!("session-probe: transport-standup — DLNR3D game heap = {heap:#x}");
            ((svc + 8) as *mut usize).write_volatile(heap);

            // 4. Build the SteamConnectionManager: alloc 0x1b8 off the heap, ctor 0x1426436b0(mgr, heap)
            // (installs vtable 0x14327d5a0, allocates its sub-buffers off the heap). Solo-testable — the
            // manager needs no peer; only the connection's Accept does. scan-vtable confirms it's live.
            let alloc: extern "win64" fn(usize, usize, usize) -> usize =
                std::mem::transmute(exe_base + GAME_ALLOC_OFFSET);
            let mgr_buf = alloc(MANAGER_SIZE, 8, heap);
            log::info!(
                "session-probe: transport-standup — manager buf ({MANAGER_SIZE:#x}B off game heap) = {mgr_buf:#x}"
            );
            if mgr_buf == 0 {
                log::error!("session-probe: transport-standup — manager alloc returned NULL; aborting");
                return;
            }
            let mgr_ctor: extern "win64" fn(usize, usize) -> usize =
                std::mem::transmute(exe_base + MANAGER_CTOR_OFFSET);
            let mgr = mgr_ctor(mgr_buf, heap);
            let mgr_vtable = (mgr as *const usize).read_volatile();
            log::info!(
                "session-probe: transport-standup — SteamConnectionManager constructed @ {mgr:#x} vtable={mgr_vtable:#x} \
                 (static = 0x14327d5a0 + exe rebase; scan-vtable.py 0x14327d5a0 to confirm)",
            );

            // 5. FULLY WIRE the connection via the connection-creator 0x142644510(manager, params) — the
            // method the connect thunk 0x14263f6d0 runs after building the manager. It allocates the
            // manager's ring buffers ([manager+0x88/0xb0/0xd0/0xf8/0x198]) and a SteamConnection array at
            // [manager+0x78] (params.count slots, each 0x140 bytes, ctored via 0x142647b00), then registers
            // the P2P callbacks. The prior increment built a *bare standalone* connection with no ring
            // buffers, so the session's activate faulted (INVALID_HANDLE, crashdump 2026-07-04). params:
            // [0]!=0 and [0x18]=count!=0 are the only guards; count=1, ring size 0 => default 0x4b0.
            let mut params = [0u32; CONN_PARAMS_WORDS];
            params[0] = 1; // [params+0x00] -> [manager+0x40] (nonzero guard)
            params[CONN_PARAMS_COUNT_WORD] = 1; // [params+0x18] -> [manager+0x58] = connection count
            let creator: extern "win64" fn(usize, *const u32) -> bool =
                std::mem::transmute(exe_base + CONN_CREATOR_OFFSET);
            let created = creator(mgr, params.as_ptr());
            log::info!(
                "session-probe: transport-standup — connection-creator 0x142644510(manager, params{{count=1}}) = {created}",
            );
            if !created {
                log::error!(
                    "session-probe: transport-standup — connection-creator returned false; array not built"
                );
                return;
            }
            // First connection slot: [manager+0x78] holds the array base; slot 0 = *(manager+0x78) + 0.
            let array_base = ((mgr + CONN_ARRAY_PTR_OFF) as *const usize).read_volatile();
            if array_base == 0 {
                log::error!(
                    "session-probe: transport-standup — manager connection array [+0x78] null; aborting"
                );
                return;
            }
            let conn = array_base;
            // Bind ONLY the peer SteamID64 at +0x128 (the ctor zero-inits it; the session's connect path
            // keys on it). Do NOT touch +0x8 — on a *creator-built* connection [conn+0x8] is a DLNW3D
            // sub-object carrying a DLLightMutex (the session locks [[conn+8]+8]); the bare-ctor "+0x8 =
            // iface" from FROMNET §1b does NOT apply here, and overwriting it with the raw iface clobbered
            // that lock → INVALID_HANDLE crash (rig 2026-07-04, fn 0x142401fe0 → 0x14263b3c0 → 0x14263c3c0).
            if peer_for_conn != 0 {
                ((conn + CONN_PEER_OFF) as *mut u64).write_volatile(peer_for_conn);
            }
            // NB: we deliberately do NOT run the per-connection Accept setup (0x142643f90) here. It needs a
            // fully game-built connection (the +0x120 iface-holder sub-object our creator-built connection
            // lacks) and crashed at 0x142644025. The force_host_transition lever makes this connection's
            // *activation* unnecessary: it jumps straight to lobby_state=Host, so the session-update task
            // never runs the connection-activation path. The holder at +0x708 only needs to be a valid
            // refcountable object for create's ConnectionRefInfo loop, which it is.
            let conn_vtable = (conn as *const usize).read_volatile();
            let iface_field = ((conn + 0x8) as *const usize).read_volatile();
            let peer_field = ((conn + 0x128) as *const usize).read_volatile();
            log::info!(
                "session-probe: transport-standup — wired SteamConnection @ {conn:#x} (manager array slot 0) \
                 vtable={conn_vtable:#x} [+0x8 iface={iface_field:#x} +0x128 peer={}]",
                crate::privacy::word(peer_field as u64),
            );

            // 6. Build the socket-manager WRAPPER the SocketManagerHolder actually holds (see the
            // SOCKMGR_* chart above). Host-setup dispatches `wrapper->[+8]socketmgr->vtable[3]`, so
            // [holder+0x10] must be this wrapper, NOT the raw connection. Ctor-only socket-manager
            // (no init → no null standup); then the wrapper. Publish the WRAPPER to the seam.
            let sm_buf = alloc(SOCKMGR_SIZE, 8, heap);
            if sm_buf == 0 {
                log::error!(
                    "session-probe: transport-standup — socket-manager alloc returned NULL; aborting wrapper build"
                );
                return;
            }
            let sm_ctor: extern "win64" fn(usize) -> usize =
                std::mem::transmute(exe_base + SOCKMGR_CTOR_OFFSET);
            let socketmgr = sm_ctor(sm_buf);
            let sm_vtable = (socketmgr as *const usize).read_volatile();
            log::info!(
                "session-probe: transport-standup — MTInternalThreadSteamSocketManager ctored @ {socketmgr:#x} \
                 vtable={sm_vtable:#x} (static 0x14327c238 + rebase; ctor-only, no service init)",
            );
            let wrap_buf = alloc(WRAPPER_SIZE, 8, heap);
            if wrap_buf == 0 {
                log::error!("session-probe: transport-standup — wrapper alloc returned NULL; aborting");
                return;
            }
            let wrap_init: extern "win64" fn(usize, usize) -> usize =
                std::mem::transmute(exe_base + WRAPPER_INIT_OFFSET);
            let wrapper = wrap_init(wrap_buf, socketmgr);
            // The builder overwrites the init's transient vtable (0x1430ef980) with the final one.
            ((wrapper) as *mut usize).write_volatile(exe_base + WRAPPER_VTABLE_OFFSET);
            let wrap_vt = (wrapper as *const usize).read_volatile();
            let wrap_inner = ((wrapper + 8) as *const usize).read_volatile();
            log::info!(
                "session-probe: transport-standup — socket-manager WRAPPER built @ {wrapper:#x} \
                 vtable={wrap_vt:#x} (static 0x14327bf80) [+8]socketmgr={wrap_inner:#x} — this is what [holder+0x10] holds",
            );
            // Publish the WRAPPER (not the raw connection) for the seam.
            conn_out = wrapper;
        }));
        self.iface = resolved_iface;
        // Publish the built socket-manager WRAPPER for the seam (`land_socket_holder` wraps it into a
        // SocketManagerHolder at [container+0x708], so [holder+0x10]=wrapper — the object host-setup
        // dispatches on). 0 if a build step bailed before the wrapper.
        if conn_out != 0 {
            STANDUP_CONNECTION.store(conn_out, Ordering::Relaxed);
            log::info!(
                "session-probe: transport-standup — published socket-manager wrapper {conn_out:#x} for the seam \
                 (land_socket_holder wraps it at [container+0x708]; host-setup dispatches wrapper->socketmgr->vtable[3])",
            );
        }
        if self.iface != 0 {
            log::info!(
                "session-probe: transport-standup — phase 2 armed: will drive game ISteamNetworking006 P2P \
                 at the rung-2-linked peer (Accept + reliable ping on channel {P2P_PROBE_CHANNEL}) once linked",
            );
        }
    }
}

impl TransportStandupDriver {
    /// Phase 2: drive the game's own **legacy `ISteamNetworking006`** P2P at the rung-2-resolved peer —
    /// the transport the DLNW3D layer uses (distinct from our rung-2 side-channel, which rides
    /// `ISteamNetworkingMessages`). Answers the open question: does the game's legacy P2P work offline,
    /// peer-to-peer, addressed by SteamID alone? Accepts the peer's session once, sends a reliable ping
    /// on a throttle, and drains any inbound packet — so a two-machine run shows whether pings cross.
    fn drive_p2p(&mut self) {
        if self.iface == 0 {
            return;
        }
        let Some(peer) = self.target_peer() else {
            return; // no linked peer and no usable override yet
        };
        if self.send_type5 {
            TYPE5_PEER_ID.store(peer, Ordering::Relaxed);
        }
        let iface = self.iface;
        log_p2p_state(iface, peer);
        // Accept-unmask: the host role leaves the inbound session un-accepted so the game's own
        // P2PSessionRequest callback dispatch (the registered 0x1423fd5xx callbacks) sees the request.
        let unmask = self.skip_accept && self.is_host;
        if unmask && self.accepted_for != peer {
            self.accepted_for = peer; // never accept on this machine
            log::info!(
                "session-probe: game-p2p — host accept-unmask ON: NOT calling AcceptP2PSessionWithUser; \
                 the peer's first packet should raise P2PSessionRequest for the game's registered \
                 callbacks (watch p2p-evt-*)"
            );
        }
        let do_accept = self.accepted_for != peer;
        // Under unmask the host must be FULLY silent on legacy P2P: run 3 (2026-07-05) showed that
        // skipping Accept alone is defeated by our own outbound pings — SendP2PPacket implicitly opens
        // the P2P session, so the peer's packets flow and P2PSessionRequest is never raised.
        let do_ping = self.ping_throttle.tick() && !unmask;
        let seq = self.ping_seq.wrapping_add(1);
        let suppress_drain = self.suppress_drain;
        let is_host = self.is_host;
        let symmetric = self.symmetric;
        let suppress_syn = self.suppress_syn;
        let mut accepted_ok = false;
        // Build the plaintext type-5 payload on a throttle. The retained native FsdpConnection encodes and
        // sends it after the legacy-P2P maintenance block below.
        let type5_payload = if self.send_type5 && self.type5_send_throttle.tick() {
            self.prepare_type5_payload()
        } else {
            None
        };
        // SAFETY: `iface` is the resolved ISteamNetworking006 pointer; `[iface]` is its flat vtable and
        // each slot below is a documented method with the win64 signature transmuted here. Buffers are
        // stack-local and outlive each call. Firewalled: a Rust panic is caught; a hard fault surfaces
        // via crashdump. Read-only w.r.t. game state (P2P send/recv only).
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
            let vtable = (iface as *const usize).read_volatile();
            let slot = |off: usize| ((vtable + off) as *const usize).read_volatile();
            let accept: extern "win64" fn(usize, u64) -> bool = std::mem::transmute(slot(ISTEAM_ACCEPT_SLOT));
            let send: extern "win64" fn(usize, u64, *const u8, u32, u32, i32) -> bool =
                std::mem::transmute(slot(ISTEAM_SEND_SLOT));
            let is_avail: extern "win64" fn(usize, *mut u32, i32) -> bool =
                std::mem::transmute(slot(ISTEAM_ISAVAIL_SLOT));
            let read: extern "win64" fn(usize, *mut u8, u32, *mut u32, *mut u64, i32) -> bool =
                std::mem::transmute(slot(ISTEAM_READ_SLOT));

            if do_accept {
                let ok = accept(iface, peer);
                accepted_ok = true;
                log::info!(
                    "session-probe: game-p2p — AcceptP2PSessionWithUser(peer {}) = {ok}",
                    unseamless_core::diagnostics::peer_tag(peer),
                );
            }
            // Drain inbound packets on our probe channel (bounded so a flood can't stall the frame).
            // SKIPPED when `suppress_drain` (host-accept instrumentation): our drain otherwise steals
            // every channel-0 datagram before the game's own socket-manager worker thread can read it, so
            // the joiner's SYN never reaches the admit path. With it suppressed, the worker-drain
            // (0x142644b70) + host-admit (0x142644de0) hooks are the signal instead of our RECV log.
            if !suppress_drain {
                let mut buf = [0u8; 256];
                let mut size: u32 = 0;
                for _ in 0..16 {
                    if !is_avail(iface, &mut size, P2P_PROBE_CHANNEL) {
                        break;
                    }
                    let mut remote: u64 = 0;
                    let mut got: u32 = 0;
                    if read(iface, buf.as_mut_ptr(), buf.len() as u32, &mut got, &mut remote, P2P_PROBE_CHANNEL) {
                        let n = (got as usize).min(buf.len());
                        log::info!(
                            "session-probe: game-p2p — RECV {n}B from peer {}: {:?} <<< GAME LEGACY P2P WORKS OFFLINE",
                            unseamless_core::diagnostics::peer_tag(remote),
                            String::from_utf8_lossy(&buf[..n]),
                        );
                    }
                }
            }
            // Joiner one-shot: send a real 14-byte DLNW3D SYN to the host so the host's admit path
            // (0x142644de0 gate 0x1426467e0) can admit us — it accepts ONLY a 14-byte packet whose header
            // encodes control length 14: byte[0]=0x0e (len low), byte[1] has bit 0x40 set with low-3-bits=0
            // (len high). The remaining 12 bytes are the connection-request payload (host doesn't gate on
            // them at admit; a full handshake would). Charted 2026-07-04, docs/SESSION-DRIVE.md >
            // "HOST-SIDE ADMIT/ROSTER". One-shot: we're probing whether the admit path fires at all offline.
            // Repeat on the ping throttle (a real connect retries its SYN until the peer answers), not
            // one-shot: the first reaches the host's admit path 0x142644de0; if the host creates a
            // connection, later ones match it and feed it (0x142647d60) instead. Send on channel 30 (the
            // channel the host worker drains), never our probe channel 0.
            // In symmetric-peer mode BOTH peers send the SYN (each worker receives, each pump builds the
            // other's endpoint); otherwise only the non-host (joiner) sends.
            if (!is_host || symmetric) && do_ping && !suppress_syn {
                let mut syn = [0u8; 14];
                syn[0] = 0x0e;
                syn[1] = 0x40;
                let ok = send(iface, peer, syn.as_ptr(), syn.len() as u32, P2P_SEND_RELIABLE, GAME_WORKER_CHANNEL);
                log::info!(
                    "session-probe: game-p2p — sent real 14B DLNW3D SYN [0x0e,0x40,..] to peer {} on channel {GAME_WORKER_CHANNEL} = {ok} \
                     (trips the peer's host-admit 0x142644de0 + feeds its pump — the channel the worker drains)",
                    unseamless_core::diagnostics::peer_tag(peer),
                );
            } else if (!is_host || symmetric) && do_ping && suppress_syn {
                log::debug!(
                    "session-probe: game-p2p — SYN SUPPRESSED (suppress_syn) — letting the game's own endpoint \
                     connect flow drive channel {GAME_WORKER_CHANNEL} (option-a experiment)"
                );
            }
            // Throttled outbound reliable ping.
            if do_ping {
                let payload = format!("USC-GAMEP2P#{seq}");
                let ok = send(
                    iface,
                    peer,
                    payload.as_ptr(),
                    payload.len() as u32,
                    P2P_SEND_RELIABLE,
                    P2P_PROBE_CHANNEL,
                );
                log::info!(
                    "session-probe: game-p2p — SendP2PPacket #{seq} to peer {} = {ok}",
                    unseamless_core::diagnostics::peer_tag(peer),
                );
            }
        }));
        if let Some(payload) = type5_payload {
            let mut slot = PENDING_NATIVE_TYPE5_PAYLOAD
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *slot = Some(payload);
        }
        if accepted_ok {
            self.accepted_for = peer;
        }
        if do_ping {
            self.ping_seq = seq;
        }
        // Host-side joiner-member drive: keep a member in the pending-conn queue for the peer while it's
        // linked, so the game's per-frame pump can build the member's endpoint (member+0x130) once the
        // Deck's real handshake packets arrive (ERSC capture: the endpoint is built by the pump during the
        // handshake, not by a separate driver). Re-fired on a throttle (an incomplete member with no packets
        // yet is dropped by the pump); add-peer dedups once a member persists, so it no-ops after completion.
        // Host always (drive_add_peer); joiner too when add_peer_joiner (symmetric — so both games emit
        // real SYNs and the handshake closes both ways). try_drive_add_peer picks the right session +
        // lobby-state gate per role.
        let drive = (self.is_host && self.drive_add_peer) || (!self.is_host && self.add_peer_joiner);
        if drive && self.add_peer_throttle.tick() {
            self.try_drive_add_peer(peer);
        }
        // ★ Type-5 producer (option b): once the peer member's endpoint is built, drive the game's own type-5
        // send on its LIVE +0x130 so the game frames + SendP2PPackets a real auth-ticket message. The peer's
        // pump validates it → member+0x152=1 → type-1 roster event → players=2. Throttled retry (the auth ticket only goes
        // valid after Steam's GetAuthSessionTicketResponse_t callback, ~ms; the endpoint also cycles
        // build/drop, so re-read +0x130 each tick and skip when 0). The latch hook publishes the peer member.
        if self.drive_type5 {
            TYPE5_PEER_ID.store(peer, Ordering::Relaxed);
            self.try_drive_type5();
        }
    }

    /// Build the plaintext type-5 payload: `[5][8B token=0][4B ticket_len][ticket]`. The Steam auth
    /// ticket is the only validated field (the token is stored unvalidated by the peer, so we send zeros); it's
    /// fetched once and cached — `GetAuthSessionTicket` allocates a fresh handle per call, and re-fetching would
    /// leak handles and reset the ~ms validity clock. Returns `None` until Steam yields a ticket (retried each
    /// throttle tick until it does), or if the type-5 length gate rejects it.
    fn prepare_type5_payload(&mut self) -> Option<Vec<u8>> {
        if self.type5_ticket.is_none() {
            self.type5_ticket = crate::steam::get_auth_session_ticket();
            if let Some(t) = self.type5_ticket.as_ref() {
                log::info!(
                    "session-probe: type5-native — fetched Steam auth ticket ({}B), caching for the type-5 send \
                     (retried on a throttle until it validates on the peer)",
                    t.len(),
                );
            }
        }
        let ticket = self.type5_ticket.as_ref()?;
        // Token = 0: the peer's validator (`0x142406e90`) stores it at conn+0x148 unvalidated, so any 8 bytes pass.
        unseamless_core::dlnw3d::frame_type5(0, ticket)
    }

    /// Drive the game's own type-5 send `0x142404da0(endpoint)` on the latched peer member's live endpoint
    /// (`member+0x130`). No-op until the endpoint-set hook has latched the peer member AND the pump has built
    /// a live endpoint (member+0x130 != 0). Firewalled; a hard fault surfaces via crashdump. Reuses the
    /// add-peer throttle cadence so we don't spam the send (each call re-fetches a fresh auth ticket).
    fn try_drive_type5(&mut self) {
        let member = TYPE5_PEER_MEMBER.load(Ordering::Relaxed);
        let send_fn = TYPE5_SEND_FN.load(Ordering::Relaxed);
        if member == 0 || send_fn == 0 || !self.add_peer_throttle.tick() {
            return;
        }
        let want_vtable = (send_fn - TYPE5_SEND_OFFSET) + ENDPOINT_VTABLE_RVA;
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
            // SAFETY: `member` is the latched, still-allocated pool slot; `member+0x130` is its live endpoint
            // (0 between the pump's build/drop cycles). Before dispatching we GUARD that the endpoint is a
            // fully-constructed `MTInternalThreadSteamConnection`: its vtable `[ep]` must equal the known
            // endpoint vtable, and its token source `[ep+0x60]` must be non-null (run-13 crash was `call
            // [garbage_vtable+0x70]` on a half-built endpoint). We also require it STABLE across two ticks
            // (same `ep` as last tick) to skip mid-build transients. Only then is `0x142404da0(rcx=endpoint)`
            // (the game's own charted single-arg send) safe to drive.
            let ep = ((member + 0x130) as *const usize).read_volatile();
            if ep == 0 {
                return; // endpoint dropped between rebuilds — wait for the pump to rebuild it
            }
            // Stability: only drive an endpoint we saw last tick (filters a freshly-allocated, not-yet-wired one).
            let stable = ep == self.last_type5_ep;
            self.last_type5_ep = ep;
            if !stable {
                return;
            }
            let vtable = (ep as *const usize).read_volatile();
            let token_src = ((ep + 0x60) as *const usize).read_volatile();
            let send_ready = vtable == want_vtable && token_src != 0;
            // ★ OBSERVE-ONLY (run 13/14 crashed at the send's slot-14 call `[[ep]+0x70]` with a DETERMINISTIC
            // fault target `0x119930522` across two ASLR'd launches — so it's a fixed dispatch value, not heap
            // garbage). Before calling the game's send cold again, LOG exactly what we'd dispatch on (ep, its
            // vtable vs the expected endpoint vtable, the token source, slot-14) so the log tells us whether
            // our `ep` is the real `MTInternalThreadSteamConnection` or something else. The actual `send(ep)`
            // stays commented until we understand the crash (likely the send needs its game call context /
            // worker-thread affinity — see STATE.md > Next). Re-enable the call when the caller is charted.
            let slot14 = (vtable as *const usize).read_volatile().wrapping_add(0); // [ep]; slot-14 read below
            let slot14_fn = if vtable != 0 { ((vtable + 0x70) as *const usize).read_volatile() } else { 0 };
            let _ = slot14;
            let n = TYPE5_DRIVE_LOGS.fetch_add(1, Ordering::Relaxed);
            if n < 12 {
                log::info!(
                    "session-probe: type5-OBSERVE #{n} — endpoint {ep:#x} member {member:#x} send_ready={send_ready} \
                     [ep](vtable)={vtable:#x} want {want_vtable:#x} [vtable+0x70](slot14)={slot14_fn:#x} [ep+0x60](token_src)={token_src:#x} \
                     — NOT calling 0x142404da0 (observe-only until the send's crash is understood)",
                );
            }
            // let send: extern "win64" fn(usize) = std::mem::transmute(send_fn);
            // send(ep);   // ← re-enable once the send's required call context is charted (STATE.md > Next)
            let _ = send_fn;
        }));
    }

    /// Drive the session-layer add-peer entry `0x142401c30(session, &peerSteamID, &selfSteamID, flag)` for the
    /// two-machine peer. Host queues the joiner in its Host session; with `add_peer_joiner` the joiner queues
    /// the host in its Client session (symmetric — so both games emit real SYNs). This pops an empty member
    /// from the session's pool, sets `member+0x80` =
    /// the peer SteamID64, initialises it, and enqueues it on the session's pending-conn queue — the exact
    /// thing the game's own event-drain does for a natural join, which never fires for our driven Deck. The
    /// game's running per-frame session update then pumps the new member's handshake. Logs the member
    /// pool + pending-conn queue before and after so a new populated slot is visible. Firewalled; a hard fault
    /// surfaces via crashdump (we're calling a game function on the main thread with a live session).
    fn try_drive_add_peer(&mut self, peer: u64) {
        let add_peer = ADD_PEER_FN.load(Ordering::Relaxed);
        // Host: LIVE_SESSION (captured at the establish add-member hook). Joiner: the establish hook
        // never fires (no establish handler on the client), so use the poll-captured STALLB_SESSION.
        let session = if self.is_host {
            LIVE_SESSION.load(Ordering::Relaxed)
        } else {
            STALLB_SESSION.load(Ordering::Relaxed)
        };
        if session == 0 || add_peer == 0 || peer == 0 {
            return; // session not built yet, or no peer — try again next frame
        }
        // Only drive once the session is stably in its role state (host = Host, joiner = Client). Firing
        // during TryToCreate/TryToJoin disrupts the transition (rig-observed 2026-07-05: an add-peer
        // mid-create tore the session down ~30s later). Wait for the settled role.
        let want = if self.is_host { LobbyState::Host } else { LobbyState::Client };
        let lobby = crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state);
        if lobby != Some(want) {
            return; // not settled in-role yet — try again next frame (still latched until it fires)
        }
        let self_id = crate::steam::self_steam_id().unwrap_or(0);
        if self_id == 0 {
            return;
        }
        // If the peer is already a member (its endpoint completed and it persists), don't churn: scan the
        // session's member registry for a +0x80 == peer. Cheap 6-slot walk. (add-peer also dedups internally,
        // but skipping the call entirely avoids re-popping/re-dropping the pool while the handshake is mid-flight.)
        let log_this = !self.add_peer_logged;
        self.add_peer_logged = true;
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
            // Read the member pool head (+0x538) and the pending-conn queue (+0x4f0/+0x4f8) so the before/after
            // shows a slot consumed + a conn enqueued. All in-bounds session fields.
            let rq = |a: usize| (a as *const usize).read_volatile();
            let (pool_before, pend_b0, pend_b1) =
                (rq(session + 0x538), rq(session + 0x4f0), rq(session + 0x4f8));
            // peerInfo = &{peer SteamID64}; key = &{self SteamID64}. 0x142401c30 reads [peerInfo] as the
            // member identity (→ member+0x80) and [key] for the is-self compare (peer != self ⇒ remote).
            // Both are single-qword structs on our stack; the callee only reads [+0]. The final flag must
            // remain zero: `0x142401c30` copies it to `member+0x151`, and completion phase `0x142404ef0`
            // skips the type-1 session/roster event when that byte is nonzero. Re-derived after the first
            // successful BeginAuthSession left the roster at one player despite `member+0x152 == 1`.
            let peer_info: u64 = peer;
            let key: u64 = self_id;
            let add: extern "win64" fn(usize, *const u64, *const u64, u8) -> u8 =
                std::mem::transmute(add_peer);
            let ret = add(session, &peer_info, &key, 0);
            let (pend_a0, pend_a1) = (rq(session + 0x4f0), rq(session + 0x4f8));
            // Log the first fire, plus any time the pending queue grew (a fresh member was actually enqueued
            // this call — vs a dedup no-op once the member persists). Keeps the re-fire throttle quiet.
            if log_this || pend_a1 != pend_b1 {
                log::info!(
                    "session-probe: drive-add-peer — 0x142401c30(peer={}, self={}) returned {ret} \
                     [pool_head {pool_before:#x} pending_queue {pend_b0:#x}..{pend_b1:#x} → {pend_a0:#x}..{pend_a1:#x}] \
                     (queue grew ⇒ member enqueued for the peer; the per-frame pump builds its endpoint once the peer's packets arrive)",
                    unseamless_core::diagnostics::peer_tag(peer),
                    unseamless_core::diagnostics::peer_tag(self_id),
                );
            }
        }));
    }
}

/// The session probe's gated frame features, for [`crate::app::build_features`] to `extend` with —
/// mirroring [`crate::diag::probe_features`] so every `[debug.probes]`-gated feature is appended the
/// same way (one assembly style, gating kept inside this module). The FSM-transition logger when
/// `session_probe` is on; the experimental [`SessionCreateDriver`] when `drive_create` is on; the
/// [`TransportStandupDriver`] (path C) when `stand_up_transport` is on.
pub fn probe_features(config: &Config) -> Vec<Box<dyn Feature>> {
    let mut features: Vec<Box<dyn Feature>> = Vec::new();
    let (do_create, do_join) = rung3_role(config);
    if config.debug.probes.stand_up_transport {
        features.push(Box::new(TransportStandupDriver::new(
            config.debug.probes.p2p_test_peer_a,
            config.debug.probes.p2p_test_peer_b,
            do_create, // host role = the create driver's machine
            config.debug.probes.instrument_host_accept,
            config.debug.probes.drive_add_peer,
            config.debug.probes.symmetric_peer,
            config.debug.probes.host_skip_p2p_accept,
            config.debug.probes.drive_add_peer_joiner,
            config.debug.probes.suppress_syn,
            config.debug.probes.drive_type5,
            config.debug.probes.send_type5,
        )));
    }
    if config.debug.probes.session_probe {
        features.push(Box::new(SessionFsmProbe::new()));
    }
    if do_create {
        HAS_CREATE_DRIVER.store(true, Ordering::Relaxed);
        features.push(Box::new(SessionCreateDriver::new(
            config.debug.probes.force_netsession_ready,
            config.debug.probes.drive_fire_solo,
            config.debug.probes.force_host_transition,
        )));
    }
    if do_join {
        HAS_JOIN_DRIVER.store(true, Ordering::Relaxed);
        features.push(Box::new(SessionJoinDriver::new(
            config.debug.probes.drive_fire_solo,
            config.debug.probes.p2p_test_peer_a,
            config.debug.probes.p2p_test_peer_b,
            config.debug.probes.join_set_established_bit,
            config.debug.probes.join_attempts,
            config.debug.probes.join_write_identity,
            config.debug.probes.join_set_online_bit,
        )));
    }
    features
}

#[cfg(test)]
mod tests {
    use super::*;

    fn role(toml: &str) -> (bool, bool) {
        rung3_role(&Config::from_toml_str(toml).unwrap().0)
    }

    #[test]
    fn a_lobby_id_is_told_apart_from_a_player_id() {
        // Lobby: universe 1, account type 8 (chat), the lobby instance flag.
        assert!(is_lobby_steam_id(0x0186_0000_0000_1234));
        // An individual account (type 1) is not a lobby: that is what the old join data was.
        assert!(!is_lobby_steam_id(0x0110_0001_0000_1234));
        assert!(!is_lobby_steam_id(0));
        assert!(!is_lobby_steam_id(0x0286_0000_0000_1234)); // another universe
    }

    #[test]
    fn an_identity_is_printed_as_its_tag_or_as_none() {
        assert_eq!(identity_text(0), "0 (none)");
        let id = 0x0110_0001_0123_4567u64;
        let text = identity_text(id);
        assert_eq!(text, unseamless_core::diagnostics::peer_tag(id));
        assert!(!text.contains(&format!("{id:x}")) && !text.contains(&id.to_string()), "raw identity printed: {text}");
    }

    #[test]
    fn auto_session_alone_arms_no_experimental_driver() {
        assert_eq!(role("[debug]\nauto_session = \"host\"\n"), (false, false));
        assert_eq!(role("[debug]\nauto_session = \"join\"\n"), (false, false));
        assert_eq!(role(""), (false, false));
    }

    #[test]
    fn a_requested_driver_takes_its_role_from_auto_session() {
        let seed = "[debug.probes]\ndrive_create = true\ndrive_join = true\n";
        assert_eq!(role(&format!("[debug]\nauto_session = \"host\"\n{seed}")), (true, false));
        assert_eq!(role(&format!("[debug]\nauto_session = \"join\"\n{seed}")), (false, true));
        assert_eq!(role("[debug.probes]\ndrive_create = true\n"), (true, false));
        assert_eq!(role("[debug.probes]\nsymmetric_peer = true\n"), (true, false));
    }

    #[test]
    fn the_vmethod_target_is_read_from_the_session() {
        use std::collections::HashMap;
        let (session, container, vtable, target) = (0x10_0000usize, 0x20_0000usize, 0x30_0000usize, 0x40_0000usize);
        let full: HashMap<usize, usize> = [(session + 0x58, container), (container, vtable), (vtable + 8, target)].into();
        let read = |m: &HashMap<usize, usize>, a: usize| m.get(&a).copied().unwrap_or(0);
        assert_eq!(vmethod_target(&|a| read(&full, a), session), Some((vtable, target)));
        // A null session, container or vtable: nothing is read past it.
        assert_eq!(vmethod_target(&|_| panic!("a null session is not read"), 0), None);
        let no_container: HashMap<usize, usize> = [(container, vtable), (vtable + 8, target)].into();
        assert_eq!(vmethod_target(&|a| read(&no_container, a), session), None);
        let no_vtable: HashMap<usize, usize> = [(session + 0x58, container), (vtable + 8, target)].into();
        assert_eq!(vmethod_target(&|a| read(&no_vtable, a), session), None);
        // A small value is not a pointer either.
        let small: HashMap<usize, usize> = [(session + 0x58, 0xFFFF)].into();
        assert_eq!(vmethod_target(&|a| read(&small, a), session), None);
    }

    #[test]
    fn the_gate4_guard_holds_the_charted_branch_and_call() {
        // The stolen window ends 18 bytes after the hook site; its two rel32 values are recomputed from the
        // addresses they were charted to reach (the helper's fail exit, the function called on the pass path).
        const SITE: i64 = 0x1_423f_ef7c;
        let branch = (0x1_423f_f17b - (SITE + 8)) as i32;
        let call = (0x1_41ed_90e0 - (SITE + 18)) as i32;
        assert_eq!(GATE4_VMETHOD_PROLOGUE[4..8], branch.to_le_bytes());
        assert_eq!(GATE4_VMETHOD_PROLOGUE[14..18], call.to_le_bytes());
        assert_eq!(GATE4_VMETHOD_OFFSET as i64, SITE - 0x1_4000_0000);
    }

    // ---- 2026-12-04: repeatable sessions ----

    #[test]
    fn the_lobby_numbers_are_the_sdks() {
        assert_eq!(LobbyState::None as u32, LOBBY_NONE);
        assert_eq!(LobbyState::TryToCreateSession as u32, LOBBY_TRY_CREATE);
        assert_eq!(LobbyState::FailedToCreateSession as u32, LOBBY_FAILED_CREATE);
        assert_eq!(LobbyState::Host as u32, LOBBY_HOST);
        assert_eq!(LobbyState::TryToJoinSession as u32, LOBBY_TRY_JOIN);
        // (The SDK's own spelling of this variant.)
        assert_eq!(LobbyState::FailedToJoinSesion as u32, LOBBY_FAILED_JOIN);
        assert_eq!(LobbyState::Client as u32, LOBBY_CLIENT);
        assert_eq!(LobbyState::OnLeaveSession as u32, LOBBY_ON_LEAVE);
    }

    /// A manager with no session at all.
    fn gone_snapshot() -> SessionSnapshot {
        SessionSnapshot { countdown: -1.0, ..Default::default() }
    }

    #[test]
    fn session_gone_names_the_first_field_still_set() {
        let gone = gone_snapshot();
        assert_eq!(session_gone(&gone), Ok(()));
        let cases = [
            ("lobby", SessionSnapshot { lobby: LOBBY_HOST, ..gone }),
            ("protocol", SessionSnapshot { protocol: 6, ..gone }),
            ("G+8", SessionSnapshot { handle: 1, ..gone }),
            ("create request", SessionSnapshot { create_req: 1, ..gone }),
            ("join request", SessionSnapshot { join_req: 1, ..gone }),
            ("leave request", SessionSnapshot { leave_req: 1, ..gone }),
            ("deferred leave", SessionSnapshot { f20: 1, ..gone }),
            ("players", SessionSnapshot { players: 1, ..gone }),
            ("registry count", SessionSnapshot { count: 1, ..gone }),
        ];
        for (name, s) in cases {
            assert_eq!(session_gone(&s), Err(name));
        }
        // With several set, the first in that order is named.
        assert_eq!(session_gone(&SessionSnapshot { protocol: 6, players: 1, count: 1, ..gone }), Err("protocol"));
        assert_eq!(session_gone(&SessionSnapshot { leave_req: 2, f20: 1, count: 1, ..gone }), Err("leave request"));
        // Leaving, or a failed attempt left in place: never "gone".
        for lobby in [LOBBY_ON_LEAVE, LOBBY_FAILED_CREATE, LOBBY_FAILED_JOIN] {
            assert_eq!(session_gone(&SessionSnapshot { lobby, ..gone }), Err("lobby"));
        }
        // The holder and the other bytes are not part of it (the holder outlives a session).
        assert_eq!(session_gone(&SessionSnapshot { holder: 0x20_0000, holder_refs: 1, f1c: 1, f21: 1, ..gone }), Ok(()));
    }

    #[test]
    fn container_state_needs_holder_vtable_count_and_bit() {
        use ContainerState::*;
        let good = SessionSnapshot { holder: 0x20_0000, holder_vt_ok: true, holder_refs: 1, status: 0x4, ..gone_snapshot() };
        assert_eq!(container_state(&good), Established);
        assert_eq!(container_state(&SessionSnapshot { holder_refs: 2, status: 0xC, ..good }), Established);
        assert_eq!(container_state(&gone_snapshot()), NotBuilt);
        // The established bit alone is not a holder.
        assert_eq!(container_state(&SessionSnapshot { status: 0x4, ..gone_snapshot() }), NotBuilt);
        assert_eq!(container_state(&SessionSnapshot { holder_vt_ok: false, ..good }), Broken);
        assert_eq!(container_state(&SessionSnapshot { holder_refs: 0, ..good }), Broken);
        assert_eq!(container_state(&SessionSnapshot { status: 0x8, ..good }), Broken);
        assert_eq!(container_state(&SessionSnapshot { holder: 0x100, ..good }), Broken);
    }

    fn create_inputs(frame: u64) -> CreateInputs {
        CreateInputs {
            frame,
            reopened: false,
            lobby: Some(LOBBY_NONE),
            in_game: true,
            active_player: true,
            create_ok: true,
            world_closed: false,
            fire_solo: true,
            linked: false,
            gone: Some(Ok(())),
            quiet: None,
            container: Some(ContainerState::Established),
            left_by_mod: false,
        }
    }

    #[test]
    fn create_phase_table() {
        use CreatePhase::*;
        // The first fire ignores the re-fire gates: an old session's leftovers, a boss fight, no container.
        let hostile = |frame| CreateInputs {
            gone: Some(Err("registry count")),
            quiet: Some("a boss fight"),
            container: Some(ContainerState::NotBuilt),
            ..create_inputs(frame)
        };
        let (c, what) = create_step(CreateCore::default(), &hostile(100));
        assert_eq!(what, CreateDo::Armed);
        let (c, what) = create_step(c, &hostile(189));
        assert_eq!(what, CreateDo::Nothing);
        let (c, what) = create_step(c, &hostile(190));
        assert_eq!((what, c.fires, c.phase), (CreateDo::Fire, 1, Idle));
        // It waits for the side channel when it is not a solo start, and starts its settle over when the link drops.
        let pair = |frame, linked| CreateInputs { fire_solo: false, linked, ..create_inputs(frame) };
        let (p, what) = create_step(CreateCore::default(), &pair(10, false));
        assert_eq!((what, p.linked_since), (CreateDo::Nothing, None));
        let (p, what) = create_step(p, &pair(11, true));
        assert_eq!((what, p.linked_since), (CreateDo::Armed, Some(11)));
        let (p, _) = create_step(p, &pair(50, false));
        assert_eq!(p.linked_since, None);
        // A closed world never fires, and neither does a wrapper that does not read as expected.
        let settled = CreateCore { linked_since: Some(0), ..Default::default() };
        let (closed, what) = create_step(settled, &CreateInputs { world_closed: true, ..create_inputs(500) });
        assert_eq!((what, closed.linked_since, closed.fires), (CreateDo::Nothing, None, 0));
        let (bad, what) = create_step(settled, &CreateInputs { create_ok: false, ..create_inputs(500) });
        assert_eq!((what, bad.phase), (CreateDo::Nothing, Stopped(STOP_WRAPPER)));
        // A lobby state other than None at the first call: skipped, for good (as before).
        let (skipped, what) = create_step(settled, &CreateInputs { lobby: Some(LOBBY_HOST), ..create_inputs(500) });
        assert_eq!((what, skipped.phase, skipped.fires), (CreateDo::Skipped, Stopped(STOP_SKIPPED), 0));
        // The session it found is still published while it is Host (every 60th frame), and nothing else is done.
        let (skipped, what) = create_step(skipped, &CreateInputs { lobby: Some(LOBBY_HOST), ..create_inputs(540) });
        assert_eq!((what, skipped.phase), (CreateDo::Publish { host_frames: 0 }, Stopped(STOP_SKIPPED)));
        let (skipped, what) = create_step(skipped, &CreateInputs { lobby: Some(LOBBY_HOST), ..create_inputs(541) });
        assert_eq!((what, skipped.phase), (CreateDo::Nothing, Stopped(STOP_SKIPPED)));
        for lobby in [LOBBY_NONE, LOBBY_TRY_CREATE, LOBBY_ON_LEAVE] {
            let (s, what) = create_step(skipped, &CreateInputs { lobby: Some(lobby), ..create_inputs(600) });
            assert_eq!((what, s.phase), (CreateDo::Nothing, Stopped(STOP_SKIPPED)));
        }
        // Another stop publishes nothing.
        let (bad, what) = create_step(bad, &CreateInputs { lobby: Some(LOBBY_HOST), ..create_inputs(540) });
        assert_eq!((what, bad.phase), (CreateDo::Nothing, Stopped(STOP_WRAPPER)));

        // The call returned true: Up. TryToCreateSession waits; Host stays and publishes on every 60th frame.
        let up = create_after_fire(c, 190, true, true);
        assert_eq!((up.phase, up.fails), (Up { host_frames: 0 }, 0));
        let (up, what) = create_step(up, &CreateInputs { lobby: Some(LOBBY_TRY_CREATE), ..create_inputs(200) });
        assert_eq!((what, up.phase), (CreateDo::Nothing, Up { host_frames: 0 }));
        let (up, what) = create_step(up, &CreateInputs { lobby: Some(LOBBY_HOST), ..create_inputs(240) });
        assert_eq!((what, up.phase), (CreateDo::Publish { host_frames: 1 }, Up { host_frames: 1 }));
        let (up, what) = create_step(up, &CreateInputs { lobby: Some(LOBBY_HOST), ..create_inputs(241) });
        assert_eq!((what, up.phase), (CreateDo::Nothing, Up { host_frames: 2 }));
        // Up and lobby 7: the session ended (here by the mod's own leave), the drain begins.
        let (drain, what) =
            create_step(up, &CreateInputs { lobby: Some(LOBBY_ON_LEAVE), left_by_mod: true, ..create_inputs(1000) });
        assert_eq!((what, drain.phase, drain.self_ended), (CreateDo::SessionEnded { by_mod: true }, Draining { since: 1000, warned: false }, 0));
        // Draining with a registry count of 1 stays, warns once after 600 frames and stops at 1800.
        let busy = |frame| CreateInputs { gone: Some(Err("registry count")), ..create_inputs(frame) };
        let (d, what) = create_step(drain, &busy(1001));
        assert_eq!((what, d.phase), (CreateDo::Nothing, drain.phase));
        let (d, what) = create_step(d, &busy(1600));
        assert_eq!((what, d.phase), (CreateDo::StillWaiting("registry count"), Draining { since: 1000, warned: true }));
        let (d, what) = create_step(d, &busy(1601));
        assert_eq!(what, CreateDo::Nothing);
        let (never, what) = create_step(d, &busy(2800));
        assert_eq!((what, never.phase), (CreateDo::Nothing, Stopped(STOP_NEVER_GONE)));
        // (Opening the world again does not undo that stop.)
        let (never, _) = create_step(never, &CreateInputs { reopened: true, ..busy(2801) });
        assert_eq!(never.phase, Stopped(STOP_NEVER_GONE));
        // A drain with no snapshot never fires either.
        let (blind, what) = create_step(drain, &CreateInputs { gone: None, ..create_inputs(1001) });
        assert_eq!((what, blind.phase), (CreateDo::Nothing, drain.phase));
        // Gone: back to Idle.
        let (idle, what) = create_step(drain, &create_inputs(1010));
        assert_eq!((what, idle.phase, idle.fires), (CreateDo::Gone { frames: 10 }, Idle, 1));

        // A later create needs every gate for 90 frames in a row; an ineligible frame names its reason and
        // starts the settle over.
        let (idle, what) = create_step(idle, &create_inputs(1011));
        assert_eq!((what, idle.settle_from), (CreateDo::Armed, Some(1011)));
        let (idle, what) = create_step(idle, &CreateInputs { quiet: Some("a boss fight"), ..create_inputs(1050) });
        assert_eq!((what, idle.settle_from), (CreateDo::Wait("a boss fight".into()), None));
        let (idle, what) = create_step(idle, &CreateInputs { gone: Some(Err("players")), ..create_inputs(1051) });
        assert_eq!(what, CreateDo::Wait("old session: players".into()));
        let (idle, what) = create_step(idle, &CreateInputs { world_closed: true, ..create_inputs(1052) });
        assert_eq!(what, CreateDo::Wait("the world is closed".into()));
        let (idle, what) = create_step(idle, &CreateInputs { fire_solo: false, linked: false, ..create_inputs(1053) });
        assert_eq!(what, CreateDo::Wait("the side channel is not linked".into()));
        let (idle, what) = create_step(idle, &create_inputs(1060));
        assert_eq!(what, CreateDo::Armed);
        let (idle, what) = create_step(idle, &create_inputs(1149));
        assert_eq!(what, CreateDo::Nothing);
        let (again, what) = create_step(idle, &create_inputs(1150));
        assert_eq!((what, again.fires, again.settle_from), (CreateDo::Fire, 2, None));
        // A container that is not established stops the driver: no lever is pulled a second time.
        let once = CreateCore { fires: 1, ..Default::default() };
        for container in [Some(ContainerState::NotBuilt), Some(ContainerState::Broken), None] {
            let (stopped, what) = create_step(once, &CreateInputs { container, ..create_inputs(10) });
            assert_eq!((what, stopped.phase), (CreateDo::Nothing, Stopped(STOP_CONTAINER)));
        }

        // A first create that returned false waits 600 frames and then needs the re-fire gates.
        let failed = create_after_fire(once, 190, false, true);
        assert_eq!((failed.phase, failed.fails, failed.retry_after), (Idle, 1, 790));
        let (failed, what) = create_step(failed, &create_inputs(700));
        assert_eq!(what, CreateDo::Wait("a create that failed is tried again later".into()));
        let (failed, what) = create_step(failed, &CreateInputs { gone: Some(Err("lobby")), ..create_inputs(790) });
        assert_eq!(what, CreateDo::Wait("old session: lobby".into()));
        let (_, what) = create_step(failed, &create_inputs(791));
        assert_eq!(what, CreateDo::Armed);
        // A false return whose lobby state cannot be put back stops at once.
        assert_eq!(create_after_fire(once, 190, false, false).phase, Stopped(STOP_NO_RESET));
        // Three failures in a row stop; opening the world again clears the counters and the stop.
        let mut c = once;
        for n in 1..=3u64 {
            c = create_after_fire(c, 100 * n, false, true);
        }
        assert_eq!((c.phase, c.fails), (Stopped(STOP_CREATES_FAILED), 3));
        let (c, _) = create_step(c, &create_inputs(4000));
        assert_eq!(c.phase, Stopped(STOP_CREATES_FAILED));
        let (c, what) = create_step(c, &CreateInputs { reopened: true, ..create_inputs(5000) });
        assert_eq!((c.phase, c.fails, c.self_ended, c.retry_after, what), (Idle, 0, 0, 0, CreateDo::Armed));
        // Opening the world again with no container: the stop of before is undone and the container stop is
        // entered on the same frame. That one is logged too (a stop replacing a stop).
        let failed3 = CreateCore { phase: Stopped(STOP_CREATES_FAILED), fires: 3, fails: 3, ..Default::default() };
        let (c2, what) =
            create_step(failed3, &CreateInputs { reopened: true, container: Some(ContainerState::Broken), ..create_inputs(5000) });
        assert_eq!((c2.phase, what), (Stopped(STOP_CONTAINER), CreateDo::Nothing));
        assert_eq!(stop_entered(failed3.phase, c2.phase), Some(STOP_CONTAINER));
        assert_eq!(stop_entered(Idle, Stopped(STOP_CREATES_FAILED)), Some(STOP_CREATES_FAILED));
        assert_eq!(stop_entered(Up { host_frames: 5 }, Stopped(STOP_SELF_ENDED)), Some(STOP_SELF_ENDED));
        // A stop that stays is logged once; "skipped" has its own line; no stop, no line.
        assert_eq!(stop_entered(Stopped(STOP_CONTAINER), Stopped(STOP_CONTAINER)), None);
        assert_eq!(stop_entered(Idle, Stopped(STOP_SKIPPED)), None);
        assert_eq!(stop_entered(Stopped(STOP_CREATES_FAILED), Idle), None);
        // A success in between starts the count of failures over.
        assert_eq!(create_after_fire(CreateCore { fails: 2, ..once }, 10, true, true).fails, 0);

        // Three sessions in a row that ended by themselves stop; a minute as Host forgets the earlier ones.
        let host = |frame| CreateInputs { lobby: Some(LOBBY_HOST), ..create_inputs(frame) };
        let shaky = CreateCore { phase: Up { host_frames: 10 }, fires: 3, self_ended: 2, ..Default::default() };
        let (ended, what) = create_step(shaky, &create_inputs(50));
        assert_eq!((what, ended.phase), (CreateDo::SessionEnded { by_mod: false }, Stopped(STOP_SELF_ENDED)));
        let (ended, _) = create_step(ended, &CreateInputs { reopened: true, ..create_inputs(51) });
        assert_eq!((ended.phase, ended.self_ended), (Idle, 0));
        let (steady, _) = create_step(CreateCore { phase: Up { host_frames: 3598 }, ..shaky }, &host(51));
        assert_eq!(steady.self_ended, 2);
        let (steady, _) = create_step(steady, &host(52));
        assert_eq!((steady.self_ended, steady.phase), (0, Up { host_frames: 3600 }));
        // A session the mod ended does not count.
        let (by_mod, _) = create_step(shaky, &CreateInputs { left_by_mod: true, ..create_inputs(50) });
        assert_eq!((by_mod.self_ended, by_mod.phase), (0, Draining { since: 50, warned: false }));

        // What session_flow reads of the one-shot body: after its one create nothing can be opened again.
        assert_eq!(one_shot_create_state(false, Some(LOBBY_NONE)), CreateState::Waiting);
        assert_eq!(one_shot_create_state(true, Some(LOBBY_TRY_CREATE)), CreateState::InFlight);
        assert_eq!(one_shot_create_state(true, Some(LOBBY_HOST)), CreateState::Up);
        assert_eq!(one_shot_create_state(true, Some(LOBBY_NONE)), CreateState::Stopped);
    }

    #[test]
    fn a_switch_flip_carries_the_one_session_latch() {
        use CreatePhase::*;
        // session_repeat turned off in the middle of a process: what the repeat body did counts as the
        // one-shot body's one create / one join, so that body (which has none of the re-fire gates) makes no more.
        assert!(!one_shot_create_done(false, &CreateCore::default()));
        assert!(one_shot_create_done(true, &CreateCore::default()));
        assert!(one_shot_create_done(false, &CreateCore { fires: 1, ..Default::default() }));
        assert!(one_shot_create_done(false, &CreateCore { fires: 2, phase: Draining { since: 5, warned: false }, ..Default::default() }));
        assert!(one_shot_create_done(false, &CreateCore { phase: Stopped(STOP_SKIPPED), ..Default::default() }));
        assert!(one_shot_create_done(false, &CreateCore { phase: Stopped(STOP_WRAPPER), ..Default::default() }));
        assert!(!one_shot_join_done(0, false));
        assert!(one_shot_join_done(1, false));
        assert!(one_shot_join_done(0, true));
        // Turned on in the middle of a process: the one-shot body's create is call #1. A session still there is
        // followed (published, its end seen); with none, the next create needs the re-fire gates.
        let up = carried_from_one_shot(CreateCore::default(), Some(LOBBY_HOST));
        assert_eq!((up.phase, up.fires), (Up { host_frames: 0 }, 1));
        assert_eq!(carried_from_one_shot(CreateCore::default(), Some(LOBBY_TRY_CREATE)).phase, Up { host_frames: 0 });
        let (ended, what) = create_step(up, &CreateInputs { lobby: Some(LOBBY_ON_LEAVE), ..create_inputs(10) });
        assert_eq!((what, ended.phase), (CreateDo::SessionEnded { by_mod: false }, Draining { since: 10, warned: false }));
        for lobby in [Some(LOBBY_NONE), Some(LOBBY_ON_LEAVE), None] {
            let idle = carried_from_one_shot(CreateCore::default(), lobby);
            assert_eq!((idle.phase, idle.fires), (Idle, 1));
        }
        let idle = carried_from_one_shot(CreateCore::default(), Some(LOBBY_NONE));
        let (_, what) = create_step(idle, &CreateInputs { gone: Some(Err("registry count")), ..create_inputs(10) });
        assert_eq!(what, CreateDo::Wait("old session: registry count".into()));
    }

    const LOBBY_ID: u64 = 0x0186_0000_0000_1234;

    /// A linked guest at home with the host's lobby id published and request 1 (generation 7) already taken.
    fn join_inputs(now: Instant) -> JoinInputs {
        JoinInputs {
            now,
            lobby: LOBBY_NONE,
            intent: JoinIntent { serial: 1, generation: 7, cancelled: false, taken: true },
            coop_generation: 7,
            coop_in_session: true,
            linked: true,
            joins_blocked: false,
            join_ok: true,
            in_game: true,
            active_player: true,
            handle: 0,
            f1a: 0,
            ceremony: false,
            lobby_stuck: false,
            holder: HolderGate::NotLanded,
            ever_client: false,
            gone: Ok(()),
            unsettled: None,
            id: LOBBY_ID,
        }
    }

    fn attempt_of(fx: &[JoinFx]) -> Option<(u64, u8)> {
        fx.iter().find_map(|f| match f {
            JoinFx::Attempt { id, attempt } => Some((*id, *attempt)),
            _ => None,
        })
    }

    fn waits(fx: &[JoinFx], reason: &str) -> bool {
        fx.contains(&JoinFx::Waiting(reason.to_string()))
    }

    #[test]
    fn join_gate_first_request_keeps_only_the_build_16_tests() {
        let now = Instant::now();
        let wanted = JoinPhase::Wanted(Req::new(1, 7));
        // Request 1 joins although the old-session and home readings (hard gates later) say "no" and the holder
        // is not the expected one: they are printed, not tested, before the first Client.
        let first = JoinInputs {
            gone: Err("registry count"),
            unsettled: Some("a load is running"),
            holder: HolderGate::Unexpected { vt_ok: false, refs: 0, landed: false, conn: false },
            ..join_inputs(now)
        };
        let (phase, fx) = join_step(wanted, &first);
        assert_eq!(attempt_of(&fx), Some((LOBBY_ID, 1)));
        assert!(fx.contains(&JoinFx::ClearToJoin { serial: 1 }));
        assert!(matches!(phase, JoinPhase::Wanted(req) if req.attempt == 1));
        // The gates of before hold it: the world, the player, the link, the host's lobby id.
        let held = [
            (JoinInputs { in_game: false, ..first }, "not in the game world"),
            (JoinInputs { active_player: false, ..first }, "no active player"),
            (JoinInputs { linked: false, ..first }, "the side channel is not linked yet"),
            (JoinInputs { id: 0, ..first }, "the host has published no game session"),
            // The inner join's own tests: it answers true without acting, or false, in these states.
            (JoinInputs { lobby: LOBBY_ON_LEAVE, ..first }, "lobby 7"),
            (JoinInputs { lobby: LOBBY_HOST, ..first }, "lobby 3"),
            (JoinInputs { handle: 1, ..first }, "G+8"),
            (JoinInputs { f1a: 1, ..first }, "G+0x1A"),
            (JoinInputs { ceremony: true, ..first }, "an NPC fight"),
        ];
        for (inputs, reason) in held {
            let (phase, fx) = join_step(wanted, &inputs);
            assert_eq!(attempt_of(&fx), None, "{reason}");
            assert!(waits(&fx, reason), "{reason}: {fx:?}");
            assert!(matches!(phase, JoinPhase::Wanted(req) if req.attempt == 0), "{reason}");
        }
        // A wrapper that does not read as expected, or blocked joins: the request ends with the restart sentence.
        for inputs in [JoinInputs { join_ok: false, ..first }, JoinInputs { joins_blocked: true, ..first }] {
            let (phase, fx) = join_step(wanted, &inputs);
            assert_eq!((phase, attempt_of(&fx)), (JoinPhase::Idle, None));
            assert!(fx.contains(&JoinFx::Say(JoinSay::CannotJoin)));
        }
        // A failed attempt left its lobby state: the game's reset is asked for; if that cannot clear it, no more joins.
        let (phase, fx) = join_step(wanted, &JoinInputs { lobby: LOBBY_FAILED_JOIN, ..first });
        assert!(fx.contains(&JoinFx::TryReset) && attempt_of(&fx).is_none());
        assert!(matches!(phase, JoinPhase::Wanted(_)));
        let (phase, fx) = join_step(wanted, &JoinInputs { lobby: LOBBY_FAILED_JOIN, lobby_stuck: true, ..first });
        assert_eq!(phase, JoinPhase::Idle);
        assert!(fx.iter().any(|f| matches!(f, JoinFx::Block(_))) && !fx.contains(&JoinFx::TryReset));
    }

    #[test]
    fn join_gate_after_a_session_needs_gone_and_settled() {
        let now = Instant::now();
        let wanted = JoinPhase::Wanted(Req::new(2, 7));
        let after = JoinInputs { ever_client: true, holder: HolderGate::Ok { refs: 1 }, ..join_inputs(now) };
        // Gone and settled: the join is made.
        let (_, fx) = join_step(wanted, &after);
        assert_eq!(attempt_of(&fx), Some((LOBBY_ID, 1)));
        // The old session still has something set: wait, and name the field.
        let (phase, fx) = join_step(wanted, &JoinInputs { gone: Err("registry count"), ..after });
        assert_eq!(attempt_of(&fx), None);
        assert!(waits(&fx, "old session: registry count"));
        assert!(matches!(phase, JoinPhase::Wanted(req) if req.gate_since == Some(now)));
        // Not settled at home yet: wait, with the reading that says so.
        let (phase, fx) = join_step(wanted, &JoinInputs { unsettled: Some("the return to its own world is running"), ..after });
        assert_eq!(attempt_of(&fx), None);
        assert!(waits(&fx, "the return to its own world is running"));
        // After 3 s of waiting the player is told, once.
        let later = JoinInputs { now: now + Duration::from_secs(3), unsettled: Some("a load is running"), ..after };
        let (phase, fx) = join_step(phase, &later);
        assert!(fx.contains(&JoinFx::Say(JoinSay::JoinWaits)));
        let (phase, fx) = join_step(phase, &JoinInputs { now: now + Duration::from_secs(4), ..later });
        assert!(!fx.contains(&JoinFx::Say(JoinSay::JoinWaits)));
        // Once the gates are clear the join goes ahead.
        let (_, fx) = join_step(phase, &JoinInputs { now: now + Duration::from_secs(5), ..after });
        assert_eq!(attempt_of(&fx), Some((LOBBY_ID, 1)));
    }

    #[test]
    fn holder_gate_three_states() {
        let (holder, conn) = (0x30_0000usize, 0x40_0000usize);
        let none = SessionSnapshot::default();
        let landed = SessionSnapshot { holder, holder_vt_ok: true, holder_refs: 1, holder_conn: conn, ..none };
        // Null before the first lever: the first join lands it. Null after it: the game would read through null.
        assert_eq!(holder_gate(&none, false, 0, 0), HolderGate::NotLanded);
        assert_eq!(holder_gate(&none, true, holder, conn), HolderGate::NullAfterLever);
        // The landed holder, with one reference or two.
        assert_eq!(holder_gate(&landed, true, holder, conn), HolderGate::Ok { refs: 1 });
        assert_eq!(holder_gate(&SessionSnapshot { holder_refs: 2, ..landed }, true, holder, conn), HolderGate::Ok { refs: 2 });
        // A real holder the mod did not land (nothing landed) passes too.
        assert_eq!(holder_gate(&landed, true, 0, 0), HolderGate::Ok { refs: 1 });
        // Foreign, a count of 0, another vtable, another connection: unexpected.
        let foreign = holder_gate(&SessionSnapshot { holder: 0x50_0000, ..landed }, true, holder, conn);
        assert_eq!(foreign, HolderGate::Unexpected { vt_ok: true, refs: 1, landed: false, conn: true });
        let empty = holder_gate(&SessionSnapshot { holder_refs: 0, ..landed }, true, holder, conn);
        assert_eq!(empty, HolderGate::Unexpected { vt_ok: true, refs: 0, landed: true, conn: true });
        assert!(matches!(holder_gate(&SessionSnapshot { holder_vt_ok: false, ..landed }, true, holder, conn), HolderGate::Unexpected { .. }));
        assert!(matches!(holder_gate(&SessionSnapshot { holder_conn: 0x60_0000, ..landed }, true, holder, conn), HolderGate::Unexpected { conn: false, .. }));

        // What the join makes of them.
        let now = Instant::now();
        let wanted = JoinPhase::Wanted(Req::new(1, 7));
        let joins = |inputs: &JoinInputs| attempt_of(&join_step(wanted, inputs).1).is_some();
        let blocks = |inputs: &JoinInputs| {
            let (phase, fx) = join_step(wanted, inputs);
            phase == JoinPhase::Idle && fx.iter().any(|f| matches!(f, JoinFx::Block(_))) && attempt_of(&fx).is_none()
        };
        let fresh = join_inputs(now);
        let seasoned = JoinInputs { ever_client: true, ..fresh };
        assert!(joins(&JoinInputs { holder: HolderGate::NotLanded, ..fresh }));
        // Null after the lever blocks always, also before the first Client.
        assert!(blocks(&JoinInputs { holder: HolderGate::NullAfterLever, ..fresh }));
        assert!(blocks(&JoinInputs { holder: HolderGate::NullAfterLever, ..seasoned }));
        // Unexpected: printed before the first Client, blocking after it.
        assert!(joins(&JoinInputs { holder: foreign, ..fresh }));
        assert!(joins(&JoinInputs { holder: empty, ..fresh }));
        assert!(blocks(&JoinInputs { holder: foreign, ..seasoned }));
        assert!(blocks(&JoinInputs { holder: empty, ..seasoned }));
        // A count of 2 passes.
        assert!(joins(&JoinInputs { holder: HolderGate::Ok { refs: 2 }, ..seasoned }));
        assert_eq!(HolderGate::Ok { refs: 1 }.to_string(), "ok refs=1 wraps standup");
        assert_eq!(HolderGate::NotLanded.to_string(), "not landed yet");
    }

    #[test]
    fn join_phase_table() {
        let now = Instant::now();
        let base = join_inputs(now);
        let untaken = |serial, generation, cancelled| JoinIntent { serial, generation, cancelled, taken: false };

        // A request: taken, the log caps re-armed, and (every gate clear) the join made on the same frame.
        let (phase, fx) = join_step(JoinPhase::Idle, &JoinInputs { intent: untaken(1, 7, false), ..base });
        assert_eq!(fx[0], JoinFx::Taken { serial: 1, generation: 7, adopted: false });
        assert!(fx.contains(&JoinFx::Rearm));
        assert_eq!(attempt_of(&fx), Some((LOBBY_ID, 1)));
        let JoinPhase::Wanted(req) = phase else { panic!("a made attempt stays Wanted until its call returned") };
        assert_eq!((req.serial, req.generation, req.attempt), (1, 7, 1));
        // The call left lobby TryToJoinSession: a join in flight.
        let (joining, fx) = join_after_call(req, LOBBY_ID, LOBBY_TRY_JOIN, &base);
        assert_eq!((joining, fx.len()), (JoinPhase::Joining(req, LOBBY_ID, now), 0));
        // With no request nothing is joined.
        assert_eq!(join_step(JoinPhase::Idle, &base), (JoinPhase::Idle, vec![]));

        // Lobby Client in any phase puts the driver in InSession.
        let client = JoinInputs { lobby: LOBBY_CLIENT, ..base };
        for (start, serial, id) in [(JoinPhase::Idle, 0, 0), (JoinPhase::Wanted(req), 1, 0), (joining, 1, LOBBY_ID)] {
            let (phase, fx) = join_step(start, &client);
            assert_eq!(phase, JoinPhase::InSession { serial, generation: 7, id, since: now });
            assert_eq!(fx, vec![JoinFx::BecameClient { id }]);
        }
        let in_session = JoinPhase::InSession { serial: 1, generation: 7, id: LOBBY_ID, since: now };
        assert_eq!(join_step(in_session, &client), (in_session, vec![]));

        // Cancel, then a request: the new request stands (the cancel was the old one's).
        let (phase, fx) = join_step(JoinPhase::Idle, &JoinInputs { intent: untaken(2, 8, false), coop_generation: 8, ..base });
        assert!(matches!(phase, JoinPhase::Wanted(r) if r.serial == 2 && !r.cancelled));
        assert_eq!(attempt_of(&fx), Some((LOBBY_ID, 1)));
        // A request, then a cancel before the driver saw either: the request ends, nothing is joined.
        let (phase, fx) = join_step(JoinPhase::Idle, &JoinInputs { intent: untaken(1, 7, true), ..base });
        assert_eq!(phase, JoinPhase::Idle);
        assert!(fx.contains(&JoinFx::RequestEnded { serial: 1, why: "cancelled" }));
        assert_eq!(attempt_of(&fx), None);

        // A request while a join is in flight adopts that join (and its attempt count); no second call.
        let flying = JoinInputs { lobby: LOBBY_TRY_JOIN, intent: untaken(2, 8, false), coop_generation: 8, ..base };
        let (phase, fx) = join_step(joining, &flying);
        assert_eq!(phase, JoinPhase::Joining(Req { attempt: 1, ..Req::new(2, 8) }, LOBBY_ID, now));
        assert_eq!(fx, vec![JoinFx::Taken { serial: 2, generation: 8, adopted: true }]);
        // A request while in a session only renames the session's request.
        let (phase, _) = join_step(in_session, &JoinInputs { lobby: LOBBY_CLIENT, intent: untaken(2, 8, false), coop_generation: 8, ..base });
        assert_eq!(phase, JoinPhase::InSession { serial: 2, generation: 8, id: LOBBY_ID, since: now });

        // A leave while a join is in flight: the request is marked, and ends when the join does. Nothing is said
        // and the (already left) side channel is not touched.
        let left = JoinIntent { cancelled: true, ..base.intent };
        let (leaving, fx) = join_step(joining, &JoinInputs { lobby: LOBBY_TRY_JOIN, intent: left, coop_generation: 8, ..base });
        assert!(matches!(leaving, JoinPhase::Joining(r, _, _) if r.cancelled));
        assert!(fx.is_empty());
        let (phase, fx) = join_step(leaving, &JoinInputs { intent: left, coop_generation: 8, ..base });
        assert_eq!(phase, JoinPhase::Idle);
        assert!(fx.contains(&JoinFx::RequestEnded { serial: 1, why: "cancelled" }));
        assert!(!fx.contains(&JoinFx::LeaveQuiet) && !fx.iter().any(|f| matches!(f, JoinFx::Say(_))));
        // ... or it reaches Client first (the held leave then ends that session).
        let (phase, _) = join_step(leaving, &JoinInputs { lobby: LOBBY_CLIENT, intent: left, coop_generation: 8, ..base });
        assert_eq!(phase, JoinPhase::InSession { serial: 1, generation: 7, id: LOBBY_ID, since: now });
        // A join in flight that is still in flight after 45 s gets its diagnostic line; nothing is forced.
        let late = JoinInputs { now: now + Duration::from_secs(45), lobby: LOBBY_TRY_JOIN, ..base };
        assert_eq!(join_step(joining, &late), (joining, vec![JoinFx::StillJoining]));

        // A failed attempt, 3 s, attempt 2, and the end of the request after the second failure.
        let (phase, fx) = join_after_call(req, LOBBY_ID, LOBBY_FAILED_JOIN, &base);
        assert_eq!(fx, vec![JoinFx::AttemptFailed { attempt: 1, why: "the join call was refused" }]);
        let JoinPhase::Wanted(retry) = phase else { panic!("the first failure waits for a second attempt") };
        assert_eq!((retry.attempt, retry.failed_at), (1, Some(now)));
        let (phase, fx) = join_step(phase, &JoinInputs { now: now + Duration::from_secs(1), ..base });
        assert!(attempt_of(&fx).is_none() && waits(&fx, "3 s after a failed attempt"));
        let (phase, fx) = join_step(phase, &JoinInputs { now: now + Duration::from_secs(3), ..base });
        assert_eq!(attempt_of(&fx), Some((LOBBY_ID, 2)));
        let JoinPhase::Wanted(second) = phase else { panic!() };
        let (flying2, _) = join_after_call(second, LOBBY_ID, LOBBY_TRY_JOIN, &base);
        let (phase, fx) = join_step(flying2, &base);
        assert_eq!(phase, JoinPhase::Idle);
        assert_eq!(
            fx,
            vec![
                JoinFx::AttemptFailed { attempt: 2, why: "the join ended without a session" },
                JoinFx::RequestEnded { serial: 1, why: "two attempts failed" },
                JoinFx::LeaveQuiet,
                JoinFx::Say(JoinSay::JoinFailed),
            ]
        );

        // An older generation's request ends without leaving the newer link.
        let newer = JoinInputs { coop_generation: 8, ..base };
        let (phase, fx) = join_step(flying2, &newer);
        assert_eq!(phase, JoinPhase::Idle);
        assert!(!fx.contains(&JoinFx::LeaveQuiet));
        let (phase, fx) = join_step(JoinPhase::Wanted(Req::new(1, 7)), &newer);
        assert_eq!(phase, JoinPhase::Idle);
        assert_eq!(fx, vec![JoinFx::RequestEnded { serial: 1, why: "a newer side-channel session" }]);
        // The side channel gave up (no world found): the request ends, the co-op driver's own sentence is said.
        let (phase, fx) = join_step(JoinPhase::Wanted(Req::new(1, 7)), &JoinInputs { coop_in_session: false, ..base });
        assert_eq!((phase, fx), (JoinPhase::Idle, vec![JoinFx::RequestEnded { serial: 1, why: "the side channel is off" }]));

        // The session ends. The host closed: the side channel of that session is dropped so a new join can be
        // asked for. An own leave already moved the generation on: nothing is called.
        let (phase, fx) = join_step(in_session, &base);
        assert_eq!((phase, fx), (JoinPhase::Idle, vec![JoinFx::SessionEnded { since: now }, JoinFx::LeaveQuiet]));
        let (phase, fx) = join_step(in_session, &newer);
        assert_eq!((phase, fx), (JoinPhase::Idle, vec![JoinFx::SessionEnded { since: now }]));
        // Leaving (lobby 7) is still the session.
        assert_eq!(join_step(in_session, &JoinInputs { lobby: LOBBY_ON_LEAVE, ..base }).0, in_session);

        // Linked, but the host publishes no game session: said once after 5 s, given up 60 s after the link.
        let closed = JoinInputs { id: 0, ..base };
        let (phase, fx) = join_step(JoinPhase::Wanted(Req::new(1, 7)), &closed);
        assert!(!fx.contains(&JoinFx::Say(JoinSay::NotOpenYet)));
        let (phase, fx) = join_step(phase, &JoinInputs { now: now + Duration::from_secs(5), ..closed });
        assert!(fx.contains(&JoinFx::Say(JoinSay::NotOpenYet)));
        let (phase, fx) = join_step(phase, &JoinInputs { now: now + Duration::from_secs(6), ..closed });
        assert!(!fx.contains(&JoinFx::Say(JoinSay::NotOpenYet)));
        let (phase, fx) = join_step(phase, &JoinInputs { now: now + Duration::from_secs(60), ..closed });
        assert_eq!(phase, JoinPhase::Idle);
        assert_eq!(
            fx,
            vec![
                JoinFx::RequestEnded { serial: 1, why: "not joined 60 s after the link" },
                JoinFx::LeaveQuiet,
                JoinFx::Say(JoinSay::JoinFailed),
            ]
        );

        // Linked, then the link went silent for good (the host quit before it had a game session): "not linked"
        // holds the join, and the request still ends 60 s after its link, so the connect key works again.
        let (phase, _) = join_step(JoinPhase::Wanted(Req::new(1, 7)), &closed);
        let silent = JoinInputs { linked: false, ..closed };
        let (phase, fx) = join_step(phase, &JoinInputs { now: now + Duration::from_secs(59), ..silent });
        assert!(waits(&fx, "the side channel is not linked yet") && matches!(phase, JoinPhase::Wanted(_)));
        let (phase, fx) = join_step(phase, &JoinInputs { now: now + Duration::from_secs(60), ..silent });
        assert_eq!(phase, JoinPhase::Idle);
        assert_eq!(
            fx,
            vec![
                JoinFx::RequestEnded { serial: 1, why: "not joined 60 s after the link" },
                JoinFx::LeaveQuiet,
                JoinFx::Say(JoinSay::JoinFailed),
            ]
        );
        // The same during a loading screen that began after the link.
        let (phase, _) = join_step(JoinPhase::Wanted(Req::new(1, 7)), &closed);
        let (phase, _) = join_step(phase, &JoinInputs { now: now + Duration::from_secs(60), in_game: false, ..closed });
        assert_eq!(phase, JoinPhase::Idle);
        // A request that never linked has no such limit (the side channel's own handshake and search limits end it).
        let (phase, fx) = join_step(JoinPhase::Wanted(Req::new(1, 7)), &JoinInputs { now: now + Duration::from_secs(600), ..silent });
        assert!(waits(&fx, "the side channel is not linked yet"));
        assert!(matches!(phase, JoinPhase::Wanted(req) if req.linked_at.is_none()));
    }

    #[test]
    fn a_second_hook_or_a_jump_out_of_the_image_is_refused() {
        let image = (0x1_4000_0000usize, 0x500_0000usize);
        let addr = 0x1_4010_0000usize;
        let plain = [0x48, 0x8B, 0x41, 0x18, 0x48, 0x8B];
        let jump = |rel: i32| {
            let r = rel.to_le_bytes();
            [0xE9, r[0], r[1], r[2], r[3], 0x90]
        };
        assert_eq!(hook_allowed(&[], addr, plain, image), Ok(()));
        // An address this module already hooked: never a second hook.
        assert_eq!(hook_allowed(&[addr], addr, plain, image), Err("already hooked"));
        assert_eq!(hook_allowed(&[addr + 0x10], addr, plain, image), Ok(()));
        // A relative jump that stays inside the image is the game's own code.
        assert_eq!(hook_allowed(&[], addr, jump(0x1000), image), Ok(()));
        assert_eq!(hook_allowed(&[], addr, jump(-0x1000), image), Ok(()));
        // One that leaves it (behind the image, before it) is another hook's.
        assert_eq!(hook_allowed(&[], addr, jump(0x7000_0000), image), Err("entry is a jump out of the game"));
        assert_eq!(hook_allowed(&[], addr, jump(-0x20_0000), image), Err("entry is a jump out of the game"));
        // The first and the last address of the image are inside; the one behind it is not.
        assert_eq!(hook_allowed(&[], addr, jump(-0x10_0005), image), Ok(()));
        assert_eq!(hook_allowed(&[], addr, jump(0x4f0_0000 - 5 - 1), image), Ok(()));
        assert_eq!(hook_allowed(&[], addr, jump(0x4f0_0000 - 5), image), Err("entry is a jump out of the game"));
        // An absolute jump through the 8 bytes right behind it: the form the hook library writes.
        assert_eq!(hook_allowed(&[], addr, [0xFF, 0x25, 0, 0, 0, 0], image), Err("entry is a jump out of the game"));
        // With a displacement it is the game's own import thunk.
        assert_eq!(hook_allowed(&[], addr, [0xFF, 0x25, 0x10, 0x20, 0, 0], image), Ok(()));
        // The image size is not known: only "already hooked" is tested.
        assert_eq!(hook_allowed(&[], addr, jump(0x7000_0000), (image.0, 0)), Ok(()));
        assert_eq!(hook_allowed(&[], addr, [0xFF, 0x25, 0, 0, 0, 0], (0, 0)), Ok(()));
        assert_eq!(hook_allowed(&[addr], addr, plain, (0, 0)), Err("already hooked"));
    }
}
