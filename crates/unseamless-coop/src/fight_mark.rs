//! A visitor inside a started boss fight is marked as in it, however it got in
//! (docs/plans/2026-12-28/06-the-guest-is-marked-as-in-the-boss-fight.md, PORT item 191; the pure decisions are
//! `unseamless_core::fight_mark`). Owner: "Godrick still ignored the guest."
//!
//! Static analysis of 2.7.2.0 (read-only):
//! - the AI of 20 bosses (list `0x142A055C0`) sees marked players only (AI +0xD9C1, `0x1402C2EA4`): at every update of a
//!   target entry (`0x14033997E`-`0x1403399FC`) another player's character without SpEffect 4260 is erased, hit or not;
//! - 4260 has one giver, the tail of `CSWorldAiManagerImp::Update` (`0x14037ED9A`-`0x14037EECB`): a visitor's own game, while
//!   the "entered" flag of one of these bosses is on (the same list at `0x142A28940`), gives it to its own player and sends it;
//! - that flag is the last step of the visitor's boss fog (9005801, X16, or a copy with a number of its own), after its action
//!   button. `guest_boss_fog_first` takes the guest through the owner's fog, which has no such step.
//!
//! Every frame in a session, on the game thread, for the gates whose visitor's fog runs here (solo_feel reads it at its own
//! question; nothing is listed):
//! - each living player is followed at the gate (the game's own region test on the strip X8, its side of the fog, the boss);
//! - on a guest in the started fight the "entered" flag is set ([`crate::flag_sync::set_temp`]: this game only, no packet), and
//!   the game does the rest: the mark, its packet, the boss music, the scripts' visitor branches. It goes when this player dies
//!   or when it was left over. The flag says "this game's own player entered", so it is never shared either ([`own_flag`]);
//! - on the game that runs such a boss, another player's copy in the fight that lacks the mark for 1 s gets it by the game's own
//!   apply, not sent: a copy built again in the fight, a lost packet, a partner on an older build, and on a guest the host's;
//! - the host's boss starts ask who is in the fight behind their region ([`in_fight`], boss_start.rs, `boss_start_any_player`).
//!
//! Live switches `fight_entered_step`, `fight_copy_mark`. No hook. Nothing but numbers is kept across frames: a copy's address
//! is compared, never followed.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{ChrIns, WorldChrMan};
use fromsoftware_shared::Subclass;
use unseamless_core::diagnostics::peer_tag;
use unseamless_core::fight_mark::{self as rule, CopyStep, CopyView, EnteredView, Gate, Look, Presence, Spot};

use crate::boss_start::OWN;

/// `void(ChrIns*, effect id, do not send)`; with "do not send" it is applied here at once, whoever's character it is
/// (`0x1403E8F10` -> `0x1403FB0A0`).
const APPLY_EFFECT_OFFSET: usize = 0x1_403e_8dc0 - 0x1_4000_0000;
const APPLY_EFFECT_PROLOGUE: [u8; 16] = [0x48, 0x8B, 0xC4, 0x48, 0x89, 0x58, 0x08, 0x48, 0x89, 0x70, 0x10, 0x57, 0x48, 0x81, 0xEC, 0xC0];
/// The giver's call: `xor r8d, r8d; mov edx, 4260; mov rcx, r14`.
const MARK_GIVER_OFFSET: usize = 0x1_4037_eec0 - 0x1_4000_0000;
const MARK_GIVER_PROLOGUE: [u8; 11] = [0x45, 0x33, 0xC0, 0xBA, 0xA4, 0x10, 0x00, 0x00, 0x49, 0x8B, 0xCE];
/// The giver's `lea rsi, [the boss list]`.
const MARK_LIST_LOAD_OFFSET: usize = 0x1_4037_ee21 - 0x1_4000_0000;
const MARK_LIST_LOAD_PROLOGUE: [u8; 7] = [0x48, 0x8D, 0x35, 0x18, 0x9B, 0x6A, 0x02];
const MARK_LIST_OFFSET: usize = 0x1_42a2_8940 - 0x1_4000_0000;
const MARK_LIST_LEN: usize = 20;
/// The AI's set-up: `mov byte [rdi+0xD9C1], 1` for a boss of the list.
const MARK_SETUP_OFFSET: usize = 0x1_402c_2ea4 - 0x1_4000_0000;
const MARK_SETUP_PROLOGUE: [u8; 7] = [0xC6, 0x87, 0xC1, 0xD9, 0x00, 0x00, 0x01];
/// What the target update asks: `movzx eax, byte [rcx+0xD9C1]; ret`.
const MARK_ANSWER_OFFSET: usize = 0x1_402c_4970 - 0x1_4000_0000;
const MARK_ANSWER_PROLOGUE: [u8; 8] = [0x0F, 0xB6, 0x81, 0xC1, 0xD9, 0x00, 0x00, 0xC3];
/// The target update's test of 4260 on another player's character, before the erase.
const MARK_ERASE_OFFSET: usize = 0x1_4033_99e3 - 0x1_4000_0000;
const MARK_ERASE_PROLOGUE: [u8; 18] =
    [0x84, 0xC0, 0x74, 0x1A, 0x48, 0x8B, 0x07, 0xBA, 0xA4, 0x10, 0x00, 0x00, 0x48, 0x8B, 0xCF, 0xFF, 0x50, 0x48];

/// A character's effects: `[chr+0x178]`, its first entry at +8; an entry's id at +8, the next one at +0x30.
const CHR_EFFECTS: usize = std::mem::offset_of!(ChrIns, special_effect);
const EFFECTS_HEAD: usize = 0x8;
const EFFECT_ID: usize = 0x8;
const EFFECT_NEXT: usize = 0x30;
/// A character carries a few dozen.
const EFFECTS_MAX: usize = 1024;
const CHR_HANDLE: usize = std::mem::offset_of!(ChrIns, field_ins_handle);

/// A gate with nobody this close (across the ground) is looked at this often, else every frame.
const LOOK_NEAR: f32 = 60.0;
const LOOK_FAR_EVERY: Duration = Duration::from_millis(250);
/// The game is asked for the strip within this distance of its middle (the widest is 35 m).
const STRIP_REACH: f32 = 40.0;
/// The bosses are looked up again this often while the fight is on.
const BOSSES_EVERY: Duration = Duration::from_secs(1);
/// Another player keeps its place in the fight this long while its copy is missing or not drawn (it is built again, it moves
/// far off); longer, and it has to be seen in the fight again.
const COPY_GONE: Duration = Duration::from_secs(5);
/// The game gives the mark on its next AI update; not on after this long is worth a warning.
const OWN_MARK_LATE: Duration = Duration::from_secs(3);
/// Gates kept a load (a load holds a few dozen fogs at most) and flags known as this game's own.
const GATES_MAX: usize = 256;
const LINES_MAX: u32 = 400;

static BASE: AtomicUsize = AtomicUsize::new(0);
/// The mark's bytes read as expected: the copies may be marked.
static COPY_OK: AtomicBool = AtomicBool::new(false);
/// The exe's boss list (empty: not read).
static LISTED: Mutex<Vec<u32>> = Mutex::new(Vec::new());
/// The gates asked about in this load (load, gates), from the script thread.
static ASKED: Mutex<(u32, Vec<Gate>)> = Mutex::new((0, Vec::new()));
/// The "entered" flags of the session's gates ([`own_flag`]).
static OWN_FLAGS: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static STATE: Mutex<Option<State>> = Mutex::new(None);
static LINES: AtomicU32 = AtomicU32::new(0);

/// A living or fallen boss of a gate, at the last look.
#[derive(Clone, Copy, Debug)]
struct Boss {
    place: Option<[f32; 3]>,
    alive: bool,
    /// Its AI runs on this game and sees marked players only.
    marked_only: bool,
}

/// This guest's own mark after the flag came on.
#[derive(Clone, Copy, Debug)]
struct OwnMark {
    flag_on: Instant,
    said: bool,
}

struct AtGate {
    gate: Gate,
    next: Option<Instant>,
    started: bool,
    own: Presence,
    /// The other players by Steam id (a copy built again is the same player).
    others: Vec<Other>,
    bosses: Vec<Boss>,
    bosses_at: Option<Instant>,
    sets: u32,
    mark: Option<OwnMark>,
}

impl AtGate {
    fn new(gate: Gate) -> Self {
        AtGate { gate, next: None, started: false, own: Presence::default(), others: Vec::new(), bosses: Vec::new(), bosses_at: None, sets: 0, mark: None }
    }

    fn marked_only(&self) -> bool {
        self.bosses.iter().any(|b| b.alive && b.marked_only)
    }
}

/// Another player at a gate.
struct Other {
    steam: u64,
    /// When its copy was last read.
    seen: Instant,
    at: Presence,
}

/// One copy object: its address and handle (compared only).
struct Marked {
    chr: usize,
    handle: u64,
    lacking: Option<Instant>,
    tries: u32,
    gave_up: bool,
}

#[derive(Default)]
struct State {
    load: u32,
    gates: Vec<AtGate>,
    /// Entered flags that were on before a load or before the fight started over.
    left_over: Vec<u32>,
    copies: Vec<Marked>,
}

fn field<T: Copy + Default>(at: usize, offset: usize) -> T {
    crate::patch::field::<T>(at, offset)
}

fn line(text: impl FnOnce() -> String) {
    if crate::door_watch::take_line(&LINES, LINES_MAX, "fight_mark: lines") {
        log::info!("fight_mark: {}", text());
    }
}

/// Check the code this rests on (no hook).
pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let differ = |checks: &[(&'static str, usize, &[u8])]| -> Vec<&'static str> {
        checks.iter().filter(|(_, at, bytes)| !crate::door_watch::code_matches(base + at, bytes)).map(|c| c.0).collect()
    };
    let giver = differ(&[("the giver", MARK_GIVER_OFFSET, &MARK_GIVER_PROLOGUE), ("the giver's boss list", MARK_LIST_LOAD_OFFSET, &MARK_LIST_LOAD_PROLOGUE)]);
    if giver.is_empty() {
        let list: Vec<u32> = (0..MARK_LIST_LEN).map(|i| field::<u32>(base, MARK_LIST_OFFSET + i * 4)).collect();
        log::info!("fight_mark: {} bosses see marked players only", list.len());
        if let Ok(mut listed) = LISTED.lock() {
            *listed = list;
        }
    } else {
        log::warn!("fight_mark: {} differ(s) - a guest let in first still sets its entered flag, but its own game may not mark it", giver.join(", "));
    }
    let copy = differ(&[
        ("the effect apply", APPLY_EFFECT_OFFSET, &APPLY_EFFECT_PROLOGUE),
        ("the AI's set-up", MARK_SETUP_OFFSET, &MARK_SETUP_PROLOGUE),
        ("the AI's answer", MARK_ANSWER_OFFSET, &MARK_ANSWER_PROLOGUE),
        ("the target update's test", MARK_ERASE_OFFSET, &MARK_ERASE_PROLOGUE),
    ]);
    COPY_OK.store(copy.is_empty(), Ordering::Relaxed);
    if !copy.is_empty() {
        log::warn!("fight_mark: {} differ(s) - the copies are not marked here", copy.join(", "));
    }
}

/// A cooperator fog of this load asked its question (solo_feel, the script thread; never waits: it asks again next frame).
pub(crate) fn asked(gate: Gate) {
    // The scripts start inside a load, before it is counted: their first question belongs to the world that is about to be up.
    let load = crate::world_load::seq() + u32::from(!crate::world_load::active());
    let Ok(mut asked) = ASKED.try_lock() else { return };
    if asked.0 != load {
        *asked = (load, Vec::new());
    }
    if asked.1.contains(&gate) || asked.1.len() >= GATES_MAX {
        return;
    }
    asked.1.push(gate);
    note_own_flag(gate.entered);
}

/// A visitor's own script turns this flag on: each game sets its own ([`own_flag`]).
pub(crate) fn note_own_flag(flag: u32) {
    if let Ok(mut own) = OWN_FLAGS.lock()
        && !own.contains(&flag)
    {
        own.push(flag);
    }
}

/// Whether `id` says "this game's own player entered the fight": every game sets its own, none is shared (flag_sync, any
/// thread).
pub(crate) fn own_flag(id: u32) -> bool {
    id >= 10_000_000
        && id / 1000 % 10 == 2
        && crate::solo_rules::live_fight_entered_step()
        && OWN_FLAGS.lock().is_ok_and(|own| own.contains(&id))
}

/// Whether another player is in a started fight here, as followed at the gate with the strip `region` (None: at any gate).
/// None: not known now (the lock is busy; the script thread never waits).
pub(crate) fn in_fight(steam: u64, region: Option<u32>) -> Option<bool> {
    let guard = STATE.try_lock().ok()?;
    let Some(st) = guard.as_ref().filter(|st| st.load == crate::world_load::seq()) else { return Some(false) };
    let there = |g: &AtGate| region.is_none_or(|r| g.gate.region == r) && g.others.iter().any(|o| o.steam == steam && o.at.inside());
    Some(st.gates.iter().any(there))
}

/// Whether a character carries the mark (reads only).
fn has_mark(chr: usize) -> bool {
    let mut entry = field::<usize>(field::<usize>(chr, CHR_EFFECTS), EFFECTS_HEAD);
    for _ in 0..EFFECTS_MAX {
        if entry < 0x10000 {
            return false;
        }
        if field::<i32>(entry, EFFECT_ID) == rule::MARK_EFFECT {
            return true;
        }
        entry = field::<usize>(entry, EFFECT_NEXT);
    }
    false
}

/// boss_watch's word for a copy of this frame: `no`, `yes (by the game)` or `yes (by us)`.
pub(crate) fn marked_by(copy: usize) -> &'static str {
    if !has_mark(copy) {
        return "no";
    }
    let handle = field::<u64>(copy, CHR_HANDLE);
    let ours = STATE.try_lock().is_ok_and(|s| s.as_ref().is_some_and(|s| s.copies.iter().any(|c| c.chr == copy && c.handle == handle && c.tries > 0)));
    if ours { "yes (by us)" } else { "yes (by the game)" }
}

/// Every frame on the game thread, before boss_watch's tick.
pub fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(frame));
}

fn frame() {
    let (step, mark) = (crate::solo_rules::live_fight_entered_step(), crate::solo_rules::live_fight_copy_mark() && COPY_OK.load(Ordering::Relaxed));
    let starts = crate::solo_rules::live_boss_start_any_player();
    let Ok(mut guard) = STATE.try_lock() else { return };
    if !(step || mark || starts) || !crate::boss_rules::in_session_now() {
        if guard.take().is_some() {
            let _ = OWN_FLAGS.lock().map(|mut own| own.clear());
            let _ = ASKED.lock().map(|mut asked| asked.1.clear());
        }
        return;
    }
    // A guest's own reload, or the way in or out: what is known is kept until the world is there again.
    let Some(host) = crate::party_view::is_host() else { return };
    if crate::join_speed::loading() || crate::join_speed::in_load() || !crate::world_load::active() || crate::instant_join::busy() {
        return;
    }
    let st = guard.get_or_insert_with(State::default);
    let load = crate::world_load::seq();
    if st.load != load {
        st.load = load;
        let on = |g: &AtGate| crate::flag_sync::read_flag(g.gate.entered) == Some(true);
        let left: Vec<u32> = st.gates.iter().filter(|g| on(g)).map(|g| g.gate.entered).collect();
        st.left_over.extend(left);
        st.gates.clear();
        st.copies.clear();
    }
    if let Ok(asked) = ASKED.try_lock()
        && asked.0 == load
    {
        for gate in &asked.1 {
            if !st.gates.iter().any(|g| g.gate == *gate) {
                st.gates.push(AtGate::new(*gate));
            }
        }
    }
    let now = Instant::now();
    // This guest's own part of it; a host has no entered flag of its own.
    let guest = step && !host;
    let stands = crate::solo_rules::player_alive().map(|alive| alive && !crate::boss_rules::held());
    if guest {
        orphans(st, stands);
    }
    if !st.gates.iter().any(|g| g.next.is_none_or(|t| now >= t)) {
        return;
    }
    let own = guest.then(own_body).flatten();
    let copies = if mark || (starts && host) { crate::boss_start::copy_list() } else { Vec::new() };
    let State { gates, left_over, .. } = st;
    for g in gates.iter_mut().filter(|g| g.next.is_none_or(|t| now >= t)) {
        at_gate(g, left_over, &Players { guest, own, stands, copies: &copies }, now);
    }
    if mark {
        mark_copies(st, &copies, now);
    }
}

/// The players of this frame.
struct Players<'a> {
    guest: bool,
    own: Option<usize>,
    stands: Option<bool>,
    copies: &'a [(usize, u64, bool)],
}

/// This game's own player when it is active.
fn own_body() -> Option<usize> {
    crate::sdk::with_instance::<WorldChrMan, _>(|w| {
        w.main_player.as_ref().filter(|p| p.superclass().chr_flags1c8.is_active()).map(|p| p.as_ptr() as usize)
    })
    .flatten()
}

/// Flags left on whose gate does not run in this load (its boss is beaten): off, this player is in no such fight.
fn orphans(st: &mut State, stands: Option<bool>) {
    let State { gates, left_over, .. } = st;
    left_over.retain(|flag| {
        if gates.iter().any(|g| g.gate.entered == *flag) {
            return true;
        }
        match crate::flag_sync::read_flag(*flag) {
            Some(true) => {
                let view = EnteredView { defeated: false, started: false, on: true, stands, inside: false, left_over: true, sets: 0 };
                !(rule::entered_step(view) == Some(false) && end_flag(*flag, "left over"))
            }
            Some(false) => false,
            None => true,
        }
    });
}

/// Turn an entered flag off here (false: not writable now).
fn end_flag(flag: u32, why: &str) -> bool {
    let done = crate::flag_sync::set_temp(flag, false);
    if done {
        line(|| format!("entered flag {flag} cleared ({why})"));
    }
    done
}

fn at_gate(g: &mut AtGate, left_over: &mut Vec<u32>, players: &Players, now: Instant) {
    g.next = Some(now + LOOK_FAR_EVERY);
    let read = crate::flag_sync::read_flag;
    let (Some(defeated), Some(x12), Some(on)) = (read(g.gate.defeat), read(g.gate.started), read(g.gate.entered)) else { return };
    let started = x12 && !defeated;
    if g.started && !started && !defeated && on && !left_over.contains(&g.gate.entered) {
        // The fight starts over (a reset with no load).
        left_over.push(g.gate.entered);
    }
    g.started = started;
    if !started {
        g.sets = 0;
        g.bosses.clear();
        g.bosses_at = None;
    } else if g.bosses_at.is_none_or(|t| now.saturating_duration_since(t) >= BOSSES_EVERY) {
        g.bosses_at = Some(now);
        g.bosses = bosses(&g.gate);
    }
    if defeated {
        g.own = Presence::default();
        g.others.clear();
    } else if let Some(strip) = crate::party_view::entity_place(g.gate.region) {
        follow(g, strip, players, now);
    } else if players.stands == Some(false) {
        g.own = Presence::default();
    }
    if players.guest {
        own_flag_step(g, left_over, players, EnteredView { defeated, started, on, stands: players.stands, inside: g.own.inside(), left_over: false, sets: g.sets }, now);
    }
}

/// Look at every player at this gate.
fn follow(g: &mut AtGate, strip: [f32; 3], players: &Players, now: Instant) {
    // Without the fog's place only the strip itself says something.
    let fog = crate::party_view::entity_place(g.gate.fog);
    let mut near = false;
    let mut look = |k: usize, chr: usize| -> Look {
        let Ok(at) = crate::boss_start::copy_position(k, chr) else {
            near = true;
            return Look::Unread;
        };
        let gate_away = rule::across(at, strip);
        near |= gate_away <= LOOK_NEAR;
        let in_strip = if gate_away <= STRIP_REACH { crate::boss_start::in_region(k, chr, g.gate.region) } else { Ok(false) };
        let Ok(in_strip) = in_strip else { return Look::Unread };
        let by_boss = g.bosses.iter().any(|b| b.alive && b.place.is_some_and(|p| rule::by_boss(at, p)));
        Look::At(Spot { in_strip, past_fog: fog.and_then(|fog| rule::past_fog(at, fog, strip)), gate_away, by_boss })
    };
    if players.guest {
        let seen = match (players.stands, players.own) {
            (Some(true), Some(chr)) => look(OWN, chr),
            (Some(false), _) => Look::Gone,
            _ => Look::Unread,
        };
        g.own.step(g.started, seen, now);
    }
    for (k, &(chr, steam, alive)) in players.copies.iter().enumerate() {
        let seen = match alive {
            true if crate::party_view::stands_here(chr) => look(k, chr),
            true => Look::Gone,
            false if crate::boss_watch::hp_left(chr) == Some(false) => Look::Gone,
            // Not wired or not drawn now.
            false => continue,
        };
        let i = g.others.iter().position(|o| o.steam == steam).unwrap_or_else(|| {
            g.others.push(Other { steam, seen: now, at: Presence::default() });
            g.others.len() - 1
        });
        let o = &mut g.others[i];
        o.seen = now;
        let before = o.at.inside();
        if o.at.step(g.started, seen, now) && !before {
            line(|| format!("{} is in fight {} (region {})", peer_tag(steam), g.gate.defeat, g.gate.region));
        }
    }
    g.others.retain(|o| now.saturating_duration_since(o.seen) < COPY_GONE);
    if near {
        g.next = None;
    }
}

/// The bosses of a gate's fight as this game has them.
fn bosses(gate: &Gate) -> Vec<Boss> {
    let listed = LISTED.lock().map(|l| l.clone()).unwrap_or_default();
    let mut found: Vec<(u32, usize)> = Vec::new();
    let _ = crate::boss_start::find_entity(|c| {
        if rule::boss_of(gate, c.event_entity_id, &listed) {
            found.push((c.event_entity_id, std::ptr::from_ref(c) as usize));
        }
        None::<()>
    });
    found
        .into_iter()
        .map(|(entity, chr)| Boss {
            place: crate::party_view::entity_place(entity),
            alive: crate::boss_watch::hp_left(chr) == Some(true),
            marked_only: crate::boss_watch::marked_players_only(chr) == Some(true),
        })
        .collect()
}

/// The skipped step of this guest's fog script, and its end.
fn own_flag_step(g: &mut AtGate, left_over: &mut Vec<u32>, players: &Players, view: EnteredView, now: Instant) {
    let Gate { defeat, region, entered, .. } = g.gate;
    let view = EnteredView { left_over: left_over.contains(&entered), ..view };
    let mut on = view.on;
    match rule::entered_step(view) {
        Some(true) if crate::flag_sync::set_temp(entered, true) => {
            on = crate::flag_sync::read_flag(entered) == Some(true);
            g.sets += 1;
            if on {
                line(|| format!("inside fight {defeat} (region {region}) - entered flag {entered} set"));
            }
        }
        Some(false) => {
            let why = if view.stands == Some(false) { "this player is down" } else { "left over, this player is outside" };
            on = !end_flag(entered, why);
        }
        _ => {}
    }
    if !on || view.inside {
        left_over.retain(|f| *f != entered);
    }
    if !on {
        g.mark = None;
        return;
    }
    // The game gives its own player the mark on its next AI update, for a boss of its list (nothing to say for the others).
    let mark = g.mark.get_or_insert_with(|| OwnMark {
        flag_on: now,
        said: !LISTED.lock().is_ok_and(|l| l.iter().any(|b| rule::mark_flag(*b) == entered)),
    });
    let Some(own) = players.own.filter(|_| !mark.said) else { return };
    let late = now.saturating_duration_since(mark.flag_on);
    if has_mark(own) {
        mark.said = true;
        line(|| format!("own effect {} on after {} ms (fight {defeat})", rule::MARK_EFFECT, late.as_millis()));
    } else if late >= OWN_MARK_LATE {
        mark.said = true;
        log::warn!("fight_mark: own effect {} not on {} ms after the entered flag {entered}", rule::MARK_EFFECT, late.as_millis());
    }
}

/// Give the mark to the copies that lack it, where a boss that needs it runs on this game.
fn mark_copies(st: &mut State, copies: &[(usize, u64, bool)], now: Instant) {
    let State { gates, copies: known, .. } = st;
    if !gates.iter().any(AtGate::marked_only) {
        return;
    }
    for &(chr, steam, alive) in copies {
        if !alive {
            continue;
        }
        let needed = gates.iter().any(|g| g.marked_only() && g.others.iter().any(|o| o.steam == steam && o.at.inside()));
        let handle = field::<u64>(chr, CHR_HANDLE);
        let i = known.iter().position(|c| c.chr == chr && c.handle == handle).unwrap_or_else(|| {
            known.push(Marked { chr, handle, lacking: None, tries: 0, gave_up: false });
            known.len() - 1
        });
        let c = &mut known[i];
        let since = c.lacking.map_or(Duration::ZERO, |t| now.saturating_duration_since(t));
        match rule::copy_due(CopyView { needed, marked: has_mark(chr), lacking: since, tries: c.tries }) {
            CopyStep::Fine => c.lacking = None,
            CopyStep::Wait => c.lacking = c.lacking.or(Some(now)),
            CopyStep::Mark => {
                c.lacking = Some(now);
                c.tries += 1;
                let base = BASE.load(Ordering::Relaxed);
                // SAFETY: the game's own apply (byte-checked at install) on a player's copy read alive, wired and at the
                // in-world status this frame, on the game thread, with "do not send".
                unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, i32, u8)>(base + APPLY_EFFECT_OFFSET)(chr, rule::MARK_EFFECT, 1) };
                let took = if has_mark(chr) { "marked" } else { "asked to be marked" };
                line(|| format!("copy {} {took} (by us, try {})", peer_tag(steam), c.tries));
            }
            CopyStep::GiveUp if !c.gave_up => {
                c.gave_up = true;
                log::warn!("fight_mark: copy {} still without the mark after {} tries - the boss does not see it", peer_tag(steam), c.tries);
            }
            CopyStep::GiveUp => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The giver's list load names the list, and its call gives the effect the rule looks for.
    #[test]
    fn the_giver_reads_the_list_and_gives_the_mark() {
        let p = MARK_LIST_LOAD_PROLOGUE;
        let rel = i32::from_le_bytes([p[3], p[4], p[5], p[6]]);
        assert_eq!((MARK_LIST_LOAD_OFFSET + 7).wrapping_add_signed(rel as isize), MARK_LIST_OFFSET);
        let p = MARK_GIVER_PROLOGUE;
        assert_eq!(i32::from_le_bytes([p[4], p[5], p[6], p[7]]), rule::MARK_EFFECT);
        let p = MARK_ERASE_PROLOGUE;
        assert_eq!(i32::from_le_bytes([p[8], p[9], p[10], p[11]]), rule::MARK_EFFECT);
        assert_eq!(CHR_EFFECTS, 0x178);
    }

    /// The effects of a character, as the game's own list reads.
    #[test]
    fn the_mark_is_found_in_the_effect_list() {
        let second = [0u64, rule::MARK_EFFECT as u64, 0, 0, 0, 0, 0];
        let mut first = [0u64, 4250, 0, 0, 0, 0, second.as_ptr() as u64];
        let mut list = [0u64, first.as_ptr() as u64];
        let mut chr = vec![0u64; CHR_EFFECTS / 8 + 1];
        let at = |c: &Vec<u64>| c.as_ptr() as usize;
        assert!(!has_mark(0) && !has_mark(at(&chr)), "no list");
        chr[CHR_EFFECTS / 8] = list.as_mut_ptr() as u64;
        assert!(has_mark(at(&chr)));
        // SAFETY: the test's own array, written through the pointer the list holds.
        unsafe { first.as_mut_ptr().add(6).write_volatile(0) };
        assert!(!has_mark(at(&chr)), "4250 is another effect");
    }

    /// A boss start asks for the walker it no longer finds in the strip: in the fight of that gate, in this load.
    #[test]
    fn a_boss_start_finds_who_is_in_the_fight() {
        assert_eq!(in_fight(7, Some(10_002_800)), Some(false), "nobody followed");
        let gate = Gate { defeat: 10_000_800, fog: 10_001_800, region: 10_002_800, started: 10_002_805, entered: 10_002_806 };
        let (now, mut at) = (Instant::now(), Presence::default());
        at.step(true, Look::At(Spot { in_strip: true, past_fog: Some(true), gate_away: 1.0, by_boss: false }), now);
        let load = crate::world_load::seq();
        let gates = vec![AtGate { others: vec![Other { steam: 7, seen: now, at }], ..AtGate::new(gate) }];
        *STATE.lock().unwrap() = Some(State { load, gates, ..State::default() });
        assert_eq!((in_fight(7, Some(10_002_800)), in_fight(7, None)), (Some(true), Some(true)));
        assert_eq!((in_fight(7, Some(10_002_850)), in_fight(8, None)), (Some(false), Some(false)), "Margit's gate, another player");
        *STATE.lock().unwrap() = Some(State { load: load.wrapping_add(1), ..State::default() });
        assert_eq!(in_fight(7, None), Some(false), "followed in another load");
        *STATE.lock().unwrap() = None;
    }

    #[test]
    fn an_entered_flag_is_known_by_its_gate() {
        assert!(!own_flag(10_002_806), "no gate asked yet");
        assert!(!own_flag(10_000_800) && !own_flag(4_260));
    }
}
