//! The autopilot inside the game (`crate::auto` holds its rules): the pad the game reads, the start screens read from the
//! game's own objects, the fast travel through the map's own call, and the files the session's script follows.
//!
//! Nothing here exists in a normal start: [`prepare`] looks for a profiling session with `auto = true` and does nothing
//! without it. No position, flag or rule is written. What changes in the game: two entries of its import table (the pad's
//! state and vibration) lead here for the life of the process, which is one session.
//!
//! All addresses: 2.7.2.0, found statically on 2026-12-29 (`tests::against_the_game` holds the instructions they were
//! read from; `check-source.cjs` the bytes of the two functions that are called and the names of the class tables).
//!
//! **Start screens.** CSSystemStep is a static ([`SYSTEM_STEP`], stored at 0x140DEF7C8). Each step keeps its child one
//! field behind an `EzChildStep`: system +0x320 TitleFlowStep, +0xC8 CSMoveMapListStep, +0xC0 GameRootStep, +0x120
//! TitleStep. TitleStep: +0x48 the running step (0 InitMenu, 3 BeginTitle, 4 BeginNewGame, 5 PlayGame, 6 GameStepWait, 10
//! MenuJobWait), +0x3E0 a new game was begun (0 at BeginTitle, 1 at BeginNewGame), +0xE0 its stack of windows. A stack
//! holds up to eight pointers and at +0x48 how many; the update 0x140735220 gives the input to the last one only, and
//! every window has a stack of its own at +0x50 whose windows come before it. A list window (0x142AA7110 and the message
//! box built on it) has its entries at +0x1290 to +0x1298, 0x210 bytes each with the action's object pointer at +0xB8, the
//! cursor at +0xB0C (list at +0xA38, getter 0x14073B120), and takes a press once +0x2300 has reached +0x1278 (0x14078F360).
//! The title menu 0x1409AD280 puts "Continue" first, exactly when the last used slot holds a character; its action has the
//! class table 0x142B2BA38. The text of a message lies at +0x1B40 (strings of 0x38 bytes, their number at +0x1BB8).
//!
//! **Travel.** The map's "yes" (0x1407A4C20) asks for the script event `Lua_Warp` through 0x14058F750 with the grace's
//! `bonfireEntityId`; the event runs WarpNextStage_Bonfire 0x140596470, the call travel.rs of the co-op mod knows.
//!
//! **The window.** The input update 0x140E37000 clears everything while the game's window is not in front, pads too. Its
//! message handler answers WM_CLOSE with the quit request (byte 0x144592945) and hides the window: no question, no menu.

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};

use eldenring::cs::{BonfireWarpParam, CSEventFlagMan, SoloParamRepository, WorldAreaTime};
use fromsoftware_shared::FromStatic;
use unseamless_core::scrub::{self, Hits, Scrubber, Tags};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Memory::{PAGE_PROTECTION_FLAGS, PAGE_READWRITE, VirtualProtect};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetLastInputInfo, INPUT, INPUT_MOUSE, LASTINPUTINFO, SendInput};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow, IsWindowVisible, PostMessageW, SetForegroundWindow, WM_CLOSE};

use crate::auto::{ASHEN_FLAG, Ending, Grace, Order, Pad, Phase, Pilot, RECORD_HEAD, Screen, Seen, Status};
use crate::game::{mem, say, seconds};
use crate::profile::Session;

const IMAGE: usize = 0x1_4000_0000;
/// The game's import slots for XINPUT1_4 (ordinals 2 and 3; only 4-byte aligned, each inside one cache line).
const PAD_STATE_SLOT: usize = 0x1_44C1_4EE4;
const PAD_VIBRATION_SLOT: usize = 0x1_44C1_4EDC;

const SYSTEM_STEP: usize = 0x1_43D8_C720;
const SYSTEM_VTABLE_OFFSET: usize = 0x1_42BD_61A0 - 0x1_4000_0000;
const TITLE_FLOW_VTABLE_OFFSET: usize = 0x1_42A0_29E8 - 0x1_4000_0000;
const MOVE_MAP_LIST_VTABLE_OFFSET: usize = 0x1_429F_E490 - 0x1_4000_0000;
const GAME_ROOT_VTABLE_OFFSET: usize = 0x1_42B6_0B58 - 0x1_4000_0000;
const TITLE_STEP_VTABLE_OFFSET: usize = 0x1_42B6_8D40 - 0x1_4000_0000;
const TITLE_TOP_VTABLE_OFFSET: usize = 0x1_42B2_B5D8 - 0x1_4000_0000;
const MESSAGE_BOX_VTABLE_OFFSET: usize = 0x1_42B0_86C0 - 0x1_4000_0000;
const COMMANDS_VTABLE_OFFSET: usize = 0x1_42AA_7110 - 0x1_4000_0000;
/// The action behind "Continue" in the title menu.
const CONTINUE_VTABLE_OFFSET: usize = 0x1_42B2_BA38 - 0x1_4000_0000;
/// The list control inside a list window: it lies in the window's own stack, but the window reads the press (seen live).
const GRID_VTABLE_OFFSET: usize = 0x1_42A9_6528 - 0x1_4000_0000;
const ENTRY: usize = 0x210;

/// The object behind the script events, and the request for a fast travel: `(object, &bonfireEntityId)`.
const EVENTS: usize = 0x1_43D6_EED8;
const TRAVEL_OFFSET: usize = 0x1_4058_F750 - 0x1_4000_0000;
const TRAVEL_PROLOGUE: [u8; 23] =
    [0x40, 0x55, 0x56, 0x57, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8D, 0xAC, 0x24, 0x30, 0xFB, 0xFF, 0xFF, 0x48, 0x81, 0xEC, 0xD0, 0x05, 0x00, 0x00];
/// `CanWarp`: whether the map would offer a fast travel to the player. Reads only.
const CAN_TRAVEL_OFFSET: usize = 0x1_407C_6040 - 0x1_4000_0000;
const CAN_TRAVEL_PROLOGUE: [u8; 16] = [0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x05, 0xCD, 0x6F, 0x5A, 0x03, 0x48, 0x85, 0xC0, 0x75, 0x2E];
/// What it reads first.
const WORLD_CHR_MAN: usize = 0x1_43D6_D018;

// ---- the pad ----------------------------------------------------------------------------------------

type PadState = unsafe extern "system" fn(u32, *mut [u8; 16]) -> u32;
type PadVibration = unsafe extern "system" fn(u32, *const u32) -> u32;
const NOT_CONNECTED: u32 = 1167;
const BAD_ARGUMENTS: u32 = 160;

/// Windows' own functions, for the log thread and for a person who takes over.
static REAL_STATE: AtomicUsize = AtomicUsize::new(0);
static REAL_VIBRATION: AtomicUsize = AtomicUsize::new(0);
/// Our pad's twelve bytes, and how often it was read.
static HELD: AtomicU64 = AtomicU64::new(0);
static HELD_RIGHT: AtomicU32 = AtomicU32::new(0);
static PACKET: AtomicU32 = AtomicU32::new(0);
/// The person has the game: a real pad goes through. Its number plus one, 0 for none.
static THROUGH: AtomicBool = AtomicBool::new(false);
static REAL_PAD: AtomicU32 = AtomicU32::new(0);

fn hold(pad: Pad) {
    let p = pad.packet();
    let [a, b, c, d, e, f, g, h, i, j, k, l] = p;
    HELD.store(u64::from_le_bytes([a, b, c, d, e, f, g, h]), Relaxed);
    HELD_RIGHT.store(u32::from_le_bytes([i, j, k, l]), Relaxed);
}

/// The game's XInputGetState: one pad, always there, and it is ours.
///
/// # Safety
/// Called by the game with XInput's contract: `state` is null or 16 writable bytes.
unsafe extern "system" fn pad_state(index: u32, state: *mut [u8; 16]) -> u32 {
    if state.is_null() {
        return BAD_ARGUMENTS;
    }
    if index != 0 {
        return NOT_CONNECTED;
    }
    let real = REAL_PAD.load(Relaxed);
    if THROUGH.load(Relaxed) && real != 0 {
        // SAFETY: Windows' own function (kept by `install` before the slot led here) with the game's own arguments.
        let answer = unsafe { std::mem::transmute::<usize, PadState>(REAL_STATE.load(Relaxed))(real - 1, state) };
        if answer == 0 {
            return 0;
        }
    }
    let mut out = [0u8; 16];
    out[..4].copy_from_slice(&PACKET.fetch_add(1, Relaxed).to_le_bytes());
    out[4..12].copy_from_slice(&HELD.load(Relaxed).to_le_bytes());
    out[12..].copy_from_slice(&HELD_RIGHT.load(Relaxed).to_le_bytes());
    // SAFETY: not null, 16 writable bytes by the contract; no alignment is assumed.
    unsafe { state.cast::<u8>().copy_from_nonoverlapping(out.as_ptr(), 16) };
    0
}

/// The game's XInputSetState. Asking Windows for a pad that is not there takes long, so it is asked only for a real one.
///
/// # Safety
/// Called by the game with XInput's contract.
unsafe extern "system" fn pad_vibration(index: u32, vibration: *const u32) -> u32 {
    let real = REAL_PAD.load(Relaxed);
    if index == 0 && THROUGH.load(Relaxed) && real != 0 {
        // SAFETY: as above.
        return unsafe { std::mem::transmute::<usize, PadVibration>(REAL_VIBRATION.load(Relaxed))(real - 1, vibration) };
    }
    if index == 0 { 0 } else { NOT_CONNECTED }
}

/// Lead one import slot to `new`. The slot must hold exactly the exported function `name`, or ours already.
fn lead(slot: usize, name: windows::core::PCSTR, new: usize, keep: &AtomicUsize) -> Result<(), String> {
    // SAFETY: asks for a loaded module and one of its exports; the module stays loaded as the game imports it.
    let export = unsafe { GetModuleHandleW(windows::core::w!("XINPUT1_4.dll")).ok().and_then(|m| GetProcAddress(m, name)) }
        .ok_or("Windows' pad functions are not loaded")? as usize;
    lead_from(slot, export, new, keep)
}

fn lead_from(slot: usize, export: usize, new: usize, keep: &AtomicUsize) -> Result<(), String> {
    let now = mem::ptr(slot).unwrap_or(0);
    if now == new {
        return Ok(());
    }
    if now != export {
        return Err("another tool already stands between the game and the pads".into());
    }
    keep.store(export, Relaxed);
    let mut old = PAGE_PROTECTION_FLAGS::default();
    // SAFETY: the loader's table of the game's image, just read; eight bytes inside one cache line, so a thread that calls
    // through it meanwhile sees one of two valid functions. The protection is put back.
    unsafe {
        VirtualProtect(slot as *const _, 8, PAGE_READWRITE, &mut old).map_err(|e| format!("the import table cannot be written ({e})"))?;
        (slot as *mut usize).write_unaligned(new);
        let mut was = PAGE_PROTECTION_FLAGS::default();
        let _ = VirtualProtect(slot as *const _, 8, old, &mut was);
    }
    Ok(())
}

static PROBLEM: Mutex<Option<String>> = Mutex::new(None);

fn automatic() -> Option<&'static Session> {
    crate::profile::session()?.as_ref().ok().filter(|s| s.wishes.auto)
}

/// Before the game looks for pads (it does at its start, and later only when Windows reports a new device): our pad is
/// there from the beginning. Only in a session that plays itself.
pub fn prepare() {
    if automatic().is_none() {
        return;
    }
    let result = mem::init().and_then(|_| pads_are_ours());
    if let (Err(why), Ok(mut p)) = (result, PROBLEM.lock()) {
        *p = Some(why);
    }
}

fn pads_are_ours() -> Result<(), String> {
    lead(mem::at(PAD_STATE_SLOT), windows::core::s!("XInputGetState"), pad_state as *const () as usize, &REAL_STATE)?;
    lead(mem::at(PAD_VIBRATION_SLOT), windows::core::s!("XInputSetState"), pad_vibration as *const () as usize, &REAL_VIBRATION)
}

// ---- reading the start screens -----------------------------------------------------------------------

fn table(offset: usize) -> usize {
    mem::at(IMAGE) + offset
}

/// The object a pointer leads to, if it is of the class with this table.
fn object(at: usize, class: usize) -> Option<usize> {
    mem::ptr(at).filter(|p| mem::ptr(*p) == Some(table(class)))
}

fn title_step() -> Option<usize> {
    let system = object(mem::at(SYSTEM_STEP), SYSTEM_VTABLE_OFFSET)?;
    let flow = object(system + 0x320, TITLE_FLOW_VTABLE_OFFSET)?;
    let list = object(flow + 0xC8, MOVE_MAP_LIST_VTABLE_OFFSET)?;
    let root = object(list + 0xC0, GAME_ROOT_VTABLE_OFFSET)?;
    object(root + 0x120, TITLE_STEP_VTABLE_OFFSET)
}

/// The window that gets the input: the last of a stack, or the last of that window's own stack.
fn leaf(mut stack: usize) -> Option<usize> {
    let mut window = None;
    for _ in 0..4 {
        let Some(b) = mem::read::<0x50>(stack) else { break };
        let f = mem::Fields(&b);
        let count = f.u64(0x48) as usize;
        let first = stack.next_multiple_of(8) - stack;
        if !(1..=8).contains(&count) {
            break;
        }
        let top = f.u64(first + (count - 1) * 8) as usize;
        match mem::ptr(top) {
            None => break,
            Some(class) if window.is_some() && class == table(GRID_VTABLE_OFFSET) => break,
            Some(_) => {}
        }
        window = Some(top);
        stack = top + 0x50;
    }
    window
}

/// How many entries a list window has, and where the first is.
fn entries(window: usize) -> Option<(u32, usize)> {
    let b = mem::read::<16>(window + 0x1290)?;
    let f = mem::Fields(&b);
    let (from, to) = (f.u64(0) as usize, f.u64(8) as usize);
    let size = to.checked_sub(from)?;
    (size.is_multiple_of(ENTRY) && size / ENTRY <= 32).then_some(((size / ENTRY) as u32, from))
}

fn screen() -> (Screen, usize) {
    let Some(step) = title_step() else { return (Screen::None, 0) };
    match mem::u32_at(step + 0x48) {
        Some(at @ 4..=9) => return (Screen::Game { new_game: at == 4 || mem::u8_at(step + 0x3E0) != Some(0) }, step),
        Some(_) => {}
        None => return (Screen::None, 0),
    }
    let Some(window) = leaf(step + 0xE0) else { return (Screen::None, 0) };
    let class = mem::ptr(window).unwrap_or(0).wrapping_sub(mem::at(IMAGE));
    let float = |o: usize| mem::u32_at(window + o).map_or(f32::NAN, f32::from_bits);
    let ready = float(0x2300) >= float(0x1278);
    let screen = match class {
        TITLE_TOP_VTABLE_OFFSET => Screen::Press { ready: mem::u8_at(window + 0xA40) == Some(0) },
        MESSAGE_BOX_VTABLE_OFFSET => entries(window).map_or(Screen::None, |(buttons, _)| Screen::Notice { buttons, ready }),
        COMMANDS_VTABLE_OFFSET => entries(window).filter(|e| e.0 > 0).map_or(Screen::None, |(entries, first)| {
            // The live menu has an empty entry before and after the real ones; the press (0x140790F00) takes
            // entry number `cursor` of the same list, the empty ones counted.
            let place = (0..entries).find(|i| object(first + *i as usize * ENTRY + 0xB8, CONTINUE_VTABLE_OFFSET).is_some());
            let cursor = mem::u32_at(window + 0xB0C).map_or(-1, |c| c as i32);
            Screen::Menu { entries, is_continue: place.is_some(), cursor: cursor.saturating_sub(place.unwrap_or(0) as i32), ready }
        }),
        _ => Screen::Other { class: u32::try_from(class).unwrap_or(u32::MAX) },
    };
    (screen, window)
}

/// The entries of a list window by the class table of their action, for a log that explains a menu nobody expected.
fn entry_classes(window: usize) -> String {
    let Some((n, first)) = entries(window) else { return "none".into() };
    let class = |i: u32| mem::ptr(first + i as usize * ENTRY + 0xB8).and_then(mem::ptr).map_or(0, |c| c.wrapping_sub(mem::at(IMAGE)));
    (0..n).map(|i| format!("+{:#x}", class(i))).collect::<Vec<_>>().join(" ")
}

/// What a message box says, for the log.
fn message(window: usize) -> String {
    let count = mem::read::<8>(window + 0x1BB8).map_or(0, u64::from_le_bytes).min(4) as usize;
    let first = (window + 0x1B40).next_multiple_of(8);
    let parts: Vec<String> = (0..count).filter_map(|i| string(first + i * 0x38)).filter(|s| !s.is_empty()).collect();
    parts.join(" / ")
}

/// A menu string: a pointer to fixed text, or a string object behind it (text at +0x10 while its room, +0x28, is under 8).
fn string(at: usize) -> Option<String> {
    let text = match mem::ptr(at) {
        Some(p) => p,
        None if mem::read::<8>(at + 0x28).map(u64::from_le_bytes)? < 8 => at + 0x10,
        None => mem::ptr(at + 0x10)?,
    };
    let mut out = Vec::new();
    while out.len() < 300 {
        match mem::read::<2>(text + out.len() * 2).map(u16::from_le_bytes)? {
            0 => break,
            c => out.push(c),
        }
    }
    Some(String::from_utf16_lossy(&out).replace(['\n', '\r'], " "))
}

// ---- main thread -------------------------------------------------------------------------------------

/// From the log thread: the game's window is in front; a person used something (ms since the start, plus one); the
/// script's file is there.
static FRONT: AtomicBool = AtomicBool::new(false);
static PERSON_AT: AtomicU64 = AtomicU64::new(0);
static STOP: AtomicBool = AtomicBool::new(false);
/// For the log thread.
static NEWS: Mutex<News> = Mutex::new(News { lines: Vec::new(), records: Vec::new(), state: None });

struct News {
    lines: Vec<String>,
    records: Vec<String>,
    state: Option<State>,
}

struct State {
    status: Status,
    area: u32,
    at: Option<[f32; 3]>,
    ending: Option<(Ending, String)>,
}

/// What [`Run`](super::profile::Run) knows of this frame.
pub struct World {
    pub t: f64,
    pub in_world: bool,
    pub alive: bool,
    pub menu: bool,
    pub cutscene: bool,
    pub at: [f32; 3],
    pub look: [f32; 3],
    pub area: u32,
    pub writing: bool,
}

/// What is left for the session to do.
#[derive(Debug, PartialEq)]
pub enum Left {
    Nothing,
    Snapshot,
    RaiseCap,
}

pub struct Auto {
    pilot: Pilot,
    window: usize,
    menu_told: bool,
    frames: u32,
}

impl Auto {
    pub fn new(session: &Session) -> Option<Self> {
        session.wishes.auto.then(|| Self { pilot: Pilot::new(session.wishes.second_part, session.wishes.snapshots), window: 0, menu_told: false, frames: 0 })
    }

    pub fn mark(&self) -> u16 {
        self.pilot.mark()
    }

    pub fn phase(&self) -> Phase {
        self.pilot.phase()
    }

    /// The game is in front of the person's eyes. Without it the frames are paced differently.
    pub fn in_front(&self) -> bool {
        FRONT.load(Relaxed)
    }

    pub fn copied(&mut self, taken: bool) {
        self.pilot.copied(taken);
    }

    pub fn raised(&mut self, t: f64, on: bool) {
        self.pilot.raised(t, on);
    }

    pub fn step(&mut self, w: &World) -> Left {
        self.frames = self.frames.wrapping_add(1);
        let title = !w.in_world && self.pilot.at_title();
        let (screen, window) = if title { screen() } else { (Screen::Game { new_game: false }, 0) };
        if title && window != std::mem::replace(&mut self.window, window) && matches!(screen, Screen::Notice { .. }) {
            self.news(|n| n.lines.push(format!("the game says: \"{}\"", message(window))));
        }
        if matches!(screen, Screen::Menu { is_continue: false, .. }) && !self.menu_told {
            self.menu_told = true;
            let line = entry_classes(window);
            self.news(|n| n.lines.push(format!("the menu's entries by the class of their action: {line}")));
        }
        let person = PERSON_AT.load(Relaxed);
        let seen = Seen {
            t: w.t,
            front: FRONT.load(Relaxed),
            person: person != 0 && w.t * 1000.0 - (person as f64) < 500.0,
            stop: STOP.load(Relaxed),
            screen,
            window: window as u64,
            in_world: w.in_world,
            alive: w.alive,
            menu: w.menu,
            cutscene: w.cutscene,
            at: w.at,
            yaw: w.look[0].atan2(w.look[2]),
            can_travel: w.in_world && self.pilot.may_travel() && can_travel(),
            writing: w.writing,
        };
        let order = self.pilot.step(&seen);
        let left = match order {
            Order::Nothing | Order::End => Left::Nothing,
            Order::Snapshot => Left::Snapshot,
            Order::RaiseCap => Left::RaiseCap,
            Order::Graces => {
                let (graces, ashen) = unlocked();
                self.pilot.graces(w.t, &graces, ashen);
                Left::Nothing
            }
            Order::Travel(entity) => {
                if let Err(why) = travel(entity) {
                    self.news(|n| n.lines.push(format!("no fast travel: {why}")));
                }
                Left::Nothing
            }
            Order::Clock(hour, minute) => {
                // SAFETY: main thread inside a task, as the SDK asks. The target of the game's own request for a time of
                // day (the co-op mod's world_time.rs), which its clock takes and clears in this frame's update.
                if let Ok(time) = unsafe { WorldAreaTime::instance_mut() } {
                    time.request_time(hour, minute, 0);
                }
                Left::Nothing
            }
        };
        hold(self.pilot.pad());
        THROUGH.store(self.pilot.hands_off(), Relaxed);
        let (lines, records): (Vec<_>, Vec<_>) = (std::iter::from_fn(|| self.pilot.line()).collect(), std::iter::from_fn(|| self.pilot.record()).collect());
        let ended = self.pilot.ending().is_some();
        if !lines.is_empty() || !records.is_empty() || ended || self.frames.is_multiple_of(30) {
            let state = State { status: self.pilot.status(), area: w.area, at: w.in_world.then_some(w.at), ending: self.pilot.ending().cloned() };
            self.news(|n| {
                n.lines.extend(lines);
                n.records.extend(records);
                n.state = Some(state);
            });
        }
        left
    }

    fn news(&self, f: impl FnOnce(&mut News)) {
        f(&mut NEWS.lock().unwrap_or_else(|p| p.into_inner()));
    }
}

fn reads(offset: usize, code: &[u8]) -> bool {
    let mut now = [0u8; 32];
    now.get_mut(..code.len()).is_some_and(|n| mem::bytes(table(offset), n) && n == code)
}

fn can_travel() -> bool {
    if mem::ptr(mem::at(WORLD_CHR_MAN)).is_none() || !reads(CAN_TRAVEL_OFFSET, &CAN_TRAVEL_PROLOGUE) {
        return false;
    }
    // SAFETY: the game's own test, its bytes just compared; main thread, the player is in the world, it only reads.
    unsafe { std::mem::transmute::<usize, extern "system" fn() -> bool>(table(CAN_TRAVEL_OFFSET))() }
}

fn travel(entity: u32) -> Result<(), &'static str> {
    if !reads(TRAVEL_OFFSET, &TRAVEL_PROLOGUE) {
        return Err("the game's function differs");
    }
    let events = mem::ptr(mem::at(EVENTS)).filter(|e| mem::ptr(e + 8).is_some()).ok_or("the game's script events are not there")?;
    // SAFETY: what the map's "yes" calls, with the same arguments, on the main thread; its bytes and its object were just
    // checked. It only asks for the event, which runs in the game's own time.
    unsafe { std::mem::transmute::<usize, extern "system" fn(usize, *const u32)>(table(TRAVEL_OFFSET))(events, &entity) };
    Ok(())
}

/// Every grace of the game's own list whose flag is on in this save, and whether the capital has burned.
fn unlocked() -> (Vec<Grace>, bool) {
    // SAFETY: main thread inside a task, as the SDK asks; reads only, no reference leaves this function.
    unsafe {
        let (Ok(params), Ok(flags)) = (SoloParamRepository::instance(), CSEventFlagMan::instance()) else { return (Vec::new(), false) };
        let on = |flag: u32| flag != 0 && flags.virtual_memory_flag.get_flag(flag);
        let all = params.rows::<BonfireWarpParam>().map(|(_, r)| (r.area_no(), Grace { flag: r.eventflag_id(), entity: r.bonfire_entity_id() }));
        (all.filter(|(area, g)| *area != 0 && g.entity != 0 && on(g.flag)).map(|(_, g)| g).collect(), on(ASHEN_FLAG))
    }
}

// ---- log thread --------------------------------------------------------------------------------------

/// The person's own input, seen from the log thread some twenty times a second.
#[derive(Default)]
struct Person {
    /// Keys that went down while the game was in front.
    keys: Vec<bool>,
    down: Vec<bool>,
    cursor: Option<(i32, i32)>,
    /// The last looks: did the cursor move?
    moves: u32,
    next_search: f64,
    search: u32,
}

/// Pushed further than any worn stick rests.
const STICK: u16 = 14_000;

fn pad_used(state: &[u8; 16]) -> bool {
    let f = mem::Fields(state);
    let axis = |o: usize| i16::from_le_bytes([f.u8(o), f.u8(o + 1)]).unsigned_abs();
    f.u8(4) | f.u8(5) != 0 || f.u8(6) > 60 || f.u8(7) > 60 || [8, 10, 12, 14].iter().any(|o| axis(*o) > STICK)
}

impl Person {
    /// Keys: 1 to 254 without the ones pads and tools stand for. The game's window decides whether they are for the game.
    fn keys(&mut self, front: bool, down: impl Fn(i32) -> bool) -> bool {
        self.keys.resize(256, false);
        self.down.resize(256, false);
        let mut any = false;
        for key in (1..0xFF).filter(|k| !(0xC3..=0xDA).contains(k) && *k != 0xE7 && *k != 0xE8) {
            let (now, was) = (down(key), self.down[key as usize]);
            self.down[key as usize] = now;
            self.keys[key as usize] = now && front && (!was || self.keys[key as usize]);
            any |= self.keys[key as usize];
        }
        any
    }

    /// The game puts the cursor back to the middle: one jump is the game, a moving hand moves it again and again.
    fn mouse(&mut self, front: bool, at: (i32, i32)) -> bool {
        let moved = self.cursor.replace(at).is_some_and(|b| (b.0 - at.0).abs() + (b.1 - at.1).abs() >= 3);
        self.moves = if front { self.moves << 1 | moved as u32 } else { 0 };
        (self.moves & 0x3FF).count_ones() >= 4
    }

    /// Real pads, asked beside the game's own import. One that is not there takes Windows long: only now and then.
    fn pads(&mut self, t: f64) -> bool {
        let real = REAL_STATE.load(Relaxed);
        if real == 0 {
            return false;
        }
        // SAFETY: Windows' own function with a buffer of its size.
        let ask = |i: u32, s: &mut [u8; 16]| unsafe { std::mem::transmute::<usize, PadState>(real)(i, s) } == 0;
        let mut state = [0u8; 16];
        if let Some(i) = REAL_PAD.load(Relaxed).checked_sub(1) {
            if ask(i, &mut state) {
                return pad_used(&state);
            }
            REAL_PAD.store(0, Relaxed);
        } else if t >= self.next_search {
            self.next_search = t + 2.0;
            self.search = (self.search + 1) % 4;
            if ask(self.search, &mut state) {
                REAL_PAD.store(self.search + 1, Relaxed);
                return pad_used(&state);
            }
        }
        false
    }

    fn look(&mut self, t: f64, front: bool) -> bool {
        // SAFETY: key state and cursor position, into our own variables.
        let keys = self.keys(front, |k| unsafe { GetAsyncKeyState(k) } < 0);
        let mut p = POINT::default();
        let mouse = unsafe { GetCursorPos(&mut p) }.is_ok() && self.mouse(front, (p.x, p.y));
        let pads = self.pads(t);
        keys || mouse || (pads && front)
    }
}

/// The game's window comes to the front at the start, and again when somebody took the front and then left the PC alone.
#[derive(Default)]
struct Front {
    been: bool,
    tries: u32,
    next: f64,
}

impl Front {
    const IDLE_MS: u32 = 20_000;

    /// Whether to ask for the front now.
    fn wants(&mut self, t: f64, front: bool, idle_ms: u32) -> bool {
        self.been |= front;
        if front || t < self.next {
            return false;
        }
        let first = !self.been && self.tries < 10;
        if !first && idle_ms < Self::IDLE_MS {
            return false;
        }
        self.tries += 1;
        self.next = t + 3.0;
        true
    }

    fn step(&mut self, t: f64) -> bool {
        let Some(window) = window() else { return false };
        // SAFETY: plain questions to Windows about the game's own window and the last input.
        unsafe {
            let front = GetForegroundWindow() == window;
            let mut last = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
            let idle = if GetLastInputInfo(&mut last).as_bool() { GetTickCount().wrapping_sub(last.dwTime) } else { 0 };
            if IsWindowVisible(window).as_bool() && self.wants(t, front, idle) {
                // Windows gives the front only to the program that had the last input: an empty mouse event, which moves
                // and presses nothing (the game itself sends the same one every 50 s against the screen saver).
                let nothing = INPUT { r#type: INPUT_MOUSE, ..Default::default() };
                SendInput(&[nothing], size_of::<INPUT>() as i32);
                let _ = SetForegroundWindow(window);
            }
            front
        }
    }
}

/// The game's window, from the window object (checked by its class table in `profile.rs`).
fn window() -> Option<HWND> {
    super::profile::window_handle().map(|h| HWND(h as *mut _))
}

pub struct Watch {
    person: Person,
    front: Front,
    dir: std::path::PathBuf,
    log: Option<File>,
    stops: Option<File>,
    scrub: Scrubber,
    next_state: f64,
    next_stop: f64,
    closed: bool,
    /// Frames and time at the last state, for the rate.
    frames: (u32, f64),
}

impl Watch {
    pub fn new(session: &Session) -> Option<Self> {
        if !session.wishes.auto {
            return None;
        }
        let make = |name: &str| File::create_new(session.dir.join(name)).ok();
        let mut stops = make("stops.csv");
        if let Some(f) = &mut stops {
            let _ = writeln!(f, "{RECORD_HEAD}");
        }
        let problem = PROBLEM.lock().ok().and_then(|p| p.clone());
        say(match &problem {
            None => "auto: this session plays itself with a pad of its own".into(),
            Some(why) => format!("auto: NO PAD, {why}: the session ends at the start screens"),
        });
        let mut watch = Self {
            person: Person::default(),
            front: Front::default(),
            dir: session.dir.clone(),
            log: make("auto.log"),
            stops,
            scrub: Scrubber::from_env(Tags::Mask),
            next_state: 0.0,
            next_stop: 0.0,
            closed: false,
            frames: (0, 0.0),
        };
        if let Some(why) = problem {
            watch.line(&format!("NO PAD: {why}"));
            STOP.store(true, Relaxed);
        }
        Some(watch)
    }

    fn line(&mut self, text: &str) {
        let text = scrub::contained_text(&self.scrub, text, &mut Hits::default());
        say(format!("auto: {text}"));
        if let Some(f) = &mut self.log {
            let _ = writeln!(f, "{text}").and_then(|()| f.flush());
        }
    }

    /// Some twenty times a second. `frames`: so far.
    pub fn work(&mut self, frames: u32) {
        // The game is on its way out: nothing is asked and no window brought forward any more.
        if self.closed {
            return;
        }
        let t = seconds();
        let front = self.front.step(t);
        FRONT.store(front, Relaxed);
        if self.person.look(t, front) {
            PERSON_AT.store((t * 1000.0) as u64 + 1, Relaxed);
        }
        if t >= self.next_stop {
            self.next_stop = t + 0.5;
            if self.dir.join("stop").exists() {
                STOP.store(true, Relaxed);
            }
            // A tool that writes the import table later would take the pad away in the middle of the route.
            if REAL_STATE.load(Relaxed) != 0
                && let Err(why) = pads_are_ours()
            {
                self.line(&format!("THE PAD WAS TAKEN: {why}"));
                REAL_STATE.store(0, Relaxed);
                STOP.store(true, Relaxed);
            }
        }
        let news = NEWS.lock().map(|mut n| (std::mem::take(&mut n.lines), std::mem::take(&mut n.records), n.state.take()));
        let Ok((lines, records, state)) = news else { return };
        for l in &lines {
            self.line(l);
        }
        for r in &records {
            if let Some(f) = &mut self.stops {
                let _ = writeln!(f, "{r}").and_then(|()| f.flush());
            }
        }
        let Some(s) = state else { return };
        let ended = s.ending.is_some();
        if t >= self.next_state || !lines.is_empty() || ended {
            let fps = (frames.wrapping_sub(self.frames.0)) as f64 / (t - self.frames.1).max(0.001);
            if t >= self.next_state {
                (self.next_state, self.frames) = (t + 2.0, (frames, t));
            }
            let json = s.status.json(t, fps as f32, s.at, &crate::report::area_name(s.area), s.ending.as_ref());
            write_whole(&self.dir, &scrub::contained_text(&self.scrub, &json, &mut Hits::default()));
        }
        if ended {
            self.closed = true;
            close();
            self.line("the game was asked to close");
        }
    }
}

/// Beside and renamed: whoever reads it never sees half of it.
fn write_whole(dir: &Path, text: &str) {
    let part = dir.join("state.part");
    let _ = std::fs::write(&part, text).and_then(|()| std::fs::rename(&part, dir.join("state.json")));
}

/// The cross of the window: the game's own way out, without a question.
fn close() {
    if let Some(window) = window() {
        // SAFETY: a message to the game's own window; it is handled on the game's thread.
        let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// The constants against the real executable, mapped as a file (called by `compare::tests::real_executable`).
    pub fn against_the_game() {
        assert!(reads(TRAVEL_OFFSET, &TRAVEL_PROLOGUE) && reads(CAN_TRAVEL_OFFSET, &CAN_TRAVEL_PROLOGUE));
        let code = |at: usize, bytes: &[u8]| {
            let mut now = vec![0u8; bytes.len()];
            assert!(mem::bytes(mem::at(at), &mut now) && now == bytes, "{at:#x}: {now:02X?}");
        };
        // An instruction's address relative to the next one: does it lead where we say?
        let leads = |at: usize, len: usize, to: usize| {
            let d = mem::u32_at(mem::at(at) + len - 4).unwrap() as i32;
            assert_eq!((at + len).wrapping_add_signed(d as isize), to, "{at:#x}");
        };
        // The import names of the two slots: XINPUT1_4 by ordinal, 3 then 2.
        assert_eq!(mem::read::<16>(mem::at(0x1_44C1_1E98)).unwrap(), [3, 0, 0, 0, 0, 0, 0, 0x80, 2, 0, 0, 0, 0, 0, 0, 0x80]);
        for (jump, slot) in [(0x1_4262_653E, PAD_STATE_SLOT), (0x1_4262_6544, PAD_VIBRATION_SLOT)] {
            code(jump, &[0xFF, 0x25]);
            leads(jump, 6, slot);
            assert!(slot % 64 <= 56);
        }
        // The chain of steps: the store of CSSystemStep, then the four child fields where their makers take them.
        leads(0x1_40DE_F7C8, 7, SYSTEM_STEP);
        code(0x1_40DF_362D, &[0x48, 0x8D, 0x9F, 0x18, 0x03, 0, 0]);
        code(0x1_402B_5FD2, &[0x48, 0x8D, 0x9F, 0xC0, 0, 0, 0]);
        code(0x1_402A_19AF, &[0x48, 0x81, 0xC3, 0xB8, 0, 0, 0]);
        code(0x1_40EB_8B65, &[0x48, 0x89, 0x7B, 0x08]);
        // TitleStep's fields: the step number, the cleared mark of a new game, the stack of windows.
        code(0x1_40B0_F54E, &[0x89, 0x51, 0x4C, 0x8B, 0x41, 0x48]);
        code(0x1_40B0_E1A8, &[0x66, 0xC7, 0x86, 0xE0, 0x03, 0, 0, 0, 0]);
        code(0x1_40B0_F067, &[0x48, 0x8D, 0x8B, 0xE0, 0, 0, 0]);
        // A stack's count, the cursor, the busy byte of "press any button", the wait of a list window.
        code(0x1_4073_5240, &[0x48, 0x8B, 0x41, 0x48]);
        code(0x1_4073_B120, &[0x8B, 0x81, 0xD4, 0, 0, 0, 0xC3]);
        code(0x1_409A_C3CA, &[0x80, 0xBF, 0x40, 0x0A, 0, 0, 0]);
        code(0x1_4078_F387, &[0xF3, 0x0F, 0x10, 0x81, 0x78, 0x12, 0, 0]);
        code(0x1_4078_F398, &[0x48, 0x81, 0xC1, 0x38, 0x0A, 0, 0]);
        // The entries' field and size, and the action behind the first entry of the title menu.
        code(0x1_4079_0F14, &[0x48, 0x8B, 0x91, 0x98, 0x12, 0, 0, 0x48, 0x2B, 0x91, 0x90, 0x12, 0, 0]);
        code(0x1_4079_0F42, &[0x49, 0x69, 0xC0, 0x10, 0x02, 0, 0]);
        leads(0x1_409A_D473, 7, IMAGE + CONTINUE_VTABLE_OFFSET);
        // WM_CLOSE (0x10) sets the quit request: `mov byte [0x144592945], 1`.
        code(0x1_40E9_46CA, &[0x83, 0xFA, 0x10]);
        code(0x1_40E9_46DB, &[0xC6, 0x05]);
        leads(0x1_40E9_46DB, 6, 0x1_4459_2945 - 1);
        let ordinary = |o: usize| mem::ptr(mem::at(IMAGE) + o).is_some_and(|f| f != 0);
        for t in [SYSTEM_VTABLE_OFFSET, TITLE_FLOW_VTABLE_OFFSET, MOVE_MAP_LIST_VTABLE_OFFSET, GAME_ROOT_VTABLE_OFFSET, TITLE_STEP_VTABLE_OFFSET] {
            assert!(ordinary(t));
        }
    }

    /// Another test may start from nothing.
    pub fn forget() {
        STOP.store(false, Relaxed);
        PERSON_AT.store(0, Relaxed);
        *NEWS.lock().unwrap() = News { lines: Vec::new(), records: Vec::new(), state: None };
    }

    fn object_of(len: usize) -> usize {
        Vec::leak(vec![0u64; len.div_ceil(8)]).as_ptr() as usize
    }

    fn put<const N: usize>(at: usize, bytes: [u8; N]) {
        // SAFETY: a test object of ours, large enough.
        unsafe { (at as *mut [u8; N]).write_unaligned(bytes) };
    }

    fn put_ptr(at: usize, v: usize) {
        put(at, (v as u64).to_le_bytes());
    }

    /// The start screens laid out as the notes say: each level by its class table, the deepest window, the entries.
    #[test]
    fn the_title_is_read_from_its_objects() {
        mem::fake_image();
        let made = |class: usize, len: usize| {
            let o = object_of(len);
            put_ptr(o, table(class));
            o
        };
        let (system, flow, list, root, step) = (
            made(SYSTEM_VTABLE_OFFSET, 0x400),
            made(TITLE_FLOW_VTABLE_OFFSET, 0xE0),
            made(MOVE_MAP_LIST_VTABLE_OFFSET, 0xD8),
            made(GAME_ROOT_VTABLE_OFFSET, 0x158),
            made(TITLE_STEP_VTABLE_OFFSET, 0x3E8),
        );
        assert_eq!(screen().0, Screen::None);
        for (at, to) in [(mem::at(SYSTEM_STEP), system), (system + 0x320, flow), (flow + 0xC8, list), (list + 0xC0, root), (root + 0x120, step)] {
            assert_eq!(screen().0, Screen::None);
            put_ptr(at, to);
        }
        put(step + 0x48, 10u32.to_le_bytes());
        assert_eq!(screen().0, Screen::None, "no window yet");
        let push = |stack: usize, window: usize| {
            let n = mem::read::<8>(stack + 0x48).map(u64::from_le_bytes).unwrap() as usize;
            put_ptr(stack + n * 8, window);
            put_ptr(stack + 0x48, n + 1);
        };
        let top = made(TITLE_TOP_VTABLE_OFFSET, 0xD78);
        push(step + 0xE0, made(0x1000, 0x100));
        push(step + 0xE0, top);
        assert_eq!(screen(), (Screen::Press { ready: true }, top));
        put(top + 0xA40, [1]);
        assert_eq!(screen().0, Screen::Press { ready: false });

        // A message over it, with one button and a text.
        let notice = made(MESSAGE_BOX_VTABLE_OFFSET, 0x2700);
        let list_of = |window: usize, n: usize| {
            let e = object_of(n * ENTRY);
            put_ptr(window + 0x1290, e);
            put_ptr(window + 0x1298, e + n * ENTRY);
            e
        };
        list_of(notice, 1);
        put(notice + 0x1278, 0.5f32.to_le_bytes());
        put_ptr(notice + 0x1BB8, 2);
        let text: Vec<u16> = "Offline\nnow\0".encode_utf16().collect();
        put_ptr(notice + 0x1B40, text.as_ptr() as usize);
        for (i, c) in "ok".encode_utf16().enumerate() {
            put(notice + 0x1B78 + 0x10 + i * 2, c.to_le_bytes());
        }
        put_ptr(notice + 0x1B78 + 0x28, 7);
        push(top + 0x50, notice);
        assert_eq!(screen(), (Screen::Notice { buttons: 1, ready: false }, notice));
        put(notice + 0x2300, 0.5f32.to_le_bytes());
        assert_eq!(screen().0, Screen::Notice { buttons: 1, ready: true });
        assert_eq!(message(notice), "Offline now / ok");
        put_ptr(top + 0x50 + 0x48, 0);

        // The menu: "Continue" only with the game's own action behind the first entry.
        let menu = made(COMMANDS_VTABLE_OFFSET, 0x2700);
        let first = list_of(menu, 6);
        push(top + 0x50, menu);
        let is = |is_continue: bool, cursor: i32| Screen::Menu { entries: 6, is_continue, cursor, ready: true };
        assert_eq!(screen(), (is(false, 0), menu));
        let action = first + 0x80;
        put_ptr(first + 0xB8, action);
        put_ptr(action, table(CONTINUE_VTABLE_OFFSET + 0x38));
        assert_eq!(screen().0, is(false, 0), "Load Game");
        put_ptr(action, table(CONTINUE_VTABLE_OFFSET));
        put(menu + 0xA38 + 0xD4, 2i32.to_le_bytes());
        assert_eq!(screen().0, is(true, 2));
        // The live layout: an empty entry first. The cursor is counted from Continue.
        put_ptr(first + ENTRY + 0xB8, action);
        put_ptr(first + 0xB8, first + 0x40);
        put_ptr(first + 0x40, table(0x2AF_2D10));
        assert_eq!(screen().0, is(true, 1));
        put(menu + 0xA38 + 0xD4, 0i32.to_le_bytes());
        assert_eq!(screen().0, is(true, -1));
        put(menu + 0xA38 + 0xD4, 2i32.to_le_bytes());
        put_ptr(first + ENTRY + 0xB8, 0);
        put_ptr(first + 0xB8, action);
        // Its list control lies in its own stack and is not the window that reads the press.
        push(menu + 0x50, made(GRID_VTABLE_OFFSET, 0x200));
        assert_eq!(screen(), (is(true, 2), menu));
        put_ptr(menu + 0x1298, first + 7);
        assert_eq!(screen().0, Screen::None, "not a list of entries");

        // The hand-over, and the one that must never come.
        put(step + 0x48, 6u32.to_le_bytes());
        assert_eq!(screen().0, Screen::Game { new_game: false });
        put(step + 0x3E0, [1]);
        assert_eq!(screen().0, Screen::Game { new_game: true });
        put(step + 0x3E0, [0]);
        put(step + 0x48, 4u32.to_le_bytes());
        assert_eq!(screen().0, Screen::Game { new_game: true });
        put_ptr(mem::at(SYSTEM_STEP), 0);
    }

    #[test]
    fn the_game_gets_our_pad_and_a_person_gets_theirs() {
        unsafe extern "system" fn windows_state(index: u32, state: *mut [u8; 16]) -> u32 {
            if index == 2 {
                // SAFETY: the test's own buffer.
                unsafe { (*state)[4] = 0x55 };
                return 0;
            }
            NOT_CONNECTED
        }
        let export = windows_state as *const () as usize;
        let slot = object_of(32) + 4;
        put_ptr(slot, export + 1);
        assert!(lead_from(slot, export, pad_state as *const () as usize, &REAL_STATE).unwrap_err().contains("another tool"));
        assert_eq!((mem::ptr(slot), REAL_STATE.load(Relaxed)), (Some(export + 1), 0));
        put_ptr(slot, export);
        lead_from(slot, export, pad_state as *const () as usize, &REAL_STATE).unwrap();
        assert_eq!((mem::ptr(slot), REAL_STATE.load(Relaxed)), (Some(pad_state as *const () as usize), export));
        lead_from(slot, export, pad_state as *const () as usize, &REAL_STATE).unwrap();
        assert_eq!(REAL_STATE.load(Relaxed), export, "never our own function as Windows'");

        hold(Pad { buttons: crate::auto::A, left: [0.0, 1.0], right: [-0.5, 0.0] });
        let ask = |index: u32| {
            let mut s = [0xEEu8; 16];
            // SAFETY: our own function and buffer.
            (unsafe { pad_state(index, &mut s) }, s)
        };
        let (first, second) = (ask(0), ask(0));
        assert_eq!((first.0, &first.1[4..12]), (0, &[0x00, 0x10, 0, 0, 0, 0, 0xFF, 0x7F][..]));
        assert_eq!(i16::from_le_bytes([first.1[12], first.1[13]]), -16383);
        assert_ne!(first.1[..4], second.1[..4], "a new packet each time");
        assert_eq!((ask(1).0, unsafe { pad_state(0, std::ptr::null_mut()) }), (NOT_CONNECTED, BAD_ARGUMENTS));
        // A person's pad is found, goes through only while the pilot has its hands off, and counts as input.
        let mut p = Person::default();
        let found = (0..4).filter(|i| p.pads(*i as f64 * 3.0)).count();
        assert!(found > 0 && REAL_PAD.load(Relaxed) == 3);
        assert_eq!(ask(0).1[4], 0);
        THROUGH.store(true, Relaxed);
        assert_eq!(ask(0).1[4], 0x55);
        THROUGH.store(false, Relaxed);
        REAL_PAD.store(0, Relaxed);
        REAL_STATE.store(0, Relaxed);
        hold(Pad::default());
        let mut worn = [0u8; 16];
        worn[8..10].copy_from_slice(&9000i16.to_le_bytes());
        assert!(!pad_used(&worn));
        worn[8..10].copy_from_slice(&(-20_000i16).to_le_bytes());
        assert!(pad_used(&worn));
    }

    #[test]
    fn a_persons_keys_and_mouse_count_only_in_the_game() {
        let mut p = Person::default();
        assert!(!p.keys(false, |k| k == 0x57));
        // Held since before the game came to the front: not for the game.
        assert!(!p.keys(true, |k| k == 0x57));
        assert!(!p.keys(true, |_| false));
        assert!(p.keys(true, |k| k == 0x57) && p.keys(true, |k| k == 0x57));
        assert!(!p.keys(true, |_| false) && !p.keys(true, |k| k == 0xC3), "a pad's stand-in key");
        // One jump of the cursor is the game's, a hand moves it for longer.
        assert!(!p.mouse(true, (0, 0)) && !p.mouse(true, (960, 540)) && !p.mouse(true, (960, 540)));
        let seen: Vec<bool> = (0..6).map(|i| p.mouse(true, (960 + 10 * i, 540))).collect();
        assert_eq!(seen.last(), Some(&true));
        assert!((0..20).all(|i| !Person::default().mouse(false, (i * 50, 0))));
    }

    #[test]
    fn the_window_is_brought_forward_without_taking_it_from_somebody() {
        let mut f = Front::default();
        assert!(f.wants(0.0, false, 0) && !f.wants(1.0, false, 0) && f.wants(3.0, false, 0));
        assert!(!f.wants(6.0, true, 0));
        // It has been in front: only when nobody uses the PC.
        assert!(!f.wants(10.0, false, 500) && f.wants(11.0, false, 30_000) && !f.wants(12.0, false, 30_000));
        let mut never = Front::default();
        assert_eq!((0..100).filter(|i| never.wants(*i as f64 * 3.0, false, 0)).count(), 10);
    }

    #[test]
    fn a_normal_start_has_no_autopilot() {
        // No session in this process: the import table is not even looked at.
        assert!(automatic().is_none());
        prepare();
        assert!(PROBLEM.lock().unwrap().is_none());
        let session = Session { dir: std::env::temp_dir(), wishes: crate::profile::Wishes::default() };
        assert!(Auto::new(&session).is_none() && Watch::new(&session).is_none());
    }
}
