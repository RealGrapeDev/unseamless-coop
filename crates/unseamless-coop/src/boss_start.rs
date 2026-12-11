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
//!
//! Distance starts (docs/plans/2026-12-09/02-a-guest-walks-in-on-margit.md, PORT item 159, live switch
//! `boss_start_distance`): some boss starts (Margit, 10002860) wait on 3[3] "entity X within R m of 10000" instead of a
//! region. On a guest, solo_rules' distance test hook reads the game's own verdict of such a test of a recognised start
//! and sends its false->true edge to the host once per event and load (kind 72); the host keeps the word and, at its own
//! next test of that event (vanilla false), makes the verdict true when the word is fresh, the guest's copy is a living
//! member in the event's map block and the host is ready (the region rule's waits), and records that guest as the
//! intro's walker (boss_intro). A refusal goes back to the guest (kind 72, `refused`), shown on its screen.
//!
//! The copy's place (docs/plans/2026-12-09b/03, PORT item 172): build 26 read the copy's `PlayerIns.current_block_id`,
//! which the game keeps for its own main player only (0xFFFFFFFF for a copy), so every guest walk-in was refused as
//! "another map block". The one helper [`copy_block`] reads the character's `block_id`, else its override, else its
//! origin, compared by map (`nearby::same_place`); unreadable falls back to the guest's own word block, then the copy's
//! position against the test's other entity. A host refusal re-arms the guest's latch for that event.
//!
//! Shared approaches (docs/plans/2026-12-11/07-guest-approach-gate.md, live switch `guest_approach_triggers`): an
//! allowlisted event that is not a boss start (Gostoc's gate, 10003734) is asked the same way on the host, with only
//! "loaded, no cutscene for 1 s" as the host's wait and the copy's block checked against the event's; nothing
//! boss-related runs for it. Log only: the gate's flags once a second in its block, and a guest's own body inside.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::time::Instant;

use eldenring::cs::{CSSessionManager, ChrIns, LobbyState, PlayerIns, WorldChrMan};
use fromsoftware_shared::Subclass;
use ilhook::x64::{CallbackOption, HookFlags, Registers};
use unseamless_core::boss_start::{
    self as rule, Ask, CopySeen, CopyState, DistanceLatch, Edge, FogPhase, LineBudget, LinkMemo, Recognised, RegionTest, StartLog, Take,
};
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
        log::info!(
            "boss_start: the shared approach path is off too (guest_approach_triggers rides on the region test hook): only this player's body opens Gostoc's gate (event {})",
            rule::SHARED_APPROACH[0]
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
            // Spec 2026-12-11/07 (log only): a guest's own body inside an allowlisted approach's region (its own copy of
            // the event can never pass: its type test reads this guest's type 1), the first true of each load.
            if rule::SHARED_APPROACH.contains(&id) {
                guest_approach_edge(this, id, event);
            }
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
    if known == Some(false) {
        // Spec 2026-12-11/07: an allowlisted approach (no boss bar, so "not a boss start") goes its own way.
        if rule::SHARED_APPROACH.contains(&id) {
            approach_test(this, test, id, event, load);
        }
        return;
    }
    if lobby() != Some(LobbyState::Host) {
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

// ---------------------------------------------------------------------------------------------------------------
// Shared approach events (docs/plans/2026-12-11/07-guest-approach-gate.md, live switch `guest_approach_triggers`).
// Gostoc's gate (event 10003734) waits on one condition group that includes "entity 10000 inside region 10002710": on
// the host that is the host's body only, and the guest's own copy of the event can never pass (its 4[3] type test reads
// the guest's type 1), so a guest who talked to Gostoc and walked to the gate never opened it. On the host, a living
// partner's copy inside that region (in the event's block) makes the host's region verdict true, as for a boss start but
// with none of the boss waits: the rest of the group (the flags, 4[0], the host's own type test) is the game's own.

/// Whether each allowlisted id's running script still has the approach's shape ([`rule::shared_approach`]), kept like
/// [`BOSS_STARTS`].
static APPROACHES: Mutex<Option<Recognised>> = Mutex::new(None);
/// The approach lines (their own budget) and which were said in this load: (load, [(event, kind)]).
static APPROACH_LINES: Mutex<LineBudget> = Mutex::new(LineBudget::new());
static APPROACH_SAID: Mutex<(u32, Vec<(u32, u8)>)> = Mutex::new((u32::MAX, Vec::new()));
const SAID_OPENED: u8 = 0;
const SAID_OFF: u8 = 1;
const SAID_BLOCK: u8 = 2;
const SAID_UNREADABLE: u8 = 3;
const SAID_WAIT_LOADING: u8 = 4;
const SAID_WAIT_CUTSCENE: u8 = 5;
const SAID_GUEST_INSIDE: u8 = 6;
/// The 1 s read of the gate's flags while in its block (log only): when last read, and the last values.
static APPROACH_FLAGS: Mutex<(Option<Instant>, [Option<bool>; 2])> = Mutex::new((None, [None; 2]));
const APPROACH_FLAGS_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

/// Whether the `kind` line of approach `id` is due in `load` (once per event, kind and load; busy: not due).
fn approach_once(load: u32, id: u32, kind: u8) -> bool {
    let Ok(mut said) = APPROACH_SAID.try_lock() else { return false };
    if said.0 != load {
        *said = (load, Vec::new());
    }
    if said.1.contains(&(id, kind)) || said.1.len() >= 64 {
        return false;
    }
    said.1.push((id, kind));
    true
}

fn approach_line(load: u32, line: impl FnOnce() -> String) {
    say(&APPROACH_LINES, "approach", load, line);
}

/// Whether allowlisted event `id` (running at `event`) has the approach's shape: the kept answer, else read from its
/// instruction list once. None: busy this frame.
fn approach_shape(id: u32, event: usize, load: u32) -> Option<bool> {
    let known = APPROACHES.try_lock().ok()?.get_or_insert_with(Recognised::default).get(id, load);
    if let Some(known) = known {
        return Some(known);
    }
    let answer = crate::door_watch::instruction_ids(event).map(|ids| rule::shared_approach(id, &ids));
    if let Ok(mut cache) = APPROACHES.try_lock() {
        cache.get_or_insert_with(Recognised::default).put(id, load, answer);
    }
    Some(answer == Some(true))
}

/// The host's region test of an allowlisted approach that its own body failed (`known` "not a boss start"): a living
/// partner's copy inside the region and in the event's block makes the verdict true while the host is loaded and no
/// cutscene played for 1 s. Nothing boss-related runs here (no boss_intro, no walker, no host-follows mark).
fn approach_test(this: usize, test: RegionTest, id: u32, event: usize, load: u32) {
    if lobby() != Some(LobbyState::Host) {
        return;
    }
    // The player set before the script: with no living guest copy nothing more is read.
    let found = copy_list();
    if !found.iter().any(|c| c.2) {
        return;
    }
    match approach_shape(id, event, load) {
        Some(true) => {}
        _ => return,
    }
    let region = peek::<u32>(this + 0x30);
    let copies = copies(found, region);
    let seen: Vec<CopySeen> = copies.iter().map(|c| c.seen).collect();
    let tag = |i: usize| copies.get(i).map_or_else(|| "?".to_string(), |c| peer_tag(c.steam_id));
    let what = || format!("approach event {id} region {region}");
    let i = match rule::ask(true, true, true, test, &seen) {
        Ask::CopyInside(i) => i,
        Ask::CopyUnreadable(i) => {
            let why = copies.get(i).map_or("?", |c| c.why);
            if why != DEFERRED && approach_once(load, id, SAID_UNREADABLE) {
                approach_line(load, || format!("boss_start: {}: peer copy {} unreadable ({why}) - vanilla kept", what(), tag(i)));
            }
            return;
        }
        Ask::NotOurs | Ask::NoCopyInside => return,
    };
    if !crate::solo_rules::live_guest_approach_triggers() {
        if approach_once(load, id, SAID_OFF) {
            approach_line(load, || format!("boss_start: {}: peer copy {} inside - not opened (guest_approach_triggers off)", what(), tag(i)));
        }
        return;
    }
    let event_block = peek::<u32>(event + 0x7c);
    let copy_block = copies.get(i).and_then(|c| copy_place(c.steam_id)).and_then(|c| c.fields.used());
    let (in_block, source) = rule::approach_in_block(copy_block, event_block);
    if !in_block {
        if approach_once(load, id, SAID_BLOCK) {
            approach_line(load, || {
                format!(
                    "boss_start: {}: peer copy {} inside but its block {:#x} is not the event's block {event_block:#x} - not opened",
                    what(),
                    tag(i),
                    copy_block.unwrap_or(0)
                )
            });
        }
        return;
    }
    let quiet = rule::cutscene_quiet(crate::cutscene_watch::playing_known(), Some(crate::cutscene_watch::idle_for()));
    if let Err(why) = rule::approach_ready(host_loaded(), quiet) {
        let kind = if why == rule::HostWait::Loading { SAID_WAIT_LOADING } else { SAID_WAIT_CUTSCENE };
        if approach_once(load, id, kind) {
            approach_line(load, || format!("boss_start: {}: peer copy {} inside - waits: the host is {}", what(), tag(i), why.text()));
        }
        return;
    }
    let flags = (this + 0x18) as *mut u8;
    // SAFETY: the live condition object the game's own test just evaluated (its flags byte, bit 0 the verdict).
    unsafe { flags.write_volatile(flags.read_volatile() | 1) };
    if approach_once(load, id, SAID_OPENED) {
        approach_line(load, || {
            format!(
                "boss_start: {}: peer copy {} inside - opened in the host's world (copy block {} by {}, event block {event_block:#x})",
                what(),
                tag(i),
                copy_block.map_or_else(|| "unreadable".to_string(), |b| format!("{b:#x}")),
                source.text()
            )
        });
    }
}

/// A guest's own body made an allowlisted approach's region test true (log only, the first of each load): its own copy
/// of the event cannot pass (the type test), so the host's game is the one that opens it.
fn guest_approach_edge(this: usize, id: u32, event: usize) {
    if !crate::solo_rules::live_guest_approach_triggers() || lobby() != Some(LobbyState::Client) {
        return;
    }
    let load = crate::world_load::seq();
    if !approach_once(load, id, SAID_GUEST_INSIDE) {
        return;
    }
    let region = peek::<u32>(this + 0x30);
    let block = peek::<u32>(event + 0x7c);
    approach_line(load, || {
        format!(
            "boss_start: approach event {id} region {region}: this guest's own body inside (event block {block:#x}) - its own copy cannot pass the type test; the host's game opens it"
        )
    });
}

/// The gate's flags once a second while this game's player is in the gate's block, in a session with the switch on
/// (log only, a line per change; the first read in the block names both).
fn approach_flags() {
    if !crate::solo_rules::live_guest_approach_triggers() {
        return;
    }
    let Ok(mut st) = APPROACH_FLAGS.try_lock() else { return };
    if st.0.is_some_and(|t| t.elapsed() < APPROACH_FLAGS_EVERY) {
        return;
    }
    st.0 = Some(Instant::now());
    let lobby = lobby();
    let in_block = own_block().is_some_and(|b| unseamless_core::nearby::same_place(b, rule::APPROACH_BLOCK));
    if !matches!(lobby, Some(LobbyState::Host | LobbyState::Client)) || !in_block {
        st.1 = [None; 2];
        return;
    }
    let now = rule::APPROACH_FLAGS.map(crate::flag_sync::read_flag);
    if now == st.1 || now.iter().any(|v| v.is_none()) {
        return;
    }
    let was = std::mem::replace(&mut st.1, now);
    drop(st);
    let text = |v: Option<bool>| match v {
        Some(true) => "on",
        Some(false) => "off",
        None => "?",
    };
    let role = if lobby == Some(LobbyState::Host) { "host" } else { "guest" };
    approach_line(crate::world_load::seq(), || {
        let parts: Vec<String> = rule::APPROACH_FLAGS
            .iter()
            .zip(now.iter().zip(was.iter()))
            .map(|(id, (n, w))| if w.is_none() { format!("{id} {}", text(*n)) } else { format!("{id} {} -> {}", text(*w), text(*n)) })
            .collect();
        format!("boss_start: approach flags in block {:#x} ({role}): {}", rule::APPROACH_BLOCK, parts.join(", "))
    });
}

// ---------------------------------------------------------------------------------------------------------------
// Distance starts by any player (docs/plans/2026-12-09/02-a-guest-walks-in-on-margit.md, PORT item 159, live switch
// `boss_start_distance`, decision A).

/// `Progress` kind: a guest's distance test of a boss start turned true (guest -> host: `id` = the event, `who` =
/// [`rule::distance_word`]); or the host's refusal of one (host -> guests: `who` = [`rule::refusal_word`]).
pub(crate) const KIND_DISTANCE_START: u8 = 72;

/// The guest's latch: one word per event per load, every edge logged.
static DISTANCE_LATCH: Mutex<DistanceLatch> = Mutex::new(DistanceLatch::new());
/// Whether each asking event id is a boss start a distance test can start (kept like [`BOSS_STARTS`]).
static DISTANCE_STARTS: Mutex<Option<Recognised>> = Mutex::new(None);
/// The host's guest words waiting for its own test of that event.
static DISTANCE_WORDS: Mutex<Vec<DistanceWord>> = Mutex::new(Vec::new());
/// The host's failed distance tests already logged (event, load), at most [`DISTANCE_SEEN_MAX`].
static DISTANCE_SEEN: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());
const DISTANCE_SEEN_MAX: usize = 64;
/// The guest's edge and word lines (their own budget).
static EDGE_LINES: Mutex<LineBudget> = Mutex::new(LineBudget::new());

/// A guest's distance word on the host.
#[derive(Clone, Copy, Debug)]
struct DistanceWord {
    event: u32,
    from: u64,
    other: u32,
    radius: f32,
    /// The guest's own map block (its word).
    block: u32,
    /// This game's load number when the word came.
    load: u32,
    at: Instant,
    /// The host's last wait reason already logged for this word.
    waited: Option<rule::HostWait>,
}

/// Whether event `id` (running at `event`) is a boss start a distance test starts: the kept answer, else read from its
/// instruction list once (a yes is also kept as a boss start for boss_intro's walker rule). None: busy this frame.
fn distance_start(id: u32, event: usize, load: u32) -> Option<Option<bool>> {
    let known = DISTANCE_STARTS.try_lock().ok()?.get_or_insert_with(Recognised::default).get(id, load);
    if known.is_some() {
        return Some(known);
    }
    let answer = crate::door_watch::instruction_ids(event).map(|ids| rule::is_distance_start(&ids));
    if let Ok(mut cache) = DISTANCE_STARTS.try_lock() {
        cache.get_or_insert_with(Recognised::default).put(id, load, answer);
    }
    if answer == Some(true)
        && let Ok(mut cache) = BOSS_STARTS.try_lock()
    {
        let starts = cache.get_or_insert_with(Recognised::default);
        if starts.get(id, load) != Some(true) {
            starts.put(id, load, Some(true));
        }
    }
    Some(answer)
}

/// From solo_rules' `STORY_DISTANCE_TEST` hook (game thread, after the game's own test; `this` the condition, `event`
/// the asking event): on a guest, a recognised start's false->true edge is sent to the host (decision A); on the host, a
/// guest's waiting word makes this test's verdict true when the host accepts it, and a failed test with a living guest
/// copy and no word is logged once per event and load (decision C).
pub(crate) fn distance_test(this: usize, event: usize) {
    if this < 0x10000 || event < 0x10000 {
        return;
    }
    let Some(row) = rule::distance_row(peek::<u8>(this + 0x29) != 0, peek::<u32>(this + 0x2c), peek::<u32>(this + 0x30), peek::<f32>(this + 0x34))
    else {
        return;
    };
    let vanilla = peek::<u8>(this + 0x18) & 1 != 0;
    match lobby() {
        Some(LobbyState::Client) => guest_distance(row, vanilla, event),
        Some(LobbyState::Host) => host_distance(this, row, vanilla, event),
        _ => {}
    }
}

fn guest_distance(row: rule::DistanceRow, vanilla: bool, event: usize) {
    if !crate::solo_rules::live_boss_start_distance() {
        return;
    }
    let Some((id, _)) = crate::door_watch::event_of(event) else { return };
    let load = crate::world_load::seq();
    // The kept answer first: the common enemy wake-ups ask "10000 within X m" every frame; their list is read once (and
    // only once one of their verdicts is true).
    let known = DISTANCE_STARTS.try_lock().ok().map(|mut c| c.get_or_insert_with(Recognised::default).get(id, load));
    let recognised = match known {
        None => return,
        Some(Some(known)) => known,
        Some(None) if !vanilla => return,
        Some(None) => distance_start(id, event, load).flatten() == Some(true),
    };
    if !recognised {
        return;
    }
    let Ok(edge) = DISTANCE_LATCH.try_lock().map(|mut l| l.step(id, load, vanilla)) else { return };
    let how = match edge {
        Edge::None => return,
        Edge::Send { first: true } => "load",
        Edge::Send { first: false } | Edge::Again => "edge",
    };
    let block = own_block().unwrap_or(0);
    let sent = matches!(edge, Edge::Send { .. });
    if sent {
        crate::progress::report(KIND_DISTANCE_START, id, rule::distance_word(row.other, row.radius, block));
        // This guest walked in: the host's 0x68 for it is never dropped here (boss_intro's own-walk record).
        crate::boss_intro::record_own_walk(id);
    }
    edge_line(load, || {
        format!(
            "boss_start: guest distance test event {id} entity {} r {:.1} verdict 1 ({how}) in block {block:#x} - {}",
            row.other,
            row.radius,
            if sent { "sent to the host" } else { "already sent this load" }
        )
    });
}

fn host_distance(this: usize, row: rule::DistanceRow, vanilla: bool, event: usize) {
    let Some((id, _)) = crate::door_watch::event_of(event) else { return };
    let load = crate::world_load::seq();
    let word = DISTANCE_WORDS.try_lock().ok().and_then(|w| w.iter().find(|w| w.event == id).copied());
    if vanilla {
        // The host's own body is within: the host walked in (a waiting word for it is spent).
        if let Some(w) = word {
            forget_word(id);
            decision_line(load, || {
                format!("boss_start: distance start by {}: event {id} - this player's own body is within {:.1} m of entity {} - the host's own start", peer_tag(w.from), row.radius, row.other)
            });
        }
        if distance_known(id, load) == Some(true) {
            crate::boss_intro::record_host_body(id, load);
        }
        return;
    }
    let Some(w) = word else {
        distance_note(id, event, load, row);
        return;
    };
    let Some(recognised) = distance_start(id, event, load) else { return };
    let block = peek::<u32>(event + 0x7c);
    let copy = copy_place(w.from);
    let alive = copy.is_some_and(|c| c.alive);
    let mut place = rule::CopyPlace { copy: copy.and_then(|c| c.fields.used()), word: w.block, event: block, near_entity: None };
    if alive && place.needs_position() {
        // Both blocks unreadable (decision 2): the copy's position against the test's other entity, in this game's frame.
        place.near_entity = copy.and_then(|c| c.position).zip(entity_position(row.other)).and_then(|(c, e)| rule::CopyPlace::near_by_position(c, e, row.radius));
    }
    let (same_block, source) = place.at_event();
    let ready = if recognised == Some(true) && alive && same_block == Some(true) { host_ready() } else { Ok(()) };
    let verdict = rule::accept_distance_word(w.at.elapsed(), w.load, load, recognised, alive, place, ready);
    let what = || {
        format!(
            "event {id} copy in block {:#x} by {} (event block {block:#x}; r {:.1} from entity {}; its word: entity {} r {:.1} block {:#x})",
            place.copy.unwrap_or(0),
            source.text(),
            row.radius,
            row.other,
            w.other,
            w.radius,
            w.block
        )
    };
    match verdict {
        Ok(true) => {
            let flags = (this + 0x18) as *mut u8;
            // SAFETY: the live condition object the game's own test just evaluated (its flags byte, bit 0 the verdict).
            unsafe { flags.write_volatile(flags.read_volatile() | 1) };
            forget_word(id);
            STARTED_LOAD.store(load.wrapping_add(1), Ordering::Relaxed);
            crate::boss_intro::start_asked(id, block, load);
            // The walker of this start is the guest whose own test was true (spec 2026-12-08/04 decision 1).
            crate::boss_intro::record_walker(id, load, w.from);
            place_probe(load, w.from, id, copy, source, place);
            decision_line(load, || {
                format!("boss_start: distance start by {}: {} - started after {:.1} s", peer_tag(w.from), what(), w.at.elapsed().as_secs_f32())
            });
        }
        Ok(false) => {
            let why = ready.err();
            if why.is_some() && why != w.waited {
                if let Ok(mut words) = DISTANCE_WORDS.try_lock()
                    && let Some(k) = words.iter_mut().find(|k| k.event == id)
                {
                    k.waited = why;
                }
                wait_line(load, || format!("boss_start: distance start by {}: {} - waits: the host is {}", peer_tag(w.from), what(), why.map_or("?", |w| w.text())));
            }
        }
        Err(why) => {
            forget_word(id);
            refuse(w.from, id, why);
            place_probe(load, w.from, id, copy, source, place);
            decision_line(load, || format!("boss_start: distance start by {}: {} - refused ({})", peer_tag(w.from), what(), why.text()));
        }
    }
}

/// The kept distance-start answer for `id` (None: not asked yet or busy; a busy memory reads "not asked", and the
/// callers then read nothing more than one list per id).
fn distance_known(id: u32, load: u32) -> Option<bool> {
    DISTANCE_STARTS.try_lock().ok()?.get_or_insert_with(Recognised::default).get(id, load)
}

fn forget_word(id: u32) {
    if let Ok(mut words) = DISTANCE_WORDS.try_lock() {
        words.retain(|w| w.event != id);
    }
}

fn refuse(to: u64, id: u32, why: rule::DistanceRefusal) {
    crate::progress::report(KIND_DISTANCE_START, id, rule::refusal_word(to, why));
}

/// Decision C on the host: a failed distance test of a recognised start with a living guest copy and no guest word is
/// logged once per event and load (the guest's own test decides now; nothing is changed here).
fn distance_note(id: u32, event: usize, load: u32, row: rule::DistanceRow) {
    // The kept answer first (no player-set walk for the common enemy wake-ups); the list is read only with a living copy.
    let known = distance_known(id, load);
    if known == Some(false) || lobby() != Some(LobbyState::Host) {
        return;
    }
    let living = copy_list().iter().filter(|c| c.2).count();
    if living == 0 || (known.is_none() && distance_start(id, event, load).flatten() != Some(true)) {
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
    if new {
        note_line(load, || {
            format!(
                "boss_start: distance start by another player: event {id} entity {} r {:.1} m, {living} living peer copies, this player outside - waiting for a guest's own test (boss_start_distance)",
                row.other, row.radius
            )
        });
    }
}

/// A distance word (flag_sync's dispatch, game thread): on the host a guest's word is kept for its own test of that
/// event; on a guest the host's refusal for this player is shown.
pub(crate) fn on_distance_word(from: u64, id: u32, who: &str) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let load = crate::world_load::seq();
        match lobby() {
            Some(LobbyState::Host) => {
                let Some((other, radius, block)) = rule::parse_distance_word(who) else { return };
                if !crate::solo_rules::live_boss_start_distance() {
                    decision_line(load, || format!("boss_start: distance word from {} for {id}: not taken (boss_start_distance off)", peer_tag(from)));
                    return;
                }
                let copy = copy_place(from);
                place_probe(load, from, id, copy, rule::PlaceSource::None, rule::CopyPlace { copy: copy.and_then(|c| c.fields.used()), word: block, event: 0, near_entity: None });
                if !copy.is_some_and(|c| c.alive) {
                    refuse(from, id, rule::DistanceRefusal::NotAlive);
                    decision_line(load, || format!("boss_start: distance word from {} for {id}: refused ({})", peer_tag(from), rule::DistanceRefusal::NotAlive.text()));
                    return;
                }
                let kept = DISTANCE_WORDS.try_lock().is_ok_and(|mut words| {
                    words.retain(|w| w.event != id);
                    if words.len() >= rule::DISTANCE_WORDS_MAX {
                        words.remove(0);
                    }
                    words.push(DistanceWord { event: id, from, other, radius, block, load, at: Instant::now(), waited: None });
                    true
                });
                decision_line(load, || {
                    format!(
                        "boss_start: distance word from {} for {id} (entity {other} r {radius:.1}, its block {block:#x}): {}",
                        peer_tag(from),
                        if kept { "accepted (this game's own test of it decides)" } else { "not kept (busy)" }
                    )
                });
            }
            Some(LobbyState::Client) => {
                let Some((to, why)) = rule::parse_refusal(who) else { return };
                if Some(to) != crate::steam::self_steam_id() {
                    return;
                }
                edge_line(load, || format!("boss_start: the host refused this player's distance start of {id}: {}", why.text()));
                // Decision 4: the refusal re-arms this event's latch (the next false->true edge sends again this load).
                if DISTANCE_LATCH.try_lock().is_ok_and(|mut l| l.rearm(id)) {
                    edge_line(load, || format!("boss_start: refusal re-armed {id}"));
                }
                crate::coop_messages::show(&format!("The boss does not wake: {}", refusal_text(why)));
            }
            _ => {}
        }
    }));
}

/// The player's text for a refusal (plain: a diagnostic, never a Steam id or name).
fn refusal_text(why: rule::DistanceRefusal) -> &'static str {
    match why {
        rule::DistanceRefusal::HostBusy(rule::HostWait::Cutscene) => "the host is in a cutscene",
        rule::DistanceRefusal::HostBusy(rule::HostWait::Dead) => "the host is dead",
        rule::DistanceRefusal::HostBusy(rule::HostWait::Held) | rule::DistanceRefusal::HostBusy(rule::HostWait::HoldUnknown) => "the host is held",
        rule::DistanceRefusal::HostBusy(rule::HostWait::Loading) => "the host is loading",
        rule::DistanceRefusal::HostBusy(rule::HostWait::Joining) => "a player is still joining",
        rule::DistanceRefusal::OtherBlock => "the host's game sees you elsewhere",
        rule::DistanceRefusal::NotAlive => "the host's game does not see you alive",
        rule::DistanceRefusal::NotABossStart => "the host's game does not know this boss",
        rule::DistanceRefusal::Stale => "the host's game did not reach it in time",
    }
}

/// Every frame (game thread): a host word whose event never asked its test in time is refused (the guest is told); the
/// shared approach's flag read (both roles, once a second).
pub fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // Spec 2026-12-11/07 (log only, both roles): Gostoc's gate flags once a second in its block.
        approach_flags();
        if lobby() != Some(LobbyState::Host) {
            return;
        }
        let load = crate::world_load::seq();
        let stale: Vec<DistanceWord> = {
            let Ok(mut words) = DISTANCE_WORDS.try_lock() else { return };
            if words.is_empty() {
                return;
            }
            let (old, keep): (Vec<DistanceWord>, Vec<DistanceWord>) =
                words.iter().partition(|w| w.load != load || w.at.elapsed() > rule::DISTANCE_WORD_KEEP + std::time::Duration::from_secs(1));
            *words = keep;
            old
        };
        for w in stale {
            let why = match w.waited {
                Some(wait) if w.load == load => rule::DistanceRefusal::HostBusy(wait),
                _ => rule::DistanceRefusal::Stale,
            };
            refuse(w.from, w.event, why);
            decision_line(load, || {
                format!("boss_start: distance word from {} for {}: refused ({}; this game's test of it did not turn in time)", peer_tag(w.from), w.event, why.text())
            });
        }
    }));
}

/// This game's own player's map block.
fn own_block() -> Option<u32> {
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| wcm.main_player.as_ref().map(|p| i32::from(p.current_block_id) as u32)).flatten()
}

/// One copy's block fields (docs/plans/2026-12-09b/03, PORT item 172): `PlayerIns.current_block_id` (the game keeps it
/// for its own main player only: a remote copy read 0xFFFFFFFF in build 26, so it is logged, never used) and the
/// character's `block_id`, `block_id_override` and `block_origin` (live: horse_watch read real `block_id`s of a remote
/// rider in the open world; whether they are set inside a legacy dungeon is what the probe line answers).
#[derive(Clone, Copy, Debug)]
pub(crate) struct CopyBlock {
    pub current: u32,
    pub chr: u32,
    pub over: u32,
    pub origin: u32,
}

impl CopyBlock {
    /// The character's fields of one copy (plain reads of the ChrIns itself).
    pub(crate) fn of(p: &PlayerIns) -> Self {
        let c = p.superclass();
        CopyBlock {
            current: i32::from(p.current_block_id) as u32,
            chr: i32::from(c.block_id) as u32,
            over: i32::from(c.block_id_override) as u32,
            origin: i32::from(c.block_origin) as u32,
        }
    }

    /// The helper's block ([`rule::copy_block_of`]: `block_id`, else the override, else the origin; None unreadable).
    pub(crate) fn used(self) -> Option<u32> {
        rule::copy_block_of(self.chr, self.over, self.origin)
    }
}

/// The one copy-block helper (decision 1) for every reader of a remote copy's map block (boss_rules, sign_watch).
pub(crate) fn copy_block(p: &PlayerIns) -> Option<u32> {
    CopyBlock::of(p).used()
}

/// The copy of one player in this game's player set.
#[derive(Clone, Copy, Debug)]
struct CopyAt {
    /// A living guest's body by [`rule::copy_alive`].
    alive: bool,
    status: u8,
    fields: CopyBlock,
    /// Its physics position (read only for an active character).
    position: Option<[f32; 3]>,
}

/// The copy of the player with Steam id `steam` in this game's player set.
fn copy_place(steam: u64) -> Option<CopyAt> {
    if steam == 0 {
        return None;
    }
    let (addr, _, alive) = copy_list().into_iter().find(|c| c.1 == steam)?;
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        let set = &wcm.player_chr_set;
        (0..set.capacity as usize).find_map(|i| {
            // SAFETY: an index inside the set's entry array; plain reads of its pointer and raw status byte.
            let (chr, status) = unsafe {
                let entry = set.entries.as_ptr().add(i);
                (std::ptr::read(std::ptr::addr_of!((*entry).chr_ins)), std::ptr::read(std::ptr::addr_of!((*entry).chr_load_status).cast::<u8>()))
            };
            let chr = chr?;
            if chr.as_ptr() as usize != addr {
                return None;
            }
            // SAFETY: the same PlayerIns copy_list just read at a loaded status (its block fields are part of the
            // PlayerIns and its ChrIns); the physics module is read only when the character is active (wired).
            let p: &PlayerIns = unsafe { chr.as_ref() };
            let c = p.superclass();
            let position = (status == rule::STATUS_IN_WORLD && c.chr_flags1c8.is_active()).then(|| {
                let pos = c.modules.physics.position;
                [pos.0, pos.1, pos.2]
            });
            Some(CopyAt { alive, status, fields: CopyBlock::of(p), position })
        })
    })
    .flatten()
}

/// `f` on the character with event entity id `entity` at the in-world status in any of this game's character sets (the
/// first found; plain reads of the sets and the ChrIns, no game call). None: not found (or `entity` 0).
pub(crate) fn with_entity<R>(entity: u32, f: impl Fn(&ChrIns) -> R) -> Option<R> {
    if entity == 0 {
        return None;
    }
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
                let c: &ChrIns = unsafe { chr.as_ref() };
                (c.event_entity_id == entity).then(|| f(c))
            })
        })
    })
    .flatten()
}

/// The physics position of the active character with event entity id `entity` (decision 2's last fallback; asked only
/// when both blocks are unreadable). The physics module is read only when the character is active (wired).
fn entity_position(entity: u32) -> Option<[f32; 3]> {
    with_entity(entity, |c| {
        c.chr_flags1c8.is_active().then(|| {
            let pos = c.modules.physics.position;
            [pos.0, pos.1, pos.2]
        })
    })
    .flatten()
}

/// The host's copy-place probe line (spec 03's log line, decision-line budget): on every kind 72 word and at the fight's
/// start test.
fn place_probe(load: u32, from: u64, id: u32, copy: Option<CopyAt>, source: rule::PlaceSource, place: rule::CopyPlace) {
    let used = match source {
        rule::PlaceSource::Chr => format!("chr {:#x}", place.copy.unwrap_or(0)),
        rule::PlaceSource::Word => format!("word {:#x}", place.word),
        rule::PlaceSource::Position => format!("position {}", if place.near_entity == Some(true) { "near" } else { "far" }),
        rule::PlaceSource::None if place.event == 0 => format!("(word only) chr {}", place.copy.map_or_else(|| "?".to_string(), |b| format!("{b:#x}"))),
        rule::PlaceSource::None => "none".to_string(),
    };
    decision_line(load, || match copy {
        Some(c) => format!(
            "boss_start: copy place of {} for {id}: current_block_id {:#x} chr block {:#x} override {:#x} origin {:#x} status {} alive {} -> used {used}",
            peer_tag(from),
            c.fields.current,
            c.fields.chr,
            c.fields.over,
            c.fields.origin,
            c.status,
            if c.alive { "y" } else { "n" }
        ),
        None => format!("boss_start: copy place of {} for {id}: no copy in this game's player set -> used {used}", peer_tag(from)),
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
    let loaded = host_loaded();
    let joining = crate::net_watch::guest_join_open();
    let quiet = rule::cutscene_quiet(crate::cutscene_watch::playing_known(), Some(crate::cutscene_watch::idle_for()));
    let alive = crate::solo_rules::player_alive();
    let held = crate::boss_rules::held_known().map(|held| held || crate::boss_rules::own_death_restart());
    rule::host_ready(loaded, joining, quiet, alive, held)
}

/// This game's own player is loaded: wired, and at entry status 4 in the player set (None: no WorldChrMan).
fn host_loaded() -> Option<bool> {
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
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
    })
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

fn edge_line(load: u32, line: impl FnOnce() -> String) {
    say(&EDGE_LINES, "distance edge", load, line);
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
