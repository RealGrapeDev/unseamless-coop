//! Fork (2026-12-06, docs/plans/2026-12-06/02-revive-remote-players.md): a player who died and came back inside the
//! session is drawn again on this game. Owner (test 7): "Guest spawned in about 5 seconds after the cutscene, however the
//! guest was invisible to the host. The guest could see the host, but not the other way around. Having the host teleport
//! and reload themselves fixed the issue."
//!
//! Static analysis of 2.7.2.0 (read-only; PORT item 108):
//! - The target decision `0x140400CF0` (player branch `0x1404013BF`..): for any player but the main one, the reason mask
//!   it writes at ChrIns+0x1B0 keeps the transparency bit 0x80 clear, and the player set entry's target (+9) is 2
//!   (neither drawn nor updated), when bit 0 at `[[chr+0x58]+0xC8]+0x24` is set and the product of the tint alphas
//!   +0x240, +0x238 and +0x248 is not above 0. (The census reads +0x1B4, the copy `0x1403F8800` latches from +0x1B0.)
//! - A dead player's copy keeps the game's death fade (alpha 0). In vanilla the dead phantom leaves and the copy is
//!   dropped; here the player respawns inside the session, so the same PlayerIns stays, invisible and frozen until the
//!   viewer's own reload builds a new one.
//! - The game's own restore `0x1403F5790` (vtable +0x5A8) sets +0x240 = 1.0, +0x238 = 1.0 with an 8-byte write (+0x23C =
//!   0), +0x248 = 1.0; calls `0x14049AAA0(chr+0x308)`; ...; clears bit 0 at `[[chr+0x58]+0xC8]+0x24` (`0x1403F58C3`);
//!   ...; clears +0x1C5 bit 7 (the death flag). Its only caller is a respawn-in-place list walker (`0x1404BE0A0`) that
//!   also places the character: never run for a remote player, and not used here.
//! - `0x14049AAA0` finds (or makes) the character's slot of kind 0x1B in the list at +0x308, a `CS::ChrFadeOutDeleteSlot`
//!   (vtable `0x142A44B40`), and tail-calls `0x1404A3160`, which clears its timers and effect handles and sets its step to
//!   4; in every one of the slot's five modes step 4 only switches the slot off. So the call STOPS a running fade-out:
//!   kept (research step of the spec).
//!
//! What this module does, once a second in a session (lobby Host or Client): for every other player's copy in this
//! game's player set (entry status 2 or 4), it reads the target, the mask, the alphas, the death-done latch and the death
//! flag; the pure rules in `unseamless_core::revive` decide; on a revive it writes, on the game thread and in the game's
//! own order, the alphas, the slot stop, the latch and the death flag, then lets show_players handle the copy again
//! ([`crate::show_players::forget`]). The copy's player is untouched (its own game is never written). Live switch
//! `revive_players` (on); off writes nothing and logs "would revive".
//!
//! Spec docs/plans/2026-12-07c/09-revived-copy-slides.md (PORT item 134): the "fade bit" is the death-done latch (the
//! death handler `0x1403FCE20` is its only setter). Probes, live switch `revive_watch` (on): the faded-out line names
//! the animation the copy froze in; the after lines come at +1, +3 and +10 s with the animation, the ragdoll, the latch,
//! the death and state bits, the fall and action words and the path; for 3 s after a revive the latch is read every
//! frame (one warning when the death handler ran again), and for 10 s every animation change is logged. The spec's fix
//! (`revive_full`, the game's own in-place revive) is reserved, not built: its research stopped it (the wrapper
//! `0x1403EDA10` acts only on a character its check calls dead, and the revive's map-item step deletes the items kept
//! under the copy's handle), so build 23's revive (`path partial`) runs.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{
    CSChrPhysicsModule, CSChrTimeActModule, CSChrTimeActModuleAnim, CSSessionManager, ChrIns, ChrInsModuleContainer, PlayerGameData,
    PlayerIns, WorldChrMan,
};
use fromsoftware_shared::Subclass;
use unseamless_core::revive::{self, CopyRead, Seen, Signs, Step, Watch};

/// The fade-out slot stop `0x14049AAA0(chr+0x308)` (16 bytes, no relative operand; called, not hooked).
const REVIVE_SLOT_OFFSET: usize = 0x1_4049_aaa0 - 0x1_4000_0000;
const REVIVE_SLOT_PROLOGUE: [u8; 16] = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x45, 0x33, 0xC0, 0x48, 0x8B, 0xD9, 0x41, 0x8D, 0x50, 0x1B];
/// Landmark: the restore's three alpha writes (+0x240, +0x238 as 8 bytes, +0x248) and the `lea rcx, [rsi+0x308]` of the
/// slot stop's argument (`0x1403F57D4`, up to the call's relative operand).
const REVIVE_ALPHAS_OFFSET: usize = 0x1_403f_57d4 - 0x1_4000_0000;
const REVIVE_ALPHAS_PROLOGUE: [u8; 38] = [
    0xC7, 0x86, 0x40, 0x02, 0x00, 0x00, 0x00, 0x00, 0x80, 0x3F, 0x48, 0xC7, 0x86, 0x38, 0x02, 0x00, 0x00, 0x00, 0x00, 0x80,
    0x3F, 0xC7, 0x86, 0x48, 0x02, 0x00, 0x00, 0x00, 0x00, 0x80, 0x3F, 0x48, 0x8D, 0x8E, 0x08, 0x03, 0x00, 0x00,
];
/// Landmark: the restore's death-done latch clear `[[rsi+0x58]+0xC8]+0x24 &= ~1` (`0x1403F58B8`..`0x1403F58C7`).
const REVIVE_LATCH_CLEAR_OFFSET: usize = 0x1_403f_58b8 - 0x1_4000_0000;
const REVIVE_LATCH_CLEAR_PROLOGUE: [u8; 15] = [0x48, 0x8B, 0x46, 0x58, 0x48, 0x8B, 0x88, 0xC8, 0x00, 0x00, 0x00, 0x83, 0x61, 0x24, 0xFE];
/// Landmark: the target decision's transparency test (death-done latch, then the three alphas' product against 0;
/// `0x1404013E3`).
const REVIVE_GATE_OFFSET: usize = 0x1_4040_13e3 - 0x1_4000_0000;
const REVIVE_GATE_PROLOGUE: [u8; 47] = [
    0x48, 0x8B, 0x46, 0x58, 0x48, 0x8B, 0x88, 0xC8, 0x00, 0x00, 0x00, 0xF6, 0x41, 0x24, 0x01, 0x74, 0x25, 0xF3, 0x0F, 0x10,
    0x8E, 0x40, 0x02, 0x00, 0x00, 0x0F, 0x57, 0xC0, 0xF3, 0x0F, 0x59, 0x8E, 0x38, 0x02, 0x00, 0x00, 0xF3, 0x0F, 0x59, 0x8E,
    0x48, 0x02, 0x00, 0x00, 0x0F, 0x2F, 0xC1,
];
/// Landmark: the forced-active bit (+0x53A bit 4) and the mask store at +0x1B0 (`0x14040141D`).
const REVIVE_MASK_OFFSET: usize = 0x1_4040_141d - 0x1_4000_0000;
const REVIVE_MASK_PROLOGUE: [u8; 23] = [
    0xF6, 0x86, 0x3A, 0x05, 0x00, 0x00, 0x10, 0x74, 0x08, 0x41, 0xB6, 0x01, 0xBB, 0xFF, 0x0F, 0x00, 0x00, 0x89, 0x9E, 0xB0,
    0x01, 0x00, 0x00,
];

/// ChrIns fields (static analysis above).
const FIELD_ALPHA_A: usize = 0x240;
const FIELD_ALPHA_B: usize = 0x238;
const FIELD_ALPHA_C: usize = 0x248;
const FIELD_LATCH_HOLDER: usize = 0x58;
const FIELD_LATCH_BLOCK: usize = 0xC8;
const FIELD_LATCH_WORD: usize = 0x24;
const FIELD_FLAGS_1C5: usize = 0x1C5;
const DEATH_FLAG_BIT: u8 = 0x80;
const DRAW_FLAG_BIT: u8 = 0x08;
const FIELD_MASK: usize = 0x1B0;
const FIELD_MASK_LATCHED: usize = 0x1B4;
const FIELD_SLOT_LIST: usize = 0x308;
/// The data module's HP (`[[chr+0x190]]+0x138`, as spectate_hud reads it).
const FIELD_HP: usize = 0x138;
/// Spec 09 probe fields (the game's in-place revive `0x1403FCC60` resets each of them; static, read-only):
/// ChrIns +0x10 (the player set entry) +0xA (its bit 0 skips the revive's re-enable steps).
const FIELD_ENTRY: usize = 0x10;
const FIELD_ENTRY_FLAGS: usize = 0xA;
/// ChrIns +0x1C8 (bits 2, 3, 4 and 6 probed) and +0x1C9 (bit 7: the revive's "wanted" mark).
const FIELD_FLAGS_1C8: usize = 0x1C8;
const FIELD_FLAGS_1C9: usize = 0x1C9;
/// ChrCtrl (ChrIns +0x58) +0x128: the ragdoll state (u8), +0x12C its revive time (f32).
const FIELD_RAGDOLL_STATE: usize = 0x128;
const FIELD_RAGDOLL_TIME: usize = 0x12C;
/// The action flag module's word +0x34 (the revive sets 99999) and the fall module's byte +0x1D (the revive clears it).
const FIELD_ACTION_WORD: usize = 0x34;
const FIELD_FALL_BYTE: usize = 0x1D;

/// A full pass at most this often.
const PASS_EVERY: Duration = Duration::from_secs(1);
/// A record whose copy is missing from the set (or read at another status) is kept this long: one missed pass must not
/// lose the death mark taken from the player's watching words (review of spec 02).
const KEEP_UNSEEN: Duration = Duration::from_secs(5);
/// Line caps of the revive's own lines (build 23's lines, the +1 s and +3 s after lines, the warnings): per player in a
/// session, and in all for the game's run (spec 09 raised build 23's 40 / 200).
const LINES_PER_PLAYER: u32 = 60;
const LINES_MAX: u32 = 300;
/// Spec 09 review: the probe's own lines (the +10 s after line, the re-death warning, the revived window's animation
/// lines) have their own budget, so a busy revived window never uses up the revive lines of a later death: per player in
/// a session room for three revives with a full window each (most use far fewer), and in all per session.
const PROBE_LINES_PER_PLAYER: u32 = 3 * (revive::REVIVED_LINES + 2);
const PROBE_LINES_MAX: u32 = 400;
/// The path every revive of this build takes (spec 09's fix is reserved, not built; PORT item 134).
const PATH_PARTIAL: &str = "partial (the game's revive is not built: PORT item 134)";

static BASE: AtomicUsize = AtomicUsize::new(0);
/// The restore and the target decision read as described (else nothing is read or written).
static READY: AtomicBool = AtomicBool::new(false);
/// The slot stop reads as described (else the revive leaves it out).
static SLOT_OK: AtomicBool = AtomicBool::new(false);
/// A panic stopped this feature for the session (it starts again, with fresh records, after the session ends).
static STOPPED: AtomicBool = AtomicBool::new(false);
static LINES: AtomicU32 = AtomicU32::new(0);
/// The probe's lines in this session (cleared when the session ends).
static PROBE_LINES: AtomicU32 = AtomicU32::new(0);

/// One other player's copy as read this pass.
struct Now {
    chr: usize,
    steam_id: u64,
    read: CopyRead,
    alphas: [f32; 3],
    mask_latched: u32,
    latch: Option<bool>,
    death_flag: bool,
    draw: bool,
    hp: i32,
    block: u32,
    pos: (f32, f32, f32),
}

/// What this game remembers of one copy.
struct Record {
    steam_id: u64,
    name: String,
    seen: Seen,
    revived_at: Option<Instant>,
    death_flag_before: bool,
    /// The death mark the "faded out" line was written for.
    faded_logged_for: Option<Instant>,
    /// "After" lines due: (when, seconds after the try).
    after: Vec<(Instant, u64)>,
    /// The copy's position at the last try.
    tried_pos: (f32, f32, f32),
    /// The last try wrote nothing (the switch was off).
    tried_dry: bool,
    /// The last pass that found the copy in the set at status 2 or 4.
    last_seen: Instant,
    /// The "slot list has no allocator" line was written for this copy.
    no_allocator_logged: bool,
    /// The last try's after lines carry the spec 09 probe (`revive_watch` was on at the try).
    probe_after: bool,
    /// Spec 09's frame watch of the last revive: its time and what it has seen.
    watch: Option<(Instant, Watch)>,
}

#[derive(Default)]
struct State {
    records: HashMap<usize, Record>,
    next_pass: Option<Instant>,
    lines_by_player: HashMap<u64, u32>,
    /// The probe's lines per player this session (spec 09 review: their own budget).
    probe_lines_by_player: HashMap<u64, u32>,
    /// The "slot restart differs" line was written this session.
    slot_left_out_logged: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let landmarks: [(&str, usize, &[u8]); 4] = [
        ("the restore's alpha writes", REVIVE_ALPHAS_OFFSET, &REVIVE_ALPHAS_PROLOGUE),
        ("the restore's death-done latch clear", REVIVE_LATCH_CLEAR_OFFSET, &REVIVE_LATCH_CLEAR_PROLOGUE),
        ("the target decision's transparency test", REVIVE_GATE_OFFSET, &REVIVE_GATE_PROLOGUE),
        ("the target decision's mask store", REVIVE_MASK_OFFSET, &REVIVE_MASK_PROLOGUE),
    ];
    for (what, offset, bytes) in landmarks {
        if !crate::patch::code_matches(base + offset, bytes) {
            log::warn!("revive_players: {what} at {:#x} does not read as described; revive_players is off (no reads, no writes)", base + offset);
            return;
        }
    }
    let slot = crate::patch::code_matches(base + REVIVE_SLOT_OFFSET, &REVIVE_SLOT_PROLOGUE);
    SLOT_OK.store(slot, Ordering::Relaxed);
    READY.store(true, Ordering::Relaxed);
    log::info!("revive_players: ready (the fade-out slot stop {})", if slot { "checked" } else { "differs: left out" });
    // Spec 09 review: written only once build 23's revive is known to run (a landmark that differs turns it off above).
    log::info!(
        "revive_players: revive_full is reserved, not built (PORT item 134): the game's revive wrapper 0x1403EDA10 acts only on a character its check 0x140437B10 calls dead (HP 0 or below), never on a copy whose synced HP is above 0, and the revive's step 0x1403FF100 deletes the map items MapItemMan keeps under the copy's handle; build 23's revive runs (path partial)"
    );
}

/// Every frame on the game thread: a pass once a second (or when an "after" line is due), in a session only.
pub fn tick() {
    if !READY.load(Ordering::Relaxed) {
        return;
    }
    if STOPPED.load(Ordering::Relaxed) {
        // Stopped for the session only (spec: "a panic stops this feature for the session"): once it ends, the next
        // session starts again with fresh records.
        if !crate::boss_rules::in_session_now()
            && let Some(mut guard) = lock_state()
        {
            *guard = None;
            drop(guard);
            STATE.clear_poison();
            STOPPED.store(false, Ordering::Relaxed);
            log::info!("revive_players: on again after the session the error stopped it in");
        }
        return;
    }
    if catch_unwind(AssertUnwindSafe(step)).is_err() {
        STOPPED.store(true, Ordering::Relaxed);
        log::error!("revive_players: an internal error stopped the revive of other players for this session");
        // The player-visible path both PCs show (the overlay, where the firewall's toast goes, is off on both).
        let _ = catch_unwind(|| crate::coop_messages::show("Co-op: the other player's revive stopped after an error; a reload shows them again."));
    }
}

/// The module's state; a lock a panic poisoned is taken as it is (the records are cleared when the feature starts
/// again). `None` while another caller holds it (never waits on the game thread).
fn lock_state() -> Option<MutexGuard<'static, Option<State>>> {
    match STATE.try_lock() {
        Ok(guard) => Some(guard),
        Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

fn step() {
    let Some(mut guard) = lock_state() else { return };
    let state = guard.get_or_insert_with(State::default);
    if !crate::boss_rules::in_session_now() {
        state.records.clear();
        state.lines_by_player.clear();
        state.probe_lines_by_player.clear();
        PROBE_LINES.store(0, Ordering::Relaxed);
        state.next_pass = None;
        state.slot_left_out_logged = false;
        return;
    }
    let now = Instant::now();
    let after_due = state.records.values().any(|r| r.after.iter().any(|(t, _)| *t <= now));
    if after_due || !state.next_pass.is_some_and(|t| now < t) {
        state.next_pass = Some(now + PASS_EVERY);
        pass(state, now);
    }
    // Spec 09: every frame, only while a revive's watch is due (3 s of latch reads, 10 s of animation reads).
    if crate::solo_rules::live_revive_watch() {
        watch_frame(state, now);
    }
}

/// Whether this game's own main player is active (in the world, not loading).
fn main_active() -> bool {
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| wcm.main_player.as_ref().is_some_and(|p| p.superclass().chr_flags1c8.is_active()))
        .unwrap_or(false)
}

fn pass(state: &mut State, now: Instant) {
    let this_load = crate::join_speed::in_load();
    if this_load {
        // This game's own load builds every other player's copy anew (a new copy may reuse an old address): what was
        // known of the old copies no longer applies.
        state.records.clear();
    }
    let loading = this_load || !main_active();
    let copies = if loading { Vec::new() } else { copies() };
    if !loading {
        // A copy that changed hands is forgotten at once; one missing from the set (or read at another status) only
        // after KEEP_UNSEEN, so a single missed pass keeps its death mark.
        state.records.retain(|chr, r| match copies.iter().find(|c| c.chr == *chr) {
            Some(c) => c.steam_id == r.steam_id,
            None => now.saturating_duration_since(r.last_seen) <= KEEP_UNSEEN,
        });
    }
    let on = crate::solo_rules::live_revive_players();
    let mut fading: Option<Vec<u64>> = None;
    for c in copies {
        let rec = state.records.entry(c.chr).or_insert_with(|| Record {
            steam_id: c.steam_id,
            name: name_of(c.chr),
            seen: Seen::default(),
            revived_at: None,
            death_flag_before: c.death_flag,
            faded_logged_for: None,
            after: Vec::new(),
            tried_pos: c.pos,
            tried_dry: false,
            last_seen: now,
            no_allocator_logged: false,
            probe_after: false,
            watch: None,
        });
        rec.last_seen = now;
        let candidate = revive::gate_failed(&c.read);
        // A word lookup that met a busy lock keeps the last answer (the words' times only grow within a session).
        let watching_at = crate::spectate_hud::last_watching(c.steam_id).or(rec.seen.watching_at);
        rec.seen.loaded_at = crate::show_players::last_loaded(c.steam_id).or(rec.seen.loaded_at);
        let signs = Signs { death_flag: c.death_flag, death_flag_before: rec.death_flag_before, candidate, watching_at };
        let loaded = rec.seen.loaded_at.map(|(t, _)| t);
        rec.seen.death_seen_at = revive::death_mark(rec.seen.death_seen_at, rec.revived_at, loaded, &signs, now);
        rec.death_flag_before = c.death_flag;
        rec.seen.watching_at = watching_at;
        // The "after" lines of the last try (before this pass decides on a retry).
        let due: Vec<u64> = rec.after.iter().filter(|(t, _)| *t <= now).map(|(_, s)| *s).collect();
        rec.after.retain(|(t, _)| *t > now);
        for secs in due {
            // Spec 09 review: the probe's +10 s line comes out of the probe's own budget.
            let line = if revive::after_is_probe(secs) {
                take_probe_line(&mut state.probe_lines_by_player, c.steam_id)
            } else {
                take_line(&mut state.lines_by_player, c.steam_id)
            };
            if line {
                let dx = (c.pos.0 - rec.tried_pos.0, c.pos.1 - rec.tried_pos.1, c.pos.2 - rec.tried_pos.2);
                let moved = (dx.0 * dx.0 + dx.1 * dx.1 + dx.2 * dx.2).sqrt();
                // Spec 09: what the copy carries after the revive (its animation, ragdoll and death state).
                let extra = if rec.probe_after { probe_text(&probe(c.chr)) } else { String::new() };
                log::info!(
                    "revive_players: {}'s copy {secs} s after{}: target {}, mask {:#x} (latched {:#x}), alphas {}, death-done latch {}, death flag {}, draw {}, HP {}, moved {moved:.2} m{extra}",
                    rec.name,
                    if rec.tried_dry { " (nothing written: revive_players off)" } else { "" },
                    c.read.target,
                    c.read.mask,
                    c.mask_latched,
                    alphas_text(c.alphas),
                    bit_text(c.latch),
                    u8::from(c.death_flag),
                    u8::from(c.draw),
                    c.hp,
                );
            }
        }
        if candidate && rec.seen.death_seen_at.is_some() && rec.faded_logged_for != rec.seen.death_seen_at {
            rec.faded_logged_for = rec.seen.death_seen_at;
            if take_line(&mut state.lines_by_player, c.steam_id) {
                // Spec 09: the animation the copy froze in (target 2: neither drawn nor updated).
                let frozen = if crate::solo_rules::live_revive_watch() {
                    let p = probe(c.chr);
                    format!(" — frozen at anim {} t {:.2} s", p.anim, p.play_time)
                } else {
                    String::new()
                };
                log::info!(
                    "revive_players: {}'s copy {:#x} is faded out here (target {}, mask {:#x}, alphas {}, death-done latch 1, death flag {}) — waiting for its load{frozen}",
                    rec.name,
                    c.chr,
                    c.read.target,
                    c.read.mask,
                    alphas_text(c.alphas),
                    u8::from(c.death_flag),
                );
            }
        }
        match revive::should_revive(&c.read, &rec.seen, loading, now) {
            Step::Wait => {}
            Step::GiveUp => {
                rec.seen.tries = rec.seen.tries.saturating_add(1);
                if take_line(&mut state.lines_by_player, c.steam_id) {
                    log::warn!(
                        "revive_players: {}'s copy still faded 3 s after the revive (target {}, mask {:#x}, alphas {}, death-done latch {}) — giving up for this load (the viewer's reload still cures it){}",
                        rec.name,
                        c.read.target,
                        c.read.mask,
                        alphas_text(c.alphas),
                        bit_text(c.latch),
                        dry_text(rec.tried_dry),
                    );
                }
            }
            Step::Revive => {
                // Mid in-area warp (ladder, lift, coffin): its own fade decides; looked at again next pass.
                if fading.get_or_insert_with(fading_ids).contains(&c.steam_id) {
                    continue;
                }
                let Some((_, load)) = rec.seen.loaded_at else { continue };
                if rec.seen.revived_for_load != Some(load) {
                    rec.seen.revived_for_load = Some(load);
                    rec.seen.tries = 0;
                }
                if rec.seen.tries > 0 && take_line(&mut state.lines_by_player, c.steam_id) {
                    log::warn!(
                        "revive_players: {}'s copy still faded 3 s after the revive (target {}, mask {:#x}, alphas {}, death-done latch {}) — trying once more{}",
                        rec.name,
                        c.read.target,
                        c.read.mask,
                        alphas_text(c.alphas),
                        bit_text(c.latch),
                        dry_text(rec.tried_dry),
                    );
                }
                let watch = crate::solo_rules::live_revive_watch();
                rec.seen.tries = rec.seen.tries.saturating_add(1);
                rec.seen.tried_at = Some(now);
                rec.tried_pos = c.pos;
                rec.tried_dry = !on;
                rec.probe_after = watch;
                rec.after = revive::after_secs(watch).iter().map(|s| (now + Duration::from_secs(*s), *s)).collect();
                if take_line(&mut state.lines_by_player, c.steam_id) {
                    log::info!(
                        "revive_players: {} loaded ({}) after its death — {} its copy {:#x} here (alphas {}, HP {}, block {:#x}, at ({:.1}, {:.1}, {:.1})){}{}",
                        rec.name,
                        load_text(load),
                        if on { "reviving" } else { "would revive" },
                        c.chr,
                        alphas_text(c.alphas),
                        c.hp,
                        c.block,
                        c.pos.0,
                        c.pos.1,
                        c.pos.2,
                        if on { "" } else { " (revive_players off)" },
                        if watch { format!(", path {PATH_PARTIAL}") } else { String::new() },
                    );
                }
                // Spec 09: the frame watch starts with the try (with the switch off it only watches).
                rec.watch = None;
                if on {
                    let (slot, cleared) = revive_copy(c.chr);
                    rec.revived_at = Some(now);
                    if watch {
                        rec.watch = Some((now, Watch::new(cleared)));
                    }
                    let line = match slot {
                        SlotStop::Done => None,
                        SlotStop::Differs if !state.slot_left_out_logged => {
                            state.slot_left_out_logged = true;
                            Some(format!("revive_players: the slot restart differs at {REVIVE_SLOT_OFFSET:#x} — left out"))
                        }
                        SlotStop::NoAllocator if !rec.no_allocator_logged => {
                            rec.no_allocator_logged = true;
                            Some(format!("revive_players: {}'s copy's slot list has no allocator — the slot restart is left out", rec.name))
                        }
                        SlotStop::Differs | SlotStop::NoAllocator => None,
                    };
                    if let Some(line) = line
                        && take_line(&mut state.lines_by_player, c.steam_id)
                    {
                        log::info!("{line}");
                    }
                } else if watch {
                    rec.watch = Some((now, Watch::new(false)));
                }
            }
        }
    }
    // "After" lines that came due while their copy was not read (this game loading, the copy missing) belong to that
    // try only: dropped, so a pass does not run every frame for them and no stale line fires after the load.
    for rec in state.records.values_mut() {
        rec.after.retain(|(t, _)| *t > now);
    }
}

/// What the revive did with the fade-out slot stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SlotStop {
    Done,
    /// The function's bytes differ from the checked ones (install): left out.
    Differs,
    /// The copy's slot list has no allocator: left out this time.
    NoAllocator,
}

/// The off marker of the warn lines: the try they judge wrote nothing.
fn dry_text(dry: bool) -> &'static str {
    if dry { " (revive_players off: nothing was written)" } else { "" }
}

/// A load number as the lines print it (an older build sends 0).
fn load_text(load: u32) -> String {
    if load == 0 { "L?".to_string() } else { format!("L{load}") }
}

fn alphas_text(a: [f32; 3]) -> String {
    format!("{:.2} {:.2} {:.2}", a[0], a[1], a[2])
}

fn bit_text(b: Option<bool>) -> &'static str {
    match b {
        Some(true) => "1",
        Some(false) => "0",
        None => "?",
    }
}

/// One of the revive's own lines for `steam_id`'s copy: at most [`LINES_PER_PLAYER`] per player in a session and
/// [`LINES_MAX`] in all (one cap line each).
fn take_line(by_player: &mut HashMap<u64, u32>, steam_id: u64) -> bool {
    take_in(by_player, steam_id, LINES_PER_PLAYER, &LINES, LINES_MAX, "revive_players")
}

/// One of spec 09's probe lines (the +10 s after line, the re-death warning, the revived window): at most
/// [`PROBE_LINES_PER_PLAYER`] per player and [`PROBE_LINES_MAX`] in all in a session, apart from [`take_line`]'s budget.
fn take_probe_line(by_player: &mut HashMap<u64, u32>, steam_id: u64) -> bool {
    take_in(by_player, steam_id, PROBE_LINES_PER_PLAYER, &PROBE_LINES, PROBE_LINES_MAX, "revive_players probe")
}

/// One line of a budget: at most `per_player` for `steam_id` (the first refused line writes one cap line instead, so a
/// missing line is never read as a missing event) and `max` in all through `counter` (door_watch's cap line).
fn take_in(by_player: &mut HashMap<u64, u32>, steam_id: u64, per_player: u32, counter: &AtomicU32, max: u32, what: &str) -> bool {
    let n = by_player.entry(steam_id).or_insert(0);
    if *n >= per_player {
        if *n == per_player {
            *n += 1;
            log::info!("{what}: one player's share of these lines ({per_player}) is used up; nothing more of it is logged for that player this session");
        }
        return false;
    }
    *n += 1;
    crate::door_watch::take_line(counter, max, what)
}

/// Steam ids in the session's in-area warp fade list (their own fade hides and shows them).
fn fading_ids() -> Vec<u64> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        if s.stay_in_multiplay_area_warp_data.as_ptr().is_null() {
            return Vec::new();
        }
        s.stay_in_multiplay_area_warp_data.player_fade_tracker.iter().map(|e| e.steam_id).collect()
    })
    .unwrap_or_default()
}

/// The copy's character name as this game holds it (the logs' name; no id).
fn name_of(chr: usize) -> String {
    let data = crate::patch::field::<usize>(chr, std::mem::offset_of!(PlayerIns, player_game_data));
    let raw = crate::patch::field::<[u16; 17]>(data, std::mem::offset_of!(PlayerGameData, character_name));
    let len = raw.iter().position(|c| *c == 0).unwrap_or(raw.len());
    let name = String::from_utf16_lossy(&raw[..len]);
    if name.is_empty() { "another player".to_string() } else { name }
}

/// 2026-12-07b (follow_host's "moved on" message): the character name this game last read for a player's copy, by its
/// Steam id (`None`: no record, or the state busy).
pub(crate) fn name_of_player(steam_id: u64) -> Option<String> {
    let guard = lock_state()?;
    guard.as_ref()?.records.values().find(|r| r.steam_id == steam_id).map(|r| r.name.clone())
}

/// Every other player's copy in this game's player set at entry status 2 or 4 (the stuck copy of test 7 read status 2
/// for its whole held time; 4 is the normal one), with a session entry (a Steam id).
fn copies() -> Vec<Now> {
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        let main = wcm.main_player.as_ref().map(|p| p.as_ptr() as usize);
        let set = &wcm.player_chr_set;
        let mut out = Vec::new();
        for i in 0..set.capacity as usize {
            // SAFETY: an index inside the set's entry array.
            let entry = unsafe { set.entries.as_ptr().add(i) };
            // SAFETY: plain reads of the entry's pointer, status and target (raw bytes, no enum materialised).
            let (chr, status, target) = unsafe {
                (
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_ins)),
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_load_status).cast::<u8>()),
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_update_type).cast::<u8>()),
                )
            };
            let Some(chr) = chr else { continue };
            let addr = chr.as_ptr() as usize;
            if Some(addr) == main || !matches!(status, 2 | 4) {
                continue;
            }
            // SAFETY: a PlayerIns of the set; its session entry pointer is null-checked.
            let steam_id = unsafe {
                let p: &PlayerIns = chr.as_ref();
                let entry = p.session_manager_player_entry.as_ptr();
                if entry.is_null() { 0 } else { (*entry).steam_id }
            };
            if steam_id == 0 {
                continue;
            }
            out.push(read_copy(addr, steam_id, target));
        }
        out
    })
    .unwrap_or_default()
}

/// The death-done latch's word `[[chr+0x58]+0xC8]+0x24` (ChrCtrlModifier +0x24), if both pointers are there.
fn latch_word(chr: usize) -> Option<usize> {
    let holder = crate::patch::field::<usize>(chr, FIELD_LATCH_HOLDER);
    let block = crate::patch::field::<usize>(holder, FIELD_LATCH_BLOCK);
    (block >= 0x10000).then_some(block + FIELD_LATCH_WORD)
}

fn read_copy(chr: usize, steam_id: u64, target: u8) -> Now {
    use crate::patch::field;
    let alphas = [field::<f32>(chr, FIELD_ALPHA_A), field::<f32>(chr, FIELD_ALPHA_B), field::<f32>(chr, FIELD_ALPHA_C)];
    let latch = latch_word(chr).map(|w| field::<u32>(w, 0) & 1 != 0);
    let flags = field::<u8>(chr, FIELD_FLAGS_1C5);
    let mask = field::<u32>(chr, FIELD_MASK);
    let modules = field::<usize>(chr, std::mem::offset_of!(ChrIns, modules));
    let hp = field::<i32>(field::<usize>(modules, 0), FIELD_HP);
    let physics = field::<usize>(modules, std::mem::offset_of!(ChrInsModuleContainer, physics));
    let p = field::<[f32; 4]>(physics, std::mem::offset_of!(CSChrPhysicsModule, position));
    let block = field::<i32>(chr, std::mem::offset_of!(ChrIns, block_id)) as u32;
    Now {
        chr,
        steam_id,
        read: CopyRead { target, mask, latch: latch.unwrap_or(false), alpha_product: alphas[0] * alphas[1] * alphas[2] },
        alphas,
        mask_latched: field::<u32>(chr, FIELD_MASK_LATCHED),
        latch,
        death_flag: flags & DEATH_FLAG_BIT != 0,
        draw: flags & DRAW_FLAG_BIT != 0,
        hp,
        block,
        pos: (p[0], p[1], p[2]),
    }
}

/// Undo the copy's death fade, in the game's own restore order (`0x1403F5790`): the alphas, the fade-out slot stop, the
/// death-done latch, the death flag; then show_players handles the copy again. Game thread; `chr` is a copy found in this
/// game's player set this pass. Returns what became of the slot stop (the caller writes its capped line) and whether the
/// latch was cleared (its word was there).
fn revive_copy(chr: usize) -> (SlotStop, bool) {
    // SAFETY: the copy's own tint alpha fields (f32 at +0x240 and +0x248; +0x238 written as 8 bytes so +0x23C = 0, as the
    // game's restore does), on the game thread.
    unsafe {
        ((chr + FIELD_ALPHA_A) as *mut f32).write_volatile(1.0);
        ((chr + FIELD_ALPHA_B) as *mut u64).write_volatile(u64::from(1.0f32.to_bits()));
        ((chr + FIELD_ALPHA_C) as *mut f32).write_volatile(1.0);
    }
    let list = chr + FIELD_SLOT_LIST;
    let base = BASE.load(Ordering::Relaxed);
    // The list's allocator (+8) is what a new slot is made from; the game's restore calls this on any character.
    let slot = if !SLOT_OK.load(Ordering::Relaxed) || base == 0 {
        SlotStop::Differs
    } else if crate::patch::field::<usize>(list, 8) < 0x10000 {
        SlotStop::NoAllocator
    } else {
        type SlotStopFn = unsafe extern "system" fn(usize);
        // SAFETY: `0x14049AAA0` (its first 16 bytes checked at install) takes the character's slot list (ChrIns+0x308)
        // and stops its fade-out slot (making one if there is none, from the list's own allocator); the game's restore
        // calls it the same way on the game thread.
        let stop: SlotStopFn = unsafe { std::mem::transmute::<usize, SlotStopFn>(base + REVIVE_SLOT_OFFSET) };
        unsafe { stop(list) };
        SlotStop::Done
    };
    let latch = latch_word(chr);
    if let Some(word) = latch {
        // SAFETY: the copy's death-done latch word (both pointers checked), bit 0 cleared as the restore does at
        // `0x1403F58C3`.
        unsafe {
            let w = word as *mut u32;
            w.write_volatile(w.read_volatile() & !1);
        }
    }
    // SAFETY: the copy's flag byte ChrIns+0x1C5: the death flag (bit 7) cleared as the restore does.
    unsafe {
        let f = (chr + FIELD_FLAGS_1C5) as *mut u8;
        f.write_volatile(f.read_volatile() & !DEATH_FLAG_BIT);
    }
    crate::show_players::forget(chr);
    (slot, latch.is_some())
}

/// Spec 09: what the probe reads of a copy (each read null-checked by [`crate::patch::field`]; nothing written).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Probe {
    anim: i32,
    play_time: f32,
    ragdoll_state: u8,
    ragdoll_time: f32,
    latch: Option<bool>,
    death_flag: bool,
    wanted_1c9: bool,
    flags_1c8: u8,
    fall_1d: u8,
    action_34: i32,
    entry_0a: u8,
    hp: i32,
}

/// The probe's read of `chr` (a copy found in this game's player set this frame).
fn probe(chr: usize) -> Probe {
    use crate::patch::field;
    let modules = field::<usize>(chr, std::mem::offset_of!(ChrIns, modules));
    let time_act = field::<usize>(modules, std::mem::offset_of!(ChrInsModuleContainer, time_act));
    let (anim, play_time) = if time_act < 0x10000 {
        (0, 0.0)
    } else {
        let queue = time_act + std::mem::offset_of!(CSChrTimeActModule, anim_queue);
        let len = std::mem::size_of::<[CSChrTimeActModuleAnim; 10]>() / std::mem::size_of::<CSChrTimeActModuleAnim>();
        let idx = field::<u32>(time_act, std::mem::offset_of!(CSChrTimeActModule, read_idx)) as usize % len;
        let slot = queue + idx * std::mem::size_of::<CSChrTimeActModuleAnim>();
        (
            field::<i32>(slot, std::mem::offset_of!(CSChrTimeActModuleAnim, anim_id)),
            field::<f32>(slot, std::mem::offset_of!(CSChrTimeActModuleAnim, play_time)),
        )
    };
    let ctrl = field::<usize>(chr, FIELD_LATCH_HOLDER);
    let action = field::<usize>(modules, std::mem::offset_of!(ChrInsModuleContainer, action_flag));
    let fall = field::<usize>(modules, std::mem::offset_of!(ChrInsModuleContainer, fall));
    let entry = field::<usize>(chr, FIELD_ENTRY);
    Probe {
        anim,
        play_time,
        ragdoll_state: field::<u8>(ctrl, FIELD_RAGDOLL_STATE),
        ragdoll_time: field::<f32>(ctrl, FIELD_RAGDOLL_TIME),
        latch: latch_word(chr).map(|w| field::<u32>(w, 0) & 1 != 0),
        death_flag: field::<u8>(chr, FIELD_FLAGS_1C5) & DEATH_FLAG_BIT != 0,
        wanted_1c9: field::<u8>(chr, FIELD_FLAGS_1C9) & 0x80 != 0,
        flags_1c8: field::<u8>(chr, FIELD_FLAGS_1C8),
        fall_1d: field::<u8>(fall, FIELD_FALL_BYTE),
        action_34: field::<i32>(action, FIELD_ACTION_WORD),
        entry_0a: field::<u8>(entry, FIELD_ENTRY_FLAGS),
        hp: field::<i32>(field::<usize>(modules, 0), FIELD_HP),
    }
}

/// +0x1C8's probed bits (2, 3, 4 and 6) as the lines print them.
fn bits_1c8_text(b: u8) -> String {
    [2u8, 3, 4, 6].iter().map(|bit| format!("{bit}:{}", (b >> bit) & 1)).collect::<Vec<_>>().join(" ")
}

/// The after lines' probe part (spec 09).
fn probe_text(p: &Probe) -> String {
    format!(
        ", anim {} t {:.2} s, ragdoll {}/{:.2}, 1C9.7 {}, 1C8 {}, fall {}, action {}, entry 0A {:#04x}, path {PATH_PARTIAL}",
        p.anim,
        p.play_time,
        p.ragdoll_state,
        p.ragdoll_time,
        u8::from(p.wanted_1c9),
        bits_1c8_text(p.flags_1c8),
        p.fall_1d,
        p.action_34,
        p.entry_0a,
    )
}

/// Every other player's copy in this game's player set at entry status 2 or 4 (address and Steam id only; the frame
/// watch's cheap lookup, so no pointer is kept across frames).
fn set_members() -> Vec<(usize, u64)> {
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        let main = wcm.main_player.as_ref().map(|p| p.as_ptr() as usize);
        let set = &wcm.player_chr_set;
        let mut out = Vec::new();
        for i in 0..set.capacity as usize {
            // SAFETY: an index inside the set's entry array.
            let entry = unsafe { set.entries.as_ptr().add(i) };
            // SAFETY: plain reads of the entry's pointer and status (raw bytes, no enum materialised).
            let (chr, status) = unsafe {
                (std::ptr::read(std::ptr::addr_of!((*entry).chr_ins)), std::ptr::read(std::ptr::addr_of!((*entry).chr_load_status).cast::<u8>()))
            };
            let Some(chr) = chr else { continue };
            let addr = chr.as_ptr() as usize;
            if Some(addr) == main || !matches!(status, 2 | 4) {
                continue;
            }
            // SAFETY: a PlayerIns of the set; its session entry pointer is null-checked.
            let steam_id = unsafe {
                let p: &PlayerIns = chr.as_ref();
                let entry = p.session_manager_player_entry.as_ptr();
                if entry.is_null() { 0 } else { (*entry).steam_id }
            };
            if steam_id != 0 {
                out.push((addr, steam_id));
            }
        }
        out
    })
    .unwrap_or_default()
}

/// Spec 09, every frame while a revive's watch is due: the copy is looked up in the player set again (same address and
/// Steam id), its death-done latch read for [`revive::RE_DEATH_WINDOW`] (one warning when it is set again: the death
/// handler ran again) and its animation for [`revive::REVIVED_WINDOW`] (each change one line). Nothing while this game
/// loads; a copy gone from the set ends its watch.
fn watch_frame(state: &mut State, now: Instant) {
    if !state.records.values().any(|r| r.watch.is_some_and(|(at, _)| revive::watch_due(now.saturating_duration_since(at)))) {
        return;
    }
    if crate::join_speed::in_load() || !main_active() {
        return;
    }
    let members = set_members();
    for (chr, rec) in state.records.iter_mut() {
        let Some((at, mut w)) = rec.watch else { continue };
        let since = now.saturating_duration_since(at);
        if !revive::watch_due(since) || !members.contains(&(*chr, rec.steam_id)) {
            rec.watch = None;
            continue;
        }
        let p = probe(*chr);
        // docs/plans/2026-12-08/13 decision 5: "died again" only with HP 0 or a death animation.
        let re_death = revive::re_death_step(&mut w, p.latch, since, p.hp, p.anim);
        if re_death == revive::ReDeath::LatchOnly && take_probe_line(&mut state.probe_lines_by_player, rec.steam_id) {
            log::info!(
                "revive_players: {}'s copy's death-done latch set again {} ms after the revive, but it reads alive (HP {}, anim {}) — not counted as a death",
                rec.name,
                since.as_millis(),
                p.hp,
                p.anim
            );
        }
        if re_death == revive::ReDeath::Died && take_probe_line(&mut state.probe_lines_by_player, rec.steam_id) {
            log::warn!(
                "revive_players: {}'s copy died again {} ms after the revive (death-done latch set; anim {} t {:.2} s, HP {}, death flag {}) — no guard in this build (path {PATH_PARTIAL}); the viewer's next load cures it",
                rec.name,
                since.as_millis(),
                p.anim,
                p.play_time,
                p.hp,
                u8::from(p.death_flag),
            );
        }
        if revive::revived_anim(&mut w, p.anim, since) && take_probe_line(&mut state.probe_lines_by_player, rec.steam_id) {
            log::info!("revive_players: {}'s copy, revived {:.2} s ago: anim {} t {:.2} s", rec.name, since.as_secs_f32(), p.anim, p.play_time);
        }
        rec.watch = Some((at, w));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_builds_load_reads_as_unknown() {
        assert_eq!(load_text(0), "L?");
        assert_eq!(load_text(5), "L5");
    }

    #[test]
    fn an_unread_latch_prints_as_unknown() {
        assert_eq!(bit_text(Some(true)), "1");
        assert_eq!(bit_text(Some(false)), "0");
        assert_eq!(bit_text(None), "?");
        assert_eq!(alphas_text([1.0, 0.0, 0.5]), "1.00 0.00 0.50");
    }

    #[test]
    fn the_warn_lines_say_when_nothing_was_written() {
        assert_eq!(dry_text(false), "");
        assert!(dry_text(true).contains("revive_players off"));
    }

    #[test]
    fn each_player_gets_at_most_its_own_share_of_lines() {
        let mut by_player = HashMap::new();
        let written = (0..LINES_PER_PLAYER + 5).filter(|_| take_line(&mut by_player, 1)).count();
        assert_eq!(written as u32, LINES_PER_PLAYER);
        // Another player still has its own lines.
        assert!(take_line(&mut by_player, 2));
    }

    /// Spec 09: the probe's bit text and the after lines' probe part (the path is always partial in this build).
    #[test]
    fn the_probe_text_names_the_bits_and_the_path() {
        assert_eq!(bits_1c8_text(0), "2:0 3:0 4:0 6:0");
        assert_eq!(bits_1c8_text(0b0101_1100), "2:1 3:1 4:1 6:1");
        assert_eq!(bits_1c8_text(0x10), "2:0 3:0 4:1 6:0");
        let p = Probe { anim: 18060, play_time: 0.0, ragdoll_state: 3, ragdoll_time: 1.5, action_34: 99999, entry_0a: 1, ..Probe::default() };
        let text = probe_text(&p);
        assert!(text.contains("anim 18060 t 0.00 s"));
        assert!(text.contains("ragdoll 3/1.50"));
        assert!(text.contains("action 99999"));
        assert!(text.contains("entry 0A 0x01"));
        assert!(text.ends_with("path partial (the game's revive is not built: PORT item 134)"));
    }

    /// The probe's ChrCtrl offsets are the SDK's ragdoll fields; the time-act ring has the ten slots the read wraps on.
    #[test]
    fn the_probe_offsets_match_the_sdk() {
        assert_eq!(std::mem::offset_of!(eldenring::cs::ChrCtrl, chr_ragdoll_state), FIELD_RAGDOLL_STATE);
        assert_eq!(std::mem::offset_of!(eldenring::cs::ChrCtrl, ragdoll_revive_time), FIELD_RAGDOLL_TIME);
        assert_eq!(std::mem::offset_of!(ChrInsModuleContainer, action_flag), 0x8);
        assert_eq!(std::mem::offset_of!(ChrInsModuleContainer, fall), 0x70);
        assert_eq!(std::mem::size_of::<[CSChrTimeActModuleAnim; 10]>() / std::mem::size_of::<CSChrTimeActModuleAnim>(), 10);
    }

    /// Spec 09: the revive's own caps were raised; the probe has its own budget, room for three full revived windows.
    #[test]
    fn the_caps_leave_room_for_the_probe() {
        assert_eq!(LINES_PER_PLAYER, 60);
        assert_eq!(LINES_MAX, 300);
        assert_eq!(PROBE_LINES_PER_PLAYER, 126);
        assert_eq!(PROBE_LINES_MAX, 400);
        // A revive's probe lines: the +10 s after line, one re-death warning and a full revived window.
        const { assert!(3 * (2 + revive::REVIVED_LINES) <= PROBE_LINES_PER_PLAYER) };
    }

    /// Spec 09 review: several revives in one session, each with a full revived window, never use up the revive's own
    /// lines (faded, reviving, +1 s, +3 s, a warning); the probe stops at its own share and another player keeps its own.
    #[test]
    fn busy_revived_windows_leave_the_revive_lines_alone() {
        let lines = AtomicU32::new(0);
        let probe = AtomicU32::new(0);
        let mut by_player = HashMap::new();
        let mut probe_by_player = HashMap::new();
        let (mut revive_lines, mut probe_lines) = (0u32, 0u32);
        for _ in 0..8 {
            for _ in 0..5 {
                revive_lines += u32::from(take_in(&mut by_player, 1, LINES_PER_PLAYER, &lines, LINES_MAX, "t"));
            }
            for _ in 0..2 + revive::REVIVED_LINES {
                probe_lines += u32::from(take_in(&mut probe_by_player, 1, PROBE_LINES_PER_PLAYER, &probe, PROBE_LINES_MAX, "t"));
            }
        }
        assert_eq!(revive_lines, 8 * 5, "every revive line of eight revives is written");
        assert_eq!(probe_lines, PROBE_LINES_PER_PLAYER, "the probe stops at its own share");
        assert!(take_in(&mut probe_by_player, 2, PROBE_LINES_PER_PLAYER, &probe, PROBE_LINES_MAX, "t"), "another player has its own");
        // The +10 s after line is the probe's; +1 s and +3 s are build 23's.
        assert!(revive::after_is_probe(10));
        assert!(!revive::after_is_probe(1) && !revive::after_is_probe(3));
    }
}
