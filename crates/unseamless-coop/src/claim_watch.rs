//! Fork (2026-12-07, docs/plans/2026-12-07/04-parry-claims-dry-run.md, PORT item 140): parry claim logging, log only
//! (live switch `parry_claim_watch`).
//!
//! When this game's main player parries its copy of an enemy another game runs (spec 01's P1, told here by
//! `combat_watch`'s tick through [`on_parry`]), that is a claim: one line on the shared clock, and, when spec 05's fast
//! claim is not in use with that peer but the peer's combat hello offers claim logging (spec 02's `claim_log_peer`), a
//! side-channel claim word (progress kind [`KIND_PARRY_CLAIM`]) with the same values. The owner logs what spec 05's
//! state checks **would** have done with it (`would apply` / `would refuse ({why})`; nothing is ever applied from a word),
//! the lead (T minus the time its real enemy was at the same point of the same animation, from its record), its own
//! parries of that enemy, the hits that enemy landed since the claimed play began, and the boss's AI target, and answers
//! with an answer word (progress kind [`KIND_PARRY_ANSWER`]); the parrier logs the answer, `no answer` after 3 s (and a
//! later answer as late), its copy's animations 500 ms around the claim (a hitch shows), and a riposte (0x12) sent
//! within 3 s after (with a riposte word so the owner can log the 0x12's lead against its stagger's age). No outcome depends on any logged number.
//!
//! The record: while a peer takes claims, every frame one entry per enemy for the fight's bosses and the nearest active
//! non-player characters within 20 m of any player (at most 16 in all, the list renewed every 0.5 s by a walk of the
//! character sets): shared ms, animation id and time into it, `parryable`, the parried latch, the throw node's state.
//! Copies are recorded too (the parrier's copy line needs them).
//!
//! Inputs from other copies of the build 24 batch (wired at the merge): spec 01's `combat_watch` tick calls [`on_parry`]
//! for every P1 parry and [`on_hit`] for every hit an enemy lands, its "runs here" read answers [`runs_here`], and the
//! fix batch's `boss_watch::target_now` answers [`boss_target`]. With `combat_watch` off or its hooks not in, nothing
//! calls the two inputs, the hello never offers claim logging (it needs the hit hook), and this module only keeps its
//! state empty.
//!
//! Threads: the tick, the progress dispatch and the two inputs run on the game thread; net_trace's send hook and
//! per-member read may run elsewhere and only push a 0x12's time into a `try_lock`ed list, and only while a claim is open
//! ([`WATCHING`]). No player-visible message; lines are budgeted per fight / load (4 a second, 300 a scope).
//!
//! One parry verdict (docs/plans/2026-12-08/05-one-parry-verdict.md, PORT item 147; live switch `parry_claims`): with a
//! peer whose hello offers `PARRY_SOLE` (and this game offering it), a claim word is no longer a would. The owner
//! drops a repeat by (peer, boot, seq), refuses by decision 4 (the state checks, "already parried" by the parry marks
//! since the record's last rising edge of bit 10 at or before T, "scripted" by the enemy's base-layer play) and queues
//! the apply for parry_sole's apply point; the answer word carries `applied` or `refused ({why})`. After an apply it
//! watches the enemy for 10 frames for its parried reaction (a new play) and, during that play, bit 10 and parry marks;
//! the [`combat::Breaker`] trips on two applies in a row with no reaction or on a mark inside our stagger. Overlays
//! (R3's fallback) are learned from the record: a play that starts within 80 ms after a hit on that enemy type on each
//! of its first 3 starts. Without the pair (a build 24 peer, the switch off, the breaker tripped) everything is build
//! 24's dry run.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use eldenring::cs::{CSChrActionFlagModule, CSChrDataModule, CSThrowNode, ChrIns, ChrInsModuleContainer, WorldChrMan};
use fromsoftware_shared::Subclass;
use unseamless_core::combat::{
    self, Answer, BossSeen, Breaker, Carrier, Delays, EnemyState, Entry, FastClaim, LineBudget, OwnParries, OwnerLine, Outcome,
    Overlays, RecordCounts, Refuse, RiposteNote, Ring, SeenClaims, Victim,
};
use unseamless_core::diagnostics::peer_tag;
use unseamless_core::motion::EventStep;

/// The side-channel claim word (and the parrier's riposte word), log only (README "Shared numbers": 49; build 23 logs
/// it as an unknown kind, but it is sent only to a game whose hello offers claim logging).
pub(crate) const KIND_PARRY_CLAIM: u8 = 49;
/// The owner's answer word, log only (50).
pub(crate) const KIND_PARRY_ANSWER: u8 = 50;

/// The parried latch in the action-flag module (static, 2.7.2.0: the parry block tests bit 4 of +0x214 before a parry
/// and sets it right after the parried character's slot 7, `0x14044B51B` / `0x14044B570`; not charted by the SDK).
const ACTION_FLAG_LATCH: usize = 0x214;
const LATCH_BIT: u32 = 0x10;
/// `parryable`: bit 10 of the action-flag module's modifier flags (the SDK's `ChrActionModifiersFlags`; the parry block
/// reads the same bit, `0x14044B4D5`).
const PARRYABLE_BIT: u64 = 1 << 10;
/// The character's network handle (the SDK's `field_ins_handle`, as `boss_rules` and `horse_watch` key characters).
const CHR_HANDLE: usize = 0x8;
/// The throw module (the SDK's `ChrInsModuleContainer::throw`) and its node pointer (after the vtable and the owner).
const THROW_NODE: usize = 0x10;

/// The 0x12 message (a throw start, PairAnimStateUpdate).
const KIND_THROW: u8 = 0x12;
/// Inbox and throw list sizes (more are lost and counted).
const INBOX_MAX: usize = 64;
/// Review of plan 2026-12-08/05: the overlay learner's hit records never take the inbox's last slots (kept for the
/// parries, claims and answers); one record per enemy waits at a time (the newest hit).
const INBOX_HIT_TAKEN_MAX: usize = INBOX_MAX - 16;
const THROWS_MAX: usize = 16;
/// Open claims kept at most (each is done within a few seconds).
const OPEN_MAX: usize = 32;
/// Cross review of build 24: a claim whose `no answer` line was written stays findable this long after the parry, so a
/// slow answer (a load or a link hitch on the owner) is logged as late instead of dropped without a line.
const LATE_ANSWER_MS: u64 = 15_000;
/// An own parry counts as the owner's stagger of a claim when it is this close to T (ms).
const OWN_STAGGER_NEAR_MS: u64 = 1_000;
/// Rings kept at most (the record's candidates and enemies that landed a hit lately).
const RINGS_MAX: usize = 32;
/// Plan 2026-12-08/05: enemies whose ever-parryable plays are kept, and plays per enemy, at most.
const PARRYABLE_ENEMIES_MAX: usize = 64;
const PARRYABLE_PLAYS_MAX: usize = 32;
/// A stagger play is watched at most this long (ms).
const STAGGER_WATCH_MS: u64 = 5_000;
/// A queued apply with no result after this long is answered `not applied in time` (ms).
const APPLY_RESULT_WAIT_MS: u64 = combat::APPLY_STALE_MS + 1_000;
/// The claimer counts its own hits until this long after an `applied` answer (ms).
const OWN_HITS_AFTER_MS: u64 = 1_000;
/// The carrier delay line's period in fights (ms).
const DELAYS_EVERY_MS: u64 = 60_000;

/// A 0x12 was sent or read while a claim was open (any thread).
static THROWS: Mutex<Vec<(bool, u64, u64)>> = Mutex::new(Vec::new());
/// A claim (sent or received) is open: net_trace hands over 0x12s only then.
static WATCHING: AtomicBool = AtomicBool::new(false);
/// Inputs lost (a busy or full list), told in the next line that has room.
static LOST: AtomicU32 = AtomicU32::new(0);

/// A parry the game's parry test fired (spec 01's P1, as its hook read it).
#[derive(Debug, Clone, Copy)]
pub(crate) struct ParrySeen {
    /// When the hook saw it (`net_watch::mono_ms`).
    pub at_mono_ms: u64,
    /// The parrier is this game's main player.
    pub parrier_main: bool,
    pub parried_handle: u64,
    pub parried_present: bool,
    pub parried_player: bool,
    /// Whether this game runs the parried character (spec 01's research 5 read; `None` = unknown).
    pub parried_runs_here: Option<bool>,
    /// The parried character's animation and time into it (ms), read in the hook.
    pub parried_anim: (i32, u32),
    /// docs/plans/2026-12-09b/05: the parried's pending reaction at the parry block's slot-7 entry (slot 9's request;
    /// 99999 when unread).
    pub parried_reaction: i32,
}

enum Input {
    Parry(ParrySeen),
    Hit { at_mono: u64, attacker: u64, victim: Victim },
    /// Plan 2026-12-08/05: a hit on an enemy (the overlay learner).
    HitTaken { at_mono: u64, handle: u64 },
    Claim { from: u64, claim: FastClaim, at_mono: u64 },
    Answer { from: u64, answer: Answer },
    Riposte { from: u64, note: RiposteNote },
}

static INBOX: Mutex<Vec<Input>> = Mutex::new(Vec::new());
/// Spec 2026-12-09/04: force parries parry_sole left to a partner, and how many a claim followed, since the last tick.
static FORCE_LEFT: AtomicU32 = AtomicU32::new(0);
static FORCE_CLAIMED: AtomicU32 = AtomicU32::new(0);

/// Spec 2026-12-09/04: parry_sole's tick resolved one force parry left to a partner (counted in the record summary).
pub(crate) fn note_force_left(claimed: bool) {
    FORCE_LEFT.fetch_add(1, Ordering::Relaxed);
    if claimed {
        FORCE_CLAIMED.fetch_add(1, Ordering::Relaxed);
    }
}

fn queue(input: Input) {
    match INBOX.try_lock() {
        Ok(mut q) => {
            if !admit(&mut q, input) {
                LOST.fetch_add(1, Ordering::Relaxed);
            }
        }
        _ => {
            LOST.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// One input into the inbox (pure): `false` when it is lost. A hit record for the overlay learner replaces the one
/// already waiting for that enemy and is kept out of the last slots, so hits on many enemies in one frame never push
/// out a parry, a claim or an answer.
fn admit(q: &mut Vec<Input>, input: Input) -> bool {
    if let Input::HitTaken { at_mono, handle } = input {
        if let Some(Input::HitTaken { at_mono: at, .. }) = q.iter_mut().find(|i| matches!(i, Input::HitTaken { handle: h, .. } if *h == handle)) {
            *at = (*at).max(at_mono);
            return true;
        }
        if q.len() >= INBOX_HIT_TAKEN_MAX {
            return false;
        }
    }
    if q.len() >= INBOX_MAX {
        return false;
    }
    q.push(input);
    true
}

/// From spec 01's `combat_watch` tick (game thread): every parry its P1 saw. A claim when [`combat::claimable`]; an own
/// parry of an enemy this game runs (by any parrier) is kept 2 s for the owner's line.
pub(crate) fn on_parry(p: ParrySeen) {
    if crate::solo_rules::live_parry_claim_watch() {
        queue(Input::Parry(p));
    }
}

/// From spec 01's `combat_watch` tick (game thread): a hit landed by `attacker` (not a player) on `victim`, for the
/// owner's "hits since the claimed play began".
pub(crate) fn on_hit(at_mono_ms: u64, attacker: u64, victim: Victim) {
    if crate::solo_rules::live_parry_claim_watch() && WATCHING_RECORD.load(Ordering::Relaxed) {
        queue(Input::Hit { at_mono: at_mono_ms, attacker, victim });
    }
}

/// From spec 01's `combat_watch` tick (game thread): a hit on the enemy `handle` (plan 2026-12-08/05's overlay learner).
pub(crate) fn on_hit_taken(at_mono_ms: u64, handle: u64) {
    // Only while a pair has one parry verdict (the learner serves its scripted rule and stagger watch alone).
    if crate::solo_rules::live_parry_claim_watch() && WATCHING_RECORD.load(Ordering::Relaxed) && crate::combat_caps::any_sole() {
        queue(Input::HitTaken { at_mono: at_mono_ms, handle });
    }
}

/// The record runs (a peer takes claims): hits are worth keeping.
static WATCHING_RECORD: AtomicBool = AtomicBool::new(false);

/// From flag_sync's progress dispatch (game thread): kind 49, a claim word or a riposte word from `from`.
pub(crate) fn on_claim_word(from: u64, who: &str) {
    if !crate::solo_rules::live_parry_claim_watch() {
        return;
    }
    if let Some(claim) = combat::parse_claim(who) {
        queue(Input::Claim { from, claim, at_mono: crate::net_watch::mono_ms() });
    } else if let Some(note) = combat::parse_riposte(who) {
        queue(Input::Riposte { from, note });
    }
}

/// From flag_sync's progress dispatch (game thread): kind 50, an answer word from `from`.
pub(crate) fn on_answer_word(from: u64, who: &str) {
    if !crate::solo_rules::live_parry_claim_watch() {
        return;
    }
    if let Some(answer) = combat::parse_answer(who) {
        queue(Input::Answer { from, answer });
    }
}

/// From net_trace's per-member send (inbound false) and read (inbound true) hooks, any thread: a 0x12 to or from `peer`,
/// kept only while a claim is open. A `try_lock` and a push; nothing else.
pub(crate) fn on_game_message(inbound: bool, peer: u64, kind: u32) {
    if (kind & 0xff) as u8 != KIND_THROW || !WATCHING.load(Ordering::Relaxed) {
        return;
    }
    match THROWS.try_lock() {
        Ok(mut t) if t.len() < THROWS_MAX => t.push((inbound, peer, crate::net_watch::mono_ms())),
        _ => {
            LOST.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// This game's boot id: random, drawn once (the claim's seq starts at 1 each start; the boot id keeps a restarted game's
/// seq 1 from looking like an old one).
pub(crate) fn boot_id() -> u32 {
    static BOOT: OnceLock<u32> = OnceLock::new();
    *BOOT.get_or_init(|| {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(crate::net_watch::mono_ms());
        h.finish() as u32
    })
}

/// Whether this game runs a character: spec 01's research 5 read (`combat_watch::runs_here_now`, wired at the build 24
/// merge); `None` = unknown (the owner's line names it unread, and nothing is claimed on an unknown owner).
fn runs_here(chr: usize) -> Option<bool> {
    crate::combat_watch::runs_here_now(chr)
}

/// The fight as `boss_watch` keeps it (cross review of build 24): its bosses through this player's own death and hold
/// in the fight ([`crate::boss_watch::fight_bosses`], the latch partner_motion's fight lines use). boss_rules'
/// `fight_on` / `fight_boss_handles` go off on the frame this player's HP reaches 0, which blanked the owner line's
/// boss target (and the record's boss order) exactly while a dead or held host's boss fights the guest on.
fn fight_bosses() -> Option<[u64; 3]> {
    crate::boss_watch::fight_bosses()
}

/// A fight boss's AI target as the fix batch's `boss_watch` last stored it (`boss_watch::target_now`, wired at the build
/// 24 merge): a peer copy is named by the Steam ID of the copy with that handle (`unknown` when no copy here has it);
/// `not read` with no stored read. `boss_watch`'s `Boss` keeps no read time, so the age is absent.
fn boss_target(handle: u64) -> (BossSeen, Option<u64>) {
    use unseamless_core::boss_target::Target;
    let Some((target, target_handle)) = crate::boss_watch::target_now(handle) else { return (BossSeen::NotRead, None) };
    let seen = match target {
        Target::ThisPlayer => BossSeen::ThisPlayer,
        Target::PeerCopy => crate::horse_watch::chr_by_handle(target_handle)
            .and_then(|chr| crate::show_players::copy_views().into_iter().find(|c| c.addr == chr))
            .map_or(BossSeen::Unknown, |c| BossSeen::PeerCopy(c.steam_id)),
        Target::Nothing => BossSeen::NoTarget,
        Target::Other => BossSeen::Other,
        Target::Unknown => BossSeen::Unknown,
    };
    (seen, None)
}

/// A claim this game made (the parrier).
struct Sent {
    claim: FastClaim,
    at_mono: u64,
    peer: Option<u64>,
    answered: bool,
    /// The `no answer` line was written (`answered` is set too): an answer that still comes is logged as late, once.
    timed_out: bool,
    copy_done: bool,
    /// The riposte: the 0x12 sent (mono, shared), its line written.
    riposte: Option<(u64, u64)>,
    riposte_done: bool,
    /// Plan 2026-12-08/05: the owner answered `applied` (mono ms of the answer), and the own-hits line was written.
    applied_at: Option<u64>,
    hits_done: bool,
}

/// Plan 2026-12-08/05: a sole claim queued for the apply point (the owner), waiting for its result.
struct SoleOpen {
    from: u64,
    claim: FastClaim,
    at_mono: u64,
    queued_mono: u64,
    queued_frame: u32,
    lead_ms: Option<i64>,
}

/// Plan 2026-12-08/05: an apply's enemy watched for its parried reaction and, during it, bit 10 and parry marks.
struct StaggerWatch {
    from: u64,
    claim: FastClaim,
    arrived_ms: u64,
    apply_frames: u32,
    play: (i32, u32),
    last_into: u32,
    reaction: i32,
    applied_mono: u64,
    frames: u32,
    /// The reaction's play and when it started (mono ms).
    stagger: Option<(i32, u64)>,
    bit10: u32,
    marks: usize,
}

/// A claim this game received (the owner).
struct Got {
    from: u64,
    claim: FastClaim,
    at_mono: u64,
    /// When this game's real enemy was staggered by it or by this game's own parry near T (shared ms), if known.
    stagger_from: Option<u64>,
    note: Option<RiposteNote>,
    riposte: Option<(u64, u64)>,
    riposte_done: bool,
}

struct State {
    lobby: bool,
    fight: bool,
    load_seq: u32,
    /// The budgets' scope is a boss fight (else a load), for the record summary's words.
    scope_fight: bool,
    claims: LineBudget,
    answers: LineBudget,
    /// The record's misses this scope (spec 04's "lead unknown, counted"), summed in one line at the scope's end.
    counts: RecordCounts,
    rings: HashMap<u64, Ring>,
    candidates: Vec<u64>,
    next_candidates: u64,
    own_parries: OwnParries,
    next_seq: u32,
    sent: Vec<Sent>,
    got: Vec<Got>,
    /// Plan 2026-12-08/05: received claims by (peer, boot, seq); overlays; enemy types; ever-parryable plays; the last
    /// hit on each enemy (shared ms); queued and watched applies; the breaker; the carrier delays; the frame count.
    seen: SeenClaims,
    overlays: Overlays,
    kinds: HashMap<u64, u32>,
    parryable_plays: HashMap<u64, Vec<i32>>,
    hit_taken: HashMap<u64, u64>,
    sole_open: Vec<SoleOpen>,
    watches: Vec<StaggerWatch>,
    breaker: Breaker,
    delays: Delays,
    delays_at: u64,
    frame: u32,
}

impl State {
    fn new() -> Self {
        State {
            lobby: false,
            fight: false,
            load_seq: 0,
            scope_fight: false,
            claims: LineBudget::new(combat::CLAIM_LINES_PER_SECOND, combat::CLAIM_LINES_MAX),
            answers: LineBudget::new(combat::CLAIM_LINES_PER_SECOND, combat::CLAIM_LINES_MAX),
            counts: RecordCounts::default(),
            rings: HashMap::new(),
            candidates: Vec::new(),
            next_candidates: 0,
            own_parries: OwnParries::default(),
            next_seq: 1,
            sent: Vec::new(),
            got: Vec::new(),
            seen: SeenClaims::default(),
            overlays: Overlays::default(),
            kinds: HashMap::new(),
            parryable_plays: HashMap::new(),
            hit_taken: HashMap::new(),
            sole_open: Vec::new(),
            watches: Vec::new(),
            breaker: Breaker::default(),
            delays: Delays::default(),
            delays_at: 0,
            frame: 0,
        }
    }

    /// The scope ends (a fight began, a load ended, the session ended or the switch went off): its record summary, once,
    /// when it received any claim.
    fn end_scope(&mut self) {
        if let Some(line) = self.counts.summary(if self.scope_fight { "fight" } else { "load" }) {
            log::info!("{line}");
        }
        self.counts = RecordCounts::default();
    }

    /// The session ended or the switch went off: nothing open, nothing recorded (the budgets and the seq stay).
    fn forget(&mut self) {
        self.end_scope();
        self.rings.clear();
        self.candidates.clear();
        self.own_parries.clear();
        self.sent.clear();
        self.got.clear();
        self.seen.clear();
        self.forget_enemies();
        self.sole_open.clear();
        self.watches.clear();
    }
}

impl State {
    /// Review of plan 2026-12-08/05: the per-enemy maps (types, ever-parryable plays, last hits) start again at each load
    /// and session end: handles are reused across loads, and the capped maps must take new enemies. The overlays are
    /// by enemy type and stay.
    fn forget_enemies(&mut self) {
        self.kinds.clear();
        self.parryable_plays.clear();
        self.hit_taken.clear();
    }
}

/// Room for `handle` in a capped per-enemy map (pure): present, or a free slot, or one taken from an enemy that is no
/// longer a candidate nor in `keep` (review: the maps filled up for good after 64 enemies).
fn room_for<V>(map: &mut HashMap<u64, V>, max: usize, handle: u64, keep: &[u64]) -> bool {
    if map.contains_key(&handle) || map.len() < max {
        return true;
    }
    match map.keys().copied().find(|h| !keep.contains(h)) {
        Some(old) => {
            map.remove(&old);
            true
        }
        None => false,
    }
}

/// Game thread only (this module's tick; the inputs go through [`INBOX`]).
static STATE: Mutex<Option<State>> = Mutex::new(None);

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass a character the game's own lookup or set gave this frame on the game thread, or one of its
    // modules read from it.
    unsafe { (addr as *const T).read_volatile() }
}

/// The shared-clock time of something seen at `at_mono` (ms), and whether the clock is the shared one.
fn shared_at(at_mono: u64) -> (u64, bool) {
    let (now, shared) = crate::net_watch::shared_clock_ms();
    (now.saturating_sub(crate::net_watch::mono_ms().saturating_sub(at_mono)), shared)
}

fn clock_words(shared: bool) -> &'static str {
    if shared { "shared clock" } else { "own clock" }
}

fn module(chr: usize, offset: usize) -> usize {
    peek::<usize>(peek::<usize>(chr + std::mem::offset_of!(ChrIns, modules)) + offset)
}

/// A character's current animation (id, ms into it), as partner_motion's B3 reads it.
fn anim_of(chr: usize) -> (i32, u32) {
    if module(chr, std::mem::offset_of!(ChrInsModuleContainer, time_act)) < 0x10000 {
        return (-1, 0);
    }
    // SAFETY: a character the game's lookup found this frame (game thread), its time-act module present.
    let c = unsafe { &*(chr as *const ChrIns) };
    let ta = &c.modules.time_act;
    let anim = &ta.anim_queue[(ta.read_idx as usize) % ta.anim_queue.len()];
    let into = if anim.play_time.is_finite() && anim.play_time >= 0.0 { (anim.play_time * 1000.0) as u32 } else { 0 };
    (anim.anim_id, into)
}

/// `parryable` and the parried latch, from the action-flag module.
fn flags_of(chr: usize) -> (bool, bool) {
    let flags = module(chr, std::mem::offset_of!(ChrInsModuleContainer, action_flag));
    if flags < 0x10000 {
        return (false, false);
    }
    let modifiers = peek::<u64>(flags + std::mem::offset_of!(CSChrActionFlagModule, action_modifiers_flags));
    (modifiers & PARRYABLE_BIT != 0, peek::<u32>(flags + ACTION_FLAG_LATCH) & LATCH_BIT != 0)
}

/// The throw node's state (raw; 0 when not read): 3/4 in a throw as thrower/thrown, 5/6 their death throws.
pub(crate) fn throw_of(chr: usize) -> u8 {
    let node = peek::<usize>(module(chr, std::mem::offset_of!(ChrInsModuleContainer, throw)) + THROW_NODE);
    if node < 0x10000 {
        return 0;
    }
    let state = peek::<u32>(node + std::mem::offset_of!(CSThrowNode, throw_state));
    u8::try_from(state).unwrap_or(0)
}

/// The enemy type (ChrIns `character_id`, e.g. 8000 for Torrent): the overlay learner's key.
fn kind_of(chr: usize) -> u32 {
    peek::<u32>(chr + std::mem::offset_of!(ChrIns, character_id))
}

pub(crate) fn hp_of(chr: usize) -> i32 {
    let data = module(chr, std::mem::offset_of!(ChrInsModuleContainer, data));
    if data < 0x10000 {
        return 0;
    }
    peek::<i32>(data + std::mem::offset_of!(CSChrDataModule, hp))
}

fn main_player() -> usize {
    crate::sdk::with_instance::<WorldChrMan, _>(|w| w.main_player.as_ref().map(|p| p.as_ptr() as usize).unwrap_or(0)).unwrap_or(0)
}

/// Per frame on the game thread (`features/session_actions.rs` `module_ticks`).
pub(crate) fn tick() {
    if catch_unwind(AssertUnwindSafe(work)).is_err() {
        // A panic (none expected): nothing stays open.
        WATCHING.store(false, Ordering::Relaxed);
        WATCHING_RECORD.store(false, Ordering::Relaxed);
        if let Ok(mut g) = STATE.try_lock() {
            *g = None;
        }
    }
}

fn work() {
    let inputs = INBOX.try_lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
    let throws = THROWS.try_lock().map(|mut t| std::mem::take(&mut *t)).unwrap_or_default();
    let Ok(mut g) = STATE.try_lock() else { return };
    let st = g.get_or_insert_with(State::new);
    let (lobby, world) = crate::partner_motion::session_flags();
    if !lobby || !crate::solo_rules::live_parry_claim_watch() {
        if st.lobby || !st.sent.is_empty() || !st.got.is_empty() {
            st.forget();
        }
        if !lobby {
            // Plan 2026-12-08/05: the breaker is per session (parry_sole resets its own flag at the session's end).
            st.breaker = Breaker::default();
        }
        st.lobby = lobby;
        WATCHING.store(false, Ordering::Relaxed);
        WATCHING_RECORD.store(false, Ordering::Relaxed);
        crate::parry_sole::set_fast_poll(false);
        return;
    }
    st.lobby = true;
    st.frame = st.frame.wrapping_add(1);
    let now = crate::net_watch::mono_ms();
    // The budgets' scopes: a boss fight, else a load (spec 01's rule, the fix batch's spec 11 lesson).
    let fight = fight_bosses().is_some();
    let load = crate::world_load::seq();
    if load != st.load_seq {
        st.forget_enemies();
    }
    if (fight && !st.fight) || load != st.load_seq {
        st.end_scope();
        st.scope_fight = fight;
        st.claims.new_scope();
        st.answers.new_scope();
    }
    st.fight = fight;
    st.load_seq = load;
    st.counts.force(FORCE_LEFT.swap(0, Ordering::Relaxed), FORCE_CLAIMED.swap(0, Ordering::Relaxed));
    let word_peer = crate::combat_caps::claim_log_peer();
    let fast_peer = crate::combat_caps::parry_apply_peer();
    // The record walks the character sets and reads characters: only with the main player active and no load of this
    // game (the guard every per-handle read already gets; protocol 6 alone does not rule a load out).
    let recording = record_runs(
        world,
        word_peer.is_some() || fast_peer.is_some(),
        crate::horse_watch::lookup_ready(),
        crate::join_speed::in_load(),
    );
    WATCHING_RECORD.store(recording, Ordering::Relaxed);
    if recording {
        record(st, now);
    } else if !st.rings.is_empty() || !st.candidates.is_empty() {
        st.rings.clear();
        st.candidates.clear();
        st.next_candidates = 0;
    }
    st.own_parries.forget(crate::net_watch::shared_clock_ms().0);
    for input in inputs {
        match input {
            Input::Parry(p) => parried(st, p, fast_peer, word_peer),
            Input::Hit { at_mono, attacker, victim } => {
                let (at, _) = shared_at(at_mono);
                if let Some(ring) = st.rings.get_mut(&attacker) {
                    ring.hit(at, victim);
                } else if st.rings.len() < RINGS_MAX {
                    st.rings.entry(attacker).or_default().hit(at, victim);
                }
            }
            Input::HitTaken { at_mono, handle } => {
                if room_for(&mut st.hit_taken, RINGS_MAX * 2, handle, &st.candidates) {
                    st.hit_taken.insert(handle, shared_at(at_mono).0);
                }
            }
            Input::Claim { from, claim, at_mono } => received(st, from, claim, Carrier::Word, at_mono, None),
            Input::Answer { from, answer } => answered(st, from, answer, now),
            Input::Riposte { from, note } => {
                if let Some(g) = st.got.iter_mut().find(|g| g.from == from && g.claim.boot == note.boot && g.claim.seq == note.seq) {
                    g.note = Some(note);
                }
            }
        }
    }
    for (inbound, peer, at_mono) in throws {
        throw_seen(st, inbound, peer, at_mono);
    }
    sole_results(st, now);
    stagger_watch(st, now);
    // The side-channel driver polls every 8 ms while a sole pair is in a fight or near a candidate enemy.
    crate::parry_sole::set_fast_poll(crate::combat_caps::any_sole() && (st.fight || !st.candidates.is_empty()));
    if st.fight && now >= st.delays_at {
        st.delays_at = now + DELAYS_EVERY_MS;
        if let Some((min, median, max, n)) = st.delays.take() {
            log::info!("combat: claim carrier delay this minute (arrival after T): min {min} ms, median {median} ms, max {max} ms ({n} claims)");
        }
    }
    timers(st, now);
    st.sent.retain(|s| {
        !(sent_done(s.copy_done, s.answered, s.timed_out, s.riposte_done, now.saturating_sub(s.at_mono)) && (s.applied_at.is_none() || s.hits_done))
    });
    st.got.retain(|g| !(g.riposte_done || now.saturating_sub(g.at_mono) > combat::RIPOSTE_MS + 2 * combat::RIPOSTE_WAIT_MS));
    WATCHING.store(!st.sent.is_empty() || !st.got.is_empty(), Ordering::Relaxed);
}

fn budget_line(budget: &mut LineBudget, what: &str, fight: bool, now: u64, text: impl FnOnce() -> String) {
    match budget.take(now) {
        EventStep::Write => {
            let lost = LOST.swap(0, Ordering::Relaxed);
            if lost == 0 {
                log::info!("{}", text());
            } else {
                log::info!("{} ({lost} inputs lost before it)", text());
            }
        }
        EventStep::Cap => {
            let (n, scope) = if budget.session_full() {
                (budget.session_max(), "session")
            } else {
                (budget.per_scope(), if fight { "fight" } else { "load" })
            };
            log::info!("combat: {what} lines: cap reached ({n}); nothing more this {scope}");
        }
        EventStep::Quiet | EventStep::FightCap { .. } => {}
    }
}

/// Whether a claim this game sent is done and goes (pure): its copy line written, answered (a timed-out one only after
/// [`LATE_ANSWER_MS`], so a late answer still finds it), and its riposte line written or the riposte's wait past.
fn sent_done(copy_done: bool, answered: bool, timed_out: bool, riposte_done: bool, age_ms: u64) -> bool {
    copy_done
        && answered
        && (!timed_out || age_ms > LATE_ANSWER_MS)
        && (riposte_done || age_ms > combat::RIPOSTE_MS + combat::RIPOSTE_WAIT_MS)
}

/// The parrier's line for an answer that came after its `no answer` line (pure).
fn late_answer_text(seq: u32, who: &str, outcome: &str, lead_ms: Option<i64>, after_ms: u64) -> String {
    let lead = lead_ms.map_or_else(|| "lead unknown".to_string(), |l| format!("lead {l} ms"));
    format!("combat: claim {seq} - {who} says {outcome} ({lead}), late: {after_ms} ms after the claim (after its no-answer line)")
}

/// Whether the record runs this frame (pure): in the world, a peer takes claims, the handle lookup can run (the main
/// player active) and this game is not in a load.
fn record_runs(world: bool, peer_takes_claims: bool, lookup_ready: bool, in_load: bool) -> bool {
    world && peer_takes_claims && lookup_ready && !in_load
}

/// Every frame while a peer takes claims: one entry per recorded enemy; the list renewed every 0.5 s.
fn record(st: &mut State, now: u64) {
    if now >= st.next_candidates {
        st.next_candidates = now + combat::CANDIDATES_EVERY_MS;
        let (list, past_cap) = candidates();
        st.candidates = list;
        st.counts.walk(past_cap);
        let keep = st.candidates.clone();
        st.rings.retain(|h, r| keep.contains(h) || !r.is_empty());
    }
    let (at, _) = crate::net_watch::shared_clock_ms();
    for &handle in &st.candidates {
        let Some(chr) = crate::horse_watch::chr_by_handle(handle) else { continue };
        let (anim, into_ms) = anim_of(chr);
        let (parryable, latched) = flags_of(chr);
        let entry = Entry { at_ms: at, anim, into_ms, parryable, latched, throw: throw_of(chr) };
        // Plan 2026-12-08/05: the enemy's type, the overlays (R3's fallback) and the plays ever seen with bit 10.
        let kind = kind_of(chr);
        if room_for(&mut st.kinds, RINGS_MAX * 2, handle, &st.candidates) {
            st.kinds.insert(handle, kind);
        }
        let prev = st.rings.get(&handle).and_then(|r| r.newest());
        if let Some(prev) = prev
            && (prev.anim != anim || into_ms < prev.into_ms)
        {
            // Review: a play a parry mark started (our applies' and vanilla parries' reactions) is never "after a hit".
            let start = at.saturating_sub(u64::from(into_ms));
            let marks: Vec<u64> = crate::combat_watch::marks(handle).iter().map(|&(m, _)| shared_at(m).0).collect();
            let last_hit = st.hit_taken.get(&handle).copied().filter(|_| !combat::parry_near_start(&marks, start));
            if st.overlays.start(kind, anim, start, last_hit) {
                log::info!("combat: overlay learned: {kind}, {anim}");
            }
        }
        if parryable && !st.overlays.is_overlay(kind, anim) {
            note_parryable(&mut st.parryable_plays, handle, anim, &st.candidates);
        }
        if !st.rings.contains_key(&handle) && st.rings.len() >= RINGS_MAX {
            // A candidate comes before a ring kept only for an enemy's hits (candidates are at most 16 of 32).
            let spare = st.rings.keys().copied().find(|h| !st.candidates.contains(h));
            match spare {
                Some(h) => {
                    st.rings.remove(&h);
                }
                None => continue,
            }
        }
        st.rings.entry(handle).or_default().push(entry);
    }
    for ring in st.rings.values_mut() {
        ring.forget(at);
    }
    st.rings.retain(|h, r| st.candidates.contains(h) || !r.is_empty());
}

/// The fight's bosses and the nearest active non-player characters within 20 m of any player (the player set: this
/// game's player and the copies), at most 16 in all; and how many enemies near the cap left out.
fn candidates() -> (Vec<u64>, u32) {
    let mut out: Vec<u64> = fight_bosses()
        .map(|b| b.into_iter().filter(|h| *h as u32 != u32::MAX).collect())
        .unwrap_or_default();
    let near = crate::sdk::with_instance::<WorldChrMan, _>(|w| {
        let mut players: Vec<(usize, (f32, f32, f32))> = Vec::new();
        let set = &w.player_chr_set;
        for i in 0..set.capacity as usize {
            // SAFETY: an index inside the set's entry array; plain reads of its pointer and load status (as a byte).
            let (chr, status) = unsafe {
                let entry = set.entries.as_ptr().add(i);
                (std::ptr::read(std::ptr::addr_of!((*entry).chr_ins)), std::ptr::read(std::ptr::addr_of!((*entry).chr_load_status).cast::<u8>()))
            };
            let Some(chr) = chr else { continue };
            if status != 4 {
                continue;
            }
            // SAFETY: an entry at the normal active status: its modules are wired.
            let p = unsafe { chr.as_ref() }.superclass().modules.physics.position;
            players.push((chr.as_ptr() as usize, (p.0, p.1, p.2)));
        }
        let reach = combat::RECORD_REACH_M * combat::RECORD_REACH_M;
        let mut near: Vec<(f32, u64)> = Vec::new();
        for set in w.chr_sets.iter().flatten() {
            for i in 0..set.capacity as usize {
                // SAFETY: as above.
                let (chr, status) = unsafe {
                    let entry = set.entries.as_ptr().add(i);
                    (std::ptr::read(std::ptr::addr_of!((*entry).chr_ins)), std::ptr::read(std::ptr::addr_of!((*entry).chr_load_status).cast::<u8>()))
                };
                let Some(chr) = chr else { continue };
                let addr = chr.as_ptr() as usize;
                if status != 4 || players.iter().any(|(a, _)| *a == addr) {
                    continue;
                }
                // SAFETY: as above.
                let c = unsafe { chr.as_ref() };
                if !c.chr_flags1c8.is_active() {
                    continue;
                }
                let p = c.modules.physics.position;
                let d = players
                    .iter()
                    .map(|(_, q)| (q.0 - p.0).powi(2) + (q.1 - p.1).powi(2) + (q.2 - p.2).powi(2))
                    .fold(f32::INFINITY, f32::min);
                if d <= reach {
                    near.push((d, peek::<u64>(addr + CHR_HANDLE)));
                }
            }
        }
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        near
    })
    .unwrap_or_default();
    let mut past_cap = 0u32;
    for (_, handle) in near {
        if out.contains(&handle) {
            continue;
        }
        if out.len() >= combat::RECORD_MAX {
            past_cap = past_cap.saturating_add(1);
            continue;
        }
        out.push(handle);
    }
    out.truncate(combat::RECORD_MAX);
    (out, past_cap)
}

/// Remember a play seen with bit 10 on an enemy (plan 2026-12-08/05's scripted rule), within the caps.
fn note_parryable(plays: &mut HashMap<u64, Vec<i32>>, handle: u64, anim: i32, keep: &[u64]) {
    if !room_for(plays, PARRYABLE_ENEMIES_MAX, handle, keep) {
        return;
    }
    let list = plays.entry(handle).or_default();
    if !list.contains(&anim) && list.len() < PARRYABLE_PLAYS_MAX {
        list.push(anim);
    }
}

/// A parry P1 saw: a claim when this game's main player parried a copy; an own parry of an enemy this game runs.
fn parried(st: &mut State, p: ParrySeen, fast_peer: Option<u64>, word_peer: Option<u64>) {
    let (t, shared) = shared_at(p.at_mono_ms);
    if p.parried_runs_here == Some(true) && p.parried_present && !p.parried_player {
        st.own_parries.add(p.parried_handle, t);
        return;
    }
    if !combat::claimable(p.parrier_main, p.parried_present, p.parried_player, p.parried_runs_here) {
        return;
    }
    let claim = FastClaim {
        boot: boot_id(),
        seq: st.next_seq,
        handle: p.parried_handle,
        at_ms: t,
        anim: p.parried_anim.0,
        into_ms: p.parried_anim.1,
        // docs/plans/2026-12-09b/05 (B): the copy's reaction rides along only when every other game reads `claim2`.
        reaction: claim_reaction(
            crate::solo_rules::live_parry_two_requests(),
            crate::combat_caps::every_peer_offers(combat::caps::PARRY_REACTION),
            p.parried_reaction,
        ),
    };
    st.next_seq = st.next_seq.wrapping_add(1).max(1);
    let (carrier, peer) = combat::carrier(fast_peer, word_peer);
    if carrier == Carrier::Word {
        crate::progress::report(KIND_PARRY_CLAIM, claim.seq, combat::claim_text(&claim));
    }
    // With spec 05's fast claim in use, its own send carries the claim (this spec sends no word).
    let to = peer.map_or_else(|| "nobody (no peer takes claims)".to_string(), peer_tag);
    let now = crate::net_watch::mono_ms();
    budget_line(&mut st.claims, "claim", st.fight, now, || {
        format!(
            "combat: claim {} {t} ms ({}) - parried enemy {:#x} (a copy) in anim {} ({} ms in); {} to {to}",
            claim.seq,
            clock_words(shared),
            claim.handle,
            claim.anim,
            claim.into_ms,
            carrier.words()
        )
    });
    if st.sent.len() >= OPEN_MAX {
        st.sent.remove(0);
    }
    st.sent.push(Sent {
        claim,
        at_mono: p.at_mono_ms,
        peer,
        answered: carrier == Carrier::Nobody,
        timed_out: false,
        copy_done: false,
        riposte: None,
        riposte_done: false,
        applied_at: None,
        hits_done: false,
    });
}

/// The reaction a claim carries (pure; docs/plans/2026-12-09b/05): the copy's pending reaction with the switch on, every
/// other game reading `claim2` and a reaction read; else none (a `claim1` word, build 26's).
fn claim_reaction(switch_on: bool, every_peer_reads: bool, read: i32) -> Option<i32> {
    (switch_on && every_peer_reads && read != combat::NO_REACTION).then_some(read)
}

/// The owner's state reads for a claim word (no game call but the guarded handle lookup), with the reads this build
/// does not make (set passing, named in the line when the would is `would apply`), and the enemy's animation now.
fn read_state(from: u64, handle: u64) -> (EnemyState, Vec<&'static str>, Option<(i32, u32)>) {
    let mut s = EnemyState::passing();
    let roster = crate::combat_caps::roster_now();
    if let Some(r) = &roster {
        s.in_session = r.contains(&from);
    }
    let (_, world) = crate::partner_motion::session_flags();
    s.loading = !world || crate::join_speed::loading() || crate::join_speed::in_load();
    let copies = crate::show_players::copy_views();
    s.parrier_here = copies.iter().any(|c| c.steam_id == from);
    let chr = crate::horse_watch::chr_by_handle(handle);
    s.resolves = chr.is_some();
    let mut arrival = None;
    let mut run_here_read = false;
    if let Some(chr) = chr {
        s.not_player = chr != main_player() && !copies.iter().any(|c| c.addr == chr);
        if let Some(r) = runs_here(chr) {
            s.runs_here = r;
            run_here_read = true;
        }
        s.alive = hp_of(chr) > 0;
        // A cutscene on this game is read; the enemy's own scripted transition is spec 05's research 6.
        s.scripted = crate::cutscene_watch::playing();
        s.in_throw = combat::THROW_STATES.contains(&throw_of(chr));
        s.latched = flags_of(chr).1;
        arrival = Some(anim_of(chr));
    }
    (s, unread_words(roster.is_some(), chr.is_some(), run_here_read), arrival)
}

/// The state checks this build does not read (left at [`EnemyState::passing`]), in spec 05's table order: every one is
/// named after `would apply`, so a would never reads as a check that was made. Always unread here: the apply task
/// (spec 05's), the enemy's dying and scripted transition, a pending reaction, the parried animation, the parrier copy's
/// hostility and the enemy's parried reaction (spec 05's research 6); the session and "run here" when not read.
fn unread_words(session_read: bool, resolved: bool, run_here_read: bool) -> Vec<&'static str> {
    let mut unread = Vec::new();
    if !session_read {
        unread.push("session");
    }
    unread.push("apply task");
    if resolved {
        if !run_here_read {
            unread.push("run here");
        }
        unread.extend(["dying", "boss script", "pending reaction", "parried anim"]);
    }
    unread.extend(["parrier hostile", "parried reaction"]);
    unread
}

/// Whether a claim word from `from` takes plan 2026-12-08/05's path: the pair has `PARRY_SOLE`, the switch is on, the
/// breaker has not tripped and the apply point is in.
fn sole_now(from: u64) -> bool {
    crate::combat_caps::sole_with(from)
        && crate::solo_rules::live_parry_claims()
        && !crate::parry_sole::tripped()
        && crate::parry_sole::apply_hooked()
}

/// A claim this game received: a repeat dropped; the sole path with a sole peer; else the would (or spec 05's outcome),
/// the line and the answer word.
fn received(st: &mut State, from: u64, claim: FastClaim, carrier: Carrier, at_mono: u64, outcome: Option<Outcome>) {
    let now = crate::net_watch::mono_ms();
    if !st.seen.first(from, claim.boot, claim.seq, now) {
        budget_line(&mut st.claims, "claim", st.fight, now, || {
            format!("combat: claim {} from {} again (the same boot and seq) - ignored", claim.seq, peer_tag(from))
        });
        return;
    }
    if st.fight {
        st.delays.add(shared_at(at_mono).0.saturating_sub(claim.at_ms));
    }
    if outcome.is_none() && sole_now(from) {
        sole_received(st, from, claim, at_mono);
        return;
    }
    let (state, unread, arrival) = read_state(from, claim.handle);
    let outcome = outcome.unwrap_or_else(|| combat::word_outcome(&state));
    let (arrived, _) = shared_at(at_mono);
    let ring = st.rings.get(&claim.handle);
    let lead_ms = ring.and_then(|r| r.lead(claim.anim, claim.into_ms, claim.at_ms));
    st.counts.claim(ring.is_some_and(|r| r.newest().is_some()), lead_ms.is_some());
    let own = st.own_parries.nearest(claim.handle, claim.at_ms);
    // Cross review of build 24: counted from the claimed play's start (the word arrives after the owner's enemy may have
    // moved on to its combo's next animation); the animation at arrival only when that play is not in the record.
    let (hits, hits_from_play) = ring.map_or((Default::default(), false), |r| r.claim_hits(claim.anim, claim.into_ms, claim.at_ms));
    let is_boss = fight_bosses().is_some_and(|b| b.contains(&claim.handle));
    let (seen, age) = if is_boss { boss_target(claim.handle) } else { (BossSeen::NotRead, None) };
    let line = OwnerLine {
        seq: claim.seq,
        from: peer_tag(from),
        carrier,
        handle: claim.handle,
        outcome,
        unread: if outcome == Outcome::WouldApply { unread } else { Vec::new() },
        lead_ms,
        record_anims: ring.map(|r| r.anims(4)),
        parryable: ring.and_then(|r| r.parryable_at(claim.anim, claim.into_ms, claim.at_ms)),
        arrival: arrival.or_else(|| ring.and_then(|r| r.newest()).map(|e| (e.anim, e.into_ms))),
        own_parry: combat::own_parry_words(own, claim.at_ms),
        hits,
        hits_from_play,
        boss: combat::boss_target_words(seen, age),
    };
    budget_line(&mut st.claims, "claim", st.fight, crate::net_watch::mono_ms(), || line.text());
    let answer = Answer { boot: claim.boot, seq: claim.seq, outcome, lead_ms };
    crate::progress::report(KIND_PARRY_ANSWER, claim.seq, combat::answer_text(&answer));
    let stagger_from = if outcome == Outcome::Applied {
        Some(arrived)
    } else {
        own.filter(|&at| at.abs_diff(claim.at_ms) <= OWN_STAGGER_NEAR_MS)
    };
    if st.got.len() >= OPEN_MAX {
        st.got.remove(0);
    }
    st.got.push(Got { from, claim, at_mono, stagger_from, note: None, riposte: None, riposte_done: false });
}

/// Plan 2026-12-08/05: a sole claim word. Decision 4's refusals answer at once; a claim that passes is queued for the
/// apply point (its answer follows the result, [`sole_results`]).
fn sole_received(st: &mut State, from: u64, claim: FastClaim, at_mono: u64) {
    let now = crate::net_watch::mono_ms();
    // Spec 2026-12-09/04: the force line of a parry left to this peer waits for this.
    crate::parry_sole::claim_seen(from, claim.handle);
    let (state, _, arrival) = read_state(from, claim.handle);
    let (now_shared, _) = crate::net_watch::shared_clock_ms();
    let ring = st.rings.get(&claim.handle);
    let edge = ring.and_then(|r| r.parry_window_start(claim.at_ms));
    let window = combat::window_from(edge, claim.at_ms);
    let marks: Vec<u64> = crate::combat_watch::marks(claim.handle).iter().map(|&(m, _)| shared_at(m).0).collect();
    let already = combat::already_parried(&marks, window, now_shared);
    let kind = st.kinds.get(&claim.handle).copied();
    let overlays = &st.overlays;
    let is_overlay = |a: i32| kind.is_some_and(|k| overlays.is_overlay(k, a));
    let base = ring.and_then(|r| r.newest_play(is_overlay)).or_else(|| arrival.map(|a| a.0).filter(|&a| !is_overlay(a)));
    let ever = st.parryable_plays.get(&claim.handle);
    let ever_parryable = |a: i32| ever.is_some_and(|e| e.contains(&a));
    let cutscene = crate::cutscene_watch::playing();
    let scripted = combat::scripted(cutscene, base, claim.anim, ever_parryable);
    let lead_ms = ring.and_then(|r| r.lead(claim.anim, claim.into_ms, claim.at_ms));
    let base_ever = base.is_some_and(ever_parryable);
    // Review: the claim's own age (arrival minus T on the shared clock): a word held through a side-channel stall or a
    // link repair is a plain miss, never a stagger of a later swing.
    let (arrived, shared) = shared_at(at_mono);
    let age = arrived.saturating_sub(claim.at_ms);
    let too_old = combat::claim_too_old(arrived, claim.at_ms, shared);
    let mut why_words: Option<String> = too_old.then(|| format!("arrived {age} ms after the parry (more than {} ms)", combat::CLAIM_MAX_AGE_MS));
    let mut check = if too_old { Err(Refuse::ApplyLate) } else { combat::sole_check(&state, already, scripted) };
    let copy = crate::show_players::copy_views().iter().find(|c| c.steam_id == from).map(|c| peek::<u64>(c.addr + CHR_HANDLE));
    if check.is_ok() {
        let pending = crate::parry_sole::Pending {
            peer: from,
            boot: claim.boot,
            seq: claim.seq,
            enemy: claim.handle,
            copy: copy.unwrap_or(0),
            reaction: claim.reaction,
            queued_mono: now,
            window_from_mono: now.saturating_sub(now_shared.saturating_sub(window)),
        };
        check = match copy {
            None | Some(0) => Err(Refuse::ParrierNotHere),
            Some(_) => crate::parry_sole::queue(pending).map_err(|e| {
                why_words = Some(e.words().to_string());
                Refuse::ApplyLate
            }),
        };
    }
    match check {
        Ok(()) => {
            if st.sole_open.len() >= OPEN_MAX {
                st.sole_open.remove(0);
            }
            st.sole_open.push(SoleOpen { from, claim, at_mono, queued_mono: now, queued_frame: st.frame, lead_ms });
        }
        Err(why) => {
            let fight = st.fight;
            budget_line(&mut st.claims, "claim", fight, now, || match &why_words {
                Some(words) => format!("combat: claim {} from {} refused ({}): {words}, enemy {:#x}", claim.seq, peer_tag(from), why.words(), claim.handle),
                None => sole_refused_text(claim.seq, &peer_tag(from), claim.handle, why, base, base_ever, cutscene, window, &marks),
            });
            answer(claim, Outcome::Refused(why), lead_ms);
        }
    }
}

/// The owner's line for a sole claim refused at the tick (pure).
#[allow(clippy::too_many_arguments)]
fn sole_refused_text(seq: u32, from: &str, handle: u64, why: Refuse, base: Option<i32>, base_ever: bool, cutscene: bool, window: u64, marks: &[u64]) -> String {
    match why {
        Refuse::Scripted => format!(
            "combat: claim {seq} refused scripted: play {} (parryable ever: {}) cutscene {} (from {from}, enemy {handle:#x})",
            base.map_or_else(|| "unknown".to_string(), |b| b.to_string()),
            if base_ever { "yes" } else { "no" },
            if cutscene { "y" } else { "n" }
        ),
        Refuse::AlreadyParried => format!(
            "combat: claim {seq} refused already parried: a parry mark at {} ms, the window from {window} ms (from {from}, enemy {handle:#x})",
            marks.iter().filter(|&&m| m >= window).min().copied().unwrap_or(0)
        ),
        _ => format!("combat: claim {seq} from {from} refused ({}): enemy {handle:#x}", why.words()),
    }
}

fn answer(claim: FastClaim, outcome: Outcome, lead_ms: Option<i64>) {
    let a = Answer { boot: claim.boot, seq: claim.seq, outcome, lead_ms };
    crate::progress::report(KIND_PARRY_ANSWER, claim.seq, combat::answer_text(&a));
}

/// Plan 2026-12-08/05: the apply point's results: the answer word, the stagger watch for an apply; a queued claim with no
/// result in time is answered `not applied in time`.
fn sole_results(st: &mut State, now: u64) {
    for (p, done) in crate::parry_sole::take_results() {
        let Some(i) = st.sole_open.iter().position(|o| o.from == p.peer && o.claim.boot == p.boot && o.claim.seq == p.seq) else {
            continue;
        };
        let o = st.sole_open.remove(i);
        match done {
            crate::parry_sole::Done::Applied { at_mono, play, reaction, own, state, picked } => {
                answer(o.claim, Outcome::Applied, o.lead_ms);
                // docs/plans/2026-12-09b/05: the reaction requests of this apply.
                let fight = st.fight;
                budget_line(&mut st.claims, "claim", fight, now, || reaction_text(o.claim.seq, own, state, o.claim.reaction, picked));
                if st.watches.len() >= OPEN_MAX {
                    st.watches.remove(0);
                }
                st.watches.push(StaggerWatch {
                    from: o.from,
                    claim: o.claim,
                    arrived_ms: shared_at(o.at_mono).0.saturating_sub(o.claim.at_ms),
                    apply_frames: st.frame.wrapping_sub(o.queued_frame),
                    play,
                    last_into: play.1,
                    reaction,
                    applied_mono: at_mono,
                    frames: 0,
                    stagger: None,
                    bit10: 0,
                    marks: 0,
                });
                // The riposte lines count the real stagger from the apply.
                if st.got.len() >= OPEN_MAX {
                    st.got.remove(0);
                }
                st.got.push(Got {
                    from: o.from,
                    claim: o.claim,
                    at_mono: o.at_mono,
                    stagger_from: Some(shared_at(at_mono).0),
                    note: None,
                    riposte: None,
                    riposte_done: false,
                });
            }
            crate::parry_sole::Done::Refused(why) => {
                answer(o.claim, Outcome::Refused(why), o.lead_ms);
                let fight = st.fight;
                budget_line(&mut st.claims, "claim", fight, now, || {
                    format!("combat: claim {} from {} refused at the apply point ({}): enemy {:#x}", o.claim.seq, peer_tag(o.from), why.words(), o.claim.handle)
                });
            }
        }
    }
    let late: Vec<SoleOpen> = {
        let (late, open): (Vec<SoleOpen>, Vec<SoleOpen>) =
            std::mem::take(&mut st.sole_open).into_iter().partition(|o| now.saturating_sub(o.queued_mono) > APPLY_RESULT_WAIT_MS);
        st.sole_open = open;
        late
    };
    for o in late {
        answer(o.claim, Outcome::Refused(Refuse::ApplyLate), o.lead_ms);
        let fight = st.fight;
        budget_line(&mut st.claims, "claim", fight, now, || {
            format!("combat: claim {} from {} refused (not applied in time): the apply point did not run", o.claim.seq, peer_tag(o.from))
        });
    }
}

/// The owner's reaction line of one applied claim (pure; docs/plans/2026-12-09b/05).
fn reaction_text(seq: u32, own: i32, state: u8, claimed: Option<i32>, picked: combat::ReactionPick) -> String {
    let claimed_words = claimed.map_or_else(|| "none (a claim1 word)".to_string(), |c| c.to_string());
    let used = match picked {
        combat::ReactionPick::Claimed(c) => format!("used the claimed {c}"),
        combat::ReactionPick::Own => "kept its own".to_string(),
    };
    format!(
        "combat: parry claim {seq} reaction requests: before bytes none (one request, research R1), after slot7 {own} (parry state {state}); claimed {claimed_words} -> {used}"
    )
}

/// Whether the enemy started a new play since the apply (pure): another animation that is not an overlay, or the same
/// one begun again.
fn new_play(play: i32, last_into: u32, anim: i32, into: u32, overlay: bool) -> bool {
    !overlay && (anim != play || into + combat::LEAD_MATCH_MS < last_into)
}

/// Plan 2026-12-08/05: every frame after an apply, the enemy's parried reaction (a new play within 10 frames) and,
/// during it, bit 10 and parry marks; the breaker's verdicts.
fn stagger_watch(st: &mut State, now: u64) {
    let fight = st.fight;
    let mut trips = Vec::new();
    let mut lines: Vec<String> = Vec::new();
    for w in st.watches.iter_mut() {
        w.frames = w.frames.saturating_add(1);
        let chr = crate::horse_watch::chr_by_handle(w.claim.handle);
        let (anim, into) = chr.map_or((-1, 0), anim_of);
        let overlay = st.kinds.get(&w.claim.handle).is_some_and(|&k| st.overlays.is_overlay(k, anim));
        let current = w.stagger;
        match current {
            None if chr.is_some() && new_play(w.play.0, w.last_into, anim, into, overlay) => {
                w.stagger = Some((anim, now));
                if let Some(t) = st.breaker.applied(true) {
                    trips.push(t);
                }
                lines.push(format!(
                    "combat: parry claim {} from {} applied: enemy {:#x}, play at apply {} ({} ms in), arrival {} ms after T, apply {} frames after arrival, pending reaction {}, stagger play {anim} after {} ms",
                    w.claim.seq,
                    peer_tag(w.from),
                    w.claim.handle,
                    w.play.0,
                    w.play.1,
                    w.arrived_ms,
                    w.apply_frames,
                    w.reaction,
                    now.saturating_sub(w.applied_mono)
                ));
            }
            None => {
                if !overlay && anim == w.play.0 {
                    w.last_into = into;
                }
                if w.frames >= combat::STAGGER_FRAMES {
                    w.stagger = Some((i32::MIN, now));
                    if let Some(t) = st.breaker.applied(false) {
                        trips.push(t);
                    }
                    lines.push(format!(
                        "combat: parry claim {} from {} applied: enemy {:#x}, play at apply {} ({} ms in), arrival {} ms after T, apply {} frames after arrival, pending reaction {}, no stagger within {} frames",
                        w.claim.seq,
                        peer_tag(w.from),
                        w.claim.handle,
                        w.play.0,
                        w.play.1,
                        w.arrived_ms,
                        w.apply_frames,
                        w.reaction,
                        combat::STAGGER_FRAMES
                    ));
                }
            }
            Some((i32::MIN, _)) => {}
            Some((stagger, since)) => {
                if anim == stagger && now.saturating_sub(since) < STAGGER_WATCH_MS {
                    if chr.is_some_and(|c| flags_of(c).0) {
                        w.bit10 = w.bit10.saturating_add(1);
                    }
                    let marks = crate::combat_watch::marks(w.claim.handle).iter().filter(|&&(at, ours)| !ours && at >= since).count();
                    if marks > w.marks {
                        w.marks = marks;
                        if let Some(t) = st.breaker.mark_in_stagger() {
                            trips.push(t);
                        }
                    }
                    continue;
                }
                lines.push(format!(
                    "combat: parry claim {} stagger play {stagger}: bit-10 frames {}, parry marks {} during it (expect 0)",
                    w.claim.seq, w.bit10, w.marks
                ));
                w.stagger = Some((i32::MIN, now));
            }
        }
    }
    st.watches.retain(|w| !matches!(w.stagger, Some((i32::MIN, _))));
    for line in lines {
        budget_line(&mut st.answers, "answer", fight, now, || line);
    }
    for t in trips {
        crate::parry_sole::trip(t);
    }
}

/// The owner's answer to one of this game's claims.
fn answered(st: &mut State, from: u64, a: Answer, now: u64) {
    let Some(s) = st.sent.iter_mut().find(|s| s.claim.boot == a.boot && s.claim.seq == a.seq && (!s.answered || s.timed_out)) else {
        return;
    };
    if s.timed_out {
        // Cross review of build 24: the answer came after the `no answer` line; logged once, so a slow answer is not read
        // as a lost claim.
        s.timed_out = false;
        let after = now.saturating_sub(s.at_mono);
        budget_line(&mut st.answers, "answer", st.fight, now, || late_answer_text(a.seq, &peer_tag(from), &a.outcome.words(), a.lead_ms, after));
        return;
    }
    s.answered = true;
    if a.outcome == Outcome::Applied {
        s.applied_at = Some(now);
    }
    let after = now.saturating_sub(s.at_mono);
    let lead = a.lead_ms.map_or_else(|| "lead unknown".to_string(), |l| format!("lead {l} ms"));
    budget_line(&mut st.answers, "answer", st.fight, now, || {
        format!("combat: claim {} - {} says {} ({lead}) after {after} ms", a.seq, peer_tag(from), a.outcome.words())
    });
}

/// The claimer's own hits by the enemy between its parry (T) and the stagger's arrival on its copy (the first animation
/// start on the copy after the answer, else the answer itself), as (own hits, the stagger seen).
fn own_hits_between(ring: &Ring, t: u64, answer_at: u64) -> (u32, Option<(i32, u64)>) {
    let stagger = ring.starts(answer_at.saturating_sub(combat::STAGGER_START_MS), answer_at + OWN_HITS_AFTER_MS).into_iter().next();
    let to = stagger.map_or(answer_at, |s| s.1);
    let own = ring.hits_since(t).own.saturating_sub(ring.hits_since(to.saturating_add(1)).own);
    (own, stagger)
}

/// A 0x12 sent by this game (a riposte after its claim) or read from a peer (after that peer's claim).
fn throw_seen(st: &mut State, inbound: bool, peer: u64, at_mono: u64) {
    let (at, _) = shared_at(at_mono);
    if inbound {
        // The latest claim from that peer whose T is before the read, within 3 s.
        let Some(g) = st
            .got
            .iter_mut()
            .filter(|g| g.from == peer && g.claim.at_ms <= at && at - g.claim.at_ms <= combat::RIPOSTE_MS)
            .max_by_key(|g| g.claim.at_ms)
        else {
            return;
        };
        if g.riposte.is_none() {
            g.riposte = Some((at_mono, at));
        }
        return;
    }
    let Some(s) = st
        .sent
        .iter_mut()
        .filter(|s| s.claim.at_ms <= at && at - s.claim.at_ms <= combat::RIPOSTE_MS)
        .max_by_key(|s| s.claim.at_ms)
    else {
        return;
    };
    if s.riposte.is_some() {
        return;
    }
    s.riposte = Some((at_mono, at));
    // The copy's stagger at the press, told to the owner for its line (a word, only to a peer that reads them).
    let age = st.rings.get(&s.claim.handle).and_then(|r| combat::stagger_age(&r.starts(s.claim.at_ms.saturating_sub(50), at), s.claim.at_ms, at));
    if crate::combat_caps::claim_log_peer().is_some() {
        let note = RiposteNote { boot: s.claim.boot, seq: s.claim.seq, copy_stagger_ms: age.map(|a| a.0), restarted: age.is_some_and(|a| a.1) };
        crate::progress::report(KIND_PARRY_CLAIM, s.claim.seq, combat::riposte_text(&note));
    }
}

/// The copy lines 500 ms after a claim, `no answer` after 3 s, and the riposte lines 1 s after the 0x12.
fn timers(st: &mut State, now: u64) {
    let fight = st.fight;
    for s in st.sent.iter_mut() {
        if !s.copy_done && now.saturating_sub(s.at_mono) >= combat::COPY_AROUND_MS {
            s.copy_done = true;
            let t = s.claim.at_ms;
            let around = st.rings.get(&s.claim.handle).map(|r| r.starts(t.saturating_sub(combat::COPY_AROUND_MS), t + combat::COPY_AROUND_MS));
            let words = match around {
                None => "not in the record".to_string(),
                Some(a) if a.is_empty() => "no change".to_string(),
                Some(a) => a
                    .iter()
                    .map(|&(id, at)| if at < t { format!("{id}@-{}", t - at) } else { format!("{id}@+{}", at - t) })
                    .collect::<Vec<_>>()
                    .join(" "),
            };
            budget_line(&mut st.claims, "claim", fight, now, || format!("combat: claim {} - copy anims around it: {words}", s.claim.seq));
        }
        if let Some(applied) = s.applied_at
            && !s.hits_done
            && now.saturating_sub(applied) >= OWN_HITS_AFTER_MS
        {
            s.hits_done = true;
            let t = s.claim.at_ms;
            let answer_at = shared_at(applied).0;
            let words = match st.rings.get(&s.claim.handle) {
                None => "unknown (not in the record)".to_string(),
                Some(ring) => match own_hits_between(ring, t, answer_at) {
                    (k, Some((anim, at))) => format!("{k} (stagger {anim} seen at T+{} ms)", at.saturating_sub(t)),
                    (k, None) => format!("{k} (no stagger seen: counted to the answer at T+{} ms)", answer_at.saturating_sub(t)),
                },
            };
            let seq = s.claim.seq;
            let handle = s.claim.handle;
            budget_line(&mut st.claims, "claim", fight, now, || {
                format!("combat: parry claim {seq} own hits by {handle:#x} between the parry and the stagger's arrival = {words}")
            });
        }
        if !s.answered && now.saturating_sub(s.at_mono) >= combat::ANSWER_WAIT_MS {
            s.answered = true;
            s.timed_out = true;
            let who = s.peer.map_or_else(|| "nobody".to_string(), peer_tag);
            budget_line(&mut st.answers, "answer", fight, now, || format!("combat: claim {} - no answer from {who} in 3 s", s.claim.seq));
        }
        if let Some((press_mono, press)) = s.riposte
            && !s.riposte_done
            && now.saturating_sub(press_mono) >= combat::RIPOSTE_WAIT_MS
        {
            s.riposte_done = true;
            let t = s.claim.at_ms;
            let ring = st.rings.get(&s.claim.handle);
            let starts = ring.map(|r| r.starts(t.saturating_sub(50), press + combat::RIPOSTE_WAIT_MS)).unwrap_or_default();
            let stagger = match combat::stagger_age(&starts, t, press) {
                Some((age, restarted)) => format!("own stagger {age} ms in{}", if restarted { "; copy stagger restarted" } else { "" }),
                None => "own stagger not seen".to_string(),
            };
            let next = next_words(ring, &starts, press);
            let seq = s.claim.seq;
            budget_line(&mut st.claims, "claim", fight, now, || {
                format!("combat: claim {seq} riposte: sent 0x12 {} ms after the claim; {stagger}; enemy anim next {next}", press.saturating_sub(t))
            });
        }
    }
    for g in st.got.iter_mut() {
        let Some((read_mono, read)) = g.riposte else { continue };
        if g.riposte_done || now.saturating_sub(read_mono) < combat::RIPOSTE_WAIT_MS {
            continue;
        }
        g.riposte_done = true;
        let t = g.claim.at_ms;
        let ring = st.rings.get(&g.claim.handle);
        let to = read + combat::RIPOSTE_WAIT_MS;
        let (stagger, real_age) = match g.stagger_from {
            Some(from) => {
                let starts = ring.map(|r| r.starts(from.saturating_sub(50), to)).unwrap_or_default();
                match combat::stagger_age(&starts, from, read) {
                    Some((age, _)) => (format!("real stagger {age} ms in"), Some(age)),
                    None => ("real stagger not seen".to_string(), None),
                }
            }
            None => ("real enemy not staggered".to_string(), None),
        };
        let lead = match (g.note.and_then(|n| n.copy_stagger_ms), real_age) {
            (Some(copy), Some(real)) => format!("lead against the stagger's age {} ms", combat::stagger_lead(copy, real)),
            (None, _) if g.note.is_none() => "lead against the stagger's age unknown (no riposte word)".to_string(),
            _ => "lead against the stagger's age unknown".to_string(),
        };
        let restarted = if g.note.is_some_and(|n| n.restarted) { "; copy stagger restarted" } else { "" };
        let starts = ring.map(|r| r.starts(read, to)).unwrap_or_default();
        let next = next_words(ring, &starts, read);
        let seq = g.claim.seq;
        budget_line(&mut st.claims, "claim", fight, now, || {
            format!("combat: claim {seq} riposte: read 0x12 {} ms after the claim; {stagger}{restarted}; {lead}; enemy anim next {next}", read.saturating_sub(t))
        });
    }
}

/// `{id} ({thrown|not thrown})` for the first animation started after `from` within the riposte wait, or `none seen`.
fn next_words(ring: Option<&Ring>, starts: &[(i32, u64)], from: u64) -> String {
    let Some(ring) = ring else { return "unknown (not in the record)".to_string() };
    let thrown = ring.thrown_between(from, from + combat::RIPOSTE_WAIT_MS);
    match starts.iter().find(|(_, at)| *at >= from) {
        Some((id, _)) => format!("{id} ({})", if thrown { "thrown" } else { "not thrown" }),
        None => format!("none seen ({})", if thrown { "thrown" } else { "not thrown" }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The kinds are the README's and free: none of build 23's, the fix batch's (51-61) or spec 02's hello.
    #[test]
    fn the_claim_kinds_are_49_and_50_and_free() {
        assert_eq!((KIND_PARRY_CLAIM, KIND_PARRY_ANSWER), (49, 50));
        assert_ne!(KIND_PARRY_CLAIM, crate::combat_caps::KIND_COMBAT_HELLO);
        assert!(!(51..=61).contains(&KIND_PARRY_CLAIM) && !(51..=61).contains(&KIND_PARRY_ANSWER));
        for used in [
            crate::session_flow::KIND_SESSION,
            crate::net_watch::KIND_LOADING,
            crate::net_watch::KIND_TIME_PING,
            crate::net_watch::KIND_TIME_PONG,
        ] {
            assert_ne!(used, KIND_PARRY_CLAIM);
            assert_ne!(used, KIND_PARRY_ANSWER);
        }
    }

    /// Spec 01's inputs: a parry is queued for the tick while the switch is on; a hit only while the record runs (a peer
    /// takes claims), so a session with nobody to claim with keeps nothing.
    #[test]
    fn spec_01s_inputs_are_queued_for_the_tick_only_when_useful() {
        let seen = ParrySeen {
            at_mono_ms: 5,
            parrier_main: true,
            parried_handle: 0x11,
            parried_present: true,
            parried_player: false,
            parried_runs_here: Some(false),
            parried_anim: (3030, 352),
            parried_reaction: 5,
        };
        let count = |what: fn(&Input) -> bool| INBOX.lock().map(|q| q.iter().filter(|i| what(i)).count()).unwrap_or(0);
        let parries = count(|i| matches!(i, Input::Parry(p) if p.parried_handle == 0x11));
        on_parry(seen);
        assert_eq!(count(|i| matches!(i, Input::Parry(p) if p.parried_handle == 0x11)), parries + 1);
        WATCHING_RECORD.store(false, Ordering::Relaxed);
        on_hit(5, 0x11, Victim::OwnPlayer);
        assert_eq!(count(|i| matches!(i, Input::Hit { attacker: 0x11, .. })), 0);
        WATCHING_RECORD.store(true, Ordering::Relaxed);
        on_hit(5, 0x11, Victim::Other);
        assert_eq!(count(|i| matches!(i, Input::Hit { attacker: 0x11, .. })), 1);
        WATCHING_RECORD.store(false, Ordering::Relaxed);
        if let Ok(mut q) = INBOX.lock() {
            q.clear();
        }
    }

    /// The riposte's next animation words: the first start after the read, thrown when an entry shows the throw target.
    #[test]
    fn the_riposte_line_names_the_next_animation_and_a_throw() {
        let mut ring = Ring::default();
        for i in 0..20u64 {
            let (anim, into, throw) = if i < 10 { (8000, (i * 16) as u32, 0) } else { (9100, ((i - 10) * 16) as u32, 4) };
            ring.push(Entry { at_ms: 1_000 + i * 16, anim, into_ms: into, parryable: false, latched: true, throw });
        }
        let starts = ring.starts(1_000, 2_000);
        assert_eq!(starts, vec![(9100, 1_160)]);
        assert_eq!(next_words(Some(&ring), &starts, 1_100), "9100 (thrown)");
        assert_eq!(next_words(Some(&Ring::default()), &[], 1_000), "none seen (not thrown)");
        assert_eq!(next_words(Some(&ring), &[], 1_000), "none seen (thrown)");
        assert_eq!(next_words(None, &[], 1_000), "unknown (not in the record)");
    }

    /// Every check a word's would does not read is named after `would apply`, in spec 05's table order: the apply task,
    /// the parrier copy's hostility and the parried reaction too, so a `would apply` never reads as a check made.
    #[test]
    fn a_would_apply_names_every_check_it_did_not_read() {
        assert_eq!(
            unread_words(true, true, false),
            vec!["apply task", "run here", "dying", "boss script", "pending reaction", "parried anim", "parrier hostile", "parried reaction"]
        );
        assert_eq!(
            unread_words(false, true, true),
            vec!["session", "apply task", "dying", "boss script", "pending reaction", "parried anim", "parrier hostile", "parried reaction"]
        );
        // Every field left at the passing value is one of them: in_apply_task, parrier_usable, has_parried_reaction.
        let words = unread_words(true, true, true);
        for w in ["apply task", "parrier hostile", "parried reaction"] {
            assert!(words.contains(&w), "{w}");
        }
        // The line shows them after the outcome.
        let line = OwnerLine {
            seq: 3,
            from: "p1".to_string(),
            carrier: Carrier::Word,
            handle: 0x30,
            outcome: combat::word_outcome(&EnemyState::passing()),
            unread: words,
            lead_ms: None,
            record_anims: None,
            parryable: None,
            arrival: None,
            own_parry: "none".to_string(),
            hits: combat::HitCounts::default(),
            hits_from_play: false,
            boss: combat::boss_target_words(BossSeen::NotRead, None),
        };
        assert!(
            line.text().contains("would apply (unread: apply task, dying, boss script, pending reaction, parried anim, parrier hostile, parried reaction);"),
            "{}",
            line.text()
        );
    }

    /// Cross review of build 24: the combat lines (claim_watch's owner line, record and scope; combat_watch's fight and
    /// bosses; enemy_sync's refill) take the fight from boss_watch's latch, which keeps it through this player's own death
    /// and hold in it (its steps are tested in boss_watch); none reads boss_rules' fight, which goes off at 0 HP.
    #[test]
    fn the_combat_lines_keep_the_fight_through_this_players_death() {
        for (name, src) in [
            ("claim_watch", include_str!("claim_watch.rs")),
            ("combat_watch", include_str!("combat_watch.rs")),
            ("enemy_sync", include_str!("enemy_sync.rs")),
        ] {
            let code = src.split("#[cfg(test)]").next().unwrap_or_default();
            for old in ["boss_rules::fight_on()", "boss_rules::fight_boss_handles()"] {
                assert!(!code.contains(old), "{name} reads {old}");
            }
            assert!(code.contains("boss_watch::fight_bosses()"), "{name}");
        }
    }

    /// Cross review of build 24: a claim whose `no answer` line was written stays for a late answer (logged as late, with
    /// how long after the claim) until [`LATE_ANSWER_MS`]; an answered one goes as before.
    #[test]
    fn a_late_answer_after_the_no_answer_line_is_still_found_and_named_late() {
        let wait = combat::RIPOSTE_MS + combat::RIPOSTE_WAIT_MS;
        // Answered in time: gone once its copy line and the riposte's wait are past (build 24 as merged).
        assert!(sent_done(true, true, false, false, wait + 1));
        assert!(!sent_done(true, true, false, false, wait));
        // Timed out: kept for a late answer, then gone.
        assert!(!sent_done(true, true, true, false, wait + 1));
        assert!(!sent_done(true, true, true, true, LATE_ANSWER_MS));
        assert!(sent_done(true, true, true, true, LATE_ANSWER_MS + 1));
        assert!(!sent_done(false, true, true, true, LATE_ANSWER_MS + 1), "the copy line comes first");
        assert!(LATE_ANSWER_MS > combat::ANSWER_WAIT_MS + wait);
        assert_eq!(
            late_answer_text(7, "p2", "would refuse (loading)", None, 5_200),
            "combat: claim 7 - p2 says would refuse (loading) (lead unknown), late: 5200 ms after the claim (after its no-answer line)"
        );
        assert!(late_answer_text(7, "p2", "would apply", Some(-40), 3_100).contains("(lead -40 ms), late: 3100 ms"));
    }

    /// Plan 2026-12-08/05: a parried reaction is a new play that is not an overlay, or the same play begun again; the
    /// claimed swing running on (its time growing) is not one.
    #[test]
    fn a_reaction_is_a_new_play_not_an_overlay_or_the_swing_running_on() {
        assert!(!new_play(3000, 400, 3000, 416, false));
        assert!(new_play(3000, 400, 20_000, 16, false));
        assert!(!new_play(3000, 400, 2_009_000, 0, true), "a hit flinch overlay");
        assert!(new_play(3000, 400, 3000, 16, false), "begun again");
        assert!(!new_play(3000, 400, 3000, 380, false), "a frame's jitter");
    }

    /// The claimer's own hits between its parry and the stagger's arrival on its copy (or the answer when none is seen).
    #[test]
    fn the_claimers_own_hits_count_until_the_stagger_arrives() {
        let mut ring = Ring::default();
        for i in 0..20u64 {
            let (anim, into) = if i < 12 { (3000, (i * 16) as u32) } else { (20_000, ((i - 12) * 16) as u32) };
            ring.push(Entry { at_ms: 1_000 + i * 16, anim, into_ms: into, parryable: false, latched: false, throw: 0 });
        }
        ring.hit(1_050, Victim::OwnPlayer);
        ring.hit(1_150, Victim::OwnPlayer);
        ring.hit(1_250, Victim::OwnPlayer);
        ring.hit(1_100, Victim::Other);
        // The stagger (20000) starts at 1_192 on the copy; the answer came at 1_180.
        assert_eq!(own_hits_between(&ring, 1_040, 1_180), (2, Some((20_000, 1_192))));
        // No stagger seen: counted to the answer.
        let mut quiet = Ring::default();
        quiet.push(Entry { at_ms: 1_000, anim: 3000, into_ms: 0, parryable: false, latched: false, throw: 0 });
        quiet.hit(1_050, Victim::OwnPlayer);
        quiet.hit(1_300, Victim::OwnPlayer);
        assert_eq!(own_hits_between(&quiet, 1_040, 1_200), (1, None));
    }

    /// Plan 2026-12-08/05's refusal lines name the play, whether it was ever parryable and the cutscene, or the mark.
    /// docs/plans/2026-12-09b/05: the reaction rides along only with the switch on, every other game reading claim2 and
    /// a reaction read; the owner's line names what it did.
    #[test]
    fn a_claim_carries_the_copys_reaction_only_when_every_game_reads_it() {
        assert_eq!(claim_reaction(true, true, 0x3F3), Some(0x3F3));
        assert_eq!(claim_reaction(true, false, 0x3F3), None, "a build 26 game in the session");
        assert_eq!(claim_reaction(false, true, 5), None, "switch off");
        assert_eq!(claim_reaction(true, true, combat::NO_REACTION), None);
        let t = reaction_text(4, 5, 6, Some(0x3F3), combat::ReactionPick::Claimed(0x3F3));
        assert!(t.contains("claim 4 reaction requests: before bytes none") && t.contains("after slot7 5 (parry state 6); claimed 1011 -> used the claimed 1011"), "{t}");
        assert!(reaction_text(4, 5, 0, None, combat::ReactionPick::Own).ends_with("claimed none (a claim1 word) -> kept its own"));
    }

    #[test]
    fn a_sole_refusal_names_its_reason() {
        assert_eq!(
            sole_refused_text(4, "p1", 0x30, Refuse::Scripted, Some(20_000), false, false, 900, &[]),
            "combat: claim 4 refused scripted: play 20000 (parryable ever: no) cutscene n (from p1, enemy 0x30)"
        );
        assert!(sole_refused_text(4, "p1", 0x30, Refuse::AlreadyParried, None, false, false, 900, &[800, 950]).contains("a parry mark at 950 ms, the window from 900 ms"));
        assert_eq!(sole_refused_text(5, "p1", 0x30, Refuse::Dead, None, false, false, 0, &[]), "combat: claim 5 from p1 refused (dead): enemy 0x30");
        let mut plays = HashMap::new();
        for a in 0..40 {
            note_parryable(&mut plays, 1, a, &[]);
        }
        note_parryable(&mut plays, 1, 3, &[]);
        assert_eq!(plays[&1].len(), PARRYABLE_PLAYS_MAX);
    }

    /// Review of plan 2026-12-08/05: the per-enemy maps keep taking new enemies once full (an enemy no longer a candidate
    /// gives its slot), never a current candidate's; a load or the session's end empties them.
    #[test]
    fn the_per_enemy_maps_take_new_enemies_when_full() {
        let mut plays = HashMap::new();
        for h in 0..PARRYABLE_ENEMIES_MAX as u64 {
            note_parryable(&mut plays, h, 3000, &[]);
        }
        assert_eq!(plays.len(), PARRYABLE_ENEMIES_MAX);
        let keep: Vec<u64> = (0..PARRYABLE_ENEMIES_MAX as u64).collect();
        note_parryable(&mut plays, 1_000, 3000, &keep);
        assert!(!plays.contains_key(&1_000), "every slot a current candidate's");
        note_parryable(&mut plays, 1_000, 3000, &[1_000, 0, 1]);
        assert!(plays.contains_key(&1_000) && plays.contains_key(&0) && plays.contains_key(&1));
        assert_eq!(plays.len(), PARRYABLE_ENEMIES_MAX);
        let mut st = State::new();
        st.kinds.insert(1, 4100);
        st.parryable_plays.insert(1, vec![3000]);
        st.hit_taken.insert(1, 5);
        st.overlays.start(4100, 9, 0, Some(0));
        st.forget_enemies();
        assert!(st.kinds.is_empty() && st.parryable_plays.is_empty() && st.hit_taken.is_empty());
        st.parryable_plays.insert(2, vec![3000]);
        st.forget();
        assert!(st.parryable_plays.is_empty());
    }

    /// Review of plan 2026-12-08/05: hit records for the overlay learner never fill the inbox's last 16 slots and wait
    /// one per enemy; a parry still gets in after hits on many enemies in one frame.
    #[test]
    fn hits_on_many_enemies_never_push_out_a_parry() {
        let parry = || {
            Input::Parry(ParrySeen {
                at_mono_ms: 1,
                parrier_main: true,
                parried_handle: 9,
                parried_present: true,
                parried_player: false,
                parried_runs_here: Some(false),
                parried_anim: (3000, 100),
                parried_reaction: 5,
            })
        };
        let mut q = Vec::new();
        for h in 0..200u64 {
            admit(&mut q, Input::HitTaken { at_mono: h, handle: h });
        }
        assert_eq!(q.len(), INBOX_HIT_TAKEN_MAX);
        assert!(admit(&mut q, Input::HitTaken { at_mono: 500, handle: 3 }), "a waiting enemy's record is renewed");
        assert!(q.iter().any(|i| matches!(i, Input::HitTaken { at_mono: 500, handle: 3 })));
        assert_eq!(q.len(), INBOX_HIT_TAKEN_MAX);
        for _ in 0..INBOX_MAX - INBOX_HIT_TAKEN_MAX {
            assert!(admit(&mut q, parry()));
        }
        assert!(!admit(&mut q, parry()), "the inbox's own cap");
        assert_eq!(q.len(), INBOX_MAX);
    }

    /// The record (the character-set walk and the per-frame reads) runs only in the world, with a peer taking claims, the
    /// handle lookup ready (the main player active) and no load of this game.
    #[test]
    fn the_record_runs_only_outside_a_load_with_the_main_player_active() {
        assert!(record_runs(true, true, true, false));
        assert!(!record_runs(true, true, true, true));
        assert!(!record_runs(true, true, false, false));
        assert!(!record_runs(true, false, true, false));
        assert!(!record_runs(false, true, true, false));
    }
}
