//! Spirit Ashes in a session (docs/plans/2026-12-08/06-spirit-ashes-in-co-op.md, PORT item 148; owner: "The host and
//! guest was also unable to use spirit summons. It was grayed out."). Host-enforced master toggle
//! `gameplay.allow_summons` (synced in the shared settings, on by default); live switches `spirit_stones` and
//! `spirit_slots`.
//!
//! ## What greys the bell (static, 2.7.2.0, in our own words)
//! The goods check marks the Spirit Calling Bell usable only while BuddyMan's summon state is not -1. With no spirit out
//! that state needs a stone set in BuddyMan+0x38 (written only by talk command 122, i.e. a rebirth monument's talk
//! script) and the player holding a SpEffect whose row has stateInfo 373. The monument's script (ESD 2000) asks talk env
//! 234 ("a multiplayer session is on") every round; in build 24 it read 1 in every session (a host alone in its
//! automatic session too), and no stone ever opened.
//!
//! ## What this module does
//! - every frame publishes whether the monuments are open (`allow_summons` and `spirit_stones`);
//! - solo_rules' talk question hook asks [`talk_answer`]: a monument's env 234 reads 0 in a session (decision 1);
//!   other scripts asking env 234 are logged once per ESD id and left as they are;
//! - the stone setter (talk command 122) is hooked: the stone, the time and the running talk's ESD id are noted;
//! - right after the stateInfo-373 test a hook answers yes for a stone a monument set, in a session, once it has
//!   waited 1 s near the stone without the effect ever showing (decision 2; the stone only latches, research 4, so
//!   a monument's "near" answer, env 214 = 1, must have come within 2 s: any monument's, not the last one asked,
//!   review of build 25);
//! - the spawn's session slot (research 1): a guest's answer 255 refuses every spawn; with `spirit_slots` a guest
//!   gets its own slot 1-5 from the host (progress kind 69, sticky while the guest stays, a freed slot cools 10 s;
//!   review of build 25: every game agrees on it), so each player's spirits fill its own 10 entries and two players'
//!   spirits never meet in one entry (decisions 4 and 5 as built). An older host sends no slot: the guest then ranks
//!   itself among the guests by Steam id once the member list has been stable 5 s;
//! - the own summon request is logged with the room in this game's own block, and the spirits it really spawned;
//! - probes: the bell state on change (the game's summon state asked only in the world, with an active player and a
//!   wired SpEffect module, and only when a cheap field changed or every 2 s while a stone is set), the SpEffect rows
//!   with stateInfo 373 once, the env 234 landmark (the global fallback, not applied).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState, SoloParamRepository, SpEffectParam};
use ilhook::x64::{CallbackOption, HookFlags, Registers};
use unseamless_core::spirits;
use unseamless_core::util::Latch;

use crate::feature::{Feature, Tick};

const SUMMONS_WCM_OFFSET: usize = 0x1_43d6_d018 - 0x1_4000_0000;
/// The stone setter `(BuddyMan, entity)`, called only by talk command 122. ilhook moves its first 19 bytes (the
/// frame set-up up to the frame marker store), all checked.
const STONE_SET_OFFSET: usize = 0x1_404b_8130 - 0x1_4000_0000;
const STONE_SET_PROLOGUE: [u8; 19] =
    [0x48, 0x8B, 0xC4, 0x89, 0x50, 0x10, 0x57, 0x48, 0x83, 0xEC, 0x60, 0x48, 0xC7, 0x40, 0xC8, 0xFE, 0xFF, 0xFF, 0xFF];
/// The stateInfo-373 test inside the summon state (the unique landmark, research 7): the argument load, the test call
/// and what follows it. The hook sits at +0x11 (right after the call): ilhook moves the 14 bytes from there (the result
/// test, two short branches it relocates and the stone reads); the guard covers all of them.
const STATE_373_OFFSET: usize = 0x1_404b_743c - 0x1_4000_0000;
const STATE_373_PROLOGUE: [u8; 32] = [
    0xBA, 0x75, 0x01, 0x00, 0x00, 0x48, 0x8B, 0x88, 0x78, 0x01, 0x00, 0x00, 0xE8, 0x03, 0x30, 0x04, 0x00, 0x84, 0xC0, 0x74,
    0x10, 0x8B, 0x43, 0x38, 0x85, 0xC0, 0x74, 0x09, 0x3B, 0x43, 0x3C, 0x74,
];
const STATE_373_HOOK_AT: usize = 0x11;
/// The same test as a landmark (research 7: unique in the executable), resolved at install and compared with the fixed
/// site.
const STATE_373_SITE: &[pelite::pattern::Atom] = pelite::pattern!("BA 75 01 00 00 48 8B 88 78 01 00 00 E8 ? ? ? ? 84 C0 74 10");
/// The own summon request `(BuddyMan, summon SpEffect id) -> bool` (its one caller is the item use). ilhook moves its
/// first 15 bytes (two register saves, a push and the stack reserve), all checked.
const SUMMON_REQUEST_OFFSET: usize = 0x1_404b_8690 - 0x1_4000_0000;
const SUMMON_REQUEST_PROLOGUE: [u8; 15] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x10, 0x57, 0x48, 0x83, 0xEC, 0x20];
/// The spawn's session slot: the call of the slot getter (its only caller), the "below 6" test, its branch and the
/// next load. The hook sits at +5 (right after the call): ilhook moves the 15 bytes from there (the branch relocated);
/// nothing in the spawn jumps into them.
const SPAWN_SLOT_OFFSET: usize = 0x1_404b_b580 - 0x1_4000_0000;
const SPAWN_SLOT_PROLOGUE: [u8; 20] =
    [0xE8, 0xEB, 0x52, 0x7F, 0x00, 0x3C, 0x06, 0x0F, 0x83, 0x92, 0x04, 0x00, 0x00, 0x45, 0x8B, 0x8F, 0xBC, 0x00, 0x00, 0x00];
const SPAWN_SLOT_HOOK_AT: usize = 5;
/// The summon state `(BuddyMan, goods or -1) -> -1 | 0 | 1 | 2` (called for the bell-state line only).
const BUDDY_STATE_OFFSET: usize = 0x1_404b_73d0 - 0x1_4000_0000;
const BUDDY_STATE_PROLOGUE: [u8; 15] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x10, 0x57, 0x48, 0x83, 0xEC, 0x20];
/// The "holds a SpEffect whose row has stateInfo N" test `(player's SpEffect module, N) -> bool` (a leaf).
const STATE_INFO_TEST_OFFSET: usize = 0x1_404f_a450 - 0x1_4000_0000;
const STATE_INFO_TEST_PROLOGUE: [u8; 14] = [0x44, 0x0F, 0xB7, 0xD2, 0x48, 0xB8, 0x89, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88];
/// Research 7: env 234's case (`mov rcx,rax; call <session on>; jmp`), unique; the global fallback would replace the
/// call (offset 3) with "answer 0" like env 52 and env 235. Not applied in build 25: only resolved and logged.
const ENV234_SITE: &[pelite::pattern::Atom] = pelite::pattern!("48 8B C8 E8 AD 04 00 00 E9 F3 CF FF FF");

const STATE_INFO_STONE: u32 = 373;
const LINES_MAX: u32 = 200;
const LEARNED_MAX: usize = 8;
const ASKED_MAX: usize = 32;
const REQUEST_WATCH: Duration = Duration::from_secs(3);

static BASE: AtomicUsize = AtomicUsize::new(0);
static HOOKED: AtomicBool = AtomicBool::new(false);
static CALLS_OK: AtomicBool = AtomicBool::new(false);
/// `allow_summons` and `spirit_stones`, as of this frame.
static STONES_OPEN: AtomicBool = AtomicBool::new(false);
static SESSION: AtomicBool = AtomicBool::new(false);
/// Monument talk ESD ids learned from their questions (0 = empty slot).
static LEARNED: [AtomicU32; LEARNED_MAX] = [const { AtomicU32::new(0) }; LEARNED_MAX];
/// ESD ids that asked env 234 and were left vanilla (logged once each).
static ASKED_234: Mutex<Vec<i32>> = Mutex::new(Vec::new());
static REWRITES: AtomicU32 = AtomicU32::new(0);
/// When a monument's script last answered "near" (env 214 = 1). Any monument's: several monuments' scripts ask in the
/// same round with different answers, so a last-asked answer would be the wrong monument's (review of build 25).
static NEAR_AT: Mutex<Option<Instant>> = Mutex::new(None);

/// The stone the setter was last given, by whom and when.
#[derive(Clone, Copy, Debug)]
struct Stone {
    entity: i32,
    was: i32,
    esd: Option<i32>,
    at: Instant,
}
static STONE: Mutex<Option<Stone>> = Mutex::new(None);
static STONE_NEW: AtomicBool = AtomicBool::new(false);
/// The effect was seen with the current stone (vanilla handles it then).
static SEEN_373: AtomicBool = AtomicBool::new(false);
/// The 373 answer, decided each frame for the stone in [`ANSWER_STONE`].
static ANSWER_373: AtomicBool = AtomicBool::new(false);
static ANSWER_STONE: AtomicI32 = AtomicI32::new(0);
static ANSWERED_373: AtomicBool = AtomicBool::new(false);

/// This guest's spawn slot (0 = none), and the last answer the spawn hook changed (from, to; 0xFFFF = none).
static GUEST_SLOT: AtomicU8 = AtomicU8::new(0);
static SLOT_CHANGED: AtomicU32 = AtomicU32::new(0xFFFF);
/// The host's slot word for this guest (0 = none yet).
static HOST_SLOT: AtomicU8 = AtomicU8::new(0);
/// Progress kind 69 (build 25, review of spec 06): the host's spirit slot for one guest (id = the guest's Steam id
/// folded to 32 bits, who = the slot number). A build 24 game logs it as an unknown kind and ignores it.
pub(crate) const KIND_SPIRIT_SLOT: u8 = 69;
const SLOT_SEND_EVERY: Duration = Duration::from_secs(5);
/// The bell's game calls are asked again this often while a stone is set and no cheap field changed.
const BELL_ASK_EVERY: Duration = Duration::from_secs(2);

/// The last own summon request (summon SpEffect id, when, own spirits then).
static REQUEST: Mutex<Option<(i32, Instant, usize)>> = Mutex::new(None);
static LINES: AtomicU32 = AtomicU32::new(0);
static PARAMS_DONE: AtomicBool = AtomicBool::new(false);

fn peek<T: Copy + Default>(addr: usize) -> T {
    crate::patch::field::<T>(addr, 0)
}

fn line(text: impl FnOnce() -> String) {
    if LINES.fetch_add(1, Ordering::Relaxed) < LINES_MAX {
        log::info!("summons: {}", text());
    }
}

fn learned() -> Vec<u32> {
    LEARNED.iter().map(|s| s.load(Ordering::Relaxed)).filter(|&v| v != 0).collect()
}

/// Whether a talk ESD id is a rebirth monument's (the seed 2000, or learned from its questions).
pub(crate) fn is_stone_esd(id: u32) -> bool {
    spirits::is_stone_esd(id, &learned())
}

fn learn(id: u32) {
    if id == 0 || is_stone_esd(id) {
        return;
    }
    for slot in &LEARNED {
        if slot.compare_exchange(0, id, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
            line(|| format!("talk ESD {id} asks a monument's questions (206/207/214): a rebirth monument"));
            return;
        }
    }
}

/// From solo_rules' talk question hook, after the original, in a session with `spirit_stones` on (game thread): the
/// monuments are learned and their "near" answer kept; whether env 234's answer must read 0 (decision 1). `block` names
/// a non-monument script that asks env 234 (its line, once per ESD id).
pub(crate) fn talk_answer(esd: i32, question: u32, answer: i32, block: impl FnOnce() -> Option<u32>) -> bool {
    let Ok(id) = u32::try_from(esd) else { return false };
    if spirits::learns_stone(question) {
        learn(id);
    }
    let stone = is_stone_esd(id);
    if stone
        && question == spirits::NEAR_QUESTION
        && answer != 0
        && let Ok(mut n) = NEAR_AT.try_lock()
    {
        *n = Some(Instant::now());
    }
    if question != spirits::MULTIPLAYER_QUESTION {
        return false;
    }
    let open = STONES_OPEN.load(Ordering::Relaxed);
    if spirits::rewrite_234(true, answer, open, stone).is_some() {
        let n = REWRITES.fetch_add(1, Ordering::Relaxed) + 1;
        if spirits::count_line(n) {
            log::info!("summons: rebirth monument (talk ESD {id}) asked whether a multiplayer session is on: answered no - #{n}");
        }
        return true;
    }
    if !stone && let Ok(mut asked) = ASKED_234.try_lock()
        && !asked.contains(&esd)
        && asked.len() < ASKED_MAX
    {
        asked.push(esd);
        let b = block().map_or_else(|| "?".to_string(), |b| format!("{b:#x}"));
        log::info!("summons: talk ESD {id} block {b} asks env 234 (multiplayer) - answered {answer}, left vanilla");
    }
    false
}

/// From flag_sync's receiver (kind 69): the host's slot word for one guest; this game keeps it when it names it.
pub(crate) fn on_slot(id: u32, who: &str) {
    let Some(own) = crate::steam::self_steam_id() else { return };
    if id != spirits::fold(own) {
        return;
    }
    if let Ok(slot) = who.trim().parse::<u8>()
        && (1..=spirits::MAX_SLOT).contains(&slot)
    {
        HOST_SLOT.store(slot, Ordering::Relaxed);
    }
}

pub(crate) fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let checks: [(&str, usize, &[u8]); 6] = [
        ("stone setter", STONE_SET_OFFSET, &STONE_SET_PROLOGUE),
        ("stateInfo-373 test", STATE_373_OFFSET, &STATE_373_PROLOGUE),
        ("summon request", SUMMON_REQUEST_OFFSET, &SUMMON_REQUEST_PROLOGUE),
        ("spawn slot", SPAWN_SLOT_OFFSET, &SPAWN_SLOT_PROLOGUE),
        ("summon state", BUDDY_STATE_OFFSET, &BUDDY_STATE_PROLOGUE),
        ("stateInfo test", STATE_INFO_TEST_OFFSET, &STATE_INFO_TEST_PROLOGUE),
    ];
    for (name, off, bytes) in checks {
        if !crate::patch::code_matches(base + off, bytes) {
            log::warn!("summons: the {name} at {:#x} does not read as expected; the spirit hooks are off", base + off);
            return;
        }
    }
    CALLS_OK.store(true, Ordering::Relaxed);
    let landmark = crate::patch::resolve_landmark("summons: the stateInfo-373 test", STATE_373_SITE, 0, 0xBA);
    if landmark.map(|s| s as usize) != Some(base + STATE_373_OFFSET) {
        log::warn!("summons: the stateInfo-373 test's landmark is not at its charted site; the spirit hooks are off");
        return;
    }
    match crate::patch::resolve_landmark("summons: env 234 (multiplayer session)", ENV234_SITE, 3, 0xE8) {
        Some(site) => log::info!("summons: env 234's case found at {:#x} (global fallback ready, not applied)", site as usize),
        None => log::warn!("summons: env 234's case not found (the global fallback could not be placed)"),
    }
    // SAFETY (all four): byte-checked sites whose moved bytes are covered by the guards above; the relative branches
    // among them are relocated by ilhook; nothing jumps into them. The bodies run on the game thread and only read
    // game fields, store atomics, and change al where documented.
    unsafe {
        let a = crate::hook::place_jmp_back(
            "summons: STONE_SET_OFFSET",
            base + STONE_SET_OFFSET,
            |regs: *mut Registers| {
                let r = &*regs;
                let _ = catch_unwind(AssertUnwindSafe(|| stone_set(r)));
            },
            CallbackOption::None,
            HookFlags::empty(),
        );
        let b = crate::hook::place_jmp_back(
            "summons: STATE_373_OFFSET",
            base + STATE_373_OFFSET + STATE_373_HOOK_AT,
            |regs: *mut Registers| {
                let _ = catch_unwind(AssertUnwindSafe(|| state_373(regs)));
            },
            CallbackOption::None,
            HookFlags::empty(),
        );
        let c = crate::hook::place_jmp_back(
            "summons: SUMMON_REQUEST_OFFSET",
            base + SUMMON_REQUEST_OFFSET,
            |regs: *mut Registers| {
                let r = &*regs;
                let _ = catch_unwind(AssertUnwindSafe(|| summon_request(r)));
            },
            CallbackOption::None,
            HookFlags::empty(),
        );
        let d = crate::hook::place_jmp_back(
            "summons: SPAWN_SLOT_OFFSET",
            base + SPAWN_SLOT_OFFSET + SPAWN_SLOT_HOOK_AT,
            |regs: *mut Registers| {
                let _ = catch_unwind(AssertUnwindSafe(|| spawn_slot(regs)));
            },
            CallbackOption::None,
            HookFlags::empty(),
        );
        match (a, b, c, d) {
            (Ok(a), Ok(b), Ok(c), Ok(d)) => {
                std::mem::forget(a);
                std::mem::forget(b);
                std::mem::forget(c);
                std::mem::forget(d);
                HOOKED.store(true, Ordering::Relaxed);
                log::info!("summons: stone setter, stateInfo-373 test, summon request and spawn slot hooked");
            }
            (a, b, c, d) => log::warn!(
                "summons: hooking failed (stone setter {:?}, 373 test {:?}, summon request {:?}, spawn slot {:?}); a hook that \
                 went in stays in",
                a.as_ref().err(),
                b.as_ref().err(),
                c.as_ref().err(),
                d.as_ref().err()
            ),
        }
    }
}

/// Talk command 122 sets the stone (game thread, inside the talk command executor).
fn stone_set(r: &Registers) {
    let bm = r.rcx as usize;
    let stone = Stone { entity: r.rdx as i32, was: peek::<i32>(bm + 0x38), esd: crate::flag_sync::talk_esd_running(), at: Instant::now() };
    if let Ok(mut s) = STONE.try_lock() {
        *s = Some(stone);
        SEEN_373.store(false, Ordering::Relaxed);
        ANSWERED_373.store(false, Ordering::Relaxed);
        STONE_NEW.store(true, Ordering::Relaxed);
    }
}

/// Right after the stateInfo-373 test (al = its answer, rbx = BuddyMan).
fn state_373(regs: *mut Registers) {
    // SAFETY: ilhook's saved registers, written back when the hook returns.
    let r = unsafe { &mut *regs };
    if r.rax as u8 != 0 {
        SEEN_373.store(true, Ordering::Relaxed);
        return;
    }
    if !ANSWER_373.load(Ordering::Relaxed) {
        return;
    }
    let bm = r.rbx as usize;
    let (stone, used) = (peek::<i32>(bm + 0x38), peek::<i32>(bm + 0x3c));
    if stone != 0 && stone != used && stone == ANSWER_STONE.load(Ordering::Relaxed) {
        r.rax = (r.rax & !0xff) | 1;
        ANSWERED_373.store(true, Ordering::Relaxed);
    }
}

/// This game's own summon request (the item use; rcx = BuddyMan, edx = the summon SpEffect id).
fn summon_request(r: &Registers) {
    let own = crate::spirit_share::own_now().len();
    if let Ok(mut q) = REQUEST.try_lock() {
        *q = Some((r.rdx as i32, Instant::now(), own));
    }
}

/// Right after the spawn's slot getter (al = the slot; 6 and above refuse the spawn).
fn spawn_slot(regs: *mut Registers) {
    // SAFETY: ilhook's saved registers, written back when the hook returns.
    let r = unsafe { &mut *regs };
    if !crate::solo_rules::live_spirit_slots() {
        return;
    }
    let original = r.rax as u8;
    let guest = Some(GUEST_SLOT.load(Ordering::Relaxed)).filter(|&s| s != 0);
    let slot = spirits::spawn_slot(original, guest);
    if slot != original {
        r.rax = (r.rax & !0xff) | u64::from(slot);
        SLOT_CHANGED.store(u32::from(original) << 8 | u32::from(slot), Ordering::Relaxed);
    }
}

fn wcm() -> usize {
    peek::<usize>(BASE.load(Ordering::Relaxed) + SUMMONS_WCM_OFFSET)
}

/// The lobby state and the session's members (Steam id, is host), out of the SDK's session manager.
fn session_members() -> Option<(LobbyState, Vec<(u64, bool)>)> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        let lobby = crate::session::read(s).lobby_state;
        (lobby, s.players.iter().map(|p| (p.base.steam_id, p.is_host)).collect())
    })
}

/// The spirit set's used entries of one block (None when the set is not readable).
fn block_use(bm: usize, block: std::ops::Range<usize>) -> Option<(usize, usize)> {
    let set = peek::<usize>(bm + 0x30);
    let entries = peek::<usize>(set + 0x18);
    if set < 0x10000 || entries < 0x10000 || !crate::door_watch::readable_always(entries + block.start * 16, block.len() * 16) {
        return None;
    }
    let used = block.clone().filter(|i| peek::<usize>(entries + i * 16) != 0).count();
    Some((used, block.len() - used))
}

/// The bell's inputs, for the line on change.
#[derive(Clone, PartialEq, Debug)]
struct Bell {
    request: i32,
    active: i32,
    stone: i32,
    used: i32,
    b4: u8,
    b5: u8,
    e4: i32,
    has_373: Option<bool>,
    state: Option<i32>,
    lobby: Option<LobbyState>,
}

/// The bell's cheap fields: the game calls are asked again only when these change (or every 2 s with a stone set).
type BellKey = (i32, i32, i32, i32, u8, u8, i32, Option<LobbyState>);

pub struct Summons {
    /// Announce the enable/disable edge once (debug log), not every frame.
    latch: Latch<bool>,
    bell: Latch<Bell>,
    slot: Latch<u8>,
    /// The bell's last cheap fields, its last game answers and when they were asked.
    bell_key: Option<BellKey>,
    bell_asked: Option<(Option<bool>, Option<i32>, Instant)>,
    /// Cross review of build 25: the SpEffect module found readable for (player, module, load): the OS is asked once per
    /// pointer pair per load, not on every 2 s re-ask (the region cache keeps an answer only 1 s).
    bell_module: Option<(usize, usize, u32)>,
    /// Host: the slots given to guests (guest id, slot), slots cooling after a guest left, the last send.
    held: Vec<(u64, u8)>,
    cooling: Vec<(u8, Instant)>,
    slots_sent: Option<Instant>,
    /// Guest: since when this game is a client, the member list and since when it is unchanged, the rank line said.
    client_since: Option<Instant>,
    members_key: Vec<u64>,
    members_since: Option<Instant>,
    rank_said: bool,
}

impl Default for Summons {
    fn default() -> Self {
        Self {
            latch: Latch::new(),
            bell: Latch::new(),
            slot: Latch::new(),
            bell_key: None,
            bell_asked: None,
            bell_module: None,
            held: Vec::new(),
            cooling: Vec::new(),
            slots_sent: None,
            client_since: None,
            members_key: Vec::new(),
            members_since: None,
            rank_said: false,
        }
    }
}

impl Summons {
    pub fn new() -> Self {
        Self::default()
    }

    fn frame(&mut self, enabled: bool) {
        STONES_OPEN.store(enabled && crate::solo_rules::live_spirit_stones(), Ordering::Relaxed);
        if BASE.load(Ordering::Relaxed) == 0 || !HOOKED.load(Ordering::Relaxed) {
            return;
        }
        let members = session_members();
        let lobby = members.as_ref().map(|(l, _)| *l);
        let session = matches!(lobby, Some(LobbyState::Host | LobbyState::Client));
        SESSION.store(session, Ordering::Relaxed);
        self.guest_slot(lobby, members.map(|(_, m)| m).unwrap_or_default());
        params_line();
        let w = wcm();
        let bm = crate::patch::field::<usize>(w, 0x1e538);
        let player = crate::patch::field::<usize>(w, 0x1e508);
        self.stone(bm, session);
        if bm < 0x10000 || player < 0x10000 {
            return;
        }
        self.bell(bm, player, lobby);
        request_follow_up(bm);
    }

    /// The host gives each guest a slot and sends it (kind 69): sticky while the guest stays, a freed slot cools.
    fn host_slots(&mut self, members: &[(u64, bool)]) {
        let guests: Vec<u64> = members.iter().filter(|(id, host)| !host && *id != 0).map(|(id, _)| *id).collect();
        self.cooling.retain(|(_, at)| at.elapsed() < spirits::SLOT_REUSE);
        let cooling: Vec<u8> = self.cooling.iter().map(|(s, _)| *s).collect();
        let next = spirits::assign_slots(&self.held, &guests, &cooling);
        for (id, slot) in &self.held {
            if !next.iter().any(|(n, _)| n == id) {
                self.cooling.push((*slot, Instant::now()));
            }
        }
        let changed = next != self.held;
        self.held = next;
        if changed {
            let slots: Vec<u8> = self.held.iter().map(|(_, s)| *s).collect();
            line(|| format!("host: spirit slots given to {} guest(s): {slots:?} (cooling {cooling:?})", slots.len()));
        }
        if self.held.is_empty() {
            return;
        }
        if changed || self.slots_sent.is_none_or(|t| t.elapsed() >= SLOT_SEND_EVERY) {
            for (id, slot) in &self.held {
                crate::progress::report(KIND_SPIRIT_SLOT, spirits::fold(*id), slot.to_string());
            }
            self.slots_sent = Some(Instant::now());
        }
    }

    /// This guest's spawn slot (decision 4 as built), and its line on change.
    fn guest_slot(&mut self, lobby: Option<LobbyState>, members: Vec<(u64, bool)>) {
        let on = crate::solo_rules::live_spirit_slots();
        let mut ids: Vec<u64> = members.iter().map(|(id, _)| *id).collect();
        ids.sort_unstable();
        if self.members_since.is_none() || ids != self.members_key {
            self.members_key = ids;
            self.members_since = Some(Instant::now());
        }
        if on && lobby == Some(LobbyState::Host) {
            self.host_slots(&members);
        } else {
            self.held.clear();
            self.cooling.clear();
            self.slots_sent = None;
        }
        if lobby == Some(LobbyState::Client) {
            self.client_since.get_or_insert_with(Instant::now);
        } else {
            self.client_since = None;
            self.rank_said = false;
            HOST_SLOT.store(0, Ordering::Relaxed);
        }
        let slot = if on && lobby == Some(LobbyState::Client) {
            let host = Some(HOST_SLOT.load(Ordering::Relaxed)).filter(|&s| s != 0);
            let rank = spirits::guest_slot(crate::steam::self_steam_id().unwrap_or(0), &members);
            let client_for = self.client_since.map_or(Duration::ZERO, |t| t.elapsed());
            let stable_for = self.members_since.map_or(Duration::ZERO, |t| t.elapsed());
            let chosen = spirits::choose_guest_slot(host, rank, client_for, stable_for);
            if host.is_none() && chosen.is_some() && !self.rank_said {
                self.rank_said = true;
                line(|| "the host sent no spirit slot in 10 s (an older build?): this guest ranks itself among the guests".to_string());
            }
            chosen.unwrap_or(0)
        } else {
            0
        };
        let before = GUEST_SLOT.swap(slot, Ordering::Relaxed);
        if self.slot.changed(&slot) {
            if slot != 0 {
                let block = spirits::own_block(slot);
                line(|| format!("this guest's own spirits use slot {slot} (entries {}-{})", block.start, block.end - 1));
            }
            let out = crate::spirit_share::own_now().len();
            if before != 0 && out > 0 {
                line(|| format!("this guest's spirit slot changed {before} -> {slot} with {out} own spirit(s) out (their copies may meet another's)"));
            }
        }
        let changed = SLOT_CHANGED.swap(0xFFFF, Ordering::Relaxed);
        if changed != 0xFFFF {
            line(|| format!("spawn slot: the game's answer {} -> {} (a guest's own spirit spawns)", changed >> 8, changed & 0xff));
        }
    }

    /// The stone-set line, the 373 answer for this frame and its line.
    fn stone(&mut self, bm: usize, session: bool) {
        let stone = STONE.try_lock().ok().and_then(|s| *s);
        if STONE_NEW.swap(false, Ordering::Relaxed)
            && let Some(s) = stone
        {
            let by = s.esd.map_or_else(|| "an unknown talk".to_string(), |e| format!("talk ESD {e}"));
            line(|| format!("stone {} set by {by} (command 122) - was {}", s.entity, s.was));
        }
        let current = crate::patch::field::<i32>(bm, 0x38);
        let open = STONES_OPEN.load(Ordering::Relaxed);
        let answer = match stone {
            Some(s) if current != 0 && current == s.entity => {
                let by_esd = s.esd.and_then(|e| u32::try_from(e).ok()).is_some_and(is_stone_esd);
                let near = NEAR_AT.try_lock().ok().and_then(|n| *n).is_some_and(|t| t.elapsed() <= spirits::NEAR_FRESH);
                spirits::answer_373(open, session, by_esd, near, SEEN_373.load(Ordering::Relaxed), s.at.elapsed())
            }
            _ => false,
        };
        ANSWER_STONE.store(current, Ordering::Relaxed);
        ANSWER_373.store(answer, Ordering::Relaxed);
        if stone.is_some() && current == 0 && bm >= 0x10000 {
            if let Ok(mut s) = STONE.try_lock() {
                *s = None;
            }
            line(|| "stone cleared (a load made a new BuddyMan)".to_string());
        }
        if ANSWERED_373.swap(false, Ordering::Relaxed)
            && let Ok(mut s) = STONE.try_lock()
            && let Some(st) = s.as_mut()
            && st.was != i32::MIN
        {
            // Once per stone per load: `was` doubles as the "said" mark.
            st.was = i32::MIN;
            line(|| format!("stone {current} set but stateInfo 373 missing in a session - answered yes"));
        }
    }

    /// The bell state on change (capped with the module's lines). A probe only: the game's summon state walks the
    /// player and its spirits and the stateInfo test reads the SpEffect module unchecked, so both are asked only in the
    /// world (no load of this game), with an active main player and a wired, readable module, and only when a cheap
    /// field changed (or every 2 s while a stone is set) - review of build 25.
    fn bell(&mut self, bm: usize, player: usize, lobby: Option<LobbyState>) {
        if crate::join_speed::in_load() || crate::sdk::with_active_main_player(|_| ()).is_none() {
            self.bell_key = None;
            return;
        }
        let stone = peek::<i32>(bm + 0x38);
        let request = peek::<i32>(bm + 0x20);
        let key: BellKey = (
            request,
            peek::<i32>(bm + 0x24),
            stone,
            peek::<i32>(bm + 0x3c),
            peek::<u8>(bm + 0xb4),
            peek::<u8>(bm + 0xb5),
            peek::<i32>(bm + 0xe4),
            lobby,
        );
        let stale = self.bell_asked.is_none_or(|(_, _, at)| stone != 0 && at.elapsed() >= BELL_ASK_EVERY);
        let (has_373, state) = if self.bell_key != Some(key) || stale {
            self.bell_key = Some(key);
            let module = peek::<usize>(player + 0x178);
            // Cross review of build 25: one OS readability check per (player, module) per load; the active main player's
            // SpEffect module is the game's for the load.
            let here = (player, module, crate::world_load::seq());
            let wired = module >= 0x10000 && (bell_module_known(self.bell_module, here) || crate::door_watch::readable_always(module, 0x30));
            self.bell_module = wired.then_some(here);
            let calls = CALLS_OK.load(Ordering::Relaxed) && wired && (stone != 0 || request >= 0);
            let base = BASE.load(Ordering::Relaxed);
            let has_373 = calls.then(|| {
                // SAFETY: the byte-checked stateInfo test with the active main player's wired SpEffect module, as the
                // summon state calls it.
                let f: extern "win64" fn(usize, u32) -> u8 = unsafe { std::mem::transmute(base + STATE_INFO_TEST_OFFSET) };
                f(module, STATE_INFO_STONE) != 0
            });
            let state = calls.then(|| {
                // SAFETY: the byte-checked summon state with the live BuddyMan and "any goods", as the HUD calls it, in
                // the world with an active main player whose SpEffect module is wired.
                let f: extern "win64" fn(usize, i32) -> i32 = unsafe { std::mem::transmute(base + BUDDY_STATE_OFFSET) };
                f(bm, -1)
            });
            self.bell_asked = Some((has_373, state, Instant::now()));
            (has_373, state)
        } else {
            self.bell_asked.map_or((None, None), |(h, s, _)| (h, s))
        };
        let (request, active, stone, used, b4, b5, e4, lobby) = key;
        let bell = Bell { request, active, stone, used, b4, b5, e4, has_373, state, lobby };
        if self.bell.changed(&bell) {
            let yes = |v: Option<bool>| v.map_or("not asked", |v| if v { "yes" } else { "no" });
            line(|| {
                format!(
                    "bell: request {} active {} stone {} used {} +0xB4 {} +0xB5 {} goods {}; stateInfo 373: {}; state {} ({:?}, slot {})",
                    bell.request,
                    bell.active,
                    bell.stone,
                    bell.used,
                    bell.b4,
                    bell.b5,
                    bell.e4,
                    yes(bell.has_373),
                    bell.state.map_or_else(|| "not asked".to_string(), |s| s.to_string()),
                    bell.lobby,
                    GUEST_SLOT.load(Ordering::Relaxed)
                )
            });
        }
    }
}

/// Cross review of build 25 (pure): the bell's SpEffect module was found readable for this (player, module, load), so
/// the OS is not asked again; a new player, module or load asks once.
fn bell_module_known(known: Option<(usize, usize, u32)>, here: (usize, usize, u32)) -> bool {
    known == Some(here)
}

/// The SpEffect rows whose stateInfo is 373, once the params are loaded.
fn params_line() {
    if PARAMS_DONE.load(Ordering::Relaxed) {
        return;
    }
    let ids = crate::sdk::with_instance::<SoloParamRepository, _>(|repo| {
        let index = <SpEffectParam as eldenring::cs::SoloParam>::INDEX as usize;
        repo.solo_param_holders.get(index).and_then(|h| h.get_res_cap(0))?;
        Some(repo.rows::<SpEffectParam>().filter(|(_, r)| u32::from(r.state_info()) == STATE_INFO_STONE).map(|(id, _)| id).collect::<Vec<u32>>())
    })
    .flatten();
    if let Some(ids) = ids {
        PARAMS_DONE.store(true, Ordering::Relaxed);
        line(|| format!("SpEffect rows with stateInfo 373: {ids:?}"));
    }
}

/// The own summon request's line (the room in this game's own block), then the spirits it really spawned.
fn request_follow_up(bm: usize) {
    let Some((speffect, at, own_before)) = REQUEST.try_lock().ok().and_then(|q| *q) else { return };
    if at.elapsed() < REQUEST_WATCH {
        return;
    }
    if let Ok(mut q) = REQUEST.try_lock() {
        *q = None;
    }
    let slot = if SESSION.load(Ordering::Relaxed) { GUEST_SLOT.load(Ordering::Relaxed) } else { 0 };
    let own_block = spirits::own_block(slot);
    let (used, free) = block_use(bm, own_block.clone()).unwrap_or((usize::MAX, usize::MAX));
    let copies: usize = (0..=spirits::MAX_SLOT)
        .filter(|&s| s != slot)
        .filter_map(|s| block_use(bm, spirits::own_block(s)).map(|(u, _)| u))
        .sum();
    let own_after = crate::spirit_share::own_now().len();
    let state = peek::<i32>(bm + 0x24);
    line(|| {
        format!(
            "own summon request SpEffect {speffect} -> active {state}; own spirits {own_before} -> {own_after} (new {}), own \
             block {}-{}: {used} used, {free} free; partners' copies {copies}",
            own_after.saturating_sub(own_before),
            own_block.start,
            own_block.end - 1
        )
    });
}

impl Feature for Summons {
    fn name(&self) -> &'static str {
        "summons"
    }

    // Default phase (`FrameBegin`): the frame publishes what the hooks read (they run later in the frame on the game
    // thread) and logs what they noted.
    fn on_frame(&mut self, _tick: Tick) {
        // Host-enforced toggle (synced via SharedSettings), read each frame so a ConfigSync re-applies at once.
        let enabled = crate::state::with(|c| c.gameplay.allow_summons);
        if self.latch.changed(&enabled) {
            log::info!("summons {} (the rebirth monuments in a session: features/summons.rs)", if enabled { "enabled" } else { "disabled" });
        }
        let _ = catch_unwind(AssertUnwindSafe(|| self.frame(enabled)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cross review of build 25: the bell asks the OS about its SpEffect module once per (player, module, load).
    #[test]
    fn the_bell_checks_its_module_once_per_load() {
        let here = (0x1000_0000, 0x2000_0000, 7);
        assert!(bell_module_known(Some(here), here));
        assert!(!bell_module_known(None, here));
        assert!(!bell_module_known(Some((0x1000_0000, 0x2000_0000, 6)), here));
        assert!(!bell_module_known(Some((0x1000_0000, 0x2000_0100, 7)), here));
        assert!(!bell_module_known(Some((0x1000_0100, 0x2000_0000, 7)), here));
    }
}
