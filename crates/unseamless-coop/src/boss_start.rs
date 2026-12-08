//! Either player's body starts the host's boss (docs/plans/2026-12-07c/03-boss-starts-for-either-player.md, PORT item
//! 128, live switch `boss_start_any_player`). Owner: "The guest walked into a fogwall earlier in the run and the fight
//! script never started until the host walked in as well."; owner decision 8: "Pull the host in".
//!
//! Every boss start waits for EMEVD 3[2] "entity 10000 inside the start region", and entity 10000 is each game's own
//! player: on the host (which runs every boss) only the host's body could start the real fight. Static analysis of
//! 2.7.2.0 (read-only): `CS::EcTestRegionSide` (vtable `0x142A62818`) is tested by its slot 1 `0x140582390(cond, _,
//! CSEmkEventIns*)` (the asking event in r8, as every EcTest's test); the condition holds the mode at `+0x28` (0 the
//! plain test), inside/outside at `+0x29`, the entity at `+0x2C`, the region at `+0x30`, the float count at `+0x34`, the
//! ratio flag at `+0x38` and the verdict in bit 0 of `+0x18`. For one entity the count comes from `0x1405F21E0(chr,
//! &region)`, the game's own "is this character in this region": the region by id from the manager at `[0x143D6F830]`
//! (`0x1405EA820`), the character's position from its ChrCtrl (`[[[[chr+0x58]+0x10]+0x190]+0x68]+0x70`, read by
//! `0x1403F0F90`), the region's own containment (its vtable slot 2). `EcTestRegionSide_AllPlayer` walks the player set
//! (WorldChrMan +0x10EE0, remote copies included) with the same position and containment, but only answers "all
//! players", so the plain helper is asked for each copy instead.
//!
//! The hook (host only, the original first): for a recognised boss start ([`unseamless_core::boss_start::is_boss_start`],
//! read once per event id for the session) whose plain "entity 10000 inside, count 1" test the host's own body failed,
//! every living guest copy ([`unseamless_core::boss_start::copy_alive`]: player set entry status 4 and update type 4, not
//! this player, a session member, wired, not dead, HP above 0) is asked with the helper. One inside makes the verdict
//! true, but only while the host is ready (loaded, no guest's join open, no cutscene for 1 s, alive, not held, no death
//! restart pending; an unreadable input is not ready): otherwise the game's own false stands and the start script asks
//! again next frame, so the start waits and runs the first frame the host is ready (a first encounter's intro then pulls
//! the host in). A refused read keeps the game's answer. Switch off in the switch file at start: not hooked (build 23's
//! code path); turned off later: the hook only reads and logs (the decision lines still name the copy inside).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::time::Instant;

use eldenring::cs::{CSSessionManager, LobbyState, PlayerIns, WorldChrMan};
use fromsoftware_shared::Subclass;
use ilhook::x64::{CallbackOption, HookFlags, Registers};
use unseamless_core::boss_start::{self as rule, Ask, CopySeen, CopyState, FogPhase, LineBudget, LinkMemo, Recognised, RegionTest, StartLog, Take};
use unseamless_core::diagnostics::peer_tag;

/// `CS::EcTestRegionSide`'s test (vtable slot 1). Its first 14 bytes are moved by the hook library: three plain
/// instructions and the call of its evaluator `0x140582310` (a relative call, relocated by the library; the guard holds
/// its displacement, so the relocated call goes exactly there).
const REGION_SIDE_TEST_OFFSET: usize = 0x1_4058_2390 - 0x1_4000_0000;
const REGION_SIDE_TEST_PROLOGUE: [u8; 14] = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0xD9, 0xE8, 0x72, 0xFF, 0xFF, 0xFF];
/// `CS::EcTestRegionSide`'s vtable: its slot 1 must be the test above (checked at install).
const REGION_SIDE_VTABLE_OFFSET: usize = 0x1_42a6_2818 - 0x1_4000_0000;
/// The game's own "is this character in this region" (`0x1405F21E0(ChrIns*, &region id) -> bool`), called for each copy.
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
/// Whether each asking event id is a boss start: kept for the session (a start-up script's or an unreadable list's answer
/// for the load), read only when a living guest copy is there.
static BOSS_STARTS: Mutex<Option<Recognised>> = Mutex::new(None);
static LOG: Mutex<StartLog> = Mutex::new(StartLog::new_const());
/// The proof lines (started, not started with the switch off, copy unreadable, the host following).
static DECISION_LINES: Mutex<LineBudget> = Mutex::new(LineBudget::new());
static WAIT_LINES: Mutex<LineBudget> = Mutex::new(LineBudget::new());
/// The routine lines ("is a boss start", "copies outside"), with their own budget (review 2026-12-07: they would use
/// up the decision lines' session budget in a load-heavy evening before the proof line was needed).
static NOTE_LINES: Mutex<LineBudget> = Mutex::new(LineBudget::new());
/// The copies' position links, checked once per pointer per load within the OS check budget (4 links for each of the
/// first 6 copies; a deferred check is asked again on a later frame).
static LINKS: Mutex<LinkMemo<24>> = Mutex::new(LinkMemo::new());
const LINKS_PER_COPY: usize = 4;
/// A copy whose link check waits for the OS check budget (or a busy memo): asked again next frame, no line.
const DEFERRED: &str = "memory check deferred";

fn peek<T: Copy + Default>(addr: usize) -> T {
    crate::patch::field::<T>(addr, 0)
}

/// Install the hook (solo_rules' install list). `on`: live switch `boss_start_any_player` is not off in the switch file at
/// start (off: not hooked at all, build 23's code path, as door_watch's region hook). Every guard is read before anything
/// is hooked; any mismatch: one warn line, no hook (build 23: only the host's body starts the host's boss).
pub fn install(base: usize, on: bool) {
    BASE.store(base, Ordering::Relaxed);
    if !on {
        log::info!(
            "boss_start: the region test not hooked (live switch boss_start_any_player is off in the switch file at start); only this player's body starts this game's bosses"
        );
        return;
    }
    let test = base + REGION_SIDE_TEST_OFFSET;
    let why = if !crate::door_watch::code_matches(test, &REGION_SIDE_TEST_PROLOGUE) {
        Some(format!("the test's code differs at {test:#x}"))
    } else if peek::<usize>(base + REGION_SIDE_VTABLE_OFFSET + 8) != test {
        Some("the region-side vtable's slot 1 is not the test".to_string())
    } else if !crate::door_watch::code_matches(base + IN_REGION_OFFSET, &IN_REGION_PROLOGUE) {
        Some(format!("the containment helper's code differs at {:#x}", base + IN_REGION_OFFSET))
    } else {
        None
    };
    if let Some(why) = why {
        log::warn!("boss_start: the region test not hooked ({why}); only this player's body starts this game's bosses");
        return;
    }
    HELPER_OK.store(true, Ordering::Relaxed);
    // SAFETY: a byte-checked function entry (its vtable slot checked too); the moved bytes are three plain instructions
    // and a relative call the hook library relocates (its displacement is part of the guard); the body calls the
    // original with the same registers first.
    match unsafe { crate::hook::place_retn("boss_start: REGION_SIDE_TEST_OFFSET", test, region_test_hook, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            log::info!(
                "boss_start: hooked the region test ({:#x}); containment by helper {:#x}",
                0x1_4000_0000 + REGION_SIDE_TEST_OFFSET,
                0x1_4000_0000 + IN_REGION_OFFSET
            );
        }
        Err(e) => log::warn!("boss_start: the region test not hooked (the hook library refused: {e:?})"),
    }
}

/// The arguments [`call_original`] forwards (its row of `hook::RETN_ARITY`: the test takes three registers).
#[cfg(test)]
pub(crate) const CALL_ORIGINAL_FORWARDS: usize = <OriginalFn as crate::hook::Arity>::ARGS;
type OriginalFn = extern "win64" fn(u64, u64, u64, u64) -> u64;

fn call_original(r: &Registers, ori: usize) -> u64 {
    // SAFETY: ilhook's trampoline of the region-side test (register arguments only).
    let f: OriginalFn = unsafe { std::mem::transmute(ori) };
    f(r.rcx, r.rdx, r.r8, r.r9)
}

fn region_test_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    let _ = catch_unwind(AssertUnwindSafe(|| after_test(r.rcx as usize, r.r8 as usize)));
    ret as usize
}

/// The condition as the game's own test left it (`this` is the live condition object the test just evaluated).
fn read_test(this: usize) -> RegionTest {
    RegionTest {
        mode: peek::<u8>(this + 0x28),
        inside: peek::<u8>(this + 0x29) != 0,
        entity: peek::<u32>(this + 0x2c),
        target: peek::<f32>(this + 0x34),
        ratio: peek::<u8>(this + 0x38) != 0,
        vanilla: peek::<u8>(this + 0x18) & 1 != 0,
    }
}

fn lobby() -> Option<LobbyState> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
}

fn after_test(this: usize, event: usize) {
    if this < 0x10000 {
        return;
    }
    let test = read_test(this);
    // Cheap filters first: every region test of every running script passes through here.
    if test.mode != 0 || !test.inside || test.entity != rule::LOCAL_PLAYER {
        return;
    }
    if test.vanilla {
        host_follows(event);
        // Spec 2026-12-08/04 decision 1: the host's own body made a recognised start's verdict true (the walker is the
        // host unless a guest copy started it on an earlier frame). The kept answer only (no list read here).
        if let Some((id, _)) = crate::door_watch::event_of(event) {
            let load = crate::world_load::seq();
            if recognised(id, load) == Some(Some(true)) && lobby() == Some(LobbyState::Host) {
                crate::boss_intro::record_host_body(id, load);
            }
            // Review fix: a guest's own body made a test of one of the host's boss starts true: that guest walked in,
            // whatever order the host's notice and 0x68 come in (boss_intro keeps only ids of the host's start list, read
            // with no session read first; a host has no such list).
            crate::boss_intro::record_own_walk(id);
        }
        return;
    }
    if !test.player_inside_shape() {
        return;
    }
    let Some((id, _slot)) = crate::door_watch::event_of(event) else { return };
    let load = crate::world_load::seq();
    // The kept answer first (review 2026-12-07): the common enemy wake-ups ask "10000 inside" every frame and are never
    // boss starts; for them nothing more is read (no session read, no player-set walk). A busy memory skips this frame.
    let Some(known) = recognised(id, load) else { return };
    if known == Some(false) || lobby() != Some(LobbyState::Host) {
        return;
    }
    // Spec 2026-12-08/04 decision 3: the host's running boss starts (event, map block) for its guests' 0x68 test.
    if known == Some(true) {
        crate::boss_intro::start_asked(id, peek::<u32>(event + 0x7c), load);
    }
    // The player set before the script: with no living guest copy nothing more is read (the recogniser reads an
    // event's instruction list only then, once per event id).
    let found = copy_list();
    if !found.iter().any(|c| c.2) {
        return;
    }
    if known.is_none() && !recognise(id, event, load) {
        return;
    }
    let region = peek::<u32>(this + 0x30);
    if LOG.try_lock().is_ok_and(|mut log| log.recognised(load, id)) {
        note_line(load, || format!("boss_start: event {id} is a boss start (region {region})"));
    }
    let copies = copies(found, region);
    let seen: Vec<CopySeen> = copies.iter().map(|c| c.seen).collect();
    let ask = rule::ask(true, true, true, test, &seen);
    match ask {
        Ask::NotOurs => return,
        // A link check waiting for the OS check budget: asked again next frame (the start waits a frame), no line.
        Ask::CopyUnreadable(i) if copies.get(i).is_some_and(|c| c.why == DEFERRED) => return,
        _ => {}
    }
    let switch = crate::solo_rules::live_boss_start_any_player();
    let ready = if matches!(ask, Ask::CopyInside(_)) && switch { host_ready() } else { Ok(()) };
    let Ok(out) = LOG.try_lock().map(|mut log| log.step(load, id, switch, ask, ready, Instant::now())) else { return };
    if out.write {
        let flags = (this + 0x18) as *mut u8;
        // SAFETY: the live condition object the game's own test just evaluated (its flags byte, bit 0 the verdict).
        unsafe { flags.write_volatile(flags.read_volatile() | 1) };
        STARTED_LOAD.store(load.wrapping_add(1), Ordering::Relaxed);
        // Spec 2026-12-08/04 decision 1: the walker of this start is the guest whose copy was inside.
        if let Ask::CopyInside(i) = ask
            && let Some(c) = copies.get(i)
        {
            crate::boss_intro::record_walker(id, load, c.steam_id);
        }
    }
    let tag = |i: usize| copies.get(i).map_or_else(|| "?".to_string(), |c| peer_tag(c.steam_id));
    let what = || format!("event {id} region {region}");
    if let Some(waited) = out.wait_ended {
        wait_line(load, || {
            format!(
                "boss_start: boss start by another player stopped waiting: {}, every living peer copy outside again after {:.1} s - nothing started",
                what(),
                waited.as_secs_f32()
            )
        });
    }
    match ask {
        Ask::CopyInside(i) => {
            if let Some(why) = out.wait_line {
                wait_line(load, || {
                    format!("boss_start: boss start by another player waits: {}, peer copy {} inside - the host is {}", what(), tag(i), why.text())
                });
            }
            match out.start_line {
                Some(None) => decision_line(load, || {
                    format!("boss_start: boss start by another player: {}, peer copy {} inside, this player inside no (vanilla 0) - started", what(), tag(i))
                }),
                Some(Some((waited, reasons))) => {
                    let reasons: Vec<&str> = reasons.iter().map(|r| r.text()).collect();
                    wait_line(load, || {
                        format!(
                            "boss_start: boss start by another player: {}, peer copy {} inside - started after waiting {:.1} s ({})",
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
                seen.iter().filter(|c| c.alive).count()
            )
        }),
        Ask::CopyUnreadable(i) if out.unreadable_line => {
            let why = copies.get(i).map_or("?", |c| c.why);
            decision_line(load, || format!("boss_start: boss start by another player: {}, peer copy {} unreadable ({why}) - vanilla kept", what(), tag(i)));
        }
        _ => {}
    }
}

/// Whether event `id` is a recognised boss start (the kept answer for this load; None: not asked yet or busy).
pub(crate) fn recognised_start(id: u32) -> Option<bool> {
    recognised(id, crate::world_load::seq()).flatten()
}

/// The distance starts already logged (event, load), at most [`DISTANCE_SEEN_MAX`].
static DISTANCE_SEEN: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());
const DISTANCE_SEEN_MAX: usize = 64;

/// Spec 2026-12-08/04 decision 5 (reserved `boss_start_distance`, PORT item 146): no game lookup of a distance test's
/// other entity was proven, so a guest copy cannot be measured against it; the host's failed distance test of a boss
/// start (an inside test with 10000 as one entity, vanilla false, a living guest copy) is logged once per event and
/// load with the copies' distances to the host. Called from solo_rules' `STORY_DISTANCE_TEST` hook (`this` the
/// condition, `event` the asking event); nothing is changed.
pub(crate) fn distance_probe(this: usize, event: usize) {
    if this < 0x10000 || peek::<u8>(this + 0x29) == 0 || peek::<u8>(this + 0x18) & 1 != 0 {
        return;
    }
    let (a, b) = (peek::<u32>(this + 0x2c), peek::<u32>(this + 0x30));
    if a != rule::LOCAL_PLAYER && b != rule::LOCAL_PLAYER {
        return;
    }
    let Some((id, _)) = crate::door_watch::event_of(event) else { return };
    let load = crate::world_load::seq();
    let Some(known) = recognised(id, load) else { return };
    if known == Some(false) || lobby() != Some(LobbyState::Host) {
        return;
    }
    let found = copy_list();
    let living = found.iter().filter(|c| c.2).count();
    if living == 0 || (known.is_none() && !recognise(id, event, load)) {
        return;
    }
    let new = DISTANCE_SEEN.try_lock().is_ok_and(|mut seen| {
        let new = !seen.contains(&(id, load));
        if new {
            if seen.len() >= DISTANCE_SEEN_MAX {
                seen.remove(0);
            }
            seen.push((id, load));
        }
        new
    });
    if !new {
        return;
    }
    let other = if a == rule::LOCAL_PLAYER { b } else { a };
    let radius = peek::<f32>(this + 0x34);
    let start = unseamless_core::boss_intro::distance_start(true, true, true, false, false);
    note_line(load, || {
        format!(
            "boss_start: distance start by another player: event {id} entity {other} r {radius:.1} m, {living} living peer copies - {} (boss_start_distance reserved: the other entity's place is not read)",
            if start { "started" } else { "not started, the host's own body decides" }
        )
    });
}

/// The recogniser's kept answer for event `id`: `Some(None)` not asked yet, `Some(Some(yes))` kept; None when the memory
/// is busy (this frame is skipped).
fn recognised(id: u32, load: u32) -> Option<Option<bool>> {
    let mut cache = BOSS_STARTS.try_lock().ok()?;
    Some(cache.get_or_insert_with(Recognised::default).get(id, load))
}

/// Read whether event `id` (the running `event`) is a boss start from its instruction list and keep the answer (for the
/// session; a list that cannot be read counts as not one for this load: the game's own answer stands).
fn recognise(id: u32, event: usize, load: u32) -> bool {
    let answer = crate::door_watch::instruction_ids(event).map(|ids| rule::is_boss_start(&ids));
    if let Ok(mut cache) = BOSS_STARTS.try_lock() {
        cache.get_or_insert_with(Recognised::default).put(id, load, answer);
    }
    answer == Some(true)
}

/// One other player's copy in this game's player set.
struct CopyNow {
    steam_id: u64,
    seen: CopySeen,
    /// Why `seen.inside` is unknown ("" when known).
    why: &'static str,
}

/// Every other player's copy at entry status 2 or 4 (not this player): its address, Steam id (0 when its session entry
/// is missing) and whether it counts as a living guest's body ([`rule::copy_alive`]; its modules are read only for a
/// copy at status 4, update type 4, a session member, with `chr_flags1c8` active).
fn copy_list() -> Vec<(usize, u64, bool)> {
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

/// The copies of [`copy_list`] with, for a living one, whether the game's own region test finds it inside `region`.
fn copies(found: Vec<(usize, u64, bool)>, region: u32) -> Vec<CopyNow> {
    found
        .into_iter()
        .enumerate()
        .map(|(k, (addr, steam_id, alive))| {
            let (inside, why) = if alive {
                match in_region(k, addr, region) {
                    Ok(inside) => (Some(inside), ""),
                    Err(why) => (None, why),
                }
            } else {
                (Some(false), "")
            };
            CopyNow { steam_id, seen: CopySeen { alive, inside }, why }
        })
        .collect()
}

/// One position link of copy `k` (link `i`): readable (kept per pointer and load), refused (`Err(name)`), or its check
/// deferred by the OS check budget ([`DEFERRED`]).
fn link_ok(links: &mut LinkMemo<24>, k: usize, i: usize, ptr: usize, len: usize, load: u32, name: &'static str) -> Result<(), &'static str> {
    match links.check(k * LINKS_PER_COPY + i, ptr, load, || crate::door_watch::readable_now(ptr, len)) {
        Some(true) => Ok(()),
        Some(false) => Err(name),
        None => Err(DEFERRED),
    }
}

/// The game's own region test for one copy (`k`: its place in [`copies`]' list, for the pointer memory). Every pointer
/// the helper follows is checked first (once per pointer and load, within the OS check budget: review 2026-12-07, the
/// first boss-start ask of a load no longer asks the OS up to four times per copy in one frame); `Err` names the link
/// that was refused, or [`DEFERRED`] when a check waits for the budget.
fn in_region(k: usize, chr: usize, region: u32) -> Result<bool, &'static str> {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 || !HELPER_OK.load(Ordering::Relaxed) {
        return Err("no helper");
    }
    if peek::<usize>(base + REGION_MAN_OFFSET) < 0x10000 {
        return Err("no region manager");
    }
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
    drop(links);
    // SAFETY: the game's own containment helper (byte-checked at install) on a live copy whose position links were
    // checked, with the region manager present; it only reads (the region lookup and its containment test).
    let f: extern "win64" fn(usize, *const u32) -> u8 = unsafe { std::mem::transmute(base + IN_REGION_OFFSET) };
    Ok(f(chr, &region) != 0)
}

/// This game's own state for a guest-started start (decision 4): loaded, no guest's join open, no cutscene for 1 s, alive,
/// not held. Review 2026-12-07: every input that cannot be read is None ("not ready"): the cutscene manager's last known
/// state (not `playing()`, which reads unknown as not playing), the hold with a busy lock told apart, the join window
/// from net_watch's host join count.
fn host_ready() -> Result<(), rule::HostWait> {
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
    rule::host_ready(loaded, joining, quiet, alive, held)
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The guard is the test's whole moved run: three plain instructions and the call whose displacement lands on the
    /// evaluator `0x140582310` (the hook library relocates it there).
    #[test]
    fn the_moved_call_lands_on_the_evaluator() {
        let rel = i32::from_le_bytes([
            REGION_SIDE_TEST_PROLOGUE[10],
            REGION_SIDE_TEST_PROLOGUE[11],
            REGION_SIDE_TEST_PROLOGUE[12],
            REGION_SIDE_TEST_PROLOGUE[13],
        ]);
        assert_eq!(REGION_SIDE_TEST_PROLOGUE[9], 0xE8);
        let after = 0x1_4000_0000 + REGION_SIDE_TEST_OFFSET + 14;
        assert_eq!(after.wrapping_add_signed(rel as isize), 0x1_4058_2310);
        // ilhook moves at least 14 bytes: the guard covers exactly whole instructions up to there.
        assert_eq!(REGION_SIDE_TEST_PROLOGUE.len(), 14);
        assert_eq!(CALL_ORIGINAL_FORWARDS, 4);
    }
}
