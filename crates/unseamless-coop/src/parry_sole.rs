//! Fork (2026-12-08, docs/plans/2026-12-08/05-one-parry-verdict.md, PORT item 147; live switch `parry_claims`): one
//! parry verdict. The parrier's game is the only judge of its own player's parries; the enemy's owner applies the
//! stagger.
//!
//! - The damage modules' parry test (vtable slot 9, `0x140444E30`; the same function in the plain, enemy and player
//!   damage modules' vtables) gets an ilhook `Retn` hook. It returns the game's own "no parry" (al = 0, the value every
//!   false exit of the function returns) without calling the game only when the call returns to the parry block
//!   (`[rsp]` = base+0x44B53B; the defender's force-parry block's call returns to 0x44B2E8: vanilla in build 25, a sole
//!   site too since docs/plans/2026-12-09/04-force-parry-one-verdict.md with live switch `force_parry_sole`), the parrier
//!   (rdx) is the copy of a partner whose game offers `PARRY_SOLE` in a fresh hello while this game offers it too, and the
//!   parried (rcx's owner at +0x8) is a non-player character this game runs ([`unseamless_core::combat::suppress`]).
//!   The partner's own game judged that press; its claim word (kind 49) is applied here.
//! - The apply point: a jmp-back hook at the entry of the 0x0F remote-hit receive `0x14050F520`, which WorldChrMan's
//!   ChrNetwork task (CSTaskGroupIndex 64) calls every frame before the damage manager's tasks (120-122) run the hit
//!   test; the game itself applies remote hits to its own enemies inside it. Pending applies (queued by claim_watch's
//!   tick after decision 4's refusals) run there: the enemy and the claimer's copy are resolved by handle, the enemy's
//!   damage module must be the enemy class whose slot 7 is the hit function, the state is read again; then the game's
//!   damage struct constructor `0x1405294B0` in a 0x270-byte buffer, kind 0x40, +0x25E/+0x25F = 0x0101, the enemy's
//!   slot 7 with this game's copy of the claimer as the attacker, the parried latch |= 0x10, the destructor
//!   `0x140529660` behind a drop guard. This is the force-parry block's own sequence (static, 2.7.2.0) without slot 9,
//!   the may-hit test or `0x1404455F0`.
//! - docs/plans/2026-12-09b/05 (live switch `parry_two_requests`, PORT item 174): a `claim2` word carries the reaction
//!   the parrier's own parry block asked for on its copy; after slot 7 the apply writes it over this game's pending
//!   reaction when both are parried ids and differ (`unseamless_core::combat::reaction_pick`). Slot 9's request is not
//!   added: both vanilla requests compute the same id and the second overwrites the first (research R1).
//!
//! Threads: the slot-9 hook runs on the hit test's threads and reads atomics and character fields only; the apply hook
//! runs on the ChrNetwork task's thread. The tick (game thread) refreshes the copy snapshot, writes the lines and hands
//! the results to claim_watch.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use ilhook::x64::{CallbackOption, HookFlags, Registers};
use unseamless_core::combat::{self, ForceClaim, LineBudget, Refuse, SoleGate, SoleSite};
use unseamless_core::diagnostics::peer_tag;
use unseamless_core::motion::EventStep;

/// The damage modules' parry test (vtable slot 9, +0x48): rcx = the parried's damage module, rdx = the parrier, r8 = the
/// damage struct; a bool in al. Static, 2.7.2.0: 21 bytes up to `sub rsp,130h`, no relative operand (the next
/// instruction is the first rip-relative one).
const SLOT9_OFFSET: usize = 0x1_4044_4e30 - 0x1_4000_0000;
const SLOT9_PROLOGUE: [u8; 21] =
    [0x4C, 0x8B, 0xDC, 0x55, 0x53, 0x56, 0x41, 0x56, 0x41, 0x57, 0x49, 0x8D, 0x6B, 0xA8, 0x48, 0x81, 0xEC, 0x30, 0x01, 0x00, 0x00];
/// The return addresses of the hit test's two calls of slot 9 (`call [rax+48h]`): the parry block (suppressed for a
/// sole partner) and the defender's force-parry block (vanilla by 2026-12-08/05 decision 5; suppressed the same way with
/// `force_parry_sole` since spec 2026-12-09/04: static, 2.7.2.0, its "no parry" falls through to the destructor and the
/// hit test's normal path, the latch and the counter call `0x1404455F0` run only after a "parry", PORT item 161).
const PARRY_TEST_SITE_RVAS: [usize; 2] = [0x44_b53b, 0x44_b2e8];
/// The 0x0F remote-hit receive (rcx = WorldChrMan), called every frame by WorldChrMan's ChrNetwork task: 18 bytes up to
/// `lea rbp,[rax-278h]`, no relative operand.
const RECEIVE_OFFSET: usize = 0x1_4050_f520 - 0x1_4000_0000;
const RECEIVE_PROLOGUE: [u8; 18] = [0x48, 0x8B, 0xC4, 0x55, 0x57, 0x41, 0x54, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8D, 0xA8, 0x88, 0xFD, 0xFF, 0xFF];
/// WorldChrMan's ChrNetwork task (registered with CSTaskGroupIndex 64 at `0x14050B945`) and the return address of its
/// unconditional call of the receive (checked by the port script).
const RECEIVE_TASK_OFFSET: usize = 0x1_4051_1320 - 0x1_4000_0000;
const RECEIVE_TASK_RETURN_OFFSET: usize = 0x1_4051_137c - 0x1_4000_0000;
/// The damage struct's constructor and destructor (rcx = the 0x270-byte struct), byte-checked before any call.
const DAMAGE_CTOR_OFFSET: usize = 0x1_4052_94b0 - 0x1_4000_0000;
const DAMAGE_CTOR_PROLOGUE: [u8; 19] = [0x48, 0x89, 0x4C, 0x24, 0x08, 0x53, 0x48, 0x83, 0xEC, 0x30, 0x48, 0xC7, 0x44, 0x24, 0x20, 0xFE, 0xFF, 0xFF, 0xFF];
const DAMAGE_DTOR_OFFSET: usize = 0x1_4052_9660 - 0x1_4000_0000;
const DAMAGE_DTOR_PROLOGUE: [u8; 12] = [0x48, 0x89, 0x4C, 0x24, 0x08, 0x48, 0x83, 0xEC, 0x38, 0x48, 0xC7, 0x44];
/// The enemy damage module's vtable (`CS::CSEnemyDamageModule`) and the hit function its slot 7 (+0x38) must hold (our
/// combat_watch hook sits on that function's first bytes, so the slot is checked, not the bytes).
const ENEMY_DAMAGE_VTABLE_OFFSET: usize = 0x1_42a3_c0d8 - 0x1_4000_0000;
const APPLY_HIT_FN_OFFSET: usize = 0x1_4044_5650 - 0x1_4000_0000;
/// The plain and player damage modules' vtables (their slot 9 is the same parry test; checked by the port script).
const CHR_DAMAGE_VTABLE_OFFSET: usize = 0x1_42a3_ba90 - 0x1_4000_0000;
const PLAYER_DAMAGE_VTABLE_OFFSET: usize = 0x1_42a3_c3e0 - 0x1_4000_0000;
const SLOT7: usize = 0x38;
const SLOT9: usize = 0x48;
/// ChrIns: the handle, the module container; the container's action-flag and damage modules.
const CHR_HANDLE: usize = 0x8;
const CHR_MODULES: usize = 0x190;
const MODULE_ACTION_FLAG: usize = 0x8;
const MODULE_DAMAGE: usize = 0x98;
/// The damage module's owner.
const DAMAGE_OWNER: usize = 0x8;
/// The action-flag module's parried latch (bit 4 of +0x214) and pending reaction id (+0x34; 99999 = none).
const ACTION_FLAG_LATCH: usize = 0x214;
const LATCH_BIT: u32 = 0x10;
const ACTION_FLAG_REACTION: usize = 0x34;
/// docs/plans/2026-12-09b/05: the byte the enemy damage module's slot +0x50 reads for its parried reaction.
const ACTION_FLAG_PARRY_STATE: usize = 0x1d0;
/// The damage struct: its size, kind (+0x34) and the parry bytes (+0x25E/+0x25F), as the parry blocks write them.
const DAMAGE_SIZE: usize = 0x270;
const DAMAGE_KIND: usize = 0x34;
const DAMAGE_KIND_PARRY: u32 = 0x40;
const DAMAGE_PARRY_BYTES: usize = 0x25e;

/// The copies whose peer's pair has `PARRY_SOLE`, as the tick last saw them (ChrIns address, Steam id).
const COPIES_MAX: usize = 8;
static SOLE_COPY: [AtomicUsize; COPIES_MAX] = [const { AtomicUsize::new(0) }; COPIES_MAX];
static SOLE_PEER: [AtomicU64; COPIES_MAX] = [const { AtomicU64::new(0) }; COPIES_MAX];
static BASE: AtomicUsize = AtomicUsize::new(0);
static SLOT9_HOOKED: AtomicBool = AtomicBool::new(false);
static APPLY_HOOKED: AtomicBool = AtomicBool::new(false);
/// The switch on, in a session, and this game offering `PARRY_SOLE` (the breaker not tripped).
static ON: AtomicBool = AtomicBool::new(false);
static TRIPPED: AtomicBool = AtomicBool::new(false);
/// The side-channel driver polls every 8 ms (set by claim_watch's tick).
static FAST_POLL: AtomicBool = AtomicBool::new(false);
static PENDING_COUNT: AtomicU32 = AtomicU32::new(0);
static LOST: AtomicU32 = AtomicU32::new(0);
/// The threads of the slot-9 test, the receive and the first apply (logged once each).
static THREAD_SLOT9: AtomicU32 = AtomicU32::new(0);
static THREAD_RECEIVE: AtomicU32 = AtomicU32::new(0);
static THREAD_APPLY: AtomicU32 = AtomicU32::new(0);
/// The constructor's and destructor's bytes read as charted (checked once at install).
static CALLS_OK: AtomicBool = AtomicBool::new(false);
/// Review of plan 2026-12-08/05: the thread inside an apply's slot-7 call (0 = none). combat_watch's hit hook, which sits
/// on that function, marks the hit as ours, so the overlay learner never takes the stagger it starts for a flinch.
static APPLYING_THREAD: AtomicU32 = AtomicU32::new(0);

/// A claim the tick queued for the apply point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pending {
    pub peer: u64,
    pub boot: u32,
    pub seq: u32,
    pub enemy: u64,
    /// The claimer's copy here, by its FieldInsHandle.
    pub copy: u64,
    /// docs/plans/2026-12-09b/05: the parried copy's pending reaction on the claimer's game (a `claim2` word).
    pub reaction: Option<i32>,
    pub queued_mono: u64,
    /// The parry window's start on the monotonic clock (marks at or after it refuse).
    pub window_from_mono: u64,
}

/// What the apply point did with one pending claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Done {
    /// `reaction` the pending reaction left; `own` the one this game's slot-7 request wrote, `state` the enemy's parry
    /// state byte (+0x1D0) then, `picked` what docs/plans/2026-12-09b/05's pick did.
    Applied { at_mono: u64, play: (i32, u32), reaction: i32, own: i32, state: u8, picked: combat::ReactionPick },
    Refused(Refuse),
}

static PENDING: Mutex<Vec<Pending>> = Mutex::new(Vec::new());
static RESULTS: Mutex<Vec<(Pending, Done)>> = Mutex::new(Vec::new());
const QUEUE_MAX: usize = 16;

/// A copy-parry the slot-9 hook left to the partner (for its line).
#[derive(Debug, Clone, Copy)]
struct Left {
    peer: u64,
    enemy: u64,
    anim: (i32, u32),
    copy_anim: (i32, u32),
    /// At the defender's force-parry block (spec 2026-12-09/04).
    force: bool,
}

/// Spec 2026-12-09/04: force parries left to a partner, waiting for its claim (the tick's monotonic ms when taken).
static FORCE_WAIT: Mutex<Vec<(Left, u64)>> = Mutex::new(Vec::new());
/// The sole claims claim_watch received lately (peer, enemy, arrival in monotonic ms), for the force line.
static CLAIMS_SEEN: Mutex<Vec<(u64, u64, u64)>> = Mutex::new(Vec::new());
const CLAIMS_SEEN_MAX: usize = 16;
const FORCE_WAIT_MAX: usize = 16;

static LEFT: Mutex<Vec<Left>> = Mutex::new(Vec::new());

fn peek<T: Copy + Default>(addr: usize) -> T {
    if !(0x10000..0x7fff_ffff_0000).contains(&addr) {
        return T::default();
    }
    // SAFETY: callers pass fields of characters the game handed a hooked call or its own lookup found this frame, or
    // the image's own data.
    unsafe { (addr as *const T).read_unaligned() }
}

fn code_reads(site: usize, expected: &[u8]) -> bool {
    // The game's bytes, read through every hook and patch this mod placed (spec 07, PORT item 149; build 25 merge).
    crate::patch::code_matches(site, expected)
}

/// Whether the slot-9 hook is in (combat_caps' `sole_hook`).
pub(crate) fn hooked() -> bool {
    SLOT9_HOOKED.load(Ordering::Relaxed)
}

/// Whether the apply point is in (combat_caps' `sole_apply`).
pub(crate) fn apply_hooked() -> bool {
    APPLY_HOOKED.load(Ordering::Relaxed)
}

/// Whether the breaker tripped this session (combat_caps' `sole_tripped`).
pub(crate) fn tripped() -> bool {
    TRIPPED.load(Ordering::Relaxed)
}

/// claim_watch's breaker tripped: `PARRY_SOLE` leaves the hello (combat_caps sends the new mask at once), the hook passes
/// every call through. One warn line.
pub(crate) fn trip(why: combat::Trip) {
    if !TRIPPED.swap(true, Ordering::Relaxed) {
        ON.store(false, Ordering::Relaxed);
        log::warn!("combat: one parry verdict off for this session ({}); copy-parries are vanilla again on both games", why.words());
    }
}

/// claim_watch's tick: whether the side-channel driver polls every 8 ms.
pub(crate) fn set_fast_poll(on: bool) {
    FAST_POLL.store(on, Ordering::Relaxed);
}

/// The side-channel driver's wait (coop.rs): 8 ms while a sole pair is in a fight or near a candidate enemy, else its
/// own interval.
pub(crate) fn poll_interval(normal: std::time::Duration) -> std::time::Duration {
    if FAST_POLL.load(Ordering::Relaxed) { std::time::Duration::from_millis(combat::FAST_POLL_MS).min(normal) } else { normal }
}

/// Whether thread `tid` is inside one of our applies' slot-7 call (combat_watch's hit hook; any thread).
pub(crate) fn applying_on(tid: u32) -> bool {
    tid != 0 && APPLYING_THREAD.load(Ordering::Relaxed) == tid
}

/// Why a claim could not be queued.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotQueued {
    /// The apply point is not hooked.
    NoApplyPoint,
    /// [`QUEUE_MAX`] claims wait already: the apply point has not run for a while (a load, a stall).
    Full,
}

impl NotQueued {
    pub(crate) fn words(self) -> &'static str {
        match self {
            NotQueued::NoApplyPoint => "the apply point is not hooked",
            NotQueued::Full => "the apply queue is full (the apply point has not run)",
        }
    }
}

/// claim_watch's tick: queue one apply for the apply point. The lock is taken blocking (review: a `try_lock` lost to the
/// apply point's microsecond drain was answered `not applied in time`); only a full queue or no apply point refuse.
pub(crate) fn queue(p: Pending) -> Result<(), NotQueued> {
    if !APPLY_HOOKED.load(Ordering::Relaxed) {
        return Err(NotQueued::NoApplyPoint);
    }
    let mut q = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    push_pending(&mut q, p)?;
    PENDING_COUNT.store(q.len() as u32, Ordering::Relaxed);
    Ok(())
}

/// One claim onto the queue, unless [`QUEUE_MAX`] wait already (pure).
fn push_pending(q: &mut Vec<Pending>, p: Pending) -> Result<(), NotQueued> {
    if q.len() >= QUEUE_MAX {
        return Err(NotQueued::Full);
    }
    q.push(p);
    Ok(())
}

/// claim_watch's tick: the apply point's results since the last call.
pub(crate) fn take_results() -> Vec<(Pending, Done)> {
    RESULTS.try_lock().map(|mut r| std::mem::take(&mut *r)).unwrap_or_default()
}

/// The trampoline type the slot-9 body calls (hook.rs' RETN_ARITY row is tied to it).
pub(crate) type Slot9Fn = extern "win64" fn(u64, u64, u64) -> u64;

/// The slot-9 hook's body: the vanilla "no parry" for a sole partner's copy at the parry block, else the game.
fn slot9_gate(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook's entry registers (read only), forwarded by value.
    let r = unsafe { &*regs };
    if catch_unwind(AssertUnwindSafe(|| left_to_partner(r))).unwrap_or(false) {
        return 0;
    }
    // SAFETY: the trampoline of the parry test, three register arguments (rcx, rdx, r8), a bool in al.
    let ori_fn: Slot9Fn = unsafe { std::mem::transmute(ori) };
    ori_fn(r.rcx, r.rdx, r.r8) as usize
}

/// Whether this call is a sole partner's copy-parry to leave to the partner's game ([`combat::suppress`]); records it.
fn left_to_partner(r: &Registers) -> bool {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 || r.rsp < 0x10000 || !ON.load(Ordering::Relaxed) {
        return false;
    }
    // Spec 2026-12-09/04: the parry block, or the defender's force-parry block (`force_parry_sole`).
    let Some(site) = combat::sole_return_site(peek::<usize>(r.rsp as usize).wrapping_sub(base), &PARRY_TEST_SITE_RVAS) else {
        return false;
    };
    let at_parry_block = site == SoleSite::Parry;
    let at_force_parry_block = site == SoleSite::ForceParry;
    let tid = crate::combat_watch::thread_id_now();
    let _ = THREAD_SLOT9.compare_exchange(0, tid, Ordering::Relaxed, Ordering::Relaxed);
    let parrier = r.rdx as usize;
    let Some(i) = (0..COPIES_MAX).find(|&i| parrier >= 0x10000 && SOLE_COPY[i].load(Ordering::Relaxed) == parrier) else {
        return false;
    };
    let peer = SOLE_PEER[i].load(Ordering::Relaxed);
    let parried = peek::<usize>(r.rcx as usize + DAMAGE_OWNER);
    let gate = SoleGate {
        at_parry_block,
        at_force_parry_block,
        force_switch_on: crate::solo_rules::live_force_parry_sole(),
        parrier_copy: crate::combat_watch::is_player_chr(parrier) == Some(true) && parrier != crate::combat_watch::main_player_now(),
        peer_sole: peer != 0,
        parried_enemy_here: crate::combat_watch::is_player_chr(parried) == Some(false) && crate::combat_watch::runs_here_now(parried) == Some(true),
        switch_on: crate::solo_rules::live_parry_claims(),
        tripped: TRIPPED.load(Ordering::Relaxed),
    };
    if !combat::suppress(gate) {
        return false;
    }
    let left = Left {
        peer,
        enemy: peek::<u64>(parried + CHR_HANDLE),
        anim: crate::combat_watch::anim_now(parried),
        copy_anim: crate::combat_watch::anim_now(parrier),
        force: at_force_parry_block,
    };
    match LEFT.try_lock() {
        Ok(mut l) if l.len() < QUEUE_MAX => l.push(left),
        _ => {
            LOST.fetch_add(1, Ordering::Relaxed);
        }
    }
    true
}

/// The apply hook's body (the receive's entry, the ChrNetwork task's thread): every pending claim applied or refused.
fn on_receive() {
    let tid = crate::combat_watch::thread_id_now();
    let _ = THREAD_RECEIVE.compare_exchange(0, tid, Ordering::Relaxed, Ordering::Relaxed);
    if PENDING_COUNT.load(Ordering::Relaxed) == 0 {
        return;
    }
    let pending = match PENDING.try_lock() {
        Ok(mut q) => {
            PENDING_COUNT.store(0, Ordering::Relaxed);
            std::mem::take(&mut *q)
        }
        Err(_) => return,
    };
    let base = BASE.load(Ordering::Relaxed);
    let now = crate::net_watch::mono_ms();
    let mut done = Vec::with_capacity(pending.len());
    for p in pending {
        let d = catch_unwind(AssertUnwindSafe(|| apply_one(base, &p, now))).unwrap_or(Done::Refused(Refuse::ApplyUnsafe));
        if matches!(d, Done::Applied { .. }) {
            let _ = THREAD_APPLY.compare_exchange(0, tid, Ordering::Relaxed, Ordering::Relaxed);
        }
        done.push((p, d));
    }
    match RESULTS.lock() {
        Ok(mut r) => {
            for x in done {
                if r.len() < QUEUE_MAX * 2 {
                    r.push(x);
                } else {
                    LOST.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        Err(_) => {
            LOST.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// The apply point's own reads of one claim (the tick made them too; the enemy may have changed since).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ApplyReads {
    age_ms: u64,
    on: bool,
    /// The enemy's class: `Some(false)` a non-player character.
    enemy: Option<bool>,
    runs_here: Option<bool>,
    hp: i32,
    throw: u8,
    latched: bool,
    marked: bool,
    copy_ok: bool,
    module_ok: bool,
}

/// The checks the apply point makes itself (pure): a stale queue entry, the switch, then the reads in decision 4's order.
fn apply_check(a: ApplyReads) -> Result<(), Refuse> {
    if a.age_ms > combat::APPLY_STALE_MS {
        return Err(Refuse::ApplyLate);
    }
    if !a.on {
        return Err(Refuse::NotInSession);
    }
    if a.enemy != Some(false) {
        return Err(Refuse::Gone);
    }
    if a.runs_here != Some(true) {
        return Err(Refuse::NotRunHere);
    }
    if a.hp <= 0 {
        return Err(Refuse::Dead);
    }
    if combat::in_throw(a.throw) {
        return Err(Refuse::InThrow);
    }
    if a.latched {
        return Err(Refuse::AlreadyStaggered);
    }
    if a.marked {
        return Err(Refuse::AlreadyParried);
    }
    if !a.copy_ok {
        return Err(Refuse::ParrierNotHere);
    }
    if !a.module_ok {
        return Err(Refuse::ApplyUnsafe);
    }
    Ok(())
}

/// Runs the destructor on the damage struct when dropped (also on an unwind).
struct DamageStruct {
    buf: *mut u8,
    dtor: usize,
}

impl Drop for DamageStruct {
    fn drop(&mut self) {
        // SAFETY: the byte-checked destructor of the struct the byte-checked constructor built in this buffer.
        let dtor: extern "win64" fn(*mut u8) = unsafe { std::mem::transmute(self.dtor) };
        dtor(self.buf);
    }
}

#[repr(C, align(16))]
struct DamageBuf([u8; DAMAGE_SIZE]);

fn apply_one(base: usize, p: &Pending, now: u64) -> Done {
    let enemy = crate::horse_watch::chr_by_handle(p.enemy).unwrap_or(0);
    let copy = crate::horse_watch::chr_by_handle(p.copy).unwrap_or(0);
    let main = crate::combat_watch::main_player_now();
    let modules = peek::<usize>(enemy + CHR_MODULES);
    let module = peek::<usize>(modules + MODULE_DAMAGE);
    let vtable = peek::<usize>(module);
    let flags = peek::<usize>(modules + MODULE_ACTION_FLAG);
    let module_ok = module >= 0x10000
        && flags >= 0x10000
        && peek::<usize>(module + DAMAGE_OWNER) == enemy
        && vtable == base + ENEMY_DAMAGE_VTABLE_OFFSET
        && peek::<usize>(vtable + SLOT7) == base + APPLY_HIT_FN_OFFSET
        && CALLS_OK.load(Ordering::Relaxed);
    let found = enemy != 0;
    let reads = ApplyReads {
        age_ms: now.saturating_sub(p.queued_mono),
        on: ON.load(Ordering::Relaxed) && crate::solo_rules::live_parry_claims(),
        enemy: if found { crate::combat_watch::is_player_chr(enemy) } else { None },
        runs_here: if found { crate::combat_watch::runs_here_now(enemy) } else { None },
        hp: if found { crate::claim_watch::hp_of(enemy) } else { 0 },
        throw: if found { crate::claim_watch::throw_of(enemy) } else { 0 },
        latched: flags >= 0x10000 && peek::<u32>(flags + ACTION_FLAG_LATCH) & LATCH_BIT != 0,
        marked: crate::combat_watch::marks(p.enemy).iter().any(|&(at, _)| at >= p.window_from_mono),
        copy_ok: copy != 0 && copy != main && crate::combat_watch::is_player_chr(copy) == Some(true),
        module_ok,
    };
    if let Err(r) = apply_check(reads) {
        return Done::Refused(r);
    }
    let play = crate::combat_watch::anim_now(enemy);
    let mut buf = DamageBuf([0; DAMAGE_SIZE]);
    let at = buf.0.as_mut_ptr();
    // SAFETY: the byte-checked constructor (rcx = a 16-aligned buffer of the struct's size on this stack frame), as the
    // force-parry block calls it.
    let ctor: extern "win64" fn(*mut u8) -> u64 = unsafe { std::mem::transmute(base + DAMAGE_CTOR_OFFSET) };
    ctor(at);
    let guard = DamageStruct { buf: at, dtor: base + DAMAGE_DTOR_OFFSET };
    // SAFETY: fields inside our own buffer: the kind and the two parry bytes, as the parry blocks write them.
    unsafe {
        (at.add(DAMAGE_KIND) as *mut u32).write_unaligned(DAMAGE_KIND_PARRY);
        (at.add(DAMAGE_PARRY_BYTES) as *mut u16).write_unaligned(0x0101);
    }
    // SAFETY: the enemy's damage module, checked above to be the enemy class whose slot 7 is the hit function; rdx =
    // this game's copy of the claimer (a player character found by its handle this frame), r8 = the struct.
    let slot7: extern "win64" fn(usize, usize, *mut u8) -> u64 = unsafe { std::mem::transmute(peek::<usize>(vtable + SLOT7)) };
    // Our own hit for combat_watch's hook on that function (cleared on the way out, an unwind included).
    struct Applying;
    impl Drop for Applying {
        fn drop(&mut self) {
            APPLYING_THREAD.store(0, Ordering::Relaxed);
        }
    }
    APPLYING_THREAD.store(crate::combat_watch::thread_id_now(), Ordering::Relaxed);
    let applying = Applying;
    slot7(module, copy, at);
    drop(applying);
    // docs/plans/2026-12-09b/05 (B, switch `parry_two_requests`): the parried copy's reaction over this game's own when
    // both are parried ids and differ (the game's own pending-reaction slot, before the per-frame consume reads it).
    let own = peek::<i32>(flags + ACTION_FLAG_REACTION);
    let state = peek::<u8>(flags + ACTION_FLAG_PARRY_STATE);
    let steps = combat::apply_steps(crate::solo_rules::live_parry_two_requests(), p.reaction);
    let picked = if steps.contains(&combat::ApplyStep::ClaimedReaction) {
        combat::reaction_pick(true, own, p.reaction)
    } else {
        combat::ReactionPick::Own
    };
    if let combat::ReactionPick::Claimed(id) = picked {
        // SAFETY: the enemy's action-flag module (checked non-null above); the slot the game's own request writes.
        unsafe { ((flags + ACTION_FLAG_REACTION) as *mut i32).write_volatile(id) };
    }
    // SAFETY: the enemy's action-flag module (checked non-null); the parry block sets the same bit right after slot 7.
    unsafe {
        let latch = (flags + ACTION_FLAG_LATCH) as *mut u32;
        latch.write_volatile(latch.read_volatile() | LATCH_BIT);
    }
    let reaction = peek::<i32>(flags + ACTION_FLAG_REACTION);
    drop(guard);
    crate::combat_watch::note_mark(p.enemy, now, true);
    Done::Applied { at_mono: now, play, reaction, own, state, picked }
}

/// Hook the parry test and the apply point, unless `parry_claims` is off in the switch file at start (then neither is
/// placed: build 24's code). The suppression is placed only with the apply point in (never one without the other).
pub fn install(base: usize, on_at_start: bool) {
    BASE.store(base, Ordering::Relaxed);
    if !on_at_start {
        log::info!("parry_sole: the parry test and the apply point not hooked (parry_claims off at start); claims stay log only this run");
        return;
    }
    let calls = code_reads(base + DAMAGE_CTOR_OFFSET, &DAMAGE_CTOR_PROLOGUE) && code_reads(base + DAMAGE_DTOR_OFFSET, &DAMAGE_DTOR_PROLOGUE);
    CALLS_OK.store(calls, Ordering::Relaxed);
    if !calls {
        log::warn!("parry_sole: the damage struct's constructor or destructor reads differently - nothing hooked");
        return;
    }
    let receive = base + RECEIVE_OFFSET;
    if !code_reads(receive, &RECEIVE_PROLOGUE) {
        log::warn!("parry_sole: the 0x0F receive reads differently at {receive:#x} - nothing hooked (no apply point, no suppression)");
        return;
    }
    // SAFETY: a byte-checked function entry with no relative operand in the stolen bytes; the callback calls the game's
    // own damage functions on the task's thread and returns with the registers untouched.
    let apply = unsafe {
        crate::hook::place_jmp_back(
            "parry_sole: RECEIVE_OFFSET",
            receive,
            move |_regs: *mut Registers| {
                let _ = catch_unwind(on_receive);
            },
            CallbackOption::None,
            HookFlags::empty(),
        )
    };
    match apply {
        Ok(h) => {
            std::mem::forget(h);
            APPLY_HOOKED.store(true, Ordering::Relaxed);
            log::info!(
                "parry_sole: the apply point hooked at {receive:#x} (the 0x0F receive, called every frame by the ChrNetwork task {:#x}, return {:#x})",
                base + RECEIVE_TASK_OFFSET,
                base + RECEIVE_TASK_RETURN_OFFSET
            );
        }
        Err(e) => {
            log::warn!("parry_sole: the apply point hook failed at {receive:#x}: {e:?} - no suppression either");
            return;
        }
    }
    let site = base + SLOT9_OFFSET;
    let slot9_everywhere = [CHR_DAMAGE_VTABLE_OFFSET, ENEMY_DAMAGE_VTABLE_OFFSET, PLAYER_DAMAGE_VTABLE_OFFSET]
        .iter()
        .all(|vt| peek::<usize>(base + vt + SLOT9) == site);
    if !slot9_everywhere {
        log::warn!("parry_sole: the damage modules' slot 9 is not the parry test at {site:#x} - not hooked (copy-parries stay vanilla)");
        return;
    }
    if !code_reads(site, &SLOT9_PROLOGUE) {
        log::warn!("parry_sole: the parry test reads differently at {site:#x} - not hooked (copy-parries stay vanilla)");
        return;
    }
    // SAFETY: a byte-verified function entry; the body forwards the three register arguments to the original.
    match unsafe { crate::hook::place_retn("parry_sole: enemy slot 9 (parry test)", site, slot9_gate, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            SLOT9_HOOKED.store(true, Ordering::Relaxed);
            log::info!(
                "parry_sole: the parry test hooked at {site:#x} (parry block {:#x}; force-parry block {:#x}: left to the partner too while force_parry_sole is on)",
                base + PARRY_TEST_SITE_RVAS[0],
                base + PARRY_TEST_SITE_RVAS[1]
            );
        }
        Err(e) => log::warn!("parry_sole: hooking the parry test failed: {e:?}"),
    }
}

struct State {
    lobby: bool,
    lines: LineBudget,
    threads_logged: [bool; 3],
    /// Review of plan 2026-12-08/05: the side channel was live at the last tick (its edges get one line each).
    link_live: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

/// Which copies the hook leaves to their partner (pure): those whose peer has the sole pair, at most [`COPIES_MAX`].
fn sole_copies(copies: &[(usize, u64)], sole: impl Fn(u64) -> bool) -> Vec<(usize, u64)> {
    copies.iter().copied().filter(|&(addr, peer)| addr >= 0x10000 && sole(peer)).take(COPIES_MAX).collect()
}

fn store_copies(list: &[(usize, u64)]) {
    for i in 0..COPIES_MAX {
        let (addr, peer) = list.get(i).copied().unwrap_or((0, 0));
        // The address cleared first, then the peer, then the address: a reader never pairs an address with another peer.
        SOLE_COPY[i].store(0, Ordering::Relaxed);
        SOLE_PEER[i].store(peer, Ordering::Relaxed);
        SOLE_COPY[i].store(addr, Ordering::Relaxed);
    }
}

/// Per frame on the game thread (`features/session_actions.rs`): the snapshot the hook reads, the session end (the
/// breaker resets), the lines.
pub(crate) fn tick() {
    let _ = catch_unwind(work);
}

fn work() {
    let Ok(mut g) = STATE.try_lock() else { return };
    let st = g.get_or_insert_with(|| State {
        lobby: false,
        lines: LineBudget::new(combat::CLAIM_LINES_PER_SECOND, combat::CLAIM_LINES_MAX),
        threads_logged: [false; 3],
        link_live: true,
    });
    let (lobby, world) = crate::partner_motion::session_flags();
    if !lobby {
        if st.lobby {
            // The session ended: the breaker and the snapshot start again with the next one.
            TRIPPED.store(false, Ordering::Relaxed);
            ON.store(false, Ordering::Relaxed);
            store_copies(&[]);
            set_fast_poll(false);
            if let Ok(mut q) = PENDING.try_lock() {
                q.clear();
                PENDING_COUNT.store(0, Ordering::Relaxed);
            }
            // Spec 2026-12-09/04: nothing waits for a claim past the session.
            if let Ok(mut w) = FORCE_WAIT.try_lock() {
                w.clear();
            }
            if let Ok(mut c) = CLAIMS_SEEN.try_lock() {
                c.clear();
            }
            st.lines.new_scope();
            st.link_live = true;
        }
        st.lobby = false;
        return;
    }
    st.lobby = true;
    // Review of plan 2026-12-08/05: a silent or lost side channel cannot carry the claims; the suppression ends at once
    // (the plan's failure path), not when the hello goes stale 90 s later.
    let link_live = combat::sole_link_live(crate::coop::is_linked(), crate::coop::heard_ago_ms());
    if link_live != st.link_live {
        st.link_live = link_live;
        if crate::combat_caps::any_sole() {
            if link_live {
                log::info!("combat: one parry verdict: the side channel is heard again; copy-parries are left to the partner again");
            } else {
                log::info!(
                    "combat: one parry verdict: the side channel is silent or lost (nothing heard for {} ms); copy-parries are vanilla until it is heard",
                    combat::LINK_FRESH_MS
                );
            }
        }
    }
    let on = SLOT9_HOOKED.load(Ordering::Relaxed)
        && world
        && link_live
        && crate::solo_rules::live_parry_claims()
        && !TRIPPED.load(Ordering::Relaxed)
        && crate::combat_caps::own_offers_sole();
    let copies: Vec<(usize, u64)> =
        if on { crate::show_players::copy_views().iter().map(|c| (c.addr, c.steam_id)).collect() } else { Vec::new() };
    store_copies(&sole_copies(&copies, crate::combat_caps::sole_with));
    ON.store(on, Ordering::Relaxed);
    let tick_thread = crate::combat_watch::thread_id_now();
    for (i, (what, slot)) in [("the parry test (slot 9)", &THREAD_SLOT9), ("the 0x0F receive", &THREAD_RECEIVE), ("the first apply", &THREAD_APPLY)]
        .into_iter()
        .enumerate()
    {
        let id = slot.load(Ordering::Relaxed);
        if id != 0 && !st.threads_logged[i] {
            st.threads_logged[i] = true;
            log::info!("parry_sole: thread of {what} = {id} (the game tick's: {tick_thread})");
        }
    }
    let left = LEFT.try_lock().map(|mut l| std::mem::take(&mut *l)).unwrap_or_default();
    let now = crate::net_watch::mono_ms();
    for l in left {
        if l.force {
            // Spec 2026-12-09/04: its line waits for the partner's claim (or 1500 ms without one).
            if let Ok(mut w) = FORCE_WAIT.try_lock() {
                if w.len() >= FORCE_WAIT_MAX {
                    w.remove(0);
                    LOST.fetch_add(1, Ordering::Relaxed);
                }
                w.push((l, now));
            }
            continue;
        }
        if st.lines.take(now) == EventStep::Write {
            log::info!(
                "combat: copy parry left to {} (enemy {:#x}, anim {} ({} ms in), copy parry anim {} age {} ms)",
                peer_tag(l.peer),
                l.enemy,
                l.anim.0,
                l.anim.1,
                l.copy_anim.0,
                l.copy_anim.1
            );
        }
    }
    force_lines(st, now);
    let lost = LOST.swap(0, Ordering::Relaxed);
    if lost != 0 && st.lines.take(now) == EventStep::Write {
        log::info!("combat: one parry verdict: {lost} hook records or applies lost (a busy or full queue)");
    }
}

/// Spec 2026-12-09/04: claim_watch received a sole claim from `peer` for `enemy` (game thread), for the force line.
pub(crate) fn claim_seen(peer: u64, enemy: u64) {
    let now = crate::net_watch::mono_ms();
    if let Ok(mut c) = CLAIMS_SEEN.try_lock() {
        c.retain(|(_, _, at)| now.saturating_sub(*at) <= combat::FORCE_CLAIM_WAIT_MS * 2);
        if c.len() >= CLAIMS_SEEN_MAX {
            c.remove(0);
        }
        c.push((peer, enemy, now));
    }
}

/// Spec 2026-12-09/04: each force parry left to a partner gets its line once its claim arrived or 1500 ms passed
/// (the LEFT budget), and is counted in claim_watch's record summary.
fn force_lines(st: &mut State, now: u64) {
    let claims = CLAIMS_SEEN.try_lock().map(|c| c.clone()).unwrap_or_default();
    let Ok(mut w) = FORCE_WAIT.try_lock() else { return };
    let mut done = Vec::new();
    w.retain(|(l, at)| match combat::force_claim(*at, l.peer, l.enemy, &claims, now) {
        ForceClaim::Waiting => true,
        c => {
            done.push((*l, c));
            false
        }
    });
    drop(w);
    for (l, c) in done {
        crate::claim_watch::note_force_left(matches!(c, ForceClaim::Arrived(_)));
        if st.lines.take(now) == EventStep::Write {
            log::info!(
                "combat: force parry left to {} (enemy {:#x}, anim {} ({} ms in), copy parry anim {} age {} ms); {}",
                peer_tag(l.peer),
                l.enemy,
                l.anim.0,
                l.anim.1,
                l.copy_anim.0,
                l.copy_anim.1,
                combat::force_claim_words(c)
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The hooks move whole instructions and at least a far jump's 14 bytes; the parry block is the suppressed site.
    #[test]
    fn the_stolen_bytes_cover_a_far_jump_and_the_parry_block_is_the_first_site() {
        assert!(SLOT9_PROLOGUE.len() >= 14 && RECEIVE_PROLOGUE.len() >= 14);
        assert_eq!(PARRY_TEST_SITE_RVAS[0], 0x44_b53b);
        assert_eq!(SLOT9_OFFSET, 0x44_4e30);
        assert_eq!(APPLY_HIT_FN_OFFSET, 0x44_5650);
        assert_ne!(CHR_DAMAGE_VTABLE_OFFSET, PLAYER_DAMAGE_VTABLE_OFFSET);
        assert_eq!(std::mem::align_of::<DamageBuf>(), 16);
        assert_eq!(std::mem::size_of::<DamageBuf>(), DAMAGE_SIZE);
        assert_eq!(<Slot9Fn as crate::hook::Arity>::ARGS, 3);
        assert_eq!(crate::hook::retn_forwards("parry_sole: enemy slot 9 (parry test)"), Some(<Slot9Fn as crate::hook::Arity>::ARGS));
    }

    fn reads() -> ApplyReads {
        ApplyReads {
            age_ms: 0,
            on: true,
            enemy: Some(false),
            runs_here: Some(true),
            hp: 100,
            throw: 0,
            latched: false,
            marked: false,
            copy_ok: true,
            module_ok: true,
        }
    }

    /// The apply point's own checks, in decision 4's order; a stale entry is `not applied in time`.
    #[test]
    fn the_apply_point_checks_again_in_order() {
        assert_eq!(apply_check(reads()), Ok(()));
        let cases = [
            (ApplyReads { age_ms: combat::APPLY_STALE_MS + 1, ..reads() }, Refuse::ApplyLate),
            (ApplyReads { on: false, ..reads() }, Refuse::NotInSession),
            (ApplyReads { enemy: Some(true), ..reads() }, Refuse::Gone),
            (ApplyReads { enemy: None, ..reads() }, Refuse::Gone),
            (ApplyReads { runs_here: None, ..reads() }, Refuse::NotRunHere),
            (ApplyReads { hp: 0, ..reads() }, Refuse::Dead),
            (ApplyReads { throw: 4, ..reads() }, Refuse::InThrow),
            (ApplyReads { latched: true, ..reads() }, Refuse::AlreadyStaggered),
            (ApplyReads { marked: true, ..reads() }, Refuse::AlreadyParried),
            (ApplyReads { copy_ok: false, ..reads() }, Refuse::ParrierNotHere),
            (ApplyReads { module_ok: false, ..reads() }, Refuse::ApplyUnsafe),
        ];
        for (r, why) in cases {
            assert_eq!(apply_check(r), Err(why), "{r:?}");
        }
        assert_eq!(apply_check(ApplyReads { age_ms: combat::APPLY_STALE_MS, ..reads() }), Ok(()));
    }

    /// Only copies whose peer has the sole pair go into the hook's snapshot, at most eight.
    #[test]
    fn the_snapshot_holds_only_sole_copies() {
        let copies = [(0x2000_0000, 1), (0x2000_1000, 2), (0, 3)];
        assert_eq!(sole_copies(&copies, |p| p == 2), vec![(0x2000_1000, 2)]);
        assert!(sole_copies(&copies, |_| false).is_empty());
        let many: Vec<(usize, u64)> = (0..12).map(|i| (0x3000_0000 + i * 0x1000, i as u64)).collect();
        assert_eq!(sole_copies(&many, |_| true).len(), COPIES_MAX);
        assert_eq!(sole_copies(&copies, |_| true).len(), 2, "a null address is never kept");
    }

    /// Review of plan 2026-12-08/05: only a full queue refuses (its own words); our apply's thread flag is per thread.
    #[test]
    fn a_claim_is_refused_only_by_a_full_queue() {
        let p = Pending { peer: 1, boot: 2, seq: 3, enemy: 4, copy: 5, reaction: None, queued_mono: 6, window_from_mono: 7 };
        let mut q = Vec::new();
        for _ in 0..QUEUE_MAX {
            assert_eq!(push_pending(&mut q, p), Ok(()));
        }
        assert_eq!(push_pending(&mut q, p), Err(NotQueued::Full));
        assert_eq!(q.len(), QUEUE_MAX);
        assert!(NotQueued::Full.words().contains("full"));
        assert!(!applying_on(0));
        APPLYING_THREAD.store(42, Ordering::Relaxed);
        assert!(applying_on(42) && !applying_on(43));
        APPLYING_THREAD.store(0, Ordering::Relaxed);
        assert!(!applying_on(42));
    }

    #[test]
    fn the_driver_polls_every_8_ms_only_when_asked() {
        let normal = std::time::Duration::from_millis(100);
        set_fast_poll(false);
        assert_eq!(poll_interval(normal), normal);
        set_fast_poll(true);
        assert_eq!(poll_interval(normal), std::time::Duration::from_millis(8));
        set_fast_poll(false);
    }
}
