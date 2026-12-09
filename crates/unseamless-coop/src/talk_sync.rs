//! Fork (2026-12-02): NPC dialogue is heard by both players. Owner: "any dialogue that plays is played
//! for the guest so they can hear what is going on? Same with the dialogue skipping if the host skips
//! dialogue it should also skip for the guest", "If the guest talks to any NPC, the host should also be
//! able to hear NPC talking to the guest."
//!
//! Static analysis of 2.7.2.0 (read-only): a conversation runs only in the talking player's game. Each
//! NPC's talk script (`TalkScript`, its talk ESD id at +0x20, its map block at +0x58) owns a talk
//! instance at +0x28 (`CSNpcTalkIns`: +0x04 base talk id, +0x08 line index, +0x2D active, +0x2F
//! unskippable, +0x50 fixed time (-1.0 = by the voice), +0x54 elapsed, +0x58 the line's duration).
//! `TalkScript::Update` `0x140EA2B10(script, dt)` runs every frame for scripts near the player; the line
//! driver below it moves to the next line when the elapsed time reaches the duration (or the player
//! skips). `0x140E9CE20(ti, talk id, a2, flag, unskippable, style)` starts a talk on an instance
//! (voice from the NPC, subtitle) without the "heard" flags of the talk command's wrapper;
//! `0x140E9D380(ti)` ends it.
//!
//! So, inside a hook on `TalkScript::Update` (before it runs, registers untouched):
//! - **The talker:** a script whose instance is active and whose (base, line) changed is reported as
//!   `Progress` kind [`KIND_LINE`]; its end as [`KIND_END`]. Whoever talks drives the lines and skips.
//! - **The listener:** a reported line for a script this game also runs starts the same talk on its own
//!   instance, unskippable (the listener cannot skip), and moves it on (elapsed = duration) until it is at
//!   the talker's line; an end ends it. A listener already in its own conversation with that NPC is left
//!   alone. Too far away (no update for that script) -> nothing is played.
//!
//! Live switch `talk_sync`.
//!
//! Build 21 (docs/plans/2026-12-05b/05-melina-torrent-probes.md, live switch `melina_watch`, log only): the update
//! hook also remembers what each talk script's instance showed in the last frames (values only), and when flag_sync
//! sees Melina's conversation flags (4651, 4653, 4681) set by Talk, the talk scripts active then are named: talk ESD id,
//! map block, the grace's talk (a script that asked the grace questions, env 37 / 38) or an NPC's, base talk id and
//! line, and the one whose update was running.
//!
//! Build 21 (docs/plans/2026-12-05b/06-session-side-fixes.md item 2, live switch `talk_once`): build 20 started one
//! listened line twice (17 ms apart on the host, 100 ms on the guest). The listener now starts the same (base talk id,
//! line) of the same NPC (talk ESD, block) at most once in 0.5 s, whichever talk script's update reports it; a skipped
//! repeat is logged once per start (at most 50 lines) with both scripts' addresses, and the start line names the talk
//! script and its ESD id, so the cause shows. Review: a second talk script of the same NPC (its own instance) does not
//! start the talk at all while the first instance is seen playing it (its own updates), however long; the 0.5 s limit
//! is for a restart on the same instance.
//!
//! Build 22 (docs/plans/2026-12-06/06-melina-shared-outcome.md Part A, live switch `melina_watch`, log only): Melina at
//! a grace is a local character the grace talk spawns (talk command 128, `0x140E9F080`, on the talk instance's +0xA8
//! controller) and her lines run on a talk object this module's update hook never sees (build 21: "active talk scripts:
//! none" at every Melina flag). Static, 2.7.2.0: WorldTalkMan's update `0x140EB14D0` updates the object at its +0x9350
//! through `0x140EA2140` (a jump into protected code; its creator is protected code too, so whether a game has one when
//! not resting is not settled statically). So, on both games: a 4 Hz poll of that object while Melina is near (flag
//! 9000 on here, or a Melina flag or cutscene message within the last minute), one line per change; log-only hooks on
//! command 128 (spawn: its eight arguments), command 129 (dismiss) and the talk start `0x140E9CE20` (logged only for an
//! instance whose script this module's update hook has not seen in this load). Every line capped; every read guarded.
//!
//! Build 22 (docs/plans/2026-12-06/07-boss-talk-and-echo.md). Test 7 (Margit): each game runs a boss's talk script
//! itself, but the relay above forwarded his battle lines like a conversation: a report for a talk this game also
//! played marked the entry ended and cleared the own record, so the talker path reported the line again (echo); a
//! listener restarted a finished line every 6.5 s until an END came (replay); the expiry of the entry let the talker
//! path report the replay as this game's own (leak); and the dying player's kill line was played on the other game.
//! The update's decision is now the pure [`step`] (after [`receive`] and [`expire`]); `on_update` only reads the
//! script and carries out its [`Actions`] with the byte-checked start / end calls. Static (2.7.2.0): `TalkScript::Update`
//! loads the script's +0x28 (the talk instance) and calls `0x140E9BEB0` at `0x140EA2BDE`, a jump to `0x140E9CDB0`, which
//! passes WorldChrMan (`0x143D6D018`) and the address of the instance's +0x40 to the handle lookup `0x140508CD0`: talk
//! instance +0x40 is its owner's handle, the same kind of handle as a boss bar slot's (boss_rules, the same lookup).
//! - `boss_talk_local` (A): a talk whose owner is a boss of this fight (boss_rules::is_fight_boss: a bar slot now, or
//!   the fight's bosses within 10 s) is never reported, and a report for an NPC whose talk here is the boss's is not
//!   played; classified once when a (script, base) starts.
//! - `talk_no_echo` (B, C): entry phases none / both / started / seen_playing / done; a talk both games play (or this
//!   game played within [`OWN_RECENT`], [`OWN_RECENT_FIRST`] for a report from line 0) is absorbed and the own record
//!   is kept, so this game's own END always goes; a started talk is retried at most [`START_RETRIES`] times when it
//!   never plays and never restarted after it played; an instance gone in a reload hands the entry to the script's new
//!   instance ([`START_GONE`]); an expired entry whose replay still plays leaves a marker so it is not reported as this
//!   game's own.
//! - `boss_death_line_quiet` (D): while another player still fights, the first boss talk that starts as this player
//!   dies is ended at once, and its restarts (at most [`QUIET_REENDS_MAX`] a death); other boss lines play; in a wipe
//!   the last death keeps it.
//! - `talk_watch`: the probe lines (reports, classification, boss scripts' questions, slow starts).
//!
//! Build 24 (docs/plans/2026-12-07c/07-melina-on-both-screens.md, PORT item 132, live switch `melina_mirror`): build
//! 22's WorldTalkMan+0x9350 poll is retired (that object is not the grace talk). Command 128 is hooked always (its body
//! follows the switches): the game whose grace talk spawns Melina tells the others (melina_mirror.rs); command 129 is a
//! returning hook now: the sender's 129 sends HIDE, and a receiver's own 129 on the mirrored controller is skipped. The
//! command lines name the running script's key, whether rcx is its instance's controller and the state. Every talk
//! script's update (before this module's switch gate) passes its instance and key to melina_mirror, which arms the
//! receiver's own grace controller with the game's own command 128 inside that update. While she is a mirror here her
//! own talk script is listen-only: its lines are never reported, and a talk her own ESD starts is ended.
//!
//! Build 26 (docs/plans/2026-12-09/09-talk-heard-on-both-games.md, PORT item 166). Build 25's Roundtable: two talk
//! scripts shared one key (talk ESD, block); the one playing reported its line and the idle one its END in the same
//! frame, so the listener heard nothing; and Melina's relayed line started on an ESD 3000 script with no character 18 s
//! before her mirror existed. With `talk_key_owner` (218) a key carries its owner (the entity id of the character the
//! instance's +0x40 handle names through the game's lookup `0x140508CD0`, as `boss_talk_local`; no character: the
//! script's order among its (ESD, block)'s scripts in this load; ESD 3000 none), sent as a 5th field (`e<entity>` /
//! `o<order>`; a build 25 peer ignores it, its own lines have none and match any owner here); a key's END goes only
//! after none of its scripts was active for 2 frames; a received line starts on the script with its owner (no script
//! here has it: the first script, logged), and a talk is "both play it" only when this game's own copy played it, never
//! from this game's own start. With `talk_on_mirror` (219) a Melina line starts only on her mirror's own talk script,
//! held while her mirror is coming (at most 5 s), and starts again on the mirror when it appears mid-talk. talk_watch
//! folds identical repeats into one count line. Pure parts: unseamless_core::talk_keys.

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ilhook::x64::{CallbackOption, HookFlags, Registers};
use unseamless_core::talk_keys::{self, MelinaStart, Registry, Script};

/// `Progress` kind: the talker's NPC is on a line (`id` = base talk id, `who` = "name|esd|block|line").
pub const KIND_LINE: u8 = 11;
/// `Progress` kind: the talker's conversation ended (`id` = base talk id, `who` = "name|esd|block").
pub const KIND_END: u8 = 12;
/// A listened conversation with no news for this long is dropped.
const REMOTE_STALE: Duration = Duration::from_secs(30);

const UPDATE_OFFSET: usize = 0x1_40ea_2b10 - 0x1_4000_0000;
const UPDATE_PROLOGUE: [u8; 11] = [0xF3, 0x0F, 0x11, 0x4C, 0x24, 0x10, 0x57, 0x48, 0x83, 0xEC, 0x20];
const START_OFFSET: usize = 0x1_40e9_ce20 - 0x1_4000_0000;
const START_PROLOGUE: [u8; 11] = [0x48, 0x8B, 0xC4, 0x48, 0x89, 0x58, 0x08, 0x48, 0x89, 0x68, 0x10];
const END_OFFSET: usize = 0x1_40e9_d380 - 0x1_4000_0000;
const END_PROLOGUE: [u8; 10] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x10];

const SCRIPT_ESD: usize = 0x20;
const SCRIPT_TI: usize = 0x28;
const SCRIPT_BLOCK: usize = 0x58;
pub(crate) const TI_BASE: usize = 0x04;
pub(crate) const TI_LINE: usize = 0x08;
pub(crate) const TI_ACTIVE: usize = 0x2D;
/// Spec 2026-12-09b/14 research 1 (PORT item 183, static): the line start stores the line's TalkParam voice id at +0x34
/// (-1: none) and sets +0x2E; the instance's next update hands +0x34 to the voice start and clears +0x2E.
const TI_VOICE: usize = 0x34;
const TI_VOICE_PENDING: usize = 0x2E;
const TI_ELAPSED: usize = 0x54;
const TI_DURATION: usize = 0x58;
/// Spec 2026-12-06/07: the talk instance's owner handle (static: `0x140E9CDB0` passes the address of +0x40 to the
/// handle lookup `0x140508CD0`).
const TI_OWNER: usize = 0x40;
/// The character's event entity id (`ChrIns` +0x1E8, as solo_rules' NPC look lines read it): spec 2026-12-09/09's owner.
const CHR_ENTITY: usize = 0x1e8;

/// `talk_no_echo` (C): a start not seen playing is made again after this long, at most [`START_RETRIES`] times.
const START_TAKE: Duration = Duration::from_secs(1);
const START_RETRIES: u32 = 2;
/// `talk_no_echo` (B): a report of a talk this game played itself within this long (since its own copy was last seen
/// playing) is never started, when the report's first line is past line 0 (a late report of a copy that began with
/// this game's own: build 21's late echo was line 1, just after the own copy ended).
const OWN_RECENT: Duration = Duration::from_secs(20);
/// The same for a report that began at line 0, which may be the other player's new conversation with the NPC (the same
/// greeting talk id): only this soon after this game's own copy (review of spec 2026-12-06/07).
const OWN_RECENT_FIRST: Duration = Duration::from_secs(2);
/// (script, base) -> last time this game's own copy was seen playing it, at most this many.
const OWN_PLAYED_MAX: usize = 64;
/// Replay markers kept at most (one per talk script whose entry expired while its replay played).
const REPLAYING_MAX: usize = 32;
/// `talk_no_echo` (review of spec 2026-12-06/07): the instance a talk was started on counts as gone when its own update
/// has not been seen for this long (every loaded talk script updates each frame; a reload rebuilds the scripts), or a
/// load came between and it no longer plays the talk; another instance of the script then takes the entry over.
const START_GONE: Duration = Duration::from_secs(1);
/// `boss_death_line_quiet` (D): the first boss talk that starts from [`QUIET_EARLY`] before to [`QUIET_FIRST`] after
/// this player's 0 HP is this player's death line (build 21 live: the partner started it about 0.1 s after this player's
/// 0 HP, latency included); it is
/// ended, and so are its restarts (the same script and talk id) up to [`QUIET_WINDOW`] after the 0 HP, at most
/// [`QUIET_REENDS_MAX`] times a death. Any other boss talk plays (a phase or death line of the boss the partner
/// triggers). Looked at for [`QUIET_EARLY`] after the talk began (this game's 0 HP mark may come a frame after the talk
/// script's own reaction).
const QUIET_WINDOW: Duration = Duration::from_secs(3);
const QUIET_FIRST: Duration = Duration::from_secs(1);
const QUIET_EARLY: Duration = Duration::from_millis(200);
const QUIET_REENDS_MAX: u32 = 3;
/// Spec 2026-12-09/09 decision 2: a held END goes at the latest this long after the key's last active script.
const END_IDLE_MAX: Duration = Duration::from_millis(250);
/// Line caps: the classification lines, the absorbed / not started / given up lines, the D lines (whole session), the
/// probe lines per load, the slow start lines and the boss question lines (whole session).
const CLASS_LINES_MAX: u32 = 100;
static CLASS_LINES: AtomicU32 = AtomicU32::new(0);
const ECHO_LINES_MAX: u32 = 200;
static ECHO_LINES: AtomicU32 = AtomicU32::new(0);
const QUIET_LINES_MAX: u32 = 50;
static QUIET_LINES: AtomicU32 = AtomicU32::new(0);
const WATCH_LOAD_MAX: u32 = 200;
const SLOW_START: Duration = Duration::from_millis(20);
const SLOW_LINES_MAX: u32 = 50;
static SLOW_LINES: AtomicU32 = AtomicU32::new(0);
const QUESTION_LINES_MAX: u32 = 100;
static QUESTION_LINES: AtomicU32 = AtomicU32::new(0);
/// The classification lines are written once per (script, base) among the last this many.
const CLASS_LOGGED_MAX: usize = 64;

static BASE: AtomicUsize = AtomicUsize::new(0);
/// Spec 2026-12-09b/14 decision 2: one listener line 0.5 s after a relayed line starts (the started instance, its load,
/// when), at most [`VOICE_LINES_MAX`] a session.
static VOICE_CHECK: Mutex<Option<(usize, u32, Instant)>> = Mutex::new(None);
const VOICE_AFTER: Duration = Duration::from_millis(500);
const VOICE_LINES_MAX: u32 = 40;
static VOICE_LINES: AtomicU32 = AtomicU32::new(0);

/// A talk script's key: (talk ESD id, map block, owner tag; 0 = none, build 25's key).
type Key = (i32, u32, u32);
/// An NPC's talk script as the command probes name it: (talk ESD id, map block).
type Npc = (i32, u32);

struct Listened {
    base: i32,
    line: i32,
    ended: bool,
    at: Instant,
    /// Whether this game started the talk on its instance (so it may move it on / end it).
    started: bool,
    /// This game's talk instance for that NPC (an address to compare, never kept to read later).
    ti: usize,
    /// `talk_no_echo`: where this entry is (spec 2026-12-06/07).
    phase: Phase,
    /// `both`: this game's own copy was seen playing the talk (its end then ends the entry).
    both_here: bool,
    /// The instance the talk was started on (an address to compare), when, and how many starts were made.
    start_ti: usize,
    start_at: Option<Instant>,
    tries: u32,
    /// The last update of `start_ti` and the load the start was made in ([`START_GONE`]).
    start_seen: Instant,
    start_load: u32,
    /// The line of the first report of this base (0: it may be a new conversation; [`OWN_RECENT_FIRST`]).
    first_line: i32,
    /// `boss_talk_local`: this NPC's talk here is the boss's, classified once per reported base (`None`: not yet).
    boss: Option<bool>,
    /// Spec 2026-12-09/09: when this base was first reported (a Melina line waits at most 5 s for her mirror), and
    /// whether its hold / wrong-owner line was written.
    first_at: Instant,
    held_logged: bool,
    owner_logged: bool,
}

impl Listened {
    fn new(base: i32, line: i32, ended: bool, at: Instant) -> Listened {
        Listened {
            base,
            line,
            ended,
            at,
            started: false,
            ti: 0,
            phase: Phase::None,
            both_here: false,
            start_ti: 0,
            start_at: None,
            tries: 0,
            start_seen: at,
            start_load: 0,
            first_line: line,
            boss: None,
            first_at: at,
            held_logged: false,
            owner_logged: false,
        }
    }

    /// A report of another base (`line` its first line): a new talk for this entry.
    fn new_talk(&mut self, line: i32, now: Instant) {
        self.first_at = now;
        self.held_logged = false;
        self.started = false;
        self.phase = Phase::None;
        self.both_here = false;
        self.start_ti = 0;
        self.start_at = None;
        self.tries = 0;
        self.first_line = line;
        self.boss = None;
    }

    /// The entry's state for the probe lines (pure).
    fn text(&self) -> String {
        let boss = if self.boss == Some(true) { " (boss)" } else { "" };
        let ended = if self.ended { ", ended" } else { "" };
        format!("{} {}{boss}{ended}", self.phase.text(), self.base)
    }
}

/// `talk_no_echo` (spec 2026-12-06/07): where a listened entry is. `None`: reported, nothing done yet; `Both`: both
/// games play it (or this game played it lately), reports are absorbed; `Started`: this game started it, not yet seen
/// playing; `SeenPlaying`: its instance was seen playing it; `Done`: it played (or was given up), never started again
/// until a report of another base.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    None,
    Both,
    Started,
    SeenPlaying,
    Done,
}

impl Phase {
    fn text(self) -> &'static str {
        match self {
            Phase::None => "none",
            Phase::Both => "both",
            Phase::Started => "started",
            Phase::SeenPlaying => "seen_playing",
            Phase::Done => "done",
        }
    }
}

/// Whether the listened entry `l` is a conversation of the other player with the NPC whose instance is `ti` (pure):
/// not ended, not a talk both games play now (`both` with this game's own copy playing it; one this game only played
/// lately may be the other player's real conversation, so it stays busy), not a boss's talk kept in each game
/// (`local`: `boss_talk_local`).
fn entry_busy(l: &Listened, ti: usize, local: bool) -> bool {
    l.ti == ti && !l.ended && !(l.phase == Phase::Both && l.both_here) && !(local && l.boss == Some(true))
}

/// This game's own talk on a script: the last (base, line) seen, and what was decided when the base began.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Own {
    base: i32,
    line: i32,
    /// The talk's owner is a boss of this fight (classified when the base began).
    boss: bool,
    /// A line of it was reported (so its end is reported).
    reported: bool,
    /// `boss_death_line_quiet` ended it.
    muted: bool,
    /// When this base began, and whether the death line test is over for it.
    since: Instant,
    quiet_done: bool,
    /// Spec 2026-12-09/09 decision 2: the last frame a script of this key was active, and whether a held END was said.
    last_active: u32,
    last_active_at: Instant,
    end_held: bool,
}

impl Own {
    fn text(&self) -> String {
        let boss = if self.boss { " (boss)" } else { "" };
        let muted = if self.muted { " muted" } else { "" };
        format!("playing {}/{}{boss}{muted}", self.base, self.line)
    }
}

/// `boss_death_line_quiet`: this death (keyed by its 0 HP time), its death line (the first talk ended) and how many
/// restarts of it were ended.
#[derive(Default)]
struct Quiet {
    death: Option<Instant>,
    line: Option<(Key, i32)>,
    reends: u32,
}

#[derive(Default)]
struct State {
    /// This game's own conversations: the last (base, line) reported per script.
    own: HashMap<Key, Own>,
    /// The other player's conversations this game plays along.
    listened: HashMap<Key, Listened>,
    /// The last talk this game started for the other player, per NPC (talk ESD, block): spec 2026-12-05b/06 item 2.
    starts: HashMap<Key, LastStart>,
    /// `talk_no_echo`: (script, base) -> the last time this game's own copy played it.
    own_played: HashMap<(Key, i32), Instant>,
    /// `talk_no_echo`: a talk this game started for the other player whose entry expired (script -> base).
    replaying: HashMap<Key, i32>,
    /// `boss_death_line_quiet`.
    quiet: Quiet,
    /// The (script, base)s whose classification line was written (the last [`CLASS_LOGGED_MAX`]).
    class_logged: Vec<(Key, i32)>,
}

/// A talk line started for the other player: which, when, and by which talk script's update (an address to name in the
/// log, never read).
#[derive(Clone, Copy, Debug, PartialEq)]
struct LastStart {
    key: StartKey,
    at: Instant,
    script: usize,
    /// The talk instance it was started on (an address to compare, never read later).
    ti: usize,
    /// The last time that instance's own update saw it playing the started talk (active, the same base talk id); the
    /// start time until then.
    live_at: Instant,
    /// A skipped repeat of it was logged (one line per start, not one per frame of the 0.5 s).
    skip_logged: bool,
}

/// What a start is the same as (talk ESD, block, base talk id, line).
type StartKey = (i32, u32, i32, i32);

/// A listener starts the same line of the same NPC at most once in this time (live switch `talk_once`). Build 20 started
/// one twice 17 ms and 100 ms apart.
const TALK_REPEAT: Duration = Duration::from_millis(500);
/// Skipped repeats logged, at most.
const REPEAT_LINES_MAX: u32 = 50;
static REPEAT_LINES: AtomicU32 = AtomicU32::new(0);

/// Whether a listener may start `key` on the instance `ti` now (pure).
/// - On the instance the last start was made on: not the same line within [`TALK_REPEAT`] of that start (the instance
///   not active yet a frame after the start); after it the start is made again (still not active).
/// - On another instance of the same NPC (a second talk script reporting the same ESD and block; review of spec
///   2026-12-05b/06): not the same talk, at any line, while the first instance plays it, that is within [`TALK_REPEAT`]
///   of the start or of the last update that saw it playing; with no time limit while it keeps playing.
/// - Another NPC, another talk, or nothing started: yes.
fn listen_due(last: Option<&LastStart>, key: StartKey, ti: usize, now: Instant) -> bool {
    let Some(s) = last else { return true };
    let same_talk = (s.key.0, s.key.1, s.key.2) == (key.0, key.1, key.2);
    if s.ti != ti {
        return !same_talk || now.saturating_duration_since(s.at.max(s.live_at)) >= TALK_REPEAT;
    }
    s.key != key || now.saturating_duration_since(s.at) >= TALK_REPEAT
}

/// The started instance's own update (pure): it is playing the started talk -> remembered as playing now.
fn note_live(last: &mut LastStart, ti: usize, active: bool, base: i32, now: Instant) {
    if last.ti == ti && active && base == last.key.2 {
        last.live_at = now;
    }
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// Received lines / ends, waiting for the next update of their script.
static INBOX: Mutex<Vec<(Key, i32, i32, bool)>> = Mutex::new(Vec::new());

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects.
    unsafe { (addr as *const T).read_volatile() }
}

fn code_reads(site: usize, expected: &[u8]) -> bool {
    // The game's bytes, read through every hook and patch this mod placed (spec 07, PORT item 149).
    crate::patch::code_matches(site, expected)
}

/// Install the update hook (boot, with `gameplay.solo_rules`).
pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let sites = [
        ("talk script update", base + UPDATE_OFFSET, &UPDATE_PROLOGUE[..]),
        ("talk start", base + START_OFFSET, &START_PROLOGUE[..]),
        ("talk end", base + END_OFFSET, &END_PROLOGUE[..]),
    ];
    for (name, site, bytes) in sites {
        if !code_reads(site, bytes) {
            log::warn!("talk_sync: {name} at {site:#x} does not read as expected; dialogue sync off");
            // The grace talk probes stand on their own byte checks.
            install_grace_probes(base);
            return;
        }
    }
    // SAFETY: a byte-checked function entry; the callback only reads the script, and calls the game's own
    // talk start / end on this script's instance, on the thread that is updating it.
    let hook = unsafe {
        crate::hook::place_jmp_back(
            "talk_sync: talk script update",
            base + UPDATE_OFFSET,
            |regs: *mut Registers| {
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    // ilhook's saved registers of this call (rcx = the script); inside the install's unsafe.
                    let script = (*regs).rcx as usize;
                    on_update(script);
                }));
            },
            CallbackOption::None,
            HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("talk_sync: talk script update hooked at {:#x}", base + UPDATE_OFFSET);
        }
        Err(e) => log::warn!("talk_sync: talk script update hook failed: {e:?}"),
    }
    // After the talk start's byte check above: its probe hook rewrites those bytes.
    install_grace_probes(base);
}

/// From flag_sync's receiver (game thread): the other player's conversation moved.
pub fn on_progress(kind: u8, base: u32, who: &str) {
    let mut parts = who.split('|').skip(1);
    let esd = parts.next().and_then(|v| v.parse::<i32>().ok());
    let block = parts.next().and_then(|v| v.parse::<u32>().ok());
    let line = parts.next().and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
    // Spec 2026-12-09/09: the owner (a build 25 peer sends none: 0).
    let owner = parts.next().map_or(0, talk_keys::parse_owner_word);
    let (Some(esd), Some(block)) = (esd, block) else { return };
    if let Ok(mut inbox) = INBOX.lock()
        && inbox.len() < 256
    {
        inbox.push(((esd, block, owner), base as i32, line, kind == KIND_END));
    }
}

/// Whether the other player is in a conversation with the NPC whose talk instance is `ti` (owner: "Only
/// one person should be able to talk / interact with the NPC at any given time").
pub fn busy_elsewhere(ti: usize) -> bool {
    ti >= 0x10000
        && crate::solo_rules::live_talk_sync()
        && STATE
            .try_lock()
            .ok()
            .and_then(|s| {
                let local = crate::solo_rules::live_boss_talk_local();
                s.as_ref().map(|s| s.listened.values().any(|l| entry_busy(l, ti, local)))
            })
            .unwrap_or(false)
}

fn in_session() -> bool {
    crate::sdk::with_instance::<eldenring::cs::CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
        .is_some_and(|l| matches!(l, eldenring::cs::LobbyState::Host | eldenring::cs::LobbyState::Client))
}

/// What one talk script's update showed (melina_watch): values read in its own update, never a pointer read later.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seen {
    script: usize,
    ti: usize,
    esd: i32,
    block: u32,
    active: bool,
    base: i32,
    line: i32,
    at: Instant,
}

/// Scripts remembered (only those whose instance was active: every loaded talk script updates each frame, and an
/// inactive one must never push an active one out), and how far back an update counts as "this frame" for a flag line.
const RECENT_MAX: usize = 32;
const RECENT_WINDOW: Duration = Duration::from_millis(250);
static RECENT: Mutex<Vec<Seen>> = Mutex::new(Vec::new());
/// The script whose update began last (a Talk flag is set from inside a talk script's update).
static LAST_SCRIPT: AtomicUsize = AtomicUsize::new(0);
/// Talk instances of the scripts that asked the grace questions (solo_rules' talk question log), with the load they
/// were seen in (an instance address of an earlier load may belong to another script now).
const GRACE_TIS_MAX: usize = 16;
static GRACE_TIS: Mutex<Vec<(usize, u32)>> = Mutex::new(Vec::new());
const FLAG_LINE_MAX: u32 = 20;
static FLAG_LINES: AtomicU32 = AtomicU32::new(0);

/// Keep one update's values (pure): an inactive update only takes its own script's entry out; an active one replaces
/// its script's entry, or goes in with the oldest entry out when full. So the list holds active scripts only.
fn recent_put(list: &mut Vec<Seen>, seen: Seen) {
    if !seen.active {
        list.retain(|s| s.script != seen.script);
        return;
    }
    if let Some(old) = list.iter_mut().find(|s| s.script == seen.script) {
        *old = seen;
        return;
    }
    if list.len() >= RECENT_MAX
        && let Some(oldest) = list.iter().enumerate().min_by_key(|(_, s)| s.at).map(|(i, _)| i)
    {
        list.remove(oldest);
    }
    list.push(seen);
}

/// The scripts whose instance was active in an update within [`RECENT_WINDOW`] of `now` (pure), in update order.
fn active_recent(list: &[Seen], now: Instant) -> Vec<Seen> {
    let mut out: Vec<Seen> = list.iter().filter(|s| s.active && now.saturating_duration_since(s.at) <= RECENT_WINDOW).copied().collect();
    out.sort_by_key(|s| s.at);
    out
}

/// The flag line (pure): each active script, the grace's or an NPC's, and the one whose update was running.
fn flag_scripts_text(flag: u32, active: &[Seen], grace_tis: &[usize], updating: usize) -> String {
    let parts: Vec<String> = active
        .iter()
        .map(|s| {
            let kind = if grace_tis.contains(&s.ti) { "grace" } else { "npc" };
            let now = if s.script == updating { ", updating now" } else { "" };
            format!("{} block {:#x} ({kind}{now}) talk {} line {}", s.esd, s.block, s.base, s.line)
        })
        .collect();
    let list = if parts.is_empty() { "none".to_string() } else { parts.join("; ") };
    format!("talk_sync: flag {flag} set by Talk — active talk scripts: {list}")
}

/// From solo_rules' talk question log (live switch `melina_watch`): the talk instance of a script that asked a grace
/// question.
pub(crate) fn note_grace_talk(ti: usize) {
    if ti < 0x10000 {
        return;
    }
    let load = crate::world_load::seq();
    if let Ok(mut list) = GRACE_TIS.try_lock() {
        grace_put(&mut list, ti, load);
    }
}

/// Keep a grace talk instance for `load` (pure): entries of other loads go, at most [`GRACE_TIS_MAX`] are kept.
fn grace_put(list: &mut Vec<(usize, u32)>, ti: usize, load: u32) {
    list.retain(|(_, l)| *l == load);
    if list.iter().any(|(t, _)| *t == ti) {
        return;
    }
    if list.len() >= GRACE_TIS_MAX {
        list.remove(0);
    }
    list.push((ti, load));
}

/// From flag_sync (game thread, inside the flag setter; live switch `melina_watch`): one of Melina's conversation flags
/// was set by Talk. At most [`FLAG_LINE_MAX`] lines a game and one cap line.
pub(crate) fn note_talk_flag(flag: u32) {
    if !crate::door_watch::cap_open(&FLAG_LINES, FLAG_LINE_MAX) {
        return;
    }
    let now = Instant::now();
    let active = RECENT.try_lock().map(|list| active_recent(&list, now)).unwrap_or_default();
    let load = crate::world_load::seq();
    let graces: Vec<usize> =
        GRACE_TIS.try_lock().map(|list| list.iter().filter(|(_, l)| *l == load).map(|(t, _)| *t).collect()).unwrap_or_default();
    let text = flag_scripts_text(flag, &active, &graces, LAST_SCRIPT.load(Ordering::Relaxed));
    if crate::door_watch::take_line(&FLAG_LINES, FLAG_LINE_MAX, "talk_sync: Talk flag lines") {
        log::info!("{text}");
    }
}

/// Remember what this script's update shows (melina_watch): a few reads of the script and its instance.
fn remember(script: usize) {
    LAST_SCRIPT.store(script, Ordering::Relaxed);
    let ti = peek::<usize>(script + SCRIPT_TI);
    let (active, base, line) = if ti >= 0x10000 {
        (peek::<u8>(ti + TI_ACTIVE) != 0, peek::<i32>(ti + TI_BASE), peek::<i32>(ti + TI_LINE))
    } else {
        (false, 0, 0)
    };
    if ti >= 0x10000 {
        note_seen_ti(ti);
    }
    let seen = Seen {
        script,
        ti,
        esd: peek::<i32>(script + SCRIPT_ESD),
        block: peek::<u32>(script + SCRIPT_BLOCK),
        active,
        base,
        line,
        at: Instant::now(),
    };
    if let Ok(mut list) = RECENT.try_lock() {
        recent_put(&mut list, seen);
    }
}

fn on_update(script: usize) {
    if script >= 0x10000 && crate::solo_rules::live_melina_watch() {
        remember(script);
    }
    if script >= 0x10000 {
        note_script(script);
    }
    if script < 0x10000 || !crate::solo_rules::live_talk_sync() {
        return;
    }
    let ti = peek::<usize>(script + SCRIPT_TI);
    if ti < 0x10000 {
        return;
    }
    let npc: Npc = (peek::<i32>(script + SCRIPT_ESD), peek::<u32>(script + SCRIPT_BLOCK));
    let sw = Switches::now();
    let now = Instant::now();
    // Spec 2026-12-06/07: the instance's owner handle (a field of the same live instance the reads above use).
    let owner = peek::<u64>(ti + TI_OWNER);
    let load = crate::world_load::seq();
    let frame = crate::door_watch::frame_seq();
    // Spec 2026-12-09/09 decision 1: the key's owner tag (0 with the switch off, and for Melina's ESD 3000).
    let (tag, owner_chr) = owner_of(npc, script, owner, load, frame, sw);
    let ctrl = peek::<usize>(ti + TI_CONTROLLER);
    let speaker = owner_chr || (ctrl >= 0x10000 && peek::<usize>(ctrl + CTRL_SPAWNED) >= 0x10000);
    let (her, coming) = if sw.on_mirror && npc.0 == unseamless_core::melina_mirror::MELINA_TALK_ESD {
        crate::melina_mirror::talk_target()
    } else {
        (None, false)
    };
    let u = Update {
        key: (npc.0, npc.1, tag),
        script,
        ti,
        active: peek::<u8>(ti + TI_ACTIVE) != 0,
        base: peek::<i32>(ti + TI_BASE),
        line: peek::<i32>(ti + TI_LINE),
        owner,
        load,
        listen_only: crate::melina_mirror::listen_only(npc),
        frame,
        speaker,
        her,
        coming,
    };
    voice_check(&u, now);
    // The Roundtable invitation probe (spec 2026-12-07c/07): its lines' first update, once per talk.
    if u.active && matches!(u.base, 10_010_500 | 10_010_600) {
        crate::melina_mirror::invitation_line(u.ti, u.base);
    }
    let mut out = Actions::default();
    {
        let Ok(mut guard) = STATE.try_lock() else { return };
        let state = guard.get_or_insert_with(State::default);
        if let Ok(mut inbox) = INBOX.try_lock()
            && !inbox.is_empty()
        {
            let msgs = std::mem::take(&mut *inbox);
            drop(inbox);
            receive(state, &msgs, now, sw, &mut out);
        }
        expire(state, now, sw);
        step(state, &u, sw, now, &mut GameEnv, &mut out);
    }
    apply(&u, out, sw);
}

/// The live switches the decision reads (one load each per update).
#[derive(Clone, Copy, Debug)]
struct Switches {
    /// `talk_once` (build 21).
    talk_once: bool,
    /// `boss_talk_local` (A).
    boss_local: bool,
    /// `talk_no_echo` (B, C).
    no_echo: bool,
    /// `boss_death_line_quiet` (D).
    quiet: bool,
    /// `talk_watch` (probes).
    watch: bool,
    /// `talk_key_owner` (spec 2026-12-09/09 decisions 1-3).
    key_owner: bool,
    /// `talk_on_mirror` (same spec, decision 4).
    on_mirror: bool,
}

impl Switches {
    fn now() -> Switches {
        Switches {
            talk_once: crate::solo_rules::live_talk_once(),
            boss_local: crate::solo_rules::live_boss_talk_local(),
            no_echo: crate::solo_rules::live_talk_no_echo(),
            quiet: crate::solo_rules::live_boss_death_line_quiet(),
            watch: crate::solo_rules::live_talk_watch(),
            key_owner: crate::solo_rules::live_talk_key_owner(),
            on_mirror: crate::solo_rules::live_talk_on_mirror(),
        }
    }
}

/// One talk script's update: values read in it (addresses to compare, never read later).
#[derive(Clone, Copy, Debug)]
struct Update {
    key: Key,
    script: usize,
    ti: usize,
    active: bool,
    base: i32,
    line: i32,
    /// The talk instance's owner handle (+0x40; 0 or an empty handle when it has none).
    owner: u64,
    /// The world load (`world_load::seq`) this update is in.
    load: u32,
    /// Melina's own talk script while she is a mirror here (spec 2026-12-07c/07 decision 4): listen-only.
    listen_only: bool,
    /// Spec 2026-12-09/09: the frame (door_watch's count; decision 2), whether the instance's owner names a character
    /// or its controller has one (the relay start line's "speaker present"), and for ESD 3000 with `talk_on_mirror`
    /// her mirror's own talk instance and whether her mirror is coming (decision 4).
    frame: u32,
    speaker: bool,
    her: Option<usize>,
    coming: bool,
}

/// A talk's owner classified: a boss of this fight or not, and what was looked at.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Class {
    boss: bool,
    view: crate::boss_rules::BossView,
}

/// This player's death: when its HP went to 0 (`None`: alive), and how many other players are alive.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Down {
    dead_at: Option<Instant>,
    others: u32,
}

/// What the decision asks of the game, only when it needs it (a talk's start; a boss talk's first 0.5 s).
trait Env {
    fn classify(&mut self, owner: u64) -> Class;
    fn down(&mut self) -> Down;
    /// Spec 2026-12-09/09: whether a talk script of `npc` in `load` has the owner `tag` here.
    fn owner_here(&mut self, npc: Npc, load: u32, tag: u32) -> bool;
    /// The first talk script of `npc` seen in `load`.
    fn first_script(&mut self, npc: Npc, load: u32) -> Option<usize>;
    /// Spec 2026-12-09b/10 decision 1: whether another talk script than `script` of `npc` with the owner `tag` (0: any)
    /// is still in the registry at `frame`.
    fn others_live(&mut self, npc: Npc, load: u32, tag: u32, script: usize, frame: u32) -> bool;
}

/// The game's answers (boss_rules' reads).
struct GameEnv;

impl Env for GameEnv {
    fn classify(&mut self, owner: u64) -> Class {
        let view = crate::boss_rules::boss_view();
        Class { boss: crate::boss_rules::fight_boss_in(owner, &view), view }
    }

    fn down(&mut self) -> Down {
        let dead_at = crate::boss_rules::dead_since();
        // The other players are counted only while this one is dead (a boss talk's first 0.5 s at most).
        let others = if dead_at.is_some() { crate::boss_rules::others_alive() } else { 0 };
        Down { dead_at, others }
    }

    fn owner_here(&mut self, npc: Npc, load: u32, tag: u32) -> bool {
        // Unknown (the registry busy): yes, so nothing is played on a wrong script.
        REGISTRY.try_lock().map(|r| r.has_owner(load, npc, tag)).unwrap_or(true)
    }

    fn first_script(&mut self, npc: Npc, load: u32) -> Option<usize> {
        REGISTRY.try_lock().ok().and_then(|r| r.first(load, npc))
    }

    fn others_live(&mut self, npc: Npc, load: u32, tag: u32, script: usize, frame: u32) -> bool {
        // Unknown (the registry busy): yes, the END is held as before.
        REGISTRY.try_lock().map(|r| r.others_live(load, npc, tag, script, frame)).unwrap_or(true)
    }
}

/// Spec 2026-12-09/09: the talk scripts seen per (ESD, block) in this load and their owners (game thread only).
static REGISTRY: Mutex<Registry> = Mutex::new(Registry::new());
/// The "key has n scripts" research lines (PORT item 166 research 1), a session.
const OWNERS_LINE_MAX: u32 = 60;
static OWNERS_LINES: AtomicU32 = AtomicU32::new(0);
/// docs/plans/2026-12-09b/10 (PORT item 179): the live-by-owner probe lines (first per key and load, and the first time
/// two scripts of one owner are live together), and the dropped-script lines, a session.
const LIVE_LINE_MAX: u32 = 40;
static LIVE_LINES: AtomicU32 = AtomicU32::new(0);
const DROP_LINE_MAX: u32 = 20;
static DROP_LINES: AtomicU32 = AtomicU32::new(0);
/// The probe lines said in this load: (load, [(key, two of one owner)]) (game thread only).
static LIVE_SAID: Mutex<(u32, Vec<(Npc, bool)>)> = Mutex::new((0, Vec::new()));

/// Whether the probe line of `npc` is due (`two`: two scripts of one owner live now): the first per key and load, then
/// the first with two of one owner.
fn live_line_due(load: u32, npc: Npc, two: bool) -> bool {
    let Ok(mut said) = LIVE_SAID.try_lock() else { return false };
    if said.0 != load {
        *said = (load, Vec::new());
    }
    let first = !said.1.iter().any(|(k, _)| *k == npc);
    let first_two = two && !said.1.iter().any(|(k, t)| *k == npc && *t);
    if (first || first_two) && said.1.len() < 2 * talk_keys::REGISTRY_KEYS_MAX {
        said.1.push((npc, two));
    }
    first || first_two
}

/// The probe line's text (pure).
fn live_text(npc: Npc, scripts: usize, live: &[(u32, usize)], two: bool) -> String {
    let owners: Vec<String> = live.iter().map(|(t, k)| format!("{} x{k}", talk_keys::owner_word(*t))).collect();
    format!(
        "talk_sync: key {}/{:#x}: {scripts} scripts, live in {} frames by owner [{}]{}",
        npc.0,
        npc.1,
        talk_keys::LIVE_FRAMES,
        owners.join(" "),
        if two { "; two live of one owner" } else { "" }
    )
}

/// A talk script's owner tag and whether it has a speaker (spec 2026-12-09/09 decision 1): the entity id of the
/// character its instance's owner handle names (the game's lookup, once per (script, handle) a load), else its order
/// among its (ESD, block)'s scripts. 0 (build 25's key) with `talk_key_owner` off and for Melina's ESD 3000 (her
/// lines are placed by decision 4). The first time two or more scripts share an (ESD, block) in a load, their owners
/// are logged (research 1).
///
/// Spec 2026-12-09b/10: under `talk_key_owner` the scripts not updated for 120 frames leave the registry first (logged);
/// a key with two or more scripts gets the live-by-owner probe line.
fn owner_of(npc: Npc, script: usize, handle: u64, load: u32, frame: u32, sw: Switches) -> (u32, bool) {
    if !sw.key_owner && !sw.on_mirror {
        return (0, false);
    }
    let Ok(mut reg) = REGISTRY.try_lock() else { return (0, false) };
    let empty = handle == 0 || handle as u32 == u32::MAX;
    // A lookup that cannot run now (a load) is not cached: the next update asks again.
    let (entity, chr, cache) = match reg.cached(load, npc, script, handle) {
        Some((e, c)) => (e, c, true),
        None if empty => (0, false, true),
        None if !crate::horse_watch::lookup_ready() => (0, false, false),
        None => match crate::horse_watch::chr_by_handle(handle) {
            Some(chr) => (peek::<u32>(chr + CHR_ENTITY), true, true),
            None => (0, false, true),
        },
    };
    let dropped = if sw.key_owner { reg.prune(load, frame) } else { Vec::new() };
    let noted = reg.note(load, npc, Script { script, handle: if cache { handle } else { 0 }, entity, chr, seen_frame: frame });
    let scripts = reg.scripts(load, npc);
    let live = if scripts >= 2 { reg.live_by_owner(load, npc, frame, talk_keys::LIVE_FRAMES) } else { Vec::new() };
    drop(reg);
    for (key, s, idle) in dropped {
        if crate::door_watch::take_line(&DROP_LINES, DROP_LINE_MAX, "talk_sync: dropped script lines") {
            log::info!("talk_sync: key {}/{:#x}: script {s:#x} dropped (no update for {idle} frames)", key.0, key.1);
        }
    }
    if scripts >= 2 {
        let two = live.iter().any(|(_, k)| *k >= 2);
        if live_line_due(load, npc, two) && crate::door_watch::take_line(&LIVE_LINES, LIVE_LINE_MAX, "talk_sync: live-by-owner lines") {
            log::info!("{}", live_text(npc, scripts, &live, two));
        }
    }
    if let Some(owners) = noted.shared
        && crate::door_watch::take_line(&OWNERS_LINES, OWNERS_LINE_MAX, "talk_sync: shared key lines")
    {
        let words: Vec<String> = owners.iter().map(|t| talk_keys::owner_word(*t)).collect();
        log::info!("talk_sync: key {}/{:#x} has {} scripts: owners [{}]", npc.0, npc.1, owners.len(), words.join(" "));
    }
    let tag = if sw.key_owner && npc.0 != unseamless_core::melina_mirror::MELINA_TALK_ESD { noted.tag } else { 0 };
    (tag, chr)
}

/// A line for the other game: a talk's line or its end.
#[derive(Clone, Debug, PartialEq)]
struct Report {
    end: bool,
    base: i32,
    line: i32,
    /// `talk_watch`'s "sent" line, written when the report goes out.
    probe: Option<String>,
}

/// Which cap a log line counts against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Line {
    /// Build 21's start line (one per start, no cap).
    Info,
    /// Build 21's skipped repeat line ([`REPEAT_LINES_MAX`]).
    Repeat,
    /// The classification lines ([`CLASS_LINES_MAX`]).
    Class,
    /// Absorbed / not started / given up ([`ECHO_LINES_MAX`]).
    Echo,
    /// The D lines ([`QUIET_LINES_MAX`]).
    Quiet,
    /// `talk_watch`'s lines ([`WATCH_LOAD_MAX`] a load).
    Watch,
    /// `talk_watch`'s line of a talk (base, line): identical repeats folded (spec 2026-12-09/09 decision 5).
    WatchTalk(i32, i32),
}

/// What an update decided; `on_update` carries it out after the state's lock is let go.
#[derive(Default, Debug)]
struct Actions {
    reports: Vec<Report>,
    /// Start this talk (base) on the instance.
    start: Option<i32>,
    /// End the instance's talk.
    end: bool,
    /// Move the instance's line on (elapsed = duration).
    skip_line: bool,
    logs: Vec<(Line, String)>,
    /// This script's talk was classified the boss's (its ESD id, for the boss question probe).
    boss_esd: Option<i32>,
}

impl Actions {
    fn log(&mut self, kind: Line, text: String) {
        self.logs.push((kind, text));
    }
}

/// Received lines / ends into the entries (pure). A report of another base is a new talk for its entry; under
/// `talk_no_echo` a line report of a talk both games play is absorbed (nothing answers it).
fn receive(state: &mut State, msgs: &[(Key, i32, i32, bool)], now: Instant, sw: Switches, out: &mut Actions) {
    for &(k, base, line, ended) in msgs {
        // Spec 2026-12-09/09: with `talk_key_owner` off every key is build 25's (no owner).
        let k = if sw.key_owner { k } else { (k.0, k.1, 0) };
        let entry = state.listened.entry(k).or_insert_with(|| Listened::new(base, line, ended, now));
        if entry.base != base {
            // Build 22 review: the old talk this game started may still play on its instance. A replay marker keeps the
            // talker path from reporting it as this game's own once the new talk's END removes the entry (as `expire`).
            if sw.no_echo && entry.started && entry.start_ti != 0 && matches!(entry.phase, Phase::Started | Phase::SeenPlaying) {
                mark_replaying(&mut state.replaying, k, entry.base);
            }
            entry.new_talk(line, now);
        }
        let absorbed = sw.no_echo && !ended && entry.phase == Phase::Both;
        entry.base = base;
        entry.line = line;
        entry.ended = ended;
        entry.at = now;
        if absorbed {
            out.log(Line::Echo, format!("talk_sync: a report of talk {base} line {line} absorbed (both games play it)"));
        }
        if sw.watch {
            let own = state.own.get(&k).map_or_else(|| "none".to_string(), Own::text);
            let what = if ended { "END" } else { "line" };
            out.log(
                Line::WatchTalk(base, line),
                format!(
                    "talk_sync: received {what} talk {base} line {line} ESD {} block {:#x}{} — own {own}, entry {}",
                    k.0,
                    k.1,
                    owner_text(k.2),
                    entry.text()
                ),
            );
        }
    }
}

/// Entries with no news for [`REMOTE_STALE`] go (pure). Under `talk_no_echo` one this game started that may still
/// play leaves a replay marker, so the talker path does not report the replay as this game's own.
fn expire(state: &mut State, now: Instant, sw: Switches) {
    let replaying = &mut state.replaying;
    state.listened.retain(|k, l| {
        let keep = now.saturating_duration_since(l.at) < REMOTE_STALE;
        if !keep && sw.no_echo && l.started && matches!(l.phase, Phase::Started | Phase::SeenPlaying) {
            mark_replaying(replaying, *k, l.base);
        }
        keep
    });
}

/// A talk this game started for the other player that may still play with no entry for it: the talker path keeps it
/// quiet while that instance plays `base` (pure; at most [`REPLAYING_MAX`] markers).
fn mark_replaying(replaying: &mut HashMap<Key, i32>, k: Key, base: i32) {
    if replaying.len() >= REPLAYING_MAX && !replaying.contains_key(&k) {
        replaying.clear();
    }
    replaying.insert(k, base);
}

/// What the listener part leaves for the rest of the update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Flow {
    /// Drop the entry.
    remove: bool,
    /// Drop this game's own record of the script (what this game plays for the other player is not reported back).
    own_remove: bool,
    /// Go on to the talker path (this game's own copy).
    talker: bool,
}

impl Flow {
    const TALKER: Flow = Flow { remove: false, own_remove: false, talker: true };

    fn wait(started: bool) -> Flow {
        Flow { remove: false, own_remove: started, talker: false }
    }
}

/// One talk script's update (pure but for `env`'s answers): the other player's entry for this script first, then this
/// game's own talk (reports). Build 21's logic runs with `talk_no_echo` off; `boss_talk_local` and
/// `boss_death_line_quiet` apply on top.
fn step(state: &mut State, u: &Update, sw: Switches, now: Instant, env: &mut impl Env, out: &mut Actions) {
    if let Some(flow) = listened_step(state, u, sw, now, env, out)
        && !flow.talker
    {
        return;
    }
    if u.listen_only {
        her_own_talk(state, u, out);
        return;
    }
    talker(state, u, sw, now, env, out);
}

/// Melina's own talk script while she is a mirror here (pure): nothing is reported (the talking player's game reports
/// her lines), and a talk her own ESD starts that the listener is not playing is ended.
fn her_own_talk(state: &State, u: &Update, out: &mut Actions) {
    if !u.active {
        return;
    }
    let listening = state.listened.get(&u.key).is_some_and(|l| l.base == u.base) || state.replaying.get(&u.key) == Some(&u.base);
    if !listening {
        out.end = true;
        out.log(Line::Echo, format!("melina_mirror: her own talk {} ended (listen-only)", u.base));
    }
}

/// The other player's entry for this script, if any.
fn listened_step(state: &mut State, u: &Update, sw: Switches, now: Instant, env: &mut impl Env, out: &mut Actions) -> Option<Flow> {
    let State { own, listened, starts, own_played, class_logged, replaying, .. } = state;
    let k = entry_key(listened, u, sw, env, out)?;
    let l = listened.get_mut(&k)?;
    l.ti = u.ti;
    if sw.on_mirror && u.key.0 == unseamless_core::melina_mirror::MELINA_TALK_ESD && !l.ended {
        // Decision 4: a Melina line starts on her mirror's own talk script only.
        match talk_keys::melina_start(u.her, u.coming, u.ti, now.saturating_duration_since(l.first_at)) {
            MelinaStart::Hold => {
                if !l.held_logged {
                    l.held_logged = true;
                    out.log(Line::Echo, format!("talk_sync: line {} of {} held for the mirror", l.line, l.base));
                }
                return Some(Flow::wait(false));
            }
            MelinaStart::Start if l.phase != Phase::None && l.start_ti != u.ti => {
                // Her mirror appeared mid-talk: the current line starts on it (the entry starts over).
                l.started = false;
                l.start_ti = 0;
                l.start_at = None;
                l.tries = 0;
                l.phase = Phase::None;
                out.log(Line::Echo, format!("talk_sync: line {} of {} started on the mirror (mid-talk)", l.line, l.base));
            }
            _ => {}
        }
    }
    if sw.boss_local && l.boss.is_none() && !l.ended {
        // A: the NPC's talk here is classified once per reported base, by this game's own instance's owner.
        let c = env.classify(u.owner);
        l.boss = Some(c.boss);
        classified(u, l.base, &c, sw, class_logged, out);
    }
    // Decision 3: a talk this game started on this instance (or still replays) is never "both play it".
    let ours = sw.key_owner
        && (starts.get(&u.key).is_some_and(|s| s.ti == u.ti && s.key.2 == l.base) || replaying.get(&u.key) == Some(&l.base));
    let flow = if sw.boss_local && l.boss == Some(true) && !l.ended {
        // A: a boss's talk plays from each game's own copy; the report is kept only to absorb its repeats.
        Flow::TALKER
    } else if sw.no_echo && ours && l.phase == Phase::None && !l.ended && u.active && u.base == l.base {
        // This game's own start of it (an entry that began again): followed as started here, never absorbed as both
        // games playing it.
        l.started = true;
        l.phase = Phase::SeenPlaying;
        l.start_ti = u.ti;
        l.start_seen = now;
        l.start_load = u.load;
        Flow::wait(true)
    } else if sw.no_echo {
        listen_new(u, l, starts, own_played, sw, now, out)
    } else {
        listen_old(u, l, starts, sw, now, out);
        // Build 21: a finished entry goes, and what this game plays for the other player is not reported back.
        Flow { remove: l.ended, own_remove: true, talker: false }
    };
    if flow.remove {
        listened.remove(&k);
    }
    if flow.own_remove {
        own.remove(&u.key);
    }
    Some(flow)
}

/// The entry this update plays (spec 2026-12-09/09 decision 3): its own key; with `talk_key_owner`, else a build 25
/// peer's (no owner); else, on the first script of the (ESD, block), an entry whose owner no script here has (logged
/// once: the line plays on the first script, as build 25).
fn entry_key(listened: &mut HashMap<Key, Listened>, u: &Update, sw: Switches, env: &mut impl Env, out: &mut Actions) -> Option<Key> {
    if listened.contains_key(&u.key) {
        return Some(u.key);
    }
    if !sw.key_owner {
        return None;
    }
    let plain = (u.key.0, u.key.1, 0);
    if listened.contains_key(&plain) {
        return Some(plain);
    }
    let npc = (u.key.0, u.key.1);
    let k = *listened.keys().find(|k| (k.0, k.1) == npc && k.2 != 0)?;
    if env.owner_here(npc, u.load, k.2) || env.first_script(npc, u.load) != Some(u.script) {
        return None;
    }
    let l = listened.get_mut(&k)?;
    if !l.owner_logged {
        l.owner_logged = true;
        out.log(
            Line::Echo,
            format!(
                "talk_sync: no talk script here has owner {} of ESD {} block {:#x} - talk {} plays on the first script {:#x}",
                talk_keys::owner_word(k.2),
                k.0,
                k.1,
                l.base,
                u.script
            ),
        );
    }
    Some(k)
}

/// Build 21's listener (`talk_no_echo` off): play the other player's conversation on this game's instance.
fn listen_old(u: &Update, l: &mut Listened, starts: &mut HashMap<Key, LastStart>, sw: Switches, now: Instant, out: &mut Actions) {
    let (ti, active, base, line) = (u.ti, u.active, u.base, u.line);
    if active && let Some(s) = starts.get_mut(&u.key) {
        // The instance a start was made on is seen playing it (values of this update, no read of another instance).
        note_live(s, ti, active, base, now);
    }
    if l.ended {
        if l.started && active && base == l.base {
            out.end = true;
        }
        return;
    }
    if active && base == l.base && !l.started {
        // Both games play these lines themselves (an NPC's ambient lines near both players): nothing to
        // follow, and not a conversation that blocks talking to the NPC.
        l.ended = true;
        return;
    }
    if !active || base != l.base {
        if active && !l.started {
            // This player is in its own conversation with the NPC: leave it alone.
            return;
        }
        start_or_skip(u, l, starts, sw, now, out);
        return;
    }
    if l.started && line < l.line {
        // The talker is further on (it advanced or skipped): end this line now; the game's own line driver
        // moves to the next one (one line per frame).
        out.skip_line = true;
    }
}

/// Start the other player's talk on this instance, unless `talk_once` says it was just started (build 21's rule and
/// its line); under `talk_no_echo` a skipped start is done (the other instance plays it), a made one is `started`.
fn start_or_skip(u: &Update, l: &mut Listened, starts: &mut HashMap<Key, LastStart>, sw: Switches, now: Instant, out: &mut Actions) {
    let start_key: StartKey = (u.key.0, u.key.1, l.base, l.line);
    let last = starts.get(&u.key).copied();
    if sw.talk_once && !listen_due(last.as_ref(), start_key, u.ti, now) {
        // Spec 2026-12-05b/06 item 2 and its review: the same line of the same NPC again within 0.5 s on the same
        // instance (not yet active a frame after the start), or the same talk on another script's instance while
        // the first one plays it: not started again.
        l.started = true;
        if sw.no_echo {
            l.phase = Phase::Done;
        }
        if let Some(prev) = last
            && !prev.skip_logged
        {
            if let Some(s) = starts.get_mut(&u.key) {
                s.skip_logged = true;
            }
            out.log(
                Line::Repeat,
                format!(
                    "talk_sync: the other player's talk {} (line {}) of ESD {} block {:#x} was started {:.0} ms ago by talk script {:#x}; not started again for talk script {:#x}",
                    l.base,
                    l.line,
                    u.key.0,
                    u.key.1,
                    now.saturating_duration_since(prev.at).as_secs_f32() * 1000.0,
                    prev.script,
                    u.script
                ),
            );
        }
        return;
    }
    if starts.len() >= 64 {
        starts.retain(|_, s| now.saturating_duration_since(s.at.max(s.live_at)) < Duration::from_secs(2));
    }
    starts.insert(u.key, LastStart { key: start_key, at: now, script: u.script, ti: u.ti, live_at: now, skip_logged: false });
    let retry = if l.tries > 0 { format!(" — retry {}", l.tries) } else { String::new() };
    out.log(
        Line::Info,
        format!(
            "talk_sync: playing the other player's talk {} (line {}) here (talk script {:#x}, ESD {} block {:#x}{}; speaker present {}){retry}",
            l.base,
            l.line,
            u.script,
            u.key.0,
            u.key.1,
            if u.key.2 != 0 { format!(", owner {}", talk_keys::owner_word(u.key.2)) } else { String::new() },
            if u.speaker { "yes" } else { "no" }
        ),
    );
    out.start = Some(l.base);
    l.started = true;
    if sw.no_echo {
        l.phase = Phase::Started;
        l.start_ti = u.ti;
        l.start_at = Some(now);
        l.start_seen = now;
        l.start_load = u.load;
        l.tries += 1;
    }
}

/// `talk_no_echo`'s listener (B, C): none -> both (this game plays it, or played it within [`OWN_RECENT`]) or started;
/// started -> seen_playing (or retried, then given up); seen_playing -> done; done is never started again.
fn listen_new(
    u: &Update,
    l: &mut Listened,
    starts: &mut HashMap<Key, LastStart>,
    own_played: &HashMap<(Key, i32), Instant>,
    sw: Switches,
    now: Instant,
    out: &mut Actions,
) -> Flow {
    let playing_it = u.active && u.base == l.base;
    if u.active && let Some(s) = starts.get_mut(&u.key) {
        note_live(s, u.ti, u.active, u.base, now);
    }
    if start_gone(l, u, playing_it, now) {
        // Review of spec 2026-12-06/07: the instance the talk was started on is gone (a reload rebuilt the NPC's talk
        // script): this instance takes the entry over (it starts the talk again, or carries out the talker's END),
        // as build 21's listener did; a talk that already played stays done.
        out.log(
            Line::Echo,
            format!(
                "talk_sync: talk {} line {}: the talk instance it was started on is gone — taken over by talk script {:#x}",
                l.base, l.line, u.script
            ),
        );
        l.started = false;
        l.start_ti = 0;
        l.start_at = None;
        l.tries = 0;
        if matches!(l.phase, Phase::Started | Phase::SeenPlaying) {
            l.phase = Phase::None;
        }
    } else if l.start_ti == u.ti {
        l.start_seen = now;
    }
    if l.ended {
        if l.started && l.start_ti != 0 && l.start_ti != u.ti {
            // The talker's END is carried out by the instance it was started on (its own update).
            return Flow::wait(true);
        }
        if l.started && playing_it {
            out.end = true;
        }
        // A talk this game did not start leaves the own record alone: its own END still goes.
        return Flow { remove: true, own_remove: l.started, talker: !l.started };
    }
    match l.phase {
        Phase::None => {
            if playing_it {
                // Both games play it: kept (absorbing the other's reports) until the talker's END, a new base or
                // this game's own copy ending; the own record stays, so this game's own END is sent.
                l.phase = Phase::Both;
                l.both_here = true;
                out.log(
                    Line::Echo,
                    format!("talk_sync: a report of talk {} line {} absorbed (both games play it)", l.base, l.line),
                );
                return Flow::TALKER;
            }
            if let Some(&t) = own_played.get(&(u.key, l.base))
                && played_here(now.saturating_duration_since(t), l.first_line)
            {
                l.phase = Phase::Both;
                out.log(
                    Line::Echo,
                    format!(
                        "talk_sync: talk {} line {} from a report not started — this game played it {:.1} s ago",
                        l.base,
                        l.line,
                        now.saturating_duration_since(t).as_secs_f32()
                    ),
                );
                return Flow::TALKER;
            }
            if u.active {
                // This player is in its own conversation with the NPC: leave it alone.
                return Flow::wait(false);
            }
            start_or_skip(u, l, starts, sw, now, out);
            Flow::wait(l.started)
        }
        Phase::Started => {
            if l.start_ti != u.ti {
                return Flow::wait(true);
            }
            if playing_it {
                l.phase = Phase::SeenPlaying;
                if u.line < l.line {
                    out.skip_line = true;
                }
                return Flow::wait(true);
            }
            if l.start_at.is_some_and(|t| now.saturating_duration_since(t) >= START_TAKE) {
                if l.tries > START_RETRIES {
                    l.phase = Phase::Done;
                    out.log(
                        Line::Echo,
                        format!(
                            "talk_sync: talk {} line {} never started here after {START_RETRIES} retries — given up",
                            l.base, l.line
                        ),
                    );
                } else if !u.active {
                    start_or_skip(u, l, starts, sw, now, out);
                }
            }
            Flow::wait(true)
        }
        Phase::SeenPlaying => {
            if l.start_ti != u.ti {
                return Flow::wait(true);
            }
            if playing_it {
                if u.line < l.line {
                    // The talker is further on: end this line; the game's own line driver moves on.
                    out.skip_line = true;
                }
                return Flow::wait(true);
            }
            // It played and stopped: never started again until a report of another base.
            l.phase = Phase::Done;
            Flow::wait(true)
        }
        Phase::Done => Flow::wait(l.started),
        Phase::Both => {
            if l.both_here && !playing_it {
                // This game's own copy ended (its END goes from the talker path now).
                return Flow { remove: true, own_remove: false, talker: true };
            }
            Flow::TALKER
        }
    }
}

/// Whether the instance `l`'s talk was started on is gone, seen from another update `u` of its script (pure): another
/// instance, and the started one not updated for [`START_GONE`]; or the same address in a later load no longer playing
/// the talk (a rebuilt script at the old address).
fn start_gone(l: &Listened, u: &Update, playing_it: bool, now: Instant) -> bool {
    if !l.started || l.start_ti == 0 {
        return false;
    }
    if l.start_ti != u.ti {
        return now.saturating_duration_since(l.start_seen) > START_GONE;
    }
    u.load != l.start_load && !playing_it
}

/// Whether a report whose first line was `first_line` is of a talk this game's own copy played `ago` (pure): a late
/// report of the same play ([`OWN_RECENT`]), or, from line 0, only just after it ([`OWN_RECENT_FIRST`]): later, a
/// line-0 report is the other player's new conversation (the same greeting talk id) and is played here.
fn played_here(ago: Duration, first_line: i32) -> bool {
    ago <= if first_line > 0 { OWN_RECENT } else { OWN_RECENT_FIRST }
}

/// This game's own talk on the script: report its line changes and its end (build 21), but never a boss's talk (A) nor
/// a death line D ended; under `talk_no_echo` remember what it played and keep a replay quiet.
fn talker(state: &mut State, u: &Update, sw: Switches, now: Instant, env: &mut impl Env, out: &mut Actions) {
    if sw.no_echo {
        if let Some(&b) = state.replaying.get(&u.key) {
            if u.active && u.base == b {
                // The other player's talk this game started, still playing after its entry expired.
                return;
            }
            state.replaying.remove(&u.key);
        }
        if u.active {
            own_played_put(&mut state.own_played, (u.key, u.base), now);
        }
    }
    let last = state.own.get(&u.key).copied();
    if !u.active {
        if let Some(mut o) = last {
            // Spec 2026-12-09/09 decision 2: the key's END waits until none of its scripts was active for 2 frames (or
            // 0.25 s, should the frame count stand still).
            let idle = u.frame.wrapping_sub(o.last_active);
            // Spec 2026-12-09b/10 decision 1: only another script still in the registry holds it.
            let held = sw.key_owner
                && !talk_keys::end_due(idle)
                && now.saturating_duration_since(o.last_active_at) < END_IDLE_MAX
                && env.others_live((u.key.0, u.key.1), u.load, u.key.2, u.script, u.frame);
            if held {
                if talk_keys::key_playing(&[u.active, idle == 0]) && o.reported && !o.end_held {
                    o.end_held = true;
                    state.own.insert(u.key, o);
                    out.log(Line::Echo, format!("talk_sync: END for {} held - another script of the key still plays", o.base));
                }
                return;
            }
            state.own.remove(&u.key);
            if o.reported {
                let probe = sw.watch.then(|| sent_text(u.key, true, o.base, o.line, "none", state.listened.get(&u.key)));
                out.reports.push(Report { end: true, base: o.base, line: o.line, probe });
            }
        }
        return;
    }
    let mut rec = match last {
        Some(o) if o.base == u.base => Own { line: u.line, last_active: u.frame, last_active_at: now, ..o },
        _ => {
            let boss = if sw.boss_local || sw.quiet || sw.watch {
                let c = env.classify(u.owner);
                classified(u, u.base, &c, sw, &mut state.class_logged, out);
                c.boss
            } else {
                false
            };
            Own {
                base: u.base,
                line: u.line,
                boss,
                reported: false,
                muted: false,
                since: now,
                quiet_done: false,
                last_active: u.frame,
                last_active_at: now,
                end_held: false,
            }
        }
    };
    if sw.quiet {
        quiet_step(&mut rec, &mut state.quiet, u, now, env, sw, out);
    }
    let changed = last.map(|o| (o.base, o.line)) != Some((u.base, u.line));
    if changed && !(rec.boss && sw.boss_local) && !rec.muted {
        rec.reported = true;
        let probe = sw.watch.then(|| sent_text(u.key, false, u.base, u.line, &rec.text(), state.listened.get(&u.key)));
        out.reports.push(Report { end: false, base: u.base, line: u.line, probe });
    }
    if last != Some(rec) {
        state.own.insert(u.key, rec);
    }
}

/// `talk_watch` probe 1's "sent" line (pure).
fn sent_text(key: Key, end: bool, base: i32, line: i32, own: &str, entry: Option<&Listened>) -> String {
    let what = if end { "END" } else { "line" };
    let entry = entry.map_or_else(|| "none".to_string(), Listened::text);
    format!("talk_sync: sent {what} talk {base} line {line} ESD {} block {:#x}{} — own {own}, entry {entry}", key.0, key.1, owner_text(key.2))
}

/// A key's owner for the probe lines (pure): nothing for none.
fn owner_text(tag: u32) -> String {
    if tag == 0 { String::new() } else { format!(" owner {}", talk_keys::owner_word(tag)) }
}

/// Remember that this game's own copy plays (script, base) now (pure), at most [`OWN_PLAYED_MAX`] entries (the oldest
/// goes).
fn own_played_put(map: &mut HashMap<(Key, i32), Instant>, key: (Key, i32), now: Instant) {
    if map.len() >= OWN_PLAYED_MAX
        && !map.contains_key(&key)
        && let Some(oldest) = map.iter().min_by_key(|(_, t)| **t).map(|(k, _)| *k)
    {
        map.remove(&oldest);
    }
    map.insert(key, now);
}

/// Whether a talk that began at `since` may be the death line of a death at `dead_at` (pure): it began no earlier than
/// [`QUIET_EARLY`] before the 0 HP and no later than `after` after it ([`QUIET_FIRST`] for the death line itself,
/// [`QUIET_WINDOW`] for its restarts).
fn quiet_due(since: Instant, dead_at: Instant, after: Duration) -> bool {
    since.checked_add(QUIET_EARLY).is_some_and(|t| t >= dead_at) && dead_at.checked_add(after).is_some_and(|t| since <= t)
}

/// D (`boss_death_line_quiet`): this player's death line, the first boss talk of this game's own that began as this
/// player died, is ended at once while another player is alive, and so are its restarts (at most [`QUIET_REENDS_MAX`]
/// a death); any other boss talk plays. Looked at during the talk's first [`QUIET_EARLY`].
fn quiet_step(rec: &mut Own, quiet: &mut Quiet, u: &Update, now: Instant, env: &mut impl Env, sw: Switches, out: &mut Actions) {
    if !rec.boss || rec.muted || rec.quiet_done {
        return;
    }
    if now.saturating_duration_since(rec.since) > QUIET_EARLY {
        rec.quiet_done = true;
        return;
    }
    let d = env.down();
    let Some(dead_at) = d.dead_at else { return };
    rec.quiet_done = true;
    if quiet.death != Some(dead_at) {
        *quiet = Quiet { death: Some(dead_at), ..Quiet::default() };
    }
    let ms = now.saturating_duration_since(dead_at).as_millis();
    let restart = match quiet.line {
        None => false,
        Some(line) if line == (u.key, rec.base) => true,
        Some((_, first)) => {
            // Not this death's line: a phase or death line of the boss (the partner's doing) plays.
            if sw.watch && quiet_due(rec.since, dead_at, QUIET_WINDOW) {
                out.log(
                    Line::Watch,
                    format!("talk_sync: boss line {} kept ({ms} ms after 0 HP; this death's line was {first})", rec.base),
                );
            }
            return;
        }
    };
    if !quiet_due(rec.since, dead_at, if restart { QUIET_WINDOW } else { QUIET_FIRST }) {
        return;
    }
    if d.others == 0 {
        if sw.watch {
            out.log(Line::Watch, format!("talk_sync: this player's boss line {} kept (nobody else fights)", rec.base));
        }
        return;
    }
    if restart {
        if quiet.reends >= QUIET_REENDS_MAX {
            if sw.watch {
                out.log(
                    Line::Watch,
                    format!(
                        "talk_sync: this player's boss line {} not ended ({QUIET_REENDS_MAX} restarts ended this death already)",
                        rec.base
                    ),
                );
            }
            return;
        }
        quiet.reends += 1;
    } else {
        quiet.line = Some((u.key, rec.base));
    }
    rec.muted = true;
    out.end = true;
    out.log(
        Line::Quiet,
        format!("talk_sync: this player's boss line {} ended ({ms} ms after 0 HP; {} other player(s) still fight)", rec.base, d.others),
    );
    if sw.watch {
        out.log(
            Line::Watch,
            format!(
                "talk_sync: boss line end {} of this death: talk {} ESD {} block {:#x}, {ms} ms after 0 HP, restarted {}",
                1 + quiet.reends,
                rec.base,
                u.key.0,
                u.key.1,
                if restart { "yes" } else { "no" }
            ),
        );
    }
}

/// A talk was classified: the line for a boss's (A, or `talk_watch`), and for another while a fight is near
/// (`talk_watch`, probe 2), once per (script, base) among the last [`CLASS_LOGGED_MAX`].
fn classified(u: &Update, base: i32, c: &Class, sw: Switches, logged: &mut Vec<(Key, i32)>, out: &mut Actions) {
    if c.boss {
        out.boss_esd = Some(u.key.0);
    }
    let fight_near = c.view.bars.iter().any(|h| *h as u32 != u32::MAX)
        || c.view.last_fight_ago.is_some_and(|a| a <= crate::boss_rules::BOSS_TALK_WINDOW);
    let worth = if c.boss { sw.boss_local || sw.watch } else { sw.watch && fight_near };
    if !worth || logged.contains(&(u.key, base)) {
        return;
    }
    if logged.len() >= CLASS_LOGGED_MAX {
        logged.remove(0);
    }
    logged.push((u.key, base));
    out.log(Line::Class, class_text(u.key, base, u.owner, c, sw.boss_local));
}

/// The classification line (pure).
fn class_text(key: Key, base: i32, owner: u64, c: &Class, local: bool) -> String {
    let v = &c.view;
    let last = match v.last_fight_ago {
        Some(a) => format!("last fight {:.1} s ago", a.as_secs_f32()),
        None => "no fight seen".to_string(),
    };
    let (verdict, tail) = match (c.boss, local) {
        (true, true) => ("is the boss's", "kept in this game"),
        (true, false) => ("is the boss's", "shared (boss_talk_local off)"),
        (false, _) => ("is not the boss's", "shared"),
    };
    format!(
        "talk_sync: talk {base} of ESD {} block {:#x} {verdict} (owner {owner:#x}; bars {:#x} {:#x} {:#x}; fight bosses {:#x} {:#x} {:#x}, {last}) — {tail}",
        key.0, key.1, v.bars[0], v.bars[1], v.bars[2], v.fight[0], v.fight[1], v.fight[2]
    )
}

/// Carry out an update's decision on this script's own instance (the thread updating it), then the logs and reports.
fn apply(u: &Update, out: Actions, sw: Switches) {
    let game = BASE.load(Ordering::Relaxed);
    for (kind, text) in &out.logs {
        write_line(*kind, text);
    }
    if out.end && game != 0 {
        // SAFETY: the game's talk end (byte-checked at install) on this script's own instance, on the thread
        // updating it.
        unsafe { std::mem::transmute::<usize, extern "win64" fn(usize)>(game + END_OFFSET)(u.ti) };
    }
    if let Some(base) = out.start
        && game != 0
    {
        let began = Instant::now();
        // SAFETY: the game's talk start (byte-checked at install) on this script's own instance, on the
        // thread updating it: talk id, a2 -1 (timed by the voice), flag -1, unskippable, style 0.
        unsafe {
            std::mem::transmute::<usize, extern "win64" fn(usize, i32, i32, i32, u8, u8)>(game + START_OFFSET)(
                u.ti, base, -1, -1, 1, 0,
            )
        };
        // Spec 2026-12-09b/14 decision 2: the listener line 0.5 s in.
        if let Ok(mut c) = VOICE_CHECK.try_lock() {
            *c = Some((u.ti, u.load, began));
        }
        // Probe 5 (sweep point 9): the time the relayed start takes.
        let took = began.elapsed();
        if sw.watch && took > SLOW_START && crate::door_watch::take_line(&SLOW_LINES, SLOW_LINES_MAX, "talk_sync: slow talk starts") {
            log::info!("talk_sync: talk start took {} ms (talk {base}, ESD {})", took.as_millis(), u.key.0);
        }
    }
    if out.skip_line {
        let duration = peek::<f32>(u.ti + TI_DURATION);
        // SAFETY: the instance's own elapsed-time field, which its line driver reads and resets.
        unsafe { ((u.ti + TI_ELAPSED) as *mut f32).write_volatile(duration) };
    }
    if !out.reports.is_empty() && in_session() {
        let name = crate::flag_sync::own_name();
        // Spec 2026-12-09/09: the owner as a 5th field (an END carries its last line before it; a build 25 peer reads
        // neither for an END).
        let owner = talk_keys::owner_word(u.key.2);
        for r in out.reports {
            let (kind, who) = match (r.end, owner.is_empty()) {
                (true, true) => (KIND_END, format!("{name}|{}|{}", u.key.0, u.key.1)),
                (true, false) => (KIND_END, format!("{name}|{}|{}|{}|{owner}", u.key.0, u.key.1, r.line)),
                (false, true) => (KIND_LINE, format!("{name}|{}|{}|{}", u.key.0, u.key.1, r.line)),
                (false, false) => (KIND_LINE, format!("{name}|{}|{}|{}|{owner}", u.key.0, u.key.1, r.line)),
            };
            crate::progress::report(kind, r.base as u32, who);
            if let Some(p) = r.probe {
                write_line(Line::WatchTalk(r.base, r.line), &p);
            }
        }
    }
    if let Some(esd) = out.boss_esd
        && sw.watch
        && let Ok(mut list) = BOSS_TIS.try_lock()
    {
        boss_put(&mut list, u.ti, crate::world_load::seq(), esd);
    }
}

/// Spec 2026-12-09b/14 decision 2 (inside the update of the instance a relayed line was started on, 0.5 s after the
/// start): whether its voice started, from the instance's own fields (log only).
fn voice_check(u: &Update, now: Instant) {
    let Ok(mut c) = VOICE_CHECK.try_lock() else { return };
    let Some((ti, load, at)) = *c else { return };
    if load != u.load {
        *c = None;
        return;
    }
    if ti != u.ti || now.saturating_duration_since(at) < VOICE_AFTER {
        return;
    }
    *c = None;
    drop(c);
    let text = voice_text(
        (u.base, u.line),
        peek::<i32>(u.ti + TI_VOICE),
        peek::<u8>(u.ti + TI_VOICE_PENDING) != 0,
        u.active,
        (peek::<f32>(u.ti + TI_ELAPSED), peek::<f32>(u.ti + TI_DURATION)),
        u.speaker,
    );
    if crate::door_watch::take_line(&VOICE_LINES, VOICE_LINES_MAX, "talk_sync: relayed line voice lines") {
        log::info!("{text}");
    }
}

/// The listener line (pure): the line, its TalkParam voice id (none: -1), whether the voice start is still pending (the
/// line start's +0x2E not yet cleared by an update), and the talk state.
fn voice_text(talk: (i32, i32), voice: i32, pending: bool, active: bool, time: (f32, f32), speaker: bool) -> String {
    let voice = if voice < 0 { "none".to_string() } else { voice.to_string() };
    format!(
        "talk_sync: relayed line {}/{} 0.5 s in: voice {voice} lip-sync {} (talk state {}, {:.1} of {:.1} s, speaker {})",
        talk.0,
        talk.1,
        if pending { "pending" } else { "started" },
        if active { "active" } else { "not active" },
        time.0,
        time.1,
        if speaker { "present" } else { "absent" }
    )
}

/// One log line under its cap.
fn write_line(kind: Line, text: &str) {
    let ok = match kind {
        Line::Info => true,
        Line::Repeat => crate::door_watch::take_line(&REPEAT_LINES, REPEAT_LINES_MAX, "talk_sync: skipped repeats"),
        Line::Class => crate::door_watch::take_line(&CLASS_LINES, CLASS_LINES_MAX, "talk_sync: talk classification lines"),
        Line::Echo => crate::door_watch::take_line(&ECHO_LINES, ECHO_LINES_MAX, "talk_sync: absorbed, not started and given-up talks"),
        Line::Quiet => crate::door_watch::take_line(&QUIET_LINES, QUIET_LINES_MAX, "talk_sync: ended death lines"),
        Line::Watch => watch_take(),
        Line::WatchTalk(base, line) => {
            // Spec 2026-12-09/09 decision 5: an identical repeat of one of the last two lines is counted, not written.
            let Ok((write, said)) = FOLD.try_lock().map(|mut f| f.admit(text, base, line)) else { return };
            for (b, l, n) in said {
                if watch_take() {
                    log::info!("talk_sync: {n} repeats of line {b}/{l} folded");
                }
            }
            write && watch_take()
        }
    };
    if ok {
        log::info!("{text}");
    }
}

/// talk_watch's repeat folding (spec 2026-12-09/09 decision 5).
static FOLD: Mutex<talk_keys::Fold> = Mutex::new(talk_keys::Fold::new());

/// `talk_watch`'s lines: at most [`WATCH_LOAD_MAX`] a load, with one cap line.
static WATCH_CAP: Mutex<LoadCap> = Mutex::new(LoadCap::new());

fn watch_take() -> bool {
    let load = crate::world_load::seq();
    let Ok(mut cap) = WATCH_CAP.try_lock() else { return false };
    match cap.admit(load, WATCH_LOAD_MAX) {
        Admit::Log => true,
        Admit::Cap => {
            log::info!("talk_sync: talk_watch lines: {WATCH_LOAD_MAX} in load L{load}; no more until the next load");
            false
        }
        Admit::Skip => false,
    }
}

/// A per-load line budget.
struct LoadCap {
    load: u32,
    lines: u32,
    cap_said: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Admit {
    Log,
    Cap,
    Skip,
}

impl LoadCap {
    const fn new() -> LoadCap {
        LoadCap { load: 0, lines: 0, cap_said: false }
    }

    /// Whether one more line goes in load `load` (pure): `max` a load, then the one cap line.
    fn admit(&mut self, load: u32, max: u32) -> Admit {
        if load != self.load {
            *self = LoadCap { load, ..LoadCap::new() };
        }
        if self.lines < max {
            self.lines += 1;
            return Admit::Log;
        }
        if self.cap_said {
            return Admit::Skip;
        }
        self.cap_said = true;
        Admit::Cap
    }
}

/// Talk instances classified the boss's (instance, load, talk ESD id), for the boss question probe's ESD.
const BOSS_TIS_MAX: usize = 16;
static BOSS_TIS: Mutex<Vec<(usize, u32, i32)>> = Mutex::new(Vec::new());
/// A boss question: (talk instance, env, answer).
type QuestionKey = (usize, u32, i32);
/// Boss questions already written in a load: (load, questions).
type QuestionsSeen = (u32, Vec<QuestionKey>);
static QUESTIONS_SEEN: Mutex<QuestionsSeen> = Mutex::new((0, Vec::new()));
const QUESTIONS_SEEN_MAX: usize = 256;

/// Keep a boss talk instance for `load` (pure): other loads' entries go, at most [`BOSS_TIS_MAX`].
fn boss_put(list: &mut Vec<(usize, u32, i32)>, ti: usize, load: u32, esd: i32) {
    list.retain(|e| e.1 == load && e.0 != ti);
    if list.len() >= BOSS_TIS_MAX {
        list.remove(0);
    }
    list.push((ti, load, esd));
}

/// Whether a boss question is new in `load` (pure): once per (instance, env, answer) a load, at most
/// [`QUESTIONS_SEEN_MAX`] remembered.
fn question_new(seen: &mut QuestionsSeen, load: u32, key: QuestionKey) -> bool {
    if seen.0 != load {
        seen.0 = load;
        seen.1.clear();
    }
    if seen.1.contains(&key) || seen.1.len() >= QUESTIONS_SEEN_MAX {
        return false;
    }
    seen.1.push(key);
    true
}

/// From solo_rules' talk question hook (live switch `talk_watch`, probe 3): a question a boss's talk script asked
/// (`ti` its talk instance, `env+0x18`), once per (instance, env, answer) a load, at most [`QUESTION_LINES_MAX`] a
/// session. Env 52 / 235 / 19 are answered "solo" globally by solo_rules; this shows whether boss scripts ask them.
pub(crate) fn note_boss_question(ti: usize, id: u32, value: i32) {
    if ti < 0x10000 || !crate::door_watch::cap_open(&QUESTION_LINES, QUESTION_LINES_MAX) {
        return;
    }
    let owner = peek::<u64>(ti + TI_OWNER);
    if owner == 0 || owner as u32 == u32::MAX || !crate::boss_rules::is_fight_boss(owner) {
        return;
    }
    let load = crate::world_load::seq();
    {
        let Ok(mut seen) = QUESTIONS_SEEN.try_lock() else { return };
        if !question_new(&mut seen, load, (ti, id, value)) {
            return;
        }
    }
    if !crate::door_watch::take_line(&QUESTION_LINES, QUESTION_LINES_MAX, "talk_sync: boss talk questions") {
        return;
    }
    let esd = BOSS_TIS.try_lock().ok().and_then(|list| list.iter().find(|e| e.0 == ti && e.1 == load).map(|e| e.2));
    match esd {
        Some(esd) => log::info!("talk_sync: boss talk question env {id} -> {value} (ESD {esd})"),
        None => log::info!(
            "talk_sync: boss talk question env {id} -> {value} (ESD not seen yet: talk instance {ti:#x}, owner {owner:#x})"
        ),
    }
}

// ---- The grace talk's commands (docs/plans/2026-12-06/06-melina-shared-outcome.md Part A; 2026-12-07c/07) ----------
//
// Build 22's poll of WorldTalkMan+0x9350 is retired (spec 2026-12-07c/07 decision 7, PORT item 132): that object is
// not the grace talk (the poll read garbage, every command line said "controller ... unknown"). Static, 2.7.2.0: the
// grace talk's controller is stepped inside TalkScript::Update, and talk command 128's single caller is the talk event
// handler `0x140EA87F0`, which runs inside that update: the script whose update began last ([`LAST_SCRIPT`]) is the one
// that issued the command. The command lines name it, whether rcx is its instance's controller and the state.

/// The talk instance's controller of a spawned character (talk commands 128 / 129 call through `[ti+0xA8]`).
pub(crate) const TI_CONTROLLER: usize = 0xA8;
/// The controller (`CSTalkDynamicChrCtrl`): its state (0 None, 1 Create, 2 WaitActivate, 3 Active, 4 Disappear,
/// 5 Remove; vtable +0x50 returns it), the spawned character, the spawn and dismiss requests (bytes set by commands
/// 128 / 129).
pub(crate) const CTRL_STATE: usize = 0x40;
pub(crate) const CTRL_SPAWNED: usize = 0xA8;
pub(crate) const CTRL_SPAWN_ASKED: usize = 0xB0;
/// Talk command 128 (spawn a talk character: rcx the controller, then eight arguments; stored only while the
/// controller's state is 0) and 129 (dismiss: rcx, edx, a float in xmm2; stored only in states 2-3; returns nothing its
/// caller reads). Each prologue covers the 15 bytes the hook library moves (whole instructions; no relative operand)
/// and the next instruction.
pub(crate) const MELINA_SPAWN_OFFSET: usize = 0x1_40e9_f080 - 0x1_4000_0000;
const MELINA_SPAWN_PROLOGUE: [u8; 20] =
    [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x6C, 0x24, 0x10, 0x48, 0x89, 0x74, 0x24, 0x18, 0x57, 0x48, 0x83, 0xEC, 0x20];
pub(crate) const MELINA_DISMISS_OFFSET: usize = 0x1_40e9_f120 - 0x1_4000_0000;
const MELINA_DISMISS_PROLOGUE: [u8; 20] =
    [0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x30, 0x48, 0x8B, 0x01, 0x8B, 0xFA, 0x0F, 0x29, 0x74, 0x24, 0x20];
/// The talk start (the same function as [`START_OFFSET`], which the listener calls): its first eight instructions.
const TALK_START_HOOK_OFFSET: usize = 0x1_40e9_ce20 - 0x1_4000_0000;
const TALK_START_HOOK_PROLOGUE: [u8; 24] = [
    0x48, 0x8B, 0xC4, 0x48, 0x89, 0x58, 0x08, 0x48, 0x89, 0x68, 0x10, 0x48, 0x89, 0x70, 0x18, 0x57, 0x41, 0x54, 0x41, 0x56, 0x48,
    0x83, 0xEC, 0x50,
];
/// Command 129's trampoline as the hook calls it: the controller, the animation (edx), the float in xmm2, r9 inert.
type DismissFn = extern "win64" fn(u64, u64, f32, u64) -> u64;
/// What the 129 hook forwards (hook.rs RETN_ARITY row "talk_sync: talk command 129 (dismiss)").
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const DISMISS_FORWARDS: usize = <DismissFn as crate::hook::Arity>::ARGS;
/// Lines per session, at most (one cap line each).
const COMMAND_LINE_MAX: u32 = 50;
const OUTSIDE_LINE_MAX: u32 = 100;
static SPAWN_LINES: AtomicU32 = AtomicU32::new(0);
static DISMISS_LINES: AtomicU32 = AtomicU32::new(0);
static OUTSIDE_LINES: AtomicU32 = AtomicU32::new(0);
/// The talk start probe is installed (its body runs only then).
static GRACE_HOOKED: AtomicBool = AtomicBool::new(false);
/// The last talk command 128 (spawn) this game ran: its number in this process and when (docs/plans/2026-12-07c/
/// 11-logs-that-last-and-fewer-hitches.md: solo_rules' talk-question window). Set by [`on_spawn`] whatever the switches.
static LAST_SPAWN: Mutex<Option<(u32, Instant)>> = Mutex::new(None);
/// Talk instances the update hook saw in this load (any script, active or not), and the load.
const SEEN_TIS_MAX: usize = 512;
static SEEN_TIS: Mutex<Option<(u32, HashSet<usize>)>> = Mutex::new(None);
/// The script whose update began last: its talk instance and key (values; compared, read only while that update runs).
static LAST_TI: AtomicUsize = AtomicUsize::new(0);
static LAST_KEY: Mutex<Npc> = Mutex::new((0, 0));

fn note_seen_ti(ti: usize) {
    let load = crate::world_load::seq();
    if let Ok(mut g) = SEEN_TIS.try_lock() {
        seen_put(&mut g, ti, load);
    }
}

/// Keep an instance the update hook saw in `load` (pure): another load's set starts over; a full set takes no more.
fn seen_put(set: &mut Option<(u32, HashSet<usize>)>, ti: usize, load: u32) {
    let (l, tis) = set.get_or_insert_with(|| (load, HashSet::new()));
    if *l != load {
        *l = load;
        tis.clear();
    }
    if tis.len() < SEEN_TIS_MAX {
        tis.insert(ti);
    }
}

/// Every talk script update (before the talk_sync switch's gate): the running script's instance and key, and the
/// Melina mirror's part of the update (melina_mirror.rs).
fn note_script(script: usize) {
    LAST_SCRIPT.store(script, Ordering::Relaxed);
    let ti = peek::<usize>(script + SCRIPT_TI);
    LAST_TI.store(ti, Ordering::Relaxed);
    let key: Npc = (peek::<i32>(script + SCRIPT_ESD), peek::<u32>(script + SCRIPT_BLOCK));
    if let Ok(mut k) = LAST_KEY.try_lock() {
        *k = key;
    }
    if ti >= 0x10000 {
        crate::melina_mirror::on_update(script, ti, key);
    }
}

/// The running script as a command's hook sees it: (script, instance, key, the instance's controller); the instance is
/// that script's own, live while its update runs.
fn running_script() -> (usize, usize, Npc, usize) {
    let (script, ti) = (LAST_SCRIPT.load(Ordering::Relaxed), LAST_TI.load(Ordering::Relaxed));
    let key = running_key();
    let ctrl = if script >= 0x10000 && ti >= 0x10000 { peek::<usize>(ti + TI_CONTROLLER) } else { 0 };
    (script, ti, key, ctrl)
}

/// The key of the talk script whose update began last (a Talk flag is set from inside that update).
pub(crate) fn running_key() -> Npc {
    LAST_KEY.try_lock().map(|k| *k).unwrap_or((0, 0))
}

/// "yes" when rcx is the running script's instance's controller (pure).
fn controller_word(rcx: usize, ctrl: usize) -> &'static str {
    if ctrl != 0 && ctrl == rcx { "yes" } else { "no" }
}

/// The running script's part of a command line (pure).
fn script_text(script: usize, key: Npc, rcx: usize, ctrl: usize, state: u32) -> String {
    format!(
        "talk script {script:#x} ESD {} block {:#x}; controller of that script: {}; state {state}",
        key.0,
        key.1,
        controller_word(rcx, ctrl)
    )
}

/// Command 128's line (pure): the eight arguments as the game passes them (the 6th a byte, the 7th and 8th floats).
fn spawn_text(rcx: usize, regs: [u64; 3], stack: [u64; 5], script: &str) -> String {
    format!(
        "melina_watch: talk command 128 (spawn) rcx {rcx:#x} rdx {} r8 {} r9 {} stack [{}, {}, {}, {:.3}, {:.3}] ({script})",
        regs[0] as i32,
        regs[1] as i32,
        regs[2] as i32,
        stack[0] as i32,
        stack[1] as i32,
        stack[2] as u8,
        f32::from_bits(stack[3] as u32),
        f32::from_bits(stack[4] as u32),
    )
}

/// Command 129's line (pure).
fn dismiss_text(rcx: usize, rdx: u64, xmm2: f32, script: &str) -> String {
    format!("melina_watch: talk command 129 (dismiss) rcx {rcx:#x} rdx {} xmm2 {xmm2:.3} ({script})", rdx as i32)
}

/// The talk start's line (pure). `grace_ti`: the instance of the grace talk that has Melina now (0: none).
fn outside_text(ti: usize, talk: i32, line: i32, args: [u64; 2], grace_ti: usize) -> String {
    let grace = if grace_ti != 0 && ti == grace_ti { ", the grace talk's instance" } else { "" };
    format!(
        "melina_watch: a talk started outside the update hook: instance {ti:#x} talk {talk} line {line} (a2 {}, flag {}{grace})",
        args[0] as i32, args[1] as i32
    )
}

/// The command lines are written with `melina_watch` or `melina_mirror` on.
fn command_lines_on() -> bool {
    crate::solo_rules::live_melina_watch() || crate::solo_rules::live_melina_mirror()
}

/// Install the command hooks (talk_sync::install, after its own byte checks): command 128 (a jump-back hook: the
/// sender's SHOW, the handover, its line) and command 129 (a returning hook: the sender's HIDE, the receiver's skip for
/// the mirrored controller, its line), their bodies follow the live switches; the log-only talk start probe only when
/// `melina_watch` is not off in the switch file at start (build 22's rule). With `melina_mirror` off in the switch file
/// at start (review fix), build 23's set: no hook at all with `melina_watch` off too, else 128 and 129 as jump-back log
/// probes (the mirror then never arms in that run).
fn install_grace_probes(base: usize) {
    let mirror = !crate::solo_rules::melina_mirror_off_at_start();
    if !mirror && crate::solo_rules::melina_watch_off_at_start() {
        log::info!("melina_watch: grace talk hooks not installed (live switches melina_watch and melina_mirror are off in the switch file at start)");
        return;
    }
    if !mirror {
        log::info!("melina_mirror: off in the switch file at start - talk commands 128 / 129 hooked as log probes only (build 23)");
    }
    let spawn = base + MELINA_SPAWN_OFFSET;
    if !code_reads(spawn, &MELINA_SPAWN_PROLOGUE) {
        log::warn!("melina_watch: talk command 128 (spawn) not hooked (the code differs at {spawn:#x}); the Melina mirror stays off");
    } else {
        // SAFETY: a byte-checked function entry whose moved bytes hold no relative instruction; the body reads registers,
        // its own state and fields of the running script's live instance, and returns to the original.
        let hook = unsafe {
            crate::hook::place_jmp_back(
                "talk_sync: MELINA_SPAWN_OFFSET",
                spawn,
                move |regs: *mut Registers| {
                    let _ = catch_unwind(AssertUnwindSafe(|| on_spawn(regs)));
                },
                CallbackOption::None,
                HookFlags::empty(),
            )
        };
        match hook {
            Ok(h) => {
                std::mem::forget(h);
                if mirror {
                    crate::melina_mirror::spawn_hooked();
                }
                log::info!("melina_watch: talk command 128 (spawn) hooked at {spawn:#x}");
            }
            Err(e) => log::warn!("melina_watch: hooking talk command 128 (spawn) failed: {e:?}"),
        }
    }
    let dismiss = base + MELINA_DISMISS_OFFSET;
    if !code_reads(dismiss, &MELINA_DISMISS_PROLOGUE) {
        log::warn!("melina_watch: talk command 129 (dismiss) not hooked (the code differs at {dismiss:#x})");
    } else if !mirror {
        // SAFETY: as build 23: a byte-checked function entry whose moved bytes hold no relative instruction; the body
        // only reads registers and (guarded) game fields and returns to the original (nothing is ever skipped).
        let hook = unsafe {
            crate::hook::place_jmp_back(
                "talk_sync: MELINA_DISMISS_OFFSET",
                dismiss,
                move |regs: *mut Registers| {
                    let _ = catch_unwind(AssertUnwindSafe(|| on_dismiss(&*regs)));
                },
                CallbackOption::None,
                HookFlags::empty(),
            )
        };
        match hook {
            Ok(h) => {
                std::mem::forget(h);
                log::info!("melina_watch: talk command 129 (dismiss) hooked at {dismiss:#x}");
            }
            Err(e) => log::warn!("melina_watch: hooking talk command 129 (dismiss) failed: {e:?}"),
        }
    } else {
        // SAFETY: a byte-checked function entry (15 moved bytes, no relative operand); the body forwards the game's own
        // three arguments (rcx, edx, xmm2) unless it skips the call for the mirrored controller (the function returns
        // nothing its single caller reads).
        match unsafe { crate::hook::place_retn("talk_sync: MELINA_DISMISS_OFFSET", dismiss, gate_dismiss, CallbackOption::None, HookFlags::empty()) } {
            Ok(h) => {
                std::mem::forget(h);
                crate::melina_mirror::dismiss_hooked();
                log::info!("melina_watch: talk command 129 (dismiss) hooked at {dismiss:#x} (returning)");
            }
            Err(e) => log::warn!("melina_watch: hooking talk command 129 (dismiss) failed: {e:?}"),
        }
    }
    if crate::solo_rules::melina_watch_off_at_start() {
        log::info!("melina_watch: the talk start probe not installed (live switch melina_watch is off in the switch file at start)");
        return;
    }
    let site = base + TALK_START_HOOK_OFFSET;
    if !code_reads(site, &TALK_START_HOOK_PROLOGUE) {
        log::warn!("melina_watch: talk start not hooked (the code differs at {site:#x})");
        return;
    }
    // SAFETY: a byte-checked function entry whose moved bytes hold no relative instruction; the body only reads
    // registers, its own state and (guarded) game fields, and returns to the original.
    let hook = unsafe {
        crate::hook::place_jmp_back(
            "talk_sync: TALK_START_HOOK_OFFSET",
            site,
            move |regs: *mut Registers| {
                let _ = catch_unwind(AssertUnwindSafe(|| on_talk_start(regs)));
            },
            CallbackOption::None,
            HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            GRACE_HOOKED.store(true, Ordering::Relaxed);
            log::info!("melina_watch: talk start hooked at {site:#x}");
        }
        Err(e) => log::warn!("melina_watch: hooking talk start failed: {e:?}"),
    }
}

/// Command 128's entry: its line, then the mirror's part (the sender's SHOW, the handover).
/// `regs`: ilhook's saved register block of this call (read only).
fn on_spawn(regs: *mut Registers) {
    if let Ok(mut last) = LAST_SPAWN.try_lock() {
        let n = last.map_or(1, |(n, _)| n.wrapping_add(1));
        *last = Some((n, Instant::now()));
    }
    // SAFETY: ilhook's saved registers of this call (read only).
    let r = unsafe { &*regs };
    let rcx = r.rcx as usize;
    if rcx < 0x10000 {
        return;
    }
    let stack = crate::hook::stack_slots::<5>(r.rsp);
    let (script, ti, key, ctrl) = running_script();
    // The controller's own state word (rcx: the live controller the game passes).
    let state = peek::<u32>(rcx + CTRL_STATE);
    if command_lines_on() && crate::door_watch::cap_open(&SPAWN_LINES, COMMAND_LINE_MAX) {
        let text = spawn_text(rcx, [r.rdx, r.r8, r.r9], stack, &script_text(script, key, rcx, ctrl, state));
        if crate::door_watch::take_line(&SPAWN_LINES, COMMAND_LINE_MAX, "melina_watch: talk command 128 lines") {
            log::info!("{text}");
        }
    }
    let args = [r.rdx as u32, r.r8 as u32, r.r9 as u32, stack[0] as u32, stack[1] as u32, stack[2] as u8 as u32, stack[3] as u32, stack[4] as u32];
    crate::melina_mirror::on_128(rcx, ctrl == rcx, state, script, ti, key, args);
}

/// The last talk command 128 this game ran (spec 2026-12-07c/11, read only): its number in this process (a new number is
/// a new spawn) and how long ago. None before the first, or when the command's hook is not installed (`melina_watch` off
/// at start) or the note is busy.
pub(crate) fn last_spawn_age() -> Option<(u32, Duration)> {
    LAST_SPAWN.try_lock().ok().and_then(|g| *g).map(|(n, at)| (n, at.elapsed()))
}

/// Command 129 (returning hook): its line, the mirror's part, then the game's own command unless it is skipped.
fn gate_dismiss(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let skip = catch_unwind(AssertUnwindSafe(|| on_dismiss(r))).unwrap_or(false);
    if skip {
        return 0;
    }
    // SAFETY: `ori` is ilhook's trampoline of command 129 `(controller, animation in edx, float in xmm2)`; its single
    // caller sets rcx, edx and xmm2; the float goes back in xmm2, r9 is inert.
    let f: DismissFn = unsafe { std::mem::transmute(ori) };
    f(r.rcx, r.rdx, f32::from_bits(r.xmm2 as u32), r.r9) as usize
}

/// Command 129's line and the mirror's decision (true: skip the game's own command).
fn on_dismiss(r: &Registers) -> bool {
    let rcx = r.rcx as usize;
    if rcx < 0x10000 {
        return false;
    }
    let xmm2 = f32::from_bits(r.xmm2 as u32);
    let (script, _, key, ctrl) = running_script();
    let state = peek::<u32>(rcx + CTRL_STATE);
    if command_lines_on() && crate::door_watch::cap_open(&DISMISS_LINES, COMMAND_LINE_MAX) {
        let text = dismiss_text(rcx, r.rdx, xmm2, &script_text(script, key, rcx, ctrl, state));
        if crate::door_watch::take_line(&DISMISS_LINES, COMMAND_LINE_MAX, "melina_watch: talk command 129 lines") {
            log::info!("{text}");
        }
    }
    crate::melina_mirror::on_129(rcx, state, r.rdx as i32, xmm2)
}

/// The talk start's entry: a start on an instance whose script the update hook has not seen in this load.
/// `regs`: ilhook's saved register block of this call (read only).
fn on_talk_start(regs: *mut Registers) {
    if !GRACE_HOOKED.load(Ordering::Relaxed)
        || !crate::solo_rules::live_melina_watch()
        || !crate::door_watch::cap_open(&OUTSIDE_LINES, OUTSIDE_LINE_MAX)
    {
        return;
    }
    // SAFETY: ilhook's saved registers of this call (read only).
    let r = unsafe { &*regs };
    let ti = r.rcx as usize;
    let load = crate::world_load::seq();
    let seen = SEEN_TIS.try_lock().ok().is_some_and(|g| g.as_ref().is_some_and(|(l, tis)| *l == load && tis.contains(&ti)));
    if seen {
        return;
    }
    // The instance's line, only from memory already known readable (no OS question inside the game's talk code).
    let line = if crate::door_watch::readable_cached(ti, TI_DURATION + 4) { peek::<i32>(ti + TI_LINE) } else { -1 };
    let text = outside_text(ti, r.rdx as i32, line, [r.r8, r.r9], crate::melina_mirror::grace_ti());
    if crate::door_watch::take_line(&OUTSIDE_LINES, OUTSIDE_LINE_MAX, "melina_watch: talk starts outside the update hook") {
        log::info!("{text}");
    }
}

#[cfg(test)]
mod talk_once_tests {
    use super::*;

    /// Spec 2026-12-09b/14 decision 2: the listener line's words.
    #[test]
    fn the_voice_line_reads_as_specified() {
        assert_eq!(
            voice_text((10_001_300, 0), 10_001_300, false, true, (0.5, 3.0), true),
            "talk_sync: relayed line 10001300/0 0.5 s in: voice 10001300 lip-sync started (talk state active, 0.5 of 3.0 s, speaker present)"
        );
        assert!(voice_text((1, 2), -1, true, false, (0.0, 0.0), false).contains("voice none lip-sync pending (talk state not active"));
    }

    const TI1: usize = 0x7ff6_1000_0000;
    const TI2: usize = 0x7ff6_2000_0000;

    fn started(key: StartKey, ti: usize, at: Instant) -> LastStart {
        LastStart { key, at, script: 0x7ff6_0000_1000, ti, live_at: at, skip_logged: false }
    }

    #[test]
    fn the_same_line_starts_at_most_once_in_half_a_second() {
        let t0 = Instant::now();
        let key: StartKey = (100400, 0x0A01_0000, 80000100, 0);
        let s = started(key, TI1, t0);
        assert!(listen_due(None, key, TI1, t0), "nothing started yet");
        assert!(!listen_due(Some(&s), key, TI1, t0 + Duration::from_millis(17)), "17 ms later (build 20, host)");
        assert!(!listen_due(Some(&s), key, TI1, t0 + Duration::from_millis(100)), "100 ms later (build 20, guest)");
        assert!(listen_due(Some(&s), key, TI1, t0 + Duration::from_millis(500)), "after 0.5 s, still not active");
        assert!(listen_due(Some(&s), (100400, 0x0A01_0000, 80000100, 1), TI1, t0), "the next line");
        assert!(listen_due(Some(&s), (100400, 0x0A01_0000, 80000200, 0), TI1, t0), "another talk");
        assert!(listen_due(Some(&s), (100401, 0x0A01_0000, 80000100, 0), TI1, t0), "another NPC");
    }

    /// Review of spec 06: two talk scripts report the same (ESD, block), each with its own instance. The second never
    /// starts the talk while the first instance plays it, however long, at any line; once the first stops playing (or
    /// its script stops updating), after 0.5 s it may.
    #[test]
    fn a_second_script_of_the_same_npc_does_not_start_the_talk_again() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let key: StartKey = (100400, 0x0A01_0000, 80000100, 0);
        let mut s = started(key, TI1, t0);
        assert!(!listen_due(Some(&s), key, TI2, ms(17)), "the second script 17 ms later (build 20, host)");
        // The first instance's own updates see it playing the talk (lines 0 and 1).
        note_live(&mut s, TI1, true, 80000100, ms(400));
        note_live(&mut s, TI1, true, 80000100, ms(3000));
        assert_eq!(s.live_at, ms(3000));
        assert!(!listen_due(Some(&s), key, TI2, ms(600)), "past 0.5 s, the first instance still plays");
        assert!(!listen_due(Some(&s), key, TI2, ms(3100)), "3 s on, still playing");
        assert!(!listen_due(Some(&s), (100400, 0x0A01_0000, 80000100, 1), TI2, ms(3100)), "the talker's next line");
        // The second instance's updates never count as the first one playing.
        note_live(&mut s, TI2, true, 80000100, ms(5000));
        assert_eq!(s.live_at, ms(3000));
        // Nor does the first instance active with another talk or not active.
        note_live(&mut s, TI1, true, 80000200, ms(5000));
        note_live(&mut s, TI1, false, 80000100, ms(5000));
        assert_eq!(s.live_at, ms(3000));
        assert!(listen_due(Some(&s), key, TI2, ms(3500)), "0.5 s after the first instance was last seen playing");
        assert!(listen_due(Some(&s), (100400, 0x0A01_0000, 80000200, 0), TI2, ms(17)), "another talk");
        assert!(listen_due(Some(&s), (100401, 0x0A01_0000, 80000100, 0), TI2, ms(17)), "another NPC");
        // The same instance still follows the 0.5 s rule of its own start.
        assert!(listen_due(Some(&s), key, TI1, ms(600)));
    }
}

#[cfg(test)]
mod melina_watch_tests {
    use super::*;

    fn seen(script: usize, ti: usize, active: bool, at: Instant) -> Seen {
        Seen { script, ti, esd: 1000 + script as i32, block: 0x3C2A_2500, active, base: 7000, line: 2, at }
    }

    /// A script's newer update replaces its entry; a full list of active scripts drops its oldest entry.
    #[test]
    fn the_recent_list_keeps_one_entry_per_script_and_drops_the_oldest() {
        let t = Instant::now();
        let mut list = Vec::new();
        recent_put(&mut list, seen(1, 0x10_0000, true, t));
        recent_put(&mut list, seen(1, 0x10_0000, true, t + Duration::from_millis(16)));
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].at, t + Duration::from_millis(16));
        for i in 2..=RECENT_MAX + 1 {
            recent_put(&mut list, seen(i, 0x20_0000, true, t + Duration::from_millis(20 + i as u64)));
        }
        assert_eq!(list.len(), RECENT_MAX);
        assert!(list.iter().all(|s| s.script != 1), "the oldest went");
    }

    /// Review of spec 05: many inactive talk scripts updating after an active one in the same frame never push it
    /// out, and a script whose instance went inactive leaves the list.
    #[test]
    fn inactive_updates_never_push_out_an_active_script() {
        let t = Instant::now();
        let mut list = Vec::new();
        recent_put(&mut list, seen(1, 0x10_0000, true, t));
        for i in 2..=RECENT_MAX * 4 {
            recent_put(&mut list, seen(i, 0x20_0000, false, t + Duration::from_micros(i as u64)));
        }
        assert_eq!(list.iter().map(|s| s.script).collect::<Vec<_>>(), [1]);
        assert_eq!(active_recent(&list, t + Duration::from_millis(5)).len(), 1);
        recent_put(&mut list, seen(1, 0x10_0000, false, t + Duration::from_millis(16)));
        assert!(list.is_empty(), "its conversation ended");
    }

    /// Only active scripts updated within the window are named, in update order.
    #[test]
    fn only_active_scripts_of_the_last_frames_count() {
        let t = Instant::now();
        let list = vec![
            seen(3, 0x30_0000, true, t + Duration::from_millis(300)),
            seen(1, 0x10_0000, true, t),
            seen(2, 0x20_0000, false, t + Duration::from_millis(300)),
            seen(4, 0x40_0000, true, t + Duration::from_millis(290)),
        ];
        let now = t + Duration::from_millis(310);
        let active = active_recent(&list, now);
        assert_eq!(active.iter().map(|s| s.script).collect::<Vec<_>>(), [4, 3]);
    }

    /// The line names the grace's talk, an NPC's, and the script whose update was running.
    #[test]
    fn the_flag_line_reads_as_specified() {
        let t = Instant::now();
        let active = [seen(1, 0x10_0000, true, t), seen(2, 0x20_0000, true, t)];
        assert_eq!(
            flag_scripts_text(4681, &active, &[0x10_0000], 2),
            "talk_sync: flag 4681 set by Talk — active talk scripts: 1001 block 0x3c2a2500 (grace) talk 7000 line 2; 1002 block 0x3c2a2500 (npc, updating now) talk 7000 line 2"
        );
        assert_eq!(flag_scripts_text(4651, &[], &[], 0), "talk_sync: flag 4651 set by Talk — active talk scripts: none");
    }

    /// Grace instances are kept per load.
    #[test]
    fn grace_instances_belong_to_their_load() {
        let mut list = Vec::new();
        grace_put(&mut list, 0x10_0000, 4);
        grace_put(&mut list, 0x10_0000, 4);
        assert_eq!(list, [(0x10_0000, 4)]);
        grace_put(&mut list, 0x20_0000, 5);
        assert_eq!(list, [(0x20_0000, 5)]);
        for i in 0..GRACE_TIS_MAX + 2 {
            grace_put(&mut list, 0x30_0000 + i * 0x100, 5);
        }
        assert_eq!(list.len(), GRACE_TIS_MAX);
    }
}

#[cfg(test)]
mod grace_probe_tests {
    use super::*;

    /// Spec 2026-12-07c/07 decision 7: the command lines carry the arguments as the game passes them, the running
    /// script's key, whether rcx is that script's instance's controller, and the controller's state.
    #[test]
    fn the_command_lines_read_as_specified() {
        let stack = [5, 6, 1, u64::from(2.5f32.to_bits()), u64::from(0.5f32.to_bits())];
        let script = script_text(0x40_0000, (1000, 0x0A00_0000), 0x20_0000, 0x20_0000, 0);
        assert_eq!(script, "talk script 0x400000 ESD 1000 block 0xa000000; controller of that script: yes; state 0");
        assert_eq!(
            spawn_text(0x20_0000, [21_800_000, 0xFFFF_FFFF, 3], stack, &script),
            "melina_watch: talk command 128 (spawn) rcx 0x200000 rdx 21800000 r8 -1 r9 3 stack [5, 6, 1, 2.500, 0.500] (talk script 0x400000 ESD 1000 block 0xa000000; controller of that script: yes; state 0)"
        );
        assert!(script_text(0x40_0000, (1000, 1), 0x20_0000, 0x30_0000, 3).ends_with("controller of that script: no; state 3"));
        assert!(script_text(0, (0, 0), 0x20_0000, 0, 0).contains("controller of that script: no"));
        assert_eq!(
            dismiss_text(0x20_0000, 7, 1.5, "x"),
            "melina_watch: talk command 129 (dismiss) rcx 0x200000 rdx 7 xmm2 1.500 (x)"
        );
        assert_eq!(
            outside_text(0x10_0000, 7000, 0, [0xFFFF_FFFF, 0xFFFF_FFFF], 0x10_0000),
            "melina_watch: a talk started outside the update hook: instance 0x100000 talk 7000 line 0 (a2 -1, flag -1, the grace talk's instance)"
        );
        assert!(outside_text(0x10_0000, 1, 0, [0, 0], 0).ends_with("(a2 0, flag 0)"));
    }

    /// The seen-instance set belongs to its load and stops growing when full.
    #[test]
    fn seen_instances_belong_to_their_load() {
        let mut set = None;
        seen_put(&mut set, 0x10_0000, 4);
        seen_put(&mut set, 0x10_0000, 4);
        assert_eq!(set.as_ref().map(|(l, t)| (*l, t.len())), Some((4, 1)));
        seen_put(&mut set, 0x20_0000, 5);
        assert!(set.as_ref().is_some_and(|(l, t)| *l == 5 && t.len() == 1 && t.contains(&0x20_0000)));
        for i in 0..SEEN_TIS_MAX + 10 {
            seen_put(&mut set, 0x30_0000 + i * 0x100, 5);
        }
        assert_eq!(set.as_ref().map(|(_, t)| t.len()), Some(SEEN_TIS_MAX));
    }

    /// The hooked entries sit at their own functions; the talk start is the listener's start; command 129's hook
    /// forwards the four registers (the game passes three: rcx, edx, xmm2).
    #[test]
    fn the_hooked_entries_are_where_they_should_be() {
        assert_eq!(TALK_START_HOOK_OFFSET, START_OFFSET);
        assert_eq!(TALK_START_HOOK_PROLOGUE[..START_PROLOGUE.len()], START_PROLOGUE);
        assert!(MELINA_SPAWN_PROLOGUE.len() >= 15 && MELINA_DISMISS_PROLOGUE.len() >= 15 && TALK_START_HOOK_PROLOGUE.len() >= 15);
        assert_eq!(DISMISS_FORWARDS, 4);
        assert_eq!(crate::hook::retn_forwards("talk_sync: talk command 129 (dismiss)"), Some(DISMISS_FORWARDS));
    }

    /// Listen-only (spec 2026-12-07c/07 decision 4): while Melina is a mirror here, a talk her own script starts that
    /// the listener is not playing is ended, never reported; the sender's line the listener plays is left alone.
    #[test]
    fn her_own_talk_is_ended_and_never_reported() {
        let mut state = State::default();
        let now = Instant::now();
        let key: Key = (3000, 0xFFFF_FFFF, 0);
        let u = Update {
            key,
            script: 0x40_0000,
            ti: 0x50_0000,
            active: true,
            base: 1234,
            line: 0,
            owner: 0,
            load: 1,
            listen_only: true,
            frame: 0,
            speaker: true,
            her: None,
            coming: false,
        };
        let mut out = Actions::default();
        her_own_talk(&state, &u, &mut out);
        assert!(out.end && out.reports.is_empty());
        assert!(out.logs.iter().any(|(_, t)| t == "melina_mirror: her own talk 1234 ended (listen-only)"));
        // The listener's own entry plays this base: nothing is ended.
        state.listened.insert(key, Listened::new(1234, 0, false, now));
        let mut out = Actions::default();
        her_own_talk(&state, &u, &mut out);
        assert!(!out.end && out.reports.is_empty() && out.logs.is_empty());
        // Not active: nothing.
        let idle = Update { active: false, ..u };
        let mut out = Actions::default();
        her_own_talk(&State::default(), &idle, &mut out);
        assert!(!out.end && out.logs.is_empty());
    }
}

/// docs/plans/2026-12-06/07-boss-talk-and-echo.md: the decision [`step`] run frame by frame on one or two games, each
/// with one talk script (Margit's ESD and block) whose instance the test plays like the game would.
#[cfg(test)]
mod echo_tests {
    use super::*;
    use crate::boss_rules::BossView;

    const KEY: Key = (204101000, 0x0A00_0000, 0);
    const TI: usize = 0x7ff4_aa3e_6000;
    const SCRIPT: usize = 0x7ff4_aa3e_5500;
    /// Margit's bar handle in test 7 (the boss); another NPC's handle.
    const MARGIT: u64 = 0x0a00_0000_1000_0018;
    const NPC: u64 = 0x0a00_0000_1000_0099;
    const PHASE_LINE: i32 = 20480000;
    const KILL_LINE: i32 = 20480100;
    const FRAME: Duration = Duration::from_millis(16);

    /// Build 25's behaviour switches (spec 2026-12-09/09's two off: these tests are of the one-script key).
    const ON: Switches =
        Switches { talk_once: true, boss_local: true, no_echo: true, quiet: true, watch: true, key_owner: false, on_mirror: false };
    /// Build 21: `talk_once` on, the three behaviour switches and the probes off.
    const BUILD_21: Switches =
        Switches { talk_once: true, boss_local: false, no_echo: false, quiet: false, watch: false, key_owner: false, on_mirror: false };

    struct Fake {
        /// The boss in a bar slot.
        boss: u64,
        dead_at: Option<Instant>,
        others: u32,
    }

    impl Env for Fake {
        fn classify(&mut self, owner: u64) -> Class {
            let view = BossView { bars: [self.boss, u64::MAX, u64::MAX], fight: [u64::MAX; 3], last_fight_ago: Some(Duration::ZERO) };
            Class { boss: crate::boss_rules::fight_boss_in(owner, &view), view }
        }

        fn down(&mut self) -> Down {
            Down { dead_at: self.dead_at, others: self.others }
        }

        fn owner_here(&mut self, _npc: Npc, _load: u32, _tag: u32) -> bool {
            true
        }

        fn first_script(&mut self, _npc: Npc, _load: u32) -> Option<usize> {
            Some(SCRIPT)
        }

        fn others_live(&mut self, _npc: Npc, _load: u32, _tag: u32, _script: usize, _frame: u32) -> bool {
            true
        }
    }

    /// One game: its decision state, the talk instance of its one talk script, what it did.
    struct Game {
        state: State,
        env: Fake,
        owner: u64,
        /// The talk script's instance and the world load (a reload rebuilds the instance).
        ti: usize,
        load: u32,
        active: bool,
        base: i32,
        line: i32,
        ends_at: Option<Instant>,
        /// How long a talk plays once started (by the game's own script or by a start action).
        talk_len: Duration,
        /// Whether a start action makes the instance play.
        starts_take: bool,
        inbox: Vec<(Key, i32, i32, bool)>,
        /// The frame count (spec 2026-12-09/09 decision 2).
        frames: u32,
        lines: u32,
        ends: u32,
        starts: u32,
        end_calls: u32,
        logs: Vec<String>,
    }

    impl Game {
        fn new(owner: u64) -> Game {
            Game {
                state: State::default(),
                env: Fake { boss: MARGIT, dead_at: None, others: 1 },
                owner,
                ti: TI,
                load: 1,
                active: false,
                base: 0,
                line: 0,
                ends_at: None,
                talk_len: Duration::from_millis(6500),
                starts_take: true,
                inbox: Vec::new(),
                frames: 0,
                lines: 0,
                ends: 0,
                starts: 0,
                end_calls: 0,
                logs: Vec::new(),
            }
        }

        /// The instance starts playing `base` (the game's own talk script, or a start action).
        fn play(&mut self, base: i32, now: Instant) {
            self.active = true;
            self.base = base;
            self.line = 0;
            self.ends_at = Some(now + self.talk_len);
        }

        /// One update of the talk script: the decision and its actions; the reports it sends.
        fn frame(&mut self, now: Instant, sw: Switches) -> Vec<(Key, i32, i32, bool)> {
            if self.active && self.ends_at.is_some_and(|t| now >= t) {
                self.active = false;
            }
            let mut out = Actions::default();
            let msgs = std::mem::take(&mut self.inbox);
            receive(&mut self.state, &msgs, now, sw, &mut out);
            expire(&mut self.state, now, sw);
            let u = Update {
                key: KEY,
                script: SCRIPT,
                ti: self.ti,
                active: self.active,
                base: self.base,
                line: self.line,
                owner: self.owner,
                load: self.load,
                listen_only: false,
                frame: self.frames,
                speaker: true,
                her: None,
                coming: false,
            };
            self.frames = self.frames.wrapping_add(1);
            step(&mut self.state, &u, sw, now, &mut self.env, &mut out);
            if out.end {
                self.end_calls += 1;
                self.active = false;
            }
            if let Some(base) = out.start {
                self.starts += 1;
                if self.starts_take {
                    self.play(base, now);
                }
            }
            self.logs.extend(out.logs.into_iter().map(|(_, t)| t));
            out.reports
                .iter()
                .map(|r| {
                    if r.end {
                        self.ends += 1;
                    } else {
                        self.lines += 1;
                    }
                    (KEY, r.base, r.line, r.end)
                })
                .collect()
        }

        fn logged(&self, part: &str) -> usize {
            self.logs.iter().filter(|l| l.contains(part)).count()
        }
    }

    /// Two games `frames` frames long, messages `latency` frames on the wire; `own` plays each game's own talk. Returns
    /// the ENDs delivered to a and to b.
    fn run(
        a: &mut Game,
        b: &mut Game,
        frames: u32,
        latency: u32,
        sw: Switches,
        mut own: impl FnMut(u32, Instant, &mut Game, &mut Game),
    ) -> (u32, u32) {
        let t0 = Instant::now();
        // (delivery frame, to b, the message).
        type Wire = (u32, bool, (Key, i32, i32, bool));
        let mut wire: Vec<Wire> = Vec::new();
        let (mut ends_to_a, mut ends_to_b) = (0, 0);
        for f in 0..frames {
            let now = t0 + FRAME * f;
            own(f, now, a, b);
            let (due, later): (Vec<_>, Vec<_>) = wire.into_iter().partition(|(at, _, _)| *at <= f);
            wire = later;
            for (_, to_b, m) in due {
                if to_b {
                    ends_to_b += u32::from(m.3);
                    b.inbox.push(m);
                } else {
                    ends_to_a += u32::from(m.3);
                    a.inbox.push(m);
                }
            }
            wire.extend(a.frame(now, sw).into_iter().map(|m| (f + latency, true, m)));
            wire.extend(b.frame(now, sw).into_iter().map(|m| (f + latency, false, m)));
        }
        (ends_to_a, ends_to_b)
    }

    /// One game alone, frames `from..to` after `t0`; `own` plays its talk and delivers reports.
    fn solo(g: &mut Game, t0: Instant, frames: std::ops::Range<u32>, sw: Switches, mut own: impl FnMut(u32, Instant, &mut Game)) {
        for f in frames {
            let now = t0 + FRAME * f;
            own(f, now, g);
            g.frame(now, sw);
        }
    }

    /// B: both games play a (non-boss) line themselves, 66 ms apart, 10 frames of latency: each reports it once and
    /// sends its END once, nobody starts it, both ENDs arrive.
    #[test]
    fn a_line_both_games_play_is_reported_once_and_does_not_bounce() {
        let (mut a, mut b) = (Game::new(NPC), Game::new(NPC));
        let (to_a, to_b) = run(&mut a, &mut b, 1200, 10, ON, |f, now, a, b| {
            if f == 0 {
                a.play(PHASE_LINE, now);
            }
            if f == 4 {
                b.play(PHASE_LINE, now);
            }
        });
        assert_eq!((a.lines, b.lines), (1, 1), "one report each");
        assert_eq!((a.ends, b.ends), (1, 1), "one END each");
        assert_eq!((to_a, to_b), (1, 1), "both ENDs delivered");
        assert_eq!((a.starts, b.starts), (0, 0), "nobody plays the other's copy");
        assert!(a.logged("absorbed (both games play it)") >= 1 && b.logged("absorbed (both games play it)") >= 1);
        assert!(a.state.listened.is_empty() && b.state.listened.is_empty(), "the entries went with the ENDs");
    }

    /// B: a report of a line this game played itself 3 s ago (a late echo) is not started.
    #[test]
    fn a_late_report_of_a_line_played_here_is_not_started() {
        let t0 = Instant::now();
        for (sw, never) in [(ON, true), (BUILD_21, false)] {
            let mut g = Game::new(NPC);
            g.talk_len = Duration::from_secs(2);
            solo(&mut g, t0, 0..600, sw, |f, now, g| {
                if f == 0 {
                    g.play(PHASE_LINE, now);
                }
                if f == 300 {
                    g.inbox.push((KEY, PHASE_LINE, 1, false));
                }
            });
            assert_eq!((g.lines, g.ends), (1, 1), "its own copy reported once");
            assert_eq!(g.starts == 0, never, "starts: {}", g.starts);
            if never {
                assert_eq!(g.logged("from a report not started — this game played it"), 1);
            }
        }
    }

    /// C: a listened line that played and stopped is not started again while no END comes (build 21: again every 6.5 s
    /// until the entry expired).
    #[test]
    fn a_finished_listened_line_is_not_started_again() {
        let t0 = Instant::now();
        let mut g = Game::new(NPC);
        solo(&mut g, t0, 0..1500, ON, |f, _, g| {
            if f == 0 {
                g.inbox.push((KEY, PHASE_LINE, 0, false));
            }
        });
        assert_eq!(g.starts, 1);
        assert_eq!(g.lines, 0, "what it plays for the other player is not reported back");
        let mut old = Game::new(NPC);
        solo(&mut old, t0, 0..1500, BUILD_21, |f, _, g| {
            if f == 0 {
                g.inbox.push((KEY, PHASE_LINE, 0, false));
            }
        });
        assert!(old.starts >= 3, "build 21 restarted it: {}", old.starts);
    }

    /// C: a start the instance never plays is made again twice, 1 s apart, then given up with one line.
    #[test]
    fn a_start_that_never_plays_is_retried_twice() {
        let t0 = Instant::now();
        let mut g = Game::new(NPC);
        g.starts_take = false;
        solo(&mut g, t0, 0..1200, ON, |f, _, g| {
            if f == 0 {
                g.inbox.push((KEY, PHASE_LINE, 0, false));
            }
        });
        assert_eq!(g.starts, 3, "the start and two retries");
        assert_eq!(g.logged("never started here after 2 retries — given up"), 1);
        assert_eq!(g.logged("— retry 1"), 1);
        assert_eq!(g.logged("— retry 2"), 1);
    }

    /// B (review): a report from line 0 of a talk this game's own copy played 2.8 s ago is the other player's new
    /// conversation with the NPC (the same greeting talk id): it is played here. One 1 s after the own copy is taken as
    /// a late report of the same play and not started. Either way the entry blocks talking to the NPC.
    #[test]
    fn a_new_conversation_with_the_same_greeting_is_heard() {
        let t0 = Instant::now();
        for (at, started) in [(300, true), (185, false)] {
            let mut g = Game::new(NPC);
            g.talk_len = Duration::from_secs(2);
            solo(&mut g, t0, 0..at + 2, ON, |f, now, g| {
                if f == 0 {
                    g.play(PHASE_LINE, now);
                }
                if f == at {
                    g.inbox.push((KEY, PHASE_LINE, 0, false));
                }
            });
            assert_eq!(g.starts, u32::from(started), "report at frame {at}");
            assert!(entry_busy(&g.state.listened[&KEY], TI, true), "report at frame {at}: busy");
        }
    }

    /// C (review): a reload rebuilds the NPC's talk script (a new instance) while the other player's conversation plays
    /// here: the new instance takes the entry over and plays it again; the talker's END ends it there and the entry
    /// goes, so this game's own talk with the NPC is reported again (the entry used to wait for the old instance).
    #[test]
    fn a_talk_whose_instance_went_in_a_reload_is_taken_over() {
        let t0 = Instant::now();
        let mut g = Game::new(NPC);
        g.talk_len = Duration::from_secs(20);
        solo(&mut g, t0, 0..100, ON, |f, _, g| {
            if f == 0 {
                g.inbox.push((KEY, PHASE_LINE, 0, false));
            }
        });
        assert_eq!(g.starts, 1);
        // The reload: 3 s without updates, then the script's new instance, idle.
        g.ti = TI + 0x1000;
        g.load += 1;
        g.active = false;
        solo(&mut g, t0, 300..400, ON, |_, _, _| {});
        assert_eq!(g.starts, 2, "started again on the new instance");
        assert_eq!(g.logged("taken over by talk script"), 1);
        solo(&mut g, t0, 400..402, ON, |f, _, g| {
            if f == 400 {
                g.inbox.push((KEY, PHASE_LINE, 0, true));
            }
        });
        assert_eq!(g.end_calls, 1, "the talker's END ends it on the new instance");
        assert!(g.state.listened.is_empty());
        solo(&mut g, t0, 402..420, ON, |f, now, g| {
            if f == 405 {
                g.play(KILL_LINE, now);
            }
        });
        assert_eq!(g.lines, 1, "this game's own talk is reported");
        // A rebuilt script at the same address in the next load, not playing the started talk: taken over as well.
        let mut same = Game::new(NPC);
        same.talk_len = Duration::from_secs(20);
        solo(&mut same, t0, 0..100, ON, |f, _, g| {
            if f == 0 {
                g.inbox.push((KEY, PHASE_LINE, 0, false));
            }
        });
        same.load += 1;
        same.active = false;
        solo(&mut same, t0, 300..310, ON, |_, _, _| {});
        assert_eq!(same.starts, 2);
    }

    /// C: the entry of a started talk expires (no news for 30 s) while it still plays: the talker path does not report
    /// it as this game's own (build 21 did: the guest then heard it from the host).
    #[test]
    fn a_replay_is_not_reported_after_its_entry_expires() {
        let t0 = Instant::now();
        for (sw, leaks) in [(ON, false), (BUILD_21, true)] {
            let mut g = Game::new(NPC);
            g.talk_len = Duration::from_secs(40);
            solo(&mut g, t0, 0..2800, sw, |f, _, g| {
                if f == 0 {
                    g.inbox.push((KEY, PHASE_LINE, 0, false));
                }
            });
            assert_eq!(g.starts, 1);
            assert_eq!(g.lines > 0, leaks);
            if !leaks {
                assert_eq!(g.ends, 0);
                assert!(g.state.replaying.is_empty(), "the marker went when the replay stopped");
            }
        }
    }

    /// Build 22 review: the talker skips talk A this game started for it and moves on to talk B, then leaves (END B)
    /// while A's copy still plays here. The copy is not reported as this game's own (no echo of A back to the talker).
    #[test]
    fn a_started_talk_left_by_a_new_talks_end_is_not_reported() {
        const OTHER: i32 = PHASE_LINE + 1000;
        let t0 = Instant::now();
        let mut g = Game::new(NPC);
        g.talk_len = Duration::from_secs(6);
        solo(&mut g, t0, 0..700, ON, |f, _, g| match f {
            0 => g.inbox.push((KEY, PHASE_LINE, 0, false)),
            30 => g.inbox.push((KEY, OTHER, 0, false)),
            220 => g.inbox.push((KEY, OTHER, 0, true)),
            _ => {}
        });
        assert_eq!(g.starts, 1, "only A was started");
        assert_eq!((g.lines, g.ends), (0, 0), "nothing reported");
        assert!(g.state.replaying.is_empty(), "the marker went when A's copy stopped");
    }

    /// A: a talk whose owner is the boss is never reported (nor its END), and a report of the boss's talk is not
    /// played; with `boss_talk_local` off it is relayed like a conversation.
    #[test]
    fn boss_talk_is_neither_reported_nor_played_from_a_report() {
        let t0 = Instant::now();
        for (local, reported, started) in [(true, 0, 0), (false, 1, 1)] {
            let sw = Switches { boss_local: local, ..ON };
            let mut g = Game::new(MARGIT);
            solo(&mut g, t0, 0..1500, sw, |f, now, g| {
                if f == 0 {
                    g.play(PHASE_LINE, now);
                }
                if f == 1000 {
                    g.inbox.push((KEY, KILL_LINE, 0, false));
                }
            });
            assert_eq!((g.lines, g.ends), (reported, reported));
            assert_eq!(g.starts, started);
            // One line per (script, base): its own phase line, and (A on) the reported kill line's NPC here.
            assert_eq!(g.logged("is the boss's (owner 0xa00000010000018"), if local { 2 } else { 1 });
            assert_eq!(g.logged("— kept in this game") > 0, local);
        }
    }

    /// A: the host's player dies and its own Margit plays the kill line (kept here: nobody else alive in this test, so
    /// D leaves it); the guest never hears it (build 21: the guest played it 0.1 s later).
    #[test]
    fn a_partners_death_line_is_not_heard() {
        for (sw, heard) in [(ON, false), (BUILD_21, true)] {
            let (mut host, mut guest) = (Game::new(MARGIT), Game::new(MARGIT));
            host.env.others = 0;
            run(&mut host, &mut guest, 900, 10, sw, |f, now, host, _| {
                if f == 10 {
                    host.env.dead_at = Some(now);
                    host.play(KILL_LINE, now);
                }
            });
            assert_eq!(host.end_calls, 0, "a wipe keeps the line here");
            assert_eq!(guest.starts > 0, heard);
            assert_eq!(host.lines > 0, heard);
        }
    }

    /// D: this player's death line is ended at once while another player is alive, even when the 0 HP is seen a frame
    /// after the talk began; its restarts are ended again, at most 3 times a death; a talk 5 s after the death is not.
    #[test]
    fn the_own_death_line_is_quiet_while_a_partner_fights() {
        let t0 = Instant::now();
        let mut g = Game::new(MARGIT);
        g.env.others = 1;
        g.talk_len = Duration::from_millis(300);
        let starts = [10, 40, 70, 100, 130];
        solo(&mut g, t0, 0..1000, ON, |f, now, g| {
            if starts.contains(&f) {
                g.play(KILL_LINE, now);
            }
            if f == 11 {
                // The 0 HP mark comes one frame after the talk script's reaction.
                g.env.dead_at = Some(t0 + FRAME * 10);
            }
            if f == 10 + 5000 / 16 {
                g.play(PHASE_LINE, now);
            }
        });
        assert_eq!(g.end_calls, 4, "the line and three restarts this death");
        assert_eq!(g.logged("this player's boss line 20480100 ended ("), 4);
        assert_eq!(g.logged("1 other player(s) still fight"), 4);
        assert_eq!(g.logged("restarted yes"), 3);
        assert_eq!(g.logged("not ended (3 restarts ended this death already)"), 1);
        assert_eq!(g.lines + g.ends, 0, "a boss's talk is never reported");
        // A new death counts again.
        g.env.dead_at = Some(t0 + FRAME * 2000);
        solo(&mut g, t0, 2000..2100, ON, |f, now, g| {
            if f == 2001 {
                g.play(KILL_LINE, now);
            }
        });
        assert_eq!(g.end_calls, 5);
        // With the switch off the line plays.
        let mut off = Game::new(MARGIT);
        off.env.dead_at = Some(t0);
        solo(&mut off, t0, 0..100, Switches { quiet: false, ..ON }, |f, now, g| {
            if f == 1 {
                g.play(KILL_LINE, now);
            }
        });
        assert_eq!(off.end_calls, 0);
    }

    /// D: when nobody else is alive (a wipe), the last death's line plays.
    #[test]
    fn a_wipe_keeps_the_last_death_line() {
        let t0 = Instant::now();
        let mut g = Game::new(MARGIT);
        g.env.others = 0;
        g.env.dead_at = Some(t0);
        solo(&mut g, t0, 0..100, ON, |f, now, g| {
            if f == 3 {
                g.play(KILL_LINE, now);
            }
        });
        assert_eq!(g.end_calls, 0);
        assert_eq!(g.logged("kept (nobody else fights)"), 1);
    }

    /// The death line's window: from 0.2 s before the 0 HP to 1 s after it; its restarts' to 3 s after it.
    #[test]
    fn the_death_line_window() {
        let t = Instant::now() + Duration::from_secs(10);
        let ms = |n: i64| if n >= 0 { t + Duration::from_millis(n as u64) } else { t - Duration::from_millis((-n) as u64) };
        assert!(quiet_due(ms(0), t, QUIET_FIRST));
        assert!(quiet_due(ms(-200), t, QUIET_FIRST));
        assert!(!quiet_due(ms(-201), t, QUIET_FIRST));
        assert!(quiet_due(ms(1000), t, QUIET_FIRST));
        assert!(!quiet_due(ms(1001), t, QUIET_FIRST));
        assert!(quiet_due(ms(3000), t, QUIET_WINDOW));
        assert!(!quiet_due(ms(3001), t, QUIET_WINDOW));
    }

    /// D (review): only this death's line and its restarts are ended; a boss line the partner causes in the window (the
    /// boss's phase change 0.3 s before this player's 0 HP, its phase or death line after the death line) plays, and a
    /// boss line 1.5 s after the 0 HP with no death line before it plays too.
    #[test]
    fn only_the_death_line_and_its_restarts_are_quiet() {
        let t0 = Instant::now();
        let mut g = Game::new(MARGIT);
        g.talk_len = Duration::from_millis(300);
        // 0 HP at frame 100 (1.6 s).
        let dead = t0 + FRAME * 100;
        solo(&mut g, t0, 0..400, ON, |f, now, g| {
            if f == 82 {
                // The phase line 0.29 s before the 0 HP (not yet dead: the 0 HP is marked at frame 100).
                g.play(PHASE_LINE, now);
            }
            if f == 100 {
                g.env.dead_at = Some(dead);
            }
            if f == 102 {
                g.play(KILL_LINE, now);
            }
            if f == 160 {
                // The partner kills the boss 0.96 s after this player's 0 HP: the boss's own line.
                g.play(PHASE_LINE + 1, now);
            }
        });
        assert_eq!(g.end_calls, 1, "only the death line");
        assert_eq!(g.logged("this player's boss line 20480100 ended ("), 1);
        assert_eq!(g.logged("boss line 20480001 kept ("), 1);
        let mut late = Game::new(MARGIT);
        late.talk_len = Duration::from_millis(300);
        late.env.dead_at = Some(t0);
        solo(&mut late, t0, 0..200, ON, |f, now, g| {
            if f == 94 {
                g.play(PHASE_LINE, now);
            }
        });
        assert_eq!(late.end_calls, 0, "1.5 s after the 0 HP is not the death line");
    }

    /// With the three behaviour switches off the module is build 21: both copies' reports bounce, a late echo restarts
    /// the finished line every 6.5 s, and the boss's lines (the kill line too) are relayed.
    #[test]
    fn live_switches_off_reproduce_build_21() {
        let (mut a, mut b) = (Game::new(MARGIT), Game::new(MARGIT));
        run(&mut a, &mut b, 1200, 10, BUILD_21, |f, now, a, b| {
            if f == 0 {
                a.play(PHASE_LINE, now);
            }
            if f == 4 {
                b.play(PHASE_LINE, now);
            }
        });
        assert!(a.lines > 5 && b.lines > 5, "reports bounce: {} / {}", a.lines, b.lines);
        assert!(a.logs.iter().chain(&b.logs).all(|l| !l.contains("boss's") && !l.contains("absorbed")), "no new lines");
        // Every new-switch decision off: nothing of A/B/C/D in the state.
        assert!(a.state.own_played.is_empty() && a.state.replaying.is_empty() && a.state.class_logged.is_empty());
        // The same run with the switches on: once each.
        let (mut a, mut b) = (Game::new(MARGIT), Game::new(MARGIT));
        run(&mut a, &mut b, 1200, 10, Switches { watch: false, ..ON }, |f, now, a, b| {
            if f == 0 {
                a.play(PHASE_LINE, now);
            }
            if f == 4 {
                b.play(PHASE_LINE, now);
            }
        });
        assert_eq!((a.lines, b.lines, a.starts, b.starts), (0, 0, 0, 0), "a boss's line stays in each game");
    }

    /// The other player's conversation blocks talking to the NPC; a talk both games play and a boss's do not.
    #[test]
    fn only_the_other_players_conversation_is_busy() {
        let t = Instant::now();
        let mut l = Listened::new(PHASE_LINE, 0, false, t);
        l.ti = TI;
        assert!(entry_busy(&l, TI, true));
        assert!(!entry_busy(&l, TI + 0x100, true));
        l.phase = Phase::Both;
        assert!(entry_busy(&l, TI, true), "played here lately only: may be the other player's conversation");
        l.both_here = true;
        assert!(!entry_busy(&l, TI, true), "both games play it now");
        l.phase = Phase::Done;
        assert!(entry_busy(&l, TI, true), "the talker has not ended its conversation");
        l.boss = Some(true);
        assert!(!entry_busy(&l, TI, true));
        assert!(entry_busy(&l, TI, false));
        l.ended = true;
        assert!(!entry_busy(&l, TI, false));
    }

    /// The probe lines: 200 a load, one cap line, again at the next load.
    #[test]
    fn the_watch_lines_have_a_budget_per_load() {
        let mut cap = LoadCap::new();
        for _ in 0..3 {
            assert_eq!(cap.admit(4, 3), Admit::Log);
        }
        assert_eq!(cap.admit(4, 3), Admit::Cap);
        assert_eq!(cap.admit(4, 3), Admit::Skip);
        assert_eq!(cap.admit(5, 3), Admit::Log);
    }

    /// Boss questions: once per (instance, env, answer) a load; boss instances kept per load with their ESD.
    #[test]
    fn boss_questions_and_instances_are_kept_per_load() {
        let mut seen = (0, Vec::new());
        assert!(question_new(&mut seen, 3, (TI, 52, 1)));
        assert!(!question_new(&mut seen, 3, (TI, 52, 1)));
        assert!(question_new(&mut seen, 3, (TI, 52, 0)), "another answer");
        assert!(question_new(&mut seen, 4, (TI, 52, 1)), "the next load");
        let mut list = Vec::new();
        boss_put(&mut list, TI, 3, 204101000);
        boss_put(&mut list, TI, 3, 204101000);
        assert_eq!(list, [(TI, 3, 204101000)]);
        boss_put(&mut list, TI + 8, 4, 1);
        assert_eq!(list, [(TI + 8, 4, 1)]);
        for i in 0..BOSS_TIS_MAX + 2 {
            boss_put(&mut list, TI + 0x100 * (i + 1), 4, 1);
        }
        assert_eq!(list.len(), BOSS_TIS_MAX);
    }

    /// The classification line names the owner, the bars, the fight's bosses and the last fight's age.
    #[test]
    fn the_classification_line_reads_as_specified() {
        let view = BossView {
            bars: [MARGIT, u64::MAX, u64::MAX],
            fight: [MARGIT, u64::MAX, u64::MAX],
            last_fight_ago: Some(Duration::from_millis(1500)),
        };
        let c = Class { boss: true, view };
        assert_eq!(
            class_text(KEY, PHASE_LINE, MARGIT, &c, true),
            "talk_sync: talk 20480000 of ESD 204101000 block 0xa000000 is the boss's (owner 0xa00000010000018; bars 0xa00000010000018 0xffffffffffffffff 0xffffffffffffffff; fight bosses 0xa00000010000018 0xffffffffffffffff 0xffffffffffffffff, last fight 1.5 s ago) — kept in this game"
        );
        let c = Class { boss: false, view: BossView { last_fight_ago: None, ..view } };
        assert!(class_text(KEY, PHASE_LINE, NPC, &c, true).ends_with("no fight seen) — shared"));
    }

    /// Probe 1's "sent" line names the own record's and the entry's state.
    #[test]
    fn the_sent_line_reads_as_specified() {
        let t = Instant::now();
        let own = Own {
            base: PHASE_LINE,
            line: 1,
            boss: false,
            reported: true,
            muted: false,
            since: t,
            quiet_done: true,
            last_active: 0,
            last_active_at: t,
            end_held: false,
        };
        let mut l = Listened::new(PHASE_LINE, 0, false, t);
        l.phase = Phase::Both;
        assert_eq!(
            sent_text(KEY, false, PHASE_LINE, 1, &own.text(), Some(&l)),
            "talk_sync: sent line talk 20480000 line 1 ESD 204101000 block 0xa000000 — own playing 20480000/1, entry both 20480000"
        );
        l.boss = Some(true);
        l.ended = true;
        assert_eq!(
            sent_text(KEY, true, PHASE_LINE, 1, "none", Some(&l)),
            "talk_sync: sent END talk 20480000 line 1 ESD 204101000 block 0xa000000 — own none, entry both 20480000 (boss), ended"
        );
        assert!(sent_text(KEY, true, KILL_LINE, 0, "none", None).ends_with("— own none, entry none"));
        let muted = Own { boss: true, muted: true, ..own };
        assert_eq!(muted.text(), "playing 20480000/1 (boss) muted");
    }

    /// The own-played list keeps the newest 64.
    #[test]
    fn the_own_played_list_drops_the_oldest() {
        let t = Instant::now();
        let mut map = HashMap::new();
        for i in 0..OWN_PLAYED_MAX as i32 + 5 {
            own_played_put(&mut map, (KEY, i), t + Duration::from_millis(i as u64));
        }
        assert_eq!(map.len(), OWN_PLAYED_MAX);
        assert!(!map.contains_key(&(KEY, 0)) && map.contains_key(&(KEY, OWN_PLAYED_MAX as i32 + 4)));
    }

    /// Spec 2026-12-09/09: the update of one talk script at a frame (test values).
    fn upd(key: Key, script: usize, ti: usize, active: bool, base: i32, frame: u32) -> Update {
        Update {
            key,
            script,
            ti,
            active,
            base,
            line: 0,
            owner: NPC,
            load: 1,
            listen_only: false,
            frame,
            speaker: true,
            her: None,
            coming: false,
        }
    }

    const OWNER_ON: Switches = Switches { key_owner: true, on_mirror: true, ..ON };

    /// Spec 2026-12-09/09 decision 2 (build 25's Roundtable): two scripts of one key, one playing, the other idle in the
    /// same frame: one line goes and no END until neither played for 2 frames; build 25 sent an END every frame.
    #[test]
    fn two_scripts_of_one_key_send_no_end_while_one_plays() {
        let key: Key = (314_001_110, 0x0b0a_0000, 0);
        let t0 = Instant::now();
        for (sw, ends_while_playing) in [(OWNER_ON, 0), (ON, 10)] {
            let mut state = State::default();
            let mut env = Fake { boss: MARGIT, dead_at: None, others: 1 };
            let (mut lines, mut ends) = (0, 0);
            for f in 0..10u32 {
                let now = t0 + FRAME * f;
                for u in [upd(key, 0xa0, 0xa000, true, 31_400_100, f), upd(key, 0xb0, 0xb000, false, 0, f)] {
                    let mut out = Actions::default();
                    step(&mut state, &u, sw, now, &mut env, &mut out);
                    lines += out.reports.iter().filter(|r| !r.end).count();
                    ends += out.reports.iter().filter(|r| r.end).count();
                }
            }
            assert_eq!(ends, ends_while_playing);
            if sw.key_owner {
                assert_eq!(lines, 1);
                // A stops: the END goes once both were idle for 2 frames.
                let mut end_at = None;
                for f in 10..16u32 {
                    let now = t0 + FRAME * f;
                    for u in [upd(key, 0xa0, 0xa000, false, 0, f), upd(key, 0xb0, 0xb000, false, 0, f)] {
                        let mut out = Actions::default();
                        step(&mut state, &u, sw, now, &mut env, &mut out);
                        if out.reports.iter().any(|r| r.end) {
                            assert!(end_at.is_none(), "one END");
                            end_at = Some(f);
                        }
                    }
                }
                assert_eq!(end_at, Some(11), "the second idle frame");
            }
        }
    }

    /// Spec 2026-12-09/09 decisions 1 and 3: a line of the owner e11000100 starts on that owner's script, not on another
    /// NPC's script of the same talk ESD and block.
    #[test]
    fn a_line_starts_on_the_owners_script() {
        let mut state = State::default();
        let mut env = Fake { boss: MARGIT, dead_at: None, others: 1 };
        let now = Instant::now();
        let mine: Key = (314_001_110, 0x0b0a_0000, 11_000_100);
        let other: Key = (314_001_110, 0x0b0a_0000, talk_keys::ORDER_TAG | 1);
        let mut out = Actions::default();
        receive(&mut state, &[(mine, 31_400_200, 0, false)], now, OWNER_ON, &mut out);
        let mut out = Actions::default();
        step(&mut state, &upd(other, 0xb0, 0xb000, false, 0, 1), OWNER_ON, now, &mut env, &mut out);
        assert_eq!(out.start, None, "another NPC's script");
        let mut out = Actions::default();
        step(&mut state, &upd(mine, 0xa0, 0xa000, false, 0, 1), OWNER_ON, now, &mut env, &mut out);
        assert_eq!(out.start, Some(31_400_200));
        // A build 25 peer's line (no owner) still plays here.
        let mut state = State::default();
        let mut out = Actions::default();
        receive(&mut state, &[((mine.0, mine.1, 0), 31_400_300, 0, false)], now, OWNER_ON, &mut out);
        let mut out = Actions::default();
        step(&mut state, &upd(mine, 0xa0, 0xa000, false, 0, 1), OWNER_ON, now, &mut env, &mut out);
        assert_eq!(out.start, Some(31_400_300));
    }

    /// Spec 2026-12-09/09 decision 4: a relayed Melina line is held while her mirror is coming, never started on another
    /// ESD 3000 script, and started on her mirror's own talk script.
    #[test]
    fn a_melina_line_starts_on_her_mirror() {
        let mut state = State::default();
        let mut env = Fake { boss: MARGIT, dead_at: None, others: 1 };
        let now = Instant::now();
        let key: Key = (3000, 0xFFFF_FFFF, 0);
        let mut out = Actions::default();
        receive(&mut state, &[(key, 10_003_000, 0, false)], now, OWNER_ON, &mut out);
        let bare = Update { coming: true, ..upd(key, 0xa0, 0xa000, false, 0, 1) };
        let mut out = Actions::default();
        step(&mut state, &bare, OWNER_ON, now, &mut env, &mut out);
        assert_eq!(out.start, None);
        assert!(out.logs.iter().any(|(_, t)| t == "talk_sync: line 0 of 10003000 held for the mirror"));
        let her = Update { her: Some(0xb000), ..bare };
        let mut out = Actions::default();
        step(&mut state, &her, OWNER_ON, now, &mut env, &mut out);
        assert_eq!(out.start, None, "not her script");
        let mut out = Actions::default();
        step(&mut state, &Update { script: 0xb0, ti: 0xb000, ..her }, OWNER_ON, now, &mut env, &mut out);
        assert_eq!(out.start, Some(10_003_000));
        assert!(out.logs.iter().any(|(_, t)| t.contains("speaker present yes")));
    }
}

#[cfg(test)]
mod key_probe_tests {
    use super::*;

    #[test]
    fn the_live_line_names_owners_and_two_of_one() {
        let npc: Npc = (2000, 0x3c2a_2500);
        let live = [(1_042_370_100, 2), (talk_keys::ORDER_TAG | 3, 1)];
        assert_eq!(
            live_text(npc, 5, &live, true),
            "talk_sync: key 2000/0x3c2a2500: 5 scripts, live in 30 frames by owner [e1042370100 x2 o3 x1]; two live of one owner"
        );
        assert!(live_text(npc, 2, &live[1..], false).ends_with("[o3 x1]"));
    }

    #[test]
    fn the_live_line_comes_once_per_key_and_load_then_once_for_two() {
        let npc: Npc = (223_006_000, 0x3c2b_2500);
        assert!(live_line_due(41, npc, false));
        assert!(!live_line_due(41, npc, false));
        assert!(live_line_due(41, npc, true));
        assert!(!live_line_due(41, npc, true));
        // A new load says it again.
        assert!(live_line_due(42, npc, true));
        assert!(!live_line_due(42, npc, false));
    }
}
