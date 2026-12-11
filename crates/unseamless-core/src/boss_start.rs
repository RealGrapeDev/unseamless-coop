//! Either player's body starts the host's boss: the pure decisions behind the cdylib's hook in `boss_start.rs`
//! (docs/plans/2026-12-07c/03-boss-starts-for-either-player.md, PORT item 128, live switch `boss_start_any_player`).
//!
//! Static analysis of 2.7.2.0 (read-only; addresses and words only): every boss start waits on EMEVD 3[2]
//! IfInoutsideArea(group, inside, entity 10000, the start region, 1), and entity 10000 is each game's own player, so on
//! the host only the host's body could start the real boss; a guest walking in first only set the fog's "traversed"
//! flag. The condition is `CS::EcTestRegionSide` (vtable `0x142A62818`): its test (`0x140582390`, vtable slot 1) asks
//! `0x140582310`, which counts the entity's characters inside (`0x1405E2930`: a single entity goes through
//! `0x1405F21B0` -> `0x1405F21E0(chr, &region)`, the game's own "is this character in this region") and compares the
//! count with the float target. Mode 0 (the plain test) writes `count >= target` into bit 0 of `+0x18`.
//!
//! On the host in a session, for a recognised boss start's plain "entity 10000 inside, count 1" test that the host's own
//! body fails, the hook asks the same helper for every living guest copy: one inside makes the verdict true, but only
//! while the host is ready (loaded, no guest's join open, no cutscene for 1 s, alive, not held). Otherwise the game's own false stands and the
//! start script re-asks next frame: the start waits, never refuses.

use std::time::{Duration, Instant};

/// EMEVD 2003[11] DisplayBossHealthBar.
pub const BOSS_BAR: (u32, u32) = (2003, 11);
/// EMEVD 2004[1] SetCharacterAI (the boss's AI on).
pub const AI_ON: (u32, u32) = (2004, 1);
/// EMEVD 3[2] IfInoutsideArea.
pub const IN_OUT_AREA: (u32, u32) = (3, 2);
/// The entity id every script uses for its own game's player.
pub const LOCAL_PLAYER: u32 = 10000;
/// How long no cutscene must have played on the host before a guest may start its boss.
pub const CUTSCENE_QUIET: Duration = Duration::from_secs(1);
/// "Peer copy outside" lines per load (the first events that asked).
pub const OUTSIDE_LINES_PER_LOAD: u32 = 10;
/// Decision lines (and, apart, wait lines) per load and per session.
pub const LINES_PER_LOAD: u32 = 20;
pub const LINES_PER_SESSION: u32 = 100;

/// Whether an event's instruction list is a boss start (pure): it shows a boss bar (2003[11]), turns a character's AI
/// on (2004[1]) and tests a region (3[2]). Every logged dump with these three is a boss start (31032810 the cave,
/// 10002810 Godrick, 10002860 Margit, 10012810, 32012810); the fog gate 9005800 has no bar and no 2004[1], the common
/// enemy wake-ups 90005250/90005260/90005261 no bar.
pub fn is_boss_start(ids: &[(u32, u32)]) -> bool {
    ids.contains(&BOSS_BAR) && ids.contains(&AI_ON) && ids.contains(&IN_OUT_AREA)
}

// ---------------------------------------------------------------------------------------------------------------
// Shared approach events (docs/plans/2026-12-11/07-guest-approach-gate.md, live switch `guest_approach_triggers`).
//
// Gostoc's gate in Stormveil (m10_00, block 0xa000000) opens from event 10003734 (2.7.2.0 dumps, both games, build 27
// logs 22:41:32 host / 22:41:50 guest): one condition group of flag 3263 off, 10009397 on (talked to Gostoc), 10009374
// off, 4[0] on 10000651, 3[2] "entity 10000 inside region 10002710, count 1", 4[3] "entity 10000 chr type 0, count == 1"
// and 10009377 off, then 2003[69] sets 10009374. Entity 10000 is each game's own player, so the host's copy of the
// event tests only the host's body; the guest's own copy can never pass (its 4[3] reads its own type 1). It has no boss
// bar, so the boss-start rule never looks at it.

/// The approach events a living partner's copy may pass on the host (the allowlist): Gostoc's gate.
pub const SHARED_APPROACH: [u32; 1] = [10_003_734];
/// EMEVD 4[3] IfCharacterType (the gate's "this game's player is a host-type character").
pub const CHR_TYPE_TEST: (u32, u32) = (4, 3);
/// The map block of the allowlisted gate (Stormveil, m10_00) and the flags its event reads and sets (10009374 set by
/// it, 10009377 one it waits off): the 1 s flag read's place and flags (log only).
pub const APPROACH_BLOCK: u32 = 0x0a00_0000;
pub const APPROACH_FLAGS: [u32; 2] = [10_009_374, 10_009_377];

/// Whether event `id` with instruction list `ids` is a shared approach (pure): on the allowlist, it tests a region (3[2])
/// and this game's player's type (4[3]), and it is not a boss start (a boss start goes by the boss-start rule and its
/// waits). A changed script (another shape under the same id) is not one.
pub fn shared_approach(id: u32, ids: &[(u32, u32)]) -> bool {
    SHARED_APPROACH.contains(&id) && ids.contains(&IN_OUT_AREA) && ids.contains(&CHR_TYPE_TEST) && !is_boss_start(ids)
}

/// Whether the host may open a shared approach for a partner's copy now (pure): only loaded and no cutscene for
/// [`CUTSCENE_QUIET`] (an approach starts no fight: no join, death or hold waits). The first failing input names it.
pub fn approach_ready(loaded: Option<bool>, cutscene_quiet_1s: Option<bool>) -> Result<(), HostWait> {
    if loaded != Some(true) {
        return Err(HostWait::Loading);
    }
    if cutscene_quiet_1s != Some(true) {
        return Err(HostWait::Cutscene);
    }
    Ok(())
}

/// Whether a copy found inside an approach's region stands in the event's map block (pure): a readable copy block
/// decides by map ([`crate::nearby::same_place`]); an unreadable one (0 or 0xFFFFFFFF, or none: whether a copy's
/// character block is set inside a legacy dungeon is not known) falls back to the game's own region test, which already
/// placed the copy inside the region in this game's world (`PlaceSource::Position`).
pub fn approach_in_block(copy_block: Option<u32>, event_block: u32) -> (bool, PlaceSource) {
    match copy_block.filter(|b| !block_unreadable(*b)) {
        Some(b) => (crate::nearby::same_place(b, event_block), PlaceSource::Chr),
        None => (true, PlaceSource::Position),
    }
}

/// One `EcTestRegionSide` condition as the hook reads it after the game's own test ran.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RegionTest {
    /// `+0x28`: 0 the plain test (the verdict is the answer now); 1-3 the edge modes.
    pub mode: u8,
    /// `+0x29`: 1 "inside", 0 "outside".
    pub inside: bool,
    /// `+0x2C`: the entity (10000 = this game's player).
    pub entity: u32,
    /// `+0x34`: the count compared with (1.0 for "one character").
    pub target: f32,
    /// `+0x38`: the count is a ratio of the group.
    pub ratio: bool,
    /// Bit 0 of `+0x18` after the game's own test.
    pub vanilla: bool,
}

impl RegionTest {
    /// The shape a boss start asks: the plain test, inside, entity 10000, one character, not a ratio.
    pub fn player_inside_shape(&self) -> bool {
        self.mode == 0 && self.inside && self.entity == LOCAL_PLAYER && self.target == 1.0 && !self.ratio
    }
}

/// Another player's copy in this game's player set, as the hook saw it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopySeen {
    /// Loaded (entry status 2 or 4), not dead, HP above 0.
    pub alive: bool,
    /// The game's own region test for this copy; `None` when a read on the way was refused.
    pub inside: Option<bool>,
}

/// What one ask of a region test is, for this rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Not a host in a session, not a boss start, another shape, the host's own body inside, or no living copy.
    NotOurs,
    /// Every living copy is outside the region.
    NoCopyInside,
    /// No living copy is inside, and this one (index in the list) could not be read: the game's answer stands.
    CopyUnreadable(usize),
    /// This living copy (index in the list) is inside the region.
    CopyInside(usize),
}

/// Classify one ask (pure). A living copy inside wins over an unreadable one; dead copies never count. `boss_start`
/// means "a recognised boss start or a [`shared_approach`]": both are asked the same way, the caller tells them apart.
pub fn ask(host: bool, in_session: bool, boss_start: bool, test: RegionTest, copies: &[CopySeen]) -> Ask {
    if !host || !in_session || !boss_start || !test.player_inside_shape() || test.vanilla {
        return Ask::NotOurs;
    }
    let living: Vec<(usize, Option<bool>)> = copies.iter().enumerate().filter(|(_, c)| c.alive).map(|(i, c)| (i, c.inside)).collect();
    if living.is_empty() {
        return Ask::NotOurs;
    }
    if let Some((i, _)) = living.iter().find(|(_, inside)| *inside == Some(true)) {
        return Ask::CopyInside(*i);
    }
    match living.iter().find(|(_, inside)| inside.is_none()) {
        Some((i, _)) => Ask::CopyUnreadable(*i),
        None => Ask::NoCopyInside,
    }
}

/// The spec's summary of [`ask`] with the switch (pure): `Some(true)` = a guest's body would start the boss (the hook
/// writes it when the host is ready), `Some(false)` = this rule's case with every living copy outside, `None` = the
/// game's answer stands with no decision (not this rule's case, the switch off, or a copy unreadable).
pub fn any_player_starts(host: bool, in_session: bool, switch: bool, boss_start: bool, test: RegionTest, copies: &[CopySeen]) -> Option<bool> {
    if !switch {
        return None;
    }
    match ask(host, in_session, boss_start, test, copies) {
        Ask::CopyInside(_) => Some(true),
        Ask::NoCopyInside => Some(false),
        Ask::NotOurs | Ask::CopyUnreadable(_) => None,
    }
}

/// Why a guest-started boss start waits on the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HostWait {
    Loading,
    /// A guest's join is still open on the host (review 2026-12-07: the in-place join's world reset, a rest that
    /// re-creates every character, runs on the host up to 10 s after the joining copy appears; a boss started in that
    /// window would be reset mid-fight or mid-intro, a state build 23 could never reach).
    Joining,
    Cutscene,
    Dead,
    Held,
    /// The hold state could not be read (spec 2026-12-08/04 decision 10): still waits, said apart from a real hold.
    HoldUnknown,
}

impl HostWait {
    pub fn text(self) -> &'static str {
        match self {
            HostWait::Loading => "loading",
            HostWait::Joining => "finishing a guest's join",
            HostWait::Cutscene => "in a cutscene",
            HostWait::Dead => "dead",
            HostWait::Held => "held",
            HostWait::HoldUnknown => "hold state unreadable",
        }
    }
}

/// Whether the host may have its boss started by a guest now (pure), in this order: loaded (no load running, its player
/// at entry status 4), no guest's join open (`joining` false), no cutscene for [`CUTSCENE_QUIET`], alive, not held (no
/// spectator hold, no death restart pending). An unreadable input (`None`) is "not ready" for its own reason.
pub fn host_ready(loaded: Option<bool>, joining: Option<bool>, cutscene_quiet_1s: Option<bool>, alive: Option<bool>, held: Option<bool>) -> Result<(), HostWait> {
    if loaded != Some(true) {
        return Err(HostWait::Loading);
    }
    if joining != Some(false) {
        return Err(HostWait::Joining);
    }
    if cutscene_quiet_1s != Some(true) {
        return Err(HostWait::Cutscene);
    }
    if alive != Some(true) {
        return Err(HostWait::Dead);
    }
    match held {
        Some(false) => Ok(()),
        Some(true) => Err(HostWait::Held),
        None => Err(HostWait::HoldUnknown),
    }
}

/// Whether the cutscene input reads quiet (pure): nothing plays now and nothing played for [`CUTSCENE_QUIET`]. `None` for
/// either input = unknown (review 2026-12-07: the game's "playing" read takes an unknown manager as not playing, so the
/// hook passes the last frame's known state and None when the manager was not readable).
pub fn cutscene_quiet(playing: Option<bool>, idle_for: Option<Duration>) -> Option<bool> {
    let idle = idle_for?;
    Some(!playing? && idle >= CUTSCENE_QUIET)
}

/// The player set entry +9 value of a character that is drawn and updated (2: held, its position not updated).
pub const UPDATE_DRAWN: u8 = 4;
/// The player set entry status of a character in the world.
pub const STATUS_IN_WORLD: u8 = 4;

/// One other player's copy as the player set and the character show it (the facts behind [`copy_alive`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopyState {
    /// The player set entry's load status (4: in the world).
    pub status: u8,
    /// The player set entry's update type (+9; 4 drawn and updated, 2 held).
    pub update: u8,
    /// `chr_flags1c8` active (its modules wired).
    pub active: bool,
    /// Its session entry is there (a Steam id other than 0): a member of the session now.
    pub member: bool,
    /// The death flag (ChrIns +0x1C5 bit 7).
    pub death_flag: bool,
    pub hp: i32,
}

/// Whether a copy counts as a living guest's body (pure): in the world (status 4), drawn and updated (update 4), its
/// modules wired, still a session member, not dead, HP above 0. Review 2026-12-07: a dead guest's faded copy stays at
/// status 2 / update 2 at its death spot with the death flag cleared (and HP above 0 once the guest respawned) until
/// revive_players revives it, and a copy whose session entry is gone belongs to a player who left or lost the link;
/// neither is a body in the region.
pub fn copy_alive(c: CopyState) -> bool {
    c.status == STATUS_IN_WORLD && c.update == UPDATE_DRAWN && c.active && c.member && !c.death_flag && c.hp > 0
}

/// Whether an event id's boss-start answer may be kept for the session (pure): event ids name the same script in every
/// load, except the map start-up scripts 0 and 50 (a different script in every block), which are kept for the load only.
pub fn kept_for_session(id: u32) -> bool {
    id != 0 && id != 50
}

/// Answers kept for the session at most (more: the session's map starts over).
pub const RECOGNISED_KEPT: usize = 4096;

/// The recogniser's memory (pure apart from itself): an id's answer from its instruction list is kept for the session
/// (ids are stable), a start-up script's or a list that could not be read only for the load (review 2026-12-07: one read
/// per id and load cost several OS memory questions on the first in-world frame of every load with a guest present).
#[derive(Clone, Debug, Default)]
pub struct Recognised {
    session: std::collections::HashMap<u32, bool>,
    load: u32,
    this_load: std::collections::HashMap<u32, bool>,
}

impl Recognised {
    /// The kept answer for `id` in `load` (None: not asked yet).
    pub fn get(&mut self, id: u32, load: u32) -> Option<bool> {
        if self.load != load {
            self.load = load;
            self.this_load.clear();
        }
        self.session.get(&id).or_else(|| self.this_load.get(&id)).copied()
    }

    /// Keep `answer` (None: the list could not be read, kept as "no" for this load only).
    pub fn put(&mut self, id: u32, load: u32, answer: Option<bool>) {
        if self.load != load {
            self.load = load;
            self.this_load.clear();
        }
        match answer {
            Some(yes) if kept_for_session(id) => {
                if self.session.len() >= RECOGNISED_KEPT {
                    self.session.clear();
                }
                self.session.insert(id, yes);
            }
            other => {
                self.this_load.insert(id, other.unwrap_or(false));
            }
        }
    }
}

/// A few pointers checked readable, with their answers for one load (pure apart from `ask`). Unlike door_watch's
/// `Known`, an ask the OS check budget refused (`ask` gives None) is NOT kept: the caller tries again on a later frame
/// (review 2026-12-07: the copies' links were checked outside the budget, several OS questions in one frame).
#[derive(Clone, Copy, Debug)]
pub struct LinkMemo<const N: usize> {
    load: u32,
    links: [(usize, bool); N],
}

impl<const N: usize> LinkMemo<N> {
    pub const fn new() -> Self {
        LinkMemo { load: u32::MAX, links: [(0, false); N] }
    }

    /// Whether link `i` (pointer `ptr`) can be read in `load`: the kept answer for the same pointer, else `ask` (kept
    /// unless None). A null-like pointer is never readable; a link past `N` is asked every time.
    pub fn check(&mut self, i: usize, ptr: usize, load: u32, ask: impl FnOnce() -> Option<bool>) -> Option<bool> {
        if load != self.load {
            self.load = load;
            self.links = [(0, false); N];
        }
        if ptr < 0x10000 {
            return Some(false);
        }
        let Some(link) = self.links.get_mut(i) else { return ask() };
        if link.0 == ptr {
            return Some(link.1);
        }
        let ok = ask()?;
        *link = (ptr, ok);
        Some(ok)
    }
}

impl<const N: usize> Default for LinkMemo<N> {
    fn default() -> Self {
        Self::new()
    }
}

/// The boss fog script 9005800's main wait on its prompt (index 21, `0[0]` on the group holding the action button
/// 3[24]); its region tests before it (index 5, waited on at 7) ask while the player approaches, the one after it (index
/// 32, waited on at 39) after the walk through the fog (2.7.2.0 dumps; solo_feel checks the same script's shape).
pub const FOG_PROMPT_WAIT: usize = 21;

/// Where the host's own fog script stood when its region test read true after a guest's start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FogPhase {
    /// At or before the prompt: the host's body is at the fog, it has not gone through.
    BeforePrompt(usize),
    /// Past the prompt: the host went through the fog.
    PastPrompt(usize),
    /// The script's place could not be read.
    Unknown,
}

/// The phase from the running script's instruction index (pure).
pub fn fog_phase(index: Option<usize>) -> FogPhase {
    match index {
        Some(i) if i > FOG_PROMPT_WAIT => FogPhase::PastPrompt(i),
        Some(i) => FogPhase::BeforePrompt(i),
        None => FogPhase::Unknown,
    }
}

/// What the hook does for one ask (pure result of [`StartLog::step`]).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Outcome {
    /// Write verdict true into the condition.
    pub write: bool,
    /// Write the "waits" line for this reason (once per reason per event per load).
    pub wait_line: Option<HostWait>,
    /// Write the "started" line: `Some(None)` started with no wait, `Some(Some((waited, reasons)))` after waiting.
    pub start_line: Option<Option<(Duration, Vec<HostWait>)>>,
    /// Write the "copy inside, switch off" line (once per event per load).
    pub off_line: bool,
    /// Write the "copy outside" line (once per event per load, the first [`OUTSIDE_LINES_PER_LOAD`] events a load).
    pub outside_line: bool,
    /// Write the "copy unreadable" line (once per event per load).
    pub unreadable_line: bool,
    /// A wait ended because every living copy is outside again (nothing started): how long it waited.
    pub wait_ended: Option<Duration>,
}

/// One event's lines and wait in the current load.
#[derive(Clone, Debug, Default)]
struct EventLog {
    event: u32,
    recognised_said: bool,
    /// The current wait (a copy inside, the host not ready): since when, and its reasons. Cleared when every living copy
    /// is outside again (review 2026-12-07), so a later start reports only its own wait.
    waiting_since: Option<Instant>,
    reasons: Vec<HostWait>,
    /// The reasons whose "waits" line was written in this load (once per reason per event per load, across waits).
    wait_said: Vec<HostWait>,
    started: bool,
    off_said: bool,
    outside_said: bool,
    unreadable_said: bool,
}

/// The per-load memory of the rule (the cdylib keeps one behind a mutex): which events asked, which waits were said,
/// which starts ran. A new load forgets everything (the start scripts begin again after a load).
#[derive(Clone, Debug, Default)]
pub struct StartLog {
    load: u32,
    events: Vec<EventLog>,
    outside_lines: u32,
    started_in_load: bool,
    /// The host-follows lines said in this load: before the prompt, and past it (or with the script's place unknown).
    approach_said: bool,
    follow_said: bool,
}

/// Events kept per load (a load runs a handful of boss starts; more are forgotten oldest first).
const EVENTS_KEPT: usize = 64;

impl StartLog {
    /// An empty log (for a `static`).
    pub const fn new_const() -> Self {
        StartLog { load: 0, events: Vec::new(), outside_lines: 0, started_in_load: false, approach_said: false, follow_said: false }
    }

    fn roll(&mut self, load: u32) {
        if self.load != load {
            *self = StartLog { load, ..StartLog::default() };
        }
    }

    fn entry(&mut self, load: u32, event: u32) -> &mut EventLog {
        self.roll(load);
        if let Some(i) = self.events.iter().position(|e| e.event == event) {
            return &mut self.events[i];
        }
        if self.events.len() >= EVENTS_KEPT {
            self.events.remove(0);
        }
        self.events.push(EventLog { event, ..EventLog::default() });
        self.events.last_mut().expect("just pushed")
    }

    /// Whether the "event is a boss start" line is due (once per event per load).
    pub fn recognised(&mut self, load: u32, event: u32) -> bool {
        let e = self.entry(load, event);
        !std::mem::replace(&mut e.recognised_said, true)
    }

    /// What to do for one ask of `event` in `load` (pure apart from `self`).
    pub fn step(&mut self, load: u32, event: u32, switch: bool, ask: Ask, ready: Result<(), HostWait>, now: Instant) -> Outcome {
        self.roll(load);
        let mut out = Outcome::default();
        match ask {
            Ask::NotOurs => {}
            Ask::NoCopyInside => {
                let e = self.entry(load, event);
                if !e.started
                    && let Some(since) = e.waiting_since.take()
                {
                    e.reasons.clear();
                    out.wait_ended = Some(now.saturating_duration_since(since));
                }
                let first = !std::mem::replace(&mut e.outside_said, true);
                if first && self.outside_lines < OUTSIDE_LINES_PER_LOAD {
                    self.outside_lines += 1;
                    out.outside_line = true;
                }
            }
            Ask::CopyUnreadable(_) => {
                out.unreadable_line = !std::mem::replace(&mut self.entry(load, event).unreadable_said, true);
            }
            Ask::CopyInside(_) if !switch => {
                out.off_line = !std::mem::replace(&mut self.entry(load, event).off_said, true);
            }
            Ask::CopyInside(_) => match ready {
                Err(why) => {
                    let e = self.entry(load, event);
                    e.waiting_since.get_or_insert(now);
                    if !e.reasons.contains(&why) {
                        e.reasons.push(why);
                    }
                    if !e.wait_said.contains(&why) {
                        e.wait_said.push(why);
                        out.wait_line = Some(why);
                    }
                }
                Ok(()) => {
                    out.write = true;
                    let e = self.entry(load, event);
                    if !std::mem::replace(&mut e.started, true) {
                        out.start_line = Some(e.waiting_since.map(|t| (now.saturating_duration_since(t), e.reasons.clone())));
                    }
                    self.started_in_load = true;
                }
            },
        }
        out
    }

    /// Whether a host-follows line may still be due in `load` (a cheap gate before the script's place is read): a guest
    /// started a boss in this load and the past-the-prompt line was not said yet.
    pub fn follow_open(&mut self, load: u32) -> bool {
        self.roll(load);
        self.started_in_load && !self.follow_said
    }

    /// Whether the host-follows line for `phase` is due (pure apart from `self`): the host's own body is in a region of a
    /// fog gate's script (9005800) after a guest started a boss in this load. Review 2026-12-07: the script's region
    /// test before its prompt reads true while the host only stands at the fog, so that is its own line ("at the fog,
    /// before its prompt"), once per load, and does not use up the line for going through (past the prompt, or the
    /// place unknown), also once per load.
    pub fn host_follows(&mut self, load: u32, phase: FogPhase) -> bool {
        if !self.follow_open(load) {
            return false;
        }
        match phase {
            FogPhase::BeforePrompt(_) => !std::mem::replace(&mut self.approach_said, true),
            FogPhase::PastPrompt(_) | FogPhase::Unknown => !std::mem::replace(&mut self.follow_said, true),
        }
    }

    /// Whether any guest-started start ran in `load` (a cheap gate for the host-follows check).
    pub fn started_in(&self, load: u32) -> bool {
        self.load == load && self.started_in_load
    }
}

/// One line of a kind capped per load and per session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Take {
    Write,
    /// The first line over the load's cap: say so instead.
    LoadCap,
    /// The first line over the session's cap: say so instead.
    SessionCap,
    Quiet,
}

/// Lines of one kind: [`LINES_PER_LOAD`] a load and [`LINES_PER_SESSION`] a session, each cap said once.
#[derive(Clone, Copy, Debug, Default)]
pub struct LineBudget {
    load: u32,
    in_load: u32,
    in_session: u32,
}

impl LineBudget {
    pub const fn new() -> Self {
        LineBudget { load: 0, in_load: 0, in_session: 0 }
    }

    /// The step for the next line of this kind in `load` (pure apart from `self`).
    pub fn take(&mut self, load: u32) -> Take {
        if self.load != load {
            self.load = load;
            self.in_load = 0;
        }
        if self.in_session > LINES_PER_SESSION {
            return Take::Quiet;
        }
        if self.in_session == LINES_PER_SESSION {
            self.in_session += 1;
            return Take::SessionCap;
        }
        if self.in_load > LINES_PER_LOAD {
            return Take::Quiet;
        }
        if self.in_load == LINES_PER_LOAD {
            self.in_load += 1;
            return Take::LoadCap;
        }
        self.in_load += 1;
        self.in_session += 1;
        Take::Write
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Distance starts by any player (docs/plans/2026-12-09/02-a-guest-walks-in-on-margit.md, PORT item 159, live switch
// `boss_start_distance`, built in build 26 by decision A).
//
// Static (2.7.2.0, the dumps of 10002860 in the build 25 logs, both games): Margit's start waits on group 1 = "is my
// world" (3[26]) AND 3[3] "entity 10000850 within 25.0 m of entity 10000" (instruction 20), OR'd with 3[23] on 10000850
// (instruction 22), AND flag 10000850 off (3[0], instruction 24); the host/guest split 1003[12] comes after (instruction
// 27). On a guest "is my world" is 0, so the guest's own game never starts it, but its 3[3] condition is still a
// condition object with its own verdict (bit 0 of +0x18): the guest's game reports that verdict and the host's game
// starts the fight on it.

/// EMEVD 3[3] IfEntityInoutsideRadiusOfEntity.
pub const IN_OUT_RADIUS: (u32, u32) = (3, 3);
/// How long the host keeps a guest's distance word waiting for its own test (and for the host to be ready).
pub const DISTANCE_WORD_KEEP: Duration = Duration::from_secs(30);
/// Words kept by the host at most (one per event).
pub const DISTANCE_WORDS_MAX: usize = 8;
/// Event-and-load latches a guest keeps at most.
pub const DISTANCE_LATCHES_MAX: usize = 64;

/// Whether an event's instruction list is a boss start a distance test can start (pure): it shows a boss bar
/// (2003[11]), turns a character's AI on (2004[1]) and tests an entity's distance (3[3]). Margit (10002860) is one; the
/// fog gate 9005800 and the common enemy wake-ups are not (no bar).
pub fn is_distance_start(ids: &[(u32, u32)]) -> bool {
    ids.contains(&BOSS_BAR) && ids.contains(&AI_ON) && ids.contains(&IN_OUT_RADIUS)
}

/// One `EcTestDistance` condition that is this rule's shape: an inside test with 10000 (this game's player) as one
/// entity, `other` the other entity, `radius` the start distance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DistanceRow {
    pub other: u32,
    pub radius: f32,
}

/// The rule's row of one distance test (pure): `inside` (+0x29 = 1), entity A (+0x2C), entity B (+0x30), the radius
/// (+0x34). None: an outside test, neither entity 10000, both 10000, or a radius that is not a finite positive number.
pub fn distance_row(inside: bool, a: u32, b: u32, radius: f32) -> Option<DistanceRow> {
    if !inside || !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    let other = match (a == LOCAL_PLAYER, b == LOCAL_PLAYER) {
        (true, false) => b,
        (false, true) => a,
        _ => return None,
    };
    Some(DistanceRow { other, radius })
}

/// What one guest-side distance verdict is for the latch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// Not an edge (the same verdict as last time, or false).
    None,
    /// A false->true edge (`first` = the first verdict of this event in this load was already true: "load") that sends
    /// the word (the first in this load for this event).
    Send { first: bool },
    /// A false->true edge after the word of this load went (logged, not sent again).
    Again,
}

/// A guest's per event-and-load latch (pure apart from itself): one word per event per load, every edge seen.
#[derive(Clone, Debug, Default)]
pub struct DistanceLatch {
    /// (event, load, the last verdict, the word sent).
    seen: Vec<(u32, u32, bool, bool)>,
}

impl DistanceLatch {
    pub const fn new() -> Self {
        DistanceLatch { seen: Vec::new() }
    }

    /// One verdict of event `event`'s distance test in `load`.
    pub fn step(&mut self, event: u32, load: u32, verdict: bool) -> Edge {
        self.seen.retain(|s| s.1 == load);
        let at = match self.seen.iter().position(|s| s.0 == event) {
            Some(at) => at,
            None => {
                if self.seen.len() >= DISTANCE_LATCHES_MAX {
                    self.seen.remove(0);
                }
                self.seen.push((event, load, false, false));
                if verdict {
                    let last = self.seen.len() - 1;
                    self.seen[last].2 = true;
                    self.seen[last].3 = true;
                    return Edge::Send { first: true };
                }
                return Edge::None;
            }
        };
        let s = &mut self.seen[at];
        let was = s.2;
        s.2 = verdict;
        if !verdict || was {
            return Edge::None;
        }
        if s.3 {
            return Edge::Again;
        }
        s.3 = true;
        Edge::Send { first: false }
    }

    /// A host refusal of event `event`'s word (docs/plans/2026-12-09b/03 decision 4): its word of this load is spent no
    /// more, so the next false->true edge sends again (a guest still inside sends again only after stepping out and
    /// back in: no word loop while it stands there). False when this latch holds no sent word for that event.
    pub fn rearm(&mut self, event: u32) -> bool {
        match self.seen.iter_mut().find(|s| s.0 == event && s.3) {
            Some(s) => {
                s.3 = false;
                true
            }
            None => false,
        }
    }
}

/// The guest's distance word (kind 72's `who`): the other entity, the radius, this guest's map block.
pub fn distance_word(other: u32, radius: f32, block: u32) -> String {
    format!("{other} {radius:.1} {block:#x}")
}

/// The word read back (pure): (other entity, radius, block). None for anything else (the host's refusal starts with
/// "refused").
pub fn parse_distance_word(who: &str) -> Option<(u32, f32, u32)> {
    let mut parts = who.split(' ');
    let other = parts.next()?.parse().ok()?;
    let radius: f32 = parts.next()?.parse().ok()?;
    let block = u32::from_str_radix(parts.next()?.strip_prefix("0x")?, 16).ok()?;
    if parts.next().is_some() || !radius.is_finite() {
        return None;
    }
    Some((other, radius, block))
}

/// The host's refusal word to one guest (kind 72's `who` from the host): `refused <steam> <why>`.
pub fn refusal_word(steam: u64, why: DistanceRefusal) -> String {
    format!("refused {steam} {}", why.code())
}

/// The refusal read back (pure): (the guest it is for, why).
pub fn parse_refusal(who: &str) -> Option<(u64, DistanceRefusal)> {
    let mut parts = who.split(' ');
    if parts.next()? != "refused" {
        return None;
    }
    let steam = parts.next()?.parse().ok()?;
    let why = DistanceRefusal::from_code(parts.next()?)?;
    Some((steam, why))
}

/// Why the host refuses a guest's distance start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DistanceRefusal {
    /// The event is not a boss start the host recognises (or its list could not be read).
    NotABossStart,
    /// The sender's copy is not a living session member in this game's world.
    NotAlive,
    /// The sender's copy stands in another map block than the host's running event.
    OtherBlock,
    /// The word waited longer than [`DISTANCE_WORD_KEEP`], or the host loaded since it came.
    Stale,
    /// The host waited for itself too long ([`HostWait`]).
    HostBusy(HostWait),
}

impl DistanceRefusal {
    pub fn text(self) -> &'static str {
        match self {
            DistanceRefusal::NotABossStart => "not a boss start here",
            DistanceRefusal::NotAlive => "the walker's copy is not alive here",
            DistanceRefusal::OtherBlock => "the walker's copy is in another map block",
            DistanceRefusal::Stale => "the word is stale",
            DistanceRefusal::HostBusy(w) => w.text(),
        }
    }

    fn code(self) -> &'static str {
        match self {
            DistanceRefusal::NotABossStart => "start",
            DistanceRefusal::NotAlive => "alive",
            DistanceRefusal::OtherBlock => "block",
            DistanceRefusal::Stale => "stale",
            DistanceRefusal::HostBusy(HostWait::Loading) => "loading",
            DistanceRefusal::HostBusy(HostWait::Joining) => "joining",
            DistanceRefusal::HostBusy(HostWait::Cutscene) => "cutscene",
            DistanceRefusal::HostBusy(HostWait::Dead) => "dead",
            DistanceRefusal::HostBusy(HostWait::Held) => "held",
            DistanceRefusal::HostBusy(HostWait::HoldUnknown) => "hold",
        }
    }

    fn from_code(code: &str) -> Option<Self> {
        Some(match code {
            "start" => DistanceRefusal::NotABossStart,
            "alive" => DistanceRefusal::NotAlive,
            "block" => DistanceRefusal::OtherBlock,
            "stale" => DistanceRefusal::Stale,
            "loading" => DistanceRefusal::HostBusy(HostWait::Loading),
            "joining" => DistanceRefusal::HostBusy(HostWait::Joining),
            "cutscene" => DistanceRefusal::HostBusy(HostWait::Cutscene),
            "dead" => DistanceRefusal::HostBusy(HostWait::Dead),
            "held" => DistanceRefusal::HostBusy(HostWait::Held),
            "hold" => DistanceRefusal::HostBusy(HostWait::HoldUnknown),
            _ => return None,
        })
    }
}

/// Which source placed the walker's copy (docs/plans/2026-12-09b/03, PORT item 172).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceSource {
    /// The copy's own block (`ChrIns.block_id`, else its override, else its origin).
    Chr,
    /// The copy's block unreadable: the guest's own word block.
    Word,
    /// Both unreadable: the copy's position against the event's other entity (within the radius).
    Position,
    /// Nothing readable.
    None,
}

impl PlaceSource {
    pub fn text(self) -> &'static str {
        match self {
            PlaceSource::Chr => "chr",
            PlaceSource::Word => "word",
            PlaceSource::Position => "position",
            PlaceSource::None => "none",
        }
    }
}

/// A block read that means "not set" (0 or 0xFFFFFFFF).
pub fn block_unreadable(block: u32) -> bool {
    block == 0 || block == u32::MAX
}

/// A copy's map block from its character's fields in the decision 1 order (pure): `block_id`, else `block_id_override`,
/// else `block_origin`; each 0 or 0xFFFFFFFF is unreadable. None: none set. The game keeps `PlayerIns.current_block_id`
/// for its own main player only (a remote copy reads 0xFFFFFFFF there, build 26 live), so it is never asked for a copy.
pub fn copy_block_of(block_id: u32, block_id_override: u32, block_origin: u32) -> Option<u32> {
    [block_id, block_id_override, block_origin].into_iter().find(|b| !block_unreadable(*b))
}

/// The position fallback's slack (m) over the test's radius: a copy trails its player's own body by a few metres.
pub const POSITION_SLACK_M: f32 = 5.0;

/// Where the host sees the walker's copy for a distance word (decision 2): the copy's own block (`copy`), the guest's
/// word block (`word`, 0 when unknown) and the running event's block (`event`); `near_entity` the position fallback's
/// answer (None: not asked or not readable).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopyPlace {
    pub copy: Option<u32>,
    pub word: u32,
    pub event: u32,
    pub near_entity: Option<bool>,
}

impl CopyPlace {
    /// Whether the copy stands at the event, and which source said so (pure): a readable copy block decides by map
    /// ([`crate::nearby::same_place`], not raw equality); unreadable is not "another block": the word block decides
    /// next, then the position. None: nothing readable (refused as another block).
    pub fn at_event(self) -> (Option<bool>, PlaceSource) {
        if let Some(block) = self.copy.filter(|b| !block_unreadable(*b)) {
            return (Some(crate::nearby::same_place(block, self.event)), PlaceSource::Chr);
        }
        if !block_unreadable(self.word) {
            return (Some(crate::nearby::same_place(self.word, self.event)), PlaceSource::Word);
        }
        match self.near_entity {
            Some(near) => (Some(near), PlaceSource::Position),
            None => (None, PlaceSource::None),
        }
    }

    /// The position fallback (pure): the copy's physics position within the test's radius of the other entity's (both in
    /// this game's one physics frame), with [`POSITION_SLACK_M`] for the copy trailing the guest's own body. A position
    /// that is not a number is not read (None).
    pub fn near_by_position(copy: [f32; 3], entity: [f32; 3], radius: f32) -> Option<bool> {
        let d = crate::nearby::distance(copy, entity);
        d.is_finite().then_some(d <= radius + POSITION_SLACK_M)
    }

    /// Whether the position fallback is needed (both blocks unreadable).
    pub fn needs_position(self) -> bool {
        self.copy.is_none_or(block_unreadable) && block_unreadable(self.word)
    }
}

/// The host's verdict on a guest's distance word at its own test of that event (pure), in this order: the word is fresh
/// (`age` within [`DISTANCE_WORD_KEEP`], and no load since it came: `word_load == load`), the event is a recognised boss
/// start (`recognised`: None = the list unreadable), the sender's copy is a living member (`alive`), it stands at the
/// event's map block (`place`, [`CopyPlace::at_event`]: an unreadable copy block falls back to the word block, then the
/// position; nothing readable is refused), and the host is ready (`ready`; a not-ready host waits while the word is
/// fresh: `Ok(false)`). `Ok(true)` = start now.
pub fn accept_distance_word(
    age: Duration,
    word_load: u32,
    load: u32,
    recognised: Option<bool>,
    alive: bool,
    place: CopyPlace,
    ready: Result<(), HostWait>,
) -> Result<bool, DistanceRefusal> {
    let same_block = place.at_event().0;
    if word_load != load {
        return Err(DistanceRefusal::Stale);
    }
    if recognised != Some(true) {
        return Err(DistanceRefusal::NotABossStart);
    }
    if !alive {
        return Err(DistanceRefusal::NotAlive);
    }
    if same_block != Some(true) {
        return Err(DistanceRefusal::OtherBlock);
    }
    match ready {
        Ok(()) if age <= DISTANCE_WORD_KEEP => Ok(true),
        Ok(()) => Err(DistanceRefusal::Stale),
        Err(why) if age > DISTANCE_WORD_KEEP => Err(DistanceRefusal::HostBusy(why)),
        Err(_) => Ok(false),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    // The instruction lists as dumped by door_watch in the 2026-12-08 logs (bank, index; at most the first 80).
    // 31032810 the cave (3[26] own world and Inside(10000, 31032800), then 2003[69], 2004[1], 2003[11]); 10002810 Godrick
    // (two Inside(10000, 10002800) waits: the first encounter with the intro 2002[11], the repeat); 10002860 Margit; 9005800
    // the fog gate (two 3[2] on 10000, no bar, no 2004[1]).
    pub(crate) const MARGIT_10002860: [(u32, u32); 49] = [
        (1003, 101), (2004, 5), (2004, 39), (2004, 4), (1000, 4), (1014, 0), (2004, 1), (1003, 12), (2003, 66),
        (4, 3), (4, 31), (4, 31), (4, 31), (4, 31), (1000, 2), (1003, 101), (1003, 101), (2004, 5), (2004, 73),
        (3, 26), (3, 3), (0, 0), (3, 23), (0, 0), (3, 0), (0, 0), (2004, 73), (1003, 12), (2009, 8), (1003, 12),
        (2002, 11), (1000, 3), (2002, 3), (1001, 6), (2004, 5), (2003, 18), (2003, 69), (1000, 103), (1014, 1),
        (3, 0), (3, 2), (0, 0), (1003, 12), (2009, 8), (1014, 2), (2004, 1), (2004, 34), (2003, 11), (2003, 69),
    ];
    pub(crate) const GODRICK_10002810: [(u32, u32); 73] = [
        (1003, 101), (2004, 5), (2004, 39), (2004, 4), (2005, 3), (2005, 3), (2005, 3), (1003, 101), (2005, 3),
        (2005, 3), (1000, 4), (1014, 10), (2005, 3), (2005, 3), (1000, 4), (1014, 0), (2005, 6), (2004, 1), (4, 3),
        (4, 3), (4, 3), (4, 3), (4, 3), (1000, 2), (1003, 101), (2003, 18), (2005, 3), (2005, 3), (2005, 3),
        (2005, 3), (3, 0), (3, 2), (0, 0), (2006, 1), (2006, 1), (2006, 1), (2006, 1), (2006, 1), (1003, 12),
        (2009, 8), (1003, 12), (2002, 11), (1000, 3), (2002, 3), (1001, 6), (1003, 12), (2008, 4), (2006, 2),
        (2006, 2), (2006, 2), (2006, 2), (2006, 2), (2005, 3), (2005, 3), (2004, 41), (2005, 3), (2003, 18),
        (2003, 69), (1000, 103), (1014, 1), (2005, 3), (2005, 3), (2005, 3), (2005, 3), (2005, 3), (2004, 41), (3, 0),
        (3, 2), (0, 0), (1014, 2), (2004, 1), (2004, 34), (2003, 11),
    ];
    const FOG_9005800: [(u32, u32); 63] = [
        (1003, 101), (1001, 1), (1000, 108), (1003, 101), (1000, 10), (3, 2), (3, 0), (0, 0), (3, 26), (0, 0), (3, 0),
        (0, 0), (1003, 2), (1000, 103), (1014, 0), (1003, 13), (3, 26), (3, 0), (3, 24), (3, 0), (0, 0), (0, 0),
        (1003, 13), (1003, 2), (2010, 11), (1004, 0), (2004, 14), (1000, 3), (2004, 14), (1014, 3), (1003, 101),
        (1, 0), (3, 2), (0, 0), (0, 0), (3, 26), (3, 0), (0, 0), (3, 0), (0, 0), (1003, 2), (1000, 8), (1014, 1),
        (1003, 13), (2009, 6), (2004, 28), (1014, 2), (2009, 4), (2003, 69), (1003, 14), (1000, 4), (1014, 10),
        (1003, 14), (3, 26), (3, 0), (3, 6), (3, 6), (0, 0), (3, 24), (0, 0), (2004, 14), (2009, 8), (1000, 4),
    ];
    const CAVE_31032810: [(u32, u32); 23] = [
        (1003, 101), (2004, 5), (2004, 39), (2004, 4), (1000, 4), (1014, 0), (2004, 1), (2004, 39), (2003, 18),
        (3, 26), (3, 2), (0, 0), (0, 0), (2003, 69), (1000, 103), (1014, 1), (1014, 2), (2004, 1), (2004, 39),
        (2004, 34), (2003, 11), (1001, 0), (2003, 18),
    ];

    /// The common enemy wake-up 90005250 as dumped: an AI on after a region test on 10000, no bar.
    const WAKE_90005250: [(u32, u32); 53] = [
        (1003, 2), (2004, 1), (4, 3), (4, 5), (0, 0), (4, 3), (4, 3), (4, 3), (3, 2), (4, 5), (4, 5), (4, 5), (4, 5),
        (4, 5), (4, 5), (4, 5), (4, 5), (4, 5), (4, 5), (4, 5), (4, 5), (4, 5), (4, 5), (4, 5), (4, 5), (4, 5),
        (4, 5), (4, 5), (4, 5), (4, 5), (4, 5), (4, 5), (0, 0), (3, 23), (4, 34), (4, 34), (4, 34), (4, 34), (4, 34),
        (0, 0), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0), (2003, 69), (1000, 107), (1001, 0), (1000, 5),
        (2003, 18), (1014, 1), (2004, 1),
    ];

    fn test_shape(vanilla: bool) -> RegionTest {
        RegionTest { mode: 0, inside: true, entity: LOCAL_PLAYER, target: 1.0, ratio: false, vanilla }
    }

    const IN: CopySeen = CopySeen { alive: true, inside: Some(true) };
    const OUT: CopySeen = CopySeen { alive: true, inside: Some(false) };
    const DEAD_IN: CopySeen = CopySeen { alive: false, inside: Some(true) };
    const UNREAD: CopySeen = CopySeen { alive: true, inside: None };

    #[test]
    fn recognises_the_cave_and_godrick_starts() {
        assert!(is_boss_start(&CAVE_31032810));
        assert!(is_boss_start(&GODRICK_10002810));
        assert!(is_boss_start(&MARGIT_10002860));
    }

    #[test]
    fn not_9005800_nor_a_plain_region_event() {
        assert!(!is_boss_start(&FOG_9005800));
        assert!(!is_boss_start(&WAKE_90005250));
        assert!(!is_boss_start(&[]));
        // A bar and an AI on with no region test is not a start a body triggers.
        assert!(!is_boss_start(&[(2003, 11), (2004, 1)]));
    }

    /// Gostoc's gate as dumped by door_watch in the build 27 logs (host 22:41:32, guest 22:41:50): the same list on both.
    const GATE_10003734: [(u32, u32); 10] =
        [(3, 0), (3, 0), (3, 0), (4, 0), (3, 2), (4, 3), (3, 0), (0, 0), (2003, 69), (1000, 4)];

    #[test]
    fn shared_approach_needs_listed_id_and_shape() {
        assert!(shared_approach(10003734, &GATE_10003734));
        // Another id with the same list is not on the allowlist.
        assert!(!shared_approach(10003735, &GATE_10003734));
        assert!(!shared_approach(9005800, &GATE_10003734));
        // The listed id with a changed script: no region test, or no type test.
        let no_region: Vec<(u32, u32)> = GATE_10003734.iter().copied().filter(|i| *i != IN_OUT_AREA).collect();
        assert!(!shared_approach(10003734, &no_region));
        let no_type: Vec<(u32, u32)> = GATE_10003734.iter().copied().filter(|i| *i != CHR_TYPE_TEST).collect();
        assert!(!shared_approach(10003734, &no_type));
        assert!(!shared_approach(10003734, &[]));
        assert!(!is_boss_start(&GATE_10003734), "no boss bar: the boss-start rule never asks it");
        // The block helper: a readable copy block decides by map, an unreadable one falls back to the region test.
        assert_eq!(approach_in_block(Some(APPROACH_BLOCK), APPROACH_BLOCK), (true, PlaceSource::Chr));
        assert_eq!(approach_in_block(Some(0x0a01_0000), APPROACH_BLOCK), (false, PlaceSource::Chr));
        assert_eq!(approach_in_block(Some(0x3c2a_2500), APPROACH_BLOCK), (false, PlaceSource::Chr));
        assert_eq!(approach_in_block(Some(u32::MAX), APPROACH_BLOCK), (true, PlaceSource::Position));
        assert_eq!(approach_in_block(None, APPROACH_BLOCK), (true, PlaceSource::Position));
        // Only loaded and quiet: a join, a death or a hold do not hold an approach back.
        assert_eq!(approach_ready(Some(true), Some(true)), Ok(()));
        assert_eq!(approach_ready(Some(false), Some(true)), Err(HostWait::Loading));
        assert_eq!(approach_ready(None, Some(true)), Err(HostWait::Loading));
        assert_eq!(approach_ready(Some(true), Some(false)), Err(HostWait::Cutscene));
        assert_eq!(approach_ready(Some(true), None), Err(HostWait::Cutscene));
    }

    #[test]
    fn a_boss_start_is_not_an_approach() {
        // Even if a boss start's id were listed, its shape (bar, AI on, region) keeps it under the boss-start rule.
        for list in [&GODRICK_10002810[..], &MARGIT_10002860[..], &CAVE_31032810[..]] {
            assert!(is_boss_start(list));
            assert!(!shared_approach(10003734, list));
        }
        let mut with_type = CAVE_31032810.to_vec();
        with_type.push(CHR_TYPE_TEST);
        assert!(!shared_approach(10003734, &with_type));
        // The fog gate (no type test) is not one; a common wake-up has the same shape (3[2] and 4[3], no bar), so only
        // the allowlist keeps it out.
        assert!(!shared_approach(10003734, &FOG_9005800));
        assert!(!shared_approach(90005250, &WAKE_90005250));
    }

    #[test]
    fn ask_takes_an_approach_like_a_start() {
        // The caller passes "boss start or shared approach" as one argument: the same answers as for a start.
        let approach = shared_approach(10003734, &GATE_10003734);
        assert_eq!(ask(true, true, approach, test_shape(false), &[IN]), Ask::CopyInside(0));
        assert_eq!(ask(true, true, approach, test_shape(false), &[OUT]), Ask::NoCopyInside);
        assert_eq!(ask(true, true, approach, test_shape(false), &[OUT, IN]), Ask::CopyInside(1));
        assert_eq!(ask(true, true, approach, test_shape(false), &[UNREAD]), Ask::CopyUnreadable(0));
        // The host's own body inside (vanilla true), a guest, out of a session: not ours.
        assert_eq!(ask(true, true, approach, test_shape(true), &[IN]), Ask::NotOurs);
        assert_eq!(ask(false, true, approach, test_shape(false), &[IN]), Ask::NotOurs);
        assert_eq!(ask(true, false, approach, test_shape(false), &[IN]), Ask::NotOurs);
        // Another shape of test (the gate's own is the plain one-player test).
        assert_eq!(ask(true, true, approach, RegionTest { target: 2.0, ..test_shape(false) }, &[IN]), Ask::NotOurs);
        // Neither a start nor an approach.
        assert_eq!(ask(true, true, shared_approach(10003735, &GATE_10003734), test_shape(false), &[IN]), Ask::NotOurs);
    }

    #[test]
    fn dead_copy_never_opens_an_approach() {
        let approach = shared_approach(10003734, &GATE_10003734);
        assert_eq!(ask(true, true, approach, test_shape(false), &[DEAD_IN]), Ask::NotOurs);
        assert_eq!(ask(true, true, approach, test_shape(false), &[DEAD_IN, OUT]), Ask::NoCopyInside);
        assert_eq!(ask(true, true, approach, test_shape(false), &[DEAD_IN, UNREAD]), Ask::CopyUnreadable(1));
        // The copy-alive rule: the faded copy at its death spot, or one whose player left, is no body.
        let live = CopyState { status: 4, update: 4, active: true, member: true, death_flag: false, hp: 1 };
        assert!(copy_alive(live));
        assert!(!copy_alive(CopyState { status: 2, update: 2, ..live }));
        assert!(!copy_alive(CopyState { hp: 0, ..live }));
        assert!(!copy_alive(CopyState { member: false, ..live }));
    }

    #[test]
    fn only_the_plain_one_player_inside_shape_is_ours() {
        assert!(test_shape(false).player_inside_shape());
        for t in [
            RegionTest { mode: 1, ..test_shape(false) },
            RegionTest { inside: false, ..test_shape(false) },
            RegionTest { entity: 10001, ..test_shape(false) },
            RegionTest { target: 2.0, ..test_shape(false) },
            RegionTest { ratio: true, ..test_shape(false) },
        ] {
            assert!(!t.player_inside_shape(), "{t:?}");
            assert_eq!(ask(true, true, true, t, &[IN]), Ask::NotOurs);
        }
    }

    #[test]
    fn any_player_starts_table() {
        // (host, boss start, copy, vanilla) -> with the switch on.
        let rows: [(bool, bool, CopySeen, bool, Option<bool>); 12] = [
            (true, true, IN, false, Some(true)),
            (true, true, OUT, false, Some(false)),
            (true, true, DEAD_IN, false, None),
            (true, true, IN, true, None),
            (true, false, IN, false, None),
            (true, false, OUT, false, None),
            (false, true, IN, false, None),
            (false, true, OUT, false, None),
            (false, false, IN, false, None),
            (true, true, OUT, true, None),
            (false, true, DEAD_IN, false, None),
            (true, false, DEAD_IN, true, None),
        ];
        for (host, boss, copy, vanilla, want) in rows {
            assert_eq!(any_player_starts(host, true, true, boss, test_shape(vanilla), &[copy]), want, "{host} {boss} {copy:?} {vanilla}");
            // Out of a session, or with the switch off: never a decision.
            assert_eq!(any_player_starts(host, false, true, boss, test_shape(vanilla), &[copy]), None);
            assert_eq!(any_player_starts(host, true, false, boss, test_shape(vanilla), &[copy]), None);
        }
        // Two copies: one inside is enough; a dead one inside never is.
        assert_eq!(ask(true, true, true, test_shape(false), &[OUT, IN]), Ask::CopyInside(1));
        assert_eq!(ask(true, true, true, test_shape(false), &[DEAD_IN, OUT]), Ask::NoCopyInside);
        // No copy at all: not a session with a live member.
        assert_eq!(ask(true, true, true, test_shape(false), &[]), Ask::NotOurs);
        assert_eq!(ask(true, true, true, test_shape(false), &[DEAD_IN]), Ask::NotOurs);
    }

    #[test]
    fn unreadable_copy_keeps_vanilla() {
        assert_eq!(ask(true, true, true, test_shape(false), &[UNREAD]), Ask::CopyUnreadable(0));
        assert_eq!(any_player_starts(true, true, true, true, test_shape(false), &[UNREAD]), None);
        // Another copy inside still starts it; an unreadable one beside copies outside keeps the game's answer.
        assert_eq!(ask(true, true, true, test_shape(false), &[UNREAD, IN]), Ask::CopyInside(1));
        assert_eq!(ask(true, true, true, test_shape(false), &[OUT, UNREAD]), Ask::CopyUnreadable(1));
        let mut log = StartLog::default();
        let out = log.step(1, 31032810, true, Ask::CopyUnreadable(0), Ok(()), Instant::now());
        assert!(!out.write && out.unreadable_line);
        assert!(!log.step(1, 31032810, true, Ask::CopyUnreadable(0), Ok(()), Instant::now()).unreadable_line);
    }

    /// Spec 2026-12-08/04 decision 10: an unreadable hold still waits, but says so apart from a real hold.
    #[test]
    fn host_ready_with_a_none_hold_waits_unknown() {
        let (t, f) = (Some(true), Some(false));
        assert_eq!(host_ready(t, f, t, t, None), Err(HostWait::HoldUnknown));
        assert_eq!(HostWait::HoldUnknown.text(), "hold state unreadable");
        assert_ne!(host_ready(t, f, t, t, None), host_ready(t, f, t, t, t));
        // An earlier failing input still names the wait first.
        assert_eq!(host_ready(t, f, t, f, None), Err(HostWait::Dead));
    }

    #[test]
    fn host_ready_table() {
        let t = Some(true);
        let f = Some(false);
        // (loaded, joining, cutscene quiet, alive, held)
        assert_eq!(host_ready(t, f, t, t, f), Ok(()));
        assert_eq!(host_ready(f, f, t, t, f), Err(HostWait::Loading));
        assert_eq!(host_ready(t, t, t, t, f), Err(HostWait::Joining));
        assert_eq!(host_ready(t, f, f, t, f), Err(HostWait::Cutscene));
        assert_eq!(host_ready(t, f, t, f, f), Err(HostWait::Dead));
        assert_eq!(host_ready(t, f, t, t, t), Err(HostWait::Held));
        // Unreadable inputs are not ready, each for its own reason.
        assert_eq!(host_ready(None, f, t, t, f), Err(HostWait::Loading));
        assert_eq!(host_ready(t, None, t, t, f), Err(HostWait::Joining));
        assert_eq!(host_ready(t, f, None, t, f), Err(HostWait::Cutscene));
        assert_eq!(host_ready(t, f, t, None, f), Err(HostWait::Dead));
        assert_eq!(host_ready(t, f, t, t, None), Err(HostWait::HoldUnknown));
        // The first failing input names the wait.
        assert_eq!(host_ready(f, t, f, f, t), Err(HostWait::Loading));
        // The cutscene input: quiet only after a full second with nothing playing.
        assert_eq!(cutscene_quiet(Some(false), Some(Duration::from_millis(1000))), Some(true));
        assert_eq!(cutscene_quiet(Some(false), Some(Duration::from_millis(999))), Some(false));
        assert_eq!(cutscene_quiet(Some(true), Some(Duration::MAX)), Some(false));
        assert_eq!(cutscene_quiet(Some(false), None), None);
        // Review 2026-12-07: an unknown cutscene manager is not quiet (the game's read takes it as "not playing").
        assert_eq!(cutscene_quiet(None, Some(Duration::MAX)), None);
        assert_eq!(host_ready(t, f, cutscene_quiet(None, Some(Duration::MAX)), t, f), Err(HostWait::Cutscene));
        assert_eq!(HostWait::Cutscene.text(), "in a cutscene");
        assert_eq!(HostWait::Joining.text(), "finishing a guest's join");
    }

    /// Review 2026-12-07: only a copy in the world, drawn and updated, wired, still a session member, not dead and with HP
    /// counts. The dead guest's frozen faded copy (status 2, update 2, death flag cleared, HP back above 0 after the
    /// guest's respawn) and a copy whose session entry is gone do not.
    #[test]
    fn only_a_living_member_in_the_world_counts() {
        let live = CopyState { status: 4, update: 4, active: true, member: true, death_flag: false, hp: 414 };
        assert!(copy_alive(live));
        let faded = CopyState { status: 2, update: 2, ..live };
        assert!(!copy_alive(faded), "the faded copy at its death spot");
        assert!(!copy_alive(CopyState { update: 2, ..live }), "held, its position not updated");
        assert!(!copy_alive(CopyState { status: 2, ..live }));
        assert!(!copy_alive(CopyState { member: false, ..live }), "its session entry is gone (a leave, a lost link)");
        assert!(!copy_alive(CopyState { active: false, ..live }));
        assert!(!copy_alive(CopyState { death_flag: true, ..live }));
        assert!(!copy_alive(CopyState { hp: 0, ..live }));
    }

    /// Review 2026-12-07: an id's answer is kept for the session (one instruction-list read per id, not per load); a
    /// start-up script (0, 50) or an unreadable list only for the load.
    #[test]
    fn the_recogniser_keeps_ids_for_the_session() {
        let mut r = Recognised::default();
        assert_eq!(r.get(10002810, 1), None);
        r.put(10002810, 1, Some(true));
        r.put(90005250, 1, Some(false));
        r.put(0, 1, Some(true));
        r.put(31032810, 1, None);
        assert_eq!(r.get(10002810, 1), Some(true));
        assert_eq!(r.get(31032810, 1), Some(false), "unreadable: no for this load");
        assert_eq!(r.get(0, 1), Some(true));
        // The next load: the session's answers stay, the load's are asked again.
        assert_eq!(r.get(10002810, 2), Some(true));
        assert_eq!(r.get(90005250, 2), Some(false));
        assert_eq!(r.get(31032810, 2), None);
        assert_eq!(r.get(0, 2), None);
        assert!(kept_for_session(9005800) && !kept_for_session(50));
    }

    /// Review 2026-12-07: a link check the OS budget deferred is not kept (asked again next frame); answers are kept per
    /// pointer and load.
    #[test]
    fn a_deferred_link_check_is_asked_again() {
        let mut m = LinkMemo::<2>::new();
        assert_eq!(m.check(0, 0x5000_0000, 1, || None), None);
        assert_eq!(m.check(0, 0x5000_0000, 1, || Some(true)), Some(true));
        assert_eq!(m.check(0, 0x5000_0000, 1, || panic!("kept")), Some(true));
        assert_eq!(m.check(0, 0x5000_1000, 1, || Some(false)), Some(false), "a changed pointer is asked");
        assert_eq!(m.check(0, 0x5000_1000, 1, || panic!("kept")), Some(false));
        assert_eq!(m.check(0, 0x5000_1000, 2, || Some(true)), Some(true), "a new load asks again");
        assert_eq!(m.check(1, 0x100, 2, || panic!("null-like")), Some(false));
        assert_eq!(m.check(5, 0x5000_0000, 2, || Some(true)), Some(true), "past N: asked every time");
    }

    #[test]
    fn a_waiting_start_runs_once_the_host_is_ready() {
        let mut log = StartLog::default();
        let t0 = Instant::now();
        let mut wait_lines = 0;
        for frame in 0..30u64 {
            let out = log.step(3, 10002810, true, Ask::CopyInside(0), Err(HostWait::Cutscene), t0 + Duration::from_millis(frame * 16));
            assert!(!out.write, "a waiting start keeps the game's false");
            assert!(out.start_line.is_none());
            wait_lines += usize::from(out.wait_line.is_some());
        }
        assert_eq!(wait_lines, 1, "one wait line per reason per event per load");
        // The cutscene ended a second ago: the next ask writes true, with one "started after waiting" line.
        let ready_at = t0 + Duration::from_secs(2);
        let out = log.step(3, 10002810, true, Ask::CopyInside(0), Ok(()), ready_at);
        assert!(out.write);
        assert_eq!(out.start_line, Some(Some((Duration::from_secs(2), vec![HostWait::Cutscene]))));
        // Asked again (an AND group still waiting on another condition): true again, no second line.
        let again = log.step(3, 10002810, true, Ask::CopyInside(0), Ok(()), ready_at + Duration::from_millis(16));
        assert!(again.write && again.start_line.is_none());
        // The host follows into the fog once per load.
        assert!(log.host_follows(3, FogPhase::PastPrompt(39)));
        assert!(!log.host_follows(3, FogPhase::PastPrompt(39)));
        assert!(!log.follow_open(3));
        // A new load starts over: a start with no wait says so.
        let out = log.step(4, 10002810, true, Ask::CopyInside(0), Ok(()), ready_at);
        assert_eq!(out.start_line, Some(None));
        assert!(log.started_in(4) && !log.started_in(3));
    }

    #[test]
    fn a_second_reason_gets_its_own_line_and_the_copy_walking_out_starts_nothing() {
        let mut log = StartLog::default();
        let now = Instant::now();
        assert_eq!(log.step(1, 7, true, Ask::CopyInside(0), Err(HostWait::Loading), now).wait_line, Some(HostWait::Loading));
        assert_eq!(log.step(1, 7, true, Ask::CopyInside(0), Err(HostWait::Dead), now).wait_line, Some(HostWait::Dead));
        assert_eq!(log.step(1, 7, true, Ask::CopyInside(0), Err(HostWait::Loading), now).wait_line, None);
        // The guest walked back out: nothing is written, nothing was queued.
        let out = log.step(1, 7, true, Ask::NoCopyInside, Ok(()), now);
        assert!(!out.write && out.start_line.is_none());
        assert!(!log.host_follows(1, FogPhase::PastPrompt(39)));
    }

    /// Review 2026-12-07: a wait ends when every living copy is outside again (one "wait ended" note); a later entry
    /// reports only its own wait and its own reasons, and the reasons' lines are not said twice in the load.
    #[test]
    fn a_wait_the_copy_walked_out_of_is_closed() {
        let mut log = StartLog::default();
        let t0 = Instant::now();
        assert_eq!(log.step(1, 10002810, true, Ask::CopyInside(0), Err(HostWait::Cutscene), t0).wait_line, Some(HostWait::Cutscene));
        let out = log.step(1, 10002810, true, Ask::NoCopyInside, Ok(()), t0 + Duration::from_secs(1));
        assert_eq!(out.wait_ended, Some(Duration::from_secs(1)));
        assert!(!out.write && out.start_line.is_none());
        // Outside again: no second note.
        assert_eq!(log.step(1, 10002810, true, Ask::NoCopyInside, Ok(()), t0 + Duration::from_secs(2)).wait_ended, None);
        // Three minutes later the guest walks in again, the host busy for 1 s on the same reason (no second line).
        let back = t0 + Duration::from_secs(180);
        assert_eq!(log.step(1, 10002810, true, Ask::CopyInside(0), Err(HostWait::Cutscene), back).wait_line, None);
        let out = log.step(1, 10002810, true, Ask::CopyInside(0), Ok(()), back + Duration::from_secs(1));
        assert!(out.write);
        assert_eq!(out.start_line, Some(Some((Duration::from_secs(1), vec![HostWait::Cutscene]))));
        // Walking in again with the host ready from the start: "started" with no wait.
        let mut log = StartLog::default();
        log.step(1, 7, true, Ask::CopyInside(0), Err(HostWait::Dead), t0);
        log.step(1, 7, true, Ask::NoCopyInside, Ok(()), t0);
        assert_eq!(log.step(1, 7, true, Ask::CopyInside(0), Ok(()), t0).start_line, Some(None));
        // After a start, the copy walking out is no wait ending.
        assert_eq!(log.step(1, 7, true, Ask::NoCopyInside, Ok(()), t0).wait_ended, None);
    }

    /// Review 2026-12-07: the host's fog script read true before its prompt (the host only at the fog) is its own line,
    /// and does not use up the line for going through.
    #[test]
    fn standing_at_the_fog_is_not_going_through() {
        assert_eq!(fog_phase(Some(7)), FogPhase::BeforePrompt(7));
        assert_eq!(fog_phase(Some(FOG_PROMPT_WAIT)), FogPhase::BeforePrompt(FOG_PROMPT_WAIT));
        assert_eq!(fog_phase(Some(39)), FogPhase::PastPrompt(39));
        assert_eq!(fog_phase(None), FogPhase::Unknown);
        let mut log = StartLog::default();
        // No guest start in this load: nothing.
        assert!(!log.follow_open(1) && !log.host_follows(1, FogPhase::PastPrompt(39)));
        assert!(log.step(1, 7, true, Ask::CopyInside(0), Ok(()), Instant::now()).write);
        assert!(log.host_follows(1, FogPhase::BeforePrompt(7)));
        assert!(!log.host_follows(1, FogPhase::BeforePrompt(7)));
        assert!(log.follow_open(1), "standing at the fog leaves the follow line open");
        assert!(log.host_follows(1, FogPhase::PastPrompt(39)));
        assert!(!log.follow_open(1) && !log.host_follows(1, FogPhase::Unknown));
    }

    #[test]
    fn the_switch_off_writes_nothing_and_names_the_copy_once() {
        let mut log = StartLog::default();
        let now = Instant::now();
        let out = log.step(1, 7, false, Ask::CopyInside(0), Ok(()), now);
        assert!(!out.write && out.off_line && out.start_line.is_none());
        assert!(!log.step(1, 7, false, Ask::CopyInside(0), Ok(()), now).off_line);
    }

    #[test]
    fn outside_lines_are_once_per_event_and_ten_a_load() {
        let mut log = StartLog::default();
        let now = Instant::now();
        let said: usize = (0..15u32).map(|e| usize::from(log.step(1, e, true, Ask::NoCopyInside, Ok(()), now).outside_line)).sum();
        assert_eq!(said, OUTSIDE_LINES_PER_LOAD as usize);
        assert!(!log.step(1, 0, true, Ask::NoCopyInside, Ok(()), now).outside_line);
        assert!(log.step(2, 0, true, Ask::NoCopyInside, Ok(()), now).outside_line);
        assert!(log.recognised(2, 0));
        assert!(!log.recognised(2, 0));
        assert!(log.recognised(3, 0));
    }

    #[test]
    fn the_line_budget_caps_a_load_and_a_session() {
        let mut b = LineBudget::new();
        let steps: Vec<Take> = (0..LINES_PER_LOAD + 3).map(|_| b.take(1)).collect();
        assert!(steps[..LINES_PER_LOAD as usize].iter().all(|t| *t == Take::Write));
        assert_eq!(steps[LINES_PER_LOAD as usize], Take::LoadCap);
        assert_eq!(steps[LINES_PER_LOAD as usize + 1], Take::Quiet);
        // Five loads of 20 reach the session's 100; then its cap line once, then nothing.
        for load in 2..=5 {
            for _ in 0..LINES_PER_LOAD {
                assert_eq!(b.take(load), Take::Write);
            }
        }
        assert_eq!(b.take(6), Take::SessionCap);
        assert_eq!(b.take(7), Take::Quiet);
    }

    #[test]
    fn a_distance_row_is_recognised() {
        // Margit's 3[3]: entity A 10000850, entity B 10000, 25.0 m, inside.
        assert_eq!(distance_row(true, 10000850, LOCAL_PLAYER, 25.0), Some(DistanceRow { other: 10000850, radius: 25.0 }));
        assert_eq!(distance_row(true, LOCAL_PLAYER, 10000850, 25.0), Some(DistanceRow { other: 10000850, radius: 25.0 }));
        assert_eq!(distance_row(false, 10000850, LOCAL_PLAYER, 25.0), None, "an outside test");
        assert_eq!(distance_row(true, 10000850, 10000851, 25.0), None, "no 10000");
        assert_eq!(distance_row(true, LOCAL_PLAYER, LOCAL_PLAYER, 25.0), None);
        assert_eq!(distance_row(true, 10000850, LOCAL_PLAYER, f32::NAN), None);
        assert_eq!(distance_row(true, 10000850, LOCAL_PLAYER, 0.0), None);
        assert!(is_distance_start(&MARGIT_10002860));
        assert!(!is_distance_start(&FOG_9005800));
        assert!(!is_distance_start(&WAKE_90005250));
        assert!(!is_distance_start(&CAVE_31032810), "a region start with no 3[3]");
        // The word goes there and back.
        let w = distance_word(10000850, 25.0, 0x0a00_0000);
        assert_eq!(parse_distance_word(&w), Some((10000850, 25.0, 0x0a00_0000)));
        assert_eq!(parse_distance_word("refused 5 dead"), None);
        let r = refusal_word(77, DistanceRefusal::HostBusy(HostWait::Cutscene));
        assert_eq!(parse_refusal(&r), Some((77, DistanceRefusal::HostBusy(HostWait::Cutscene))));
        assert_eq!(parse_refusal(&w), None);
    }

    #[test]
    fn one_word_per_edge_per_load() {
        let mut l = DistanceLatch::new();
        assert_eq!(l.step(10002860, 3, false), Edge::None);
        assert_eq!(l.step(10002860, 3, false), Edge::None);
        assert_eq!(l.step(10002860, 3, true), Edge::Send { first: false });
        assert_eq!(l.step(10002860, 3, true), Edge::None, "still inside");
        assert_eq!(l.step(10002860, 3, false), Edge::None);
        assert_eq!(l.step(10002860, 3, true), Edge::Again, "a second edge in the load is logged, not sent");
        // Another event has its own latch; a new load sends again, and a first verdict that is true already counts.
        assert_eq!(l.step(10002800, 3, true), Edge::Send { first: true });
        assert_eq!(l.step(10002860, 4, true), Edge::Send { first: true });
        assert_eq!(l.step(10002860, 4, true), Edge::None);
    }

    /// The copy place of the old tests: the event block 0x0A000000, the copy there (Some(true)), elsewhere (Some(false))
    /// or unreadable with no word block (None).
    fn at(same: Option<bool>) -> CopyPlace {
        let copy = match same {
            Some(true) => Some(0x0A00_0000),
            Some(false) => Some(0x0A01_0000),
            None => None,
        };
        CopyPlace { copy, word: 0, event: 0x0A00_0000, near_entity: None }
    }

    #[test]
    fn a_stale_load_is_refused() {
        let ok = Ok(());
        let s = Duration::from_secs(1);
        assert_eq!(accept_distance_word(s, 3, 3, Some(true), true, at(Some(true)), ok), Ok(true));
        assert_eq!(accept_distance_word(s, 3, 4, Some(true), true, at(Some(true)), ok), Err(DistanceRefusal::Stale), "the host loaded since");
        assert_eq!(accept_distance_word(DISTANCE_WORD_KEEP + s, 3, 3, Some(true), true, at(Some(true)), ok), Err(DistanceRefusal::Stale));
        assert_eq!(accept_distance_word(s, 3, 3, None, true, at(Some(true)), ok), Err(DistanceRefusal::NotABossStart));
        assert_eq!(accept_distance_word(s, 3, 3, Some(true), false, at(Some(true)), ok), Err(DistanceRefusal::NotAlive));
        assert_eq!(accept_distance_word(s, 3, 3, Some(true), true, at(Some(false)), ok), Err(DistanceRefusal::OtherBlock));
        assert_eq!(accept_distance_word(s, 3, 3, Some(true), true, at(None), ok), Err(DistanceRefusal::OtherBlock));
        // A busy host waits while the word is fresh, then refuses with its reason.
        assert_eq!(accept_distance_word(s, 3, 3, Some(true), true, at(Some(true)), Err(HostWait::Cutscene)), Ok(false));
        assert_eq!(
            accept_distance_word(DISTANCE_WORD_KEEP + s, 3, 3, Some(true), true, at(Some(true)), Err(HostWait::Cutscene)),
            Err(DistanceRefusal::HostBusy(HostWait::Cutscene))
        );
    }

    /// docs/plans/2026-12-09b/03 (build 26 live: the copy's current_block_id read 0xFFFFFFFF, refused as "another map
    /// block"): an unreadable copy block with the word block at the event is accepted on the word; a readable copy block
    /// in another map is refused; a large-tile id against the m60 event block is the same map.
    #[test]
    fn an_unreadable_copy_block_falls_back_to_the_word() {
        let ok = Ok(());
        let s = Duration::from_secs(1);
        let margit = CopyPlace { copy: None, word: 0x0A00_0000, event: 0x0A00_0000, near_entity: None };
        assert_eq!(margit.at_event(), (Some(true), PlaceSource::Word));
        assert_eq!(accept_distance_word(s, 3, 3, Some(true), true, margit, ok), Ok(true));
        assert_eq!(copy_block_of(u32::MAX, 0, u32::MAX), None, "nothing set reads unreadable");
        let elsewhere = CopyPlace { copy: Some(0x0B00_0000), ..margit };
        assert_eq!(elsewhere.at_event(), (Some(false), PlaceSource::Chr));
        assert_eq!(accept_distance_word(s, 3, 3, Some(true), true, elsewhere, ok), Err(DistanceRefusal::OtherBlock));
        let tile = CopyPlace { copy: Some(0x3C0A_0902), word: 0, event: 0x3C2A_2500, near_entity: None };
        assert_eq!(tile.at_event(), (Some(true), PlaceSource::Chr));
        assert_eq!(accept_distance_word(s, 3, 3, Some(true), true, tile, ok), Ok(true));
        // The word block of a guest really elsewhere with an unreadable copy is refused on the word.
        let word_elsewhere = CopyPlace { copy: Some(u32::MAX), word: 0x0A01_0000, ..margit };
        assert!(!word_elsewhere.needs_position());
        assert_eq!(accept_distance_word(s, 3, 3, Some(true), true, word_elsewhere, ok), Err(DistanceRefusal::OtherBlock));
        // Both unreadable: the position decides; not read: refused.
        let none = CopyPlace { copy: None, word: 0, event: 0x0A00_0000, near_entity: None };
        assert!(none.needs_position());
        assert_eq!(none.at_event(), (None, PlaceSource::None));
        assert_eq!(CopyPlace { near_entity: Some(true), ..none }.at_event(), (Some(true), PlaceSource::Position));
        assert_eq!(accept_distance_word(s, 3, 3, Some(true), true, CopyPlace { near_entity: Some(false), ..none }, ok), Err(DistanceRefusal::OtherBlock));
        assert_eq!(CopyPlace::near_by_position([0.0; 3], [29.0, 0.0, 0.0], 25.0), Some(true), "within the radius and slack");
        assert_eq!(CopyPlace::near_by_position([0.0; 3], [31.0, 0.0, 0.0], 25.0), Some(false));
        assert_eq!(CopyPlace::near_by_position([f32::NAN, 0.0, 0.0], [0.0; 3], 25.0), None);
    }

    #[test]
    fn the_copy_block_fields_in_order() {
        assert_eq!(copy_block_of(0x0A00_0000, 0x0B00_0000, 0x0C00_0000), Some(0x0A00_0000));
        assert_eq!(copy_block_of(u32::MAX, 0x0B00_0000, 0x0C00_0000), Some(0x0B00_0000));
        assert_eq!(copy_block_of(0, u32::MAX, 0x0C00_0000), Some(0x0C00_0000));
    }

    /// docs/plans/2026-12-09b/03 decision 4 (build 26 live: "already sent this load" after a refusal): a refusal re-arms
    /// the event's latch; the next edge sends again, standing inside sends nothing.
    #[test]
    fn a_refusal_rearms_the_latch() {
        let mut l = DistanceLatch::new();
        assert!(!l.rearm(10002860), "no word sent yet");
        assert_eq!(l.step(10002860, 3, true), Edge::Send { first: true });
        assert!(l.rearm(10002860));
        assert!(!l.rearm(10002860), "spent once");
        assert_eq!(l.step(10002860, 3, true), Edge::None, "still inside: no loop");
        assert_eq!(l.step(10002860, 3, false), Edge::None);
        assert_eq!(l.step(10002860, 3, true), Edge::Send { first: false }, "the next edge sends again");
        assert_eq!(l.step(10002860, 3, false), Edge::None);
        assert_eq!(l.step(10002860, 3, true), Edge::Again);
    }
}
