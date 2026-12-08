//! Crit co-op: let co-op partners damage an enemy during a critical (riposte / backstab / guard
//! counter) animation, instead of the enemy being invulnerable to everyone but the player who
//! landed the crit. Ported from the sibling `er-crit-coop` mod (same author/SDK) into this project's
//! [`Feature`] model. Host-enforced like [`death_debuffs`](super::death_debuffs) so the whole party
//! agrees on the rule; on by default.
//!
//! ## Mechanism (RE note, so it can be re-derived after a game update)
//! Vanilla makes the crit victim invulnerable for the crit window via TAE "Event Type 0, action 67
//! (Invincible excluding Throw Attacks)" — a runtime flag on the enemy's `ChrIns`, not reachable
//! from `regulation.bin` params. The `fromsoftware-rs` SDK exposes it as a typed field
//! (`CSChrActionFlagModule` `action_modifiers_flags::invincible_excluding_throw_attacks_defender`),
//! so the feature clears it each frame; the enemy then stays damageable during the crit.
//!
//! ## Which enemies (build 24, live switch `crit_every_enemy`)
//! Build 23 and the upstream port cleared the flag on every character of `open_field_chr_set` only.
//! That set holds the open world's characters; every legacy dungeon, castle, catacomb and boss arena
//! keeps its characters in its own map-block set (`WorldChrMan::chr_sets`), so in the owner's
//! 2026-12-08 playthrough (Stormveil, Margit, Godrick) the feature never cleared anything: one enemy
//! was ever cleared in every log on record. It also cleared the flag on anything in that set, crit or
//! not, and the same TAE flag can mark scripted moves (boss phase changes, cinematic grabs).
//!
//! With `crit_every_enemy` on (default): every map character set is walked (the open field and the
//! map-block sets; never the player, ghost, spirit-summon or debug sets), only `Active` entries, never
//! a friendly character (this player, phantoms, NPC summons by chr type), and the flag is cleared
//! only while the enemy is in a crit: its throw node says it is being thrown (states 4/6), a player
//! in this game is throwing (states 3/5: covers a copy whose own throw node this game may not update),
//! or the enemy was thrown within [`TAIL_MS`] (the get-up after a riposte). A flag up with no throw
//! seen is a scripted move and keeps its vanilla invulnerability; it is logged once per enemy so the
//! next playthrough shows whether a crit on a copy was missed. Off: build 23's open-field-only clear.
//!
//! ## Why this phase / why it's safe
//! Registers in `WorldChrMan_PostPhysics` (the project's worked example). Safety here is
//! **frame-ordering, not thread exclusivity**: this phase runs *after* the character behavior update
//! has (re)set the flag for the frame and *before* `DmgMan` reads it later in the same frame, so
//! clearing it makes the enemy damageable for that frame's damage pass. Running inside the game's own
//! scheduled phase (vs a free-running background thread) means we touch `ChrIns` in step with the
//! frame instead of racing the behavior/damage phases that own those writes.
//!
//! Caveat: the flag shares a `u64` word with other action-modifier bits, and the SDK setter is a
//! read-modify-write of that word. That's fine as long as nothing else writes the word during this
//! phase (the behavior phase that set these bits has already run for the frame).
//!
//! Load-status guard: the map sets are read through `presence_probe::walk_entries` (raw entry
//! reads, no reference to an enum field), and only `Active` entries are touched; an entry mid-init or
//! mid-teardown can hand back a `ChrIns` whose module pointers aren't wired up (a UAF, a segfault the
//! per-feature `catch_unwind` cannot catch). `chr_flags1c8.is_active()` is still checked before
//! `modules` is touched, as `sdk::with_active_main_player` does.

use std::collections::HashMap;
use std::ptr::NonNull;

use eldenring::cs::{CSTaskGroupIndex, ChrIns, ChrSet, WorldChrMan};
use unseamless_core::util::Latch;

use crate::feature::{Feature, Tick};
use crate::features::presence_probe::{walk_entries, STATUS_ACTIVE};

/// After the throw node last said "thrown", the flag is still cleared this long (the get-up).
const TAIL_MS: u64 = 3_000;
/// A flag up this long with no throw seen is logged once per enemy (a scripted move, or a missed crit).
const UNTHROWN_NOTE_MS: u64 = 300;
/// An enemy not seen with its flag up for this long is forgotten (the next crit logs again).
const FORGET_MS: u64 = 30_000;
/// Info lines per session (each crit opened, each "kept invincible" note); one cap line after.
const LINES_MAX: u32 = 80;
/// Chr types that are never touched: this player, phantoms (white, duelist, gray, blue), NPC summons.
const FRIENDLY: [i32; 6] = [0, 1, 2, 8, 17, 19];
const CHR_TYPE: usize = std::mem::offset_of!(ChrIns, chr_type);

/// One enemy whose flag was seen up (keyed by its `ChrIns` address; an address reused within
/// [`FORGET_MS`] only costs a log line).
#[derive(Default)]
struct Seen {
    /// Last time its throw node said "thrown" (4/6).
    thrown_ms: Option<u64>,
    /// When its flag went up in this stretch with no crit (for the "kept invincible" note).
    unthrown_since: Option<u64>,
    /// This crit was logged as opened (reset when the flag drops).
    open: bool,
    /// The "kept invincible" note was written for this enemy.
    noted: bool,
    /// Last time its flag was seen up.
    last_ms: u64,
}

/// Why a flagged enemy counts as in a crit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Why {
    Thrown,
    PlayerThrowing,
    AfterThrow,
}

impl Why {
    fn words(self) -> &'static str {
        match self {
            Why::Thrown => "its throw node says thrown",
            Why::PlayerThrowing => "a player is throwing",
            Why::AfterThrow => "its get-up after the throw",
        }
    }
}

/// The crit decision (pure): thrown now, a player throwing, or within the tail of its last throw.
fn crit_why(thrown_now: bool, player_throwing: bool, thrown_ms: Option<u64>, now: u64) -> Option<Why> {
    if thrown_now {
        Some(Why::Thrown)
    } else if player_throwing {
        Some(Why::PlayerThrowing)
    } else if thrown_ms.is_some_and(|t| now.saturating_sub(t) <= TAIL_MS) {
        Some(Why::AfterThrow)
    } else {
        None
    }
}

#[derive(Default)]
pub struct CritCoop {
    /// Announce enable/disable once, not every frame.
    latch: Latch<bool>,
    /// Total flags cleared since install, for an occasional debug heartbeat.
    clears: u64,
    /// Enemies seen with their flag up.
    seen: HashMap<usize, Seen>,
    /// Crits opened to everyone this session (info lines are capped, this count is not).
    opened: u64,
    /// Info lines written this session.
    lines: u32,
    /// Last sweep of `seen`.
    swept_ms: u64,
}

impl CritCoop {
    pub fn new() -> Self {
        Self::default()
    }

    fn line(&mut self, text: String) {
        if self.lines < LINES_MAX {
            self.lines += 1;
            log::info!("{text}");
        } else if self.lines == LINES_MAX {
            self.lines += 1;
            log::info!("crit co-op: {LINES_MAX} lines written; crits go on being opened silently ({} so far)", self.opened);
        }
    }

    /// Build 23's clear (switch `crit_every_enemy` off): the open field's characters only, every frame
    /// the flag is up, crit or not.
    fn open_field_only(&mut self) {
        let _ = crate::sdk::with_instance_mut::<WorldChrMan, _>(|wcm| {
            for chr in wcm.open_field_chr_set.base.characters() {
                if !chr.chr_flags1c8.is_active() {
                    continue;
                }
                let flags = &mut chr.modules.action_flag.action_modifiers_flags;
                if flags.invincible_excluding_throw_attacks_defender() {
                    flags.set_invincible_excluding_throw_attacks_defender(false);
                    self.clears += 1;
                    if self.clears <= 5 || self.clears.is_multiple_of(500) {
                        log::debug!(
                            "crit co-op: cleared crit-invuln on cid={} (total {})",
                            chr.character_id,
                            self.clears,
                        );
                    }
                }
            }
        });
    }

    /// One `Active` map character: clear its flag if it is an enemy in a crit.
    fn consider(&mut self, chr: NonNull<ChrIns>, now: u64, player_throwing: bool) {
        let addr = chr.as_ptr() as usize;
        // SAFETY: an `Active` entry's `ChrIns` (walk_entries' gate in the caller); a plain i32 field read
        // without forming a reference to the SDK's enum (an unknown value would be invalid as the enum).
        let chr_type = unsafe { (addr as *const u8).add(CHR_TYPE).cast::<i32>().read_unaligned() };
        if FRIENDLY.contains(&chr_type) {
            return;
        }
        // SAFETY: as above; the game thread in WorldChrMan_PostPhysics, as build 23's open-field walk.
        let chr = unsafe { &mut *chr.as_ptr() };
        if !chr.chr_flags1c8.is_active() {
            return;
        }
        let cid = chr.character_id;
        let flags = &mut chr.modules.action_flag.action_modifiers_flags;
        if !flags.invincible_excluding_throw_attacks_defender() {
            if let Some(seen) = self.seen.get_mut(&addr) {
                seen.open = false;
                seen.unthrown_since = None;
            }
            return;
        }
        let throw = crate::claim_watch::throw_of(addr);
        let thrown_now = matches!(throw, 4 | 6);
        let seen = self.seen.entry(addr).or_default();
        seen.last_ms = now;
        if thrown_now {
            seen.thrown_ms = Some(now);
        }
        let why = crit_why(thrown_now, player_throwing, seen.thrown_ms, now);
        let mut text = None;
        match why {
            Some(why) => {
                flags.set_invincible_excluding_throw_attacks_defender(false);
                self.clears += 1;
                seen.unthrown_since = None;
                if !seen.open {
                    seen.open = true;
                    self.opened += 1;
                    text = Some(format!(
                        "crit co-op: enemy cid {cid} (chr type {chr_type}) can be hit by everyone during its crit ({}; crit #{} this session)",
                        why.words(),
                        self.opened
                    ));
                }
            }
            None => {
                let since = *seen.unthrown_since.get_or_insert(now);
                let ms = now.saturating_sub(since);
                if !seen.noted && ms >= UNTHROWN_NOTE_MS {
                    seen.noted = true;
                    text = Some(format!(
                        "crit co-op: enemy cid {cid} (chr type {chr_type}) kept its vanilla invincibility: the flag is up {ms} ms with no throw seen (a scripted move, or a crit this game does not see; throw state {throw})"
                    ));
                }
            }
        }
        if let Some(text) = text {
            self.line(text);
        }
    }
}

impl Feature for CritCoop {
    fn name(&self) -> &'static str {
        "crit-coop"
    }

    fn phase(&self) -> CSTaskGroupIndex {
        // After the behavior update (which sets the flag) and before `DmgMan` reads it — see module docs.
        CSTaskGroupIndex::WorldChrMan_PostPhysics
    }

    fn on_frame(&mut self, _tick: Tick) {
        // Host-enforced toggle (synced via SharedSettings). Off ⇒ do nothing this frame, so the flag
        // resumes its vanilla behavior. Announce only on enable/disable.
        let enabled = crate::state::with(|c| c.gameplay.crit_coop);
        if self.latch.changed(&enabled) {
            log::info!(
                "crit co-op {} ({})",
                if enabled { "enabled" } else { "disabled" },
                if crate::solo_rules::live_crit_every_enemy() {
                    "every enemy set, during crits only"
                } else {
                    "open field only (build 23)"
                }
            );
        }
        if !enabled {
            return;
        }
        if !crate::solo_rules::live_crit_every_enemy() {
            self.open_field_only();
            return;
        }

        let now = crate::net_watch::mono_ms();
        // `None` = no WorldChrMan singleton yet (menu / loading); nothing to clear, retry next frame.
        let _ = crate::sdk::with_instance_mut::<WorldChrMan, _>(|wcm| {
            // The sets that hold players, ghosts, spirit summons and debug characters: never walked.
            let skip = [
                wcm.player_chr_set.entries.as_ptr() as usize,
                wcm.ghost_chr_set.entries.as_ptr() as usize,
                wcm.summon_buddy_chr_set.entries.as_ptr() as usize,
                wcm.debug_chr_set.entries.as_ptr() as usize,
            ];
            let player_throwing = walk_entries(&wcm.player_chr_set).any(|(_, status, _, chr)| {
                status == STATUS_ACTIVE && matches!(crate::claim_watch::throw_of(chr.as_ptr() as usize), 3 | 5)
            });
            let open_field: &ChrSet<ChrIns> = &wcm.open_field_chr_set.base;
            let open_ptr = open_field.entries.as_ptr() as usize;
            let mut sets: Vec<&ChrSet<ChrIns>> = vec![open_field];
            for set in wcm.chr_sets.iter().flatten() {
                let set: &ChrSet<ChrIns> = set;
                let ptr = set.entries.as_ptr() as usize;
                if ptr != open_ptr && !skip.contains(&ptr) {
                    sets.push(set);
                }
            }
            for set in sets {
                for (_, status, _, chr) in walk_entries(set) {
                    if status == STATUS_ACTIVE {
                        self.consider(chr, now, player_throwing);
                    }
                }
            }
        });

        if now.saturating_sub(self.swept_ms) >= 10_000 {
            self.swept_ms = now;
            self.seen.retain(|_, s| now.saturating_sub(s.last_ms) < FORGET_MS);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Crit co-op (owner 2026-12-08): the flag is cleared only in a crit (thrown, a player throwing, or the
    /// get-up within the tail); a flag up with no throw seen keeps its vanilla invulnerability.
    #[test]
    fn only_a_crit_opens_the_enemy() {
        assert_eq!(crit_why(true, false, None, 1_000), Some(Why::Thrown));
        assert_eq!(crit_why(false, true, None, 1_000), Some(Why::PlayerThrowing));
        assert_eq!(crit_why(false, false, Some(1_000), 1_000 + TAIL_MS), Some(Why::AfterThrow));
        assert_eq!(crit_why(false, false, Some(1_000), 1_001 + TAIL_MS), None);
        assert_eq!(crit_why(false, false, None, 1_000), None);
    }

    /// Players, phantoms and NPC summons are never opened; enemies (chr type 5 or none) are.
    #[test]
    fn friendly_characters_are_never_touched() {
        for friendly in [0, 1, 2, 8, 17, 19] {
            assert!(FRIENDLY.contains(&friendly));
        }
        for enemy in [-1, 5, 20, 21] {
            assert!(!FRIENDLY.contains(&enemy));
        }
    }
}
