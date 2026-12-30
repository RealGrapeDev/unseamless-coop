//! Either player's body starts the host's boss: the pure decisions behind the cdylib's hook in `boss_start.rs`
//! (docs/plans/2026-12-07c/03-boss-starts-for-either-player.md, PORT item 128, live switch `boss_start_any_player`).
//!
//! Static analysis of 2.7.2.0 (read-only; addresses and words only): every boss start waits on "entity 10000 inside the
//! start region" (or within a distance of the boss), and entity 10000 is each game's own player, so on the host only the
//! host's body could start the real boss; a guest walking in first only set the fog's "traversed" flag.
//!
//! Since build 29 a boss start is one class of the party's place rule ([`crate::party_place`], PORT item 189): this module
//! keeps what is its own, the host's readiness, the waits and their lines, which copies count as a living body, and the
//! host's own walk through the fog. A guest's body inside makes the host's test true only while the host is ready (loaded, no
//! guest's join open, no cutscene for 1 s; with the intro still to come, [`scene_follows`], also alive and not held). Otherwise
//! the game's own false stands and the start script asks again next frame: the start waits, never refuses. The start regions
//! are strips a guest crosses in under a second, so a guest that went on into the fight still counts as inside
//! ([`StartLog::walked_in`], [`crate::fight_mark::Presence`]): the wait outlives its walk through.

use std::time::{Duration, Instant};

use crate::party_place::{Ask, LOCAL_PLAYER};

/// How long no cutscene must have played on the host before a guest may start its boss.
pub const CUTSCENE_QUIET: Duration = Duration::from_secs(1);
/// "Peer copy outside" lines per load (the first events that asked).
pub const OUTSIDE_LINES_PER_LOAD: u32 = 10;
/// Decision lines (and, apart, wait lines) per load and per session.
pub const LINES_PER_LOAD: u32 = 20;
pub const LINES_PER_SESSION: u32 = 100;

/// Another player's copy in this game's player set, as the hook saw it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopySeen {
    /// Loaded (entry status 2 or 4), not dead, HP above 0.
    pub alive: bool,
    /// The game's own place test for this copy; `None` when a read on the way was refused.
    pub inside: Option<bool>,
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

/// Whether the host's own world runs (pure), in this order: loaded (no load running, its player at entry status 4), and no
/// guest's join open (`joining` false). An unreadable input (`None`) is "not ready" for its own reason.
fn host_in_world(loaded: Option<bool>, joining: Option<bool>) -> Result<(), HostWait> {
    if loaded != Some(true) {
        return Err(HostWait::Loading);
    }
    if joining != Some(false) {
        return Err(HostWait::Joining);
    }
    Ok(())
}

/// [`host_in_world`], and no cutscene for [`CUTSCENE_QUIET`].
fn host_quiet(loaded: Option<bool>, joining: Option<bool>, cutscene_quiet_1s: Option<bool>) -> Result<(), HostWait> {
    host_in_world(loaded, joining)?;
    if cutscene_quiet_1s != Some(true) {
        return Err(HostWait::Cutscene);
    }
    Ok(())
}

/// Whether the host may have its boss started by a guest now (pure): its world runs and no scene does ([`host_quiet`]), then
/// alive, not held (no spectator hold, no death restart pending). An unreadable input (`None`) is "not ready" for its own
/// reason.
pub fn host_ready(loaded: Option<bool>, joining: Option<bool>, cutscene_quiet_1s: Option<bool>, alive: Option<bool>, held: Option<bool>) -> Result<(), HostWait> {
    host_quiet(loaded, joining, cutscene_quiet_1s)?;
    if alive != Some(true) {
        return Err(HostWait::Dead);
    }
    match held {
        Some(false) => Ok(()),
        Some(true) => Err(HostWait::Held),
        None => Err(HostWait::HoldUnknown),
    }
}

/// The host's own state as the cdylib read it (the inputs of [`host_ready`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostState {
    pub loaded: Option<bool>,
    pub joining: Option<bool>,
    pub cutscene_quiet: Option<bool>,
    pub alive: Option<bool>,
    pub held: Option<bool>,
}

impl HostState {
    /// Its world runs: enough for a gate or an ambush.
    pub fn in_world(self) -> Result<(), HostWait> {
        host_in_world(self.loaded, self.joining)
    }

    /// Its world runs and no scene plays: enough for a fight whose start moves nobody.
    pub fn quiet(self) -> Result<(), HostWait> {
        host_quiet(self.loaded, self.joining, self.cutscene_quiet)
    }

    /// Ready for a boss's intro.
    pub fn ready(self) -> Result<(), HostWait> {
        host_ready(self.loaded, self.joining, self.cutscene_quiet, self.alive, self.held)
    }
}

/// Whether a scene still comes after the wait a boss start stands at (pure): a cutscene instruction (bank 2002) behind
/// instruction `at`. The scripts only go forward: the first encounter's wait stands before its intro, the later encounters'
/// behind it (every boss start of the game's files read). A place or a list that cannot be read: it may.
pub fn scene_follows(ids: Option<&[(u32, u32)]>, at: Option<usize>) -> bool {
    let (Some(ids), Some(at)) = (ids, at) else { return true };
    ids.iter().skip(at + 1).any(|(bank, _)| *bank == 2002)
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

/// Whether what an event id's script is may be kept for the session (pure): event ids name the same script in every
/// load, except the map start-up scripts 0 and 50 (a different script in every block), which are kept for the load only.
pub fn kept_for_session(id: u32) -> bool {
    id != 0 && id != 50
}

/// Answers kept for the session at most (more: the session's map starts over).
pub const RECOGNISED_KEPT: usize = 4096;

/// The recogniser's memory (pure apart from itself): what an id's instruction list says is kept for the session
/// (ids are stable), a start-up script's or a list that could not be read only for the load (review 2026-12-07: one read
/// per id and load cost several OS memory questions on the first in-world frame of every load with a guest present).
#[derive(Clone, Debug)]
pub struct Recognised<T> {
    session: std::collections::HashMap<u32, T>,
    load: u32,
    this_load: std::collections::HashMap<u32, T>,
}

impl<T> Default for Recognised<T> {
    fn default() -> Self {
        Recognised { session: Default::default(), load: 0, this_load: Default::default() }
    }
}

impl<T: Copy> Recognised<T> {
    /// The kept answer for `id` in `load` (None: not asked yet).
    pub fn get(&mut self, id: u32, load: u32) -> Option<T> {
        if self.load != load {
            self.load = load;
            self.this_load.clear();
        }
        self.session.get(&id).or_else(|| self.this_load.get(&id)).copied()
    }

    /// Keep `answer` (None: the list could not be read, kept as `unread` for this load only).
    pub fn put(&mut self, id: u32, load: u32, answer: Option<T>, unread: T) {
        if self.load != load {
            self.load = load;
            self.this_load.clear();
        }
        match answer {
            Some(answer) if kept_for_session(id) => {
                if self.session.len() >= RECOGNISED_KEPT {
                    self.session.clear();
                }
                self.session.insert(id, answer);
            }
            other => {
                self.this_load.insert(id, other.unwrap_or(unread));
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
    /// The players that were inside while the start waited (Steam ids), until every copy is out of the region and the fight.
    walkers: Vec<u64>,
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
                e.walkers.clear();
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

    /// `player` (a Steam id) stood inside the start region of `event` while the start waited for the host.
    pub fn note_walker(&mut self, load: u32, event: u32, player: u64) {
        let e = self.entry(load, event);
        if e.waiting_since.is_some() && !e.walkers.contains(&player) {
            e.walkers.push(player);
        }
    }

    /// Whether `player` was inside while the start of `event` waited for the host. An answered start asks on while another
    /// condition of its group is still open (the fog's flag comes from the walker's game a second later).
    pub fn walked_in(&self, load: u32, event: u32, player: u64) -> bool {
        self.load == load && self.events.iter().any(|e| e.event == event && e.walkers.contains(&player))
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

/// One `EcTestDistance` condition (EMEVD 3[3]) between this game's player and something else.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DistanceRow {
    /// The other entity.
    pub other: u32,
    pub radius: f32,
}

/// The row of one distance test (pure): entity A (+0x2C), entity B (+0x30), the radius (+0x34). None: neither is entity
/// 10000, both are, or the radius is not a finite positive number.
pub fn distance_row(a: u32, b: u32, radius: f32) -> Option<DistanceRow> {
    if !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    let other = match (a == LOCAL_PLAYER, b == LOCAL_PLAYER) {
        (true, false) => b,
        (false, true) => a,
        _ => return None,
    };
    Some(DistanceRow { other, radius })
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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    // The instruction lists as dumped by door_watch in the 2026-12-08 logs (bank, index), for boss_intro's tests: 10002860
    // Margit, and 10002810 Godrick (two Inside(10000, 10002800) waits: the first encounter with the intro 2002[11], the
    // repeat).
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
    #[test]
    fn unreadable_copy_keeps_vanilla() {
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
        r.put(10002810, 1, Some(true), false);
        r.put(90005250, 1, Some(false), false);
        r.put(0, 1, Some(true), false);
        r.put(31032810, 1, None, false);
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

    /// The later encounters' waits stand behind the intro; the first one's before it.
    #[test]
    fn only_the_first_encounters_wait_has_a_scene_to_come() {
        let follows = |ids: &[(u32, u32)], at| scene_follows(Some(ids), Some(at));
        assert!(follows(&GODRICK_10002810, 32) && !follows(&GODRICK_10002810, 68));
        assert!(follows(&MARGIT_10002860, 21) && follows(&MARGIT_10002860, 25) && !follows(&MARGIT_10002860, 41));
        assert!(scene_follows(None, Some(68)) && scene_follows(Some(&GODRICK_10002810), None), "unreadable: the host has to be ready");
    }

    /// The guest crosses the strip while the host is busy: the wait remembers it until nobody of the fight is left.
    #[test]
    fn who_walked_in_during_the_wait_is_remembered() {
        let mut log = StartLog::default();
        let t0 = Instant::now();
        log.note_walker(1, 10002810, 7);
        assert!(!log.walked_in(1, 10002810, 7), "no wait: nothing to remember");
        log.step(1, 10002810, true, Ask::CopyInside(0), Err(HostWait::Cutscene), t0);
        log.note_walker(1, 10002810, 7);
        assert!(log.walked_in(1, 10002810, 7) && !log.walked_in(1, 10002810, 8) && !log.walked_in(1, 10002860, 7) && !log.walked_in(2, 10002810, 7));
        // Past the strip and still in the fight, the cdylib asks on with that copy; the first ready frame starts the boss.
        let out = log.step(1, 10002810, true, Ask::CopyInside(0), Ok(()), t0 + Duration::from_secs(20));
        assert!(out.write && out.start_line == Some(Some((Duration::from_secs(20), vec![HostWait::Cutscene]))));
        assert!(log.walked_in(1, 10002810, 7), "the group may still wait for the fog's flag");
        // It left the fight instead: the wait and the memory end.
        log.step(1, 7, true, Ask::CopyInside(0), Err(HostWait::Loading), t0);
        log.note_walker(1, 7, 7);
        assert!(log.step(1, 7, true, Ask::NoCopyInside, Ok(()), t0).wait_ended.is_some());
        assert!(!log.walked_in(1, 7, 7));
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
        // Margit's 3[3]: entity A 10000850, entity B 10000, 25.0 m.
        assert_eq!(distance_row(10000850, LOCAL_PLAYER, 25.0), Some(DistanceRow { other: 10000850, radius: 25.0 }));
        assert_eq!(distance_row(LOCAL_PLAYER, 10000850, 25.0), Some(DistanceRow { other: 10000850, radius: 25.0 }));
        assert_eq!(distance_row(10000850, 10000851, 25.0), None, "no 10000");
        assert_eq!(distance_row(LOCAL_PLAYER, LOCAL_PLAYER, 25.0), None);
        assert_eq!(distance_row(10000850, LOCAL_PLAYER, f32::NAN), None);
        assert_eq!(distance_row(10000850, LOCAL_PLAYER, 0.0), None);
    }

    #[test]
    fn the_copy_block_fields_in_order() {
        assert_eq!(copy_block_of(0x0A00_0000, 0x0B00_0000, 0x0C00_0000), Some(0x0A00_0000));
        assert_eq!(copy_block_of(u32::MAX, 0x0B00_0000, 0x0C00_0000), Some(0x0B00_0000));
        assert_eq!(copy_block_of(0, u32::MAX, 0x0C00_0000), Some(0x0C00_0000));
    }
}
