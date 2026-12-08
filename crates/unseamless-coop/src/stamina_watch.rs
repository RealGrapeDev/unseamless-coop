//! Stamina probes, log only (live switch `stamina_watch`; docs/plans/2026-12-06/05-stamina-death-debuff.md, PORT item
//! 111). Build 21's guest regenerated stamina at a third of the normal rate for about 4 minutes (our own Emaciation
//! from the Grafted Scion's scripted loss); these lines let the next run measure each game's real regen and name every
//! active effect that changes it, so a second cause would show.
//!
//! - **The regen trace** ([`StaminaWatch`], WorldChrMan PostPhysics): when the local player's stamina rises for 1 s
//!   with no drop and no stall, the rate in points per second, at most every 10 s, with the effects' sum and the
//!   debuff state. Expected: 45 x the game's own scaling (equip load, animation) with no debuff, about 40 with the new
//!   Emaciation (-5).
//! - **The stamina section** ([`report_fields`] in every periodic diag block, [`StaminaWatch`] 2 s after each load
//!   end): the local player's active SpEffects whose row changes stamina (recover speed, change rate, change point),
//!   the sum the game adds to its base 45 (entries it skips marked), the chr type and the recovery modifier.
//! - **The event SpEffect log** (solo_rules' hook on the event/talk-script SpEffect apply): the first apply of each
//!   (effect, entity) pair with its row's stamina fields, then one count line per pair every 60 s while it repeats and
//!   one when it stops (its last applies and how long ago the last one was; [`EffectCounts::stopped`], from the frame
//!   tick), at most [`EFFECT_LOG_MAX`] lines with one cap line (build 21 stopped silently after 600 lines: the guest's
//!   cap hit at 00:30, before Margit).
//!
//! The regen sum (static, 2.7.2.0): `0x1404F7EB0` walks the player's SpEffect entries (next at +0x30), skips an entry
//! whose flag word +0x60 has any of [`ENTRY_SKIP_MASK`], and sums each row's `stamina_recover_change_speed` (+0xB8);
//! its caller `0x1406579B0` adds the base 45.0 at `0x143B3AC20` (`unseamless_core::death_debuffs::BASE_STAMINA_RECOVERY`).
//! Every read here goes through the SDK's live objects (the active main player, the param repository behind its
//! loaded check); no OS call, nothing per frame beyond the player's stamina.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64};
use std::time::Instant;

use eldenring::cs::{CSTaskGroupIndex, SoloParam, SoloParamRepository, SpEffectParam};
use fromsoftware_shared::Subclass;

use crate::feature::{Feature, Tick};

/// The entry flag word's offset in a SpEffect entry (read by `0x1404F7EB0`; inside the SDK's 0x78-byte entry).
const ENTRY_FLAGS: usize = 0x60;
/// Entries with any of these flag bits are left out of the game's regen sum (`0x1404F7EB0`).
pub(crate) const ENTRY_SKIP_MASK: u32 = 0x800C_0003;
/// At most this many entries are walked (a broken list cannot hold the game thread).
const MAX_EFFECTS: usize = 128;

/// The event SpEffect log's line cap (one cap line after it).
pub(crate) const EFFECT_LOG_MAX: u32 = 1000;
/// A pair that keeps being applied gets one count line per this many seconds.
pub(crate) const EFFECT_COUNT_EVERY: f64 = 60.0;
/// A pair with uncounted applies and none for this long has stopped: its count line is written then (at most one line
/// per pair per [`EFFECT_COUNT_EVERY`] still), so the log shows when a repeating effect ended.
pub(crate) const EFFECT_STOP_AFTER: f64 = 10.0;
/// The frame tick looks for stopped pairs this often (seconds).
const EFFECT_FLUSH_EVERY: f64 = 1.0;
static EFFECT_LINES: AtomicU32 = AtomicU32::new(0);
static EFFECT_LOG: Mutex<Option<(Instant, EffectCounts)>> = Mutex::new(None);
/// docs/plans/2026-12-07c/11-logs-that-last-and-fewer-hitches.md decision 1 (live switch `log_budgets`): build 23's
/// session cap ([`EFFECT_LOG_MAX`]) ran out on the host at 01:56:32, before Margit. With the switch the log has
/// [`EFFECT_LOAD_MAX`] lines per load (one cap line), and each load starts its pairs over (their entities are the load's)
/// after writing the count line of every pair with applies not yet in a line. Review of the spec: its 200 a load would
/// last about 3 minutes at build 23's rate (1000 lines in 16 minutes), less than build 23 wrote, so a load keeps build
/// 23's whole-session number; the session total is only a safety cap ([`EFFECT_SAFETY_MAX`], on [`EFFECT_LINES`]).
const EFFECT_LOAD_MAX: u32 = 1000;
const EFFECT_SAFETY_MAX: u32 = 10_000;
static EFFECT_LOAD_LINES: AtomicU64 = AtomicU64::new(0);

/// A regen window: stamina rising this long with no drop and no stall gives a rate.
pub(crate) const REGEN_WINDOW: f64 = 1.0;
/// At most one regen line per this many seconds.
pub(crate) const REGEN_EVERY: f64 = 10.0;
/// No rise for this long ends the window (an animation that stops regen, a guard): only a truly rising stretch counts.
pub(crate) const REGEN_STALL: f64 = 0.3;
/// A frame gap longer than this (a load, a pause) ends the window.
pub(crate) const REGEN_GAP: f64 = 0.5;
/// The section line follows a load end after this many seconds (the death debuffs' self-heal re-applies its rows on
/// the load's first frame).
const LOAD_LINE_AFTER: f64 = 2.0;

/// What one event SpEffect apply writes (pure, [`EffectCounts::step`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum EffectStep {
    /// The first apply of this (effect, entity) pair: its line, with the row's stamina fields.
    First,
    /// The pair kept being applied: `applies` more since its last line, over `secs` seconds.
    Count { applies: u32, secs: f64 },
    /// Counted, nothing written.
    Quiet,
}

/// One (effect id, entity) pair's counts (pure).
#[derive(Clone, Copy)]
struct Pair {
    /// When the pair's last line was written.
    line_at: f64,
    /// Applies since that line.
    applies: u32,
    /// The pair's last apply.
    last: f64,
}

/// A pair that stopped with applies not yet in a line ([`EffectCounts::stopped`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Stopped {
    pub id: i32,
    pub entity: u32,
    /// Applies since the pair's last line.
    pub applies: u32,
    /// From the pair's last line to its last apply.
    pub secs: f64,
    /// Since the last apply.
    pub quiet: f64,
}

/// Per (effect id, entity) pair: when its last line was written, the applies since and the last apply (pure).
#[derive(Default)]
pub(crate) struct EffectCounts {
    pairs: HashMap<(i32, u32), Pair>,
    /// The load the pairs belong to (`log_budgets`; [`EffectCounts::start_load`]).
    load: u32,
}

impl EffectCounts {
    /// The step for an apply of `id` on `entity` at `now` seconds. A new pair writes its first line (no new pair once
    /// [`EFFECT_LOG_MAX`] pairs are known: the lines are capped there anyway); a repeat is counted, and the first repeat
    /// [`EFFECT_COUNT_EVERY`] seconds or more after the pair's last line writes the count (this apply included).
    pub(crate) fn step(&mut self, id: i32, entity: u32, now: f64) -> EffectStep {
        if let Some(p) = self.pairs.get_mut(&(id, entity)) {
            p.applies = p.applies.saturating_add(1);
            p.last = now;
            let secs = now - p.line_at;
            if secs >= EFFECT_COUNT_EVERY {
                let out = EffectStep::Count { applies: p.applies, secs };
                p.line_at = now;
                p.applies = 0;
                return out;
            }
            return EffectStep::Quiet;
        }
        if self.pairs.len() >= EFFECT_LOG_MAX as usize {
            return EffectStep::Quiet;
        }
        self.pairs.insert((id, entity), Pair { line_at: now, applies: 0, last: now });
        EffectStep::First
    }

    /// `log_budgets` (spec 2026-12-07c/11): a new load starts the pairs over, so each load's first applies are written
    /// again within its own budget. None in the same load; else the pairs of the old load with applies not yet in a line
    /// (review: their count line is written before they are dropped, as [`EffectCounts::stopped`] would have; `quiet`
    /// from the last apply to `now`).
    pub(crate) fn start_load(&mut self, load: u32, now: f64) -> Option<Vec<Stopped>> {
        if load == self.load {
            return None;
        }
        self.load = load;
        let mut pending: Vec<Stopped> = self
            .pairs
            .iter()
            .filter(|(_, p)| p.applies > 0)
            .map(|(&(id, entity), p)| Stopped { id, entity, applies: p.applies, secs: p.last - p.line_at, quiet: now - p.last })
            .collect();
        pending.sort_by_key(|s| (s.id, s.entity));
        self.pairs.clear();
        Some(pending)
    }

    /// The pairs that stopped by `now` (spec 05 review): applies not yet in a line, none for [`EFFECT_STOP_AFTER`]
    /// seconds and [`EFFECT_COUNT_EVERY`] since the pair's last line (still one line per pair per minute). Each is
    /// counted as written (a later apply starts the pair's next minute).
    pub(crate) fn stopped(&mut self, now: f64) -> Vec<Stopped> {
        let mut out = Vec::new();
        for (&(id, entity), p) in &mut self.pairs {
            if p.applies > 0 && now - p.last >= EFFECT_STOP_AFTER && now - p.line_at >= EFFECT_COUNT_EVERY {
                out.push(Stopped { id, entity, applies: p.applies, secs: p.last - p.line_at, quiet: now - p.last });
                p.line_at = now;
                p.applies = 0;
            }
        }
        out
    }
}

/// Whether the event SpEffect log may still write (one load: the hook's gate before any work).
pub(crate) fn effect_log_open() -> bool {
    if crate::solo_rules::live_log_budgets() {
        return crate::door_watch::load_cap_open(&EFFECT_LOAD_LINES, crate::world_load::seq(), EFFECT_LOAD_MAX)
            && crate::door_watch::cap_open(&EFFECT_LINES, EFFECT_SAFETY_MAX);
    }
    crate::door_watch::cap_open(&EFFECT_LINES, EFFECT_LOG_MAX)
}

/// One line of the event SpEffect log: the session cap, or with `log_budgets` the load's and the safety cap.
fn effect_take_line() -> bool {
    if crate::solo_rules::live_log_budgets() {
        return crate::door_watch::take_load_line(
            &EFFECT_LOAD_LINES,
            crate::world_load::seq(),
            EFFECT_LOAD_MAX,
            "solo_rules: event SpEffect log",
        ) && crate::door_watch::take_line(&EFFECT_LINES, EFFECT_SAFETY_MAX, "solo_rules: event SpEffect log (whole session)");
    }
    crate::door_watch::take_line(&EFFECT_LINES, EFFECT_LOG_MAX, "solo_rules: event SpEffect log")
}

/// With `log_budgets`, the pairs of an older load are dropped, each with applies not yet in a line getting its count line
/// first.
fn effect_load(counts: &mut EffectCounts, now: f64) {
    if !crate::solo_rules::live_log_budgets() {
        return;
    }
    // Review of spec 2026-12-08/14: the pending lines belong to the load that ended, so they are admitted against it
    // (the caps' scope is still that load here: every admit runs after this, under the same lock).
    let ended = u64::from(counts.load);
    let Some(pending) = counts.start_load(crate::world_load::seq(), now) else { return };
    for s in pending {
        if !effect_pending_line(ended, s.id, s.entity) {
            continue;
        }
        if !effect_take_line() {
            break;
        }
        log::info!("{}", pending_text(&s));
    }
}

/// docs/plans/2026-12-08/14-smaller-logs-and-missing-probes.md decision 1 (`log_budgets`): one (SpEffect, entity) pair
/// writes [`EFFECT_PAIR_LINES`](unseamless_core::log_budget::EFFECT_PAIR_LINES) lines a load (its first line and one
/// count line), and one SpEffect's first lines go to [`EFFECT_ENTITIES`](unseamless_core::log_budget::EFFECT_ENTITIES)
/// entities a load (build 24: 9645 and 9629 on every entity of a group, about 2,400 lines). The pairs keep being counted.
#[derive(Default)]
pub(crate) struct EffectCaps {
    pairs: unseamless_core::log_budget::PerKey<(i32, u32)>,
    entities: unseamless_core::log_budget::PerKey<i32>,
}

/// Which cap a pair's line met (pure, [`EffectCaps::admit`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EffectCap {
    Write,
    /// The first entity over one effect's entities: that cap's line.
    EntityCap,
    /// The first pair over its lines: that cap's line.
    PairCap,
    Skip,
}

impl EffectCaps {
    /// One line of the pair (`first`: its first line this load) in load `load` (pure). A count line of a pair whose
    /// first line was not written is not written either.
    pub(crate) fn admit(&mut self, load: u64, id: i32, entity: u32, first: bool) -> EffectCap {
        use unseamless_core::log_budget::{Admit, EFFECT_ENTITIES, EFFECT_PAIR_LINES};
        if first {
            match self.entities.admit(load, id, EFFECT_ENTITIES) {
                Admit::Write => {}
                Admit::Cap => return EffectCap::EntityCap,
                Admit::Skip => return EffectCap::Skip,
            }
        } else if !self.pairs.known(load, &(id, entity)) {
            return EffectCap::Skip;
        }
        match self.pairs.admit(load, (id, entity), EFFECT_PAIR_LINES) {
            Admit::Write => EffectCap::Write,
            Admit::Cap => EffectCap::PairCap,
            Admit::Skip => EffectCap::Skip,
        }
    }
}

impl EffectCaps {
    /// Whether a pair's count line at the end of load `ended` is written (pure; review of spec 2026-12-08/14): once per
    /// pair whose first line was written in that load, past its 2 lines too, since that line carries the applies the
    /// pair's cap line said were counted. A pair whose first line was cut gets none.
    pub(crate) fn admit_pending(&self, ended: u64, id: i32, entity: u32) -> bool {
        self.pairs.known(ended, &(id, entity))
    }
}

static EFFECT_CAPS: Mutex<Option<EffectCaps>> = Mutex::new(None);

/// Whether a pair's load-end count line is written ([`EffectCaps::admit_pending`]; a busy lock skips the line).
fn effect_pending_line(ended: u64, id: i32, entity: u32) -> bool {
    if !crate::solo_rules::live_log_budgets() {
        return true;
    }
    let Ok(g) = EFFECT_CAPS.try_lock() else { return false };
    g.as_ref().is_some_and(|c| c.admit_pending(ended, id, entity))
}

/// Whether a pair's line is written under decision 1's caps (the cap lines written here; a busy lock skips the line).
fn effect_pair_line(id: i32, entity: u32, first: bool) -> bool {
    use unseamless_core::log_budget::{EFFECT_ENTITIES, EFFECT_PAIR_LINES, Per, cap_line};
    if !crate::solo_rules::live_log_budgets() {
        return true;
    }
    let load = u64::from(crate::world_load::seq());
    let step = {
        let Ok(mut g) = EFFECT_CAPS.try_lock() else { return false };
        g.get_or_insert_with(Default::default).admit(load, id, entity, first)
    };
    match step {
        EffectCap::Write => true,
        EffectCap::EntityCap => {
            log::info!("{} (first: SpEffect {id}; its other entities are counted)", cap_line("entities of one SpEffect", EFFECT_ENTITIES, Per::Load));
            false
        }
        EffectCap::PairCap => {
            log::info!(
                "{} (first: SpEffect {id} on entity {entity}; its applies are counted)",
                cap_line("lines of one SpEffect on one entity", EFFECT_PAIR_LINES, Per::Load)
            );
            false
        }
        EffectCap::Skip => false,
    }
}

/// The count line of a pair dropped at a new load (pure).
fn pending_text(s: &Stopped) -> String {
    format!(
        "solo_rules: SpEffect {} on entity {}: {} more applies in {:.0} s, then a new load ({:.0} s after the last)",
        s.id, s.entity, s.applies, s.secs, s.quiet
    )
}

/// One event/talk-script SpEffect apply in a session (solo_rules' hook, game thread): the first line of its pair with
/// the row's stamina fields, or a count line, inside the cap. A busy lock skips the apply (never waits).
pub(crate) fn log_effect_apply(id: i32, entity: u32, source: &str, caller: usize) {
    let Ok(mut guard) = EFFECT_LOG.try_lock() else { return };
    let (start, counts) = guard.get_or_insert_with(|| (Instant::now(), EffectCounts::default()));
    let now = start.elapsed().as_secs_f64();
    effect_load(counts, now);
    match counts.step(id, entity, now) {
        EffectStep::First => {
            if effect_pair_line(id, entity, true) && effect_take_line() {
                log::info!(
                    "solo_rules: SpEffect {id} applied to entity {entity} by {source} (caller rva {caller:#x}) (row stamina: {})",
                    row_text(row_stamina(id))
                );
            }
        }
        EffectStep::Count { applies, secs } => {
            if effect_pair_line(id, entity, false) && effect_take_line() {
                log::info!("solo_rules: SpEffect {id} on entity {entity}: {applies} more applies in {secs:.0} s");
            }
        }
        EffectStep::Quiet => {}
    }
}

/// The frame tick (StaminaWatch, about once a second): the count line of every pair that stopped, inside the cap. A
/// busy lock skips this round.
fn flush_effect_log() {
    if !effect_log_open() {
        return;
    }
    let Ok(mut guard) = EFFECT_LOG.try_lock() else { return };
    let Some((start, counts)) = guard.as_mut() else { return };
    let now = start.elapsed().as_secs_f64();
    effect_load(counts, now);
    for s in counts.stopped(now) {
        if !effect_pair_line(s.id, s.entity, false) {
            continue;
        }
        if !effect_take_line() {
            break;
        }
        log::info!(
            "solo_rules: SpEffect {} on entity {}: {} more applies in {:.0} s, then none for {:.0} s",
            s.id,
            s.entity,
            s.applies,
            s.secs,
            s.quiet
        );
    }
}

/// A row's stamina fields: (stamina_recover_change_speed, change_stamina_rate, change_stamina_point).
type RowStamina = (i32, f32, i32);

/// The SpEffectParam table is loaded (the repository's own fallible check; a lookup before it would panic).
fn speffect_params_ready(repo: &SoloParamRepository) -> bool {
    repo.solo_param_holders.get(SpEffectParam::INDEX as usize).and_then(|h| h.get_res_cap(0)).is_some()
}

/// Row `id`'s stamina fields, if the param table is loaded and holds the row.
fn row_stamina(id: i32) -> Option<RowStamina> {
    let id = u32::try_from(id).ok()?;
    crate::sdk::with_instance::<SoloParamRepository, _>(|repo| {
        if !speffect_params_ready(repo) {
            return None;
        }
        repo.get::<SpEffectParam>(id)
            .map(|r| (r.stamina_recover_change_speed(), r.change_stamina_rate(), r.change_stamina_point()))
    })
    .flatten()
}

/// `recover {r}, rate {c}, point {p}`; `?` for each when the row could not be read (pure).
pub(crate) fn row_text(row: Option<RowStamina>) -> String {
    match row {
        Some((r, c, p)) => format!("recover {r}, rate {c:.2}, point {p}"),
        None => "recover ?, rate ?, point ?".to_string(),
    }
}

/// Whether a row changes stamina regen or stamina amounts (pure): any of its three stamina fields is not zero (all
/// three default to 0 in the paramdef; `change_stamina_rate` is a % of max stamina taken or given per activation).
pub(crate) fn changes_stamina(row: RowStamina) -> bool {
    let (recover, rate, point) = row;
    recover != 0 || rate != 0.0 || point != 0
}

/// One active SpEffect of the local player: its row id, the entry's flag word and its row's stamina fields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Effect {
    pub id: i32,
    pub flags: u32,
    pub row: Option<RowStamina>,
}

impl Effect {
    /// The game's regen sum leaves this entry out ([`ENTRY_SKIP_MASK`]).
    fn skipped(&self) -> bool {
        self.flags & ENTRY_SKIP_MASK != 0
    }
}

/// The game's sum of the effects' stamina_recover_change_speed (pure): flagged entries and unreadable rows left out.
pub(crate) fn regen_sum(effects: &[Effect]) -> i32 {
    effects.iter().filter(|e| !e.skipped()).filter_map(|e| e.row).fold(0i32, |s, (r, _, _)| s.saturating_add(r))
}

/// `{id: recover r, rate c, point p; ...}` for the effects whose row changes stamina, an unreadable row as `?`, an
/// entry the game's sum skips marked `(skipped)` (pure).
pub(crate) fn effects_text(effects: &[Effect]) -> String {
    let parts: Vec<String> = effects
        .iter()
        .filter(|e| e.row.is_none_or(changes_stamina))
        .map(|e| format!("{}: {}{}", e.id, row_text(e.row), if e.skipped() { " (skipped)" } else { "" }))
        .collect();
    format!("{{{}}}", parts.join("; "))
}

/// The local player's stamina picture.
pub(crate) struct PlayerStamina {
    pub effects: Vec<Effect>,
    pub chr_type: i32,
    pub stamina: (i32, i32),
    pub modifier: f32,
}

impl PlayerStamina {
    fn emaciation_on(&self) -> bool {
        self.effects.iter().any(|e| e.id == crate::features::death_debuffs::EMACIATION_ROW)
    }
}

/// Read the active main player's SpEffects (at most [`MAX_EFFECTS`]), then their rows through the param repository
/// (behind its loaded check). `None` with no active player.
fn read_player() -> Option<PlayerStamina> {
    let (ids, chr_type, stamina, modifier) = crate::sdk::with_active_main_player(|p| {
        let chr = p.superclass();
        let ids: Vec<(i32, u32)> = chr
            .special_effect
            .entries()
            .take(MAX_EFFECTS)
            .map(|e| {
                // SAFETY: `e` is a live SpEffect entry of the game's list (0x78 bytes in the pinned SDK); +0x60 is the
                // flag word the game's own regen sum reads.
                let flags = unsafe { std::ptr::from_ref(e).cast::<u8>().add(ENTRY_FLAGS).cast::<u32>().read_unaligned() };
                (e.param_id, flags)
            })
            .collect();
        // SAFETY: the raw i32 behind the chr type field, read without making a value of the SDK's enum (a type the
        // enum does not list would be undefined behaviour as an enum).
        let chr_type = unsafe { std::ptr::addr_of!(chr.chr_type).cast::<i32>().read_unaligned() };
        let data = &chr.modules.data;
        (ids, chr_type, (data.stamina, data.max_stamina), chr.stamina_recovery_modifier)
    })?;
    let rows: Vec<Option<RowStamina>> = crate::sdk::with_instance::<SoloParamRepository, _>(|repo| {
        let ready = speffect_params_ready(repo);
        ids.iter()
            .map(|&(id, _)| {
                let id = u32::try_from(id).ok().filter(|_| ready)?;
                repo.get::<SpEffectParam>(id)
                    .map(|r| (r.stamina_recover_change_speed(), r.change_stamina_rate(), r.change_stamina_point()))
            })
            .collect()
    })
    .unwrap_or_else(|| vec![None; ids.len()]);
    let effects = ids.iter().zip(rows).map(|(&(id, flags), row)| Effect { id, flags, row }).collect();
    Some(PlayerStamina { effects, chr_type, stamina, modifier })
}

/// The periodic diag block's "stamina" section (diag.rs, under `stamina_watch`).
pub(crate) fn report_fields() -> Vec<(&'static str, String)> {
    match read_player() {
        Some(p) => vec![
            ("effects", effects_text(&p.effects)),
            ("sum", regen_sum(&p.effects).to_string()),
            ("chr_type", p.chr_type.to_string()),
            ("recovery_modifier", format!("{:.2}", p.modifier)),
            ("stamina", format!("{}/{}", p.stamina.0, p.stamina.1)),
        ],
        None => vec![("status", "no active player".to_string())],
    }
}

/// `no debuff` or `Emaciation x{i}` from the player's own list and the model's intensity (pure).
pub(crate) fn debuff_text(on_player: bool, model: Option<f32>) -> String {
    match (on_player, model) {
        (true, Some(i)) => format!("Emaciation x{i:.2}"),
        (true, None) => "Emaciation (row on the player, no stack here)".to_string(),
        (false, Some(i)) => format!("no debuff on the player (the stack has Emaciation x{i:.2}, not re-applied yet)"),
        (false, None) => "no debuff".to_string(),
    }
}

/// Measures the stamina regen rate from the per-frame stamina (pure). A window starts on the frame before the first
/// rise and ends after [`REGEN_WINDOW`] seconds; a drop, a full bar, a stall of [`REGEN_STALL`] or a frame gap of
/// [`REGEN_GAP`] ends it with no rate. At most one rate per [`REGEN_EVERY`] seconds; a throttled window just restarts.
#[derive(Default)]
pub(crate) struct RegenTrace {
    last: Option<(f64, i32)>,
    start: Option<(f64, i32)>,
    last_rise: f64,
    logged_at: Option<f64>,
}

impl RegenTrace {
    /// No player this frame (a load, a teardown): the window ends.
    pub(crate) fn reset(&mut self) {
        self.last = None;
        self.start = None;
    }

    /// Feed one frame (`now` seconds, the current and max stamina); the rate in points per second when a window to log
    /// completes.
    pub(crate) fn update(&mut self, now: f64, stamina: i32, max: i32) -> Option<f32> {
        let prev = self.last.replace((now, stamina));
        let Some((pt, ps)) = prev else {
            self.start = None;
            return None;
        };
        let next_frame = now >= pt && now - pt <= REGEN_GAP;
        if !next_frame || stamina < ps || stamina >= max {
            self.start = None;
            return None;
        }
        if stamina > ps {
            self.last_rise = now;
        } else if now - self.last_rise > REGEN_STALL {
            self.start = None;
            return None;
        }
        let Some((t0, s0)) = self.start else {
            if stamina > ps {
                self.start = Some((pt, ps));
            }
            return None;
        };
        let span = now - t0;
        if span < REGEN_WINDOW {
            return None;
        }
        self.start = Some((now, stamina));
        if self.logged_at.is_some_and(|at| now - at < REGEN_EVERY) {
            return None;
        }
        self.logged_at = Some(now);
        Some((f64::from(stamina - s0) / span) as f32)
    }
}

/// The regen trace and the load-end section line (WorldChrMan PostPhysics, under `stamina_watch`).
pub struct StaminaWatch {
    clock: f64,
    trace: RegenTrace,
    load_seen: u32,
    load_line_at: Option<f64>,
    flushed_at: f64,
}

impl StaminaWatch {
    pub fn new() -> Self {
        Self { clock: 0.0, trace: RegenTrace::default(), load_seen: 0, load_line_at: None, flushed_at: 0.0 }
    }
}

impl Feature for StaminaWatch {
    fn name(&self) -> &'static str {
        "stamina-watch"
    }

    fn phase(&self) -> CSTaskGroupIndex {
        // The stamina the game regenerated this frame (as death_debuffs reads HP here).
        CSTaskGroupIndex::WorldChrMan_PostPhysics
    }

    fn on_frame(&mut self, tick: Tick) {
        if !crate::solo_rules::live_stamina_watch() {
            self.trace.reset();
            self.load_line_at = None;
            return;
        }
        if tick.delta.is_finite() && tick.delta > 0.0 {
            self.clock += f64::from(tick.delta);
        }
        if self.clock - self.flushed_at >= EFFECT_FLUSH_EVERY {
            self.flushed_at = self.clock;
            flush_effect_log();
        }
        let load = crate::world_load::seq();
        if load != self.load_seen {
            self.load_seen = load;
            self.load_line_at = Some(self.clock + LOAD_LINE_AFTER);
        }
        let Some((stamina, max)) = crate::sdk::with_active_main_player(|p| {
            let data = &p.superclass().modules.data;
            (data.stamina, data.max_stamina)
        }) else {
            self.trace.reset();
            return;
        };
        if self.load_line_at.is_some_and(|at| self.clock >= at) {
            self.load_line_at = None;
            if let Some(p) = read_player() {
                log::info!(
                    "diag: stamina \u{2014} effects {} sum {}; chr type {}; recovery modifier {:.2}; stamina {}/{} (load L{load}, {})",
                    effects_text(&p.effects),
                    regen_sum(&p.effects),
                    p.chr_type,
                    p.modifier,
                    p.stamina.0,
                    p.stamina.1,
                    debuff_text(p.emaciation_on(), crate::features::death_debuffs::emaciation_intensity())
                );
            }
        }
        if let Some(rate) = self.trace.update(self.clock, stamina, max)
            && let Some(p) = read_player()
        {
            log::info!(
                "stamina: regen {rate:.1}/s for 1 s (effects sum {}; {}; recovery modifier {:.2}; chr type {}; stamina {stamina}/{max})",
                regen_sum(&p.effects),
                debuff_text(p.emaciation_on(), crate::features::death_debuffs::emaciation_intensity()),
                p.modifier,
                p.chr_type
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Spec 2026-12-08/14 decision 1: a pair writes 2 lines a load; an effect's first lines go to 4 entities a load;
    /// a count line of a pair whose first line was cut is cut; each cap says so once a load.
    #[test]
    fn effect_lines_are_capped_per_pair_and_per_effect() {
        let mut c = EffectCaps::default();
        assert_eq!(c.admit(1, 9645, 1, true), EffectCap::Write);
        assert_eq!(c.admit(1, 9645, 1, false), EffectCap::Write);
        assert_eq!(c.admit(1, 9645, 1, false), EffectCap::PairCap);
        assert_eq!(c.admit(1, 9645, 1, false), EffectCap::Skip);
        for e in 2..=4 {
            assert_eq!(c.admit(1, 9645, e, true), EffectCap::Write);
        }
        assert_eq!(c.admit(1, 9645, 5, true), EffectCap::EntityCap);
        assert_eq!(c.admit(1, 9645, 6, true), EffectCap::Skip);
        assert_eq!(c.admit(1, 9645, 5, false), EffectCap::Skip, "its first line was cut");
        assert_eq!(c.admit(1, 9629, 5, true), EffectCap::Write, "another effect");
        assert_eq!(c.admit(2, 9645, 5, true), EffectCap::Write, "a new load");
    }

    /// Review of spec 2026-12-08/14: a pair still applying when a new load comes gets its count line, admitted against the
    /// load that ended (build 24 wrote it; the first fix admitted it against the new load and dropped every one).
    #[test]
    fn a_pairs_count_line_at_a_load_end_is_written() {
        let mut counts = EffectCounts::default();
        let mut caps = EffectCaps::default();
        assert_eq!(counts.start_load(7, 0.0), Some(Vec::new()));
        assert_eq!(counts.step(9645, 1, 0.0), EffectStep::First);
        assert_eq!(caps.admit(7, 9645, 1, true), EffectCap::Write);
        for e in 2..=5 {
            counts.step(9645, e, 0.0);
            caps.admit(7, 9645, e, true);
        }
        for t in 1..40 {
            counts.step(9645, 1, f64::from(t));
        }
        // Its count line at 60 s was not due yet; the respawn load comes.
        let ended = u64::from(counts.load);
        let pending = counts.start_load(8, 41.0).expect("a new load");
        let one = pending.iter().find(|s| s.entity == 1).expect("pair 9645 on entity 1 is pending");
        assert!(caps.admit_pending(ended, one.id, one.entity), "written against the load that ended");
        assert!(!caps.admit_pending(8, one.id, one.entity), "the new load does not know it (the first fix's bug)");
        assert!(!caps.admit_pending(ended, 9645, 5), "its first line was cut by the entity cap: no count line");
        // Past its 2 lines the load-end line still goes (it carries the counted applies).
        assert_eq!(caps.admit(7, 9645, 1, false), EffectCap::Write);
        assert_eq!(caps.admit(7, 9645, 1, false), EffectCap::PairCap);
        assert!(caps.admit_pending(7, 9645, 1));
    }

    /// Spec 05: the first apply of a pair writes a line; repeats within 60 s are counted; the first repeat after 60 s
    /// writes one count line (the apply included) and starts the next minute; another entity or effect is its own pair.
    #[test]
    fn speffect_log_throttles_by_effect() {
        let mut c = EffectCounts::default();
        assert_eq!(c.step(11826, 1043370340, 0.0), EffectStep::First);
        for s in 1..60 {
            assert_eq!(c.step(11826, 1043370340, f64::from(s)), EffectStep::Quiet, "second {s}");
        }
        assert_eq!(c.step(11826, 1043370340, 60.0), EffectStep::Count { applies: 60, secs: 60.0 });
        assert_eq!(c.step(11826, 1043370340, 61.0), EffectStep::Quiet);
        assert_eq!(c.step(11826, 20000, 61.5), EffectStep::First, "another entity");
        assert_eq!(c.step(4211, 20000, 62.0), EffectStep::First, "another effect");
        assert_eq!(c.step(4211, 20000, 200.0), EffectStep::Count { applies: 1, secs: 138.0 });
    }

    /// Spec 2026-12-07c/11 decision 1 (`log_budgets`): a new load starts the pairs over, so the same effect on the same
    /// entity writes its first line again; the same load keeps them. Review: a pair still repeating at the load gets its
    /// count line first (4211 every second for 40 s, then a rest's load: "39 more applies in 39 s, then a new load").
    #[test]
    fn a_new_load_starts_the_effect_pairs_over() {
        let mut c = EffectCounts::default();
        assert_eq!(c.start_load(4, 0.0), Some(Vec::new()));
        assert_eq!(c.step(4271, 10000, 0.0), EffectStep::First);
        assert_eq!(c.step(4271, 10000, 1.0), EffectStep::Quiet);
        assert_eq!(c.start_load(4, 1.5), None, "the same load");
        assert_eq!(c.step(4271, 10000, 2.0), EffectStep::Quiet);
        for s in 0..40 {
            c.step(4211, 20000, 10.0 + f64::from(s));
        }
        c.step(11826, 30000, 12.0);
        let pending = c.start_load(5, 50.0).expect("a new load");
        assert_eq!(
            pending,
            vec![
                Stopped { id: 4211, entity: 20000, applies: 39, secs: 39.0, quiet: 1.0 },
                Stopped { id: 4271, entity: 10000, applies: 2, secs: 2.0, quiet: 48.0 },
            ],
            "the applies not yet in a line; a pair seen once has none"
        );
        assert_eq!(
            pending_text(&pending[0]),
            "solo_rules: SpEffect 4211 on entity 20000: 39 more applies in 39 s, then a new load (1 s after the last)"
        );
        assert_eq!(c.step(4271, 10000, 51.0), EffectStep::First, "a new load writes it again");
        // A load keeps at least build 23's whole session; the session total is a safety cap.
        const { assert!(EFFECT_LOAD_MAX >= EFFECT_LOG_MAX && EFFECT_SAFETY_MAX > EFFECT_LOAD_MAX) };
    }

    /// Spec 05 review: a pair that stops mid-minute still gets its line, with when it stopped: 4211 every second for
    /// 108 s gives the first line, a count at 60 s, and once 10 s have passed with no apply (and 60 s since the last
    /// line) "48 more applies in 48 s, then none for 12 s". A pair that never repeated, or is still repeating, waits.
    #[test]
    fn a_repeating_effect_that_stops_gets_its_last_count() {
        let mut c = EffectCounts::default();
        assert_eq!(c.step(4211, 20000, 0.0), EffectStep::First);
        assert_eq!(c.step(11826, 7, 0.0), EffectStep::First);
        for s in 1..=108 {
            let step = c.step(4211, 20000, f64::from(s));
            if s == 60 {
                assert_eq!(step, EffectStep::Count { applies: 60, secs: 60.0 });
            }
        }
        assert!(c.stopped(110.0).is_empty(), "not quiet for 10 s yet");
        assert!(c.stopped(119.0).is_empty(), "under a minute since the last line");
        assert_eq!(c.stopped(120.0), vec![Stopped { id: 4211, entity: 20000, applies: 48, secs: 48.0, quiet: 12.0 }]);
        assert!(c.stopped(500.0).is_empty(), "written once; 11826 never repeated");
        // It starts again later: the first repeat 60 s after the stop line is counted as usual.
        assert_eq!(c.step(4211, 20000, 181.0), EffectStep::Count { applies: 1, secs: 61.0 });
    }

    /// No new pair once the line cap's worth of pairs is known (the map stays bounded); known pairs still count.
    #[test]
    fn the_effect_pairs_stay_bounded() {
        let mut c = EffectCounts::default();
        for e in 0..EFFECT_LOG_MAX {
            assert_eq!(c.step(1, e, 0.0), EffectStep::First);
        }
        assert_eq!(c.step(2, 0, 1.0), EffectStep::Quiet);
        assert_eq!(c.pairs.len(), EFFECT_LOG_MAX as usize);
        assert_eq!(c.step(1, 0, 61.0), EffectStep::Count { applies: 1, secs: 61.0 });
    }

    #[test]
    fn row_text_names_unreadable_fields() {
        assert_eq!(row_text(Some((-5, 0.0, 0))), "recover -5, rate 0.00, point 0");
        assert_eq!(row_text(None), "recover ?, rate ?, point ?");
    }

    #[test]
    fn only_non_neutral_stamina_rows_change_stamina() {
        // Spec 05 review: every stamina field defaults to 0 (change_stamina_rate 1.0 takes 1 % per activation).
        assert!(!changes_stamina((0, 0.0, 0)));
        assert!(changes_stamina((-5, 0.0, 0)));
        assert!(changes_stamina((0, 1.0, 0)));
        assert!(changes_stamina((0, -0.5, 0)));
        assert!(changes_stamina((0, 0.0, -10)));
    }

    /// The game's sum: flagged entries (any of 0x800C0003) and unreadable rows are left out.
    #[test]
    fn the_regen_sum_skips_what_the_game_skips() {
        let fx = [
            Effect { id: 7210, flags: 0, row: Some((-5, 0.0, 0)) },
            Effect { id: 4211, flags: 0x0000_0001, row: Some((-20, 0.0, 0)) },
            Effect { id: 1, flags: 0x8000_0000, row: Some((-7, 0.0, 0)) },
            Effect { id: 2, flags: 0x0004_0000, row: Some((-7, 0.0, 0)) },
            Effect { id: 3, flags: 0x0000_0010, row: Some((3, 0.0, 0)) },
            Effect { id: 4, flags: 0, row: None },
        ];
        assert_eq!(regen_sum(&fx), -2);
        assert_eq!(regen_sum(&[]), 0);
        let text = effects_text(&fx);
        assert!(text.starts_with("{7210: recover -5, rate 0.00, point 0; 4211: recover -20"), "{text}");
        assert!(text.contains("4211: recover -20, rate 0.00, point 0 (skipped)"), "{text}");
        assert!(text.contains("4: recover ?, rate ?, point ?}"), "{text}");
        // An ordinary effect (all zero) is not listed; a row that takes 1 % per activation is.
        let neutral = [Effect { id: 9, flags: 0, row: Some((0, 0.0, 0)) }];
        assert_eq!(effects_text(&neutral), "{}");
        let drain = [Effect { id: 7220, flags: 0, row: Some((0, 1.0, 0)) }];
        assert_eq!(effects_text(&drain), "{7220: recover 0, rate 1.00, point 0}");
    }

    #[test]
    fn the_debuff_text_says_where_emaciation_is() {
        assert_eq!(debuff_text(false, None), "no debuff");
        assert_eq!(debuff_text(true, Some(1.0)), "Emaciation x1.00");
        assert!(debuff_text(false, Some(1.5)).contains("not re-applied yet"));
        assert!(debuff_text(true, None).starts_with("Emaciation"));
    }

    /// Feed `frames` at 60 fps from `t0`, stamina rising at `rate` per second from `s0`; return the logged rates.
    fn rise(tr: &mut RegenTrace, t0: f64, s0: f64, rate: f64, frames: u32, max: i32) -> Vec<f32> {
        (0..frames)
            .filter_map(|f| {
                let t = t0 + f64::from(f) / 60.0;
                tr.update(t, (s0 + rate * (t - t0)).floor() as i32, max)
            })
            .collect()
    }

    /// A steady rise gives its rate after 1 s (within the integer stamina's error), once per 10 s.
    #[test]
    fn a_steady_rise_gives_its_rate_once_per_ten_seconds() {
        let mut tr = RegenTrace::default();
        let rates = rise(&mut tr, 0.0, 0.0, 45.0, 120, 10_000);
        assert_eq!(rates.len(), 1, "{rates:?}");
        assert!((rates[0] - 45.0).abs() < 1.5, "{rates:?}");
        // Still rising: nothing more until 10 s after the line.
        let more = rise(&mut tr, 2.0, 90.0, 45.0, 60 * 8, 10_000);
        assert!(more.is_empty(), "{more:?}");
        let later = rise(&mut tr, 10.0, 450.0, 40.0, 60 * 3, 10_000);
        assert_eq!(later.len(), 1, "{later:?}");
        assert!((later[0] - 40.0).abs() < 1.5, "{later:?}");
    }

    /// Emaciation's old size (15/s) and the new one (40/s) read apart.
    #[test]
    fn a_slow_regen_reads_slow() {
        let mut tr = RegenTrace::default();
        let rates = rise(&mut tr, 0.0, 0.0, 15.0, 120, 10_000);
        assert_eq!(rates.len(), 1);
        assert!((rates[0] - 15.0).abs() < 1.5, "{rates:?}");
    }

    /// A drop, a full bar, a stall or a frame gap ends the window: no rate from it.
    #[test]
    fn drops_stalls_full_bars_and_gaps_give_no_rate() {
        let mut tr = RegenTrace::default();
        assert!(rise(&mut tr, 0.0, 0.0, 45.0, 50, 10_000).is_empty());
        assert_eq!(tr.update(50.0 / 60.0, 10, 10_000), None, "a drop");
        assert!(rise(&mut tr, 51.0 / 60.0, 10.0, 45.0, 50, 10_000).is_empty(), "the window restarted after the drop");
        // A full bar: no window while stamina sits at max.
        let mut full = RegenTrace::default();
        assert!(rise(&mut full, 0.0, 80.0, 45.0, 120, 97).is_empty());
        // A stall: stamina flat for 0.5 s in the middle.
        let mut stall = RegenTrace::default();
        assert!(rise(&mut stall, 0.0, 0.0, 45.0, 30, 10_000).is_empty());
        for f in 0..30 {
            assert_eq!(stall.update(0.5 + f64::from(f) / 60.0, 22, 10_000), None);
        }
        assert!(stall.start.is_none(), "the stall ended the window");
        // A gap: one second without frames.
        let mut gap = RegenTrace::default();
        assert!(rise(&mut gap, 0.0, 0.0, 45.0, 40, 10_000).is_empty());
        assert_eq!(gap.update(2.0, 80, 10_000), None);
        assert!(gap.start.is_none(), "the gap ended the window");
        // A reset (no player) ends it too.
        let mut gone = RegenTrace::default();
        assert!(rise(&mut gone, 0.0, 0.0, 45.0, 40, 10_000).is_empty());
        gone.reset();
        assert!(gone.start.is_none() && gone.last.is_none());
    }
}
