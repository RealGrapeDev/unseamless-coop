//! The autopilot of a profiling session (pure part): from the start screens into the world, then the same route every time,
//! once at 60 fps and once in the 120 fps mode, so that two sessions can be compared stop by stop.
//!
//! It exists only in a profiling session whose `session.toml` says `auto = true` (`profile-session.ps1 -Auto`). It plays
//! with a pad: nothing here writes a position, a flag or a rule. What the game does with its own calls is a fast travel
//! to a grace the save has unlocked and the time of day. The game half is `game/auto.rs`: it reads [`Seen`] once a frame,
//! hands it to [`Pilot::step`], and carries out the [`Order`] and the [`Pad`].
//!
//! The rule for the start screens: a button is pressed only when the window that gets the input is one of three known
//! ones, has been the same and ready for a moment, and pressing means what we want: "press any button", a notice with a
//! single button, or the title menu with the cursor on an entry that is known to be "Continue" by the game's own code
//! behind it. A question with two buttons, a menu without "Continue" or anything unknown ends the session with a reason.

use std::collections::VecDeque;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

// ---- the pad ----------------------------------------------------------------------------------------

/// XInput's button bits, the ones used here.
pub const UP: u16 = 0x0001;
pub const DOWN: u16 = 0x0002;
pub const RB: u16 = 0x0200;
pub const A: u16 = 0x1000;
pub const B: u16 = 0x2000;

/// What our pad holds down. Sticks from -1 to 1, up and right are positive.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pad {
    pub buttons: u16,
    pub left: [f32; 2],
    pub right: [f32; 2],
}

impl Pad {
    /// `XINPUT_GAMEPAD`: buttons, two triggers, four axes of 16 bits.
    pub fn packet(&self) -> [u8; 12] {
        let axis = |v: f32| ((if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 }) * 32767.0) as i16;
        let mut out = [0; 12];
        out[..2].copy_from_slice(&self.buttons.to_le_bytes());
        for (i, v) in self.left.into_iter().chain(self.right).enumerate() {
            out[4 + 2 * i..6 + 2 * i].copy_from_slice(&axis(v).to_le_bytes());
        }
        out
    }
}

// ---- what the game half sees and does ---------------------------------------------------------------

/// The window of the start screens that gets the input.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Screen {
    /// No title yet, a logo or a moment between two windows.
    #[default]
    None,
    /// "Press any button". Not ready while it is already on its way to the menu.
    Press { ready: bool },
    /// A message box and how many buttons it has.
    Notice { buttons: u32, ready: bool },
    /// The title menu. `is_continue`: one of its entries runs the game's own "Continue"; `cursor` is counted from it.
    Menu { entries: u32, is_continue: bool, cursor: i32, ready: bool },
    /// Something else: its class table, as an offset in the executable.
    Other { class: u32 },
    /// The title has handed over. `new_game`: to a new game, which must never happen.
    Game { new_game: bool },
}

/// A place the save can travel to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grace {
    pub flag: u32,
    pub entity: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Seen {
    /// Seconds since the DLL started.
    pub t: f64,
    /// The game's window is in front (the game ignores every pad otherwise).
    pub front: bool,
    /// A key, a mouse or a real pad was used in the game a moment ago.
    pub person: bool,
    /// The script or a file asked for the end.
    pub stop: bool,
    pub screen: Screen,
    /// Which window that is: another number, another window.
    pub window: u64,
    pub in_world: bool,
    pub alive: bool,
    /// A menu holds the controls; a cutscene plays.
    pub menu: bool,
    pub cutscene: bool,
    pub at: [f32; 3],
    /// Where the camera looks, in radians.
    pub yaw: f32,
    /// The game would allow a fast travel here.
    pub can_travel: bool,
    /// A copy of the memory is still being written.
    pub writing: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    Nothing,
    /// Tell [`Pilot::graces`] what the save has unlocked.
    Graces,
    /// The game's own fast travel to this grace.
    Travel(u32),
    /// The game's own request for a time of day.
    Clock(u32, u32),
    /// Copy the memory; the answer goes to [`Pilot::copied`].
    Snapshot,
    /// The 120 fps mode; the answer goes to [`Pilot::raised`].
    RaiseCap,
    /// Close the game.
    End,
}

/// Part of a stop, as `parts.bin` has it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    None = 0,
    Settle = 1,
    Turn = 2,
    Run = 3,
    Rest = 4,
}

/// What is measured: only these phases have the sampler and count in the tables.
pub fn measured(p: Phase) -> bool {
    matches!(p, Phase::Turn | Phase::Run)
}

/// `run` (one arrival at a stop, counted from 1) and phase in one number for `parts.bin`.
pub fn mark(run: u16, phase: Phase) -> u16 {
    run << 4 | phase as u16
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    Done,
    Stopped,
    Failed,
}

// ---- the start screens ------------------------------------------------------------------------------

/// The same window, ready, for this long before a button is pressed; then this long for the game to react.
const LOOK_S: f64 = 0.8;
const REACT_S: f64 = 2.5;
/// A press.
const TAP_S: f64 = 0.12;
const PRESSES_ON_ONE: u32 = 4;
/// Notices and presses in all: more than any start of the game has.
const PRESSES_IN_ALL: u32 = 20;
/// A question or an unknown window may still go away by itself.
const QUESTION_S: f64 = 3.0;
const UNKNOWN_S: f64 = 60.0;
const TITLE_S: f64 = 300.0;

#[derive(Debug, Default)]
struct Guide {
    seen: Option<(Screen, u64)>,
    since: f64,
    pressed: Option<f64>,
    here: u32,
    all: u32,
}

impl Guide {
    /// The button to press now, or why it ends. `Ok(true)` beside it: the screen changed.
    fn step(&mut self, t: f64, screen: Screen, window: u64) -> Result<(Option<u16>, bool), String> {
        let same_window = self.seen.is_some_and(|(s, w)| w == window && std::mem::discriminant(&s) == std::mem::discriminant(&screen));
        let new = !same_window;
        if self.seen != Some((screen, window)) {
            self.seen = Some((screen, window));
            self.since = t;
        }
        if new {
            (self.here, self.pressed) = (0, None);
        }
        let waited = t - self.since;
        let button = match screen {
            Screen::Game { new_game: true } => return Err("the title went on to a NEW GAME instead of the save".into()),
            Screen::None | Screen::Game { .. } => None,
            Screen::Press { ready } => ready.then_some(A),
            Screen::Notice { buttons: 0, .. } => None,
            Screen::Notice { buttons: 1, ready } => ready.then_some(A),
            Screen::Notice { buttons, .. } => {
                if waited < QUESTION_S {
                    None
                } else {
                    return Err(format!("the start screens ask a question with {buttons} answers; it is not answered for the owner"));
                }
            }
            Screen::Menu { is_continue: false, entries, .. } => {
                if waited < QUESTION_S {
                    None
                } else {
                    return Err(format!("the title menu ({entries} entries) has no Continue: this save has no last character"));
                }
            }
            Screen::Menu { cursor: 0, ready, .. } => ready.then_some(A),
            Screen::Menu { cursor, ready, .. } => ready.then_some(if cursor < 0 { DOWN } else { UP }),
            Screen::Other { class } => {
                if waited < UNKNOWN_S {
                    None
                } else {
                    return Err(format!("an unknown window (class table +{class:#x}) stays on the start screens"));
                }
            }
        };
        let Some(button) = button else { return Ok((None, new)) };
        if waited < LOOK_S || self.pressed.is_some_and(|p| t - p < REACT_S) {
            return Ok((None, new));
        }
        if self.here >= PRESSES_ON_ONE {
            return Err("the start screens do not react to the pad (is the game's window in front?)".into());
        }
        if self.all >= PRESSES_IN_ALL {
            return Err("the start screens need more presses than any start should".into());
        }
        self.here += 1;
        self.all += 1;
        self.pressed = Some(t);
        Ok((Some(button), new))
    }
}

// ---- the route --------------------------------------------------------------------------------------

/// What a stop is for, the time of day there, and the graces for it, the best first. The names are the game's.
struct Wanted {
    key: &'static str,
    clock: (u32, u32),
    graces: &'static [(u32, &'static str)],
}

const DAY: (u32, u32) = (10, 0);
const NIGHT: (u32, u32) = (23, 0);

/// Numbers: `eventflagId` in BonfireWarpParam of 2.7.2.0 (regulation.bin, 2026-12-29).
const ROUTE: [Wanted; 6] = [
    Wanted {
        key: "forest",
        clock: DAY,
        graces: &[(76111, "Gatefront"), (76100, "Church of Elleh"), (76114, "Mistwood Outskirts"), (76101, "The First Step"), (76102, "Stormhill Shack")],
    },
    Wanted {
        key: "lake",
        clock: DAY,
        graces: &[(76201, "Liurnia Lake Shore"), (76202, "Laskyar Ruins"), (76203, "Scenic Isle"), (76204, "Academy Gate Town"), (76217, "Artist's Shack"), (76200, "Lake-Facing Cliffs")],
    },
    Wanted {
        key: "castle",
        clock: DAY,
        graces: &[
            (71005, "Rampart Tower"),
            (71003, "Gateside Chamber"),
            (71007, "Secluded Cell"),
            (71006, "Liftside Chamber"),
            (71004, "Stormveil Cliffside"),
            (71008, "Stormveil Main Gate"),
            (71002, "Castleward Tunnel"),
        ],
    },
    Wanted {
        key: "town",
        clock: DAY,
        graces: &[
            (71102, "East Capital Rampart"),
            (71104, "Avenue Balcony"),
            (71105, "West Capital Rampart"),
            (71103, "Lower Capital Church"),
            (71122, "East Capital Rampart, ashen"),
            (71123, "Leyndell, Capital of Ash"),
            (76314, "Capital Rampart"),
            (76303, "Altus Highway Junction"),
            (76301, "Altus Plateau"),
        ],
    },
    Wanted {
        key: "cave",
        clock: DAY,
        graces: &[
            (73002, "Stormfoot Catacombs"),
            (73004, "Murkwater Catacombs"),
            (73201, "Limgrave Tunnels"),
            (73103, "Groveside Cave"),
            (73000, "Tombsward Catacombs"),
            (73001, "Impaler's Catacombs"),
            (73006, "Cliffbottom Catacombs"),
            (73011, "Deathtouched Catacombs"),
            (73117, "Highroad Cave"),
            (73115, "Coastal Cave"),
            (73003, "Road's End Catacombs"),
            (73104, "Stillwater Cave"),
        ],
    },
    Wanted {
        key: "night",
        clock: NIGHT,
        graces: &[(76108, "Agheel Lake North"), (76116, "Murkwater Coast"), (76106, "Agheel Lake South"), (76302, "Erdtree-Gazing Hill"), (76101, "The First Step")],
    },
];
/// A route has at least this many stops, when the save has that many graces.
const FEWEST: usize = 4;
/// The capital has burned: its old graces are gone and the ashen ones there (the game's flag 300).
pub const ASHEN_FLAG: u32 = 300;
/// The Roundtable Hold: no weapons, no running.
const ROUNDTABLE: u32 = 71190;

fn of_its_time(flag: u32, ashen: bool) -> bool {
    match flag {
        71100..=71119 => !ashen,
        71120..=71139 => ashen,
        _ => flag != ROUNDTABLE,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stop {
    pub key: &'static str,
    pub name: String,
    pub grace: Grace,
    pub clock: (u32, u32),
}

/// The stops for a save: each kind once, its first unlocked grace; filled up from the rest in the order of their flags.
pub fn route(unlocked: &[Grace], ashen: bool) -> Vec<Stop> {
    let mut stops: Vec<Stop> = Vec::new();
    let has = |flag: u32| unlocked.iter().find(|g| g.flag == flag && g.entity != 0 && of_its_time(flag, ashen)).copied();
    for w in &ROUTE {
        let free = w.graces.iter().filter(|(flag, _)| stops.iter().all(|s| s.grace.flag != *flag));
        if let Some((grace, name)) = free.filter_map(|(flag, name)| Some((has(*flag)?, *name))).next() {
            stops.push(Stop { key: w.key, name: name.into(), grace, clock: w.clock });
        }
    }
    let mut rest: Vec<Grace> = unlocked.iter().filter(|g| g.entity != 0 && of_its_time(g.flag, ashen)).copied().collect();
    rest.sort_unstable_by_key(|g| g.flag);
    rest.dedup();
    for grace in rest {
        if stops.len() >= FEWEST {
            break;
        }
        if stops.iter().all(|s| s.grace.flag != grace.flag) {
            stops.push(Stop { key: "other", name: format!("grace {}", grace.flag), grace, clock: DAY });
        }
    }
    stops
}

/// One planned arrival.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Visit {
    stop: usize,
    part: u8,
    /// The first stop comes again at the end of each part: what differs then is noise.
    again: bool,
    snapshot: bool,
}

/// Both parts, and which visits end with a copy of the memory: the first, castle, town, and the first of the second part.
fn visits(stops: &[Stop], second_part: bool, snapshots: u32) -> Vec<Visit> {
    let mut all = Vec::new();
    for part in 1..=if second_part { 2 } else { 1 } {
        let of = |stop, again| Visit { stop, part, again, snapshot: false };
        all.extend((0..stops.len()).map(|s| of(s, false)));
        if stops.len() > 1 {
            all.push(of(0, true));
        }
    }
    let at = |part: u8, key: Option<&str>| {
        all.iter().position(|v| v.part == part && !v.again && key.is_none_or(|k| stops[v.stop].key == k))
    };
    let mut wanted: Vec<usize> = [at(1, None), at(1, Some("castle")), at(1, Some("town")), at(2, None)].into_iter().flatten().collect();
    wanted.dedup();
    wanted.truncate(snapshots as usize);
    for i in wanted {
        all[i].snapshot = true;
    }
    all
}

// ---- steering ---------------------------------------------------------------------------------------

/// The difference of two directions, -PI to PI.
fn apart(a: f32, b: f32) -> f32 {
    (a - b + PI).rem_euclid(TAU) - PI
}

/// Turns the camera with the right stick towards a direction, whatever speed the owner's camera setting has and whichever
/// way it turns.
#[derive(Debug)]
struct Steer {
    sign: f32,
    /// Since when the stick pushes one way, the push and the direction then.
    push: Option<(f64, f32, f32)>,
}

impl Steer {
    const STOP: f32 = 0.02;
    fn step(&mut self, t: f64, yaw: f32, to: f32) -> f32 {
        let off = apart(to, yaw);
        if off.abs() < Self::STOP {
            self.push = None;
            return 0.0;
        }
        // The game ignores the first quarter of the stick's way.
        let stick = self.sign * off.signum() * (0.27 + 0.73 * (off.abs() / 0.6).min(1.0));
        match self.push {
            Some((since, way, from)) if way == stick.signum() => {
                if t - since > 0.6 {
                    // It turned away from where the stick should bring it: the camera is inverted.
                    let turned = apart(yaw, from);
                    if turned.abs() > 0.05 && turned.signum() != off.signum() {
                        self.sign = -self.sign;
                    }
                    self.push = None;
                }
            }
            _ => self.push = Some((t, stick.signum(), yaw)),
        }
        stick
    }
}

/// Notices that running does not move the player, and turns away with a jump.
#[derive(Debug, Default)]
struct Stuck {
    look: Option<(f64, [f32; 3])>,
    /// Added to the direction, and until when it is kept.
    detour: f32,
    until: f64,
    row: u32,
    pub times: u32,
}

impl Stuck {
    const LOOK_S: f64 = 1.5;
    const MOVED: f32 = 1.5;
    /// The extra direction now, and whether to jump at this moment.
    fn step(&mut self, t: f64, at: [f32; 3]) -> (f32, bool) {
        if t >= self.until {
            self.detour = 0.0;
        }
        let Some((since, from)) = self.look else {
            self.look = Some((t, at));
            return (self.detour, false);
        };
        if t - since < Self::LOOK_S {
            return (self.detour, false);
        }
        self.look = Some((t, at));
        let way = (0..3).map(|i| (at[i] - from[i]).powi(2)).sum::<f32>().sqrt();
        if way >= Self::MOVED {
            self.row = 0;
            return (self.detour, false);
        }
        self.row += 1;
        self.times += 1;
        // A little more to the side each time, always the same way.
        self.detour = (1.05 * self.row as f32).rem_euclid(TAU);
        self.until = t + 3.0;
        (self.detour, true)
    }
}

/// The run: a square, twice, so that the player stays near the grace. Seconds of the run in, buttons out.
pub const TURN_S: f64 = 20.0;
pub const RUN_S: f64 = 60.0;
const LEG_S: f64 = 7.5;

/// Which side of the square, and the buttons held: sprint, a jump on every fourth side, two blows at the end of others.
fn run_plan(e: f64) -> (u32, u16) {
    let leg = (e / LEG_S) as u32;
    let l = e % LEG_S;
    let tap = |from: f64| (from..from + TAP_S).contains(&l);
    let mut held = if (0.3..6.6).contains(&l) { B } else { 0 };
    if leg % 4 == 1 && tap(3.5) {
        held |= A;
    }
    if leg % 4 == 3 && (tap(6.9) || tap(7.25)) {
        held |= RB;
    }
    (leg, held)
}

// ---- the pilot --------------------------------------------------------------------------------------

/// First moments in the world: the sampler and the timed calls come up.
const FIRST_S: f64 = 14.0;
const SETTLE_S: f64 = 9.0;
const SETTLE_MOST_S: f64 = 45.0;
const STILL_S: f64 = 2.0;
/// A fast travel that does not begin.
const TRAVEL_S: f64 = 15.0;
const TRAVELS: u32 = 3;
/// Somebody else played: this long without them before it goes on, and at most this long in a row.
const QUIET_S: f64 = 20.0;
const PAUSE_MOST_S: f64 = 600.0;
/// Attempts at one stop, and stops in a row that could not be reached.
const ATTEMPTS: u32 = 3;
const MISSED_IN_A_ROW: u32 = 3;
const WRITING_MOST_S: f64 = 150.0;
const RAISES: u32 = 5;
/// No progress; and in all. The script has the same limits, a little wider, for a game that hangs.
pub const NO_PROGRESS_S: f64 = 180.0;
pub const TOTAL_S: f64 = 43.0 * 60.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Title,
    /// In the world for the first time.
    World,
    Leave { asked: Option<f64>, tries: u32 },
    /// The fast travel was asked for.
    Load { left: bool, tries: u32 },
    Settle { clock: bool, still: f64, at: [f32; 3] },
    Turn { from: f32 },
    Run { from: f32 },
    Rest { asked: bool, taken: Option<bool> },
    Raise { tries: u32, not_before: f64, asked: bool },
    Dead { left: bool },
    Paused { began: f64, last: f64 },
    Over,
}

impl Step {
    fn name(&self) -> &'static str {
        match self {
            Step::Title => "start screens",
            Step::World => "first moments in the world",
            Step::Leave { .. } => "before a fast travel",
            Step::Load { .. } => "fast travel",
            Step::Settle { .. } => "settling",
            Step::Turn { .. } => "camera turn",
            Step::Run { .. } => "run",
            Step::Rest { .. } => "end of the stop",
            Step::Raise { .. } => "120 fps mode",
            Step::Dead { .. } => "died, waiting for the respawn",
            Step::Paused { .. } => "paused",
            Step::Over => "over",
        }
    }
}

pub struct Pilot {
    second_part: bool,
    snapshots: u32,
    step: Step,
    since: f64,
    began: Option<f64>,
    /// How many steps, screens and sides so far, and when the last one came.
    progress: u32,
    progress_at: f64,
    guide: Guide,
    tap: Option<(u16, f64)>,
    pad: Pad,
    stops: Vec<Stop>,
    visits: Vec<Visit>,
    at_visit: usize,
    attempts: u32,
    missed: u32,
    /// Arrivals so far; the running one is open while `open`.
    run: u16,
    open: bool,
    notes: Vec<String>,
    steer: Steer,
    stuck: Stuck,
    leg: u32,
    /// The camera's way in the turn.
    turned: f32,
    last_yaw: f32,
    menu_since: Option<f64>,
    problem: String,
    lines: VecDeque<String>,
    records: VecDeque<String>,
    ending: Option<(Ending, String)>,
}

/// The columns of `stops.csv`, one line for each arrival.
pub const RECORD_HEAD: &str = "run,key,name,part,again,grace,entity,result,notes";

impl Pilot {
    pub fn new(second_part: bool, snapshots: u32) -> Self {
        Self {
            second_part,
            snapshots,
            step: Step::Title,
            since: 0.0,
            began: None,
            progress: 0,
            progress_at: 0.0,
            guide: Guide::default(),
            tap: None,
            pad: Pad::default(),
            stops: Vec::new(),
            visits: Vec::new(),
            at_visit: 0,
            attempts: 0,
            missed: 0,
            run: 0,
            open: false,
            notes: Vec::new(),
            steer: Steer { sign: 1.0, push: None },
            stuck: Stuck::default(),
            leg: 0,
            turned: 0.0,
            last_yaw: 0.0,
            menu_since: None,
            problem: String::new(),
            lines: VecDeque::new(),
            records: VecDeque::new(),
            ending: None,
        }
    }

    pub fn pad(&self) -> Pad {
        self.pad
    }

    /// The person has the pad: what a real one does goes to the game.
    pub fn hands_off(&self) -> bool {
        matches!(self.step, Step::Paused { .. } | Step::Over)
    }

    /// The start screens matter now (the game half reads them only then).
    pub fn at_title(&self) -> bool {
        matches!(self.step, Step::Title | Step::Paused { .. })
    }

    /// The answer to "may the player travel" is needed now.
    pub fn may_travel(&self) -> bool {
        matches!(self.step, Step::Leave { .. })
    }

    pub fn phase(&self) -> Phase {
        match self.step {
            Step::Settle { .. } => Phase::Settle,
            Step::Turn { .. } => Phase::Turn,
            Step::Run { .. } => Phase::Run,
            Step::Rest { .. } => Phase::Rest,
            _ => Phase::None,
        }
    }

    /// The number for `parts.bin`.
    pub fn mark(&self) -> u16 {
        match self.phase() {
            Phase::None => 0,
            p => mark(self.run, p),
        }
    }

    pub fn ending(&self) -> Option<&(Ending, String)> {
        self.ending.as_ref()
    }

    /// The next line for the script's log, and the next for `stops.csv`.
    pub fn line(&mut self) -> Option<String> {
        self.lines.pop_front()
    }
    pub fn record(&mut self) -> Option<String> {
        self.records.pop_front()
    }

    pub fn status(&self) -> Status {
        let v = self.visits.get(self.at_visit);
        Status {
            step: self.step.name(),
            stop: if v.is_some() { self.at_visit as u32 + 1 } else { 0 },
            of: self.visits.len() as u32,
            name: v.map_or(String::new(), |v| self.title(v)),
            part: v.map_or(0, |v| v.part),
            progress: self.progress,
            problem: self.problem.clone(),
            paused: matches!(self.step, Step::Paused { .. }),
        }
    }

    fn title(&self, v: &Visit) -> String {
        let s = &self.stops[v.stop];
        format!("{}: {}{}", s.key, s.name, if v.again { " (again)" } else { "" })
    }

    fn say(&mut self, text: String) {
        self.lines.push_back(text);
    }

    fn moved_on(&mut self, t: f64) {
        self.progress += 1;
        self.progress_at = t;
        self.problem.clear();
    }

    fn go(&mut self, t: f64, step: Step) {
        (self.step, self.since, self.tap) = (step, t, None);
        self.moved_on(t);
    }

    fn over(&mut self, how: Ending, why: impl Into<String>) -> Order {
        let why = why.into();
        self.close("cut short");
        self.pad = Pad::default();
        self.say(format!(
            "{}: {why}",
            match how {
                Ending::Done => "THE ROUTE IS DONE",
                Ending::Stopped => "STOPPED",
                Ending::Failed => "GIVEN UP",
            }
        ));
        self.ending = Some((how, why));
        self.step = Step::Over;
        Order::End
    }

    /// The running arrival is over: its line for `stops.csv`.
    fn close(&mut self, result: &str) {
        if !std::mem::take(&mut self.open) {
            return;
        }
        let Some(v) = self.visits.get(self.at_visit) else { return };
        let s = &self.stops[v.stop];
        if self.stuck.times > 0 {
            self.notes.push(format!("stuck {} time(s)", self.stuck.times));
        }
        let notes = std::mem::take(&mut self.notes).join("; ").replace(',', ";");
        self.records.push_back(format!(
            "{},{},{},{},{},{},{},{result},{notes}",
            self.run,
            s.key,
            s.name.replace(',', ""),
            v.part,
            v.again as u8,
            s.grace.flag,
            s.grace.entity
        ));
    }

    /// What the save has unlocked, after [`Order::Graces`].
    pub fn graces(&mut self, t: f64, unlocked: &[Grace], ashen: bool) {
        self.stops = route(unlocked, ashen);
        self.visits = visits(&self.stops, self.second_part, self.snapshots);
        let names: Vec<String> = self.stops.iter().map(|s| format!("{} {} ({})", s.key, s.name, s.grace.flag)).collect();
        self.say(format!("route: {} of {} unlocked graces, {} stops in all: {}", self.stops.len(), unlocked.len(), self.visits.len(), names.join(", ")));
        self.go(t, Step::Leave { asked: None, tries: 0 });
    }

    /// The 120 fps mode is on, or it was refused.
    pub fn raised(&mut self, t: f64, on: bool) {
        let Step::Raise { tries, .. } = self.step else { return };
        if on {
            self.go(t, Step::Leave { asked: None, tries: 0 });
        } else {
            self.step = Step::Raise { tries: tries + 1, not_before: t + 5.0, asked: false };
        }
    }

    /// The memory is copied (its writing goes on), or nothing was taken.
    pub fn copied(&mut self, taken: bool) {
        if let Step::Rest { taken: t, .. } = &mut self.step {
            *t = Some(taken);
        }
    }

    /// The next planned arrival, the other part, or the end.
    fn next(&mut self, t: f64) -> Order {
        let part = self.visits.get(self.at_visit).map_or(1, |v| v.part);
        self.at_visit += 1;
        self.attempts = 0;
        match self.visits.get(self.at_visit) {
            None => return self.over(Ending::Done, format!("{} stops", self.visits.len())),
            Some(v) if v.part != part => self.go(t, Step::Raise { tries: 0, not_before: t + 1.0, asked: false }),
            Some(_) => self.go(t, Step::Leave { asked: None, tries: 0 }),
        }
        Order::Nothing
    }

    fn press(&mut self, t: f64, button: u16) {
        self.tap = Some((button, t + TAP_S));
    }

    /// Closes a window that holds the controls in the world: "back", which never accepts anything.
    fn close_menu(&mut self, s: &Seen) {
        if !s.menu {
            self.menu_since = None;
            return;
        }
        let since = *self.menu_since.get_or_insert(s.t);
        if s.t - since > 1.2 {
            self.press(s.t, B);
            self.menu_since = Some(s.t);
            self.problem = "a window is open in the game".into();
        }
    }

    pub fn step(&mut self, s: &Seen) -> Order {
        self.pad = Pad::default();
        if self.step == Step::Over {
            return Order::Nothing;
        }
        let began = *self.began.get_or_insert(s.t);
        if self.progress == 0 {
            self.go(s.t, Step::Title);
            self.say("the autopilot waits for the start screens. A key, the mouse or a pad used in the game pauses it".into());
        }
        if s.stop {
            return self.over(Ending::Stopped, "asked to stop");
        }
        if s.t - began > TOTAL_S {
            return self.over(Ending::Stopped, format!("{:.0} minutes are the most a session may take", TOTAL_S / 60.0));
        }
        let playing = matches!(self.step, Step::Settle { .. } | Step::Turn { .. } | Step::Run { .. } | Step::Rest { .. });
        if let Step::Paused { began, last } = self.step {
            return self.paused(s, began, last);
        }
        if s.person || (playing && !s.front) {
            let why = if s.person { "somebody uses the keyboard, the mouse or a pad in the game" } else { "another window came in front of the game" };
            self.close("cut short");
            self.say(format!("PAUSED: {why}. It goes on {QUIET_S:.0} s after the last of it"));
            self.go(s.t, Step::Paused { began: s.t, last: s.t });
            self.problem = why.into();
            return Order::Nothing;
        }
        if s.t - self.progress_at > NO_PROGRESS_S {
            let more = if self.problem.is_empty() { String::new() } else { format!(" ({})", self.problem) };
            return self.over(Ending::Failed, format!("no progress for {:.0} minutes: {}{more}", NO_PROGRESS_S / 60.0, self.step.name()));
        }
        // The end of a life, or a load nobody asked for, ends the stop.
        if playing && s.in_world && !s.alive {
            self.close("died");
            self.say("the player died: it goes on at the next stop".into());
            self.go(s.t, Step::Dead { left: false });
        } else if playing && !s.in_world && !matches!(self.step, Step::Settle { .. }) {
            self.close("left the world");
            self.say("the player left the world: it goes on at the next stop".into());
            self.go(s.t, Step::Dead { left: true });
        }

        let order = self.act(s);
        if self.step == Step::Over {
            return order;
        }
        if let Some((button, until)) = self.tap {
            if s.t < until {
                self.pad.buttons |= button;
            } else {
                self.tap = None;
            }
        }
        order
    }

    fn paused(&mut self, s: &Seen, began: f64, mut last: f64) -> Order {
        self.progress_at = s.t;
        if s.person || !s.front {
            last = s.t;
        }
        if s.t - began > PAUSE_MOST_S {
            return self.over(Ending::Stopped, format!("paused for {:.0} minutes", PAUSE_MOST_S / 60.0));
        }
        if s.t - last < QUIET_S {
            self.step = Step::Paused { began, last };
            return Order::Nothing;
        }
        self.say("it goes on".into());
        if !matches!(s.screen, Screen::Game { .. }) && !s.in_world {
            self.guide = Guide::default();
            self.go(s.t, Step::Title);
        } else if self.visits.is_empty() {
            self.go(s.t, Step::World);
        } else {
            self.go(s.t, Step::Leave { asked: None, tries: 0 });
        }
        Order::Nothing
    }

    fn act(&mut self, s: &Seen) -> Order {
        let t = s.t;
        let e = t - self.since;
        match self.step {
            Step::Title => {
                if s.in_world {
                    self.say("in the world".into());
                    self.go(t, Step::World);
                    return Order::Nothing;
                }
                if !s.front && !matches!(s.screen, Screen::Game { .. }) {
                    self.problem = "the game's window is not in front, and then it takes no input".into();
                    return Order::Nothing;
                }
                if e > TITLE_S {
                    return self.over(Ending::Failed, format!("not in the world after {:.0} minutes", TITLE_S / 60.0));
                }
                match self.guide.step(t, s.screen, s.window) {
                    Err(why) => return self.over(Ending::Failed, why),
                    Ok((button, new)) => {
                        if new {
                            // The five minutes above count from the first screen on.
                            self.moved_on(t);
                            if s.screen != Screen::None {
                                self.say(format!("start screens: {}", describe(&s.screen)));
                            }
                        }
                        if let Some(b) = button {
                            self.press(t, b);
                        }
                    }
                }
            }
            Step::World => {
                self.close_menu(s);
                if !(s.in_world && s.alive) {
                    self.since = t;
                } else if e >= FIRST_S && !s.menu && !s.cutscene {
                    return Order::Graces;
                }
            }
            Step::Leave { asked, tries } => {
                self.close_menu(s);
                if self.stops.is_empty() {
                    return self.over(Ending::Failed, "this save has no grace to travel to");
                }
                // The travel began although it was given up.
                if asked.is_some() && !s.in_world {
                    self.go(t, Step::Load { left: true, tries });
                    return Order::Nothing;
                }
                if !(s.in_world && s.alive) || s.menu || s.cutscene || s.writing || e < 1.0 {
                    return Order::Nothing;
                }
                if !s.can_travel {
                    self.problem = "the game allows no fast travel here".into();
                    return Order::Nothing;
                }
                if tries == 0 && self.attempts >= ATTEMPTS {
                    return self.miss(t, "disturbed too often");
                }
                self.attempts += (tries == 0) as u32;
                let v = self.visits[self.at_visit];
                let grace = self.stops[v.stop].grace;
                self.say(format!("stop {} of {}, part {}: {}", self.at_visit + 1, self.visits.len(), v.part, self.title(&v)));
                self.go(t, Step::Load { left: false, tries: tries + 1 });
                return Order::Travel(grace.entity);
            }
            Step::Load { left, tries } => {
                if !s.in_world {
                    self.step = Step::Load { left: true, tries };
                } else if !left && !s.alive {
                    // The load that comes now is the respawn.
                    self.say("the player died before the fast travel began: it goes on at the next stop".into());
                    self.go(t, Step::Dead { left: false });
                } else if left && s.alive {
                    self.run += 1;
                    self.open = true;
                    self.missed = 0;
                    self.stuck = Stuck::default();
                    self.go(t, Step::Settle { clock: false, still: t, at: s.at });
                } else if !left && e > TRAVEL_S {
                    if tries >= TRAVELS {
                        return self.miss(t, "the fast travel does not begin");
                    }
                    self.go(t, Step::Leave { asked: Some(t), tries });
                }
            }
            Step::Settle { clock, mut still, at } => {
                self.close_menu(s);
                if !s.in_world {
                    // Still loading: it counts from the moment the world is there.
                    self.since = t;
                    return Order::Nothing;
                }
                if (0..3).any(|i| (s.at[i] - at[i]).abs() > 0.1) {
                    still = t;
                }
                self.step = Step::Settle { clock: true, still, at: s.at };
                if !clock {
                    let v = self.visits[self.at_visit];
                    let (hour, minute) = self.stops[v.stop].clock;
                    return Order::Clock(hour, minute);
                }
                let ready = e >= SETTLE_S && t - still >= STILL_S && !s.menu && !s.cutscene;
                if ready || (e >= SETTLE_MOST_S && !s.menu) {
                    if !ready {
                        self.notes.push("never stood still".into());
                    }
                    (self.turned, self.last_yaw) = (0.0, s.yaw);
                    self.go(t, Step::Turn { from: s.yaw });
                }
            }
            Step::Turn { from } => {
                self.close_menu(s);
                self.turned += apart(s.yaw, self.last_yaw);
                self.last_yaw = s.yaw;
                if e >= TURN_S {
                    if self.turned.abs() < 5.0 {
                        self.notes.push(format!("the camera turned only {:.0} degrees", self.turned.abs().to_degrees()));
                    }
                    self.leg = 0;
                    self.go(t, Step::Run { from });
                    return Order::Nothing;
                }
                // Never more than a sixth of a turn ahead, or the short way round would be the wrong one.
                let to = from + (TAU as f64 * e / TURN_S) as f32;
                let to = s.yaw + apart(to, s.yaw).clamp(-1.0, 1.0);
                self.pad.right[0] = self.steer.step(t, s.yaw, to);
            }
            Step::Run { from } => {
                self.close_menu(s);
                if e >= RUN_S {
                    self.go(t, Step::Rest { asked: false, taken: None });
                    return Order::Nothing;
                }
                let (leg, held) = run_plan(e);
                if leg != self.leg {
                    self.leg = leg;
                    self.moved_on(t);
                }
                let (detour, jump) = self.stuck.step(t, s.at);
                if jump {
                    self.press(t, A);
                }
                self.pad.buttons = held;
                self.pad.left = [0.0, 1.0];
                self.pad.right[0] = self.steer.step(t, s.yaw, from + leg as f32 * FRAC_PI_2 + detour);
            }
            Step::Rest { asked, taken } => {
                let v = self.visits[self.at_visit];
                let wanted = v.snapshot && taken != Some(false);
                if !wanted {
                    if e >= 0.5 {
                        self.close("ok");
                        return self.next(t);
                    }
                } else if !asked {
                    self.close_menu(s);
                    // Standing still, nothing open, the copy before this one written.
                    if e >= 2.0 && !s.menu && !s.cutscene && !s.writing {
                        self.step = Step::Rest { asked: true, taken };
                        return Order::Snapshot;
                    }
                } else if (taken == Some(true) && !s.writing && e >= 4.0) || e > WRITING_MOST_S {
                    self.close("ok");
                    return self.next(t);
                }
            }
            Step::Raise { tries, not_before, asked } => {
                if tries >= RAISES {
                    return self.over(Ending::Failed, "the game's 120 fps mode was refused: only the first part was measured");
                }
                if !asked && t >= not_before {
                    self.step = Step::Raise { tries, not_before, asked: true };
                    return Order::RaiseCap;
                }
            }
            Step::Dead { left } => {
                if !s.in_world {
                    self.step = Step::Dead { left: true };
                } else if s.alive && (left || e > 10.0) {
                    if e > 3.0 {
                        return self.next(t);
                    }
                } else if s.menu && !s.alive {
                    // Where to come back: the game's own first answer.
                    let since = *self.menu_since.get_or_insert(t);
                    if t - since > 2.0 {
                        self.press(t, A);
                        self.menu_since = Some(t);
                    }
                }
            }
            Step::Paused { .. } | Step::Over => {}
        }
        Order::Nothing
    }

    /// This stop cannot be reached: the next one.
    fn miss(&mut self, t: f64, why: &str) -> Order {
        let name = self.visits.get(self.at_visit).map_or(String::new(), |v| self.title(v));
        self.say(format!("SKIPPED {name}: {why}"));
        self.missed += 1;
        if self.missed >= MISSED_IN_A_ROW {
            return self.over(Ending::Failed, format!("{MISSED_IN_A_ROW} stops in a row could not be reached: {why}"));
        }
        self.next(t)
    }
}

fn describe(s: &Screen) -> String {
    match s {
        Screen::None => "nothing yet".into(),
        Screen::Press { .. } => "press any button".into(),
        Screen::Notice { buttons, .. } => format!("a message with {buttons} button(s)"),
        Screen::Menu { entries, is_continue, .. } => format!("the title menu, {entries} entries, {} Continue", if *is_continue { "with" } else { "WITHOUT" }),
        Screen::Other { class } => format!("a window of another kind (class table +{class:#x})"),
        Screen::Game { .. } => "over, the save is loading".into(),
    }
}

/// For `state.json`.
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub step: &'static str,
    /// Counted from 1; 0 before the route is known.
    pub stop: u32,
    pub of: u32,
    pub name: String,
    pub part: u8,
    pub progress: u32,
    pub problem: String,
    pub paused: bool,
}

/// A string for JSON.
fn quoted(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if (c as u32) < 0x20 => out.push(' '),
            c => out.push(c),
        }
    }
    out + "\""
}

impl Status {
    /// `state.json`. `more`: the numbers the game side adds.
    pub fn json(&self, t: f64, fps: f32, at: Option<[f32; 3]>, area: &str, ending: Option<&(Ending, String)>) -> String {
        let place = at.map_or("null".into(), |p| format!("[{:.1},{:.1},{:.1}]", p[0], p[1], p[2]));
        let (over, why) = ending.map_or((String::new(), ""), |(e, w)| (format!("{e:?}").to_lowercase(), w.as_str()));
        format!(
            "{{\"seconds\":{t:.0},\"step\":{},\"stop\":{},\"of\":{},\"name\":{},\"part\":{},\"position_known\":{},\"position\":{place},\"area\":{},\"fps\":{:.1},\"progress\":{},\"paused\":{},\"problem\":{},\"over\":{},\"why\":{}}}\n",
            quoted(self.step),
            self.stop,
            self.of,
            quoted(&self.name),
            self.part,
            at.is_some(),
            quoted(area),
            if fps.is_finite() { fps } else { 0.0 },
            self.progress,
            self.paused,
            quoted(&self.problem),
            quoted(&over),
            quoted(why)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const G: fn(u32) -> Grace = |flag| Grace { flag, entity: 1_000_000_000 + flag };

    /// A small stand-in for the game: start screens, loads, a player that runs, a camera that turns.
    struct Game {
        t: f64,
        screens: Vec<Screen>,
        in_world: bool,
        alive: bool,
        load_until: f64,
        at: [f32; 3],
        yaw: f32,
        /// Radians a second at full stick; negative: inverted.
        camera: f32,
        graces: Vec<Grace>,
        travel_works: bool,
        cap_works: bool,
        writing_until: f64,
        wall: bool,
        person: bool,
        front: bool,
        stop: bool,
        held: u16,
        orders: Vec<(f64, Order)>,
        presses: Vec<(Screen, u16)>,
        lines: Vec<String>,
        records: Vec<String>,
        marks: Vec<u16>,
    }

    impl Game {
        fn new(screens: Vec<Screen>) -> Self {
            Self {
                t: 0.0,
                screens,
                in_world: false,
                alive: true,
                load_until: f64::MAX,
                at: [0.0; 3],
                yaw: 1.0,
                camera: 3.0,
                graces: [76101, 76111, 76201, 71005, 71102, 73002, 76108].map(G).to_vec(),
                travel_works: true,
                cap_works: true,
                writing_until: 0.0,
                wall: false,
                person: false,
                front: true,
                stop: false,
                held: 0,
                orders: Vec::new(),
                presses: Vec::new(),
                lines: Vec::new(),
                records: Vec::new(),
                marks: Vec::new(),
            }
        }

        fn frame(&mut self, p: &mut Pilot) {
            const DT: f64 = 1.0 / 30.0;
            self.t += DT;
            if !self.in_world && self.t >= self.load_until {
                (self.in_world, self.alive) = (true, true);
            }
            let screen = self.screens.first().copied().unwrap_or(Screen::Game { new_game: false });
            let seen = Seen {
                t: self.t,
                front: self.front,
                person: self.person,
                stop: self.stop,
                screen,
                window: self.screens.len() as u64,
                in_world: self.in_world,
                alive: self.alive,
                at: self.at,
                yaw: self.yaw,
                can_travel: self.in_world,
                writing: self.t < self.writing_until,
                ..Seen::default()
            };
            let order = p.step(&seen);
            match &order {
                Order::Graces => p.graces(self.t, &self.graces, false),
                Order::Travel(_) if self.travel_works => (self.in_world, self.load_until) = (false, self.t + 12.0),
                Order::RaiseCap => p.raised(self.t, self.cap_works),
                Order::Snapshot => {
                    p.copied(true);
                    self.writing_until = self.t + 30.0;
                }
                _ => {}
            }
            if order != Order::Nothing {
                self.orders.push((self.t, order));
            }
            // The title: a fresh press of the right button brings the next screen.
            let pad = p.pad();
            let fresh = pad.buttons & !self.held;
            self.held = pad.buttons;
            if !self.screens.is_empty() && fresh != 0 {
                self.presses.push((screen, fresh));
                if let Some(Screen::Menu { cursor, .. }) = self.screens.first_mut()
                    && *cursor > 0
                {
                    *cursor -= (fresh & UP != 0) as i32;
                } else if fresh & A != 0 {
                    self.screens.remove(0);
                    if self.screens.is_empty() {
                        self.load_until = self.t + 15.0;
                    }
                }
            }
            if self.in_world && self.alive {
                self.yaw += pad.right[0] * self.camera * DT as f32;
                if !self.wall {
                    let v = pad.left[1] * 6.0 * DT as f32;
                    self.at[0] += self.yaw.sin() * v;
                    self.at[2] += self.yaw.cos() * v;
                }
            }
            self.marks.push(p.mark());
            self.lines.extend(std::iter::from_fn(|| p.line()));
            self.records.extend(std::iter::from_fn(|| p.record()));
        }

        fn play(&mut self, p: &mut Pilot, seconds: f64) {
            let end = self.t + seconds;
            while self.t < end && p.ending().is_none() {
                self.frame(p);
            }
        }
    }

    const TITLE_MENU: Screen = Screen::Menu { entries: 6, is_continue: true, cursor: 0, ready: true };

    fn usual() -> Vec<Screen> {
        let ok = Screen::Notice { buttons: 1, ready: true };
        vec![ok, Screen::Press { ready: true }, ok, ok, TITLE_MENU]
    }

    #[test]
    fn a_packet_is_xinputs() {
        let p = Pad { buttons: A | UP, left: [0.0, 1.0], right: [-1.0, f32::NAN] };
        assert_eq!(p.packet(), [0x01, 0x10, 0, 0, 0, 0, 0xFF, 0x7F, 0x01, 0x80, 0, 0]);
        assert_eq!(Pad::default().packet(), [0; 12]);
    }

    /// The whole session: every stop twice, the first again in each part, the cap raised between, four copies, the end.
    #[test]
    fn a_whole_session_plays_itself() {
        let (mut g, mut p) = (Game::new(usual()), Pilot::new(true, 4));
        g.play(&mut p, 3000.0);
        assert_eq!(p.ending().map(|e| e.0), Some(Ending::Done), "{:?}", g.lines);
        // Under the limit with room for slower loads.
        assert!(g.t < 35.0 * 60.0, "{}", g.t);
        assert!(g.presses.iter().all(|(_, b)| *b == A) && g.presses.len() == 5, "{:?}", g.presses);
        let travels: Vec<u32> = g.orders.iter().filter_map(|(_, o)| if let Order::Travel(e) = o { Some(e - 1_000_000_000) } else { None }).collect();
        let once = [76111, 76201, 71005, 71102, 73002, 76108, 76111];
        assert_eq!(travels, [once, once].concat());
        let copies = g.orders.iter().filter(|(_, o)| *o == Order::Snapshot).count();
        assert_eq!((copies, g.orders.iter().filter(|(_, o)| *o == Order::RaiseCap).count()), (4, 1));
        assert!(g.orders.iter().any(|(_, o)| *o == Order::Clock(23, 0)));
        assert_eq!(g.records.len(), 14, "{:?}", g.records);
        assert!(g.records.iter().all(|r| r.contains(",ok,") && r.split(',').count() == RECORD_HEAD.split(',').count()), "{:?}", g.records);
        assert_eq!(g.records[0], "1,forest,Gatefront,1,0,76111,1000076111,ok,");
        assert_eq!(g.records[13], "14,forest,Gatefront,2,1,76111,1000076111,ok,");
        // Each arrival has its two measured phases, always of the same length.
        for run in 1..=14 {
            let of = |ph| g.marks.iter().filter(|m| **m == mark(run, ph)).count() as f64 / 30.0;
            assert!((of(Phase::Turn) - TURN_S).abs() < 0.2 && (of(Phase::Run) - RUN_S).abs() < 0.2, "{run}: {} {}", of(Phase::Turn), of(Phase::Run));
        }
        // Nothing is ordered after the end.
        assert_eq!(g.orders.last().unwrap().1, Order::End);
        g.frame(&mut p);
        assert_eq!((g.orders.last().unwrap().1.clone(), p.pad()), (Order::End, Pad::default()));
    }

    /// Two sessions do exactly the same.
    #[test]
    fn the_same_game_gives_the_same_session() {
        let all: Vec<_> = (0..2)
            .map(|_| {
                let (mut g, mut p) = (Game::new(usual()), Pilot::new(true, 4));
                g.play(&mut p, 3000.0);
                (g.orders, g.records, g.at)
            })
            .collect();
        assert_eq!(all[0], all[1]);
    }

    /// Whatever else the start screens show, nothing is accepted.
    #[test]
    fn the_title_never_goes_anywhere_else() {
        let cases: [(Vec<Screen>, &str, usize); 6] = [
            (vec![Screen::Menu { entries: 5, is_continue: false, cursor: 0, ready: true }], "has no Continue", 0),
            (vec![Screen::Press { ready: true }, Screen::Notice { buttons: 2, ready: true }], "a question with 2 answers", 1),
            (vec![Screen::Other { class: 0x2B2_0000 }], "unknown window", 0),
            (vec![Screen::Game { new_game: true }], "NEW GAME", 0),
            (vec![Screen::Notice { buttons: 0, ready: true }], "no progress", 0),
            (vec![Screen::Press { ready: false }], "no progress", 0),
        ];
        for (screens, why, presses) in cases {
            let (mut g, mut p) = (Game::new(screens), Pilot::new(true, 4));
            g.play(&mut p, 1000.0);
            let end = p.ending().unwrap();
            assert!(end.0 == Ending::Failed && end.1.contains(why), "{end:?}");
            assert_eq!(g.presses.len(), presses, "{:?}", g.presses);
        }
        // A cursor that is not on Continue is moved, not pressed.
        let mut screens = usual();
        *screens.last_mut().unwrap() = Screen::Menu { entries: 6, is_continue: true, cursor: 2, ready: true };
        let (mut g, mut p) = (Game::new(screens), Pilot::new(true, 0));
        g.play(&mut p, 60.0);
        assert_eq!(g.presses[4..].iter().map(|x| x.1).collect::<Vec<_>>(), [UP, UP, A]);
        assert!(g.in_world);
    }

    #[test]
    fn a_screen_that_does_not_react_is_given_up() {
        let mut guide = Guide::default();
        let (mut presses, mut t) = (0, 0.0);
        let why = loop {
            t += 0.1;
            match guide.step(t, TITLE_MENU, 7) {
                Ok((b, _)) => presses += b.is_some() as u32,
                Err(why) => break why,
            }
        };
        assert!(why.contains("do not react") && presses == PRESSES_ON_ONE, "{why} {presses}");
        // A window that flickers between ready and not is never pressed.
        let mut guide = Guide::default();
        for i in 0..200 {
            assert_eq!(guide.step(i as f64 * 0.1, Screen::Press { ready: i % 5 != 0 }, 7).unwrap().0, None);
        }
    }

    #[test]
    fn without_the_window_in_front_nothing_is_pressed() {
        let (mut g, mut p) = (Game::new(usual()), Pilot::new(true, 4));
        g.front = false;
        g.play(&mut p, 100.0);
        assert!(g.presses.is_empty() && p.status().problem.contains("not in front"));
        g.play(&mut p, 100.0);
        assert!(p.ending().unwrap().1.contains("not in front"));
    }

    #[test]
    fn a_person_pauses_it_and_the_stop_is_done_again() {
        let (mut g, mut p) = (Game::new(usual()), Pilot::new(false, 0));
        while p.phase() != Phase::Run {
            g.frame(&mut p);
        }
        g.person = true;
        g.frame(&mut p);
        assert_eq!((p.pad(), p.hands_off(), p.mark()), (Pad::default(), true, 0));
        // As long as they play, and 20 s more.
        g.play(&mut p, 240.0);
        g.person = false;
        g.play(&mut p, 19.0);
        assert!(p.status().paused);
        g.play(&mut p, 3.0);
        assert!(!p.status().paused);
        g.play(&mut p, 2000.0);
        assert_eq!(p.ending().unwrap().0, Ending::Done);
        assert!(g.records[0].starts_with("1,forest,") && g.records[0].contains(",cut short,"), "{:?}", g.records);
        assert!(g.records[1].starts_with("2,forest,") && g.records[1].contains(",ok,"));
        // Somebody who stays has the game: it is closed only after ten minutes.
        let (mut g, mut p) = (Game::new(usual()), Pilot::new(false, 0));
        g.play(&mut p, 100.0);
        g.person = true;
        g.play(&mut p, 590.0);
        assert!(p.ending().is_none());
        g.play(&mut p, 20.0);
        assert_eq!(p.ending().unwrap().0, Ending::Stopped);
    }

    #[test]
    fn a_death_ends_the_stop_and_the_route_goes_on() {
        let (mut g, mut p) = (Game::new(usual()), Pilot::new(false, 0));
        while p.phase() != Phase::Run {
            g.frame(&mut p);
        }
        g.play(&mut p, 5.0);
        g.alive = false;
        g.play(&mut p, 6.0);
        assert!(p.status().step.starts_with("died") && p.pad() == Pad::default());
        (g.in_world, g.load_until) = (false, g.t + 10.0);
        g.play(&mut p, 2000.0);
        assert_eq!(p.ending().unwrap().0, Ending::Done);
        assert!(g.records[0].contains(",died,") && g.records.len() == 7, "{:?}", g.records);
    }

    /// A death between the map's "yes" and the load: the respawn is not taken for the arrival.
    #[test]
    fn a_respawn_is_not_an_arrival() {
        let (mut g, mut p) = (Game::new(usual()), Pilot::new(false, 0));
        g.travel_works = false;
        while !g.orders.iter().any(|(_, o)| matches!(o, Order::Travel(_))) {
            g.frame(&mut p);
        }
        g.alive = false;
        g.play(&mut p, 4.0);
        (g.travel_works, g.in_world, g.load_until) = (true, false, g.t + 10.0);
        g.play(&mut p, 2000.0);
        assert_eq!(p.ending().unwrap().0, Ending::Done);
        assert!(g.records[0].starts_with("1,lake,") && g.records.len() == 6, "{:?}", g.records);
    }

    #[test]
    fn a_wall_is_noticed_and_an_inverted_camera_too() {
        let (mut g, mut p) = (Game::new(usual()), Pilot::new(false, 0));
        (g.wall, g.camera) = (true, -2.0);
        while g.records.is_empty() {
            g.frame(&mut p);
        }
        assert!(g.records[0].contains("stuck") && !g.records[0].contains("degrees"), "{:?}", g.records);
        // A free player comes back near the grace, and the camera's slow turn ends where it began.
        let (mut g, mut p) = (Game::new(usual()), Pilot::new(false, 0));
        while p.phase() != Phase::Turn {
            g.frame(&mut p);
        }
        let from = g.yaw;
        while p.phase() == Phase::Turn {
            g.frame(&mut p);
        }
        assert!((g.yaw - from - TAU).abs() < 0.2, "{} {}", from, g.yaw);
        let start = g.at;
        while p.phase() == Phase::Run {
            g.frame(&mut p);
        }
        let far = (g.at[0] - start[0]).hypot(g.at[2] - start[2]);
        assert!(far < 15.0, "{far}");
        assert!(!g.records.iter().any(|r| r.contains("stuck")));
    }

    #[test]
    fn refusals_and_limits_end_it_with_a_reason() {
        let end = |change: fn(&mut Game)| {
            let (mut g, mut p) = (Game::new(usual()), Pilot::new(true, 0));
            change(&mut g);
            g.play(&mut p, 4000.0);
            (p.ending().cloned().unwrap(), g.t)
        };
        let ((how, why), _) = end(|g| g.travel_works = false);
        assert!(how == Ending::Failed && why.contains("does not begin"), "{why}");
        let ((how, why), _) = end(|g| g.cap_works = false);
        assert!(how == Ending::Failed && why.contains("120 fps mode was refused"), "{why}");
        let ((how, why), _) = end(|g| g.graces.clear());
        assert!(how == Ending::Failed && why.contains("no grace"), "{why}");
        // A load that never ends.
        let (mut g, mut p) = (Game::new(usual()), Pilot::new(true, 0));
        while !g.orders.iter().any(|(_, o)| matches!(o, Order::Travel(_))) {
            g.frame(&mut p);
        }
        let from = g.t;
        g.load_until = f64::MAX;
        g.play(&mut p, 4000.0);
        assert!(p.ending().unwrap().1.contains("no progress for 3 minutes: fast travel") && g.t - from < 185.0, "{:?}", p.ending());
        // The script's word, at any time.
        let (mut g, mut p) = (Game::new(usual()), Pilot::new(true, 0));
        g.play(&mut p, 200.0);
        g.stop = true;
        g.play(&mut p, 1.0);
        assert_eq!(p.ending().unwrap().0, Ending::Stopped);
        assert!(g.records.last().unwrap().contains(",cut short,"));
        // The total, however the time went.
        let mut p = Pilot::new(true, 0);
        let mut s = Seen { t: 1.0, front: true, ..Seen::default() };
        assert_eq!(p.step(&s), Order::Nothing);
        s.t += TOTAL_S + 1.0;
        assert_eq!(p.step(&s), Order::End);
    }

    #[test]
    fn the_route_takes_what_the_save_has() {
        let keys = |flags: &[u32], ashen: bool| -> Vec<(&'static str, u32)> {
            route(&flags.iter().copied().map(G).collect::<Vec<_>>(), ashen).iter().map(|s| (s.key, s.grace.flag)).collect()
        };
        // Everything: the first of each list, whatever the order it comes in.
        let mut all: Vec<u32> = ROUTE.iter().flat_map(|w| w.graces.iter().map(|g| g.0)).collect();
        all.reverse();
        let whole = [("forest", 76111), ("lake", 76201), ("castle", 71005), ("town", 71102), ("cave", 73002), ("night", 76108)];
        assert_eq!(keys(&all, false), whole);
        assert_eq!(keys(&all, true)[3], ("town", 71122), "the burned capital has other graces");
        assert_eq!(keys(&[71102, 76301], true)[0], ("town", 76301));
        // One grace serves one stop only.
        assert_eq!(keys(&[76101], false), [("forest", 76101)]);
        // Few: filled up by number, never with the Roundtable Hold or a grace of the other capital.
        assert_eq!(keys(&[76101, 76402, 71190, 71125, 76155, 76150, 76151], false), [("forest", 76101), ("other", 76150), ("other", 76151), ("other", 76155)]);
        assert_eq!(keys(&[], false), []);
        assert!(route(&[Grace { flag: 76111, entity: 0 }], false).is_empty());
    }

    #[test]
    fn copies_lie_at_the_wanted_stops() {
        let stops = route(&[76111, 76201, 71005, 71102].map(G), false);
        let of = |n: u32, second: bool| -> Vec<usize> { visits(&stops, second, n).iter().enumerate().filter(|(_, v)| v.snapshot).map(|(i, _)| i).collect() };
        assert_eq!((of(4, true), of(2, true), of(0, true), of(4, false)), (vec![0, 2, 3, 5], vec![0, 2], vec![], vec![0, 2, 3]));
        assert_eq!(visits(&stops, true, 0).len(), 10);
        assert_eq!(visits(&stops[..1], true, 4).len(), 2);
    }

    #[test]
    fn the_state_is_json_whatever_the_text() {
        let s = Status { step: "run", stop: 3, of: 14, name: "castle: \"x\\y\"\n".into(), part: 1, progress: 7, problem: String::new(), paused: false };
        assert_eq!(
            s.json(12.4, 59.94, Some([1.0, 2.0, 3.5]), "m10_00_00_00", Some(&(Ending::Failed, "no".into()))),
            "{\"seconds\":12,\"step\":\"run\",\"stop\":3,\"of\":14,\"name\":\"castle: \\\"x\\\\y\\\" \",\"part\":1,\"position_known\":true,\"position\":[1.0,2.0,3.5],\"area\":\"m10_00_00_00\",\"fps\":59.9,\"progress\":7,\"paused\":false,\"problem\":\"\",\"over\":\"failed\",\"why\":\"no\"}\n"
        );
    }
}
