//! Either player's body starts the host's boss (docs/plans/2026-12-07c/03-boss-starts-for-either-player.md, PORT item
//! 128, live switch `boss_start_any_player`). Owner: "The guest walked into a fogwall earlier in the run and the fight
//! script never started until the host walked in as well."; owner decision 8: "Pull the host in".
//!
//! Every boss start waits for "entity 10000 inside the start region" (Margit: within 25 m of him), and entity 10000 is each
//! game's own player: on the host (which runs every boss) only the host's body could start the real fight. Since build 29
//! that is one class of the party's place rule: party_view.rs owns the hooks on the game's place tests, asks every member's
//! copy the same question and hands a boss start's to [`decide`] (docs/plans/2026-12-28/04, PORT item 189). The words a
//! guest sent about its own distance test (builds 26-27, PORT items 159 and 172) are gone: the host reads the copy itself.
//!
//! Here: which copies count as a living body ([`copy_list`]: player set entry status 4 and update type 4, not this player, a
//! session member, wired, not dead, HP above 0), the game's containment helper for one of them ([`in_region`]), the host's
//! readiness ([`host_state`]: loaded, no guest's join open, no cutscene for 1 s; while the script's intro is still to come
//! also alive, not held, no death restart pending; an unreadable input is not ready), the waits and their lines, and the
//! walker's record for the intro. While the host is not ready the game's own false stands and the start script asks again next
//! frame, so the start waits and runs the first frame the host is ready (a first encounter's intro then pulls the host in).
//! The start region is a strip the guest crosses in under a second: one that went on into the fight still counts as inside
//! ([`went_in`], fight_mark.rs), until it dies, leaves or the fight starts over. Switch off: the rule only reads and logs.
//!
//! The copy's block (docs/plans/2026-12-09b/03, PORT item 172): the game keeps `PlayerIns.current_block_id` for its own main
//! player only (0xFFFFFFFF for a copy); the one helper [`copy_block`] reads the character's `block_id`, else its override,
//! else its origin.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::time::Instant;

use eldenring::cs::{CSSessionManager, ChrIns, LobbyState, PlayerIns, WorldChrMan};
use fromsoftware_shared::Subclass;
use unseamless_core::boss_start::{self as rule, CopyState, FogPhase, HostState, LineBudget, LinkMemo, StartLog, Take};
use unseamless_core::diagnostics::peer_tag;
use unseamless_core::party_place::{self, Ask, Class};

use crate::party_view::{CopyNow, Where};

/// The game's own "is this character in this region" (`0x1405F21E0(ChrIns*, &region id) -> bool`), called for each copy: the
/// region by id from the manager at `[0x143D6F830]` (`0x1405EA820`), the character's position from its ChrCtrl
/// (`[[[[chr+0x58]+0x10]+0x190]+0x68]+0x70`, read by `0x1403F0F90`), the region's own containment (its vtable slot 2).
const IN_REGION_OFFSET: usize = 0x1_405f_21e0 - 0x1_4000_0000;
const IN_REGION_PROLOGUE: [u8; 17] =
    [0x48, 0x89, 0x5C, 0x24, 0x20, 0x56, 0x48, 0x83, 0xEC, 0x40, 0x48, 0x8B, 0x05, 0x2F, 0xFC, 0x66, 0x03];
/// The region manager the helper reads (`[0x143D6F830]`); when it is not there the helper would stop the game with a
/// fatal error, so it is read first.
const REGION_MAN_OFFSET: usize = 0x1_43d6_f830 - 0x1_4000_0000;
/// The fog gate's common script (its own region tests are never changed; the host-follows line reads them).
const BOSS_FOG_EVENT: u32 = 9005800;

static BASE: AtomicUsize = AtomicUsize::new(0);
/// The helper's bytes matched at install (without it no copy can be asked: the hook is not installed).
static HELPER_OK: AtomicBool = AtomicBool::new(false);
/// Load number + 1 of the last guest-started start (0: none): the host-follows check's cheap gate.
static STARTED_LOAD: AtomicU32 = AtomicU32::new(0);
static LOG: Mutex<StartLog> = Mutex::new(StartLog::new_const());
/// The proof lines (started, not started with the switch off, copy unreadable, the host following).
static DECISION_LINES: Mutex<LineBudget> = Mutex::new(LineBudget::new());
static WAIT_LINES: Mutex<LineBudget> = Mutex::new(LineBudget::new());
/// The routine lines ("is a boss start", "copies outside"), with their own budget (review 2026-12-07: they would use
/// up the decision lines' session budget in a load-heavy evening before the proof line was needed).
static NOTE_LINES: Mutex<LineBudget> = Mutex::new(LineBudget::new());
/// The copies' position links, checked once per pointer per load within the OS check budget (4 links for each of the
/// first 6 copies and for this game's own player; a deferred check is asked again on a later frame).
static LINKS: Mutex<LinkMemo<28>> = Mutex::new(LinkMemo::new());
const LINKS_PER_COPY: usize = 4;
/// This game's own player, in the place of a copy's number ([`in_region`], [`copy_position`]).
pub(crate) const OWN: usize = 6;
/// A copy whose link check waits for the OS check budget (or a busy memo): asked again next frame, no line.
pub(crate) const DEFERRED: &str = "memory check deferred";

fn peek<T: Copy + Default>(addr: usize) -> T {
    crate::patch::field::<T>(addr, 0)
}

/// Check the containment helper (party_view's install): false when its code differs, and then no copy can be asked for a
/// region.
pub(crate) fn install(base: usize) -> bool {
    BASE.store(base, Ordering::Relaxed);
    let ok = crate::door_watch::code_matches(base + IN_REGION_OFFSET, &IN_REGION_PROLOGUE);
    HELPER_OK.store(ok, Ordering::Relaxed);
    ok
}

fn lobby() -> Option<LobbyState> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
}

/// This player's own body made a script's "inside" test true (party_view, after the game's own test).
pub(crate) fn own_body_inside(event: usize) {
    host_follows(event);
    let Some((id, _)) = crate::door_watch::event_of(event) else { return };
    // Spec 2026-12-08/04 decision 1: the host's own body made a recognised start's verdict true (the walker is the host
    // unless a guest copy started it on an earlier frame). The kept answer only (no list read here).
    if recognised_start(id) == Some(true) && lobby() == Some(LobbyState::Host) {
        crate::boss_intro::record_host_body(id, crate::world_load::seq());
    }
    // Review fix: a guest's own body made a test of one of the host's boss starts true: that guest walked in, whatever
    // order the host's notice and 0x68 come in (boss_intro keeps only ids of the host's start list, read with no session
    // read first; a host has no such list).
    crate::boss_intro::record_own_walk(id);
}

/// One ask of a boss start's "inside" test the host's own body failed, with the other members' copies: whether a copy's body
/// starts it now. `event`: the running script.
pub(crate) fn decide(id: u32, event: usize, load: u32, at: &Where, ask: Ask, copies: &[CopyNow]) -> bool {
    if ask == Ask::NotOurs {
        return false;
    }
    if LOG.try_lock().is_ok_and(|mut log| log.recognised(load, id)) {
        note_line(load, || format!("boss_start: event {id} is a boss start ({at})"));
    }
    let switch = crate::solo_rules::live_boss_start_any_player();
    let mut stands = "inside";
    let ask = match ask {
        Ask::NoCopyInside if switch => match went_in(id, load, at, copies) {
            Some(Some(i)) => {
                stands = "past it, in the fight";
                Ask::CopyInside(i)
            }
            Some(None) => ask,
            // Not known this frame: asked again next frame, a wait goes on.
            None => return false,
        },
        _ => ask,
    };
    let ready = if matches!(ask, Ask::CopyInside(_)) && switch {
        let scene = rule::scene_follows(crate::door_watch::instruction_ids(event).as_deref(), crate::door_watch::current_index(event));
        party_place::may_answer(Class::Boss, true, scene, host_state())
    } else {
        Ok(())
    };
    let Ok(out) = LOG.try_lock().map(|mut log| {
        let out = log.step(load, id, switch, ask, ready, Instant::now());
        if let Ask::CopyInside(i) = ask
            && let Some(c) = copies.get(i)
        {
            log.note_walker(load, id, c.steam_id);
        }
        out
    }) else {
        return false;
    };
    if out.write {
        STARTED_LOAD.store(load.wrapping_add(1), Ordering::Relaxed);
        // Spec 2026-12-08/04 decision 1: the walker of this start is the guest whose copy was inside.
        if let Ask::CopyInside(i) = ask
            && let Some(c) = copies.get(i)
        {
            crate::boss_intro::record_walker(id, load, c.steam_id);
        }
    }
    let tag = |i: usize| copies.get(i).map_or_else(|| "?".to_string(), |c| peer_tag(c.steam_id));
    let what = || format!("event {id} {at}");
    if let Some(waited) = out.wait_ended {
        wait_line(load, || {
            format!(
                "boss_start: boss start by another player stopped waiting: {}, every living peer copy outside again and none in the fight after {:.1} s - nothing started",
                what(),
                waited.as_secs_f32()
            )
        });
    }
    match ask {
        Ask::CopyInside(i) => {
            if let Some(why) = out.wait_line {
                wait_line(load, || {
                    format!("boss_start: boss start by another player waits: {}, peer copy {} {stands} - the host is {}", what(), tag(i), why.text())
                });
            }
            match out.start_line {
                Some(None) => decision_line(load, || {
                    format!("boss_start: boss start by another player: {}, peer copy {} {stands}, this player inside no (vanilla 0) - started", what(), tag(i))
                }),
                Some(Some((waited, reasons))) => {
                    let reasons: Vec<&str> = reasons.iter().map(|r| r.text()).collect();
                    wait_line(load, || {
                        format!(
                            "boss_start: boss start by another player: {}, peer copy {} {stands} - started after waiting {:.1} s ({})",
                            what(),
                            tag(i),
                            waited.as_secs_f32(),
                            reasons.join(", ")
                        )
                    });
                }
                None => {}
            }
            if out.off_line {
                decision_line(load, || {
                    format!(
                        "boss_start: boss start by another player: {}, peer copy {} inside, this player inside no (vanilla 0) - not started (boss_start_any_player off)",
                        what(),
                        tag(i)
                    )
                });
            }
        }
        Ask::NoCopyInside if out.outside_line => note_line(load, || {
            format!(
                "boss_start: boss start by another player: {}, {} living peer copies outside, this player inside no (vanilla 0)",
                what(),
                copies.iter().filter(|c| c.seen.alive).count()
            )
        }),
        Ask::CopyUnreadable(i) if out.unreadable_line => {
            let why = copies.get(i).map_or("?", |c| c.why);
            decision_line(load, || format!("boss_start: boss start by another player: {}, peer copy {} unreadable ({why}) - vanilla kept", what(), tag(i)));
        }
        _ => {}
    }
    out.write
}

/// The living copy that went through the start region and stands in the fight behind it (its place in the list): one that
/// fight_mark follows in the fight of the gate with this region, or one that was inside while this start waited and is in a
/// started fight. The outer None: not known this frame.
fn went_in(id: u32, load: u32, at: &Where, copies: &[CopyNow]) -> Option<Option<usize>> {
    for (i, c) in copies.iter().enumerate().filter(|(_, c)| c.seen.alive && c.steam_id != 0) {
        let waited = LOG.try_lock().ok()?.walked_in(load, id, c.steam_id);
        let gate = match at {
            _ if waited => None,
            Where::Region(region) => Some(*region),
            Where::Distance(_) => continue,
        };
        if crate::fight_mark::in_fight(c.steam_id, gate)? {
            return Some(Some(i));
        }
    }
    Some(None)
}

/// Whether event `id` is a recognised boss start (the kept answer; None: not read yet).
pub(crate) fn recognised_start(id: u32) -> Option<bool> {
    crate::party_view::boss_start(id)
}

/// The map block a remote copy stands in (docs/plans/2026-12-09b/03 decision 1, PORT item 172), for every reader of one
/// (party_view, boss_rules, sign_watch): the character's `block_id`, else its override, else its origin; None unreadable. The
/// game keeps `PlayerIns.current_block_id` for its own main player only (a remote copy read 0xFFFFFFFF in build 26).
pub(crate) fn copy_block(p: &PlayerIns) -> Option<u32> {
    let c = p.superclass();
    let id = |b: eldenring::cs::BlockId| i32::from(b) as u32;
    rule::copy_block_of(id(c.block_id), id(c.block_id_override), id(c.block_origin))
}

/// `f` on the character with event entity id `entity` at the in-world status in any of this game's character sets (the
/// first found; plain reads of the sets and the ChrIns, no game call). None: not found (or `entity` 0).
pub(crate) fn with_entity<R>(entity: u32, f: impl Fn(&ChrIns) -> R) -> Option<R> {
    if entity == 0 {
        return None;
    }
    find_entity(|c| (c.event_entity_id == entity).then(|| f(c)))
}

/// The first character at the in-world status in any of this game's character sets that `f` takes ([`with_entity`]'s reads).
pub(crate) fn find_entity<R>(mut f: impl FnMut(&ChrIns) -> Option<R>) -> Option<R> {
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        wcm.chr_sets.iter().flatten().find_map(|set| {
            (0..set.capacity as usize).find_map(|i| {
                // SAFETY: an index inside the set's entry array; plain reads of its pointer and raw status byte.
                let (chr, status) = unsafe {
                    let entry = set.entries.as_ptr().add(i);
                    (std::ptr::read(std::ptr::addr_of!((*entry).chr_ins)), std::ptr::read(std::ptr::addr_of!((*entry).chr_load_status).cast::<u8>()))
                };
                let chr = chr?;
                if status != rule::STATUS_IN_WORLD {
                    return None;
                }
                // SAFETY: a character of the set at the in-world status (its entity id is part of the ChrIns).
                f(unsafe { chr.as_ref() })
            })
        })
    })
    .flatten()
}

/// Every other player's copy at entry status 2 or 4 (not this player): its address, Steam id (0 when its session entry
/// is missing) and whether it counts as a living guest's body ([`rule::copy_alive`]; its modules are read only for a
/// copy at status 4, update type 4, a session member, with `chr_flags1c8` active).
pub(crate) fn copy_list() -> Vec<(usize, u64, bool)> {
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        let main = wcm.main_player.as_ref().map(|p| p.as_ptr() as usize);
        let set = &wcm.player_chr_set;
        let mut out = Vec::new();
        for i in 0..set.capacity as usize {
            // SAFETY: an index inside the set's entry array.
            let entry = unsafe { set.entries.as_ptr().add(i) };
            // SAFETY: plain reads of the entry's pointer, raw status and update type bytes (no enum materialised).
            let (chr, status, update) = unsafe {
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
            // SAFETY: a PlayerIns of the set at a loaded status; its session entry pointer is null-checked.
            let steam_id = unsafe {
                let p: &PlayerIns = chr.as_ref();
                let entry = p.session_manager_player_entry.as_ptr();
                if entry.is_null() { 0 } else { (*entry).steam_id }
            };
            let mut state = CopyState { status, update, active: false, member: steam_id != 0, death_flag: false, hp: 0 };
            if status == rule::STATUS_IN_WORLD && update == rule::UPDATE_DRAWN && state.member {
                // SAFETY: a PlayerIns at the in-world status (`chr_flags1c8` is part of the ChrIns itself); its modules
                // are read only when that flag says the character is wired.
                let c = unsafe { chr.as_ref() }.superclass();
                state.active = c.chr_flags1c8.is_active();
                if state.active {
                    state.death_flag = c.chr_flags1c5.death_flag();
                    state.hp = c.modules.data.hp;
                }
            }
            out.push((addr, steam_id, rule::copy_alive(state)));
        }
        out
    })
    .unwrap_or_default()
}

/// One position link of copy `k` (link `i`): readable (kept per pointer and load), refused (`Err(name)`), or its check
/// deferred by the OS check budget ([`DEFERRED`]).
fn link_ok(links: &mut LinkMemo<28>, k: usize, i: usize, ptr: usize, len: usize, load: u32, name: &'static str) -> Result<(), &'static str> {
    match links.check(k * LINKS_PER_COPY + i, ptr, load, || crate::door_watch::readable_now(ptr, len)) {
        Some(true) => Ok(()),
        Some(false) => Err(name),
        None => Err(DEFERRED),
    }
}

/// The game's position entity of one copy (`k`: its place in [`copy_list`]'s list, for the pointer memory), its xyz at +0x70.
/// Every pointer the game's helpers follow is checked first (once per pointer and load, within the OS check budget: review
/// 2026-12-07, the first ask of a load no longer asks the OS up to four times per copy in one frame); `Err` names the
/// link that was refused, or [`DEFERRED`] when a check waits for the budget.
fn place_links(k: usize, chr: usize) -> Result<usize, &'static str> {
    let load = crate::world_load::seq();
    let Ok(mut links) = LINKS.try_lock() else { return Err(DEFERRED) };
    let ctrl = peek::<usize>(chr + 0x58);
    link_ok(&mut links, k, 0, ctrl, 0x18, load, "ChrCtrl")?;
    let a = peek::<usize>(ctrl + 0x10);
    link_ok(&mut links, k, 1, a, 0x198, load, "ChrCtrl+0x10")?;
    let b = peek::<usize>(a + 0x190);
    link_ok(&mut links, k, 2, b, 0x70, load, "+0x190")?;
    let c = peek::<usize>(b + 0x68);
    link_ok(&mut links, k, 3, c, 0x80, load, "+0x68")?;
    Ok(c)
}

/// The game's own region test for one copy (`k` as [`place_links`]).
pub(crate) fn in_region(k: usize, chr: usize, region: u32) -> Result<bool, &'static str> {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 || !HELPER_OK.load(Ordering::Relaxed) {
        return Err("no helper");
    }
    if peek::<usize>(base + REGION_MAN_OFFSET) < 0x10000 {
        return Err("no region manager");
    }
    place_links(k, chr)?;
    // SAFETY: the game's own containment helper (byte-checked at install) on a live copy whose position links were
    // checked, with the region manager present; it only reads (the region lookup and its containment test).
    let f: extern "win64" fn(usize, *const u32) -> u8 = unsafe { std::mem::transmute(base + IN_REGION_OFFSET) };
    Ok(f(chr, &region) != 0)
}

/// Where a copy stands: the position the game's own region and distance tests read for a character (`k` as [`place_links`]).
pub(crate) fn copy_position(k: usize, chr: usize) -> Result<[f32; 3], &'static str> {
    let at = place_links(k, chr)?;
    Ok([0x70, 0x74, 0x78].map(|o| peek::<f32>(at + o)))
}

/// This game's own state for a guest-started start (decision 4): loaded, no guest's join open, no cutscene for 1 s, alive,
/// not held. Review 2026-12-07: every input that cannot be read is None ("not ready"): the cutscene manager's last known
/// state (not `playing()`, which reads unknown as not playing), the hold with a busy lock told apart, the join window
/// from net_watch's host join count.
pub(crate) fn host_state() -> HostState {
    let loaded = crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        let Some(main) = wcm.main_player.as_ref() else { return false };
        let addr = main.as_ptr() as usize;
        if !main.superclass().chr_flags1c8.is_active() {
            return false;
        }
        let set = &wcm.player_chr_set;
        (0..set.capacity as usize).any(|i| {
            // SAFETY: an index inside the set's entry array; plain reads of its pointer and raw status byte.
            let (chr, status) = unsafe {
                let entry = set.entries.as_ptr().add(i);
                (
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_ins)),
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_load_status).cast::<u8>()),
                )
            };
            chr.is_some_and(|c| c.as_ptr() as usize == addr) && status == 4
        })
    });
    let joining = crate::net_watch::guest_join_open();
    let quiet = rule::cutscene_quiet(crate::cutscene_watch::playing_known(), Some(crate::cutscene_watch::idle_for()));
    let alive = crate::solo_rules::player_alive();
    let held = crate::boss_rules::held_known().map(|held| held || crate::boss_rules::own_death_restart());
    HostState { loaded, joining, cutscene_quiet: quiet, alive, held }
}

/// The host's own body is in a region of the fog gate's script (its own region test read true) after a guest started a
/// boss in this load (the guest's walk through the fog set its "traversed" flag X12 before its body reached the start
/// region). Review 2026-12-07: the script's region test before its prompt (index 5, waited on at 7) reads true while the
/// host only stands at the fog, the one after it (index 32, waited on at 39) after the walk; the script's place
/// ([`crate::door_watch::current_index`], read-only: `[event+0xD0]`, the instruction the event waits at while the game
/// asks its conditions, by static reading) tells them apart. Before the prompt: its own line ("at the fog"); past it, or
/// the place unreadable: the follow line. Each once per load.
fn host_follows(event: usize) {
    let load = crate::world_load::seq();
    if STARTED_LOAD.load(Ordering::Relaxed) != load.wrapping_add(1) {
        return;
    }
    if crate::door_watch::event_of(event).map(|(id, _)| id) != Some(BOSS_FOG_EVENT) || lobby() != Some(LobbyState::Host) {
        return;
    }
    if !LOG.try_lock().is_ok_and(|mut log| log.follow_open(load)) {
        return;
    }
    let phase = rule::fog_phase(crate::door_watch::current_index(event));
    if !LOG.try_lock().is_ok_and(|mut log| log.host_follows(load, phase)) {
        return;
    }
    let fight = if crate::boss_rules::fight_on() { "yes" } else { "no" };
    decision_line(load, || match phase {
        FogPhase::PastPrompt(i) => format!("boss_start: host follows into a started boss fog (past its prompt, script at {i}; X12 on, fight on {fight})"),
        FogPhase::BeforePrompt(i) => {
            format!("boss_start: host at a started boss fog, not through yet (its prompt not answered, script at {i}; fight on {fight})")
        }
        FogPhase::Unknown => format!("boss_start: host in a started boss fog's region (the script's place unreadable; X12 on, fight on {fight})"),
    });
}

fn say(budget: &Mutex<LineBudget>, kind: &str, load: u32, line: impl FnOnce() -> String) {
    let Ok(step) = budget.try_lock().map(|mut b| b.take(load)) else { return };
    match step {
        Take::Write => log::info!("{}", line()),
        Take::LoadCap => log::info!(
            "boss_start: {kind} lines: cap reached for this load ({} lines); more after the next load",
            rule::LINES_PER_LOAD
        ),
        Take::SessionCap => log::info!(
            "boss_start: {kind} lines: line cap reached ({} lines); nothing more of this kind is logged this session",
            rule::LINES_PER_SESSION
        ),
        Take::Quiet => {}
    }
}

fn decision_line(load: u32, line: impl FnOnce() -> String) {
    say(&DECISION_LINES, "decision", load, line);
}

fn wait_line(load: u32, line: impl FnOnce() -> String) {
    say(&WAIT_LINES, "wait", load, line);
}

fn note_line(load: u32, line: impl FnOnce() -> String) {
    say(&NOTE_LINES, "notice", load, line);
}
