//! Fork (2026-12-06, docs/plans/2026-12-06/12-grace-after-leave-probe.md): log only. Owner (test 7): "The guest is
//! unable to touch the grace after pressing f10 to leave the game. This is fixed by the guest opening the map and
//! teleporting to the grace, causing the prompt to reappear after they reload."
//!
//! After build 21's in-place leave (instant_leave.rs) the flags and events were back home, but no grace talk question
//! ran until a map travel's load, and every grace log was off outside a session, so the gate that refused the prompt is
//! unknown. For [`ARM_FOR`] after an in-place leave ([`Arm::Leave`], at instant_leave's switch) and after each own-world
//! load end ([`Arm::Load`], world_load.rs: the control), never in a session, this module writes:
//! - the grace talk questions (env 37 usable, env 38 level) of the talk scripts that ask them, and those scripts' env 56
//!   (the button), with their answers and the script's env +0x21 / +0x22 (solo_rules' talk dispatcher hook);
//! - every bonfire condition object the game checks (`check_condition` `0x1405AB070`, solo_rules' grace hook), per
//!   object: its asset handle (+0x28), level (+0x30), +0x34 and the three refusal bytes (+0x3C other, +0x3D asset not
//!   resolved, +0x3E enemy near);
//! - once a second: the condition objects checked per grace in the last 2 s, the grace's item in this save's grace
//!   list (+0x10 / +0x11 / +0x12), flags 200-202 and the graces' own flags, and the player's button gate (the inputs of
//!   `0x1403F2D30`, read directly).
//!
//! Each on change; at most [`ARM_LINES`] lines an arm ([`ARM_TALK_LINES`] of them talk lines) and [`RUN_LINES`] a run,
//! each cap with one line. No write. The only game calls are the event-flag getter (`flag_sync::read_flag`, byte-
//! checked by flag_sync) for flags 200-202 and the reported graces' flags once a second, and, out of a session while
//! armed, each talk question's own id getter, which the dispatcher has just called on it (solo_rules' talk hook). The
//! grace list and the button gate are read, not called (the list is walked read-only rather than through the game's
//! lookup, which moves the found item to the front). Graces are remembered from the checks and talk questions while
//! the switch is on (also in a session), so the graces of the session are reported after the leave even if nothing
//! checks them any more; all [`GRACES_KEPT`] are reported, and a grace a talk question asked about is never crowded out
//! by graces only checked. Live switch `leave_watch` (on); off: no arm, none of the arm's lines (the one install line
//! `leave_watch: ready ...` is written before the switch file is read).
//!
//! Static analysis of 2.7.2.0 (read-only; docs/PORT-2.7.2.0.md item 118):
//! - `0x1403F2D30(chr)` (no call, no write): closed (1) when bit 0 of the character's set entry flags
//!   (`[chr+0x10]+0xA`) is set, or the entry's status (`+8`) is not 4, or entry bit 1 or bit 2 is set while bit 0 at
//!   `[[chr+0x58]+0xC8]+0x24` is clear, or `chr+0x1CA` bit 0 is set; else open (0). The talk dispatcher asks it for the
//!   talking character (`0x140EA58CC`) and env 19's setter `0x140EA8610` stores it at `[env+0x22]`.
//! - Env 37 (`0x1401C9BC0`) and env 38 (`0x1401C9AC0`) take `rcx` = a pointer to the talk's entity id (a local of the
//!   dispatcher filled by `0x140E9BD70`); r8 is not an argument. Both look the entity up in the bonfire database
//!   (`[[0x143D61EE0]+0x88]`, `0x1401CAAD0`, patched at boot to this save's list at +0x08) and answer the item's +0x11
//!   (usable) and +0x12 (level); `0x1401C9B50` answers +0x10.

use std::collections::{HashMap, HashSet};
use std::panic::catch_unwind;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{BonfireWarpParam, GameDataMan, SoloParamRepository, WorldChrMan, WorldChrManDbg};

use crate::solo_rules::{Live, live};

/// How long an arm lasts.
pub(crate) const ARM_FOR: Duration = Duration::from_secs(90);
/// Lines per arm (talk lines included), then one cap line.
pub(crate) const ARM_LINES: u32 = 400;
/// Talk lines per arm, then one cap line.
pub(crate) const ARM_TALK_LINES: u32 = 200;
/// Lines per run (every arm together, cap lines and arm lines included), through `door_watch::take_line`.
const RUN_LINES: u32 = 2000;
const RUN_CAP_NAME: &str = "leave_watch";
static RUN_COUNT: AtomicU32 = AtomicU32::new(0);
/// A condition object counts for its grace when it was checked this recently.
pub(crate) const CONDITION_WINDOW: Duration = Duration::from_secs(2);
/// The per-second report's period.
const REPORT_EVERY: Duration = Duration::from_secs(1);
/// Condition objects kept per arm (the least recently checked goes first).
const CONDITIONS_KEPT: usize = 64;
/// Graces remembered, every one of them reported once a second (review of spec 12: reporting only the most recent few
/// let the game's check order decide which graces showed).
pub(crate) const GRACES_KEPT: usize = 16;
/// Talk scripts that asked a grace question, kept per arm.
const SCRIPTS_KEPT: usize = 32;
/// Nodes walked in the grace list at most (the game has a few hundred graces).
const WALK_MAX: usize = 1024;
/// The key of the flags line in [`Watch::reported`] (no grace entity is 0).
const FLAGS_KEY: u32 = 0;

/// Landmark (not called): the button gate `0x1403F2D30` whole (85 bytes up to its last `ret`): its inputs are read
/// directly in [`button_gate`]'s order.
const BUTTON_GATE_OFFSET: usize = 0x1_403f_2d30 - 0x1_4000_0000;
const BUTTON_GATE_PROLOGUE: [u8; 85] = [
    0x48, 0x8B, 0x41, 0x10, 0x48, 0x8B, 0xD1, 0x44, 0x0F, 0xB6, 0x40, 0x0A, 0x41, 0xF6, 0xC0, 0x01, 0x75, 0x40, 0x80, 0x78,
    0x08, 0x04, 0x75, 0x3A, 0x41, 0xF6, 0xC0, 0x02, 0x74, 0x11, 0x48, 0x8B, 0x41, 0x58, 0x48, 0x8B, 0x88, 0xC8, 0x00, 0x00,
    0x00, 0xF6, 0x41, 0x24, 0x01, 0x74, 0x23, 0xF6, 0x82, 0xCA, 0x01, 0x00, 0x00, 0x01, 0x75, 0x1A, 0x41, 0xF6, 0xC0, 0x04,
    0x74, 0x11, 0x48, 0x8B, 0x42, 0x58, 0x48, 0x8B, 0x88, 0xC8, 0x00, 0x00, 0x00, 0xF6, 0x41, 0x24, 0x01, 0x74, 0x03, 0x32,
    0xC0, 0xC3, 0xB0, 0x01, 0xC3,
];
/// Landmark (not called): the grace lookup's list walk `0x1401CAAF9`..`0x1401CAB21` (this save's list at database
/// +0x08, its head node at list +0x08, a node's next at +0, its item at +0x10, the item's entity at +0x08). The boot
/// patch of the lookup's world-type call (`0x1401CAAE0`) lies before it.
const GRACE_WALK_OFFSET: usize = 0x1_401c_aaf9 - 0x1_4000_0000;
const GRACE_WALK_PROLOGUE: [u8; 40] = [
    0x4C, 0x8D, 0x53, 0x08, 0x4D, 0x85, 0xD2, 0x74, 0x27, 0x49, 0x8B, 0x42, 0x08, 0x48, 0x8B, 0x10, 0x4C, 0x8B, 0xCA, 0x48,
    0x3B, 0xD0, 0x74, 0x18, 0x49, 0x8B, 0x59, 0x10, 0x48, 0x85, 0xDB, 0x74, 0x07, 0x8B, 0x0F, 0x39, 0x4B, 0x08, 0x74, 0x15,
];

static BASE: AtomicUsize = AtomicUsize::new(0);
/// The landmarks at install: 1 = read as expected, 2 = differ (that part of the report says so), 0 = not installed.
static GATE_CODE: AtomicU8 = AtomicU8::new(0);
static WALK_CODE: AtomicU8 = AtomicU8::new(0);
/// An arm runs (the hooks' one-load gate).
static ARMED: AtomicBool = AtomicBool::new(false);
static WATCH: Mutex<Option<Watch>> = Mutex::new(None);
/// The entity the last grace talk query (env 37 / 38) asked about, set inside the talk question's own call
/// ([`on_grace_query`]) and taken by its line ([`on_talk`]); `u32::MAX`: none.
static QUERY_ENTITY: AtomicU32 = AtomicU32::new(u32::MAX);
/// Graces seen (checked or asked about), in the order first seen.
static GRACES: Mutex<Vec<Grace>> = Mutex::new(Vec::new());
/// The last grace remembered from a check and from a talk question (consecutive repeats skip the lock).
static LAST_CHECKED: AtomicU32 = AtomicU32::new(0);
static LAST_ASKED: AtomicU32 = AtomicU32::new(0);
/// The order of [`remember`] calls ([`Grace::seen`]).
static SEEN_SEQ: AtomicU64 = AtomicU64::new(0);

/// A remembered grace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Grace {
    pub entity: u32,
    /// When last checked or asked about ([`SEEN_SEQ`] order).
    pub seen: u64,
    /// A grace talk question (env 37 / 38) asked about it at least once: the player stood at it.
    pub asked: bool,
}

/// What armed the watch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Arm {
    /// instant_leave's switch home in place.
    Leave,
    /// The end of an own-world load (the control); in a session (docs/plans/2026-12-07c/05, `grace_gate_watch`) a load
    /// that was neither of the two below.
    Load,
    /// Docs/plans/2026-12-07c/05: in a session, the end of the load of this game's own death restart.
    DeathLoad,
    /// Same spec: in a session, the end of a living player's travel load.
    TravelLoad,
    /// Same spec: the session's end.
    SessionEnd,
}

impl Arm {
    fn name(self) -> &'static str {
        match self {
            Arm::Leave => "leave",
            Arm::Load => "load",
            Arm::DeathLoad => "death restart",
            Arm::TravelLoad => "travel",
            Arm::SessionEnd => "session end",
        }
    }
}

/// Whether an arm starts (pure): the switch on and this game in no session.
pub(crate) fn should_arm(switch_on: bool, in_session: bool) -> bool {
    switch_on && !in_session
}

/// Whether an arm made at `at` still runs at `now` (pure): [`ARM_FOR`] long, and never in a session or with the switch
/// off.
pub(crate) fn keep_armed(at: Instant, now: Instant, switch_on: bool, in_session: bool) -> bool {
    should_arm(switch_on, in_session) && now.saturating_duration_since(at) < ARM_FOR
}

/// A bonfire condition object's fields (`CSLuaEventConditionBonfire`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CondFields {
    pub asset: u64,
    pub level: u32,
    pub x34: u32,
    pub other: u8,
    pub no_asset: u8,
    pub enemy: u8,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Cond {
    pub ptr: usize,
    pub entity: u32,
    pub fields: CondFields,
    pub seen: Instant,
}

/// Note a check of condition `ptr` (pure): true when the object is new in this arm or its entity or fields changed.
/// At most [`CONDITIONS_KEPT`]; the least recently checked goes.
pub(crate) fn note_condition(list: &mut Vec<Cond>, ptr: usize, entity: u32, fields: CondFields, now: Instant) -> bool {
    if let Some(c) = list.iter_mut().find(|c| c.ptr == ptr) {
        let changed = c.entity != entity || c.fields != fields;
        c.entity = entity;
        c.fields = fields;
        c.seen = now;
        return changed;
    }
    if list.len() >= CONDITIONS_KEPT
        && let Some(oldest) = list.iter().enumerate().min_by_key(|(_, c)| c.seen).map(|(i, _)| i)
    {
        list.remove(oldest);
    }
    list.push(Cond { ptr, entity, fields, seen: now });
    true
}

/// The condition objects of `entity` (pure): (checked within [`CONDITION_WINDOW`] of `now`, seen in this arm).
pub(crate) fn condition_counts(list: &[Cond], entity: u32, now: Instant) -> (usize, usize) {
    let mine = list.iter().filter(|c| c.entity == entity);
    let live = mine.clone().filter(|c| now.saturating_duration_since(c.seen) < CONDITION_WINDOW).count();
    (live, mine.count())
}

/// The inputs of the button gate `0x1403F2D30` for one character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GateRead {
    /// The set entry's status (`[chr+0x10]+8`).
    pub status: u8,
    /// The set entry's flag bits (`[chr+0x10]+0xA`).
    pub flags: u8,
    /// Bit 0 at `[[chr+0x58]+0xC8]+0x24`, None when the module could not be read.
    pub module_bit: Option<bool>,
    /// `chr+0x1CA`.
    pub chr_1ca: u8,
}

/// The button gate's verdict (pure, the game function's order): Ok = open, Err(why) = closed (or unknown: the module bit
/// was needed and unreadable).
pub(crate) fn button_gate(g: GateRead) -> Result<(), String> {
    if g.flags & 1 != 0 {
        return Err("entry flags bit 0".into());
    }
    if g.status != 4 {
        return Err(format!("entry status {} (not 4)", g.status));
    }
    let module = |bit: u8| match g.module_bit {
        Some(true) => Ok(()),
        Some(false) => Err(format!("entry flags bit {bit} with module +0x24 bit 0 clear")),
        None => Err(format!("entry flags bit {bit}, module unreadable")),
    };
    if g.flags & 2 != 0 {
        module(1)?;
    }
    if g.chr_1ca & 1 != 0 {
        return Err("ChrIns+0x1CA bit 0".into());
    }
    if g.flags & 4 != 0 {
        module(2)?;
    }
    Ok(())
}

/// What one line of an arm does (pure).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Admit {
    Log,
    /// Write the arm's one cap line (of all lines, or of the talk lines) instead.
    Cap { talk: bool },
    Skip,
}

/// An arm's line budget.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Budget {
    lines: u32,
    talk: u32,
    cap_said: bool,
    talk_cap_said: bool,
}

impl Budget {
    /// Whether a line (a talk line when `talk`) is written (pure).
    pub(crate) fn admit(&mut self, talk: bool) -> Admit {
        if self.lines >= ARM_LINES {
            if self.cap_said {
                return Admit::Skip;
            }
            self.cap_said = true;
            return Admit::Cap { talk: false };
        }
        if talk && self.talk >= ARM_TALK_LINES {
            if self.talk_cap_said {
                return Admit::Skip;
            }
            self.talk_cap_said = true;
            return Admit::Cap { talk: true };
        }
        self.lines += 1;
        if talk {
            self.talk += 1;
        }
        Admit::Log
    }
}

/// An env 37 / 38 line's identity in an arm: (script, question, entity asked, answer, env+0x21, env+0x22). Env 56's
/// answer is carried in the line but is not part of the key: env 56 has its own line on change, and a new env 56 value
/// does not write the script's env 37 / 38 lines again (review of spec 12).
type TalkKey = (usize, u32, u32, i32, u8, u8);

/// The talk button's question id.
const BUTTON: u32 = 56;

struct Watch {
    arm: Arm,
    at: Instant,
    budget: Budget,
    conditions: Vec<Cond>,
    /// The last text of each per-second line (by grace entity; [`FLAGS_KEY`] for the flags line).
    reported: HashMap<u32, String>,
    talk_seen: HashSet<TalkKey>,
    /// Scripts that asked env 37 or 38 in this arm, with their last env 56 answer (`i32::MIN`: blocked by talk_sync).
    scripts: Vec<(usize, Option<i32>)>,
    last_report: Option<Instant>,
}

impl Watch {
    fn new(arm: Arm, at: Instant) -> Self {
        Self {
            arm,
            at,
            budget: Budget::default(),
            conditions: Vec::new(),
            reported: HashMap::new(),
            talk_seen: HashSet::new(),
            scripts: Vec::new(),
            last_report: None,
        }
    }

    fn prefix(&self, now: Instant) -> String {
        format!("leave_watch: +{} ms ({})", now.saturating_duration_since(self.at).as_millis(), self.arm.name())
    }

    /// One talk question seen (pure): `Some((key, env 56))` when it is a line (the key is remembered once the line is
    /// written, [`Watch::talk_written`]); `None` when it is not. Env 37 / 38: once per [`TalkKey`]. Env 56 (`answer`
    /// `i32::MIN` = blocked by talk_sync): only for a script that asked env 37 / 38 in this arm, and on change.
    pub(crate) fn talk_step(&mut self, script: usize, id: u32, entity: u32, answer: i32, env21: u8, env22: u8) -> Option<(TalkKey, Option<i32>)> {
        let at = self.scripts.iter().position(|(s, _)| *s == script);
        let env56 = if id == BUTTON {
            let i = at?;
            if self.scripts[i].1 == Some(answer) {
                return None;
            }
            self.scripts[i].1 = Some(answer);
            Some(answer)
        } else {
            match at {
                Some(i) => self.scripts[i].1,
                None => {
                    if self.scripts.len() >= SCRIPTS_KEPT {
                        self.scripts.remove(0);
                    }
                    self.scripts.push((script, None));
                    None
                }
            }
        };
        let key: TalkKey = (script, id, entity, answer, env21, env22);
        if id != BUTTON && self.talk_seen.contains(&key) {
            return None;
        }
        Some((key, env56))
    }

    /// An env 37 / 38 line of `key` was written: not again in this arm.
    fn talk_written(&mut self, key: TalkKey) {
        if key.1 != BUTTON {
            self.talk_seen.insert(key);
        }
    }

    /// Write `line` (after the prefix) inside the arm's and the run's caps.
    fn emit(&mut self, now: Instant, talk: bool, line: impl FnOnce() -> String) -> bool {
        match self.budget.admit(talk) {
            Admit::Skip => false,
            Admit::Cap { talk } => {
                if crate::door_watch::take_line(&RUN_COUNT, RUN_LINES, RUN_CAP_NAME) {
                    let (n, what) = if talk { (ARM_TALK_LINES, "talk lines") } else { (ARM_LINES, "lines") };
                    log::info!("{} {n} {what} in this arm; no more until the next arm", self.prefix(now));
                }
                false
            }
            Admit::Log => {
                if !crate::door_watch::take_line(&RUN_COUNT, RUN_LINES, RUN_CAP_NAME) {
                    return false;
                }
                log::info!("{} {}", self.prefix(now), line());
                true
            }
        }
    }

    /// Write a per-second line when its text changed.
    fn report(&mut self, now: Instant, key: u32, text: String) {
        if self.reported.get(&key) == Some(&text) {
            return;
        }
        if self.emit(now, false, || text.clone()) {
            self.reported.insert(key, text);
        }
    }
}

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects (checked pointers) or the mapped image.
    unsafe { (addr as *const T).read_volatile() }
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let check = |offset: usize, bytes: &[u8], flag: &AtomicU8, what: &str| {
        let ok = crate::patch::code_matches(base + offset, bytes);
        flag.store(if ok { 1 } else { 2 }, Ordering::Relaxed);
        if !ok {
            log::warn!("leave_watch: {what} at {:#x} does not read as expected; that part of the report is left out", base + offset);
        }
    };
    check(BUTTON_GATE_OFFSET, &BUTTON_GATE_PROLOGUE, &GATE_CODE, "the button gate");
    check(GRACE_WALK_OFFSET, &GRACE_WALK_PROLOGUE, &WALK_CODE, "the grace list walk");
    // docs/plans/2026-12-07c/05 (`grace_gate_watch`): the global disables' landmarks.
    check(BUTTON_DISABLES_OFFSET, &BUTTON_DISABLES_PROLOGUE, &DISABLES_CODE, "the action button's global disables");
    check(DIST_VIEW_GETTER_OFFSET, &DIST_VIEW_GETTER_PROLOGUE, &VIEW_CODE, "the dist view's disable getter");
    check(EVENT_MAN_GETTER_OFFSET, &EVENT_MAN_GETTER_PROLOGUE, &EVENT_CODE, "EventMan's disable getter");
    log::info!("leave_watch: ready (live switch leave_watch, log only)");
    log::info!(
        "grace_gate_clear: reserved, answered by kept_guest_prompts (the gate was the going-home button lock; docs/PORT-2.7.2.0.md items 130 and 187) - the switch reads {} and changes nothing",
        if crate::solo_rules::live_grace_gate_clear() { "on" } else { "off" }
    );
}

/// Whether an arm runs (one load).
pub(crate) fn armed() -> bool {
    ARMED.load(Ordering::Relaxed)
}

/// Arm for [`ARM_FOR`] (game thread): instant_leave's switch home ([`Arm::Leave`]) or an own-world load end
/// ([`Arm::Load`]). Nothing in a session or with the switch off. A new arm replaces a running one.
pub(crate) fn arm(why: Arm) {
    let _ = catch_unwind(|| arm_now(why));
}

fn arm_now(why: Arm) {
    if BASE.load(Ordering::Relaxed) == 0 {
        return;
    }
    // docs/plans/2026-12-07c/05 (`grace_gate_watch`): an own load end in a session arms the gate probe instead.
    if why == Arm::Load && crate::solo_rules::in_session() {
        gate_arm(why);
        return;
    }
    if !should_arm(live(Live::LeaveWatch), crate::solo_rules::in_session()) {
        return;
    }
    let now = Instant::now();
    let Ok(mut g) = WATCH.lock() else { return };
    // A running arm that a new one replaces ends with its own line too (review of spec 12).
    if let Some(old) = g.as_ref()
        && crate::door_watch::take_line(&RUN_COUNT, RUN_LINES, RUN_CAP_NAME)
    {
        log::info!("{} over (a new arm: {})", old.prefix(now), why.name());
    }
    let watch = Watch::new(why, now);
    let prefix = watch.prefix(now);
    *g = Some(watch);
    QUERY_ENTITY.store(u32::MAX, Ordering::Relaxed);
    ARMED.store(true, Ordering::Relaxed);
    drop(g);
    let graces = GRACES.lock().map(|g| g.iter().map(|e| e.entity.to_string()).collect::<Vec<_>>().join(" ")).unwrap_or_default();
    if crate::door_watch::take_line(&RUN_COUNT, RUN_LINES, RUN_CAP_NAME) {
        log::info!(
            "{prefix} armed for {} s (L{}; graces seen before: {})",
            ARM_FOR.as_secs(),
            crate::world_load::seq(),
            if graces.is_empty() { "none".into() } else { graces }
        );
    }
}

/// Remember a grace entity (at most [`GRACES_KEPT`]); `asked`: by a grace talk question (env 37 / 38).
fn remember(entity: u32, asked: bool) {
    if entity == 0 || entity == u32::MAX {
        return;
    }
    let last = if asked { &LAST_ASKED } else { &LAST_CHECKED };
    if last.swap(entity, Ordering::Relaxed) == entity {
        return;
    }
    let seq = SEEN_SEQ.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut list) = GRACES.try_lock() {
        remember_in(&mut list, entity, seq, asked);
    }
}

/// [`remember`] on the list (pure). A grace already there keeps its place (its `seen` and `asked` are updated), so the
/// order the game checks graces in does not decide which are kept. A new grace on a full list replaces the one seen
/// longest ago among those no talk question asked about (the oldest of all when every one was asked about).
pub(crate) fn remember_in(list: &mut Vec<Grace>, entity: u32, seq: u64, asked: bool) {
    if let Some(g) = list.iter_mut().find(|g| g.entity == entity) {
        g.seen = seq;
        g.asked |= asked;
        return;
    }
    if list.len() >= GRACES_KEPT {
        let oldest = |only_checked: bool| {
            list.iter().enumerate().filter(|(_, g)| !only_checked || !g.asked).min_by_key(|(_, g)| g.seen).map(|(i, _)| i)
        };
        if let Some(i) = oldest(true).or_else(|| oldest(false)) {
            list.remove(i);
        }
    }
    list.push(Grace { entity, seen: seq, asked });
}

/// From solo_rules' `check_condition` hook, after the game's check (switch on; any lobby state): the grace is
/// remembered; while armed the object's fields are logged on change.
pub(crate) fn on_grace_check(this: usize) {
    if this < 0x10000 {
        return;
    }
    let entity = peek::<u32>(this + 0x20);
    remember(entity, false);
    if !armed() {
        return;
    }
    let fields = CondFields {
        asset: peek::<u64>(this + 0x28),
        level: peek::<u32>(this + 0x30),
        x34: peek::<u32>(this + 0x34),
        other: peek::<u8>(this + 0x3c),
        no_asset: peek::<u8>(this + 0x3d),
        enemy: peek::<u8>(this + 0x3e),
    };
    let now = Instant::now();
    let Ok(mut g) = WATCH.try_lock() else { return };
    let Some(w) = g.as_mut() else { return };
    if note_condition(&mut w.conditions, this, entity, fields, now) {
        w.emit(now, false, || {
            format!(
                "grace {entity} condition {this:#x}: asset {:#x} level {} +0x34 {} flags {} {} {}",
                fields.asset, fields.level, fields.x34, fields.other, fields.no_asset, fields.enemy
            )
        });
    }
}

/// From solo_rules' env 37 / env 38 hooks (inside the talk question's own call): the entity asked about.
pub(crate) fn on_grace_query(entity: u32) {
    if gate_armed() {
        GATE_QUERY_ENTITY.store(entity, Ordering::Relaxed);
    }
    if !live(Live::LeaveWatch) {
        return;
    }
    remember(entity, true);
    if armed() {
        QUERY_ENTITY.store(entity, Ordering::Relaxed);
    }
}

/// From solo_rules' talk dispatcher hook out of a session while armed: a grace script's env 37 / 38 and its env 56.
/// `blocked`: env 56 was answered "no" by talk_sync (another player's talk) without the game's own test.
pub(crate) fn on_talk(script: usize, id: u32, answer: i32, env21: u8, env22: u8, blocked: bool) {
    if !matches!(id, 37 | 38 | BUTTON) {
        return;
    }
    let entity = if id == BUTTON { u32::MAX } else { QUERY_ENTITY.swap(u32::MAX, Ordering::Relaxed) };
    let answer = if id == BUTTON && blocked { i32::MIN } else { answer };
    let now = Instant::now();
    let Ok(mut g) = WATCH.try_lock() else { return };
    let Some(w) = g.as_mut() else { return };
    let Some((key, env56)) = w.talk_step(script, id, entity, answer, env21, env22) else { return };
    if w.emit(now, true, || talk_line(script, id, entity, answer, env21, env22, env56)) {
        w.talk_written(key);
    }
}

/// The talk line's text after the prefix (pure).
pub(crate) fn talk_line(script: usize, id: u32, entity: u32, answer: i32, env21: u8, env22: u8, env56: Option<i32>) -> String {
    let args = match (id, entity) {
        (56, _) => String::new(),
        (_, u32::MAX) => "entity ?".into(),
        (_, e) => format!("entity {e}"),
    };
    let answer = if id == 56 && answer == i32::MIN { "blocked (talk_sync: another player's talk)".to_string() } else { answer.to_string() };
    let env56 = match env56 {
        None => "not asked yet".to_string(),
        Some(i32::MIN) => "blocked (talk_sync: another player's talk)".to_string(),
        Some(v) => v.to_string(),
    };
    format!("talk ESD {script:#x} asked env {id}({args}) -> {answer}; env+0x21 {env21} +0x22 {env22}; env 56 -> {env56}")
}

/// Every frame on the game thread (solo_rules' tick): ends a run-out arm; once a second, outside a load, the report.
/// docs/plans/2026-12-07c/05: first the gate probe (the session-end arm, its press and its report).
pub(crate) fn tick() {
    let now = Instant::now();
    let in_session = crate::solo_rules::in_session();
    let _ = catch_unwind(|| gate_tick(now, in_session));
    if !armed() {
        return;
    }
    let switch_on = live(Live::LeaveWatch);
    let at = match WATCH.try_lock() {
        Ok(g) => match g.as_ref() {
            Some(w) => w.at,
            None => {
                ARMED.store(false, Ordering::Relaxed);
                return;
            }
        },
        Err(_) => return,
    };
    if !keep_armed(at, now, switch_on, in_session) {
        disarm(now, if in_session { "a session" } else if !switch_on { "switch off" } else { "its time ran out" });
        return;
    }
    if crate::join_speed::loading() || crate::join_speed::in_load() {
        return;
    }
    let due = WATCH.try_lock().ok().and_then(|g| g.as_ref().map(|w| w.last_report.is_none_or(|t| now.saturating_duration_since(t) >= REPORT_EVERY)));
    if due != Some(true) {
        return;
    }
    report(now);
}

fn disarm(now: Instant, why: &str) {
    ARMED.store(false, Ordering::Relaxed);
    QUERY_ENTITY.store(u32::MAX, Ordering::Relaxed);
    let Ok(mut g) = WATCH.lock() else { return };
    if let Some(w) = g.take()
        && crate::door_watch::take_line(&RUN_COUNT, RUN_LINES, RUN_CAP_NAME)
    {
        log::info!("{} over ({why})", w.prefix(now));
    }
}

/// The once-a-second lines: read first (no lock held), then written on change.
fn report(now: Instant) {
    let graces: Vec<u32> = GRACES.lock().map(|g| g.iter().map(|g| g.entity).collect()).unwrap_or_default();
    let database = crate::solo_rules::grace_database();
    let items: Vec<(u32, String)> = graces.iter().map(|e| (*e, item_text(database, *e))).collect();
    let flag = |f: u32| match crate::flag_sync::read_flag(f) {
        Some(true) => "1".to_string(),
        Some(false) => "0".to_string(),
        None => "?".to_string(),
    };
    let fixed = format!("flags 200 {} 201 {} 202 {}", flag(200), flag(201), flag(202));
    let grace_flags: Vec<String> = graces
        .iter()
        .map(|e| match crate::solo_rules::grace_flag(*e) {
            Some(f) => format!("{f} {}", flag(f)),
            None => format!("(grace {e}: no flag)"),
        })
        .collect();
    let gate = match gate_read() {
        Ok(g) => match button_gate(g) {
            Ok(()) => "open".to_string(),
            Err(why) => format!("closed ({why})"),
        },
        Err(why) => format!("unknown ({why})"),
    };
    let flags_line = format!(
        "{fixed}; grace flags {}; button gate {gate}",
        if grace_flags.is_empty() { "none (no grace seen)".to_string() } else { grace_flags.join(", ") }
    );
    let Ok(mut g) = WATCH.try_lock() else { return };
    let Some(w) = g.as_mut() else { return };
    w.last_report = Some(now);
    for (entity, item) in items {
        let (live, total) = condition_counts(&w.conditions, entity, now);
        w.report(
            now,
            entity,
            format!(
                "grace {entity}: {live} condition object(s) checked in the last {} s ({total} in this arm); database {item}",
                CONDITION_WINDOW.as_secs()
            ),
        );
    }
    w.report(now, FLAGS_KEY, flags_line);
}

/// The grace's item in this save's grace list: "+0x10 +0x11 +0x12", or why there is none.
fn item_text(database: Option<usize>, entity: u32) -> String {
    if WALK_CODE.load(Ordering::Relaxed) != 1 {
        return "? (the list walk does not read as expected)".into();
    }
    let Some(db) = database else { return "? (no grace list in this game right now)".into() };
    match grace_item(db, entity) {
        Walk::Found(item) => format!("{} {} {}", peek::<u8>(item + 0x10), peek::<u8>(item + 0x11), peek::<u8>(item + 0x12)),
        Walk::Missing => "none (not in this save's list)".into(),
        Walk::Unreadable(at) => format!("? (unreadable list node {at:#x})"),
        Walk::TooLong => format!("? (no end after {WALK_MAX} nodes)"),
    }
}

enum Walk {
    Found(usize),
    Missing,
    Unreadable(usize),
    TooLong,
}

/// The game's lookup walk over this save's list (database +0x08), read only (see [`GRACE_WALK_PROLOGUE`]).
fn grace_item(db: usize, entity: u32) -> Walk {
    let head = peek::<usize>(db + 0x08 + 0x08);
    if head < 0x10000 {
        return Walk::Unreadable(head);
    }
    let mut node = peek::<usize>(head);
    for _ in 0..WALK_MAX {
        if node == head {
            return Walk::Missing;
        }
        if node < 0x10000 {
            return Walk::Unreadable(node);
        }
        let item = peek::<usize>(node + 0x10);
        if item >= 0x10000 && peek::<u32>(item + 0x08) == entity {
            return Walk::Found(item);
        }
        node = peek::<usize>(node);
    }
    Walk::TooLong
}

/// The button gate's inputs for this game's player (`Err`: why they could not be read).
fn gate_read() -> Result<GateRead, String> {
    if GATE_CODE.load(Ordering::Relaxed) != 1 {
        return Err("the gate function does not read as expected".into());
    }
    let chr = crate::sdk::with_instance::<WorldChrMan, _>(|w| w.main_player.as_ref().map(|p| p.as_ptr() as usize).unwrap_or(0))
        .unwrap_or(0);
    if chr < 0x10000 {
        return Err("no player".into());
    }
    // The live main player's own pointers, read as revive_players reads a copy's (null-checked; no OS question: each
    // costs milliseconds on the game thread).
    let entry = peek::<usize>(chr + 0x10);
    if entry < 0x10000 {
        return Err(format!("set entry {entry:#x} unreadable"));
    }
    let modules = peek::<usize>(chr + 0x58);
    let module = if modules >= 0x10000 { peek::<usize>(modules + 0xc8) } else { 0 };
    Ok(GateRead {
        status: peek::<u8>(entry + 8),
        flags: peek::<u8>(entry + 0xa),
        module_bit: (module >= 0x10000).then(|| peek::<u8>(module + 0x24) & 1 != 0),
        chr_1ca: peek::<u8>(chr + 0x1ca),
    })
}

// ---- docs/plans/2026-12-07c/05-boss-wipe-and-grace.md: the grace prompt's gate in a session (live switch
// `grace_gate_watch`, log only) ----
//
// Research (read-only, docs/PORT-2.7.2.0.md item 130): the talk dispatcher's env 56 (`0x140EA5816`) asks the button
// player (`0x140509040`: the camera override's character, else this game's player), the talk's character, the button
// gate `0x1403F2D30` on it, and `0x140A67620` (the region system's per-category nearest candidate must be this talker).
// The prompt itself is the action-button manager's frame (`0x140A65F70`), whose global disables are `0x140A656D0`
// (ActionButtonMan +0x85, then the dist-view getter's +0xF9, then EventMan's getter's +0xC5). No single input that a
// death restart in a session leaves set and a travel load or the session's end resets was named, so the clear
// (`grace_gate_clear`) is not built (stop rule 12); these lines named the input in normal play: ActionButtonMan +0x85, the
// copy of the going-home lock (leave_lock.rs, `kept_guest_prompts`, PORT item 187).

/// Gate arms: each own load end in a session (kind by [`crate::solo_rules::last_load_kind`]) and the session's end.
const GATE_FOR: Duration = ARM_FOR;
/// Gate lines an arm (one own load end, or the session's end), then one cap line; the arm's end line is outside it.
/// Cross review of build 24: the budget is per arm (spec 11's per-load rule), so the late wipes of a long session (the
/// ones this probe is for) still get their lines; build 24 as merged had one budget of 300 a session.
pub(crate) const GATE_ARM_LINES: u32 = 80;
/// Gate lines a session (a safety cap over the arms; outside the arm budget and the talk caps), then one cap line.
pub(crate) const GATE_SESSION_LINES: u32 = 2_000;
/// Gate lines a run, through `door_watch::take_line`.
const GATE_RUN_LINES: u32 = 3000;
static GATE_RUN_COUNT: AtomicU32 = AtomicU32::new(0);
/// The gate line covers graces this near; the press line those this near.
const GATE_NEAR: f32 = 10.0;
const PRESS_NEAR: f32 = 3.0;
/// The gate report's period, and how long a press waits for env 56 = 1.
const GATE_EVERY: Duration = Duration::from_millis(500);
const PRESS_WAIT: Duration = Duration::from_millis(500);
/// The talk questions of the gate line, in its order.
const GATE_ENVS: [u32; 5] = [19, 26, 37, 38, 56];

/// Landmarks (not called): the action-button manager's global disables `0x140A656D0` (its first 25 bytes up to the
/// +0x85 test), the dist-view getter `0x140552BA0` (+0xF9) and EventMan's getter `0x1406017C0` (+0xC5), each read
/// directly by [`disables_text`].
const BUTTON_DISABLES_OFFSET: usize = 0x1_40a6_56d0 - 0x1_4000_0000;
const BUTTON_DISABLES_PROLOGUE: [u8; 25] = [
    0x48, 0x89, 0x5C, 0x24, 0x10, 0x56, 0x48, 0x83, 0xEC, 0x30, 0x33, 0xDB, 0x40, 0x32, 0xF6, 0x89, 0x5C, 0x24, 0x20, 0x38,
    0x99, 0x85, 0x00, 0x00, 0x00,
];
const DIST_VIEW_GETTER_OFFSET: usize = 0x1_4055_2ba0 - 0x1_4000_0000;
const DIST_VIEW_GETTER_PROLOGUE: [u8; 8] = [0x0F, 0xB6, 0x81, 0xF9, 0x00, 0x00, 0x00, 0xC3];
const EVENT_MAN_GETTER_OFFSET: usize = 0x1_4060_17c0 - 0x1_4000_0000;
const EVENT_MAN_GETTER_PROLOGUE: [u8; 8] = [0x0F, 0xB6, 0x81, 0xC5, 0x00, 0x00, 0x00, 0xC3];
/// The globals those read: ActionButtonMan `[0x143D75498]`, the dist view `[0x143D6E650]`, EventMan `[0x143D6F788]`
/// (its getter's object at +0xC8).
const ACTION_BUTTON_MAN_OFFSET: usize = 0x1_43d7_5498 - 0x1_4000_0000;
const DIST_VIEW_OFFSET: usize = 0x1_43d6_e650 - 0x1_4000_0000;
const EVENT_MAN_OFFSET: usize = 0x1_43d6_f788 - 0x1_4000_0000;
/// The landmarks at install (1 = as expected, 2 = differ).
static DISABLES_CODE: AtomicU8 = AtomicU8::new(0);
static VIEW_CODE: AtomicU8 = AtomicU8::new(0);
static EVENT_CODE: AtomicU8 = AtomicU8::new(0);

/// A gate arm runs.
static GATE_ARMED: AtomicBool = AtomicBool::new(false);
static GATE: Mutex<Option<GateWatch>> = Mutex::new(None);
/// The session's gate line budget; a session's end makes the next arm start a new one.
static GATE_BUDGET: Mutex<GateBudget> = Mutex::new(GateBudget::new());
static GATE_SESSION_OVER: AtomicBool = AtomicBool::new(false);
/// In a session on the last tick (the session-end arm's edge).
static WAS_IN_SESSION: AtomicBool = AtomicBool::new(false);
/// The talk query's entity for the gate's scripts (set by [`on_grace_query`] while a gate arm runs).
static GATE_QUERY_ENTITY: AtomicU32 = AtomicU32::new(u32::MAX);

/// What a gate line does (pure, [`GateBudget::admit`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GateAdmit {
    Log,
    /// The arm's first line over [`GATE_ARM_LINES`]: its one cap line instead.
    ArmCap,
    /// The session's first line over [`GATE_SESSION_LINES`]: its one cap line instead.
    SessionCap,
    Skip,
}

/// The gate line budget (pure): [`GATE_ARM_LINES`] an arm and [`GATE_SESSION_LINES`] a session, each then one cap line,
/// then none. A line outside the arm's count (its end line) still counts for the session.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct GateBudget {
    lines: u32,
    cap_said: bool,
    arm_lines: u32,
    arm_cap_said: bool,
}

impl GateBudget {
    pub(crate) const fn new() -> Self {
        GateBudget { lines: 0, cap_said: false, arm_lines: 0, arm_cap_said: false }
    }

    /// A new arm: its own lines start over (the session's do not).
    pub(crate) fn new_arm(&mut self) {
        self.arm_lines = 0;
        self.arm_cap_said = false;
    }

    pub(crate) fn admit(&mut self, in_arm: bool) -> GateAdmit {
        if self.lines >= GATE_SESSION_LINES {
            if self.cap_said {
                return GateAdmit::Skip;
            }
            self.cap_said = true;
            return GateAdmit::SessionCap;
        }
        if in_arm {
            if self.arm_lines >= GATE_ARM_LINES {
                if self.arm_cap_said {
                    return GateAdmit::Skip;
                }
                self.arm_cap_said = true;
                return GateAdmit::ArmCap;
            }
            self.arm_lines += 1;
        }
        self.lines += 1;
        GateAdmit::Log
    }
}

/// Which gate arm an arm request makes (pure): an own load end in a session -> the load's kind (`load_kind`: death
/// restart, travel or another load); the session's end -> [`Arm::SessionEnd`]; nothing else, nor with the switch off.
pub(crate) fn gate_arm_kind(switch_on: bool, in_session: bool, why: Arm, load_kind: Arm) -> Option<Arm> {
    if !switch_on {
        return None;
    }
    match why {
        Arm::Load if in_session => Some(load_kind),
        Arm::SessionEnd => Some(Arm::SessionEnd),
        _ => None,
    }
}

/// One talk script's answers in a gate arm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GateScript {
    script: usize,
    /// The grace entity its env 37 / 38 asked about (`u32::MAX`: none yet).
    entity: u32,
    /// Env 19, 26, 37, 38, 56 ([`GATE_ENVS`]); `i32::MIN` for env 56 refused by talk_sync.
    env: [Option<i32>; 5],
    env21: u8,
    env22: u8,
}

struct GateWatch {
    kind: Arm,
    at: Instant,
    load: u32,
    scripts: Vec<GateScript>,
    reported: HashMap<u32, String>,
    last_report: Option<Instant>,
    /// The nearest grace within [`PRESS_NEAR`] at the last report: (entity, distance).
    press_grace: Option<(u32, f32)>,
    /// The interact input on the last frame, a press waiting for env 56 = 1, and the last env 56 = 1.
    pressed: bool,
    press: Option<(Instant, u32, f32)>,
    env56_one: Option<Instant>,
}

impl GateWatch {
    fn new(kind: Arm, at: Instant, load: u32) -> Self {
        Self {
            kind,
            at,
            load,
            scripts: Vec::new(),
            reported: HashMap::new(),
            last_report: None,
            press_grace: None,
            pressed: false,
            press: None,
            env56_one: None,
        }
    }

    /// Note one talk answer (pure): env 37 / 38 name the script's grace (`entity`).
    fn note(&mut self, script: usize, id: u32, entity: u32, answer: i32, (env21, env22): (u8, u8), now: Instant) {
        let Some(slot) = GATE_ENVS.iter().position(|e| *e == id) else { return };
        if id == BUTTON && answer == 1 {
            self.env56_one = Some(now);
        }
        let i = match self.scripts.iter().position(|s| s.script == script) {
            Some(i) => i,
            None => {
                if self.scripts.len() >= SCRIPTS_KEPT {
                    self.scripts.remove(0);
                }
                self.scripts.push(GateScript { script, entity: u32::MAX, env: [None; 5], env21, env22 });
                self.scripts.len() - 1
            }
        };
        let s = &mut self.scripts[i];
        s.env[slot] = Some(answer);
        s.env21 = env21;
        s.env22 = env22;
        if matches!(id, 37 | 38) && entity != u32::MAX {
            s.entity = entity;
        }
    }
}

/// The gate kind's text in the lines.
fn gate_kind_text(kind: Arm) -> &'static str {
    match kind {
        Arm::DeathLoad => "death restart",
        Arm::TravelLoad => "travel",
        Arm::SessionEnd => "session end",
        Arm::Load | Arm::Leave => "other",
    }
}

/// The gate line's talk part for one script (pure): `script {ptr}: env19 {} env26 {} env37 {} env38 {} env56 {}; env+0x21
/// {} +0x22 {}` (`-` not asked; `blocked` refused by talk_sync).
pub(crate) fn gate_talk_text(script: Option<(usize, [Option<i32>; 5], u8, u8)>) -> String {
    let Some((ptr, env, env21, env22)) = script else {
        return "script none: no talk answers from this grace's script in this arm".to_string();
    };
    let v = |x: Option<i32>| match x {
        None => "-".to_string(),
        Some(i32::MIN) => "blocked".to_string(),
        Some(v) => v.to_string(),
    };
    format!(
        "script {ptr:#x}: env19 {} env26 {} env37 {} env38 {} env56 {}; env+0x21 {env21} +0x22 {env22}",
        v(env[0]),
        v(env[1]),
        v(env[2]),
        v(env[3]),
        v(env[4])
    )
}

/// Whether a gate arm runs.
pub(crate) fn gate_armed() -> bool {
    GATE_ARMED.load(Ordering::Relaxed)
}

/// A gate arm (`why` [`Arm::Load`] in a session, or [`Arm::SessionEnd`]): replaces a running one.
fn gate_arm(why: Arm) {
    let switch = crate::solo_rules::live_grace_gate_watch();
    let in_session = crate::solo_rules::in_session();
    let load_kind = if why == Arm::Load { crate::solo_rules::last_load_kind() } else { why };
    let Some(kind) = gate_arm_kind(switch, in_session, why, load_kind) else { return };
    if kind == Arm::SessionEnd {
        GATE_SESSION_OVER.store(true, Ordering::Relaxed);
    } else if GATE_SESSION_OVER.swap(false, Ordering::Relaxed)
        && let Ok(mut b) = GATE_BUDGET.lock()
    {
        *b = GateBudget::new();
    }
    if let Ok(mut b) = GATE_BUDGET.lock() {
        b.new_arm();
    }
    let now = Instant::now();
    let load = crate::world_load::seq();
    let Ok(mut g) = GATE.lock() else { return };
    *g = Some(GateWatch::new(kind, now, load));
    GATE_QUERY_ENTITY.store(u32::MAX, Ordering::Relaxed);
    GATE_ARMED.store(true, Ordering::Relaxed);
    drop(g);
    gate_emit(|| format!("grace_gate: L{load} ({}) armed for {} s", gate_kind_text(kind), GATE_FOR.as_secs()));
}

/// Write one gate line inside the arm's, the session's and the run's budgets.
fn gate_emit(line: impl FnOnce() -> String) -> bool {
    gate_emit_in(true, line)
}

/// Write one gate line inside the session's and the run's budgets, and with `in_arm` the arm's.
fn gate_emit_in(in_arm: bool, line: impl FnOnce() -> String) -> bool {
    let admit = match GATE_BUDGET.lock() {
        Ok(mut b) => b.admit(in_arm),
        Err(_) => return false,
    };
    match admit {
        GateAdmit::Skip => false,
        GateAdmit::ArmCap => {
            if crate::door_watch::take_line(&GATE_RUN_COUNT, GATE_RUN_LINES, "grace_gate") {
                log::info!("grace_gate: {GATE_ARM_LINES} lines in this arm; no more until the next arm (its end line still comes)");
            }
            false
        }
        GateAdmit::SessionCap => {
            if crate::door_watch::take_line(&GATE_RUN_COUNT, GATE_RUN_LINES, "grace_gate") {
                log::info!("grace_gate: {GATE_SESSION_LINES} lines in this session; no more until the next session");
            }
            false
        }
        GateAdmit::Log => {
            if !crate::door_watch::take_line(&GATE_RUN_COUNT, GATE_RUN_LINES, "grace_gate") {
                return false;
            }
            log::info!("{}", line());
            true
        }
    }
}

/// From solo_rules' talk dispatcher hook while a gate arm runs (in a session; and out of one during the session-end
/// arm): env 19, 26, 37, 38, 56 and the script's env +0x21 / +0x22. `answer` `i32::MIN`: env 56 refused by talk_sync.
pub(crate) fn on_gate_talk(script: usize, id: u32, answer: i32, env21: u8, env22: u8) {
    if !GATE_ENVS.contains(&id) {
        return;
    }
    let entity = if matches!(id, 37 | 38) { GATE_QUERY_ENTITY.swap(u32::MAX, Ordering::Relaxed) } else { u32::MAX };
    let Ok(mut g) = GATE.try_lock() else { return };
    if let Some(w) = g.as_mut() {
        w.note(script, id, entity, answer, (env21, env22), Instant::now());
    }
}

/// Graces within `near` m of this game's player (BonfireWarpParam rows of its map block, as grace_watch reads them):
/// (entity, distance), nearest first.
fn graces_near(near: f32) -> Vec<(u32, f32)> {
    let Some((block, x, y, z)) = crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        wcm.main_player.as_ref().map(|p| {
            let player = &**p;
            let bp = &player.block_position;
            (i32::from(player.current_block_id) as u32, bp.x, bp.y, bp.z)
        })
    })
    .flatten() else {
        return Vec::new();
    };
    let (area, gx, gz) = ((block >> 24) as u8, (block >> 16) as u8, (block >> 8) as u8);
    let mut list = crate::sdk::with_instance::<SoloParamRepository, _>(|repo| {
        repo.rows::<BonfireWarpParam>()
            .filter(|(_, r)| r.area_no() == area && r.grid_x_no() == gx && r.grid_z_no() == gz && r.bonfire_entity_id() != 0)
            .filter_map(|(_, r)| {
                let d = ((r.pos_x() - x).powi(2) + (r.pos_y() - y).powi(2) + (r.pos_z() - z).powi(2)).sqrt();
                (d <= near).then_some((r.bonfire_entity_id(), d))
            })
            .collect::<Vec<_>>()
    })
    .unwrap_or_default();
    list.sort_by(|a, b| a.1.total_cmp(&b.1));
    list
}

/// The global disables (`0x140A656D0`'s three reads), each `?` when its landmark differs or its object is missing.
pub(crate) fn disables_text() -> String {
    let base = BASE.load(Ordering::Relaxed);
    let byte = |ok: &AtomicU8, obj: usize, at: usize| {
        if ok.load(Ordering::Relaxed) != 1 || obj < 0x10000 { "?".to_string() } else { peek::<u8>(obj + at).to_string() }
    };
    let abm = peek::<usize>(base + ACTION_BUTTON_MAN_OFFSET);
    let view = peek::<usize>(base + DIST_VIEW_OFFSET);
    let event_man = peek::<usize>(base + EVENT_MAN_OFFSET);
    let event = if event_man >= 0x10000 { peek::<usize>(event_man + 0xC8) } else { 0 };
    format!(
        "ABM+0x85 {} view+0xF9 {} EventMan+0xC5 {}",
        byte(&DISABLES_CODE, abm, 0x85),
        byte(&VIEW_CODE, view, 0xF9),
        byte(&EVENT_CODE, event, 0xC5)
    )
}

/// Review of spec 05 (finding 4): the env 56 button player (`0x140509040`, research 8): the camera override's character
/// (`WorldChrManDbg` +0xB8, a held death's spectate target) when one is set, else this game's player. Read only.
fn button_player_text() -> String {
    let player = crate::sdk::with_instance::<WorldChrMan, _>(|w| w.main_player.as_ref().map(|p| p.as_ptr() as usize)).flatten();
    let over = crate::sdk::with_instance::<WorldChrManDbg, _>(|d| d.cam_override_chr_ins.map(|p| p.as_ptr() as usize)).flatten();
    button_player_words(player, over)
}

/// [`button_player_text`]'s words (pure): "this player" with no override, else the override and whether it is this
/// player.
fn button_player_words(player: Option<usize>, over: Option<usize>) -> String {
    match over {
        None => "this player (no camera override)".to_string(),
        Some(o) if Some(o) == player => format!("camera override {o:#x} (this player)"),
        Some(o) => format!("camera override {o:#x} (another character, not this player)"),
    }
}

/// The gate's per-0.5 s report (outside a load): one line per grace within [`GATE_NEAR`], on change.
fn gate_report(now: Instant) {
    let near = graces_near(GATE_NEAR);
    let press_grace = near.first().copied().filter(|(_, d)| *d <= PRESS_NEAR);
    let gate = match gate_read() {
        Ok(g) => match button_gate(g) {
            Ok(()) => "open".to_string(),
            Err(why) => format!("closed ({why})"),
        },
        Err(why) => format!("unknown ({why})"),
    };
    let fight = crate::sdk::with_instance::<GameDataMan, _>(|g| g.boss_fight_active).map_or_else(|| "?".to_string(), |b| b.to_string());
    let bars = crate::boss_rules::boss_view().bars;
    let shared = format!(
        "button player {}; button gate {gate}; disables {}; boss_fight_active {fight}; bars {:#x} {:#x} {:#x}; death mark {}; nearest-candidate check not read; named gate not named",
        button_player_text(),
        disables_text(),
        bars[0],
        bars[1],
        bars[2],
        crate::boss_rules::own_death_mark_text()
    );
    let lines: Vec<(u32, String)> = {
        let Ok(mut g) = GATE.try_lock() else { return };
        let Some(w) = g.as_mut() else { return };
        w.last_report = Some(now);
        w.press_grace = press_grace;
        near.iter()
            .filter_map(|&(entity, _)| {
                let script = w.scripts.iter().find(|s| s.entity == entity).map(|s| (s.script, s.env, s.env21, s.env22));
                let text = format!(
                    "grace_gate: L{} ({}) grace {entity} {}; {shared}",
                    w.load,
                    gate_kind_text(w.kind),
                    gate_talk_text(script)
                );
                (w.reported.get(&entity) != Some(&text)).then_some((entity, text))
            })
            .collect()
    };
    for (entity, text) in lines {
        let shown = text.clone();
        if gate_emit(|| shown)
            && let Ok(mut g) = GATE.try_lock()
            && let Some(w) = g.as_mut()
        {
            w.reported.insert(entity, text);
        }
    }
}

/// The interact press, every frame while a gate arm runs and a grace is within [`PRESS_NEAR`]: a press with no env 56 =
/// 1 within [`PRESS_WAIT`] is one line.
fn gate_press(now: Instant) {
    let Ok(mut g) = GATE.try_lock() else { return };
    let Some(w) = g.as_mut() else { return };
    if let Some((at, entity, d)) = w.press
        && now.saturating_duration_since(at) >= PRESS_WAIT
    {
        w.press = None;
        if !w.env56_one.is_some_and(|t| t >= at) {
            drop(g);
            gate_emit(|| format!("grace_gate: interact pressed {d:.1} m from grace {entity}; no env 56 = 1 within 0.5 s"));
            return;
        }
    }
    let Some((entity, d)) = w.press_grace else {
        w.pressed = false;
        return;
    };
    // Review of spec 05 (finding 2): the game's own "Event Action" input through the player's key assignment (keyboard
    // and controller; default E / pad Y), as travel's follow prompt reads it; pad A is jump.
    let down = crate::travel::use_button_down();
    if down && !w.pressed && w.press.is_none() {
        w.press = Some((now, entity, d));
    }
    w.pressed = down;
}

/// docs/plans/2026-12-09/08 (the press probe, log only, with `grace_unloaded_unusable`): the last env 56 asked in a
/// session, noted by solo_rules' talk dispatcher hook (game thread, no allocation).
static LAST_ENV56: Mutex<Option<(Instant, Env56)>> = Mutex::new(None);

/// One env 56 question ("is this action button pressed?"): the asking script, its ESD id, the ActionButtonParam row it
/// asked for (read only while a press waits) and the answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Env56 {
    script: usize,
    esd: i32,
    row: Option<i32>,
    answer: i32,
}
/// "This player is at the Roundtable": on, the common grace script asks for the table's rows 6102 / 6103 instead of a
/// grace's 6100 / 6101 (spec 2026-12-28/03, PORT item 188).
const TABLE_PRESENCE_FLAG: u32 = 11_102_790;
/// A press waiting for its line: when, the grace and its distance, the line as it was [`PRESS_WAIT`] after it, and whether the
/// pouch was used since (spec 2026-12-28/11: the interact button is the pouch's too).
struct Press {
    at: Instant,
    entity: u32,
    dist: f32,
    line: Option<String>,
    pouch: bool,
}
/// A press's line comes this long after it: an item from the pouch starts about a second after the button goes down (live
/// 2026-12-10, the whistle: 1.1 s).
const PRESS_LINE_AFTER: Duration = Duration::from_millis(1500);
const PRESSES_MAX: usize = 8;
/// The press probe: the interact input on the last frame and the presses waiting for their lines.
static PROBE_DOWN: AtomicBool = AtomicBool::new(false);
static PROBE_PRESSES: Mutex<Vec<Press>> = Mutex::new(Vec::new());
/// The press probe's lines (per session).
static PROBE_LINES: AtomicU32 = AtomicU32::new(0);
const PROBE_LINES_MAX: u32 = 60;

pub(crate) fn note_env56(script: usize, esd: i32, answer: i32, row: impl FnOnce() -> Option<i32>) {
    let row = if PROBE_PRESSES.try_lock().is_ok_and(|p| p.iter().any(|p| p.line.is_none())) { row() } else { None };
    if let Ok(mut g) = LAST_ENV56.try_lock() {
        *g = Some((Instant::now(), Env56 { script, esd, row, answer }));
    }
}

/// The press probe's line (pure): what asked env 56 after an interact press near a grace, with the button row it asked
/// for, the Roundtable's presence flag and the going-home lock (`gates`).
fn press_probe_text(entity: u32, dist: f32, block: Option<u32>, asked: Option<Env56>, table: Option<bool>, gates: &str) -> String {
    let block = block.map_or("?".to_string(), |b| format!("{b:#x}"));
    let table = table.map_or("?", |on| if on { "on" } else { "off" });
    let at = format!("block {block} grace {entity} at {dist:.1} m");
    match asked {
        Some(a) => format!(
            "grace_gate: press -> env 56 asked by script {:#x} ESD {} {at}, row {}, flag {TABLE_PRESENCE_FLAG} {table}, {gates}, answer {}",
            a.script,
            a.esd,
            a.row.map_or("?".to_string(), |r| r.to_string()),
            a.answer
        ),
        None => format!("grace_gate: press -> no env 56 asked within 0.5 s; {at}, flag {TABLE_PRESENCE_FLAG} {table}, {gates}"),
    }
}

fn pouch_text(used: bool) -> &'static str {
    if used { " - the pouch was used" } else { "" }
}

/// Every interact press within [`PRESS_NEAR`] of a grace in a session (no gate arm needed): one line [`PRESS_LINE_AFTER`] later.
/// docs/plans/2026-12-09b/09 decision 1 (under `partner_touch_request`): each such press is also handed to game_banner
/// at once, whatever env 56 answers (research, PORT item 178: The First Step's own touch followed an answer 0 asked by
/// another talk script).
fn press_probe(now: Instant, in_session: bool) {
    if !in_session {
        PROBE_LINES.store(0, Ordering::Relaxed);
        PROBE_DOWN.store(false, Ordering::Relaxed);
        if let Ok(mut presses) = PROBE_PRESSES.try_lock() {
            presses.clear();
        }
        return;
    }
    let probe = crate::solo_rules::live_grace_unloaded_unusable();
    let hand = crate::solo_rules::live_partner_touch_request();
    if !(probe || hand) || crate::join_speed::loading() || crate::join_speed::in_load() {
        return;
    }
    let Ok(mut pending) = PROBE_PRESSES.try_lock() else { return };
    let pouch_open = !pending.is_empty() && crate::spectate_items::own_pouch_open();
    for p in pending.iter_mut() {
        p.pouch |= pouch_open || crate::horse_watch::whistled_since(p.at);
        if p.line.is_none() && now.saturating_duration_since(p.at) >= PRESS_WAIT {
            let asked = LAST_ENV56.try_lock().ok().and_then(|g| *g).filter(|(t, _)| *t >= p.at).map(|(_, asked)| asked);
            let block = crate::sdk::with_instance::<WorldChrMan, _>(|wcm| wcm.main_player.as_ref().map(|p| i32::from(p.current_block_id) as u32)).flatten();
            let table = crate::flag_sync::read_flag(TABLE_PRESENCE_FLAG);
            p.line = Some(press_probe_text(p.entity, p.dist, block, asked, table, &crate::leave_lock::sample_text()));
        }
    }
    pending.retain(|p| {
        let waits = now.saturating_duration_since(p.at) < PRESS_LINE_AFTER;
        if !waits && crate::door_watch::take_line(&PROBE_LINES, PROBE_LINES_MAX, "grace_gate press lines") {
            log::info!("{}{}", p.line.as_deref().unwrap_or("grace_gate: press"), pouch_text(p.pouch));
        }
        waits
    });
    let down = crate::travel::use_button_down();
    if down && !PROBE_DOWN.swap(true, Ordering::Relaxed) {
        if (hand || probe)
            && let Some((entity, dist)) = graces_near(PRESS_NEAR).first().copied()
        {
            if hand {
                crate::game_banner::note_press(entity, now);
            }
            if probe && pending.len() < PRESSES_MAX {
                pending.push(Press { at: now, entity, dist, line: None, pouch: false });
            }
        }
    } else if !down {
        PROBE_DOWN.store(false, Ordering::Relaxed);
    }
}

/// The gate arm's tick: the session-end edge, the arm's end, the press and the report.
fn gate_tick(now: Instant, in_session: bool) {
    if WAS_IN_SESSION.swap(in_session, Ordering::Relaxed) && !in_session {
        gate_arm(Arm::SessionEnd);
    }
    press_probe(now, in_session);
    if !gate_armed() {
        return;
    }
    let (at, kind) = match GATE.try_lock() {
        Ok(g) => match g.as_ref() {
            Some(w) => (w.at, w.kind),
            None => {
                GATE_ARMED.store(false, Ordering::Relaxed);
                return;
            }
        },
        Err(_) => return,
    };
    let switch = crate::solo_rules::live_grace_gate_watch();
    let out = now.saturating_duration_since(at) >= GATE_FOR || !switch || (kind != Arm::SessionEnd && !in_session);
    if out {
        GATE_ARMED.store(false, Ordering::Relaxed);
        GATE_QUERY_ENTITY.store(u32::MAX, Ordering::Relaxed);
        if let Ok(mut g) = GATE.lock() {
            *g = None;
        }
        let why = if !switch { "switch off" } else if now.saturating_duration_since(at) >= GATE_FOR { "its time ran out" } else { "the session ended" };
        gate_emit_in(false, || format!("grace_gate: the {} arm is over ({why})", gate_kind_text(kind)));
        return;
    }
    if crate::join_speed::loading() || crate::join_speed::in_load() {
        return;
    }
    gate_press(now);
    let due = GATE.try_lock().ok().and_then(|g| g.as_ref().map(|w| w.last_report.is_none_or(|t| now.saturating_duration_since(t) >= GATE_EVERY)));
    if due == Some(true) {
        gate_report(now);
    }
}

/// The grace list as the repair's lines name it (docs/plans/2026-12-07c/05, decision 10): `{count}: {first 8 entities}`,
/// read by the same walk as the report (never the game's lookup, which reorders the list).
pub(crate) fn grace_list_text(database: Option<usize>) -> String {
    match grace_list(database) {
        Ok((count, first)) => {
            let shown: Vec<String> = first.iter().map(u32::to_string).collect();
            format!("{count}: {}", if shown.is_empty() { "empty".to_string() } else { shown.join(" ") })
        }
        Err(why) => format!("? ({why})"),
    }
}

/// The grace list's count only (the read-back line).
pub(crate) fn grace_list_count_text(database: Option<usize>) -> String {
    match grace_list(database) {
        Ok((count, _)) => count.to_string(),
        Err(why) => format!("? ({why})"),
    }
}

/// This save's grace list (database +0x08): its node count and its first 8 entities.
fn grace_list(database: Option<usize>) -> Result<(usize, Vec<u32>), String> {
    if WALK_CODE.load(Ordering::Relaxed) != 1 {
        return Err("the list walk does not read as expected".into());
    }
    let Some(db) = database else { return Err("no grace list in this game right now".into()) };
    let head = peek::<usize>(db + 0x08 + 0x08);
    if head < 0x10000 {
        return Err(format!("unreadable list head {head:#x}"));
    }
    let mut node = peek::<usize>(head);
    let (mut count, mut first) = (0usize, Vec::new());
    for _ in 0..WALK_MAX {
        if node == head {
            return Ok((count, first));
        }
        if node < 0x10000 {
            return Err(format!("unreadable list node {node:#x} after {count}"));
        }
        let item = peek::<usize>(node + 0x10);
        if first.len() < 8 && item >= 0x10000 {
            first.push(peek::<u32>(item + 0x08));
        }
        count += 1;
        node = peek::<usize>(node);
    }
    Err(format!("no end after {WALK_MAX} nodes"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// docs/plans/2026-12-07c/05: in a session every own load end arms the gate probe with the load's kind, and the
    /// session's end arms it once; nothing with the switch off; out of a session the build 23 arm is unchanged.
    #[test]
    fn arms_at_each_load_end_in_a_session() {
        for kind in [Arm::DeathLoad, Arm::TravelLoad, Arm::Load] {
            assert_eq!(gate_arm_kind(true, true, Arm::Load, kind), Some(kind));
            assert_eq!(gate_arm_kind(false, true, Arm::Load, kind), None, "switch off");
            assert_eq!(gate_arm_kind(true, false, Arm::Load, kind), None, "out of a session: leave_watch's own arm");
        }
        assert_eq!(gate_arm_kind(true, false, Arm::SessionEnd, Arm::SessionEnd), Some(Arm::SessionEnd));
        assert_eq!(gate_arm_kind(true, true, Arm::Leave, Arm::Load), None);
        assert!(should_arm(true, false) && !should_arm(true, true), "build 23's arm stays out of sessions");
        assert_eq!(gate_kind_text(Arm::DeathLoad), "death restart");
        assert_eq!(gate_kind_text(Arm::TravelLoad), "travel");
        assert_eq!(gate_kind_text(Arm::Load), "other");
        assert_eq!(gate_kind_text(Arm::SessionEnd), "session end");
        assert_eq!(GATE_FOR, Duration::from_secs(90));
        // A gate watch keeps each script's answers and the grace its env 37 / 38 asked about.
        let t = Instant::now();
        let mut w = GateWatch::new(Arm::DeathLoad, t, 6);
        w.note(0x7ff0_1000, 37, 10_001_952, 1, (0, 0), t);
        w.note(0x7ff0_1000, 56, u32::MAX, 0, (0, 0), t);
        w.note(0x7ff0_1000, 99, u32::MAX, 5, (0, 0), t);
        let s = w.scripts[0];
        assert_eq!((s.entity, s.env[2], s.env[4]), (10_001_952, Some(1), Some(0)));
        assert_eq!(w.env56_one, None);
        w.note(0x7ff0_1000, 56, u32::MAX, 1, (0, 0), t);
        assert_eq!(w.env56_one, Some(t));
        let text = gate_talk_text(Some((s.script, s.env, s.env21, s.env22)));
        assert!(text.contains("env19 - env26 - env37 1 env38 - env56 0; env+0x21 0 +0x22 0"), "{text}");
        assert!(gate_talk_text(None).starts_with("script none"));
    }

    /// Review of spec 05 (finding 4): the gate line names the env 56 button player.
    #[test]
    fn the_gate_line_names_the_button_player() {
        assert_eq!(button_player_words(Some(0x7ff0_1000), None), "this player (no camera override)");
        assert_eq!(button_player_words(Some(0x7ff0_1000), Some(0x7ff0_1000)), "camera override 0x7ff01000 (this player)");
        assert!(button_player_words(Some(0x7ff0_1000), Some(0x7ff0_2000)).ends_with("(another character, not this player)"));
    }

    /// Same spec: the gate lines have their own budget, not the leave arm's and not its talk cap. Cross review of build
    /// 24: per gate arm (80, then one cap line; the arm's end line outside it), with a session safety cap of 2000 (build
    /// 24 as merged: 300 a session, so a long session's late wipes had none).
    #[test]
    fn own_budget_outside_the_talk_cap() {
        let mut talk = Budget::default();
        for _ in 0..ARM_TALK_LINES {
            talk.admit(true);
        }
        assert_eq!(talk.admit(true), Admit::Cap { talk: true });
        let mut gate = GateBudget::new();
        for _ in 0..GATE_ARM_LINES {
            assert_eq!(gate.admit(true), GateAdmit::Log);
        }
        assert_eq!(gate.admit(true), GateAdmit::ArmCap);
        assert_eq!(gate.admit(true), GateAdmit::Skip);
        assert_eq!(gate.admit(false), GateAdmit::Log, "the arm's end line is outside the arm's count");
        // A new arm (the next load) has its lines again: the 22nd full arm of a session is logged like the first.
        for _ in 0..20 {
            gate.new_arm();
            for _ in 0..GATE_ARM_LINES {
                assert_eq!(gate.admit(true), GateAdmit::Log);
            }
            assert_eq!(gate.admit(false), GateAdmit::Log);
        }
        gate.new_arm();
        assert_eq!(gate.admit(true), GateAdmit::Log, "21 full arms ({} lines) leave room in the session", 21 * (GATE_ARM_LINES + 1));
        // The session's safety cap still holds over the arms.
        let mut gate = GateBudget::new();
        for i in 0..GATE_SESSION_LINES {
            if i % GATE_ARM_LINES == 0 {
                gate.new_arm();
            }
            assert_eq!(gate.admit(true), GateAdmit::Log);
        }
        gate.new_arm();
        assert_eq!(gate.admit(true), GateAdmit::SessionCap);
        assert_eq!(gate.admit(false), GateAdmit::Skip);
        assert_eq!((GATE_ARM_LINES, GATE_SESSION_LINES), (80, 2_000));
    }

    #[test]
    fn arms_after_a_leave_and_a_load_never_in_a_session() {
        let now = Instant::now();
        for arm in [Arm::Leave, Arm::Load] {
            assert!(should_arm(true, false), "{arm:?}");
            assert!(!should_arm(true, true), "{arm:?} in a session");
            assert!(!should_arm(false, false), "{arm:?} switch off");
            let w = Watch::new(arm, now);
            assert_eq!(w.arm, arm);
            assert!(w.prefix(now).ends_with(&format!("({})", arm.name())));
        }
        // A session that starts during an arm ends it.
        assert!(keep_armed(now, now + Duration::from_secs(5), true, false));
        assert!(!keep_armed(now, now + Duration::from_secs(5), true, true));
        assert!(!keep_armed(now, now + Duration::from_secs(5), false, false));
    }

    #[test]
    fn the_arm_lasts_90_s() {
        let at = Instant::now();
        assert_eq!(ARM_FOR, Duration::from_secs(90));
        assert!(keep_armed(at, at, true, false));
        assert!(keep_armed(at, at + Duration::from_millis(89_999), true, false));
        assert!(!keep_armed(at, at + Duration::from_secs(90), true, false));
        assert!(!keep_armed(at, at + Duration::from_secs(300), true, false));
    }

    #[test]
    fn conditions_are_counted_per_entity() {
        let t = Instant::now();
        let mut list = Vec::new();
        let f = CondFields { level: 2, ..Default::default() };
        assert!(note_condition(&mut list, 0x1000_0000, 77, f, t));
        assert!(note_condition(&mut list, 0x1000_0100, 77, f, t));
        assert!(note_condition(&mut list, 0x1000_0200, 88, f, t));
        // The same object checked again with the same fields: no line.
        assert!(!note_condition(&mut list, 0x1000_0000, 77, f, t + Duration::from_millis(16)));
        assert_eq!(condition_counts(&list, 77, t + Duration::from_millis(500)), (2, 2));
        assert_eq!(condition_counts(&list, 88, t + Duration::from_millis(500)), (1, 1));
        assert_eq!(condition_counts(&list, 99, t), (0, 0));
        // One object no longer checked: it leaves the window, not the arm's count.
        let later = t + Duration::from_millis(2500);
        assert!(!note_condition(&mut list, 0x1000_0000, 77, f, later));
        assert_eq!(condition_counts(&list, 77, later), (1, 2));
        // A changed field is a line.
        assert!(note_condition(&mut list, 0x1000_0000, 77, CondFields { enemy: 1, ..f }, later));
    }

    #[test]
    fn the_condition_list_keeps_the_most_recent() {
        let t = Instant::now();
        let mut list = Vec::new();
        for i in 0..CONDITIONS_KEPT + 3 {
            note_condition(&mut list, 0x2000_0000 + i * 0x100, 5, CondFields::default(), t + Duration::from_millis(i as u64));
        }
        assert_eq!(list.len(), CONDITIONS_KEPT);
        assert!(!list.iter().any(|c| c.ptr == 0x2000_0000), "the least recently checked went first");
    }

    #[test]
    fn the_button_gate_follows_the_games_order() {
        let open = GateRead { status: 4, flags: 0, module_bit: None, chr_1ca: 0 };
        assert_eq!(button_gate(open), Ok(()));
        assert!(button_gate(GateRead { flags: 1, ..open }).unwrap_err().contains("bit 0"));
        assert!(button_gate(GateRead { status: 2, ..open }).unwrap_err().contains("status 2"));
        assert!(button_gate(GateRead { chr_1ca: 1, ..open }).unwrap_err().contains("0x1CA"));
        // Entry bits 1 and 2 need the module bit set.
        assert_eq!(button_gate(GateRead { flags: 2, module_bit: Some(true), ..open }), Ok(()));
        assert!(button_gate(GateRead { flags: 2, module_bit: Some(false), ..open }).unwrap_err().contains("bit 1"));
        assert!(button_gate(GateRead { flags: 4, module_bit: Some(false), ..open }).unwrap_err().contains("bit 2"));
        assert!(button_gate(GateRead { flags: 4, module_bit: None, ..open }).unwrap_err().contains("unreadable"));
        // Bit 1's module test comes before +0x1CA, bit 2's after it.
        assert!(button_gate(GateRead { flags: 2, module_bit: Some(false), chr_1ca: 1, ..open }).unwrap_err().contains("bit 1"));
        assert!(button_gate(GateRead { flags: 4, module_bit: Some(false), chr_1ca: 1, ..open }).unwrap_err().contains("0x1CA"));
    }

    #[test]
    fn an_arm_writes_400_lines_200_of_them_talk() {
        let mut b = Budget::default();
        for _ in 0..ARM_TALK_LINES {
            assert_eq!(b.admit(true), Admit::Log);
        }
        assert_eq!(b.admit(true), Admit::Cap { talk: true });
        assert_eq!(b.admit(true), Admit::Skip);
        for _ in ARM_TALK_LINES..ARM_LINES {
            assert_eq!(b.admit(false), Admit::Log);
        }
        assert_eq!(b.admit(false), Admit::Cap { talk: false });
        assert_eq!(b.admit(false), Admit::Skip);
        assert_eq!(b.admit(true), Admit::Skip);
    }

    #[test]
    fn graces_are_remembered_least_recent_out() {
        let mut list = Vec::new();
        let mut seq = 0;
        for e in 1..=GRACES_KEPT as u32 + 2 {
            remember_in(&mut list, e, seq, false);
            seq += 1;
        }
        assert_eq!(list.len(), GRACES_KEPT);
        // The two seen longest ago went; the newest is kept.
        assert!(!list.iter().any(|g| g.entity == 1 || g.entity == 2));
        assert!(list.iter().any(|g| g.entity == GRACES_KEPT as u32 + 2));
        // Seen again: one entry, refreshed in place.
        let at = list.iter().position(|g| g.entity == 10);
        remember_in(&mut list, 10, seq, false);
        assert_eq!(list.iter().position(|g| g.entity == 10), at);
        assert_eq!(list.iter().filter(|g| g.entity == 10).count(), 1);
        assert_eq!(list.iter().find(|g| g.entity == 10).map(|g| g.seen), Some(seq));
    }

    /// Spec 2026-12-28/03: a press names the button row the script asked for, the Table's presence flag and the lock.
    #[test]
    fn a_press_names_its_row_and_the_flag_that_picks_it() {
        let asked = Env56 { script: 0x7ff4_0000_1000, esd: 1000, row: Some(6102), answer: 0 };
        let gates = "lock 0, proxy+0x88 0x0, HUD hidden 0";
        assert_eq!(
            press_probe_text(10_001_952, 0.44, Some(0x0A00_0000), Some(asked), Some(true), gates),
            "grace_gate: press -> env 56 asked by script 0x7ff400001000 ESD 1000 block 0xa000000 grace 10001952 at 0.4 m, row 6102, flag 11102790 on, lock 0, proxy+0x88 0x0, HUD hidden 0, answer 0"
        );
        assert_eq!(
            press_probe_text(10_001_952, 1.0, None, None, None, "lock ?"),
            "grace_gate: press -> no env 56 asked within 0.5 s; block ? grace 10001952 at 1.0 m, flag 11102790 ?, lock ?"
        );
        // Spec 2026-12-28/11: the button is the pouch's too (live 2026-12-10: Torrent called beside a grace).
        assert_eq!((pouch_text(true), pouch_text(false)), (" - the pouch was used", ""));
    }

    /// Review of spec 12: the game checks the loaded graces in rounds (the build-21 guest log: 10001952..10001958 within
    /// 0.1 ms). Whatever the order and however many rounds, every grace of a round that fits the list is kept, and
    /// every kept grace is reported (the report takes the whole list).
    #[test]
    fn the_check_order_does_not_decide_which_graces_are_kept() {
        let mut list = Vec::new();
        let round: Vec<u32> = (0..GRACES_KEPT as u32).map(|i| 10_001_950 + i).collect();
        let mut seq = 0;
        for r in 0..5 {
            // A different order every round.
            let mut order = round.clone();
            order.rotate_left(r * 3);
            for e in order {
                remember_in(&mut list, e, seq, false);
                seq += 1;
            }
        }
        assert_eq!(list.len(), GRACES_KEPT);
        for e in &round {
            assert!(list.iter().any(|g| g.entity == *e), "grace {e} kept");
        }
    }

    /// A grace a talk question asked about (the one the player stood at) outlives graces only checked.
    #[test]
    fn a_grace_asked_about_is_not_crowded_out_by_checks() {
        let mut list = Vec::new();
        let mut seq = 0;
        remember_in(&mut list, 77, seq, true);
        // Checked-only graces, far more than the list holds.
        for e in 1000..1000 + 3 * GRACES_KEPT as u32 {
            seq += 1;
            remember_in(&mut list, e, seq, false);
        }
        assert_eq!(list.len(), GRACES_KEPT);
        assert!(list.iter().any(|g| g.entity == 77 && g.asked));
        // A later check of it keeps it asked.
        seq += 1;
        remember_in(&mut list, 77, seq, false);
        assert!(list.iter().any(|g| g.entity == 77 && g.asked));
        // With every grace asked about, the one seen longest ago goes.
        let mut all = Vec::new();
        for e in 0..GRACES_KEPT as u32 + 1 {
            remember_in(&mut all, 500 + e, u64::from(e), true);
        }
        assert!(!all.iter().any(|g| g.entity == 500));
    }

    /// Review of spec 12: env 37 / 38 once per (script, question, entity, answer, env bytes); a new env 56 answer is its
    /// own line and does not write the script's env 37 / 38 again.
    #[test]
    fn a_new_button_answer_does_not_repeat_the_grace_questions() {
        let t = Instant::now();
        let mut w = Watch::new(Arm::Leave, t);
        let s = 0x7ff0_1000;
        // Env 56 of a script that asked no grace question: no line.
        assert!(w.talk_step(s, BUTTON, u32::MAX, 0, 0, 0).is_none());
        let (key, env56) = w.talk_step(s, 38, 77, 2, 0, 1).expect("first env 38");
        assert_eq!(env56, None);
        w.talk_written(key);
        assert!(w.talk_step(s, 38, 77, 2, 0, 1).is_none(), "the same env 38 again");
        // Env 56 answers 0, then blocked, then blocked again: two lines.
        assert_eq!(w.talk_step(s, BUTTON, u32::MAX, 0, 0, 1).map(|x| x.1), Some(Some(0)));
        assert_eq!(w.talk_step(s, BUTTON, u32::MAX, i32::MIN, 0, 1).map(|x| x.1), Some(Some(i32::MIN)));
        assert!(w.talk_step(s, BUTTON, u32::MAX, i32::MIN, 0, 1).is_none());
        // The same env 38 after env 56 changed: still no line.
        assert!(w.talk_step(s, 38, 77, 2, 0, 1).is_none());
        // A changed answer or another grace is a line, carrying env 56's last answer.
        assert_eq!(w.talk_step(s, 38, 77, 0, 0, 1).map(|x| x.1), Some(Some(i32::MIN)));
        assert!(w.talk_step(s, 38, 78, 2, 0, 1).is_some());
        // A line the caps refused is not remembered: it is tried again.
        assert!(w.talk_step(s, 37, 77, 1, 0, 1).is_some());
        assert!(w.talk_step(s, 37, 77, 1, 0, 1).is_some());
    }

    #[test]
    fn talk_lines_name_the_entity_and_the_button() {
        let line = talk_line(0x7ff0_1234, 38, 1_042_361_950, 2, 0, 1, None);
        assert!(line.contains("asked env 38(entity 1042361950) -> 2"), "{line}");
        assert!(line.contains("env+0x21 0 +0x22 1"), "{line}");
        assert!(line.ends_with("env 56 -> not asked yet"), "{line}");
        let line = talk_line(0x7ff0_1234, 37, u32::MAX, 0, 0, 0, Some(i32::MIN));
        assert!(line.contains("env 37(entity ?)"), "{line}");
        assert!(line.ends_with("env 56 -> blocked (talk_sync: another player's talk)"), "{line}");
        let line = talk_line(0x7ff0_1234, 56, u32::MAX, 1, 0, 0, Some(1));
        assert!(line.contains("asked env 56() -> 1"), "{line}");
    }
}
