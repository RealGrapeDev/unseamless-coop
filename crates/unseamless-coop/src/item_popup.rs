//! Fork (2026-12-07, docs/plans/2026-12-07c/06-one-reward-popup-at-a-time.md, PORT item 131): the item dialog and the
//! popup menu, read only. Build 23 live: a guest's boss-item pop-up stayed on screen after a boss kill until a map
//! travel; the plan held a second award while an item dialog was current (live switch `award_one_at_a_time`).
//!
//! Research before code (static analysis of 2.7.2.0, read-only; PORT item 131) stopped that hold:
//! - the give `0x1405618B0` stores a dialog handle at MapItemMan+0x90 only at its very end, and only when an entry of
//!   the give had a quantity left that neither the inventory nor the storage took (its count of such entries is the
//!   only thing that opens the dialog `0x140811270`; the leftover is dropped at the player by `0x14055BF70`). A normal
//!   award or pickup opens no dialog there: its items go to MapItemMan's list +0xA0 (count +0x148, at most 10), which
//!   MapItemMan's frame `0x140564B00` hands to the HUD's item log every frame while no such dialog is current. So
//!   "the handle is current" does not mean "a reward pop-up is up", and the hold rule has no signal (the spec's stop
//!   rule for R0). `award_one_at_a_time` is reserved; nothing is held, nothing is written to disk;
//! - the popup menu (`[CSMenuMan 0x143D72840]+0x80`): `0x1407F1E80` moves the current top menu job (+0xB0) onto an
//!   inline list at +0xD0 (at most 8 references, count at +0x118), bumps the job id (+0x168) and makes the new job
//!   current in the same call; it asks the replaced job nothing. The popup menu's own update `0x1407EFB80` calls the
//!   sweep `0x1407F0E20` every frame, which releases every listed reference (`0x140793880` over the whole range: no
//!   predicate, no close request). So a replaced job is never left listed for more than a frame by the game itself;
//! - the game's "still current" test `0x14080EAF0`: the handle's pointer is non-null and equals popup+0xB0, and its id
//!   (when non-zero) equals popup+0x168. [`still_current`] is the same test on values read here;
//! - the item-get queue (review of the build, finishing R1's lead): the object at `[0x143D73440]` (the HUD item log's
//!   owner) keeps a singly linked list at +8 (free nodes at +0x10). The item log push `0x14077AEB0` puts an award's
//!   entry on that list (`0x14077B04F`) when its checks pass (which items: not charted), besides or instead of the HUD
//!   log. Its frame `0x14077B270` (called every frame from `0x14076FBC2`) sets `[CSMenuMan]+0x19C` to 1 while the list
//!   is not empty (`0x14077B334`),
//!   hands out one entry at a time only when bit 9 of the main player's `[[[chr+0x58]+0xC8]+0x1C]` is clear
//!   (`0x14077B412`..`0x14077B448`) and a further check (`0x140A673D0`, id 0x1130) passes, and puts +0x19C back to 0
//!   once the list is empty (`0x14077B5DD`; the manager's teardown `0x14077AD70` clears it too). What the handed-out
//!   entry opens is not charted. So the queue and +0x19C are the game's own "one item pop-up at a time" state, and the
//!   probes below log them with the hold bit: a queue that stays full while a pop-up sticks, or a hold bit left set,
//!   names the cause in the next run. (It did: `0x140A673D0` is the action-button manager's query for row 4400, refused
//!   while the going-home lock is on; leave_lock.rs, PORT item 187.)
//!
//! What ships (live switch `item_dialog_watch`, log only):
//! - P1, every item-lot award on a session game (flag_sync's award hook): the lot, its mode arguments, the caller's rva,
//!   and before and after the call the item dialog, the popup menu's top job, the replaced list, the item list and the
//!   item-get queue;
//! - P2, for 60 s after any award: each open, close and replace of the item dialog and of the popup menu's top job, and
//!   each fill and emptying of the item-get queue, with the menu gate (`[CSMenuMan]+0x1C`), the replaced list, the queue
//!   with +0x19C and the hold bit, the pad buttons held since the last line and how far the player moved in the last
//!   second; a close or an emptying after a press names the press. The pad comes from input.rs's read-only XInput
//!   capture: the first award window asks for it (on any game in a session, as boss_clear does on a guest; without the
//!   overlay it never blanks the pad), so the presses before the capture is up read as unknown;
//! - P3, a replaced reference still listed after 10 s (the game sweeps the list every frame, so this stays silent
//!   unless that sweep stopped);
//! - [`read_with_player`] for boss_clear's guest samples (P4).
//!
//! Every read is null-safe and each object (MapItemMan, CSMenuMan, the popup menu, the item-get queue's owner) is
//! checked readable once per pointer value (door_watch's region cache); the hold bit is read through the live main
//! player's own sub-objects (as boss_clear's host samples read a copy's ChrCtrl); nothing is ever written.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState};

use crate::patch::field;

/// CSMenuMan's static pointer (its +0x80 is the popup menu, +0x1C the menu gate).
const POPUP_MENU_MAN_OFFSET: usize = 0x1_43d7_2840 - 0x1_4000_0000;
/// MapItemMan's static pointer (its +0x90 is the item dialog's handle {pointer, id}, +0x148 the item list's count).
const POPUP_MAP_ITEM_MAN_OFFSET: usize = 0x1_43d6_eae0 - 0x1_4000_0000;
/// The give's last step: `call 0x140811270` (the item dialog) then `movups xmm0,[rax]; movups [r13+0x90],xmm0` (its
/// handle into MapItemMan+0x90).
const POPUP_GIVE_STORE_OFFSET: usize = 0x1_4056_1de3 - 0x1_4000_0000;
const POPUP_GIVE_STORE_PROLOGUE: [u8; 16] = [0xE8, 0x88, 0xF4, 0x2A, 0x00, 0x0F, 0x10, 0x00, 0x41, 0x0F, 0x11, 0x85, 0x90, 0x00, 0x00, 0x00];
/// The give's leftover test, the only way to the dialog: `mov eax,[rsp+44h]` (the entry's count), `sub eax,esi` (what
/// went to storage), `cmp eax,r14d` (what went to the inventory), `je` past the dialog count `inc dword [rsp+60h]`.
const POPUP_GIVE_LEFTOVER_OFFSET: usize = 0x1_4056_1cf6 - 0x1_4000_0000;
const POPUP_GIVE_LEFTOVER_PROLOGUE: [u8; 19] =
    [0x8B, 0x44, 0x24, 0x44, 0x2B, 0xC6, 0x41, 0x3B, 0xC6, 0x0F, 0x84, 0x80, 0x00, 0x00, 0x00, 0xFF, 0x44, 0x24, 0x60];
/// The game's "still current" test (`0x14080EAF0`): handle pointer, CSMenuMan's static, +0x80, +0xB0, the id at +0x168.
const POPUP_STILL_CURRENT_OFFSET: usize = 0x1_4080_eaf0 - 0x1_4000_0000;
const POPUP_STILL_CURRENT_PROLOGUE: [u8; 67] = [
    0x48, 0x8B, 0x11, 0x48, 0x85, 0xD2, 0x74, 0x3E, 0x48, 0x8B, 0x05, 0x41, 0x3D, 0x56, 0x03, 0x48, 0x8B, 0x49, 0x08, 0x48, 0x85,
    0xC0, 0x74, 0x2E, 0x48, 0x8B, 0x80, 0x80, 0x00, 0x00, 0x00, 0x48, 0x85, 0xC0, 0x74, 0x22, 0x4C, 0x8B, 0x80, 0xB0, 0x00, 0x00,
    0x00, 0x4D, 0x85, 0xC0, 0x74, 0x16, 0x4C, 0x3B, 0xC2, 0x75, 0x11, 0x48, 0x85, 0xC9, 0x74, 0x09, 0x48, 0x3B, 0x88, 0x68, 0x01,
    0x00, 0x00, 0x75, 0x03,
];
/// The replace `0x1407F1E80`: takes the current job (`add rcx,0B0h`), pushes it on the list (`lea rcx,[rdi+0D0h]`),
/// bumps the id (`inc qword [rdi+168h]`) and makes the new job current (`lea rcx,[rdi+0B0h]; call 0x1407AA790`).
const POPUP_REPLACE_TAKE_OFFSET: usize = 0x1_407f_1edb - 0x1_4000_0000;
const POPUP_REPLACE_TAKE_PROLOGUE: [u8; 7] = [0x48, 0x81, 0xC1, 0xB0, 0x00, 0x00, 0x00];
const POPUP_REPLACE_LIST_OFFSET: usize = 0x1_407f_1ef0 - 0x1_4000_0000;
const POPUP_REPLACE_LIST_PROLOGUE: [u8; 7] = [0x48, 0x8D, 0x8F, 0xD0, 0x00, 0x00, 0x00];
const POPUP_REPLACE_ID_OFFSET: usize = 0x1_407f_1f53 - 0x1_4000_0000;
const POPUP_REPLACE_ID_PROLOGUE: [u8; 7] = [0x48, 0xFF, 0x87, 0x68, 0x01, 0x00, 0x00];
const POPUP_REPLACE_SET_OFFSET: usize = 0x1_407f_2122 - 0x1_4000_0000;
const POPUP_REPLACE_SET_PROLOGUE: [u8; 12] = [0x48, 0x8D, 0x8F, 0xB0, 0x00, 0x00, 0x00, 0xE8, 0x62, 0x86, 0xFB, 0xFF];
/// The list's push `0x1407AB730`: its count at list+0x48, at most 8.
const POPUP_LIST_PUSH_OFFSET: usize = 0x1_407a_b74a - 0x1_4000_0000;
const POPUP_LIST_PUSH_PROLOGUE: [u8; 11] = [0x48, 0x8B, 0x41, 0x48, 0x48, 0xFF, 0xC0, 0x48, 0x83, 0xF8, 0x08];
/// The sweep `0x1407F0E20`: the list at popup+0xD0 (`lea rbx,[rcx+0D0h]`), aligned to 8, its count at +0x48.
const POPUP_SWEEP_OFFSET: usize = 0x1_407f_0e41 - 0x1_4000_0000;
const POPUP_SWEEP_PROLOGUE: [u8; 21] =
    [0x48, 0x8D, 0x99, 0xD0, 0x00, 0x00, 0x00, 0x4C, 0x8B, 0xFB, 0x49, 0xF7, 0xDF, 0x41, 0x83, 0xE7, 0x07, 0x48, 0x8B, 0x43, 0x48];
/// The popup menu's update `0x1407EFB80` calls the sweep every frame (`call 0x1407F0E20`).
const POPUP_SWEEP_CALL_OFFSET: usize = 0x1_407e_fd29 - 0x1_4000_0000;
const POPUP_SWEEP_CALL_PROLOGUE: [u8; 5] = [0xE8, 0xF2, 0x10, 0x00, 0x00];
/// MapItemMan's frame `0x140564B00`: `movups xmm0,[rcx+90h]` (the handle), then the still-current test.
const POPUP_ITEM_FRAME_OFFSET: usize = 0x1_4056_4b22 - 0x1_4000_0000;
const POPUP_ITEM_FRAME_PROLOGUE: [u8; 22] =
    [0x0F, 0x10, 0x81, 0x90, 0x00, 0x00, 0x00, 0x0F, 0x29, 0x40, 0xC8, 0x48, 0x8D, 0x48, 0xC8, 0xE8, 0xBA, 0x9F, 0x2A, 0x00, 0x84, 0xC0];
/// The give's cap of the item list: `cmp qword [r13+148h],0Ah`.
const POPUP_ITEM_COUNT_OFFSET: usize = 0x1_4056_1a14 - 0x1_4000_0000;
const POPUP_ITEM_COUNT_PROLOGUE: [u8; 8] = [0x49, 0x83, 0xBD, 0x48, 0x01, 0x00, 0x00, 0x0A];
/// The item-get queue's owner (static pointer; its +8 is the queue's head).
const POPUP_ITEM_GET_MAN_OFFSET: usize = 0x1_43d7_3440 - 0x1_4000_0000;
/// The caller of the queue's frame: `mov rcx,[0x143D73440]; movaps xmm1,xmm6; call 0x14077B270`.
const POPUP_GET_FRAME_CALL_OFFSET: usize = 0x1_4076_fbb8 - 0x1_4000_0000;
const POPUP_GET_FRAME_CALL_PROLOGUE: [u8; 15] = [0x48, 0x8B, 0x0D, 0x81, 0x38, 0x60, 0x03, 0x0F, 0x28, 0xCE, 0xE8, 0xA9, 0xB6, 0x00, 0x00];
/// The frame's busy flag: `mov esi,[rax+19Ch]` (CSMenuMan), `xor dil,dil; test esi,esi; jne`, `cmp qword [rbx+8],0; je`
/// (the queue's head), `mov dword [rax+19Ch],1`.
const POPUP_GET_BUSY_OFFSET: usize = 0x1_4077_b320 - 0x1_4000_0000;
const POPUP_GET_BUSY_PROLOGUE: [u8; 30] = [
    0x8B, 0xB0, 0x9C, 0x01, 0x00, 0x00, 0x40, 0x32, 0xFF, 0x85, 0xF6, 0x75, 0x11, 0x48, 0x83, 0x7B, 0x08, 0x00, 0x74, 0x0D, 0xC7,
    0x80, 0x9C, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
];
/// The frame's hold: WorldChrMan's main player (+0x1E508), its +0x58, that one's +0xC8, then `mov eax,[rcx+1Ch]; shr
/// eax,9; and al,dil` (bit 9 set: nothing is handed out this frame).
const POPUP_GET_HOLD_OFFSET: usize = 0x1_4077_b412 - 0x1_4000_0000;
const POPUP_GET_HOLD_PROLOGUE: [u8; 54] = [
    0x48, 0x8B, 0x05, 0xFF, 0x1B, 0x5F, 0x03, 0x48, 0x85, 0xC0, 0x74, 0x30, 0x48, 0x8B, 0x88, 0x08, 0xE5, 0x01, 0x00, 0x48, 0x85,
    0xC9, 0x74, 0x24, 0x48, 0x8B, 0x41, 0x58, 0x48, 0x85, 0xC0, 0x74, 0x1B, 0x48, 0x8B, 0x88, 0xC8, 0x00, 0x00, 0x00, 0x48, 0x85,
    0xC9, 0x74, 0x0F, 0x8B, 0x41, 0x1C, 0xC1, 0xE8, 0x09, 0x40, 0x22, 0xC7,
];
/// The frame's end: `test esi,esi; je`, `cmp qword [rbx+8],0; jne` (the queue still full), then (at the clear)
/// `mov dword [rax+19Ch],0`.
const POPUP_GET_EMPTY_OFFSET: usize = 0x1_4077_b598 - 0x1_4000_0000;
const POPUP_GET_EMPTY_PROLOGUE: [u8; 11] = [0x85, 0xF6, 0x74, 0x4B, 0x48, 0x83, 0x7B, 0x08, 0x00, 0x75, 0x44];
const POPUP_GET_CLEAR_OFFSET: usize = 0x1_4077_b5dd - 0x1_4000_0000;
const POPUP_GET_CLEAR_PROLOGUE: [u8; 10] = [0xC7, 0x80, 0x9C, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
/// The item log push's queue insert: `mov [rcx],rax; mov [rbx+8],rcx` (the new entry becomes the head).
const POPUP_GET_PUSH_OFFSET: usize = 0x1_4077_b04f - 0x1_4000_0000;
const POPUP_GET_PUSH_PROLOGUE: [u8; 7] = [0x48, 0x89, 0x01, 0x48, 0x89, 0x4B, 0x08];

/// Field offsets the landmarks above name.
const MAP_ITEM_HANDLE: usize = 0x90;
const MAP_ITEM_HANDLE_ID: usize = 0x98;
const MAP_ITEM_COUNT: usize = 0x148;
const MENU_GATE: usize = 0x1C;
const MENU_POPUP: usize = 0x80;
const POPUP_TOP: usize = 0xB0;
const POPUP_REPLACED_COUNT: usize = 0xD0 + 0x48;
const POPUP_TOP_ID: usize = 0x168;
/// `[CSMenuMan]+0x19C`: the item-get queue's busy flag.
const MENU_GET_BUSY: usize = 0x19C;
/// The item-get queue owner's +8: the queue's head (null: empty).
const GET_HEAD: usize = 0x8;
/// The hold bit: `[[[chr+0x58]+0xC8]+0x1C]` bit 9 of the main player.
const CHR_CTRL: usize = 0x58;
const CTRL_GET_HOLD: usize = 0xC8;
const GET_HOLD_WORD: usize = 0x1C;
const GET_HOLD_BIT: u32 = 1 << 9;

/// P2 runs this long after an award.
const WATCH_FOR: Duration = Duration::from_secs(60);
/// P3: a replaced reference listed this long.
const STRANDED_AFTER: Duration = Duration::from_secs(10);
/// How far back "moved in the last second" looks.
const MOVE_WINDOW: Duration = Duration::from_secs(1);

const AWARD_LINES_MAX: u32 = 200;
static AWARD_LINES: AtomicU32 = AtomicU32::new(0);
const DIALOG_LINES_MAX: u32 = 300;
static DIALOG_LINES: AtomicU32 = AtomicU32::new(0);
const STRANDED_LINES_MAX: u32 = 20;
static STRANDED_LINES: AtomicU32 = AtomicU32::new(0);

static BASE: AtomicUsize = AtomicUsize::new(0);
/// Every landmark read as charted at install.
static ARMED: AtomicBool = AtomicBool::new(false);
/// The last pointer of each object found readable (MapItemMan, CSMenuMan, the popup menu, the item-get queue's owner):
/// asked once per value.
static CHECKED: [AtomicUsize; 4] = [AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0)];
const SLOT_MAP_ITEM: usize = 0;
const SLOT_MENU: usize = 1;
const SLOT_POPUP: usize = 2;
const SLOT_GET: usize = 3;

/// One read of the item dialog and the popup menu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct View {
    /// MapItemMan+0x90 / +0x98: the item dialog's handle (pointer, id).
    handle: usize,
    handle_id: u64,
    /// MapItemMan+0x148: items waiting for the HUD's item log.
    items: u64,
    /// The popup menu exists.
    popup: bool,
    /// popup+0xB0 / +0x168: the current top menu job and its id.
    top: usize,
    top_id: u64,
    /// popup+0x118: references of replaced jobs not yet released.
    replaced: u64,
    /// `[CSMenuMan]+0x1C`.
    gate: u32,
    /// The item-get queue's owner was readable.
    get_read: bool,
    /// The item-get queue holds an entry (its head is set).
    get_queued: bool,
    /// `[CSMenuMan]+0x19C`, the queue's busy flag.
    get_busy: u32,
    /// The main player's hold bit (None: not read: no active player, or a read for an award line).
    get_hold: Option<bool>,
}

impl View {
    /// The item dialog is current (the game's own test).
    pub(crate) fn current(&self) -> bool {
        still_current(self.handle, self.handle_id, self.top, self.top_id)
    }

    /// The popup menu has a current top job (any dialog the popup menu shows).
    pub(crate) fn job_up(&self) -> bool {
        self.top != 0
    }

    pub(crate) fn replaced(&self) -> u64 {
        self.replaced
    }

    pub(crate) fn items(&self) -> u64 {
        self.items
    }

    pub(crate) fn top_id(&self) -> u64 {
        self.top_id
    }

    /// The item-get queue is in use: an entry waits, or the game's busy flag is still set.
    pub(crate) fn get_up(&self) -> bool {
        self.get_queued || self.get_busy != 0
    }
}

/// The item-get queue's part of a line (pure).
fn get_text(v: &View) -> String {
    if !v.get_read {
        return "item-get queue unread".to_string();
    }
    format!(
        "item-get queue {} (menu+0x19C {}, hold bit {})",
        if v.get_queued { "waiting" } else { "empty" },
        v.get_busy,
        v.get_hold.map_or("?", |b| if b { "1" } else { "0" })
    )
}

/// The game's "still current" test `0x14080EAF0` on read values (pure): a handle is current when its pointer is set and
/// is the popup menu's current top job, and its id (when non-zero) is that job's id.
fn still_current(handle: usize, handle_id: u64, top: usize, top_id: u64) -> bool {
    handle != 0 && top != 0 && top == handle && (handle_id == 0 || handle_id == top_id)
}

/// Whether `ptr` (one of the three objects) is readable: asked once per pointer value.
fn checked(slot: usize, ptr: usize, len: usize) -> bool {
    if ptr < 0x10000 {
        return false;
    }
    if CHECKED[slot].load(Ordering::Relaxed) == ptr {
        return true;
    }
    let ok = crate::door_watch::readable(ptr, len);
    if ok {
        CHECKED[slot].store(ptr, Ordering::Relaxed);
    }
    ok
}

/// The item dialog and the popup menu now (None: not armed, or MapItemMan not readable). Game thread.
pub(crate) fn read() -> Option<View> {
    if !ARMED.load(Ordering::Relaxed) {
        return None;
    }
    let base = BASE.load(Ordering::Relaxed);
    let man = field::<usize>(base + POPUP_MAP_ITEM_MAN_OFFSET, 0);
    if !checked(SLOT_MAP_ITEM, man, MAP_ITEM_COUNT + 8) {
        return None;
    }
    let mut v = View {
        handle: field::<usize>(man, MAP_ITEM_HANDLE),
        handle_id: field::<u64>(man, MAP_ITEM_HANDLE_ID),
        items: field::<u64>(man, MAP_ITEM_COUNT),
        ..View::default()
    };
    let get = field::<usize>(base + POPUP_ITEM_GET_MAN_OFFSET, 0);
    if checked(SLOT_GET, get, GET_HEAD + 8) {
        v.get_read = true;
        v.get_queued = field::<usize>(get, GET_HEAD) != 0;
    }
    let menu = field::<usize>(base + POPUP_MENU_MAN_OFFSET, 0);
    if !checked(SLOT_MENU, menu, MENU_GET_BUSY + 4) {
        // No menu manager: the game's own test says "not current".
        return Some(v);
    }
    v.gate = field::<u32>(menu, MENU_GATE);
    v.get_busy = field::<u32>(menu, MENU_GET_BUSY);
    let popup = field::<usize>(menu, MENU_POPUP);
    if checked(SLOT_POPUP, popup, POPUP_TOP_ID + 8) {
        v.popup = true;
        v.top = field::<usize>(popup, POPUP_TOP);
        v.top_id = field::<u64>(popup, POPUP_TOP_ID);
        v.replaced = field::<u64>(popup, POPUP_REPLACED_COUNT);
    }
    Some(v)
}

/// The main player's hold bit for the item-get queue (None: no active main player). Its ChrCtrl (+0x58) and that one's
/// +0xC8 are the live player's own sub-objects, null-checked as the game's frame does.
fn get_hold() -> Option<bool> {
    let chr = crate::sdk::with_active_main_player(|p| std::ptr::from_mut(p) as usize)?;
    let ctrl = field::<usize>(chr, CHR_CTRL);
    let hold = field::<usize>(ctrl, CTRL_GET_HOLD);
    (hold >= 0x10000).then(|| field::<u32>(hold, GET_HOLD_WORD) & GET_HOLD_BIT != 0)
}

/// [`read`] with the main player's hold bit (the frame's watch and boss_clear's samples; not inside the award hook).
pub(crate) fn read_with_player() -> Option<View> {
    let mut v = read()?;
    v.get_hold = get_hold();
    Some(v)
}

fn in_session() -> bool {
    matches!(
        crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state),
        Some(LobbyState::Host | LobbyState::Client)
    )
}

fn watch_on() -> bool {
    ARMED.load(Ordering::Relaxed) && crate::solo_rules::live_item_dialog_watch()
}

fn yn(b: bool) -> &'static str {
    if b { "y" } else { "n" }
}

/// The "before" part of an award line (pure).
fn before_text(v: Option<&View>) -> String {
    match v {
        Some(v) => format!(
            "dialog current {} (+0xB0 {}, id {}), replaced list {}, item list {}, {}",
            yn(v.current()),
            if v.job_up() { "set" } else { "none" },
            v.top_id,
            v.replaced,
            v.items,
            get_text(v)
        ),
        None => "dialog ? (not readable)".to_string(),
    }
}

/// The "after" part of an award line (pure): with whether the call opened an item dialog (a new handle).
fn after_text(before: Option<&View>, after: Option<&View>) -> String {
    match after {
        Some(a) => {
            let opened = a.handle != 0 && before.is_none_or(|b| (b.handle, b.handle_id) != (a.handle, a.handle_id));
            format!(
                "current {}, replaced list {}, item list {}, {}{}",
                yn(a.current()),
                a.replaced,
                a.items,
                get_text(a),
                if opened { format!("; the call opened an item dialog (id {})", a.handle_id) } else { "; no item dialog opened".to_string() }
            )
        }
        None => "dialog ? (not readable)".to_string(),
    }
}

/// An award's probe (P1): the state before the call.
pub(crate) struct AwardProbe {
    before: Option<View>,
}

/// Before an item-lot award (flag_sync's hook, game thread): Some on a session game with the watch on.
pub(crate) fn award_start() -> Option<AwardProbe> {
    if !watch_on() || !in_session() {
        return None;
    }
    Some(AwardProbe { before: read() })
}

impl AwardProbe {
    /// After the award's call: the P1 line, and P2's window starts. `ret`: the award call's return address (absolute,
    /// read at the hook's entry), `rsp` the entry stack pointer (spec 2026-12-08/14 decision 4: [`caller_label`]).
    pub(crate) fn end(self, lot: u32, r8: u32, r9: u32, ret: usize, rsp: usize) {
        let after = read();
        if let Ok(mut w) = WATCH.try_lock() {
            w.get_or_insert_with(Watch::default).window_from = Some(Instant::now());
        }
        if crate::door_watch::take_line(&AWARD_LINES, AWARD_LINES_MAX, "items: award lines") {
            let caller = caller_label(ret, rsp);
            log::info!(
                "items: award lot {lot} mode {r8}/{r9} caller {caller} - before: {}; after: {}",
                before_text(self.before.as_ref()),
                after_text(self.before.as_ref(), after.as_ref())
            );
        }
    }
}

/// docs/plans/2026-12-08/14-smaller-logs-and-missing-probes.md decision 4: build 24 printed the guest's award caller
/// as `rva 0x9953a2ab1`, an offset past the exe (the return address lies in no module: a hook's trampoline calls the
/// award). The caller is now `eldenring+{rva}` inside the exe, `{module}+{offset}` inside another module (one OS
/// question, only for an address outside the exe; the award lines are capped at [`AWARD_LINES_MAX`]), else the absolute
/// address with the first exe return address found in the next [`CALLER_SCAN`] stack slots (the code that called the
/// trampoline). Review: a slot counts only if it points into the exe right after a call instruction
/// ([`follows_call`]); a data pointer or a spilled argument into the exe's data is passed over, and the line says the
/// address came from a stack scan.
fn caller_label(ret: usize, rsp: usize) -> String {
    let base = BASE.load(Ordering::Relaxed);
    let size = if base != 0 { crate::net_watch::image_size(base) } else { 0 };
    // At least 0x1000 into the image (past its headers), so the 7 bytes before it are the image's own.
    let in_exe = |v: usize| base != 0 && v >= base + 0x1000 && v - base < size;
    let next = if in_exe(ret) || rsp < 0x10000 {
        None
    } else {
        // The entry stack's slots above the return address (this thread's own stack, read while it runs); the 7 bytes
        // before a candidate are read only where the OS says they are readable (the exe's image).
        (1..=CALLER_SCAN).map(|i| field::<usize>(rsp, i * 8)).find(|v| {
            in_exe(*v) && crate::door_watch::readable(*v - 7, 7) && follows_call(field::<[u8; 7]>(*v - 7, 0))
        })
    };
    caller_text(ret, base, size, next, crate::crashdump::owning_module)
}

/// Stack slots [`caller_label`] reads for an exe return address past a trampoline.
const CALLER_SCAN: usize = 16;

/// Whether the 7 bytes before an address end in an x64 call instruction (pure; review of spec 2026-12-08/14): a return
/// address follows `call rel32` (E8), `call [rip+disp32]` (FF 15), or `call r/m64` (FF /2) through a register, `[reg]`,
/// `[reg+disp8]` or `[reg+disp32]`, with or without a SIB byte (a REX prefix before FF changes nothing here).
fn follows_call(b: [u8; 7]) -> bool {
    // `FF` then a ModRM byte with reg field 2 (call), mod `md` and r/m `rm` (`None`: any r/m).
    let call = |at: usize, md: u8, rm: Option<u8>| {
        let m = b[at + 1];
        b[at] == 0xFF && (m >> 3) & 7 == 2 && m >> 6 == md && rm.is_none_or(|r| m & 7 == r)
    };
    let rm_of = |at: usize| b[at + 1] & 7;
    b[2] == 0xE8
        || (b[1] == 0xFF && b[2] == 0x15)
        || call(5, 3, None)
        || (call(5, 0, None) && !matches!(rm_of(5), 4 | 5))
        || (call(4, 1, None) && rm_of(4) != 4)
        || call(3, 1, Some(4))
        || (call(1, 2, None) && rm_of(1) != 4)
        || call(0, 2, Some(4))
}

/// The caller's words (pure; `module` names the module that owns an address, asked only outside the exe).
fn caller_text(ret: usize, base: usize, size: usize, next_exe: Option<usize>, module: impl Fn(usize) -> Option<String>) -> String {
    if ret == 0 {
        return "unknown".to_string();
    }
    if base != 0 && ret > base && ret - base < size {
        return format!("eldenring+{:#x}", ret - base);
    }
    let after = next_exe.map_or(String::new(), |v| format!(", called from eldenring+{:#x} (stack scan: the first exe return address)", v - base));
    match module(ret) {
        Some(m) => format!("{m}{after}"),
        None => format!("{ret:#x} (no module){after}"),
    }
}

/// A change P2 reports (pure).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    ItemOpened,
    ItemClosed,
    ItemReplaced,
    JobOpened,
    JobClosed,
    JobReplaced,
    GetFilled,
    GetEmptied,
}

impl Change {
    fn text(self) -> &'static str {
        match self {
            Change::ItemOpened => "dialog opened",
            Change::ItemClosed => "dialog closed",
            Change::ItemReplaced => "dialog replaced",
            Change::JobOpened => "popup job opened",
            Change::JobClosed => "popup job closed",
            Change::JobReplaced => "popup job replaced",
            Change::GetFilled => "item-get queue filled",
            Change::GetEmptied => "item-get queue emptied",
        }
    }

    fn closes(self) -> bool {
        matches!(self, Change::ItemClosed | Change::JobClosed | Change::GetEmptied)
    }
}

/// What changed between two reads (pure): the item dialog (the game's still-current test), the popup menu's top job and
/// the item-get queue (an entry waiting or the busy flag set; unread on either side: no change).
fn changes(prev: &View, now: &View) -> Vec<Change> {
    let mut out = Vec::new();
    match (prev.current(), now.current()) {
        (false, true) => out.push(Change::ItemOpened),
        (true, false) => out.push(Change::ItemClosed),
        (true, true) if (prev.handle, prev.handle_id) != (now.handle, now.handle_id) => out.push(Change::ItemReplaced),
        _ => {}
    }
    match (prev.job_up(), now.job_up()) {
        (false, true) => out.push(Change::JobOpened),
        (true, false) => out.push(Change::JobClosed),
        (true, true) if (prev.top, prev.top_id) != (now.top, now.top_id) => out.push(Change::JobReplaced),
        _ => {}
    }
    if prev.get_read && now.get_read {
        match (prev.get_up(), now.get_up()) {
            (false, true) => out.push(Change::GetFilled),
            (true, false) => out.push(Change::GetEmptied),
            _ => {}
        }
    }
    out
}

/// The XInput buttons by name (pure): `A`, `B`, `X`, `Y`, `START`, `BACK`, the shoulders, the sticks, the d-pad.
pub(crate) fn pad_names(buttons: u16) -> String {
    const NAMES: [(u16, &str); 14] = [
        (0x1000, "A"),
        (0x2000, "B"),
        (0x4000, "X"),
        (0x8000, "Y"),
        (0x0010, "START"),
        (0x0020, "BACK"),
        (0x0100, "LB"),
        (0x0200, "RB"),
        (0x0040, "LS"),
        (0x0080, "RS"),
        (0x0001, "UP"),
        (0x0002, "DOWN"),
        (0x0004, "LEFT"),
        (0x0008, "RIGHT"),
    ];
    let names: Vec<&str> = NAMES.iter().filter(|(bit, _)| buttons & bit != 0).map(|(_, n)| *n).collect();
    if names.is_empty() { "none".to_string() } else { names.join("+") }
}

/// boss_clear's guest sample fields (pure): whether the item dialog is current, the popup menu's top job id, the
/// replaced list, the item list and the item-get queue; `None`: the read failed (not armed, or MapItemMan not readable).
pub(crate) fn sample_text(view: Option<View>) -> String {
    match view {
        None => "item dialog unread".to_string(),
        Some(v) => format!(
            "item dialog current {} (popup job {}, replaced list {}, item list {}), {}",
            if v.current() { "yes" } else { "no" },
            if v.job_up() { format!("set id {}", v.top_id()) } else { "none".to_string() },
            v.replaced(),
            v.items(),
            get_text(&v),
        ),
    }
}

/// P3's step (pure): `since` is when the list was first seen non-empty in this run of reads. Returns (the new since,
/// whether to warn now). Warns once per episode, `told` keeps it quiet until the list empties.
fn stranded_step(since: Option<Instant>, told: bool, replaced: u64, now: Instant) -> (Option<Instant>, bool, bool) {
    if replaced == 0 {
        return (None, false, false);
    }
    let since = since.unwrap_or(now);
    let fire = !told && now.saturating_duration_since(since) >= STRANDED_AFTER;
    (Some(since), told || fire, fire)
}

/// Whether P2's window is open (pure).
fn in_window(from: Option<Instant>, now: Instant) -> bool {
    from.is_some_and(|t| now.saturating_duration_since(t) <= WATCH_FOR)
}

/// How far the player moved over the last second of positions (pure; None without two positions).
fn moved(positions: &VecDeque<(Instant, [f32; 3])>, now: Instant) -> Option<f32> {
    let (_, last) = positions.back()?;
    let (_, first) = positions.iter().find(|(t, _)| now.saturating_duration_since(*t) <= MOVE_WINDOW)?;
    let d: f32 = (0..3).map(|i| (last[i] - first[i]).powi(2)).sum();
    Some(d.sqrt())
}

/// The press that a close followed (pure): the last new press at or after the dialog's open, and its age at the close.
fn press_before_close(last_press: Option<(u16, Instant)>, opened_at: Option<Instant>, now: Instant) -> Option<(u16, f32)> {
    let (buttons, at) = last_press?;
    if opened_at.is_some_and(|o| at < o) {
        return None;
    }
    Some((buttons, now.saturating_duration_since(at).as_secs_f32()))
}

/// P2's state (game thread).
#[derive(Default)]
struct Watch {
    /// The last award on this game (P2 runs until 60 s after it).
    window_from: Option<Instant>,
    last: Option<View>,
    /// Every pad button held at a frame since the last line (None: no pad capture).
    pad_seen: Option<u16>,
    pad_prev: u16,
    /// The last frame a button went down: (the buttons that went down, when).
    last_press: Option<(u16, Instant)>,
    item_opened_at: Option<Instant>,
    job_opened_at: Option<Instant>,
    get_filled_at: Option<Instant>,
    positions: VecDeque<(Instant, [f32; 3])>,
    stranded_since: Option<Instant>,
    stranded_told: bool,
}

static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

fn own_position() -> Option<[f32; 3]> {
    use fromsoftware_shared::Subclass;
    crate::sdk::with_active_main_player(|p| {
        let pos = p.superclass().modules.physics.position;
        [pos.0, pos.1, pos.2]
    })
}

fn frame() {
    let Ok(mut g) = WATCH.try_lock() else { return };
    if !watch_on() || !in_session() {
        *g = None;
        return;
    }
    let w = g.get_or_insert_with(Watch::default);
    let Some(now_view) = read_with_player() else { return };
    let now = Instant::now();
    // P3: a replaced reference still listed (any time in a session).
    let (since, told, fire) = stranded_step(w.stranded_since, w.stranded_told, now_view.replaced, now);
    w.stranded_since = since;
    w.stranded_told = told;
    if fire && crate::door_watch::take_line(&STRANDED_LINES, STRANDED_LINES_MAX, "items: replaced-list warnings") {
        log::warn!(
            "items: a replaced dialog is still listed after 10 s (list {}, current {}, menu gate {:#x})",
            now_view.replaced,
            yn(now_view.current()),
            now_view.gate
        );
    }
    if !in_window(w.window_from, now) {
        w.last = Some(now_view);
        w.pad_seen = None;
        w.positions.clear();
        return;
    }
    // The pad and the player's place, every frame of the window. The read-only pad capture is asked for once (input.rs's
    // XInput import, installed on its own thread as boss_clear does; without the overlay it never blanks the pad).
    if !crate::input::pad_capture_on() {
        crate::boss_clear::start_pad_capture("the item dialog watch");
    }
    if crate::input::pad_capture_on() {
        let buttons = crate::input::pad_snapshot().0;
        w.pad_seen = Some(w.pad_seen.unwrap_or(0) | buttons);
        let down = buttons & !w.pad_prev;
        if down != 0 {
            w.last_press = Some((down, now));
        }
        w.pad_prev = buttons;
    }
    if let Some(pos) = own_position() {
        w.positions.push_back((now, pos));
        while w.positions.front().is_some_and(|(t, _)| now.saturating_duration_since(*t) > MOVE_WINDOW + Duration::from_millis(200)) {
            w.positions.pop_front();
        }
    }
    let prev = w.last.replace(now_view);
    let Some(prev) = prev else { return };
    let list = changes(&prev, &now_view);
    if list.is_empty() {
        return;
    }
    let after = w.window_from.map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32());
    let pad = w.pad_seen.map_or("unknown (no capture)".to_string(), pad_names);
    let moved_m = moved(&w.positions, now).map_or("?".to_string(), |m| format!("{m:.1}"));
    for change in list {
        let opened_at = match change {
            Change::ItemOpened | Change::ItemClosed | Change::ItemReplaced => &mut w.item_opened_at,
            Change::GetFilled | Change::GetEmptied => &mut w.get_filled_at,
            _ => &mut w.job_opened_at,
        };
        let press = change.closes().then(|| press_before_close(w.last_press, *opened_at, now)).flatten();
        if matches!(change, Change::ItemOpened | Change::ItemReplaced | Change::JobOpened | Change::JobReplaced | Change::GetFilled) {
            *opened_at = Some(now);
        } else {
            *opened_at = None;
        }
        if !crate::door_watch::take_line(&DIALOG_LINES, DIALOG_LINES_MAX, "items: dialog lines") {
            return;
        }
        log::info!(
            "items: {} after {after:.1} s - menu gate {:#x}, replaced list {}, job id {}, item list {}, {}, pad {pad}, player moved {moved_m} m in the last second",
            change.text(),
            now_view.gate,
            now_view.replaced,
            now_view.top_id,
            now_view.items,
            get_text(&now_view)
        );
        if let Some((buttons, ago)) = press
            && crate::door_watch::take_line(&DIALOG_LINES, DIALOG_LINES_MAX, "items: dialog lines")
        {
            log::info!("items: the {} {ago:.1} s after the press {}", change.text(), pad_names(buttons));
        }
    }
    w.pad_seen = w.pad_seen.map(|_| 0);
}

/// Every frame on the game thread (P2, P3).
pub fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(frame));
}

/// The landmarks, checked at install: every one must read as charted, else the probes stay off.
fn landmarks() -> [(&'static str, usize, &'static [u8]); 17] {
    [
        ("the give's dialog store", POPUP_GIVE_STORE_OFFSET, &POPUP_GIVE_STORE_PROLOGUE),
        ("the give's leftover test", POPUP_GIVE_LEFTOVER_OFFSET, &POPUP_GIVE_LEFTOVER_PROLOGUE),
        ("the still-current test", POPUP_STILL_CURRENT_OFFSET, &POPUP_STILL_CURRENT_PROLOGUE),
        ("the replace's take", POPUP_REPLACE_TAKE_OFFSET, &POPUP_REPLACE_TAKE_PROLOGUE),
        ("the replace's list", POPUP_REPLACE_LIST_OFFSET, &POPUP_REPLACE_LIST_PROLOGUE),
        ("the replace's id", POPUP_REPLACE_ID_OFFSET, &POPUP_REPLACE_ID_PROLOGUE),
        ("the replace's new job", POPUP_REPLACE_SET_OFFSET, &POPUP_REPLACE_SET_PROLOGUE),
        ("the list's push", POPUP_LIST_PUSH_OFFSET, &POPUP_LIST_PUSH_PROLOGUE),
        ("the sweep", POPUP_SWEEP_OFFSET, &POPUP_SWEEP_PROLOGUE),
        ("MapItemMan's frame", POPUP_ITEM_FRAME_OFFSET, &POPUP_ITEM_FRAME_PROLOGUE),
        ("the item list's cap", POPUP_ITEM_COUNT_OFFSET, &POPUP_ITEM_COUNT_PROLOGUE),
        ("the item-get queue's frame call", POPUP_GET_FRAME_CALL_OFFSET, &POPUP_GET_FRAME_CALL_PROLOGUE),
        ("the item-get queue's busy flag", POPUP_GET_BUSY_OFFSET, &POPUP_GET_BUSY_PROLOGUE),
        ("the item-get queue's hold bit", POPUP_GET_HOLD_OFFSET, &POPUP_GET_HOLD_PROLOGUE),
        ("the item-get queue's empty test", POPUP_GET_EMPTY_OFFSET, &POPUP_GET_EMPTY_PROLOGUE),
        ("the item-get queue's clear", POPUP_GET_CLEAR_OFFSET, &POPUP_GET_CLEAR_PROLOGUE),
        ("the item-get queue's insert", POPUP_GET_PUSH_OFFSET, &POPUP_GET_PUSH_PROLOGUE),
    ]
}

/// Boot (solo_rules::install): the byte checks; no hook.
pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let mut ok = crate::door_watch::code_matches(base + POPUP_SWEEP_CALL_OFFSET, &POPUP_SWEEP_CALL_PROLOGUE);
    if !ok {
        log::warn!("items: the popup menu's sweep call differs at {:#x}; the item dialog probes are off", base + POPUP_SWEEP_CALL_OFFSET);
    }
    for (name, offset, bytes) in landmarks() {
        if !crate::door_watch::code_matches(base + offset, bytes) {
            log::warn!("items: {name} differs at {:#x}; the item dialog probes are off", base + offset);
            ok = false;
        }
    }
    ARMED.store(ok, Ordering::Relaxed);
    if ok {
        log::info!("items: the item dialog and popup menu landmarks match; probes ready (live switch item_dialog_watch)");
    }
    log::info!(
        "items: award_one_at_a_time is reserved (switch {}, it gates nothing): the stuck pop-up was the going-home button lock, answered by kept_guest_prompts (PORT items 131 and 187)",
        if crate::solo_rules::live(crate::solo_rules::Live::AwardOneAtATime) { "on" } else { "off" }
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Spec 2026-12-08/14 decision 4: the award caller is named inside the exe, inside another module, or as an address
    /// in no module with the exe code that called it.
    #[test]
    fn the_award_caller_names_its_module() {
        let base = 0x7ff6_0000_0000usize;
        let none = |_: usize| None;
        assert_eq!(caller_text(base + 0x5698c2, base, 0x500_0000, None, none), "eldenring+0x5698c2");
        let dll = |_: usize| Some("unseamless_coop.dll+0x1234".to_string());
        assert_eq!(caller_text(0x7ffa_0000_1234, base, 0x500_0000, None, dll), "unseamless_coop.dll+0x1234");
        assert_eq!(
            caller_text(0x1_0000_2ab1, base, 0x500_0000, Some(base + 0xea_afe9), none),
            "0x100002ab1 (no module), called from eldenring+0xeaafe9 (stack scan: the first exe return address)"
        );
        assert_eq!(caller_text(0, base, 0x500_0000, None, none), "unknown");
    }

    /// Review of spec 2026-12-08/14: the stack scan takes an exe address only right after a call instruction, so a data
    /// pointer into the exe (an ItemLot or param table) is never printed as the caller.
    #[test]
    fn only_an_address_after_a_call_is_a_return_address() {
        assert!(follows_call([0x90, 0x90, 0xE8, 0x10, 0x20, 0x30, 0x40]), "call rel32");
        assert!(follows_call([0x90, 0xFF, 0x15, 0x10, 0x20, 0x30, 0x40]), "call [rip+disp32]");
        assert!(follows_call([0x90, 0x90, 0x90, 0x90, 0x41, 0xFF, 0xD2]), "call r10");
        assert!(follows_call([0x90, 0x90, 0x90, 0x90, 0x90, 0xFF, 0x10]), "call [rax]");
        assert!(follows_call([0x90, 0x90, 0x90, 0x90, 0xFF, 0x50, 0x08]), "call [rax+8]");
        assert!(follows_call([0x90, 0x90, 0x90, 0xFF, 0x54, 0x24, 0x08]), "call [rsp+8]");
        assert!(follows_call([0x90, 0xFF, 0x90, 0x00, 0x01, 0x00, 0x00]), "call [rax+0x100]");
        assert!(follows_call([0xFF, 0x94, 0x24, 0x00, 0x01, 0x00, 0x00]), "call [rsp+0x100]");
        assert!(!follows_call([0; 7]), "zeroed data");
        assert!(!follows_call([0x48, 0x8B, 0x05, 0x10, 0x20, 0x30, 0x40]), "a mov");
        assert!(!follows_call([0x90, 0x90, 0x90, 0x90, 0x90, 0xFF, 0xE0]), "jmp rax is not a call");
        assert!(!follows_call([0x90, 0x90, 0x90, 0x90, 0x90, 0xFF, 0x30]), "push [rax] is not a call");
    }

    fn view(handle: usize, handle_id: u64, top: usize, top_id: u64) -> View {
        View { handle, handle_id, top, top_id, popup: top != 0, ..View::default() }
    }

    /// The game's test `0x14080EAF0`: null pointer, another job, another id: not current; an id of 0 skips the id test.
    #[test]
    fn dialog_current_predicate() {
        assert!(!still_current(0, 5, 0x1000, 5), "no handle");
        assert!(!still_current(0x1000, 5, 0, 5), "no current job");
        assert!(!still_current(0x1000, 5, 0x2000, 5), "another job is current");
        assert!(!still_current(0x1000, 5, 0x1000, 6), "the same job pointer with another id (reused)");
        assert!(still_current(0x1000, 5, 0x1000, 5));
        assert!(still_current(0x1000, 0, 0x1000, 9), "an id of 0 is not compared");
        assert!(view(0x1000, 5, 0x1000, 5).current());
        assert!(!View::default().current());
    }

    #[test]
    fn changes_name_the_item_dialog_and_the_popup_job() {
        let none = view(0, 0, 0, 3);
        let job = view(0, 0, 0x5000, 4);
        let item = view(0x6000, 5, 0x6000, 5);
        let item2 = view(0x7000, 6, 0x7000, 6);
        assert_eq!(changes(&none, &none), vec![]);
        assert_eq!(changes(&none, &job), vec![Change::JobOpened]);
        assert_eq!(changes(&job, &none), vec![Change::JobClosed]);
        assert_eq!(changes(&none, &item), vec![Change::ItemOpened, Change::JobOpened]);
        assert_eq!(changes(&item, &none), vec![Change::ItemClosed, Change::JobClosed]);
        assert_eq!(changes(&item, &item2), vec![Change::ItemReplaced, Change::JobReplaced]);
        // A yes/no dialog over the item dialog: the item dialog is no longer current (the game's own frame clears it).
        assert_eq!(changes(&item, &view(0x6000, 5, 0x8000, 6)), vec![Change::ItemClosed, Change::JobReplaced]);
        assert!(Change::ItemClosed.closes() && Change::JobClosed.closes() && !Change::JobReplaced.closes());
    }

    fn queue(queued: bool, busy: u32) -> View {
        View { get_read: true, get_queued: queued, get_busy: busy, ..View::default() }
    }

    /// The item-get queue (review of the build): an entry waiting or the game's busy flag set is "up"; its fill and its
    /// emptying are reported, an emptying names the press before it; an unread side reports nothing.
    #[test]
    fn the_item_get_queue_fills_and_empties() {
        let empty = queue(false, 0);
        assert!(!empty.get_up());
        assert!(queue(true, 0).get_up(), "an entry pushed this frame, before the game's frame set the flag");
        assert!(queue(false, 1).get_up(), "the last entry handed out, the flag cleared at the frame's end");
        assert_eq!(changes(&empty, &queue(true, 1)), vec![Change::GetFilled]);
        assert_eq!(changes(&queue(true, 1), &queue(true, 1)), vec![]);
        assert_eq!(changes(&queue(true, 1), &empty), vec![Change::GetEmptied]);
        assert_eq!(changes(&View::default(), &queue(true, 1)), vec![], "the queue unread before: no change");
        assert_eq!(changes(&queue(true, 1), &View::default()), vec![], "the queue unread now: no change");
        assert!(Change::GetEmptied.closes() && !Change::GetFilled.closes());
        assert_eq!(Change::GetEmptied.text(), "item-get queue emptied");
    }

    #[test]
    fn the_item_get_queue_text_names_the_flag_and_the_hold_bit() {
        assert_eq!(get_text(&View::default()), "item-get queue unread");
        assert_eq!(get_text(&queue(false, 0)), "item-get queue empty (menu+0x19C 0, hold bit ?)");
        let mut v = queue(true, 1);
        v.get_hold = Some(true);
        assert_eq!(get_text(&v), "item-get queue waiting (menu+0x19C 1, hold bit 1)");
        v.get_hold = Some(false);
        assert_eq!(get_text(&v), "item-get queue waiting (menu+0x19C 1, hold bit 0)");
    }

    #[test]
    fn pad_buttons_are_named_one_by_one() {
        assert_eq!(pad_names(0), "none");
        assert_eq!(pad_names(0x1000), "A");
        assert_eq!(pad_names(0x8010), "Y+START");
        assert_eq!(pad_names(0x8010 | 0x1000), "A+Y+START");
        assert_eq!(pad_names(0x2000 | 0x0020), "B+BACK");
    }

    /// boss_clear's sample names the item dialog, the popup job and both lists; a failed read says so.
    #[test]
    fn the_boss_sample_names_the_dialog_fields() {
        assert_eq!(sample_text(None), "item dialog unread");
        let mut v = view(0x1000, 7, 0x1000, 7);
        v.replaced = 1;
        v.items = 2;
        assert_eq!(sample_text(Some(v)), "item dialog current yes (popup job set id 7, replaced list 1, item list 2), item-get queue unread");
        assert_eq!(
            sample_text(Some(View::default())),
            "item dialog current no (popup job none, replaced list 0, item list 0), item-get queue unread"
        );
        v.get_read = true;
        v.get_queued = true;
        v.get_busy = 1;
        v.get_hold = Some(false);
        assert_eq!(
            sample_text(Some(v)),
            "item dialog current yes (popup job set id 7, replaced list 1, item list 2), item-get queue waiting (menu+0x19C 1, hold bit 0)"
        );
    }

    #[test]
    fn a_replaced_reference_warns_once_after_10_s() {
        let t = Instant::now();
        let s = Duration::from_secs;
        assert_eq!(stranded_step(None, false, 0, t), (None, false, false));
        let (since, told, fire) = stranded_step(None, false, 1, t);
        assert_eq!((since, told, fire), (Some(t), false, false));
        assert_eq!(stranded_step(since, told, 1, t + s(9)), (Some(t), false, false));
        assert_eq!(stranded_step(since, told, 1, t + s(10)), (Some(t), true, true));
        assert_eq!(stranded_step(since, true, 2, t + s(20)), (Some(t), true, false), "once per episode");
        assert_eq!(stranded_step(since, true, 0, t + s(21)), (None, false, false), "the list emptied");
    }

    #[test]
    fn the_dialog_watch_runs_60_s_after_an_award() {
        let t = Instant::now();
        assert!(!in_window(None, t));
        assert!(in_window(Some(t), t + Duration::from_secs(60)));
        assert!(!in_window(Some(t), t + Duration::from_secs(61)));
    }

    #[test]
    fn movement_is_measured_over_the_last_second() {
        let t = Instant::now();
        let ms = Duration::from_millis;
        let mut p = VecDeque::new();
        assert_eq!(moved(&p, t), None);
        p.push_back((t, [0.0, 0.0, 0.0]));
        p.push_back((t + ms(500), [3.0, 0.0, 4.0]));
        assert_eq!(moved(&p, t + ms(900)), Some(5.0));
        // The first position is over a second old: the next one is the start.
        p.push_back((t + ms(1400), [3.0, 1.0, 4.0]));
        assert_eq!(moved(&p, t + ms(1400)), Some(1.0));
    }

    #[test]
    fn a_close_names_the_press_after_the_open() {
        let t = Instant::now();
        let ms = Duration::from_millis;
        assert_eq!(press_before_close(None, Some(t), t + ms(100)), None);
        assert_eq!(press_before_close(Some((0x1000, t + ms(50))), Some(t), t + ms(300)), Some((0x1000, 0.25)));
        assert_eq!(press_before_close(Some((0x1000, t)), Some(t + ms(10)), t + ms(300)), None, "pressed before it opened");
        assert_eq!(press_before_close(Some((0x2000, t)), None, t + ms(500)), Some((0x2000, 0.5)));
    }

    #[test]
    fn an_award_line_says_what_the_call_opened() {
        let before = view(0, 0, 0, 7);
        let mut after = before;
        after.items = 1;
        assert_eq!(before_text(Some(&before)), "dialog current n (+0xB0 none, id 7), replaced list 0, item list 0, item-get queue unread");
        assert_eq!(after_text(Some(&before), Some(&after)), "current n, replaced list 0, item list 1, item-get queue unread; no item dialog opened");
        let opened = view(0x9000, 8, 0x9000, 8);
        assert_eq!(
            after_text(Some(&before), Some(&opened)),
            "current y, replaced list 0, item list 0, item-get queue unread; the call opened an item dialog (id 8)"
        );
        assert_eq!(after_text(Some(&opened), Some(&opened)), "current y, replaced list 0, item list 0, item-get queue unread; no item dialog opened");
        // The award line names the item-get queue the award filled (the hold bit is not read inside the award hook).
        let mut queued = after;
        queued.get_read = true;
        queued.get_queued = true;
        assert_eq!(
            after_text(Some(&before), Some(&queued)),
            "current n, replaced list 0, item list 1, item-get queue waiting (menu+0x19C 0, hold bit ?); no item dialog opened"
        );
        assert_eq!(before_text(None), "dialog ? (not readable)");
        assert_eq!(after_text(None, None), "dialog ? (not readable)");
    }

    /// The landmarks are the addresses the research named (rvas; the bytes are checked by check-source.cjs).
    #[test]
    fn the_landmarks_are_the_researched_sites() {
        assert_eq!(POPUP_GIVE_STORE_OFFSET, 0x56_1DE3);
        // The give's call lands on the item dialog `0x140811270`; the store goes to +0x90.
        let rel = i32::from_le_bytes(POPUP_GIVE_STORE_PROLOGUE[1..5].try_into().unwrap()) as isize;
        assert_eq!((POPUP_GIVE_STORE_OFFSET as isize + 5 + rel) as usize, 0x81_1270);
        assert_eq!(POPUP_GIVE_STORE_PROLOGUE[12] as usize, MAP_ITEM_HANDLE);
        // The leftover test's je skips the dialog count; it lands right after the count's increment block.
        assert_eq!(POPUP_GIVE_LEFTOVER_OFFSET + 9 + 6 + 0x80, 0x56_1D85);
        // The still-current test reads +0x80, +0xB0, +0x168.
        assert_eq!(POPUP_STILL_CURRENT_PROLOGUE[27] as usize, MENU_POPUP);
        assert_eq!(POPUP_STILL_CURRENT_PROLOGUE[39] as usize, POPUP_TOP);
        assert_eq!(u16::from_le_bytes([POPUP_STILL_CURRENT_PROLOGUE[61], POPUP_STILL_CURRENT_PROLOGUE[62]]) as usize, POPUP_TOP_ID);
        // Its CSMenuMan load is rip-relative to the static.
        let rip = POPUP_STILL_CURRENT_OFFSET + 15;
        let disp = i32::from_le_bytes(POPUP_STILL_CURRENT_PROLOGUE[11..15].try_into().unwrap()) as isize;
        assert_eq!((rip as isize + disp) as usize, POPUP_MENU_MAN_OFFSET);
        // The replace: +0xB0 taken, +0xD0 pushed, +0x168 bumped, +0xB0 set; the list's count at +0x48.
        assert_eq!(POPUP_REPLACE_TAKE_PROLOGUE[3] as usize, POPUP_TOP);
        assert_eq!(POPUP_REPLACE_LIST_PROLOGUE[3] as usize + POPUP_LIST_PUSH_PROLOGUE[3] as usize, POPUP_REPLACED_COUNT);
        assert_eq!(u16::from_le_bytes([POPUP_REPLACE_ID_PROLOGUE[3], POPUP_REPLACE_ID_PROLOGUE[4]]) as usize, POPUP_TOP_ID);
        assert_eq!(POPUP_REPLACE_SET_PROLOGUE[3] as usize, POPUP_TOP);
        assert_eq!(POPUP_SWEEP_PROLOGUE[3] as usize + POPUP_SWEEP_PROLOGUE[20] as usize, POPUP_REPLACED_COUNT);
        // The update's call lands on the sweep.
        let rel = i32::from_le_bytes(POPUP_SWEEP_CALL_PROLOGUE[1..5].try_into().unwrap()) as isize;
        assert_eq!((POPUP_SWEEP_CALL_OFFSET as isize + 5 + rel) as usize, 0x7F_0E20);
        // MapItemMan's frame reads +0x90 and calls the still-current test; the give caps +0x148 at 10.
        assert_eq!(POPUP_ITEM_FRAME_PROLOGUE[3] as usize, MAP_ITEM_HANDLE);
        let call = POPUP_ITEM_FRAME_OFFSET + 15;
        let rel = i32::from_le_bytes(POPUP_ITEM_FRAME_PROLOGUE[16..20].try_into().unwrap()) as isize;
        assert_eq!((call as isize + 5 + rel) as usize, POPUP_STILL_CURRENT_OFFSET);
        assert_eq!(u16::from_le_bytes([POPUP_ITEM_COUNT_PROLOGUE[3], POPUP_ITEM_COUNT_PROLOGUE[4]]) as usize, MAP_ITEM_COUNT);
        // The item-get queue: the caller loads its owner's static and calls the queue's frame `0x14077B270`.
        let rip = POPUP_GET_FRAME_CALL_OFFSET + 7;
        let disp = i32::from_le_bytes(POPUP_GET_FRAME_CALL_PROLOGUE[3..7].try_into().unwrap()) as isize;
        assert_eq!((rip as isize + disp) as usize, POPUP_ITEM_GET_MAN_OFFSET);
        let call = POPUP_GET_FRAME_CALL_OFFSET + 10;
        let rel = i32::from_le_bytes(POPUP_GET_FRAME_CALL_PROLOGUE[11..15].try_into().unwrap()) as isize;
        assert_eq!((call as isize + 5 + rel) as usize, 0x77_B270);
        // The busy flag at CSMenuMan+0x19C, set to 1 while the head at +8 is set, cleared to 0 at the end.
        assert_eq!(u16::from_le_bytes([POPUP_GET_BUSY_PROLOGUE[2], POPUP_GET_BUSY_PROLOGUE[3]]) as usize, MENU_GET_BUSY);
        assert_eq!(POPUP_GET_BUSY_PROLOGUE[16] as usize, GET_HEAD);
        assert_eq!(u16::from_le_bytes([POPUP_GET_BUSY_PROLOGUE[22], POPUP_GET_BUSY_PROLOGUE[23]]) as usize, MENU_GET_BUSY);
        assert_eq!(POPUP_GET_BUSY_PROLOGUE[26], 1);
        assert_eq!(POPUP_GET_EMPTY_PROLOGUE[7] as usize, GET_HEAD);
        assert_eq!(u16::from_le_bytes([POPUP_GET_CLEAR_PROLOGUE[2], POPUP_GET_CLEAR_PROLOGUE[3]]) as usize, MENU_GET_BUSY);
        assert_eq!(POPUP_GET_CLEAR_PROLOGUE[6..], [0, 0, 0, 0]);
        // The empty test's jne skips the clear only while the head is set; its je (flag 0) lands past the clear too.
        assert_eq!(POPUP_GET_EMPTY_OFFSET + 11 + 0x44, 0x77_B5E7);
        assert_eq!(POPUP_GET_EMPTY_OFFSET + 4 + 0x4B, 0x77_B5E7);
        assert_eq!(POPUP_GET_CLEAR_OFFSET + 10, 0x77_B5E7);
        // The hold: WorldChrMan's static, its main player (+0x1E508), +0x58, +0xC8, +0x1C shifted by 9.
        let rip = POPUP_GET_HOLD_OFFSET + 7;
        let disp = i32::from_le_bytes(POPUP_GET_HOLD_PROLOGUE[3..7].try_into().unwrap()) as isize;
        assert_eq!((rip as isize + disp) as usize, 0x3D6_D018);
        assert_eq!(u32::from_le_bytes(POPUP_GET_HOLD_PROLOGUE[15..19].try_into().unwrap()), 0x1_E508);
        assert_eq!(POPUP_GET_HOLD_PROLOGUE[27] as usize, CHR_CTRL);
        assert_eq!(u32::from_le_bytes(POPUP_GET_HOLD_PROLOGUE[36..40].try_into().unwrap()) as usize, CTRL_GET_HOLD);
        assert_eq!(POPUP_GET_HOLD_PROLOGUE[47] as usize, GET_HOLD_WORD);
        assert_eq!(1u32 << POPUP_GET_HOLD_PROLOGUE[50], GET_HOLD_BIT);
        // The insert makes the new entry the owner's head (+8).
        assert_eq!(POPUP_GET_PUSH_PROLOGUE[6] as usize, GET_HEAD);
        assert_eq!(landmarks().len(), 17);
    }
}
