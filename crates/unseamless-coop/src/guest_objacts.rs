//! Fork (2026-12-05, build 21): the game's own "Open" prompt for the guest at doors, levers, lifts and the other
//! interactables the game hides "in another player's world" (docs/plans/2026-12-05b/02-guest-door-prompts.md).
//!
//! Owner, build 20: "The guest didn't get the prompt to open doors." Live: at the join the game's own common event 710
//! sets event flag 201 ("in another player's world") on the guest and nothing turns it off. Static (2.7.2.0, the
//! installed regulation read in memory only): 39 ActionButtonParam rows (the doors 7200/7201/7202 among them) carry
//! 201 as their invalid flag (row+0x38), and the prompt gate `0x140A64680` asks EventFlagMan for that flag after the
//! global disables and returns "no prompt" while it is on, before the prompt is registered (`0x140A65870`) or a press
//! answered (`0x140A65460`). So this is the base game's "only the world owner opens doors" rule, made through a data
//! flag.
//!
//! What this does, on the guest's game only and in memory only: every ActionButtonParam row whose invalid flag is 201
//! gets invalid flag 0 (the gate reads -1 as 0, so 0 is the game's own "no flag") while this game is a session's
//! Client in the host's world. The rows are chosen by value, not by id, and their ids are logged. Each goes back to
//! the game's value when the session ends, the role changes or the switch goes off. The flags 200/201/202 and event
//! 710 stay as they are (their other readers are not known); rows gated by 202 are left alone and logged once (202
//! never comes on today; if it did it would block the host too). The game's files are never touched.
//!
//! Live switch `guest_objacts` (off: no row is changed; rows changed before are put back).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{ActionButtonParam, CSSessionManager, LobbyState, SoloParam, SoloParamRepository};

use crate::door_watch::take_line;

/// Event flag "in another player's world" (common event 710 sets it on a guest at the join).
pub(crate) const OTHER_WORLD_FLAG: u32 = 201;
/// Event flag of the multiplay state (event 711); never on today (solo_rules answers its test as solo).
pub(crate) const MULTIPLAY_STATE_FLAG: u32 = 202;
/// Where the game's prompt gate reads a row's invalid flag (`0x140A64680`: `mov eax, [row+0x38]`).
const INVALID_FLAG_AT: usize = 0x38;
/// The row the layout check reads (the Chapel of Anticipation's exit door); the first row when it is missing.
const LAYOUT_ROW: u32 = 7200;
/// The decision runs every this many frames (about twice a second): a lobby read, a world-type byte and, while rows
/// are open, one row lookup per kept row.
const EVERY_FRAMES: u32 = 30;
/// An unreadable ActionButtonParam is tried again at most this often, for at most [`RETRY_FOR`] per load (the window
/// starts again in each new load: [`unreadable_after`]).
const RETRY_EVERY: Duration = Duration::from_secs(5);
const RETRY_FOR: Duration = Duration::from_secs(60);
/// "changed by someone else" lines per session.
const OTHERS_LOG_MAX: u32 = 20;

/// The rows changed and the game's values they had: (row id, old invalid flag). Memory only.
static KEPT: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());
static RUN: Mutex<Run> = Mutex::new(Run::new());
static TICKS: AtomicU32 = AtomicU32::new(0);
static OTHERS_LOGS: AtomicU32 = AtomicU32::new(0);
static GATED_SAID: AtomicBool = AtomicBool::new(false);
static UNREADABLE_SAID: AtomicBool = AtomicBool::new(false);
/// The row layout check: 0 not done, 1 the library reads row+0x38, 2 it does not (nothing is ever changed).
static LAYOUT: AtomicU8 = AtomicU8::new(LAYOUT_UNKNOWN);
const LAYOUT_UNKNOWN: u8 = 0;
const LAYOUT_SAME: u8 = 1;
const LAYOUT_DIFFERENT: u8 = 2;

/// What the decision keeps between its runs.
struct Run {
    /// The load (`world_load::seq`) the rows were last opened in; None: not opened in this role.
    stamped_load: Option<u32>,
    /// An unreadable param: in which load, since when (in that load), and the last try.
    unreadable: Option<Unreadable>,
}

/// An unreadable ActionButtonParam: the load it was seen in, the first failure in that load and the last try.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Unreadable {
    load: u32,
    since: Instant,
    last: Instant,
}

/// Whether an unreadable param may be tried now (pure): at once in a new load, else [`RETRY_EVERY`] after the last try.
fn retry_due(prev: Option<Unreadable>, load: u32, now: Instant) -> bool {
    match prev {
        Some(u) if u.load == load => now.saturating_duration_since(u.last) >= RETRY_EVERY,
        _ => true,
    }
}

/// A failed try (pure): the record kept, and whether this load's [`RETRY_FOR`] has run out. The window runs from the
/// first failure in this load; a failure carried over from an earlier load does not shorten it.
fn unreadable_after(prev: Option<Unreadable>, load: u32, now: Instant) -> (Unreadable, bool) {
    let since = match prev {
        Some(u) if u.load == load => u.since,
        _ => now,
    };
    (Unreadable { load, since, last: now }, now.saturating_duration_since(since) >= RETRY_FOR)
}

impl Run {
    const fn new() -> Self {
        Self { stamped_load: None, unreadable: None }
    }
}

/// The session as this module sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lobby {
    /// No session (or one being made, joined or left).
    Out,
    Host,
    Client,
}

/// Why rows are opened or put back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Why {
    Joined,
    NewLoad,
    Reapplied,
    LeftSession,
    RoleHost,
    GuestHome,
    SwitchOff,
}

impl Why {
    fn text(self) -> &'static str {
        match self {
            Why::Joined => "this guest is in the host's world",
            Why::NewLoad => "a new load",
            Why::Reapplied => "the regulation was applied again",
            Why::LeftSession => "left the session",
            Why::RoleHost => "role host",
            Why::GuestHome => "role guest back in its own world",
            Why::SwitchOff => "switch off",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Wait,
    Stamp(Why),
    Restore(Why),
}

/// The inputs of one decision.
#[derive(Clone, Copy, Debug)]
struct Facts {
    switch_on: bool,
    lobby: Lobby,
    /// This game's world type is not its own (GameMan+0xBCA != 0).
    in_world: bool,
    /// A player is loaded (not a load, not the title).
    in_gameplay: bool,
    /// Rows are open (kept).
    kept: bool,
    stamped_load: Option<u32>,
    load: u32,
    /// A kept row reads its old value again (a regulation re-apply put the file's values back).
    reapplied: bool,
}

/// Whether an invalid flag is the "in another player's world" flag (pure).
pub(crate) fn other_world_flag(f: u32) -> bool {
    f == OTHER_WORLD_FLAG
}

/// The (id, old flag) of every row to open: those gated by flag 201, and only on a Client (pure).
fn rows_to_open(rows: &[(u32, u32)], client: bool) -> Vec<(u32, u32)> {
    if !client {
        return Vec::new();
    }
    rows.iter().copied().filter(|&(_, f)| other_world_flag(f)).collect()
}

/// The ids of the rows whose invalid flag is `flag` (pure).
fn rows_with_flag(rows: &[(u32, u32)], flag: u32) -> Vec<u32> {
    rows.iter().filter(|&&(_, f)| f == flag).map(|&(id, _)| id).collect()
}

/// What a restore does with each kept row (pure result of [`rows_to_restore`]).
#[derive(Debug, Default, PartialEq, Eq)]
struct Restore {
    /// Rows still at 0: (id, the game's value) to write back.
    back: Vec<(u32, u32)>,
    /// Rows that read anything else: changed by someone else, left as they are.
    others: Vec<u32>,
    /// Rows that read the game's value again (a regulation re-apply put it back): nothing to write.
    already: Vec<u32>,
    /// Rows no longer found in the param: nothing to write.
    gone: Vec<u32>,
}

/// What goes back (pure): kept rows that still read 0 get their old value back; a row that reads its old value again
/// is already back (a regulation re-apply) and needs nothing; a row that reads anything else was changed by someone
/// else and is listed, not written; a row no longer found has nothing to write. Every kept row lands in one list, so
/// the restore line can account for all of them.
fn rows_to_restore(kept: &[(u32, u32)], now: &[(u32, u32)]) -> Restore {
    let mut r = Restore::default();
    for &(id, old) in kept {
        match now.iter().find(|n| n.0 == id).map(|n| n.1) {
            Some(0) => r.back.push((id, old)),
            Some(v) if v == old => r.already.push(id),
            Some(_) => r.others.push(id),
            None => r.gone.push(id),
        }
    }
    r
}

/// The restore line (pure): the rows written back and why, then the kept rows that needed no write, by kind.
fn restore_text(r: &Restore, why: Why) -> String {
    let mut s = format!("guest_objacts: {} rows back to the game's flags ({})", r.back.len(), why.text());
    if !r.already.is_empty() {
        s.push_str(&format!("; {} already read the game's value (ids {})", r.already.len(), ids_text(&r.already)));
    }
    if !r.others.is_empty() {
        s.push_str(&format!("; {} changed by someone else (ids {})", r.others.len(), ids_text(&r.others)));
    }
    if !r.gone.is_empty() {
        s.push_str(&format!("; {} no longer found (ids {})", r.gone.len(), ids_text(&r.gone)));
    }
    s
}

/// Whether a kept row reads its old (non-zero) value again: the regulation was applied again (pure).
fn reapplied(kept: &[(u32, u32)], now: &[(u32, u32)]) -> bool {
    kept.iter().any(|&(id, old)| old != 0 && now.iter().any(|&(nid, v)| nid == id && v == old))
}

/// Add newly opened rows to the kept list; a row already kept keeps the old value it had first (pure).
fn merge_kept(kept: &mut Vec<(u32, u32)>, opened: &[(u32, u32)]) {
    for &(id, old) in opened {
        if !kept.iter().any(|k| k.0 == id) {
            kept.push((id, old));
        }
    }
}

/// Whether the library reads the invalid flag where the game's gate does (pure): the raw u32 at row+0x38 and the
/// accessor agree, and the row is long enough to hold it.
fn layout_same(raw: u32, lib: u32, row_size: usize) -> bool {
    row_size >= INVALID_FLAG_AT + 4 && raw == lib
}

/// What to do now (pure). Off or out of the guest role: put kept rows back. A Client in the host's world, in gameplay:
/// open the rows once per load and again after a regulation re-apply. A Client in a load waits (the world type can
/// read anything there).
fn decide(f: &Facts) -> Act {
    let back = |why| if f.kept { Act::Restore(why) } else { Act::Wait };
    if !f.switch_on {
        return back(Why::SwitchOff);
    }
    match f.lobby {
        Lobby::Out => back(Why::LeftSession),
        Lobby::Host => back(Why::RoleHost),
        Lobby::Client if !f.in_gameplay => Act::Wait,
        Lobby::Client if !f.in_world => back(Why::GuestHome),
        Lobby::Client => match f.stamped_load {
            None => Act::Stamp(Why::Joined),
            Some(l) if l != f.load => Act::Stamp(Why::NewLoad),
            Some(_) if f.reapplied => Act::Stamp(Why::Reapplied),
            Some(_) => Act::Wait,
        },
    }
}

/// The ids in a line (pure).
fn ids_text(ids: &[u32]) -> String {
    ids.iter().map(u32::to_string).collect::<Vec<_>>().join(", ")
}

/// `true` when ActionButtonParam's holder is wired: the guard before any repository access (the SDK panics before
/// the params are loaded; features/scaling.rs `param_loaded`).
fn param_loaded(repo: &SoloParamRepository) -> bool {
    repo.solo_param_holders.get(ActionButtonParam::INDEX as usize).and_then(|h| h.get_res_cap(0)).is_some()
}

/// The current invalid flag of an ActionButtonParam row, if the param is loaded and the row exists (objact_watch's
/// finder line).
pub(crate) fn row_invalid_flag(id: u32) -> Option<u32> {
    catch_unwind(AssertUnwindSafe(|| {
        crate::sdk::with_instance::<SoloParamRepository, _>(|repo| {
            if !param_loaded(repo) {
                return None;
            }
            repo.get::<ActionButtonParam>(id).map(|r| r.invalid_flag())
        })
        .flatten()
    }))
    .ok()
    .flatten()
}

/// The game's own invalid flag of a row this module opened, if it did (objact_watch's finder line).
pub(crate) fn opened_from(id: u32) -> Option<u32> {
    KEPT.try_lock().ok()?.iter().find(|k| k.0 == id).map(|k| k.1)
}

fn lobby() -> Lobby {
    match crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state) {
        Some(LobbyState::Host) => Lobby::Host,
        Some(LobbyState::Client) => Lobby::Client,
        _ => Lobby::Out,
    }
}

/// The current invalid flags of the given rows (rows not found are left out); None while the param is not loaded.
fn current_flags(ids: &[u32]) -> Option<Vec<(u32, u32)>> {
    crate::sdk::with_instance::<SoloParamRepository, _>(|repo| {
        if !param_loaded(repo) {
            return None;
        }
        Some(ids.iter().filter_map(|&id| repo.get::<ActionButtonParam>(id).map(|r| (id, r.invalid_flag()))).collect())
    })
    .flatten()
}

/// Per frame on the game thread (the session-actions feature, next to the session items). Runs with the switch off
/// too, so rows opened before are put back.
pub fn tick() {
    if !TICKS.fetch_add(1, Ordering::Relaxed).is_multiple_of(EVERY_FRAMES) {
        return;
    }
    let switch_on = crate::solo_rules::live_guest_objacts();
    let kept_any = KEPT.try_lock().map(|k| !k.is_empty()).unwrap_or(true);
    // Off and nothing open: nothing to read.
    if !switch_on && !kept_any {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| step(switch_on, kept_any)));
}

fn step(switch_on: bool, kept_any: bool) {
    let lobby = lobby();
    let client = lobby == Lobby::Client;
    let in_world = client && crate::flag_sync::this_world_type() != 0;
    let in_gameplay = crate::playstate::in_gameplay();
    let load = crate::world_load::seq();
    let Ok(mut run) = RUN.try_lock() else { return };
    // The re-apply check reads the rows only where its answer is used (a Client in the host's world, in gameplay).
    let reapplied_now = if switch_on && client && in_world && in_gameplay && kept_any && run.stamped_load == Some(load) {
        let kept = KEPT.try_lock().map(|k| k.clone()).unwrap_or_default();
        let ids: Vec<u32> = kept.iter().map(|k| k.0).collect();
        current_flags(&ids).is_some_and(|now| reapplied(&kept, &now))
    } else {
        false
    };
    let facts = Facts {
        switch_on,
        lobby,
        in_world,
        in_gameplay,
        kept: kept_any,
        stamped_load: run.stamped_load,
        load,
        reapplied: reapplied_now,
    };
    match decide(&facts) {
        Act::Wait => {}
        Act::Restore(why) => {
            if restore(why) {
                run.stamped_load = None;
                run.unreadable = None;
            }
        }
        Act::Stamp(why) => {
            let now = Instant::now();
            if !retry_due(run.unreadable, load, now) {
                return;
            }
            match stamp(why) {
                Stamped::Done | Stamped::LayoutDifferent => {
                    run.stamped_load = Some(load);
                    run.unreadable = None;
                }
                Stamped::Unreadable => {
                    let (record, ran_out) = unreadable_after(run.unreadable, load, now);
                    run.unreadable = Some(record);
                    if ran_out {
                        if !UNREADABLE_SAID.swap(true, Ordering::Relaxed) {
                            log::warn!("guest_objacts: ActionButtonParam not readable; nothing changed");
                        }
                        // Given up for this load; the next load tries again.
                        run.stamped_load = Some(load);
                        run.unreadable = None;
                    }
                }
            }
        }
    }
}

enum Stamped {
    Done,
    Unreadable,
    LayoutDifferent,
}

/// The row layout check, once: the raw u32 at row+0x38 (the game's read) against the library's accessor.
fn layout_checked(repo: &SoloParamRepository) -> bool {
    match LAYOUT.load(Ordering::Relaxed) {
        LAYOUT_SAME => return true,
        LAYOUT_DIFFERENT => return false,
        _ => {}
    }
    let row = repo.get::<ActionButtonParam>(LAYOUT_ROW).or_else(|| repo.rows::<ActionButtonParam>().next().map(|(_, r)| r));
    let Some(row) = row else { return false };
    let size = std::mem::size_of_val(row);
    let lib = row.invalid_flag();
    let raw = if size >= INVALID_FLAG_AT + 4 {
        // SAFETY: a live param row of `size` bytes (checked above to hold the four bytes at +0x38), read unaligned.
        unsafe { ((row as *const _ as *const u8).add(INVALID_FLAG_AT) as *const u32).read_unaligned() }
    } else {
        u32::MAX
    };
    let same = layout_same(raw, lib, size);
    LAYOUT.store(if same { LAYOUT_SAME } else { LAYOUT_DIFFERENT }, Ordering::Relaxed);
    log::info!(
        "guest_objacts: ActionButtonParam invalid flag at row+0x38 reads {raw}, the library reads {lib} — {}",
        if same { "same" } else { "different: nothing will be changed" }
    );
    same
}

/// Open every row gated by flag 201 (a Client in the host's world).
fn stamp(why: Why) -> Stamped {
    let done = crate::sdk::with_instance_mut::<SoloParamRepository, _>(|repo| {
        if !param_loaded(repo) {
            return Stamped::Unreadable;
        }
        if !layout_checked(repo) {
            return Stamped::LayoutDifferent;
        }
        let rows: Vec<(u32, u32)> = repo.rows::<ActionButtonParam>().map(|(id, r)| (id, r.invalid_flag())).collect();
        if !GATED_SAID.swap(true, Ordering::Relaxed) {
            let gated = rows_with_flag(&rows, MULTIPLAY_STATE_FLAG);
            log::info!("guest_objacts: rows gated by flag {MULTIPLAY_STATE_FLAG} left alone: ids {}", ids_text(&gated));
        }
        let open = rows_to_open(&rows, true);
        let mut opened = Vec::new();
        for &(id, old) in &open {
            if let Some(row) = repo.get_mut::<ActionButtonParam>(id) {
                row.set_invalid_flag(0);
                opened.push((id, old));
            }
        }
        if let Ok(mut kept) = KEPT.lock() {
            merge_kept(&mut kept, &opened);
        }
        // A new load that finds every row still open is quiet; the first opening in a role always says its count.
        if !opened.is_empty() || why == Why::Joined {
            let ids: Vec<u32> = opened.iter().map(|o| o.0).collect();
            log::info!(
                "guest_objacts: {} action-button rows open to this guest (flag {OTHER_WORLD_FLAG} \"in another player's world\": ids {}) — {}",
                opened.len(),
                ids_text(&ids),
                why.text()
            );
        }
        Stamped::Done
    });
    done.unwrap_or(Stamped::Unreadable)
}

/// Put every kept row back; true when done (the kept list is then empty). Guarded by the loaded-param check alone, not
/// by `in_gameplay`: a session left for the title screen puts the rows back at once. The SDK's accessor panics only on
/// an unwired holder (features/scaling.rs `param_loaded`), which this guard refuses; the regulation stays wired after
/// the boot load, at the title screen too.
fn restore(why: Why) -> bool {
    let kept = match KEPT.try_lock() {
        Ok(k) => k.clone(),
        Err(_) => return false,
    };
    let ids: Vec<u32> = kept.iter().map(|k| k.0).collect();
    let done = crate::sdk::with_instance_mut::<SoloParamRepository, _>(|repo| {
        if !param_loaded(repo) {
            return false;
        }
        let now: Vec<(u32, u32)> = ids.iter().filter_map(|&id| repo.get::<ActionButtonParam>(id).map(|r| (id, r.invalid_flag()))).collect();
        let r = rows_to_restore(&kept, &now);
        for &(id, old) in &r.back {
            if let Some(row) = repo.get_mut::<ActionButtonParam>(id) {
                row.set_invalid_flag(old);
            }
        }
        for id in &r.others {
            let v = now.iter().find(|n| n.0 == *id).map_or(0, |n| n.1);
            if take_line(&OTHERS_LOGS, OTHERS_LOG_MAX, "guest_objacts: rows changed by someone else") {
                log::info!("guest_objacts: row {id} reads {v}, not 0 — changed by someone else; left as it is");
            }
        }
        log::info!("{}", restore_text(&r, why));
        true
    })
    .unwrap_or(false);
    if done && let Ok(mut k) = KEPT.lock() {
        k.clear();
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> Facts {
        Facts {
            switch_on: true,
            lobby: Lobby::Client,
            in_world: true,
            in_gameplay: true,
            kept: false,
            stamped_load: None,
            load: 3,
            reapplied: false,
        }
    }

    #[test]
    fn the_other_world_flag_is_201() {
        assert!(other_world_flag(201));
        assert!(!other_world_flag(200));
        assert!(!other_world_flag(202));
        assert!(!other_world_flag(0));
        assert_eq!(OTHER_WORLD_FLAG, 201);
    }

    #[test]
    fn a_guest_opens_only_rows_gated_by_another_world() {
        // The spec's untouched cases: invalid flags 0, 202, 6001 and 16007690 (on rows that are not 201 doors).
        let rows = [(1000, 0), (7200, 201), (7201, 201), (7300, 202), (4200, 0), (6100, 6001), (9600, 201), (8100, 16007690)];
        assert_eq!(rows_to_open(&rows, true), vec![(7200, 201), (7201, 201), (9600, 201)]);
        for f in [0, 200, 202, 6001, 16007690] {
            assert!(!other_world_flag(f), "flag {f}");
        }
        assert_eq!(rows_with_flag(&rows, MULTIPLAY_STATE_FLAG), vec![7300]);
        // A Client in the host's world, in gameplay, opens the rows once.
        assert_eq!(decide(&facts()), Act::Stamp(Why::Joined));
        assert_eq!(decide(&Facts { stamped_load: Some(3), kept: true, ..facts() }), Act::Wait);
        // A load runs: wait (the world type can read anything there).
        assert_eq!(decide(&Facts { in_gameplay: false, ..facts() }), Act::Wait);
        // A new load: opened again.
        assert_eq!(decide(&Facts { stamped_load: Some(2), kept: true, ..facts() }), Act::Stamp(Why::NewLoad));
    }

    #[test]
    fn the_host_changes_no_row() {
        let rows = [(7200, 201), (7201, 201)];
        assert!(rows_to_open(&rows, false).is_empty());
        assert_eq!(decide(&Facts { lobby: Lobby::Host, ..facts() }), Act::Wait);
        assert_eq!(decide(&Facts { lobby: Lobby::Out, ..facts() }), Act::Wait);
        // A guest back in its own world (no session world type) opens nothing either.
        assert_eq!(decide(&Facts { in_world: false, ..facts() }), Act::Wait);
    }

    #[test]
    fn leaving_the_session_puts_every_row_back() {
        let kept = [(7200, 201), (7201, 201), (9600, 201)];
        let open = Facts { kept: true, stamped_load: Some(3), ..facts() };
        assert_eq!(decide(&Facts { lobby: Lobby::Out, ..open }), Act::Restore(Why::LeftSession));
        assert_eq!(decide(&Facts { lobby: Lobby::Host, ..open }), Act::Restore(Why::RoleHost));
        assert_eq!(decide(&Facts { in_world: false, ..open }), Act::Restore(Why::GuestHome));
        let now = [(7200, 0), (7201, 0), (9600, 0)];
        let r = rows_to_restore(&kept, &now);
        assert_eq!(r.back, kept.to_vec());
        assert!(r.others.is_empty() && r.already.is_empty() && r.gone.is_empty());
        assert_eq!(restore_text(&r, Why::LeftSession), "guest_objacts: 3 rows back to the game's flags (left the session)");
    }

    #[test]
    fn switch_off_puts_every_row_back() {
        let open = Facts { kept: true, stamped_load: Some(3), ..facts() };
        assert_eq!(decide(&Facts { switch_on: false, ..open }), Act::Restore(Why::SwitchOff));
        // Off with nothing open: nothing to do, in any role.
        assert_eq!(decide(&Facts { switch_on: false, ..facts() }), Act::Wait);
        assert_eq!(decide(&Facts { switch_on: false, lobby: Lobby::Out, ..facts() }), Act::Wait);
    }

    #[test]
    fn a_row_changed_by_someone_else_is_not_restored() {
        let kept = [(7200, 201), (7201, 201), (7202, 201), (9999, 201)];
        // 7201 was set to 5 by someone else; 7202 reads 201 again (already back); 9999 is gone.
        let now = [(7200, 0), (7201, 5), (7202, 201)];
        let r = rows_to_restore(&kept, &now);
        assert_eq!(r.back, vec![(7200, 201)]);
        assert_eq!(r.others, vec![7201]);
        // Every kept row is accounted for, also those that need no write.
        assert_eq!(r.already, vec![7202]);
        assert_eq!(r.gone, vec![9999]);
        assert_eq!(
            restore_text(&r, Why::LeftSession),
            "guest_objacts: 1 rows back to the game's flags (left the session); 1 already read the game's value (ids 7202); \
             1 changed by someone else (ids 7201); 1 no longer found (ids 9999)"
        );
    }

    /// A re-apply just before the guest leaves: the restore line tells it from a restore that did nothing.
    #[test]
    fn a_reapply_before_leaving_reads_in_the_restore_line() {
        let kept = [(7200, 201), (7201, 201)];
        let r = rows_to_restore(&kept, &[(7200, 201), (7201, 201)]);
        assert!(r.back.is_empty());
        assert_eq!(r.already, vec![7200, 7201]);
        assert!(restore_text(&r, Why::LeftSession).ends_with("(left the session); 2 already read the game's value (ids 7200, 7201)"));
    }

    /// An unreadable param gets the whole retry window in each load: a failure carried over from an earlier load does not
    /// shorten it.
    #[test]
    fn a_new_load_gets_its_own_retry_window() {
        let t0 = Instant::now();
        let s = |n: u64| t0 + Duration::from_secs(n);
        // Load 4: unreadable from second 0 to second 45.
        let (u, out) = unreadable_after(None, 4, s(0));
        assert!(!out);
        assert!(!retry_due(Some(u), 4, s(3)));
        assert!(retry_due(Some(u), 4, s(5)));
        let (u, out) = unreadable_after(Some(u), 4, s(45));
        assert!(!out);
        assert_eq!(u.since, s(0));
        // Load 5 begins at second 46: tried at once, and its window starts there.
        assert!(retry_due(Some(u), 5, s(46)));
        let (u, out) = unreadable_after(Some(u), 5, s(46));
        assert!(!out);
        assert_eq!((u.load, u.since), (5, s(46)));
        // 15 s later (61 s after the first failure) it has not given up.
        let (u, out) = unreadable_after(Some(u), 5, s(61));
        assert!(!out);
        // Its own 60 s run out at second 106.
        let (_, out) = unreadable_after(Some(u), 5, s(106));
        assert!(out);
    }

    #[test]
    fn a_regulation_reapply_is_stamped_again() {
        let kept = vec![(7200, 201), (7201, 201)];
        // The file's values are back on one row: a re-apply.
        assert!(reapplied(&kept, &[(7200, 201), (7201, 0)]));
        assert!(!reapplied(&kept, &[(7200, 0), (7201, 0)]));
        assert!(!reapplied(&kept, &[]));
        let open = Facts { kept: true, stamped_load: Some(3), ..facts() };
        assert_eq!(decide(&Facts { reapplied: true, ..open }), Act::Stamp(Why::Reapplied));
        // Opened again, the kept list keeps the game's first values and adds a row it did not have.
        let mut k = kept.clone();
        merge_kept(&mut k, &[(7200, 201), (7210, 201)]);
        assert_eq!(k, vec![(7200, 201), (7201, 201), (7210, 201)]);
    }

    #[test]
    fn the_layout_check_needs_the_same_read() {
        assert!(layout_same(201, 201, 0x60));
        assert!(!layout_same(0, 201, 0x60));
        assert!(!layout_same(201, 201, 0x3a));
    }

    /// The restore line names why (the spec's "left the session | role | switch off").
    #[test]
    fn each_reason_reads_in_the_line() {
        assert_eq!(Why::LeftSession.text(), "left the session");
        assert_eq!(Why::SwitchOff.text(), "switch off");
        assert_eq!(Why::RoleHost.text(), "role host");
        assert!(Why::GuestHome.text().starts_with("role guest"));
        assert!(Why::Reapplied.text().contains("regulation"));
    }

    #[test]
    fn the_ids_read_as_a_list() {
        assert_eq!(ids_text(&[7200, 7201]), "7200, 7201");
        assert_eq!(ids_text(&[]), "");
    }
}
