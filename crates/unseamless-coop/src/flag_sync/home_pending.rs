//! Co-op progress written into a guest's own world survives a quit (docs/plans/2026-12-08/11-co-op-progress-survives-
//! a-quit.md, PORT item 153, live switch `coop_write_saves`). The rules are `unseamless_core::home_flags`.
//!
//! [`home_write`] writes another world's changes into this character's own world at once, but the disk has them only
//! after the game's next save: build 24's guest quit 2.5 minutes after its last save and its next run had lost 10 of 18
//! such flags (the Scion's story flags among them, so it replayed the scripted loss alone). Two nets:
//! - a save: 2 s after the last co-op write (at most 10 s after the first), and at least 30 s after our last request,
//!   the game's own save request is made (`solo_feel::request_save`, no 60 s limit); static and live, the game saves
//!   the own world's flags from another's world too (research 1);
//! - a journal, `pending-home-flags.txt` beside the logs: every co-op write (flag, state, time, run, sequence, and the
//!   character: name, save slot, starting class, play time at the run's start), a "superseded" line the moment such a
//!   flag changes here by anything but our own re-apply, a "saved" line when a save that started after the writes has
//!   finished (research 2: the save entry, then `GameMan+0xB80` back to 0). The first own-world load of a later run, in
//!   the load before the map's scripts (research 3), writes again the standing lines of that very character whose flag
//!   does not read as written, compacts the file, and logs what it did. Lines it could not write (unreadable, or the
//!   write did not take) wait for a later load: a save mark of this run does not cover them (they are carried past it).
//!
//! Locks: none is held across a game call (the setter hook re-enters on the same thread). The setter hook only
//! `try_lock`s.

use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use unseamless_core::home_flags::{self, Line, Owner, PendingFlag};

use super::*;

/// The save slot index (`GameMan+0xAC0`; -1 with no character loaded; the save request itself checks it).
const SAVE_SLOT_OFFSET: usize = 0xac0;
/// The game's save slots.
const SAVE_SLOTS: std::ops::Range<i32> = 0..10;

/// One standing co-op write.
struct Entry {
    line: PendingFlag,
    /// Not in this run's memory (unreadable at the load, or its re-apply did not take): a save does not cover it.
    waiting: bool,
}

/// The standing co-op writes of the character this game has loaded (`owner.play_ms`: its play time at this run's
/// first load).
struct Standing {
    owner: Owner,
    flags: HashMap<u32, Entry>,
}
static STANDING: Mutex<Option<Standing>> = Mutex::new(None);
/// Some write stands (the setter hook's cheap test).
static ANY_STANDING: AtomicBool = AtomicBool::new(false);
/// The next sequence number (read from the file at its first use; `None` until then).
static NEXT_SEQ: Mutex<Option<u64>> = Mutex::new(None);
/// Our own re-apply is writing (the setter hook does not count it as a change).
static REAPPLYING: AtomicBool = AtomicBool::new(false);
static FILE_OK_LOGGED: AtomicBool = AtomicBool::new(false);
static FILE_BAD_LOGGED: AtomicBool = AtomicBool::new(false);
static REQUEST_MISSING_LOGGED: AtomicBool = AtomicBool::new(false);
static NO_FIRST_LOAD_LOGGED: AtomicBool = AtomicBool::new(false);
static NO_IDENTITY_LOGGED: AtomicBool = AtomicBool::new(false);
/// Characters (slot, class, name) whose first load was handled in this process.
static CHECKED: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static SUPERSEDE_LOGS: AtomicU32 = AtomicU32::new(0);
static SAVE_LOGS: AtomicU32 = AtomicU32::new(0);
const SUPERSEDE_LOG_MAX: u32 = 20;
const SAVE_LOG_MAX: u32 = 200;
/// A started save never seen writing is given up after this long (its lines stay).
const WATCH_START_MAX: Duration = Duration::from_secs(10);
/// A save still writing after this long is given up (its lines stay).
const WATCH_WRITE_MAX: Duration = Duration::from_secs(60);

/// The co-op writes since the last save request.
struct Armed {
    first: Instant,
    last: Instant,
    writes: u32,
}
static ARMED_SAVE: Mutex<Option<Armed>> = Mutex::new(None);
/// Our last save request (they stay `home_flags::SAVE_MIN_GAP` apart).
static LAST_REQUEST: Mutex<Option<Instant>> = Mutex::new(None);

/// A save that started with standing writes, until its write ends.
struct Watch {
    seq: u64,
    /// The character saved, with its play time when the save started.
    by: Owner,
    at: Instant,
    writing: bool,
    /// From the save entry to flag_sync's next tick (the frame the game built the slot in), milliseconds.
    entry_ms: Option<f32>,
}
static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

fn on() -> bool {
    crate::solo_rules::live_coop_write_saves()
}

fn file() -> Option<std::path::PathBuf> {
    Some(crate::logger::active_log_dir()?.parent()?.join(home_flags::FILE_NAME))
}

/// The loaded character's play time (milliseconds).
pub(super) fn play_now() -> Option<u32> {
    crate::sdk::with_instance::<GameDataMan, _>(|g| g.play_time)
}

/// The loaded character as the journal knows it (its play time now), or `None` while its name or save slot cannot be
/// read.
fn identity() -> Option<Owner> {
    let name = proof_name(&own_name());
    if name == "Your partner" {
        return None;
    }
    let (class, play_ms) = crate::sdk::with_instance::<GameDataMan, _>(|g| (g.main_player_game_data.archetype, g.play_time))?;
    let game_man = peek::<usize>(BASE.load(Ordering::Relaxed) + GAME_MAN_OFFSET);
    if game_man < 0x10000 {
        return None;
    }
    let slot = peek::<i32>(game_man + SAVE_SLOT_OFFSET);
    SAVE_SLOTS.contains(&slot).then_some(Owner { name, slot, class, play_ms })
}

/// The file's outcome, logged once a session each way.
fn file_outcome(result: Result<(), String>) {
    match result {
        Ok(()) => {
            if !FILE_OK_LOGGED.swap(true, Ordering::Relaxed) {
                log::info!("flag_sync: pending home flags file written");
            }
        }
        Err(why) => {
            if !FILE_BAD_LOGGED.swap(true, Ordering::Relaxed) {
                log::warn!("flag_sync: pending home flags file unreadable ({why}); co-op writes rely on the save alone");
            }
        }
    }
}

/// The journal (an absent file is an empty one).
fn read_journal() -> Result<Vec<Line>, String> {
    let path = file().ok_or_else(|| "no log folder".to_string())?;
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(home_flags::parse(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.to_string()),
    }
}

/// Lines appended in one write.
fn append(lines: &[Line]) -> bool {
    use std::io::Write;
    let result = file().ok_or_else(|| "no log folder".to_string()).and_then(|path| {
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|e| e.to_string())?;
        f.write_all(home_flags::text(lines).as_bytes()).map_err(|e| e.to_string())
    });
    let ok = result.is_ok();
    file_outcome(result);
    ok
}

/// The whole file replaced (a temporary file renamed over it, so a crash leaves the old or the new one).
fn rewrite(journal: &[Line]) -> bool {
    let result = file().ok_or_else(|| "no log folder".to_string()).and_then(|path| {
        let tmp = path.with_extension("txt.tmp");
        std::fs::write(&tmp, home_flags::text(journal)).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
    });
    let ok = result.is_ok();
    file_outcome(result);
    ok
}

/// A new sequence number, or `None` when the file cannot be read to find where it stands.
fn take_seq() -> Option<u64> {
    let mut next = NEXT_SEQ.lock().ok()?;
    if next.is_none() {
        match read_journal() {
            Ok(journal) => *next = Some(home_flags::next_seq(&journal)),
            Err(why) => {
                file_outcome(Err(why));
                return None;
            }
        }
    }
    let seq = next.as_mut()?;
    let now = *seq;
    *seq += 1;
    Some(now)
}

/// The last sequence number handed out (0 when none).
fn last_seq() -> u64 {
    NEXT_SEQ.lock().ok().and_then(|n| *n).map_or(0, |n| n.saturating_sub(1))
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// `line` stands for `owner` (this run's character; a new character replaces the set).
fn stand(owner: &Owner, line: PendingFlag, waiting: bool) {
    if let Ok(mut s) = STANDING.lock() {
        let s = s.get_or_insert_with(|| Standing { owner: owner.clone(), flags: HashMap::new() });
        if !s.owner.same_slot(owner) {
            *s = Standing { owner: owner.clone(), flags: HashMap::new() };
        }
        s.flags.insert(line.flag, Entry { line, waiting });
        ANY_STANDING.store(true, Ordering::Relaxed);
    }
}

fn arm_save() {
    if let Ok(mut a) = ARMED_SAVE.lock() {
        let now = Instant::now();
        let a = a.get_or_insert(Armed { first: now, last: now, writes: 0 });
        a.last = now;
        a.writes += 1;
    }
}

/// [`home_write`] wrote `id` into this character's own world and it read back (temp map flags left out: a load clears
/// those). On the game thread (or the setter hook's thread, as `home_write` itself).
pub(super) fn note_write(id: u32, state: bool) {
    if !on() {
        return;
    }
    // The save is asked for whatever the file does.
    arm_save();
    let Some(now) = identity() else {
        if !NO_IDENTITY_LOGGED.swap(true, Ordering::Relaxed) {
            log::info!("flag_sync: a co-op write was not put in the pending home flags file (the character's name or save slot is not readable); the save request still covers it");
        }
        return;
    };
    // The play time at this run's first load of the character; without one (no first load seen), the play time now:
    // a later load of an older save then keeps the line waiting rather than risk another character.
    let owner = STANDING.lock().ok().and_then(|s| s.as_ref().filter(|s| s.owner.same_slot(&now)).map(|s| s.owner.clone()));
    let owner = owner.unwrap_or_else(|| {
        if !NO_FIRST_LOAD_LOGGED.swap(true, Ordering::Relaxed) {
            log::info!("flag_sync: a co-op write of a character with no first load seen in this run: its pending line carries the play time now");
        }
        now
    });
    let Some(seq) = take_seq() else {
        return;
    };
    let line = PendingFlag { flag: id, on: state, at_ms: now_ms(), run: proof_run(), seq, owner: owner.clone() };
    if append(&[Line::Write(line.clone())]) {
        stand(&owner, line, false);
    }
}

/// The setter hook, after any write of the game's own setter (any thread; nothing but `try_lock`): a standing flag that
/// now reads as the other state in this character's own world (world type 0: every setter write lands there) was
/// changed by something else than our re-apply, so the player's newer state wins. In another's world the own world
/// changes only through [`home_write`] (a newer line of its own).
pub(super) fn setter_change(id: u32, applying: bool, caller: usize) {
    if !ANY_STANDING.load(Ordering::Relaxed) || REAPPLYING.load(Ordering::Relaxed) || HOME_WRITING.load(Ordering::Relaxed) {
        return;
    }
    if world_type() != 0 || !on() {
        return;
    }
    let found = STANDING.try_lock().ok().and_then(|s| s.as_ref().and_then(|s| s.flags.get(&id).map(|e| (e.line.on, s.owner.clone()))));
    let Some((want, owner)) = found else {
        return;
    };
    let now = flag_value(id);
    if now != Some(!want) {
        return;
    }
    if let Ok(mut s) = STANDING.try_lock()
        && let Some(s) = s.as_mut()
    {
        s.flags.remove(&id);
        if s.flags.is_empty() {
            ANY_STANDING.store(false, Ordering::Relaxed);
        }
    }
    // Written at once: a crash may follow.
    if let Some(seq) = take_seq() {
        let by = Owner { play_ms: play_now().unwrap_or(owner.play_ms), ..owner };
        append(&[Line::Superseded { flag: id, seq, by }]);
    }
    if capped(&SUPERSEDE_LOGS, SUPERSEDE_LOG_MAX) {
        let who = if applying { "this mod's own write".to_string() } else { format!("this game, caller rva {caller:#x}") };
        log::info!("flag_sync: pending flag {id} superseded ({} by {who})", on_off(!want));
    }
}

/// solo_feel's hook on the save entry (`0x14067CC40`, game thread, before it runs): the slot it writes holds every
/// co-op write so far. A save entered while another is still writing (`GameMan+0xB80` not 0) is refused by the game
/// itself and is not watched; with only waiting lines standing (none in memory) there is nothing to confirm.
pub(crate) fn save_started() {
    if !on() || !ANY_STANDING.load(Ordering::Relaxed) || crate::solo_feel::save_state() != Some(0) {
        return;
    }
    let owner = STANDING
        .try_lock()
        .ok()
        .and_then(|s| s.as_ref().filter(|s| s.flags.values().any(|e| !e.waiting)).map(|s| s.owner.clone()));
    let Some(owner) = owner else {
        return;
    };
    let by = Owner { play_ms: play_now().unwrap_or(owner.play_ms), ..owner };
    if let Ok(mut w) = WATCH.try_lock() {
        *w = Some(Watch { seq: last_seq(), by, at: Instant::now(), writing: false, entry_ms: None });
    }
}

/// Every frame (flag_sync's tick, game thread): the debounced save request and the watch of a started save.
pub(super) fn tick() {
    if !on() {
        if let Ok(mut a) = ARMED_SAVE.lock() {
            *a = None;
        }
        if let Ok(mut w) = WATCH.lock() {
            *w = None;
        }
        return;
    }
    request_tick();
    watch_tick();
}

fn request_tick() {
    let since_request = LAST_REQUEST.lock().ok().and_then(|r| r.map(|at| at.elapsed()));
    let due = {
        let Ok(mut a) = ARMED_SAVE.lock() else { return };
        let ready = a.as_ref().is_some_and(|x| home_flags::save_due(x.first.elapsed(), x.last.elapsed(), since_request));
        if ready { a.take() } else { None }
    };
    let Some(armed) = due else { return };
    match crate::solo_feel::request_save() {
        Some((answer, before, after)) => {
            if let Ok(mut r) = LAST_REQUEST.lock() {
                *r = Some(Instant::now());
            }
            if capped(&SAVE_LOGS, SAVE_LOG_MAX) {
                log::info!(
                    "flag_sync: co-op writes saved ({} flags since {:.1} s; answer {}, request byte {before} -> {after})",
                    armed.writes,
                    armed.first.elapsed().as_secs_f32(),
                    answer as u8
                );
            }
        }
        None => {
            if !REQUEST_MISSING_LOGGED.swap(true, Ordering::Relaxed) {
                log::warn!(
                    "flag_sync: co-op writes: the game's save request was not found; the pending home flags file brings them back at the next load"
                );
            }
        }
    }
}

fn watch_tick() {
    let Some(state) = crate::solo_feel::save_state() else { return };
    let done = {
        let Ok(mut w) = WATCH.lock() else { return };
        let Some(watch) = w.as_mut() else { return };
        if watch.entry_ms.is_none() {
            watch.entry_ms = Some(watch.at.elapsed().as_secs_f32() * 1000.0);
        }
        if state != 0 {
            watch.writing = true;
            if watch.at.elapsed() < WATCH_WRITE_MAX {
                return;
            }
            if capped(&SAVE_LOGS, SAVE_LOG_MAX) {
                log::info!("flag_sync: a save is still writing after {} s - pending home flags kept", WATCH_WRITE_MAX.as_secs());
            }
            *w = None;
            return;
        }
        if !watch.writing {
            if watch.at.elapsed() >= WATCH_START_MAX {
                if capped(&SAVE_LOGS, SAVE_LOG_MAX) {
                    log::info!("flag_sync: a save started but was never seen writing - pending home flags kept");
                }
                *w = None;
            }
            return;
        }
        w.take()
    };
    let Some(watch) = done else { return };
    // Written ones up to the mark are on disk; waiting ones (not in memory) are carried past it.
    let (removed, waiting) = {
        let Ok(mut s) = STANDING.lock() else { return };
        let Some(s) = s.as_mut().filter(|s| s.owner.same_slot(&watch.by)) else { return };
        let before = s.flags.len();
        s.flags.retain(|_, e| e.waiting || e.line.seq > watch.seq);
        if s.flags.is_empty() {
            ANY_STANDING.store(false, Ordering::Relaxed);
        }
        let waiting: Vec<PendingFlag> = s.flags.values().filter(|e| e.waiting && e.line.seq <= watch.seq).map(|e| e.line.clone()).collect();
        (before - s.flags.len(), waiting)
    };
    let mut lines: Vec<Line> = Vec::new();
    let mut moved: Vec<(u32, u64, u64)> = Vec::new();
    for p in &waiting {
        if let Some(seq) = take_seq() {
            moved.push((p.flag, p.seq, seq));
            lines.push(Line::Write(home_flags::carried(p, seq)));
        }
    }
    // The mark carries the last sequence handed out when the save started: it covers every write up to it. The carried
    // lines go first in the same write (a torn tail loses the mark, never a carried line).
    lines.push(Line::Saved { seq: watch.seq, by: watch.by });
    if append(&lines)
        && let Ok(mut s) = STANDING.lock()
        && let Some(s) = s.as_mut()
    {
        for (flag, old, new) in moved {
            if let Some(e) = s.flags.get_mut(&flag).filter(|e| e.waiting && e.line.seq == old) {
                e.line.seq = new;
            }
        }
    }
    if capped(&SAVE_LOGS, SAVE_LOG_MAX) {
        let entry = watch.entry_ms.map_or_else(|| "?".to_string(), |ms| format!("{ms:.0}"));
        log::info!(
            "flag_sync: save finished - pending home flags saved up to sequence {} ({removed} flags on disk, {} still waiting for a later load; save entry to the next tick {entry} ms)",
            watch.seq,
            waiting.len()
        );
    }
}

/// The first own-world load of a run, per character (world type 0, the load's group rebuild before the map's scripts,
/// or the first frame at home as the fallback; `when` says which): the standing lines of this very character (name,
/// save slot, starting class, and at least the play time their run began with) whose flag does not read as written are
/// written again with the plain setter (5th argument 0: nothing queued to send), the file is compacted, and one line
/// says what was done. Lines of another character with the same name are neither written nor dropped.
pub(super) fn first_load(when: &str) {
    if !on() || world_type() != 0 {
        return;
    }
    let Some(loaded) = identity() else {
        // Not readable yet: the first frame at home tries again.
        return;
    };
    let key = format!("{}|{}|{}", loaded.slot, loaded.class, loaded.name);
    let first = CHECKED.lock().ok().is_some_and(|mut c| c.get_or_insert_with(HashSet::new).insert(key));
    if !first {
        return;
    }
    let journal = match read_journal() {
        Ok(j) => j,
        Err(why) => {
            file_outcome(Err(why));
            return;
        }
    };
    if let Ok(mut next) = NEXT_SEQ.lock() {
        let from_file = home_flags::next_seq(&journal);
        *next = Some(next.map_or(from_file, |n| n.max(from_file)));
    }
    // A new character this process: its own standing set, with its play time at this load.
    if let Ok(mut s) = STANDING.lock() {
        *s = Some(Standing { owner: loaded.clone(), flags: HashMap::new() });
        ANY_STANDING.store(false, Ordering::Relaxed);
    }
    if journal.is_empty() {
        return;
    }
    let plan = home_flags::plan(&journal, &loaded, &flag_value);
    let mut applied: Vec<u32> = Vec::new();
    let mut not_taken: Vec<u32> = Vec::new();
    for p in &plan.reapply {
        REAPPLYING.store(true, Ordering::Relaxed);
        set_flag_quiet(p.flag, p.on);
        REAPPLYING.store(false, Ordering::Relaxed);
        if flag_value(p.flag) == Some(p.on) {
            applied.push(p.flag);
        } else {
            not_taken.push(p.flag);
        }
    }
    if plan.total > 0 || plan.foreign > 0 {
        let list = |ids: &[u32]| format!("{:?}", &ids[..ids.len().min(32)]);
        let unread = if plan.unread.is_empty() && not_taken.is_empty() {
            String::new()
        } else {
            let waits: Vec<u32> = plan.unread.iter().map(|p| p.flag).chain(not_taken.iter().copied()).collect();
            format!(", {} kept for a later load ({})", waits.len(), list(&waits))
        };
        let foreign = if plan.foreign == 0 {
            String::new()
        } else {
            format!(", {} lines of another character with this name left alone", plan.foreign)
        };
        log::info!(
            "flag_sync: first load of a new run ({when}; slot {}, class {}, played {:.2} h) - {} of {} co-op flags re-applied ({}), {} already written, {} saved, {} superseded by later progress ({}){unread}{foreign}",
            loaded.slot,
            loaded.class,
            f64::from(loaded.play_ms) / 3_600_000.0,
            applied.len(),
            plan.total,
            list(&applied),
            plan.written.len(),
            plan.saved.len(),
            plan.superseded.len(),
            list(&plan.superseded)
        );
    }
    // The file without what is settled: other characters' standing lines as they are; this one's re-applied and
    // waiting lines (the save has the written ones).
    let keep = plan.keep();
    let mut compacted: Vec<Line> =
        home_flags::compact(&journal).into_iter().filter(|l| !home_flags::is_same_character(l.owner(), &loaded)).collect();
    compacted.extend(keep.iter().cloned().map(Line::Write));
    compacted.sort_by_key(Line::seq);
    rewrite(&compacted);
    if keep.is_empty() {
        return;
    }
    for p in keep {
        // Unread or not taken: not in memory, so no save of this run covers it.
        let waiting = !applied.contains(&p.flag);
        stand(&loaded, p, waiting);
    }
    // The re-applied flags reach the disk with the next save, asked for as after any co-op write.
    if !applied.is_empty() {
        arm_save();
    }
}
