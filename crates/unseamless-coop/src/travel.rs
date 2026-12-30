//! Fork (2026-12-01/02): travel together. Each player travels on their own (see solo_rules 25); the
//! moment one starts a trip (fast travel to a grace, or any other warp of a living player), its game
//! sends the trip's destination with it and the other games show "[Use] Follow <name>" for
//! [`OFFER_MILLIS`]. Pressing the game's own Use button (owner: "the same Use button as they use on Elden
//! ring": the Event Action input through the player's key assignment; E / Y are its defaults) starts the
//! follower's own trip to the same destination at once, so both games load side by side (owner:
//! "Following should instantly send them to the grace and not wait for their arrival. I want them to load
//! at around the same time with the difference being simply how far apart they followed").
//!
//! Static analysis of 2.7.2.0: before a warp the game writes its target into GameMan (`[0x143D709A8]`):
//! a grace warp (WarpNextStage_Bonfire `0x140596470`, calling the warp core at `0x140596681`) sets +0x14
//! (target block, `0x14067BED0`), +0xB68 (`0x14067BB20`), +0x3C (`0x14067BEB0`), +0xB60 / +0xB5F
//! (`0x14067BF60`), +0xB6C (`0x14067BA30`); explicit-position warps set +0xC90 / +0xCA0 (position,
//! rotation) and +0xCB0 = 1 (`0x14067BE20`); +0xB5E / +0xB64 pick a warp entity as the start point. The
//! warp-core hook (solo_rules) reads all of them at the traveller's warp ([`WARP_FIELDS`]) and the
//! follower writes the same values (the block through its setter), takes a guest's stay-in-the-host's-
//! world steps (`0x140CB2A60(G, 0)` + `0x140CA0FD0(_, 1)`, as the game's own reload `0x1405F3950`) and
//! calls the warp core `0x1405F8E70`. The clock (+0x20/+0x28) is left alone. Live switch `follow_travel`.
//!
//! 2026-12-03 (owner: "We need to make sure that if it happens to the host, it happens to the guest ... can this be a
//! broader fix rather than a targeted one"): only a fast travel keeps the prompt (the warp core called from
//! WarpNextStage_Bonfire, return rva [`GRACE_TRIP_CALLER`]). Every other warp of the living host (story warps,
//! waygates, coffins, scripted trips) is sent as "A" and a living guest takes it at once, without a prompt, after
//! [`AUTO_DELAY`] (if its own game moved it in that time, nothing more happens). A dead player is never offered a
//! trip: its held death follows the traveller instead (follow_host.rs). Live switch `follow_host_warps`.
//!
//! Build 24 (docs/plans/2026-12-07c/07-melina-on-both-screens.md decisions 8-9, PORT item 132; live switch
//! `roundtable_trip`). Owner: "The guest also got their own Melina to the roundtable cutscene and prompt, but clicking
//! yes did nothing." A guest's yes only sets 104 / 11109786 (flag_sync queues it, [`queue_roundtable_trip`]); common
//! event 945, which makes the trip in vanilla, cannot run on a guest in the host's world. Within 3 s this tick makes
//! the guest's own trip through the game's WarpPlayer entry `0x1405F8DD0` with event 945's arguments (m11_10_00_00,
//! start point 11100980), then the popup id `0x14067BCE0(61000)` as the event's case does; the entry's warp core call
//! returns at rva 0x5f8e5e, which solo_rules' warp-core hook treats as a guest's script trip (the guest stays in the
//! host's world) and [`on_warp_requested`] offers the host to follow. Static (PORT item 132): the entry takes (area,
//! block, region, index, &entity) in ecx, edx, r8d, r9d and its fifth slot, writes only GameMan fields through plain
//! setters and calls the warp core; it needs nothing of the EMEVD executor and takes no lock. After a completed load
//! into the Roundtable in another's world, the guest's own save gets the game's arrival state (104, 105, 945 on,
//! 11109786 off), so its next home load neither re-offers nor warps it.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

use eldenring::cs::{BonfireWarpParam, CSSessionManager, LobbyState, SoloParamRepository, WorldChrMan};
use fromsoftware_shared::Subclass;
use unseamless_core::roundtable::{self, Yes};

/// `Progress` kind 6 was the old follow-on-arrival report (no longer sent or used).
pub const KIND_TRAVEL: u8 = 6;
/// `Progress` kind: a trip began (`who` = "name|T|" + the warp target's values in hex).
pub const KIND_TRAVEL_START: u8 = 16;
/// The warp core's return rva when WarpNextStage_Bonfire (`0x140596470`, a fast travel) calls it.
const GRACE_TRIP_CALLER: usize = 0x59_6686;
/// A host's other warps: a living guest follows this long after the trip began.
const AUTO_DELAY: std::time::Duration = std::time::Duration::from_millis(1500);
/// ... or this long when the host's flag changes were applied here shortly before its trip (within [`SCRIPT_LINK`]).
/// Our side channel is ordered, so every flag the host set before its warp is applied here before its trip arrives;
/// this game's copy of a script waiting on such a flag (a trap chest's ObjAct state) then warps this player by itself
/// at about the moment the trip arrives, give or take that script's own waits at this game's frame rate. The longer
/// wait lets it, so the guest loads once (2026-12-03, owner: "if you are aware of the risks, do further research on
/// it and make it unrisky and seamless").
const AUTO_DELAY_SCRIPTED: std::time::Duration = std::time::Duration::from_secs(5);
const SCRIPT_LINK: std::time::Duration = std::time::Duration::from_secs(15);
/// A load of this game's own to the place it just followed the host to, this soon after, is logged (a second load).
const SECOND_LOAD_WINDOW: std::time::Duration = std::time::Duration::from_secs(60);
/// How long it waits for a cutscene of its own to end before it gives the trip up.
const AUTO_WAIT: std::time::Duration = std::time::Duration::from_secs(30);
/// How long the follow prompt stays answerable (owner: "show up for 3-4 seconds").
/// How long a follow offer stays open (2026-12-02: was 4 s; the world risk register found story warps a partner
/// misses that way — a cutscene, a menu or the host's Melina scene in the way). It is shown again every
/// [`OFFER_REMIND_MILLIS`] while open, and dropped once this game's own player leaves the world (its own warp or
/// load), so a stray Use press during a warp both games make by themselves starts nothing.
const OFFER_MILLIS: u128 = 30_000;
const OFFER_REMIND_MILLIS: u128 = 10_000;
/// The Use button's default bindings: keyboard E, an XInput pad's Y.
const FOLLOW_KEY: i32 = 0x45;
const PAD_Y: u16 = 0x8000;

const SET_REENTRY_OFFSET: usize = 0x1_40cb_2a60 - 0x1_4000_0000;
const SET_REENTRY_PROLOGUE: [u8; 11] = [0x40, 0x53, 0x55, 0x56, 0x57, 0x41, 0x56, 0x48, 0x83, 0xEC, 0x30];
const SEND_WARPING_OFFSET: usize = 0x1_40ca_0fd0 - 0x1_4000_0000;
const SEND_WARPING_PROLOGUE: [u8; 8] = [0x88, 0x54, 0x24, 0x10, 0x48, 0x83, 0xEC, 0x28];
const TARGET_BLOCK_OFFSET: usize = 0x1_4067_bed0 - 0x1_4000_0000;
const TARGET_BLOCK_PROLOGUE: [u8; 10] = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x8B, 0x02, 0x48, 0x8B];
const WARP_CORE_OFFSET: usize = 0x1_405f_8e70 - 0x1_4000_0000;
const WARP_CORE_PROLOGUE: [u8; 12] = [0x48, 0x89, 0x5C, 0x24, 0x10, 0x57, 0x48, 0x83, 0xEC, 0x20, 0xB1, 0x01];
const GAME_MAN_OFFSET: usize = 0x1_43d7_09a8 - 0x1_4000_0000;
/// The game's WarpPlayer entry (EMEVD 2003[14]'s case: `(area, block, region, index, &entity)`) and the popup id setter
/// its case calls after it (`GameMan+0xC60`), for a guest's Roundtable trip.
const TRIP_WARP_OFFSET: usize = 0x1_405f_8dd0 - 0x1_4000_0000;
const TRIP_WARP_PROLOGUE: [u8; 13] = [0x48, 0x83, 0xEC, 0x48, 0x48, 0xC7, 0x44, 0x24, 0x28, 0xFE, 0xFF, 0xFF, 0xFF];
const TRIP_POPUP_OFFSET: usize = 0x1_4067_bce0 - 0x1_4000_0000;
const TRIP_POPUP_PROLOGUE: [u8; 14] = [0x48, 0x8B, 0x05, 0xC1, 0x4C, 0x6F, 0x03, 0x89, 0x88, 0x60, 0x0C, 0x00, 0x00, 0xC3];
/// A queued trip waits this long for the talk to finish setting its flags, and is refused when it cannot run by then.
const TRIP_SETTLE: std::time::Duration = std::time::Duration::from_millis(300);
const TRIP_WITHIN: std::time::Duration = std::time::Duration::from_secs(3);
/// Flags of one talk this close together are one yes.
const TRIP_ONE_TALK: std::time::Duration = std::time::Duration::from_secs(30);
/// An arrival this soon after this game's own trip was that trip (else it followed someone).
const TRIP_ARRIVAL: std::time::Duration = std::time::Duration::from_secs(120);

/// The GameMan warp-target fields a follower copies: (offset, size in bytes). +0x14 goes through the
/// game's target-block setter; the rest are written as they were read.
const WARP_FIELDS: [(usize, u8); 17] = [
    (0x14, 4),
    (0x3c, 4),
    (0xb5e, 1),
    (0xb5f, 1),
    (0xb60, 4),
    (0xb64, 4),
    (0xb68, 4),
    (0xb6c, 4),
    (0xc90, 4),
    (0xc94, 4),
    (0xc98, 4),
    (0xc9c, 4),
    (0xca0, 4),
    (0xca4, 4),
    (0xca8, 4),
    (0xcac, 4),
    (0xcb0, 1),
];

static BASE: AtomicUsize = AtomicUsize::new(0);
/// Set while this module makes the follow warp (that trip is not offered back).
static FOLLOWING: AtomicBool = AtomicBool::new(false);
static KEY_DOWN: AtomicBool = AtomicBool::new(false);
static PAD_FALLBACK_LOGGED: AtomicBool = AtomicBool::new(false);

struct Offer {
    name: String,
    /// The grace it goes to, when the trip is a fast travel to one.
    place: Option<String>,
    target: [u32; 17],
    at: Instant,
    /// How many times the prompt was shown again.
    reminded: u32,
    /// The game's own Yes/No dialog for this offer (else the message and the Use button).
    dialog: Dialog,
}

#[derive(Clone, Copy, PartialEq)]
enum Dialog {
    /// The message and the Use button.
    Off,
    /// To be opened on the next frame (opened from the game-thread tick).
    Wanted,
    /// Asked for at this moment; `seen` once the game shows it.
    Asked { at: Instant, seen: bool },
}
static OFFER: Mutex<Option<Offer>> = Mutex::new(None);
/// A host's trip a living guest takes without a prompt: the offer, when it arrived, and this game's load count then.
static AUTO: Mutex<Option<(Offer, Instant, u32, std::time::Duration)>> = Mutex::new(None);
/// The last follow (when, its target block): a second load there by this game itself is logged.
static LAST_FOLLOW: Mutex<Option<(Instant, u32)>> = Mutex::new(None);
/// A guest's Roundtable trip: queued (when, which flag), the last yes (one trip per talk), the last trip made, and the
/// load whose arrival was checked.
static TRIP: Mutex<Option<(Instant, u32)>> = Mutex::new(None);
static TRIP_YES: Mutex<Option<Instant>> = Mutex::new(None);
static TRIP_MADE: Mutex<Option<Instant>> = Mutex::new(None);
static ARRIVAL_LOAD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(u32::MAX);
/// The load being checked for an arrival and its first in-world frame (spec 2026-12-08/08: the check retries for
/// [`roundtable::ARRIVAL_WINDOW`]).
static ARRIVAL_FIRST: Mutex<Option<(u32, Instant)>> = Mutex::new(None);
static NO_ARRIVAL_LINES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
const NO_ARRIVAL_LINE_MAX: u32 = 30;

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

/// A function entry reads as charted, or as a hook's jump (this mod hooks the warp core itself).
fn entry_ok(site: usize, expected: &[u8]) -> bool {
    let [b0, b1] = crate::patch::live_code::<2>(site);
    code_reads(site, expected) || (b0 == 0xFF && b1 == 0x25) || b0 == 0xE9
}

/// The prompt (owner 2026-12-02: "PlayerName fast-traveled to <grace name>. / Would you like to follow? / Use
/// key", centred line by line, the key where the game shows its own; the message box showed no icon for
/// `<?kgStartAction?>`, only "Follow <name>"). The dialog shows the first two lines with the game's Yes / No
/// buttons at its foot; the message box (fallback) gets one line and the Use button.
fn dialog_text(name: &str, place: Option<&str>) -> String {
    match place {
        Some(place) => format!("{name} fast-traveled to {place}.\nWould you like to follow?"),
        None => format!("{name} is traveling.\nWould you like to follow?"),
    }
}

fn prompt_text(name: &str, place: Option<&str>) -> String {
    match place {
        Some(place) => format!("{name} fast-traveled to {place}. Press Use to follow"),
        None => format!("{name} is traveling. Press Use to follow"),
    }
}

/// The game's own Yes/No dialog (static analysis of 2.7.2.0, docs/PORT-2.7.2.0.md item 72): EMEVD 2007[1] and
/// 2007[10] open it through `0x1408107B0(out16, msg id, prompt type, options)` (prompt 0 = Yes/No, 2 options),
/// queued on the popup menu `[[0x143D72840]+0x80]` (null-safe); its text is EventTextForMap `msg id`, read through
/// `0x140D12F50(MsgRepository, id)` (only menu lookups use it), which this module answers for [`DIALOG_MSG_ID`];
/// the text is copied when the dialog is built. The answer is the i32 at popup+0x1A0 (-1 none, 1 = Yes, 2 = No,
/// 0 = closed), reset only when the widget is built (so it is set to -1 before opening); a dialog is up while
/// `[[popup+8]+0x104]` or `[[popup+8]+0x340]` is non-zero (`0x1407EEA50`); `0x1407EE9B0(popup)` closes it. The
/// game stops the player while a Yes/No dialog is open, so it is closed when the offer runs out.
const MENU_MAN_OFFSET: usize = 0x1_43d7_2840 - 0x1_4000_0000;
const DIALOG_OPEN_OFFSET: usize = 0x1_4081_07b0 - 0x1_4000_0000;
const DIALOG_OPEN_PROLOGUE: [u8; 19] =
    [0x4C, 0x8B, 0xDC, 0x53, 0x48, 0x81, 0xEC, 0xA0, 0x00, 0x00, 0x00, 0x49, 0xC7, 0x43, 0x88, 0xFE, 0xFF, 0xFF, 0xFF];
const DIALOG_CLOSE_OFFSET: usize = 0x1_407e_e9b0 - 0x1_4000_0000;
const DIALOG_CLOSE_PROLOGUE: [u8; 13] = [0x48, 0x8B, 0x51, 0x08, 0x83, 0xBA, 0x04, 0x01, 0x00, 0x00, 0x00, 0x75, 0x0C];
const DIALOG_UP_OFFSET: usize = 0x1_407e_ea50 - 0x1_4000_0000;
const DIALOG_UP_PROLOGUE: [u8; 13] = [0x48, 0x8B, 0x41, 0x08, 0x83, 0xB8, 0x04, 0x01, 0x00, 0x00, 0x00, 0x75, 0x0C];
const MAP_TEXT_OFFSET: usize = 0x1_40d1_2f50 - 0x1_4000_0000;
const MAP_TEXT_PROLOGUE: [u8; 15] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x8B, 0xDA, 0x44, 0x8B, 0xCA];
/// A message id no game text uses (EventTextForMap ids are map / event numbers).
const DIALOG_MSG_ID: u32 = 0x7FFF_FF01;
/// How long the game may take to show a dialog it was asked for before the message is used instead.
const DIALOG_SHOW_MILLIS: u128 = 2_000;
static DIALOG_TEXT: Mutex<Vec<u16>> = Mutex::new(Vec::new());
static DIALOG_READY: AtomicBool = AtomicBool::new(false);

fn map_text_hook(regs: *mut ilhook::x64::Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    if r.rdx as u32 == DIALOG_MSG_ID
        && let Ok(text) = DIALOG_TEXT.lock()
        && !text.is_empty()
    {
        // The buffer stays put until the next offer replaces it; the dialog copies the text when built.
        return text.as_ptr() as usize;
    }
    // SAFETY: the trampoline of `0x140D12F50(MsgRepository, id) -> const wchar_t*`.
    let f: extern "win64" fn(u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    f(r.rcx, r.rdx) as usize
}

/// The popup menu, when the game has one.
fn popup_menu() -> usize {
    let base = BASE.load(Ordering::Relaxed);
    let man = peek::<usize>(base + MENU_MAN_OFFSET);
    peek::<usize>(man + 0x80)
}

/// Whether the game's popup menu shows a dialog now (None: no popup menu), for boss_clear's guest samples (log only).
pub(crate) fn popup_up() -> Option<bool> {
    if BASE.load(Ordering::Relaxed) == 0 {
        return None;
    }
    let popup = popup_menu();
    (popup >= 0x10000).then(|| dialog_up(popup))
}

fn dialog_up(popup: usize) -> bool {
    let inner = peek::<usize>(popup + 8);
    inner >= 0x10000 && (peek::<u32>(inner + 0x104) != 0 || peek::<u32>(inner + 0x340) != 0)
}

fn close_dialog(popup: usize) {
    let base = BASE.load(Ordering::Relaxed);
    if popup >= 0x10000 && dialog_up(popup) && code_reads(base + DIALOG_CLOSE_OFFSET, &DIALOG_CLOSE_PROLOGUE) {
        // SAFETY: the byte-checked close `0x1407EE9B0(popup)` on the game thread.
        unsafe { std::mem::transmute::<usize, extern "win64" fn(usize)>(base + DIALOG_CLOSE_OFFSET)(popup) };
        log::info!("travel: the follow dialog was closed");
    }
}

/// Open the dialog for an offer; false if it cannot be (then the message is used).
fn open_dialog(name: &str, place: Option<&str>) -> bool {
    let base = BASE.load(Ordering::Relaxed);
    let popup = popup_menu();
    if !DIALOG_READY.load(Ordering::Relaxed) || popup < 0x10000 || dialog_up(popup) {
        return false;
    }
    if let Ok(mut text) = DIALOG_TEXT.lock() {
        *text = dialog_text(name, place).encode_utf16().chain(std::iter::once(0)).collect();
    }
    // SAFETY: the dialog's answer slot (an i32 of the live popup menu), reset as the widget would reset it.
    unsafe { ((popup + 0x1a0) as *mut i32).write_volatile(-1) };
    let mut out = [0u64; 2];
    // SAFETY: the byte-checked open `0x1408107B0(out16, msg id, prompt type, options)` on the game thread; it
    // writes a non-owning pointer into our 16-byte buffer.
    unsafe {
        std::mem::transmute::<usize, extern "win64" fn(*mut u64, u32, u32, u32)>(base + DIALOG_OPEN_OFFSET)(out.as_mut_ptr(), DIALOG_MSG_ID, 0, 2)
    };
    log::info!("travel: the follow dialog was asked for ({})", dialog_text(name, place).replace('\n', " / "));
    true
}

/// A grace's name by its map block and respawn id (`+0xB60`), as [`grace_name`] (follow_host's "moved on" message).
pub(crate) fn grace_place(block: u32, respawn: u32) -> Option<String> {
    let mut target = [0u32; 17];
    target[0] = block;
    target[4] = respawn;
    grace_name(&target)
}

/// The grace a trip goes to, by name: its respawn id (`+0xB60`, the bonfire entity + 1000) names a
/// BonfireWarpParam row whose map block is the trip's target block (`+0x14`); any other warp has none.
fn grace_name(target: &[u32; 17]) -> Option<String> {
    let (block, respawn) = (target[0], target[4]);
    let (area, gx, gz) = ((block >> 24) as u8, (block >> 16) as u8, (block >> 8) as u8);
    let text = crate::sdk::with_instance::<SoloParamRepository, _>(|repo| {
        repo.rows::<BonfireWarpParam>()
            .find(|(_, r)| {
                r.bonfire_entity_id() != 0
                    && r.bonfire_entity_id() + 1000 == respawn
                    && r.area_no() == area
                    && r.grid_x_no() == gx
                    && r.grid_z_no() == gz
            })
            .map(|(_, r)| r.text_id1())
    })
    .flatten()?;
    crate::flag_sync::place_name(text)
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let checks = [
        (base + DIALOG_OPEN_OFFSET, &DIALOG_OPEN_PROLOGUE[..]),
        (base + DIALOG_CLOSE_OFFSET, &DIALOG_CLOSE_PROLOGUE[..]),
        (base + DIALOG_UP_OFFSET, &DIALOG_UP_PROLOGUE[..]),
        (base + MAP_TEXT_OFFSET, &MAP_TEXT_PROLOGUE[..]),
    ];
    if let Some((site, _)) = checks.iter().find(|(site, bytes)| !code_reads(*site, bytes)) {
        log::warn!("travel: a dialog function at {site:#x} does not read as expected; follow offers use the message");
        return;
    }
    // SAFETY: a byte-checked function entry whose stolen bytes (15) hold no relative instruction; the hook only
    // answers our own message id and forwards every other one.
    match unsafe {
        crate::hook::place_retn(
            "travel: MAP_TEXT_OFFSET",
            base + MAP_TEXT_OFFSET,
            map_text_hook,
            ilhook::x64::CallbackOption::None,
            ilhook::x64::HookFlags::empty(),
        )
    } {
        Ok(h) => {
            std::mem::forget(h);
            DIALOG_READY.store(true, Ordering::Relaxed);
            log::info!("travel: the follow dialog's text lookup hooked at {:#x}", base + MAP_TEXT_OFFSET);
        }
        Err(e) => log::warn!("travel: hooking the dialog text lookup failed: {e:?}; follow offers use the message"),
    }
}

fn in_session() -> Option<LobbyState> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
        .filter(|l| matches!(l, LobbyState::Host | LobbyState::Client))
}

fn player_in_world() -> bool {
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        wcm.main_player.as_ref().is_some_and(|p| p.superclass().chr_flags1c8.is_active())
    })
    .unwrap_or(false)
}

/// From the warp-core hook (before the warp runs): a warp of this game's player began (`alive` = not a
/// death respawn). Its destination is already in GameMan: sent to the other games with the trip.
/// 2026-12-07b (docs/plans/2026-12-07b/03): a death warp is never a living trip, whatever the HP reads (the hook passes
/// `alive` = false for a death restart's go-home; the host's story move is sent by follow_host after its load).
pub fn on_warp_requested(alive: bool, caller: usize) {
    if !alive || FOLLOWING.swap(false, Ordering::Relaxed) {
        return;
    }
    second_load_check(caller);
    let Some(lobby) = in_session() else { return };
    if !crate::solo_rules::live_follow_travel() {
        return;
    }
    // A pseudo-multiplayer fight's warps: each game makes its own (docs/PORT-2.7.2.0.md item 59).
    if crate::pseudo_multi::ceremony_on() {
        log::info!("travel: a pseudo-multiplayer fight's warp — not offered");
        return;
    }
    let base = BASE.load(Ordering::Relaxed);
    let gm = if base == 0 { 0 } else { peek::<usize>(base + GAME_MAN_OFFSET) };
    if gm < 0x10000 {
        return;
    }
    let vals: Vec<String> = WARP_FIELDS
        .iter()
        .map(|(off, size)| if *size == 1 { u32::from(peek::<u8>(gm + off)) } else { peek::<u32>(gm + off) })
        .map(|v| format!("{v:x}"))
        .collect();
    // A fast travel is offered ("T"); any other warp of the host is taken along ("A").
    let auto = lobby == LobbyState::Host && caller != GRACE_TRIP_CALLER && crate::solo_rules::live_follow_host_warps();
    let who = format!("{}|{}|{}", crate::flag_sync::own_name(), if auto { "A" } else { "T" }, vals.join("|"));
    log::info!(
        "travel: this player started a trip (caller rva {caller:#x}, target block {:#x}) — {}",
        peek::<u32>(gm + 0x14),
        if auto { "the guests come along" } else { "offering the others to follow" }
    );
    crate::progress::report(KIND_TRAVEL_START, 0, who);
    crate::net_trace::detail_for(30, "this player started a trip");
}

/// From flag_sync's receiver: the partner began a trip.
pub fn offer_start(from: u64, who: &str) {
    crate::net_trace::detail_for(30, "another player started a trip");
    let mut parts = who.split('|');
    let name = parts.next().unwrap_or("Your partner").to_string();
    let auto = match parts.next() {
        Some("T") => false,
        Some("A") => true,
        _ => {
            log::warn!("travel: a trip start without its destination ({name})");
            return;
        }
    };
    let vals: Vec<u32> = parts.filter_map(|v| u32::from_str_radix(v, 16).ok()).collect();
    let Ok(target) = <[u32; 17]>::try_from(vals) else {
        log::warn!("travel: a trip start with an unreadable destination ({name})");
        return;
    };
    let place = grace_name(&target);
    log::info!(
        "travel: {name} started a trip to {}{}",
        place.as_deref().unwrap_or("a place that is not a grace"),
        if auto { " (the host's warp: taken along)" } else { "" }
    );
    // A held death follows the traveller once it has arrived (follow_host); a dead player is never offered the trip.
    crate::follow_host::trip_started(from, target[0]);
    if crate::solo_rules::player_alive() != Some(true) {
        log::info!("travel: this player is dead — no follow offer (its respawn follows {name} instead)");
        return;
    }
    if auto && crate::solo_rules::live_follow_host_warps() && in_session() == Some(LobbyState::Client) {
        let wait = follow_wait(crate::flag_sync::since_flag_from(from));
        if wait == AUTO_DELAY_SCRIPTED {
            log::info!("travel: {name}'s flags changed here just before its trip — waiting {wait:?} for this game's own copy of the script");
        }
        let offer = Offer { name, place, target, at: Instant::now(), reminded: 0, dialog: Dialog::Off };
        if let Ok(mut a) = AUTO.lock() {
            *a = Some((offer, Instant::now(), crate::world_load::seq(), wait));
        }
        return;
    }
    let use_dialog = crate::solo_rules::live_prompt_icons() && DIALOG_READY.load(Ordering::Relaxed);
    let dialog = if use_dialog { Dialog::Wanted } else { Dialog::Off };
    if let Ok(mut o) = OFFER.lock() {
        // A dialog still up for an older offer is replaced.
        if o.as_ref().is_some_and(|old| matches!(old.dialog, Dialog::Asked { .. })) {
            close_dialog(popup_menu());
        }
        *o = Some(Offer { name: name.clone(), place: place.clone(), target, at: Instant::now(), reminded: 0, dialog });
    }
    // A Use button already held when the prompt appears must be let go first (a fresh press follows).
    KEY_DOWN.store(true, Ordering::Relaxed);
    if !use_dialog {
        crate::coop_messages::show(&prompt_text(&name, place.as_deref()));
    }
}

/// Whether the Use button is down. The game's own "Event Action" input: the in-game pad
/// (`FD4PadManager`'s `CSInGamePad_UserInput1`) checked through the player's key assignment, keyboard and
/// controller alike; the game itself ignores input while its window is in the background. Only if the
/// pad manager cannot be read: the default bindings, keyboard E or an XInput pad's Y.
pub(crate) fn use_button_down() -> bool {
    use eldenring::cs::UserInputKey;
    use eldenring::fd4::FD4PadManager;
    let game = crate::sdk::with_instance::<FD4PadManager, _>(|pads| {
        pads.get_in_game_pad().map(|pad| pad.superclass().poll_digital_input(UserInputKey::EventAction))
    })
    .flatten();
    if let Some(down) = game {
        return down;
    }
    if !PAD_FALLBACK_LOGGED.swap(true, Ordering::Relaxed) {
        log::warn!("travel: the game's in-game pad was not found; the follow prompt uses E / Y");
    }
    // SAFETY: a plain Win32 key-state query.
    let key = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(FOLLOW_KEY) } as u16 & 0x8000 != 0;
    if key && crate::features::session_actions::this_game_in_front() {
        return true;
    }
    use windows::Win32::UI::Input::XboxController::{XINPUT_STATE, XInputGetState};
    (0..4).any(|pad| {
        let mut state = XINPUT_STATE::default();
        // SAFETY: XInputGetState writes the pad's state into our local struct.
        let ok = unsafe { XInputGetState(pad, &mut state) } == 0;
        ok && state.Gamepad.wButtons.0 & PAD_Y != 0
    })
}

/// Every frame on the game thread.
pub fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(follow_key));
    let _ = catch_unwind(AssertUnwindSafe(auto_follow));
    let _ = catch_unwind(AssertUnwindSafe(trip_tick));
    let _ = catch_unwind(AssertUnwindSafe(arrival_tick));
}

/// From flag_sync's setter (inside the game's flag write; nothing is called here): this guest's talk set 104 or
/// 11109786 in another's world. One trip per talk.
pub(crate) fn queue_roundtable_trip(id: u32, world: u8) {
    let now = Instant::now();
    let Ok(mut yes) = TRIP_YES.try_lock() else { return };
    let queued = yes.is_some_and(|t| now.saturating_duration_since(t) < TRIP_ONE_TALK);
    if roundtable::guest_yes(world, true, true, false, false, queued) != Yes::Trip {
        return;
    }
    *yes = Some(now);
    drop(yes);
    if let Ok(mut t) = TRIP.try_lock() {
        *t = Some((now, id));
    }
    log::info!("roundtable: Melina's yes on this guest - trip queued (flag {id})");
}

/// A queued trip: made within [`TRIP_WITHIN`] when this guest can travel, else refused with a message.
fn trip_tick() {
    let Ok(mut guard) = TRIP.try_lock() else { return };
    let Some((at, _)) = *guard else { return };
    let age = at.elapsed();
    if age < TRIP_SETTLE {
        return;
    }
    let lobby = in_session();
    let decision = roundtable::guest_yes(
        crate::flag_sync::world_type_now(),
        lobby.is_some(),
        crate::solo_rules::player_alive() == Some(true),
        !player_in_world(),
        crate::cutscene_watch::playing(),
        false,
    );
    let busy = if FOLLOWING.load(Ordering::Relaxed) {
        Some("a follow is under way")
    } else if AUTO.try_lock().map(|a| a.is_some()).unwrap_or(true) {
        Some("the host's trip is being taken along")
    } else if OFFER.try_lock().map(|o| o.as_ref().is_some_and(|o| matches!(o.dialog, Dialog::Asked { .. }))).unwrap_or(true) {
        Some("the follow dialog is up")
    } else {
        None
    };
    let why = match (decision, busy) {
        (Yes::Ignore, _) => Some("not in another player's world"),
        (Yes::Refuse(why), _) | (Yes::Trip, Some(why)) => {
            if age < TRIP_WITHIN {
                return;
            }
            Some(why)
        }
        (Yes::Trip, None) => None,
    };
    *guard = None;
    drop(guard);
    if !crate::solo_rules::live_roundtable_trip() {
        return;
    }
    let why = why.or_else(|| (!make_trip()).then_some("the game's warp entry differs"));
    if let Some(why) = why {
        log::info!("roundtable: Melina's yes on this guest - refused: {why}");
        crate::coop_messages::show(&format!("Melina's trip: can't travel right now ({why})"));
    }
}

/// This guest's own trip to the Roundtable Hold, as event 945's WarpPlayer makes it. False: a function differs.
fn make_trip() -> bool {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0
        || !code_reads(base + TRIP_WARP_OFFSET, &TRIP_WARP_PROLOGUE)
        || !code_reads(base + TRIP_POPUP_OFFSET, &TRIP_POPUP_PROLOGUE)
        || !entry_ok(base + WARP_CORE_OFFSET, &WARP_CORE_PROLOGUE)
        || !code_reads(base + TARGET_BLOCK_OFFSET, &TARGET_BLOCK_PROLOGUE)
        || peek::<usize>(base + GAME_MAN_OFFSET) < 0x10000
    {
        log::warn!("travel: the WarpPlayer entry or its helpers do not read as expected; no Roundtable trip");
        return false;
    }
    let [area, block, region, index] = roundtable::TRIP_MAP;
    let entity = roundtable::TRIP_ENTITY as i32;
    // SAFETY: the byte-checked WarpPlayer entry `(area, block, region, index, &entity)` on the game thread from this
    // module's frame tick (it writes GameMan's warp-target fields through the game's own setters and calls the warp
    // core, whose hooks see the entry's own return address), then the popup id setter (one GameMan field), as event
    // 945's WarpPlayer case calls them.
    unsafe {
        std::mem::transmute::<usize, extern "win64" fn(u32, u32, u32, u32, *const i32) -> u8>(base + TRIP_WARP_OFFSET)(
            u32::from(area),
            u32::from(block),
            u32::from(region),
            u32::from(index),
            &entity,
        );
        std::mem::transmute::<usize, extern "win64" fn(u32)>(base + TRIP_POPUP_OFFSET)(roundtable::TRIP_POPUP);
    }
    if let Ok(mut m) = TRIP_MADE.lock() {
        *m = Some(Instant::now());
    }
    log::info!(
        "roundtable: Melina's yes on this guest - trip made (block {:#010x} entity {}; the warp core returns at rva {:#x})",
        roundtable::ROUNDTABLE_BLOCK,
        roundtable::TRIP_ENTITY,
        roundtable::TRIP_CORE_RET_RVA
    );
    true
}

/// After each completed load: a guest in another's world that arrived in the Roundtable Hold gets the game's own
/// arrival state in its own save. Checked every frame for up to [`roundtable::ARRIVAL_WINDOW`] after the load's first
/// in-world frame (spec 2026-12-08/08: build 24 checked that first frame only, probably before the block id updated);
/// a guest whose own trip or followed trip went there and is not there by then logs the block it saw. The retry is what
/// first lets the arrival writes run in play: live switch `roundtable_arrival_wait` (off: build 24's single check).
fn arrival_tick() {
    let load = crate::world_load::seq();
    if ARRIVAL_LOAD.load(Ordering::Relaxed) == load || !player_in_world() {
        return;
    }
    if !crate::solo_rules::live_roundtable_trip() || in_session().is_none() {
        ARRIVAL_LOAD.store(load, Ordering::Relaxed);
        return;
    }
    let first = {
        let Ok(mut f) = ARRIVAL_FIRST.lock() else { return };
        match *f {
            Some((l, at)) if l == load => at,
            _ => {
                let now = Instant::now();
                *f = Some((load, now));
                now
            }
        }
    };
    let block = crate::boss_rules::own_block();
    let world = crate::flag_sync::world_type_now();
    let wait = crate::solo_rules::live_roundtable_arrival_wait();
    match roundtable::arrival_check(roundtable::arrived(block, world), first.elapsed(), wait) {
        roundtable::ArrivalCheck::Wait => return,
        roundtable::ArrivalCheck::NotHere => {
            ARRIVAL_LOAD.store(load, Ordering::Relaxed);
            // Only a load meant to reach the Roundtable (review fix: ordinary loads never use up the cap).
            let own_trip = TRIP_MADE.lock().ok().and_then(|m| *m).is_some_and(|t| t.elapsed() < TRIP_ARRIVAL);
            let followed = LAST_FOLLOW
                .lock()
                .ok()
                .and_then(|l| *l)
                .is_some_and(|(t, b)| b == roundtable::ROUNDTABLE_BLOCK && t.elapsed() < TRIP_ARRIVAL);
            if wait
                && roundtable::no_arrival_logged(world, own_trip, followed)
                && crate::door_watch::take_line(&NO_ARRIVAL_LINES, NO_ARRIVAL_LINE_MAX, "roundtable: no-arrival lines")
            {
                let seen = block.map_or_else(|| "none".to_string(), |b| format!("{b:#x}"));
                log::info!("roundtable: no arrival: block {seen} ({:.1} s after the load)", first.elapsed().as_secs_f32());
            }
            return;
        }
        roundtable::ArrivalCheck::Arrived => ARRIVAL_LOAD.store(load, Ordering::Relaxed),
    }
    let own = TRIP_MADE.lock().ok().and_then(|m| *m).is_some_and(|t| t.elapsed() < TRIP_ARRIVAL);
    let missed: Vec<String> = roundtable::ARRIVAL_WRITES
        .iter()
        .filter(|(id, on)| !crate::flag_sync::home_write(*id, *on))
        .map(|(id, _)| id.to_string())
        .collect();
    let tail = if missed.is_empty() { String::new() } else { format!(" (not read back: {})", missed.join(", ")) };
    log::info!(
        "roundtable: arrived at m11_10 ({}) - own save 104/105/945 on, 11109786 off written{tail}",
        if own { "own trip" } else { "following" }
    );
}

/// A host's trip that is not a fast travel: a living guest takes it [`AUTO_DELAY`] after it began, once no cutscene
/// of its own is playing. Dropped when this game loaded by itself meanwhile (the same script moved it), when this
/// player died, or after [`AUTO_WAIT`].
fn auto_follow() {
    let Ok(mut guard) = AUTO.lock() else { return };
    let Some((_, at, load, wait)) = guard.as_ref() else { return };
    if at.elapsed() < *wait {
        return;
    }
    let why = if crate::world_load::seq() != *load || !player_in_world() {
        Some("this game loaded or moved by itself meanwhile")
    } else if crate::solo_rules::player_alive() != Some(true) {
        Some("this player is dead")
    } else if !crate::solo_rules::live_follow_host_warps() || !crate::solo_rules::live_follow_travel() {
        Some("follow_host_warps or follow_travel was switched off")
    } else if at.elapsed() > AUTO_WAIT {
        Some("a cutscene of this game's own was still playing")
    } else if crate::cutscene_watch::playing() || crate::boss_rules::held() {
        return;
    } else {
        None
    };
    let Some((offer, _, _, _)) = guard.take() else { return };
    drop(guard);
    if let Some(why) = why {
        log::info!("travel: {}'s warp is not taken along: {why}", offer.name);
        return;
    }
    let Some(lobby) = in_session() else { return };
    log::info!("travel: taking the host's warp along ({})", offer.name);
    follow(&offer, lobby);
}

/// follow_host: warp this (living) guest to a place another player was moved to without a load (a cutscene), through
/// the game's home slots — the way the game's own trip home places a player: both slots and their flags (the return
/// target and the start position resolver read them), the target block through its setter, a guest's
/// stay-in-the-host's-world steps, then the warp core.
pub(crate) fn warp_to_place(name: &str, spot: &crate::respawn_target::Spot) -> bool {
    let base = BASE.load(Ordering::Relaxed);
    let checks = [
        (base + TARGET_BLOCK_OFFSET, &TARGET_BLOCK_PROLOGUE[..]),
        (base + WARP_CORE_OFFSET, &WARP_CORE_PROLOGUE[..]),
        (base + SET_REENTRY_OFFSET, &SET_REENTRY_PROLOGUE[..]),
        (base + SEND_WARPING_OFFSET, &SEND_WARPING_PROLOGUE[..]),
    ];
    if let Some((site, _)) = checks.iter().find(|(site, bytes)| !entry_ok(*site, bytes)) {
        log::warn!("travel: a warp function at {site:#x} does not read as expected; not following {name}");
        return false;
    }
    let gm = peek::<usize>(base + GAME_MAN_OFFSET);
    let manager = crate::sdk::with_instance::<CSSessionManager, _>(|s| s as *const CSSessionManager as usize);
    let (Some(manager), Some(lobby)) = (manager, in_session()) else { return false };
    if base == 0 || gm < 0x10000 || !crate::respawn_target::point_reload_at(gm, spot) {
        return false;
    }
    log::info!(
        "travel: warping to {name}'s place now: block {:#x} ({:.1}, {:.1}, {:.1})",
        spot.block, spot.pos[0], spot.pos[1], spot.pos[2]
    );
    FOLLOWING.store(true, Ordering::Relaxed);
    let mut slot = 0u32;
    // SAFETY: byte-checked game functions and GameMan's slot fields just written, on the game thread.
    unsafe {
        if lobby == LobbyState::Client && peek::<u32>(manager + 0x10) == 6 {
            std::mem::transmute::<usize, extern "win64" fn(usize, u8)>(base + SET_REENTRY_OFFSET)(manager, 0);
            let mut scratch = [0u8; 16];
            std::mem::transmute::<usize, extern "win64" fn(*mut u8, u8)>(base + SEND_WARPING_OFFSET)(scratch.as_mut_ptr(), 1);
        }
        std::mem::transmute::<usize, extern "win64" fn(*mut u32, *const u32)>(base + TARGET_BLOCK_OFFSET)(&mut slot, &spot.block);
        std::mem::transmute::<usize, extern "win64" fn() -> u32>(base + WARP_CORE_OFFSET)();
    }
    crate::coop_messages::show(&format!("Following {name}"));
    true
}

fn follow_key() {
    // Only while a prompt is up: drop an expired one first (no key polling otherwise).
    let Ok(mut guard) = OFFER.lock() else { return };
    let mut over = guard.as_ref().is_some_and(|o| o.at.elapsed().as_millis() > OFFER_MILLIS);
    // This game's own player left the world (its own warp or load), or died: the offer is over.
    if guard.is_some() && !over && !player_in_world() {
        log::info!("travel: this player is loading or warping itself — the follow offer is dropped");
        over = true;
    }
    if over
        && let Some(o) = guard.take()
        && matches!(o.dialog, Dialog::Asked { .. })
    {
        close_dialog(popup_menu());
    }
    if guard.is_none() {
        KEY_DOWN.store(false, Ordering::Relaxed);
        return;
    }
    // The game's own dialog: open it, wait for it, read the answer once it closes.
    let dialog = guard.as_ref().map(|o| o.dialog).unwrap_or(Dialog::Off);
    match dialog {
        Dialog::Wanted => {
            let Some(o) = guard.as_mut() else { return };
            if open_dialog(&o.name, o.place.as_deref()) {
                o.dialog = Dialog::Asked { at: Instant::now(), seen: false };
            } else {
                log::info!("travel: the follow dialog could not be opened (another dialog is up?) — the message is used");
                o.dialog = Dialog::Off;
                crate::coop_messages::show(&prompt_text(&o.name, o.place.as_deref()));
            }
            return;
        }
        Dialog::Asked { at, seen } => {
            let popup = popup_menu();
            let up = popup >= 0x10000 && dialog_up(popup);
            let Some(o) = guard.as_mut() else { return };
            if up {
                if !seen {
                    o.dialog = Dialog::Asked { at, seen: true };
                    log::info!("travel: the follow dialog is on screen");
                }
                return;
            }
            if !seen {
                if at.elapsed().as_millis() > DIALOG_SHOW_MILLIS {
                    log::info!("travel: the follow dialog never showed — the message is used");
                    o.dialog = Dialog::Off;
                    crate::coop_messages::show(&prompt_text(&o.name, o.place.as_deref()));
                }
                return;
            }
            let answer = peek::<i32>(popup + 0x1a0);
            let Some(offer) = guard.take() else { return };
            drop(guard);
            if answer != 1 {
                log::info!("travel: the follow dialog was answered {answer} (not Yes) — not following");
                return;
            }
            log::info!("travel: the follow dialog was answered Yes");
            let Some(lobby) = in_session() else { return };
            if crate::solo_rules::live_follow_travel() && player_in_world() && crate::solo_rules::player_alive() == Some(true) {
                follow(&offer, lobby);
            }
            return;
        }
        Dialog::Off => {}
    }
    if let Some(o) = guard.as_mut() {
        let due = (o.reminded as u128 + 1) * OFFER_REMIND_MILLIS;
        if o.at.elapsed().as_millis() >= due {
            o.reminded += 1;
            crate::coop_messages::show(&prompt_text(&o.name, o.place.as_deref()));
        }
    }
    let down = use_button_down();
    let was = KEY_DOWN.swap(down, Ordering::Relaxed);
    if !down || was {
        return;
    }
    let Some(offer) = guard.take() else { return };
    drop(guard);
    let Some(lobby) = in_session() else { return };
    if !crate::solo_rules::live_follow_travel() || !player_in_world() || crate::solo_rules::player_alive() != Some(true) {
        return;
    }
    follow(&offer, lobby);
}

/// Start this player's trip to the traveller's destination now.
fn follow(offer: &Offer, lobby: LobbyState) {
    let base = BASE.load(Ordering::Relaxed);
    let checks = [
        (base + TARGET_BLOCK_OFFSET, &TARGET_BLOCK_PROLOGUE[..]),
        (base + WARP_CORE_OFFSET, &WARP_CORE_PROLOGUE[..]),
        (base + SET_REENTRY_OFFSET, &SET_REENTRY_PROLOGUE[..]),
        (base + SEND_WARPING_OFFSET, &SEND_WARPING_PROLOGUE[..]),
    ];
    if let Some((site, _)) = checks.iter().find(|(site, bytes)| !entry_ok(*site, bytes)) {
        log::warn!("travel: a follow function at {site:#x} does not read as expected; not following");
        return;
    }
    let gm = peek::<usize>(base + GAME_MAN_OFFSET);
    let manager = crate::sdk::with_instance::<CSSessionManager, _>(|s| s as *const CSSessionManager as usize);
    let (Some(manager), true) = (manager, base != 0 && gm >= 0x10000) else { return };
    let block = offer.target[0];
    log::info!("travel: following {} now (target block {block:#x})", offer.name);
    FOLLOWING.store(true, Ordering::Relaxed);
    if let Ok(mut l) = LAST_FOLLOW.lock() {
        *l = Some((Instant::now(), block));
    }
    let mut slot = 0u32;
    // SAFETY: byte-checked game functions and GameMan's own warp-target fields (the values the traveller's
    // game wrote for this same trip), on the game thread.
    unsafe {
        if lobby == LobbyState::Client && peek::<u32>(manager + 0x10) == 6 {
            std::mem::transmute::<usize, extern "win64" fn(usize, u8)>(base + SET_REENTRY_OFFSET)(manager, 0);
            let mut scratch = [0u8; 16];
            std::mem::transmute::<usize, extern "win64" fn(*mut u8, u8)>(base + SEND_WARPING_OFFSET)(scratch.as_mut_ptr(), 1);
        }
        std::mem::transmute::<usize, extern "win64" fn(*mut u32, *const u32)>(base + TARGET_BLOCK_OFFSET)(&mut slot, &block);
        for ((off, size), value) in WARP_FIELDS.iter().zip(offer.target).skip(1) {
            if *size == 1 {
                ((gm + off) as *mut u8).write_volatile(value as u8);
            } else {
                ((gm + off) as *mut u32).write_volatile(value);
            }
        }
        std::mem::transmute::<usize, extern "win64" fn() -> u32>(base + WARP_CORE_OFFSET)();
    }
    crate::coop_messages::show(&format!("Following {}", offer.name));
}

/// A warp of this game's own, soon after it followed the host to the same map: a second load (this game's copy of the
/// script came later than the wait). Logged so a test names the script's trip; nothing is changed. The player's own trip on the
/// map is no such load (spec 2026-12-28/11).
fn second_load_check(caller: usize) {
    let Some((at, block)) = LAST_FOLLOW.lock().ok().and_then(|l| *l) else { return };
    let base = BASE.load(Ordering::Relaxed);
    let gm = if base == 0 { 0 } else { peek::<usize>(base + GAME_MAN_OFFSET) };
    if gm >= 0x10000 && second_load(caller, at.elapsed(), peek::<u32>(gm + 0x14) == block) {
        log::warn!(
            "travel: this game warps to block {block:#x} by itself {:.1} s after following the host there — a second load",
            at.elapsed().as_secs_f32()
        );
    }
}

/// Whether a warp that begins `since` after this game followed the host is a script's second load (pure).
fn second_load(caller: usize, since: std::time::Duration, same_block: bool) -> bool {
    caller != GRACE_TRIP_CALLER && same_block && since <= SECOND_LOAD_WINDOW
}

/// How long a living guest waits before it takes the host's trip along: longer when the host's flags were applied
/// here within [`SCRIPT_LINK`] (this game's copy of the same script may move it by itself).
fn follow_wait(since_host_flag: Option<std::time::Duration>) -> std::time::Duration {
    if since_host_flag.is_some_and(|t| t <= SCRIPT_LINK) { AUTO_DELAY_SCRIPTED } else { AUTO_DELAY }
}

#[cfg(test)]
mod follow_wait_tests {
    use super::*;
    use std::time::Duration;

    /// Live 2026-12-10: two trips of the player's own on the map, to the grace it stood at, were called a second load.
    #[test]
    fn a_map_trip_is_no_second_load() {
        let soon = Duration::from_secs(5);
        assert!(!second_load(GRACE_TRIP_CALLER, soon, true));
        assert!(second_load(0x59_0000, soon, true));
        assert!(!second_load(0x59_0000, soon, false), "another place");
        assert!(!second_load(0x59_0000, SECOND_LOAD_WINDOW + Duration::from_secs(1), true));
    }

    #[test]
    fn a_trip_right_after_the_hosts_flags_waits_for_this_games_own_script() {
        assert_eq!(follow_wait(None), AUTO_DELAY);
        assert_eq!(follow_wait(Some(Duration::from_secs(2))), AUTO_DELAY_SCRIPTED);
        assert_eq!(follow_wait(Some(SCRIPT_LINK)), AUTO_DELAY_SCRIPTED);
        assert_eq!(follow_wait(Some(Duration::from_secs(60))), AUTO_DELAY);
    }
}
