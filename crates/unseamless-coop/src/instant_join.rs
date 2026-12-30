//! Fork (2026-12-02): the in-place ("instant") join. Owner: "Is it possible to build our own system to load
//! even faster? Theoretically joining and near instantly popping up?", "I don't mind if we reload the world
//! once the player is there, as if a grace was touched", "we don't need to have the fallback, let's work on
//! the making the first load into the world be near instant". Research: docs/INWORLD-JOIN-RESEARCH.md.
//!
//! Static analysis of 2.7.2.0 (read-only): a joining guest's session goes 3 -> 4 in the summon script's
//! `SummonReloadStart` (`0x1405F83A0`: it first saves this world's snapshot `0x1405F4040`, then sets protocol
//! 4 with `0x140CB29E0`); InGameStep's update (`0x140AFBEB0`) then sees protocol 4 and starts the join's
//! MoveMapStep. Every later step of a join is a call the load makes, and the host only answers packets.
//!
//! This module hooks the entry of InGameStep's update. On a joining guest (lobby Client, protocol 4, own
//! world) it does the join's setup itself and moves the session on, so the update finds protocol 6 and no
//! load starts:
//! 1. world setup as the MoveMapStep constructor does it for protocol 4 (`0x140AF4740`..): white role if
//!    none (`0x14067BCF0(1)`), world type 1 (`0x14067C1B0`), PlayerGameData role (+0xE5) and its phantom
//!    container (`0x140248280(PGD+0x2B0, 1)`), flag world mode 1 (`0x1405D20C0`, `0x1405D0610`, flag 2052,
//!    `0x1405CEC10`), the host's NG+ / random lot (`0x140257E80`), the join chr type (`0x140A61B10`);
//! 2. session: protocol 5 and 0x0A to the host (`0x140CB2960`), the session chr type and Steam id on the
//!    live player (`0x140CB2620`), the draw plan's phantom refresh (`0x14065A7C0`, `0x14076F500`), protocol
//!    6 (`0x140CB2950`) with the 0x2C request (`0x140562D30`), this game's player data to the host
//!    (`0x140CB2420`, `0x140CB2B30`); TestNetStep then builds both players;
//! 3. on the next frame, every loaded block is handed to the host: the unload then the load notice in one
//!    frame (`0x140CB1880` / `0x140CB1810`), which queues a release and a claim (0x35); the host's replies
//!    (0x43) bring each block's flags, asset states and kills;
//! 4. once every block's tracker node reads ready (`0x140C932A0`), or after [`BLOCKS_MAX`], a world reset
//!    on this game (`0x1405F48C0`, as a rest at a grace) and, through the side channel ([`KIND_REST`]), on
//!    the host's (there it waits for the host's own scene, as a rest's reset does).
//!
//! Live switch `instant_join` (with it off, a join loads as before).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState, WorldChrMan};

/// `Progress` kind: "an instant join is done here; rest (world reset) now".
pub const KIND_REST: u8 = 19;

/// The longest the blocks are waited for before the rest goes ahead anyway (net_watch's wait for a guest's
/// world reset on a host is longer than this).
pub(crate) const BLOCKS_MAX: Duration = Duration::from_secs(10);

const RVA: u64 = 0x1_4000_0000;
const SM_GLOBAL: u64 = 0x1_43d8_1560;
const GM_GLOBAL: u64 = 0x1_43d7_09a8;
const GDM_GLOBAL: u64 = 0x1_43d6_4fb8;
const FM_GLOBAL: u64 = 0x1_43d6_f4d8;
const FIELD_AREA_GLOBAL: u64 = 0x1_43d7_0268;
const PHANTOM_QUEUE_GLOBAL: u64 = 0x1_43d7_2910;
const WCM_BUDGET_GLOBAL: u64 = 0x1_43d6_d228;

/// InGameStep's per-frame update (hooked at its entry; the first 16 bytes hold no relative instruction).
const INGAME_UPDATE: u64 = 0x1_40af_beb0;
const INGAME_UPDATE_HEAD: &[u8] = &[0x48, 0x8B, 0xC4, 0x55, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8D, 0x68, 0xA1];

/// The game functions called, with the bytes they start with (this build's; a mismatch stops the module). Only
/// functions this module calls: run 41 had session_probe's log hook on the summon start, which no longer read as
/// its file bytes.
const CALLS: [(&str, u64, &[u8]); 25] = [
    ("set role", 0x1_4067_bcf0, &[0x48, 0x8B, 0x05, 0xB1, 0x4C, 0x6F, 0x03, 0x88, 0x88, 0x88, 0x0D, 0x00, 0x00, 0xC3]),
    ("set world type", 0x1_4067_c1b0, &[0x48, 0x8B, 0x05, 0xF1, 0x47, 0x6F, 0x03, 0x88, 0x88, 0xCA, 0x0B, 0x00, 0x00, 0xC3]),
    ("role", 0x1_4067_a280, &[0x48, 0x8B, 0x05, 0x21, 0x67, 0x6F, 0x03, 0x0F, 0xB6, 0x80, 0x88, 0x0D, 0x00, 0x00, 0xC3]),
    ("phantom container", 0x1_4024_8280, &[0x48, 0x83, 0xEC, 0x28, 0x84, 0xD2, 0x74, 0x11, 0x48, 0x81, 0xC1, 0x58, 0x01, 0x00, 0x00, 0xBA]),
    ("join type", 0x1_4067_a600, &[0x48, 0x8B, 0x05, 0xA1, 0x63, 0x6F, 0x03, 0x48, 0x85, 0xC0, 0x74, 0x07, 0x8B, 0x80, 0x84, 0x0D]),
    ("flag world mode", 0x1_405d_20c0, &[0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x8B, 0xFA, 0x48, 0x8B, 0xD9, 0x85]),
    ("flag index", 0x1_405d_0610, &[0x48, 0x8B, 0xC4, 0x55, 0x57, 0x41, 0x54, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8B, 0xEC, 0x48, 0x83]),
    ("flag write", 0x1_405d_3410, &[0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x18, 0x57, 0x48, 0x83, 0xEC, 0x30, 0x48]),
    ("flag list clear", 0x1_405c_ec10, &[0x40, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0x81, 0xE0, 0x00, 0x00, 0x00, 0x48, 0x8B, 0xF9]),
    ("host NG+", 0x1_4025_7e80, &[0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x05, 0x2D, 0xD1, 0xB0, 0x03, 0x80, 0xB8, 0x38, 0x01, 0x00]),
    ("join chr type", 0x1_40a6_1b10, &[0x48, 0x8B, 0x0D, 0xF9, 0x38, 0x31, 0x03, 0xE9, 0x64, 0x01, 0x00, 0x00]),
    ("protocol 5", 0x1_40cb_2960, &[0x40, 0x57, 0x48, 0x83, 0xEC, 0x30, 0x48, 0xC7, 0x44, 0x24, 0x20, 0xFE, 0xFF, 0xFF, 0xFF, 0x48]),
    ("session chr type", 0x1_40cb_2620, &[0x40, 0x57, 0x48, 0x83, 0xEC, 0x30, 0x48, 0xC7, 0x44, 0x24, 0x20, 0xFE, 0xFF, 0xFF, 0xFF, 0x48]),
    ("phantom refresh", 0x1_4065_a7c0, &[0x48, 0x89, 0x74, 0x24, 0x18, 0x57, 0x48, 0x83, 0xEC, 0x30, 0x48, 0x8B, 0x01, 0x48, 0x8B, 0xF1]),
    ("phantom queue", 0x1_4076_f500, &[0x48, 0x81, 0xC1, 0x78, 0x59, 0x00, 0x00, 0xE9, 0x54, 0xC5, 0x00, 0x00]),
    ("protocol 6", 0x1_40cb_2950, &[0xC7, 0x41, 0x10, 0x06, 0x00, 0x00, 0x00, 0xC3]),
    ("item request", 0x1_4056_2d30, &[0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x0D, 0x25, 0xE8, 0x81, 0x03, 0x48, 0x85, 0xC9, 0x75, 0x2E]),
    ("own data to members", 0x1_40cb_2420, &[0x48, 0x8B, 0x89, 0x80, 0x01, 0x00, 0x00, 0xE9, 0xA4, 0xF9, 0xFE, 0xFF]),
    ("join flag clear", 0x1_40cb_2b30, &[0xC6, 0x41, 0x1A, 0x00, 0xC3]),
    ("loaded blocks", 0x1_4066_ad90, &[0x48, 0x89, 0x6C, 0x24, 0x10, 0x48, 0x89, 0x74, 0x24, 0x18, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x33]),
    ("allocator", 0x1_41eb_dec0, &[0x48, 0x83, 0xEC, 0x28, 0xE8, 0x17, 0x0D, 0x00, 0x00, 0x48, 0x83, 0xC0, 0x28]),
    ("block unload notice", 0x1_40cb_1880, &[0x40, 0x57, 0x48, 0x83, 0xEC, 0x30, 0x48, 0xC7, 0x44, 0x24, 0x20, 0xFE, 0xFF, 0xFF, 0xFF, 0x48]),
    ("block load notice", 0x1_40cb_1810, &[0x40, 0x57, 0x48, 0x83, 0xEC, 0x30, 0x48, 0xC7, 0x44, 0x24, 0x20, 0xFE, 0xFF, 0xFF, 0xFF, 0x48]),
    ("block tracker state", 0x1_40c9_32a0, &[0x4C, 0x8B, 0x51, 0x10, 0x4D, 0x8B, 0xC2, 0x49, 0x8B, 0x42, 0x08, 0x80, 0x78, 0x19, 0x00, 0x75]),
    ("world reset", 0x1_405f_48c0, &[0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x0D, 0x1D, 0x8A, 0x77, 0x03, 0x48, 0x85, 0xC9, 0x75, 0x2E]),
];

static BASE: AtomicUsize = AtomicUsize::new(0);
static READY: AtomicBool = AtomicBool::new(false);
/// join_speed's load count at the last instant join (u32::MAX: none), for instant_leave: a load in the host's world
/// since then means the own world's events ended and only a real load brings them back.
static JOINED_AT_LOADS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(u32::MAX);

/// join_speed's load count when this game last joined in place, if it did.
pub(crate) fn joined_at_loads() -> Option<u32> {
    Some(JOINED_AT_LOADS.load(Ordering::Relaxed)).filter(|n| *n != u32::MAX)
}

/// Whether an in-place join is between its switch and its world reset (for net_watch).
pub(crate) fn busy() -> bool {
    // A lock that cannot be taken counts as busy (STAGE is only locked on the game thread, in `at_ingame_update`
    // and `frame`; net_watch's tick runs outside both, so that does not happen in practice).
    STAGE.try_lock().map(|g| g.is_some()).unwrap_or(true)
}

enum Stage {
    /// The switch ran on this frame; the blocks go on the next.
    Switched { at: Instant },
    /// Blocks handed over; waiting for their tracker nodes.
    Blocks { blocks: Vec<u32>, since: Instant },
}
static STAGE: Mutex<Option<Stage>> = Mutex::new(None);

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects.
    unsafe { (addr as *const T).read_volatile() }
}

fn va(base: usize, v: u64) -> usize {
    base + (v - RVA) as usize
}

fn global(base: usize, v: u64) -> usize {
    peek::<usize>(va(base, v))
}

/// A game function of [`CALLS`], by name, as a callable address.
fn f(base: usize, name: &str) -> usize {
    CALLS.iter().find(|(n, _, _)| *n == name).map(|(_, v, _)| va(base, *v)).unwrap_or(0)
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    for (name, v, bytes) in CALLS.iter() {
        let site = va(base, *v);
        if !crate::patch::code_matches(site, bytes) {
            log::warn!("instant_join: {name} at {site:#x} does not read as expected; the instant join is off");
            return;
        }
    }
    let site = va(base, INGAME_UPDATE);
    if !crate::patch::code_matches(site, INGAME_UPDATE_HEAD) {
        log::warn!("instant_join: InGameStep's update at {site:#x} does not read as expected; the instant join is off");
        return;
    }
    // SAFETY: a byte-checked function entry whose stolen bytes hold no relative instruction; the callback
    // runs on the game thread, in the frame step where the game itself would start the join's load.
    let hook = unsafe {
        crate::hook::place_jmp_back(
            "instant_join: the in-game update",
            site,
            |regs: *mut ilhook::x64::Registers| {
                // The map exit's state timing (join_speed), then the instant join.
                let this = (*regs).rcx as usize;
                let _ = std::panic::catch_unwind(|| crate::join_speed::exit_state(this));
                let _ = std::panic::catch_unwind(at_ingame_update);
                // A guest that left: back home in place (instant_leave.rs).
                let _ = std::panic::catch_unwind(|| crate::instant_leave::at_ingame_update(this));
            },
            ilhook::x64::CallbackOption::None,
            ilhook::x64::HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            READY.store(true, Ordering::Relaxed);
            log::info!("instant_join: InGameStep's update hooked at {site:#x}");
        }
        Err(e) => log::warn!("instant_join: hook failed: {e:?}"),
    }
}

/// (session manager, lobby, protocol), when there is one.
fn session(base: usize) -> Option<(usize, LobbyState, u32)> {
    let sm = global(base, SM_GLOBAL);
    if sm < 0x10000 {
        return None;
    }
    let lobby = crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)?;
    Some((sm, lobby, peek::<u32>(sm + 0x10)))
}

fn main_player() -> usize {
    crate::sdk::with_instance::<WorldChrMan, _>(|w| w.main_player.as_ref().map(|p| p.as_ptr() as usize).unwrap_or(0)).unwrap_or(0)
}

/// InGameStep's update, before it runs: a joining guest is switched in place.
fn at_ingame_update() {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 || !READY.load(Ordering::Relaxed) || !crate::solo_rules::live_instant_join() {
        return;
    }
    let Some((sm, lobby, protocol)) = session(base) else { return };
    let gm = global(base, GM_GLOBAL);
    if lobby != LobbyState::Client || protocol != 4 || gm < 0x10000 || peek::<u8>(gm + 0xbca) != 0 {
        return;
    }
    let player = main_player();
    let pgd = peek::<usize>(global(base, GDM_GLOBAL) + 8);
    let fm = global(base, FM_GLOBAL);
    let members = (peek::<usize>(sm + 0x80).saturating_sub(peek::<usize>(sm + 0x78))) / 0x100;
    if player < 0x10000 || pgd < 0x10000 || fm < 0x10000 || members < 2 {
        log::warn!("instant_join: a join started but the world is not ready (player {player:#x}, data {pgd:#x}, flags {fm:#x}, members {members}); loading as usual");
        return;
    }
    let started = Instant::now();
    JOINED_AT_LOADS.store(crate::join_speed::loads(), Ordering::Relaxed);
    log::info!("instant_join: a join started — switching this world to the host's in place instead of loading");
    // SAFETY: byte-checked game functions (install), called on the game thread inside InGameStep's own update,
    // with the arguments the game's own call sites pass (docs/INWORLD-JOIN-RESEARCH.md, the call-shape notes).
    unsafe {
        type V0 = extern "win64" fn();
        type V1 = extern "win64" fn(usize);
        type VB = extern "win64" fn(u8);
        type RB = extern "win64" fn() -> u8;
        type RI = extern "win64" fn() -> i32;
        let t = |name: &str| f(base, name);
        // 1. The world setup of a protocol-4 load.
        (sm as *mut u8).add(0x1e).write_volatile(1);
        if peek::<u8>(gm + 0xd88) == 0 {
            std::mem::transmute::<usize, VB>(t("set role"))(1);
        }
        std::mem::transmute::<usize, VB>(t("set world type"))(1);
        let role = std::mem::transmute::<usize, RB>(t("role"))();
        ((pgd + 0xe5) as *mut u8).write_volatile(role);
        std::mem::transmute::<usize, extern "win64" fn(usize, u8) -> u8>(t("phantom container"))(pgd + 0x2b0, 1);
        let join_type = std::mem::transmute::<usize, RI>(t("join type"))();
        std::mem::transmute::<usize, extern "win64" fn(usize, u32)>(t("flag world mode"))(fm, if join_type == -27 { 3 } else { 1 });
        std::mem::transmute::<usize, V1>(t("flag index"))(fm);
        let flag_2052: u32 = 0x804;
        let tag = [0u8; 16];
        std::mem::transmute::<usize, extern "win64" fn(usize, *const u32, u8, *const u8, u8, u8)>(t("flag write"))(
            fm,
            &flag_2052,
            u8::from(role == 14),
            tag.as_ptr(),
            1,
            0,
        );
        std::mem::transmute::<usize, V1>(t("flag list clear"))(fm);
        std::mem::transmute::<usize, V0>(t("host NG+"))();
        std::mem::transmute::<usize, V0>(t("join chr type"))();
        log::info!(
            "instant_join: world type {}, role {role}, flag mode {}, chr type {}",
            peek::<u8>(gm + 0xbca),
            peek::<u32>(fm + 0x78),
            peek::<i32>(pgd + 0x98)
        );
        // 2. The session, as the load's draw plan, TexStabilizeWait and HorseWait move it.
        std::mem::transmute::<usize, V1>(t("protocol 5"))(sm);
        std::mem::transmute::<usize, V1>(t("session chr type"))(sm);
        std::mem::transmute::<usize, V1>(t("phantom refresh"))(player);
        let queue = global(base, PHANTOM_QUEUE_GLOBAL);
        if queue >= 0x10000 {
            std::mem::transmute::<usize, V1>(t("phantom queue"))(queue);
        }
        std::mem::transmute::<usize, V1>(t("protocol 6"))(sm);
        std::mem::transmute::<usize, V0>(t("item request"))();
        std::mem::transmute::<usize, V1>(t("own data to members"))(sm);
        std::mem::transmute::<usize, V1>(t("join flag clear"))(sm);
    }
    log::info!(
        "instant_join: in the host's world (protocol {}) after {:.1} ms; handing the loaded blocks over next frame",
        peek::<u32>(sm + 0x10),
        started.elapsed().as_secs_f32() * 1000.0
    );
    if let Ok(mut g) = STAGE.lock() {
        *g = Some(Stage::Switched { at: Instant::now() });
    }
}

/// The ids of the map blocks this game has loaded, when the byte-checked calls behind [`loaded_blocks`] are ready
/// (world_mirror.rs: a guest's spot flag groups). None before the install found them.
pub(crate) fn blocks_now() -> Option<Vec<u32>> {
    let base = BASE.load(Ordering::Relaxed);
    (base != 0 && READY.load(Ordering::Relaxed)).then(|| loaded_blocks(base))
}

/// Whether the two game functions [`loaded_blocks`] calls read as charted (sign_watch asks before it lists blocks; the
/// instant join's own callers run only after its install checked every call).
pub(crate) fn loaded_blocks_checked(base: usize) -> bool {
    ["allocator", "loaded blocks"].iter().all(|name| {
        CALLS.iter().find(|(n, _, _)| n == name).is_some_and(|(_, v, bytes)| {
            let site = va(base, *v);
            crate::patch::code_matches(site, bytes)
        })
    })
}

/// The ids of the map blocks this game has loaded (FieldArea's active areas).
pub(crate) fn loaded_blocks(base: usize) -> Vec<u32> {
    let areas = peek::<usize>(global(base, FIELD_AREA_GLOBAL) + 0x18);
    if areas < 0x10000 {
        return Vec::new();
    }
    #[repr(C)]
    struct GameVec {
        alloc: usize,
        begin: *mut u32,
        end: *mut u32,
        cap: *mut u32,
    }
    // SAFETY: byte-checked game functions with the shapes of the game's own callers (0x140C95EA7): the default
    // allocator, then the active areas' block ids appended to a game vector, which is freed by its allocator.
    unsafe {
        let alloc = std::mem::transmute::<usize, extern "win64" fn() -> usize>(f(base, "allocator"))();
        let mut v = GameVec { alloc, begin: std::ptr::null_mut(), end: std::ptr::null_mut(), cap: std::ptr::null_mut() };
        std::mem::transmute::<usize, extern "win64" fn(usize, *mut GameVec)>(f(base, "loaded blocks"))(areas, &mut v);
        let mut out = Vec::new();
        if !v.begin.is_null() && v.end >= v.begin {
            let n = v.end.offset_from(v.begin) as usize;
            out.extend_from_slice(std::slice::from_raw_parts(v.begin, n.min(4096)));
            let vt = peek::<usize>(v.alloc);
            let free = peek::<usize>(vt + 0x68);
            if free >= 0x10000 {
                std::mem::transmute::<usize, extern "win64" fn(usize, *mut u32)>(free)(v.alloc, v.begin);
            }
        }
        out
    }
}

/// Every frame on the game thread: the blocks, then the rest.
pub fn tick() {
    let _ = std::panic::catch_unwind(frame);
}

fn frame() {
    let base = BASE.load(Ordering::Relaxed);
    let Ok(mut g) = STAGE.try_lock() else { return };
    let Some(stage) = g.as_ref() else { return };
    let Some((sm, lobby, _)) = session(base) else {
        *g = None;
        return;
    };
    if lobby != LobbyState::Client {
        log::info!("instant_join: the session ended before the join finished ({lobby:?})");
        *g = None;
        return;
    }
    match stage {
        Stage::Switched { at } => {
            if at.elapsed() < Duration::from_millis(50) {
                return;
            }
            let blocks = loaded_blocks(base);
            // SAFETY: the byte-checked block notices, both in this one frame (between them four character-sync
            // functions would see the block as untracked), with a block id the game listed as loaded.
            unsafe {
                for b in &blocks {
                    std::mem::transmute::<usize, extern "win64" fn(usize, *const u32)>(f(base, "block unload notice"))(sm, b);
                    std::mem::transmute::<usize, extern "win64" fn(usize, *const u32)>(f(base, "block load notice"))(sm, b);
                }
            }
            crate::temp_life::joined(&blocks);
            let ids: Vec<String> = blocks.iter().map(|b| format!("{b:#x}")).collect();
            log::info!("instant_join: {} loaded blocks handed to the host: {}", blocks.len(), ids.join(" "));
            *g = Some(Stage::Blocks { blocks, since: Instant::now() });
        }
        Stage::Blocks { blocks, since } => {
            let tracker = peek::<usize>(sm + 0x38);
            // SAFETY: the byte-checked tracker read (a map lookup) with this game's block ids.
            let states: Vec<u32> = blocks
                .iter()
                .map(|b| unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, *const u32) -> u32>(f(base, "block tracker state"))(tracker, b) })
                .collect();
            let waiting = states.iter().filter(|s| **s == 0).count();
            if waiting > 0 && since.elapsed() < BLOCKS_MAX {
                return;
            }
            log::info!(
                "instant_join: blocks {} ({} ready, {} still waiting, {} untracked) after {:.1} s; resting on both games",
                if waiting == 0 { "ready" } else { "timed out" },
                states.iter().filter(|s| **s == 1).count(),
                waiting,
                states.iter().filter(|s| **s == 2).count(),
                since.elapsed().as_secs_f32()
            );
            *g = None;
            crate::progress::report(KIND_REST, 0, crate::flag_sync::own_name());
            // A load would have raised this game's 4069 (OnEnableDraw) on its arrival, which is what the other
            // games' show_players waits for; none ran, so say it now.
            crate::progress::report(crate::show_players::KIND_LOADED, crate::world_load::seq(), crate::flag_sync::own_name());
            // No load ran, so the load-time ask for the host's block-owner table did not either: ask now if the
            // join-time table is missing or has gaps.
            crate::solo_rules::owners_after_instant_join();
            rest(base, "this game's instant join");
            // No load made the event proxy again: an earlier leave's bits would make this session's own loss unhandled.
            crate::leave_lock::after_in_place(crate::leave_lock::InPlace::Join);
        }
    }
}

/// A world reset, as a rest at a grace does (no load; characters re-created over a few frames). Whether it ran.
pub(crate) fn rest(base: usize, why: &str) -> bool {
    if base == 0 || !READY.load(Ordering::Relaxed) {
        return false;
    }
    // The short network tick first (it must not see this reset as done yet), then net_watch's settle clock starts again
    // (the fast network period waits 10 s after a join's reset).
    crate::net_watch::note_world_reset();
    crate::net_watch::world_reset_seen(why);
    let budget = global(base, WCM_BUDGET_GLOBAL);
    // flag_sync samples its seen temp map flags around the reset (does the call itself clear them?).
    crate::flag_sync::before_world_reset();
    // SAFETY: the byte-checked world reset (no arguments), on the game thread; first the faster character
    // budget byte the game's own fade warp and pass-time callers set before it.
    unsafe {
        if budget >= 0x10000 {
            ((budget + 0xf4) as *mut u8).write_volatile(1);
        }
        std::mem::transmute::<usize, extern "win64" fn()>(f(base, "world reset"))();
    }
    crate::flag_sync::world_reset_now();
    crate::flag_sync::after_world_reset(false);
    log::info!("instant_join: world reset ({why})");
    true
}

/// From flag_sync's receiver: the guest's instant join is done; rest here too (host only), as soon as this game's own scene,
/// rest event, load or map exit is over (solo_rules' waiting reset; spec 2026-12-28/08).
pub fn on_rest(from_name: &str) {
    let base = BASE.load(Ordering::Relaxed);
    let host = session(base).is_some_and(|(_, l, p)| l == LobbyState::Host && p == 6);
    if !host || !crate::solo_rules::live_instant_join() {
        return;
    }
    crate::solo_rules::join_reset(base, from_name);
}
