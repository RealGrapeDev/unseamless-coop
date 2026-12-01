//! Fork (2026-12-01): make a co-op session play like a solo game ("touch graces, fight bosses and
//! traverse together"), first set. `gameplay.solo_rules`; see docs/PORT-2.7.2.0.md item 20 (static
//! analysis of 2.7.2.0).
//!
//! 1. **The multiplayer SpEffect 4271.** PlayerIns vtable slot 25 (`0x140661030`) applies SpEffect 4271
//!    every frame while multiplay is on (and removes it otherwise); its stateInfo 278 is what makes
//!    `CanWarp` (`0x1407C6040`) refuse travel and greys out restricted items. The branch at
//!    `0x1406612F6` (`74 2C`, `je` to the remove path when not multiplay) becomes `jmp` (`EB`), so the
//!    game always takes the remove branch.
//! 2. **The grace's "is multiplay on?" query.** The talk-ESD environment query 52 (`0x140EA5794`) asks
//!    `0x1409FA750` (lobby state / players). Its call at `0x140EA579C` becomes `xor eax,eax` + `nop`s,
//!    so a grace's talk script sees no multiplay.
//! 3. **The go-home call.** `0x140596450` (the Lua events' wrapper around the return-home routine
//!    `0x1405F8E70`: warp home + `leave_session`) is called by BlockClear2_3 (boss killed: "duty
//!    fulfilled"), HostDead_1, OnLeave_Limit / ClientLeaveAroundHost / kick-outs (the shared action
//!    `0x14059E490`), Failed_BossAreaMission_LeaveMap and the death restart. While the local player is
//!    alive and this game is in a co-op session (lobby Host or Client), the call is skipped and reports
//!    success. A dead player still goes home this round (the next step is the game's own
//!    reload-but-stay mode, protocol 7, for deaths).
//!
//! Each patch is landmark-checked like the other boot patches and fails safe (logged, no-op) on drift.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use eldenring::cs::{CSSessionManager, LobbyState};
use fromsoftware_shared::Subclass;
use ilhook::x64::{CallbackOption, HookFlags, Registers, hook_closure_retn};
use windows::Win32::System::LibraryLoader::GetModuleHandleA;
use windows::core::PCSTR;

/// `0x140596450`, the go-home wrapper (19 bytes: `sub rsp,28h; call 0x1405F8E70; test eax,eax; setne al;
/// add rsp,28h; ret`).
const GO_HOME_OFFSET: usize = 0x1_4059_6450 - 0x1_4000_0000;
const GO_HOME_PROLOGUE: [u8; 9] = [0x48, 0x83, 0xEC, 0x28, 0xE8, 0x17, 0x2A, 0x06, 0x00];

static ARMED: AtomicBool = AtomicBool::new(false);
static SKIPPED: AtomicU32 = AtomicU32::new(0);

/// Apply the boot patches and install the go-home hook (once, at boot, when `gameplay.solo_rules`).
pub fn install(config: &unseamless_core::config::Config) {
    if !config.gameplay.solo_rules {
        return;
    }
    // 1. SpEffect 4271: `call 0x1403EE2E0; test bl,bl; je +2C; test sil,sil; jne +27` (the call's rel32
    // keeps the landmark unique); flip the `je` (74, offset 7) to `jmp` (EB).
    const SPEFFECT_4271_SITE: &[pelite::pattern::Atom] =
        pelite::pattern!("E8 EC CF D8 FF 84 DB 74 2C 40 84 F6 75 27");
    crate::patch::overwrite_landmark("solo_rules: multiplay SpEffect 4271", SPEFFECT_4271_SITE, 7, 0x74, &[0xEB]);
    // 2. Talk-ESD env 52: `call 0x14067B5D0; mov rcx,rax; call 0x1409FA750; mov dword [r14+8],2`; replace
    // the second call (E8, offset 8) with `xor eax,eax; nop; nop; nop`.
    const GRACE_ENV52_SITE: &[pelite::pattern::Atom] =
        pelite::pattern!("E8 37 5E 7D FF 48 8B C8 E8 AF 4F B5 FF 41 C7 46 08 02 00 00 00");
    crate::patch::overwrite_landmark(
        "solo_rules: talk env 52 (multiplay) -> 0",
        GRACE_ENV52_SITE,
        8,
        0xE8,
        &[0x31, 0xC0, 0x90, 0x90, 0x90],
    );
    // 10. Graces: the bonfire database ([[0x143D61EE0]+0x88]) keeps a Local list (+0x08, this save's
    // graces) and a Remote list (+0x20, filled from the host by packet 0x11), picked by the world type
    // (0x14067AB20 reads GameMan+0xBCA). A Remote-world guest's list was empty, so talk env 37 ("grace
    // usable") read false and the grace drew no prompt. The lookup (0x1401CAAD0), the insert at map load
    // (0x1401CA7A0) and the glow level (0x1401C94A0) take `xor eax,eax` (world type 0 = Local) instead of
    // the call, so a guest's graces are its own save's. Installed at boot: items are made at map load.
    const GRACE_LOOKUP_SITE: &[pelite::pattern::Atom] =
        pelite::pattern!("48 89 5C 24 08 57 48 83 EC 30 48 8B FA 48 8B D9 E8 3B 00 4B 00 44 0F B6 C0 84 C0");
    const GRACE_INSERT_SITE: &[pelite::pattern::Atom] = pelite::pattern!("41 8B FF E8 36 03 4B 00 0F B6 C8 84 C0 74 0F");
    const GRACE_GLOW_SITE: &[pelite::pattern::Atom] = pelite::pattern!("48 83 EC 28 E8 77 16 4B 00 0F B6 C8 84 C0 74 18");
    const LOCAL_WORLD: [u8; 5] = [0x31, 0xC0, 0x0F, 0x1F, 0x00];
    crate::patch::overwrite_landmark("solo_rules: grace lookup reads this save's list", GRACE_LOOKUP_SITE, 16, 0xE8, &LOCAL_WORLD);
    crate::patch::overwrite_landmark("solo_rules: grace insert into this save's list", GRACE_INSERT_SITE, 3, 0xE8, &LOCAL_WORLD);
    crate::patch::overwrite_landmark("solo_rules: grace glow reads this save's list", GRACE_GLOW_SITE, 4, 0xE8, &LOCAL_WORLD);
    // 11. Lighting a new grace as a guest: CSLuaEventConditionBonfire::check_condition (0x1405AB070)
    // skips its first-lighting block when the lobby state is 6 (Client): `cmp dword [rax+0Ch],6` at
    // 0x1405AB0F5 compares with 0xFF instead (no lobby state), so the block runs for a guest too.
    const GRACE_FIRST_LIGHT_SITE: &[pelite::pattern::Atom] =
        pelite::pattern!("83 78 0C 06 0F 84 E7 00 00 00 48 8D 53 20");
    crate::patch::overwrite_landmark("solo_rules: guests light new graces", GRACE_FIRST_LIGHT_SITE, 3, 0x06, &[0xFF]);
    // 13. The host's death keeps its guests: the death watcher 0x14059FB20 sends Lua event 4000
    // (HostDead: the guests' results screen, then HostDead_1 sends them home) through 0x140592E90 at
    // 0x1405A0353 when the host dies with others in the session. That call becomes `nop`s; the host
    // still restarts at its grace (its warp never leaves the session: its world type is 0).
    const HOST_DEAD_SEND_SITE: &[pelite::pattern::Atom] =
        pelite::pattern!("BA A0 0F 00 00 48 8B CB E8 38 2B FF FF 41 B7 01");
    crate::patch::overwrite_landmark(
        "solo_rules: host death keeps the guests (no HostDead event)",
        HOST_DEAD_SEND_SITE,
        8,
        0xE8,
        &[0x90; 5],
    );
    // 15. Talk env 235 ("other players present": 0x1409FA7D0 = [[GameMan+0xD90]+0x1C] - [+0x20] >= 1,
    // a plain query; its bool goes straight to the answer): `xor eax,eax` instead of the call, like env 52.
    const TALK_ENV235_SITE: &[pelite::pattern::Atom] = pelite::pattern!("48 8B C8 E8 32 31 B5 FF E9 C8 CF FF FF");
    crate::patch::overwrite_landmark(
        "solo_rules: talk env 235 (other players) -> 0",
        TALK_ENV235_SITE,
        3,
        0xE8,
        &[0x31, 0xC0, 0x90, 0x90, 0x90],
    );
    // 19. "Near a player" in a session: the target decision 0x140400CF0 skips its local recompute of the
    // near/weather bits (ChrIns+0x1CC) in a session (`jne` at 0x140400DC9 after the session gate); eighth
    // run: the guest's held copies of the host's characters had mask 0x6b3 = the host's 0x7b3 without
    // 0x100 (near a player). The `jne` becomes `nop`s so each game works the bits out itself; authority
    // and the readiness handshake stay as they are (the host keeps control).
    const NEAR_BITS_SITE: &[pelite::pattern::Atom] = pelite::pattern!("84 C0 75 4A 48 8B CE E8");
    live_patch(Live::NearBits, "characters near a player load in a session", NEAR_BITS_SITE, 2, 0x75, &[0x90, 0x90]);
    // 20. Host-synced characters on a guest (NpcParam+0x15D bit4 isHostSyncChr, e.g. bosses): 0x1403F3720
    // makes them wait for the host's bit 2 (packets 0x3A / 0x29) when this game is a Client in a Remote
    // world (`cmp dword [rax+0Ch],6; jne` at 0x1403F37AD). Ninth run: the guest saw the grace NPC but not
    // the Tree Sentinel. The `jne` becomes `jmp`, so the wait is skipped.
    const HOST_SYNC_SITE: &[pelite::pattern::Atom] = pelite::pattern!("83 78 0C 06 75 26 E8");
    live_patch(Live::HostSync, "host-synced characters show on a guest", HOST_SYNC_SITE, 4, 0x75, &[0xEB]);
    // 3. The go-home wrapper.
    let base = match unsafe { GetModuleHandleA(PCSTR::null()) } {
        Ok(h) => h.0 as usize,
        Err(e) => {
            log::error!("solo_rules: GetModuleHandle(NULL) failed: {e}; go-home hook not installed");
            return;
        }
    };
    IMAGE_BASE.store(base, Ordering::Relaxed);
    match crate::patch::resolve_landmark("solo_rules: talk client flag", TALK_CLIENT_FLAG_SITE, 8, 0x74) {
        Some(p) => TALK_JE.store(p as usize, Ordering::Relaxed),
        None => log::warn!("solo_rules: talk client flag site not found; guests keep the grace block"),
    }
    install_retn(
        "world multiplay-state condition",
        base + MULTIPLAY_STATE_TEST_OFFSET,
        &MULTIPLAY_STATE_TEST_PROLOGUE,
        gate_multiplay_state,
    );
    install_retn("phantom look", base + PHANTOM_LOOK_OFFSET, &PHANTOM_LOOK_PROLOGUE, gate_phantom_look);
    install_retn("co-op client count", base + COOP_COUNT_OFFSET, &COOP_COUNT_PROLOGUE, gate_coop_count);
    install_retn("character type condition", base + CHR_TYPE_TEST_OFFSET, &CHR_TYPE_TEST_PROLOGUE, gate_chr_type);
    // Diagnostics: which world event asks which condition, and what it reads (logged on change).
    install_retn("condition log: client type count", base + CLIENT_COUNT_TEST_OFFSET, &CLIENT_COUNT_TEST_PROLOGUE, log_client_count);
    install_retn("condition log: is my world", base + MY_WORLD_TEST_OFFSET, &MY_WORLD_TEST_PROLOGUE, log_my_world);
    install_retn("condition log: is my world (immediate)", base + MY_WORLD_NOW_OFFSET, &MY_WORLD_NOW_PROLOGUE, log_my_world_now);
    install_retn("condition log: map owner", base + MAP_OWNER_TEST_OFFSET, &MAP_OWNER_TEST_PROLOGUE, log_map_owner);
    install_retn("this game's own session id", base + LOCAL_ID_OFFSET, &LOCAL_ID_PROLOGUE, gate_local_id);
    install_retn("talk question log", base + TALK_ENV_OFFSET, &TALK_ENV_PROLOGUE, log_talk_env);
    install_retn("grace usable for a guest", base + GRACE_CHECK_OFFSET, &GRACE_CHECK_PROLOGUE, gate_grace_check);
    install_retn("grace log: usable", base + GRACE_USABLE_OFFSET, &GRACE_QUERY_PROLOGUE, log_grace_usable);
    install_retn("grace log: level", base + GRACE_LEVEL_OFFSET, &GRACE_QUERY_PROLOGUE, log_grace_level);
    let site = base + GO_HOME_OFFSET;
    // SAFETY: a read of the mapped image's .text at a charted function entry.
    let seen: Vec<u8> = (0..GO_HOME_PROLOGUE.len()).map(|i| unsafe { ((site + i) as *const u8).read_volatile() }).collect();
    if seen != GO_HOME_PROLOGUE {
        log::warn!("solo_rules: go-home wrapper at {site:#x} reads {seen:02x?}, expected {GO_HOME_PROLOGUE:02x?}; not hooked");
        return;
    }
    // SAFETY: a byte-verified function entry; the callback forwards to the original unless it skips.
    let hook = unsafe { hook_closure_retn(site, gate_go_home, CallbackOption::None, HookFlags::empty()) };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            ARMED.store(true, Ordering::Relaxed);
            log::info!("solo_rules: go-home hook installed at {site:#x}");
        }
        Err(e) => log::error!("solo_rules: go-home hook failed: {e:?}"),
    }
}

/// 4. **The world's "how many players" conditions.** `CS::EcTestMultiplayState`'s test
///    (`0x1405806A0`, its only implementation; the EMEVD `If`/`Skip`/`End`/`Goto` multiplay-state
///    instructions use it) writes its verdict to bit 0 of `[this+0x18]` from the state byte `[this+0x28]`:
///    0 Host, 1 Client, 2 Multiplayer (in-world players > 1), 3 pending/all players > 1, 4 Singleplayer,
///    5/6 invasion / invasion pending (5 = invader count > 0). NPCs, merchants and some bosses are hidden
///    by events asking these. Host: 2 and 3 read false, 4 true. Guest: 1 (Client) reads false.
const MULTIPLAY_STATE_TEST_OFFSET: usize = 0x1_4058_06a0 - 0x1_4000_0000;
const MULTIPLAY_STATE_TEST_PROLOGUE: [u8; 10] = [0x40, 0x57, 0x48, 0x83, 0xEC, 0x30, 0x0F, 0xB6, 0x41, 0x28];
/// 5. **The phantom look.** The ChrIns virtual `0x1403F0C20` (vtable slot +0x4D0, shared by ChrIns,
///    EnemyIns and PlayerIns) returns the PhantomParam id the per-frame update applies (`0x1403F83DA`);
///    -1 = no phantom look. For a PlayerIns in a mod session it returns -1, so partners look like normal
///    characters; the chr type (targeting, friendly fire, fog walls, boss entry) is unchanged.
const PHANTOM_LOOK_OFFSET: usize = 0x1_403f_0c20 - 0x1_4000_0000;
const PHANTOM_LOOK_PROLOGUE: [u8; 12] = [0x40, 0x53, 0x57, 0x41, 0x56, 0x48, 0x83, 0xEC, 0x40, 0x8B, 0x81, 0x40];
const PLAYER_INS_VTABLE_OFFSET: usize = 0x1_42a8_1cb0 - 0x1_4000_0000;

static IMAGE_BASE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static STATE_OVERRIDES: AtomicU32 = AtomicU32::new(0);

/// Install a `Retn` hook at a byte-verified entry; logs the outcome.
fn install_retn(name: &str, site: usize, prologue: &[u8], body: fn(*mut Registers, usize) -> usize) {
    // SAFETY: a read of the mapped image's .text at a charted function entry.
    let seen: Vec<u8> = (0..prologue.len()).map(|i| unsafe { ((site + i) as *const u8).read_volatile() }).collect();
    if seen != prologue {
        log::warn!("solo_rules: {name} at {site:#x} reads {seen:02x?}, expected {prologue:02x?}; not hooked");
        return;
    }
    // SAFETY: a byte-verified function entry; the body forwards to the original.
    match unsafe { hook_closure_retn(site, body, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("solo_rules: {name} hooked at {site:#x}");
        }
        Err(e) => log::error!("solo_rules: hooking {name} failed: {e:?}"),
    }
}

fn gate_multiplay_state(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers; rcx = the EcTestMultiplayState object (forwarded by value).
    let r = unsafe { &*regs };
    let this = r.rcx as usize;
    // SAFETY: `ori` is the trampoline of a one-argument (rcx) function whose result lands in [rcx+0x18].
    let ori_fn: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    let ret = ori_fn(r.rcx, r.rdx, r.r8, r.r9);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // Host: the player-count states (2, 3, 4) read "solo" (brought the grace NPC back on the host).
        // Guest: only state 1 (Client) reads false. On the guest the NPC and the Tree Sentinel stayed
        // hidden with the solo answers and with vanilla answers, and appeared (the boss already in sync
        // with the host's) the moment it stopped being a client — when either side pressed the leave
        // key (2026-12-01). Host (state 0) is never answered true on the guest: host-only script
        // branches (rewards, flag writes, warps) must not run there.
        if this < 0x10000 {
            return;
        }
        let host = is_host();
        if !host && !is_client() {
            return;
        }
        // SAFETY: the live condition object the game just evaluated; +0x28 state byte, +0x18 flags byte.
        let state = unsafe { ((this + 0x28) as *const u8).read_volatile() };
        // Fifth run: as a Client the guest's events (711, 930, 936, 1704/1705, 1720, 1770, 1790, ...) ask
        // 2 and 3, read true and hide the NPC and the boss; they flip to false while leaving and the NPC
        // appears. So the guest answers 2/3 false too (4 stays vanilla on the guest).
        let solo = match (host, state) {
            (true, 2 | 3) => false,
            (false, 2 | 3) if live(Live::GuestPlayersSolo) => false,
            (true, 4) => true,
            (false, 1) => false,
            _ => return,
        };
        let flags = (this + 0x18) as *mut u8;
        unsafe { flags.write_volatile((flags.read_volatile() & 0xFE) | solo as u8) };
        let n = STATE_OVERRIDES.fetch_add(1, Ordering::Relaxed) + 1;
        // The world's scripts ask thousands of times a second: log the first few and then rarely.
        if n <= 10 || n.is_multiple_of(100_000) {
            log::info!("solo_rules: world condition 'multiplay state {state}' answered as solo ({}) — #{n}", solo);
        }
    }));
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if this >= 0x10000 {
            let state = peek::<u8>(this + 0x28);
            let verdict = peek::<u8>(this + 0x18) & 1;
            log_condition("multiplay state", r.r8 as usize, u64::from(state), u64::from(verdict), || {
                format!("state {state}")
            });
        }
    }));
    ret as usize
}

/// 7. **The co-op client count.** `0x1409FA050` counts the coop (white) phantoms in the party table
///    (`[GameMan+0xD90]+0x28`, chr types 1/17/19; the local player too when this game is a Client). Its
///    only caller is `CS::EcTestClientTypeCount`'s test (`0x14057A750`, EMEVD 1003[9]/[10]/[109], which
///    always asks type 0 = coop), run when an event starts: after the host's rest the rerun events saw
///    one coop client and hid the grace NPC and the Tree Sentinel. In a session it counts 0.
const COOP_COUNT_OFFSET: usize = 0x1_409f_a050 - 0x1_4000_0000;
const COOP_COUNT_PROLOGUE: [u8; 12] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x6C, 0x24, 0x18, 0x48, 0x89];
static COOP_COUNT_LIFTS: AtomicU32 = AtomicU32::new(0);

fn gate_coop_count(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only), forwarded by value.
    let r = unsafe { &*regs };
    // SAFETY: the trampoline of the count function (register arguments only, an integer in eax).
    let ori_fn: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    let count = ori_fn(r.rcx, r.rdx, r.r8, r.r9);
    if live(Live::CoopCountZero) && catch_unwind(in_session).unwrap_or(false) {
        let n = COOP_COUNT_LIFTS.fetch_add(1, Ordering::Relaxed) + 1;
        if n <= 10 || n.is_multiple_of(10_000) {
            log::info!("solo_rules: co-op client count {} read as 0 (session) — #{n}", count as u32);
        }
        return 0;
    }
    count as usize
}

/// 14. **"Is a co-op phantom here?"** `CS::EcTestChrType`'s test (`0x14057A420`, EMEVD 4[3]/4[17]): count =
///     `0x1405E2260(&[this+0x28] entity, [this+0x2C] i8 chr type)` (a ratio with `[this+0x38]`), compared by
///     `[this+0x30]` (0 ==, 1 !=, 2 >, 3 <, 4 >=, 5 <=) with the f32 `[this+0x34]`; verdict bit 0 of
///     `[this+0x18]`. In a session, for a co-op chr type (the game's own table `0x143B1EC00`, 20 bytes a
///     type, byte +9: types 1, 17, 19) the verdict is the one for a count of 0, so the world's scripts see
///     no co-op phantoms (the guest is not "a white phantom" to its own world either).
const CHR_TYPE_TEST_OFFSET: usize = 0x1_4057_a420 - 0x1_4000_0000;
const CHR_TYPE_TEST_PROLOGUE: [u8; 14] =
    [0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x0F, 0xBE, 0x51, 0x2C];
const CHR_TYPE_TABLE_OFFSET: usize = 0x1_43b1_ec00 - 0x1_4000_0000;
const CHR_TYPE_TABLE_TYPES: i8 = 24;
static CHR_TYPE_LIFTS: AtomicU32 = AtomicU32::new(0);

/// Whether `chr_type` is a co-op (white) phantom type in the game's own table.
fn coop_chr_type(chr_type: i8) -> bool {
    let base = IMAGE_BASE.load(Ordering::Relaxed);
    base != 0
        && (0..CHR_TYPE_TABLE_TYPES).contains(&chr_type)
        && peek::<u8>(base + CHR_TYPE_TABLE_OFFSET + chr_type as usize * 20 + 9) != 0
}

/// The test's comparison for a count of 0.
fn compare_zero(op: u32, target: f32) -> bool {
    match op {
        0 => 0.0 == target,
        1 => 0.0 != target,
        2 => 0.0 > target,
        3 => 0.0 < target,
        4 => 0.0 >= target,
        5 => 0.0 <= target,
        _ => false,
    }
}

fn gate_chr_type(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let this = r.rcx as usize;
        if this < 0x10000 {
            return;
        }
        let chr_type = peek::<i8>(this + 0x2c);
        let (entity, op, target) = (peek::<u32>(this + 0x28), peek::<u32>(this + 0x30), peek::<f32>(this + 0x34));
        let vanilla = peek::<u8>(this + 0x18) & 1;
        let mut verdict = vanilla;
        if coop_chr_type(chr_type) && live(Live::NoCoopPhantoms) && in_session() {
            verdict = compare_zero(op, target) as u8;
            let flags = (this + 0x18) as *mut u8;
            // SAFETY: the live condition object the game just evaluated (its flags byte).
            unsafe { flags.write_volatile((flags.read_volatile() & 0xFE) | verdict) };
            if verdict != vanilla {
                let n = CHR_TYPE_LIFTS.fetch_add(1, Ordering::Relaxed) + 1;
                if n <= 10 || n.is_multiple_of(10_000) {
                    log::info!("solo_rules: 'character type {chr_type}' condition read as no co-op phantoms — #{n}");
                }
            }
        }
        let ops = u64::from(chr_type as u8) | u64::from(op as u8) << 8 | u64::from(entity) << 16;
        log_condition("character type", r.r8 as usize, ops, u64::from(verdict), || {
            format!("entity {entity} type {chr_type} op {op} target {target} (vanilla {vanilla})")
        });
    }));
    ret as usize
}

/// 8. **Condition log** (diagnostic). Each world condition test gets the asking event in r8
///    (`CSEmkEventIns`, vtable `0x142A62D40`: `+0x30` event id, `+0x34` slot); every (condition, event,
///    operands) is logged when its verdict changes. Static map: docs/PORT-2.7.2.0.md item 21.
const EMK_EVENT_VTABLE_OFFSET: usize = 0x1_42a6_2d40 - 0x1_4000_0000;
const CLIENT_COUNT_TEST_OFFSET: usize = 0x1_4057_a750 - 0x1_4000_0000;
const CLIENT_COUNT_TEST_PROLOGUE: [u8; 12] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x0F, 0xB6];
const MY_WORLD_TEST_OFFSET: usize = 0x1_4057_f9b0 - 0x1_4000_0000;
const MY_WORLD_TEST_PROLOGUE: [u8; 12] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x10, 0x57, 0x48];
/// The immediate IsMyWorld (`0x14057F7B0(rcx = event, dl = operand)`, verdict in al; inlined, no test).
const MY_WORLD_NOW_OFFSET: usize = 0x1_4057_f7b0 - 0x1_4000_0000;
const MY_WORLD_NOW_PROLOGUE: [u8; 12] = [0x48, 0x8B, 0xC4, 0x57, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57];
const MAP_OWNER_TEST_OFFSET: usize = 0x1_4057_f5a0 - 0x1_4000_0000;
const MAP_OWNER_TEST_PROLOGUE: [u8; 12] = [0x40, 0x57, 0x48, 0x83, 0xEC, 0x30, 0x48, 0xC7, 0x44, 0x24, 0x20, 0xFE];
/// The grace talk queries: env 37 (`0x1401C9BC0`, usable) and env 38 (`0x1401C9AC0`, level); both read
/// the bonfire database's Local or Remote list by `GameMan+0xBCA` (a Remote-world guest reads Remote).
const GRACE_USABLE_OFFSET: usize = 0x1_401c_9bc0 - 0x1_4000_0000;
const GRACE_LEVEL_OFFSET: usize = 0x1_401c_9ac0 - 0x1_4000_0000;
const GRACE_QUERY_PROLOGUE: [u8; 9] = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0xD9];
const CONDITION_LOG_MAX: u32 = 8000;
static CONDITION_LOGS: AtomicU32 = AtomicU32::new(0);
static CONDITION_SEEN: std::sync::Mutex<Option<std::collections::HashMap<(&'static str, u64), u64>>> =
    std::sync::Mutex::new(None);

/// The asking event's (id, slot), if `event` is a `CSEmkEventIns`.
fn event_of(event: usize) -> Option<(u32, u16)> {
    let base = IMAGE_BASE.load(Ordering::Relaxed);
    if base == 0 || event < 0x10000 || peek::<usize>(event) != base + EMK_EVENT_VTABLE_OFFSET {
        return None;
    }
    Some((peek::<u32>(event + 0x30), peek::<u16>(event + 0x34)))
}

/// Log `(kind, event, operands)` -> `verdict` when it changes (at most [`CONDITION_LOG_MAX`] lines).
fn log_condition(kind: &'static str, event: usize, operands: u64, verdict: u64, what: impl FnOnce() -> String) {
    if CONDITION_LOGS.load(Ordering::Relaxed) >= CONDITION_LOG_MAX {
        return;
    }
    let ev = event_of(event);
    let (id, slot) = ev.unwrap_or((0, 0));
    let key = (kind, (u64::from(id) << 32) ^ (u64::from(slot) << 16) ^ operands);
    let Ok(mut seen) = CONDITION_SEEN.try_lock() else {
        return;
    };
    let map = seen.get_or_insert_with(Default::default);
    if map.insert(key, verdict) == Some(verdict) {
        return;
    }
    drop(seen);
    let n = CONDITION_LOGS.fetch_add(1, Ordering::Relaxed) + 1;
    let lobby = crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state);
    let asker = match ev {
        Some((id, slot)) => format!("event {id} slot {slot}"),
        None => format!("caller object {event:#x}"),
    };
    log::info!("solo_rules: condition #{n} [{lobby:?}] {kind} ({}) from {asker} -> {verdict}", what());
}

fn call_original(r: &Registers, ori: usize) -> u64 {
    // SAFETY: `ori` is ilhook's trampoline for a register-argument function; extra arguments are inert.
    let ori_fn: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    ori_fn(r.rcx, r.rdx, r.r8, r.r9)
}

fn log_client_count(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let this = r.rcx as usize;
        if this >= 0x10000 {
            let (ty, cmp, count) = (peek::<u8>(this + 0x28), peek::<u8>(this + 0x29), peek::<u8>(this + 0x2a));
            let ops = u64::from(ty) | u64::from(cmp) << 8 | u64::from(count) << 16;
            let verdict = u64::from(peek::<u8>(this + 0x18) & 1);
            log_condition("client type count", r.r8 as usize, ops, verdict, || {
                let op = ["==", "!=", ">", "<", ">=", "<="].get(cmp as usize).copied().unwrap_or("?");
                format!("type {ty} count {op} {count}")
            });
        }
    }));
    ret as usize
}

fn log_my_world(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let this = r.rcx as usize;
        if this >= 0x10000 {
            let operand = peek::<u8>(this + 0x28);
            let verdict = u64::from(peek::<u8>(this + 0x18) & 1);
            log_condition("is my world", r.r8 as usize, u64::from(operand), verdict, || format!("operand {operand}"));
        }
    }));
    ret as usize
}

fn log_my_world_now(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let operand = r.rdx as u8;
        log_condition("is my world (now)", r.rcx as usize, u64::from(operand), ret & 0xff, || format!("operand {operand}"));
    }));
    ret as usize
}

fn log_map_owner(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let this = r.rcx as usize;
        if this >= 0x10000 {
            let expected = peek::<u8>(this + 0x28);
            let block = peek::<u32>(r.r8 as usize + 0x7c);
            let verdict = u64::from(peek::<u8>(this + 0x18) & 1);
            log_condition("is my map owner", r.r8 as usize, u64::from(expected) | u64::from(block) << 8, verdict, || {
                format!("expected {expected} block {block:#x} SM+8={:#x}", session_word())
            });
        }
    }));
    ret as usize
}

/// `[CSSessionManager+8]` (the map-owner test's "in a session" word).
fn session_word() -> u64 {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| peek::<u64>(s as *const CSSessionManager as usize + 8))
        .unwrap_or(0)
}

/// The talk scripts' question dispatcher `0x140EA3B90(rcx = the script's env, rdx = result, r8 = the
/// question)`: the question's id is its vtable `+8` getter (0..0xEF, a byte index into a jump table);
/// the answer is `[rdx]` (i32) with its type at `[rdx+8]` (2 = integer). Logged per (script, question)
/// when the answer changes, in a session only. Fifth run: the guest's game never asked env 37 (grace
/// usable) while a Client, so an earlier question of the grace's script fails.
const TALK_ENV_OFFSET: usize = 0x1_40ea_3b90 - 0x1_4000_0000;
const TALK_ENV_PROLOGUE: [u8; 14] = [0x48, 0x8B, 0xC4, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57];

fn log_talk_env(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let (script, result, question) = (r.rcx as usize, r.rdx as usize, r.r8 as usize);
        if script < 0x10000 || result < 0x10000 || question < 0x10000 || !in_session() {
            return;
        }
        let vtable = peek::<usize>(question);
        if vtable < 0x10000 {
            return;
        }
        let getter = peek::<usize>(vtable + 8);
        if getter < 0x10000 {
            return;
        }
        // SAFETY: the question's own id getter, which the dispatcher has just called on it.
        let id = unsafe { std::mem::transmute::<usize, extern "win64" fn(usize) -> u32>(getter)(question) };
        let (value, kind) = (peek::<i32>(result), peek::<u32>(result + 8));
        log_condition("talk question", 0, (script as u64) << 8 ^ u64::from(id), u64::from(value as u32), || {
            format!("script {script:#x} env {id} answer {value} (type {kind})")
        });
    }));
    ret as usize
}

/// 16. **A guest's grace "usable" flag.** Sixth run: the guest's grace script asked env 37 (usable) and
///     read 0. `CSLuaEventConditionBonfire::check_condition` (`0x1405AB070`) ends by writing the
///     database item with `0x1401CA490(&this[+0x20] entity, usable, level = [this+0x30])`, usable =
///     none of `[this+0x3C]` (always 0 here), `[this+0x3D]` (the grace's asset did not resolve) and
///     `[this+0x3E]` (an enemy near, `0x1405AB640`: likely the host's characters the guest cannot see).
///     After it runs, for a guest (lobby Client) the flags are logged on change and the item is written
///     usable.
const GRACE_CHECK_OFFSET: usize = 0x1_405a_b070 - 0x1_4000_0000;
const GRACE_CHECK_PROLOGUE: [u8; 12] = [0x48, 0x89, 0x5C, 0x24, 0x10, 0x48, 0x89, 0x6C, 0x24, 0x18, 0x56, 0x57];
const GRACE_SET_USABLE_OFFSET: usize = 0x1_401c_a490 - 0x1_4000_0000;
const GRACE_SET_USABLE_PROLOGUE: [u8; 12] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x10, 0x57, 0x48];
static GRACE_LIFTS: AtomicU32 = AtomicU32::new(0);

fn gate_grace_check(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let this = r.rcx as usize;
        let base = IMAGE_BASE.load(Ordering::Relaxed);
        if this < 0x10000 || base == 0 || !is_client() {
            return;
        }
        if !live(Live::GuestGraceUsable) {
            return;
        }
        let (other, no_asset, enemy) = (peek::<u8>(this + 0x3c), peek::<u8>(this + 0x3d), peek::<u8>(this + 0x3e));
        let entity = peek::<u32>(this + 0x20);
        let flags = u64::from(other) | u64::from(no_asset) << 8 | u64::from(enemy) << 16;
        log_condition("grace flags", 0, u64::from(entity), flags, || {
            format!("grace entity {entity}: other {other} asset unresolved {no_asset} enemy near {enemy}")
        });
        if other | no_asset | enemy == 0 {
            return;
        }
        let set_usable = base + GRACE_SET_USABLE_OFFSET;
        if !code_reads(set_usable, &GRACE_SET_USABLE_PROLOGUE) {
            return;
        }
        let level = peek::<u8>(this + 0x30);
        // SAFETY: byte-checked entry; the same call (arguments: the condition's entity field, usable,
        // level) the original made a moment ago on this thread.
        unsafe {
            std::mem::transmute::<usize, extern "win64" fn(usize, u8, u8)>(set_usable)(this + 0x20, 1, level);
        }
        let n = GRACE_LIFTS.fetch_add(1, Ordering::Relaxed) + 1;
        if n <= 5 || n.is_multiple_of(10_000) {
            log::info!("solo_rules: grace {entity} made usable for the guest (asset {no_asset} enemy {enemy}) — #{n}");
        }
    }));
    ret as usize
}

fn log_grace(kind: &'static str, r: &Registers, ret: u64) {
    log_condition(kind, 0, r.rdx ^ (r.rcx << 32), ret & 0xffff_ffff, || {
        let gm = peek::<usize>(IMAGE_BASE.load(Ordering::Relaxed) + GAME_MAN_OFFSET);
        format!("rcx {:#x} rdx {:#x} r8 {:#x} world type(+0xBCA) {}", r.rcx, r.rdx, r.r8, peek::<u8>(gm + 0xbca))
    });
}

fn log_grace_usable(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    let _ = catch_unwind(AssertUnwindSafe(|| log_grace("grace usable", r, ret)));
    ret as usize
}

fn log_grace_level(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    let _ = catch_unwind(AssertUnwindSafe(|| log_grace("grace level", r, ret)));
    ret as usize
}

fn gate_phantom_look(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers; rcx = the ChrIns (its vtable pointer read once).
    let r = unsafe { &*regs };
    let chr = r.rcx as usize;
    let none = catch_unwind(AssertUnwindSafe(|| {
        let base = IMAGE_BASE.load(Ordering::Relaxed);
        if base == 0 || chr < 0x10000 {
            return false;
        }
        // SAFETY: the live ChrIns the game is updating; its first qword is the vtable.
        let vtable = unsafe { (chr as *const usize).read_volatile() };
        // Any session lobby state, not just Host/Client: during the leave (OnLeaveSession) the glow came
        // back for a second or two (join11 run 3).
        vtable == base + PLAYER_INS_VTABLE_OFFSET && any_session()
    }))
    .unwrap_or(false);
    if none {
        return (-1i32) as u32 as usize;
    }
    // SAFETY: the trampoline of a one-argument (rcx) function returning an i32 id in eax.
    let ori_fn: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    ori_fn(r.rcx, r.rdx, r.r8, r.r9) as usize
}

/// 6. **Per-session switches** ([`tick`], from the session-actions feature every frame, acting ~2x/s):
///    - the talk scripts' "is this player a client?" flag (env 19, `[talkEnv+0x21]`, set at `0x140EA8673`
///      when the main player's chr type is not host-like): the `je` at `0x140EA8671` becomes `jmp` while in
///      a session, so a white phantom can use a site of grace (it applies to every talk script: a guest
///      must not take quest dialogue yet — it would set quest flags in its own save);
///    - the rest's respawn wait (`CSEventWorldAreaTimeCtrl` at `[[0x143D6F788]+0xC0]`, step
///      `0x1406102B0`: waits until `+0xEC` clears or `+0xF4` passes `+0xF8` = 10 s; in multiplay the
///      respawn request never comes, so the host saw ~10 s of black): `+0xF8` is held at 1.5 s in a
///      session and put back to 10 s after;
///    - the joiner's multiplay role (PlayerGameData `+0xE5`): the reload resets it to 0 (Host), so it is
///      set back to 1 (WhiteSummon) while this game is a Client;
///    - Torrent: EquipParamGoods row 130 (Spectral Steed Whistle) gets `enable_multi` and `enable_white`
///      for the session (in memory only) and its original flags back after.
const TALK_CLIENT_FLAG_SITE: &[pelite::pattern::Atom] =
    pelite::pattern!("F7 44 24 30 F7 FF FF FF 74 04 C6 43 21 01");
const EVENT_MAN_OFFSET: usize = 0x1_43d6_f788 - 0x1_4000_0000;
const GAME_DATA_MAN_OFFSET: usize = 0x1_43d6_4fb8 - 0x1_4000_0000;
const GAME_MAN_OFFSET: usize = 0x1_43d7_09a8 - 0x1_4000_0000;
const REST_WAIT_IN_SESSION: f32 = 1.5;
const REST_WAIT_VANILLA: f32 = 10.0;
const STEED_WHISTLE: u32 = 130;

/// The talk-flag `je` byte (resolved at install), the frame counter, and what was changed.
static TALK_JE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static TICKS: AtomicU32 = AtomicU32::new(0);
static REST_WAIT_CHANGED: AtomicBool = AtomicBool::new(false);
/// Torrent's original (enable_multi, enable_white), packed as bits 0/1 plus bit 7 = saved.
static WHISTLE_SAVED: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Write one code byte (VirtualProtect around it).
fn write_code_byte(addr: usize, value: u8) -> bool {
    use windows::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, PAGE_PROTECTION_FLAGS, VirtualProtect};
    let mut old = PAGE_PROTECTION_FLAGS(0);
    // SAFETY: `addr` is a landmark-resolved byte in the game's .text; protection is restored after.
    unsafe {
        if VirtualProtect(addr as *const _, 1, PAGE_EXECUTE_READWRITE, &mut old).is_err() {
            return false;
        }
        (addr as *mut u8).write_volatile(value);
        let mut ignored = PAGE_PROTECTION_FLAGS(0);
        let _ = VirtualProtect(addr as *const _, 1, old, &mut ignored);
    }
    true
}

/// A null-guarded read of `T` at `addr`.
fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game singletons.
    unsafe { (addr as *const T).read_volatile() }
}

/// The per-session switches; call every frame on the game thread (acts every 30th).
pub fn tick() {
    if !ARMED.load(Ordering::Relaxed) || !TICKS.fetch_add(1, Ordering::Relaxed).is_multiple_of(30) {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let base = IMAGE_BASE.load(Ordering::Relaxed);
        let session = crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state);
        let in_session = matches!(session, Some(LobbyState::Host | LobbyState::Client));
        // Talk scripts: a white phantom is not "a client" while in a session.
        let je = TALK_JE.load(Ordering::Relaxed);
        if je != 0 {
            let want = if in_session { 0xEB } else { 0x74 };
            if peek::<u8>(je) != want && write_code_byte(je, want) {
                log::info!("solo_rules: talk scripts' client check {}", if in_session { "off (session)" } else { "back on" });
            }
        }
        // The rest's respawn wait.
        let ctrl = peek::<usize>(peek::<usize>(base + EVENT_MAN_OFFSET) + 0xc0);
        if ctrl >= 0x10000 {
            let wait = (ctrl + 0xf8) as *mut f32;
            // SAFETY: the live CSEventWorldAreaTimeCtrl's f32 timeout (read by its wait step 0x1406102B0).
            let current = unsafe { wait.read_volatile() };
            if in_session && current > REST_WAIT_IN_SESSION {
                unsafe { wait.write_volatile(REST_WAIT_IN_SESSION) };
                if !REST_WAIT_CHANGED.swap(true, Ordering::Relaxed) {
                    log::info!("solo_rules: rest respawn wait {current} s -> {REST_WAIT_IN_SESSION} s (session)");
                }
            } else if !in_session && REST_WAIT_CHANGED.swap(false, Ordering::Relaxed) {
                unsafe { wait.write_volatile(REST_WAIT_VANILLA) };
                log::info!("solo_rules: rest respawn wait back to {REST_WAIT_VANILLA} s");
            }
        }
        // The joiner's multiplay role.
        if session == Some(LobbyState::Client) {
            let pgd = peek::<usize>(peek::<usize>(base + GAME_DATA_MAN_OFFSET) + 8);
            if pgd >= 0x10000 && peek::<u8>(pgd + 0xe5) == 0 {
                // SAFETY: our own live PlayerGameData; +0xE5 is its one-byte multiplay role.
                unsafe { ((pgd + 0xe5) as *mut u8).write_volatile(1) };
                log::info!("solo_rules: multiplay role 0 -> 1 (WhiteSummon) after the reload reset it");
            }
        }
        // Torrent's whistle.
        whistle_for_session(in_session);
        // Live switches (the text file next to the logs).
        live_poll();
        // Block owners: the host repeats its owner table to each guest; both log the table's size.
        block_owners(base, session);
        // The host left alone in its session.
        host_alone_check(crate::sdk::with_instance::<CSSessionManager, _>(|s| {
            let v = crate::session::read(s);
            (v.lobby_state, v.players)
        }));
    }));
}

fn whistle_for_session(in_session: bool) {
    use eldenring::cs::{EquipParamGoods, SoloParamRepository};
    let saved = WHISTLE_SAVED.load(Ordering::Relaxed);
    if in_session == (saved & 0x80 != 0) {
        return;
    }
    let _ = crate::sdk::with_instance_mut::<SoloParamRepository, _>(|repo| {
        let Some(row) = repo.get_mut::<EquipParamGoods>(STEED_WHISTLE) else {
            return;
        };
        if in_session {
            let packed = 0x80 | (row.enable_multi() as u8) | ((row.enable_white() as u8) << 1);
            WHISTLE_SAVED.store(packed, Ordering::Relaxed);
            row.set_enable_multi(true);
            row.set_enable_white(true);
            log::info!("solo_rules: Torrent's whistle usable in the session (was multi={} white={})", packed & 1, (packed >> 1) & 1);
        } else {
            row.set_enable_multi(saved & 1 != 0);
            row.set_enable_white(saved & 2 != 0);
            WHISTLE_SAVED.store(0, Ordering::Relaxed);
            log::info!("solo_rules: Torrent's whistle flags restored");
        }
    });
}

/// Whether this game hosts a co-op session (lobby Host).
fn is_host() -> bool {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state == LobbyState::Host)
        .unwrap_or(false)
}

/// Whether this game is a co-op session's guest (lobby Client).
fn is_client() -> bool {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state == LobbyState::Client)
        .unwrap_or(false)
}

/// Whether this game is in a co-op session (lobby Host or Client).
fn in_session() -> bool {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        matches!(crate::session::read(s).lobby_state, LobbyState::Host | LobbyState::Client)
    })
    .unwrap_or(false)
}

/// 17. **The host's world characters on a guest.** Sixth run: the guest never showed the host's NPC and
///     boss (the host's boss hit the guest), until its session ended. Static map (2.7.2.0): in a session
///     `0x1403F8800` holds a map character at "loaded but inactive" until the NetChrSetSync readiness
///     handshake marks it ready: each game sends its wanted characters (packet 0x16) to the character's
///     block **owner** (`0x140509150` -> `0x140CB08F0`, the block-owner map at `MOM = [CSSessionManager+0x30]`:
///     map head `+0x8`, size `+0x10`; own-block set `+0x20`/`+0x28`), which replies 0x17. With no owner
///     known, nothing is sent and the characters stay inactive. A guest learns owners only from packet
///     0x36, which the host sends once in `AddMember` (`0x140C96A20(MOM, &steam_id)`) and the guest reads
///     only in lobby 6 — likely dropped (or cleared by the guest's reload). So the host calls
///     `0x140C96A20` again for each guest ~25 s and ~45 s after it appears (after its reload, in game).
///     Both games log the owner map's size on change.
const SEND_OWNERS_OFFSET: usize = 0x1_40c9_6a20 - 0x1_4000_0000;
const SEND_OWNERS_PROLOGUE: [u8; 12] = [0x40, 0x55, 0x56, 0x57, 0x48, 0x83, 0xEC, 0x50, 0x48, 0xC7, 0x44, 0x24];
/// Ticks (~2 a second) after a guest appears at which the host repeats its owner table.
const SEND_OWNERS_AT: [u32; 2] = [50, 90];
static GUESTS_SEEN: std::sync::Mutex<Vec<(u64, u32)>> = std::sync::Mutex::new(Vec::new());
static OWNERS_LOGGED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(u64::MAX);

fn block_owners(base: usize, lobby: Option<LobbyState>) {
    let Some((manager, guests)) = crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        let guests: Vec<u64> = s.players.iter().filter(|p| !p.is_local_player).map(|p| p.base.steam_id).collect();
        (s as *const CSSessionManager as usize, guests)
    }) else {
        return;
    };
    let mom = peek::<usize>(manager + 0x30);
    if mom < 0x10000 {
        return;
    }
    let (owners, own) = (peek::<u32>(mom + 0x10), peek::<u32>(mom + 0x28));
    let packed = u64::from(owners) << 32 | u64::from(own);
    if OWNERS_LOGGED.swap(packed, Ordering::Relaxed) != packed {
        log::info!("solo_rules: block owners known {owners}, own blocks {own} (lobby {lobby:?})");
    }
    let Ok(mut seen) = GUESTS_SEEN.lock() else {
        return;
    };
    if lobby != Some(LobbyState::Host) {
        seen.clear();
        return;
    }
    // Ninth run: claiming with the Steam id while the game's own id read 0 (offline) made the host lose
    // its NPC, boss and grace; tenth run (no claim): the guest loaded none of them. With the own-id hook
    // (21) the game's own id is the Steam id in a session, so the claim is consistent.
    let claimed = live(Live::ClaimBlocks) && claim_own_blocks(base, mom, own, owners);
    seen.retain(|(id, _)| guests.contains(id));
    for id in guests {
        let ticks = match seen.iter_mut().find(|(g, _)| *g == id) {
            Some((_, t)) => {
                *t += 1;
                *t
            }
            None => {
                seen.push((id, 0));
                0
            }
        };
        if !live(Live::ResendOwners) || (!SEND_OWNERS_AT.contains(&ticks) && !(claimed && ticks >= SEND_OWNERS_AT[0])) {
            continue;
        }
        let send = base + SEND_OWNERS_OFFSET;
        if !code_reads(send, &SEND_OWNERS_PROLOGUE) {
            log::warn!("solo_rules: the owner-table send moved; not sent");
            continue;
        }
        let steam_id = id;
        // SAFETY: byte-checked entry; the call AddMember makes (rcx = the session's block-owner manager,
        // rdx = the member's SteamID64), on the game thread.
        unsafe {
            std::mem::transmute::<usize, extern "win64" fn(usize, *const u64)>(send)(mom, &steam_id);
        }
        log::info!("solo_rules: sent the block-owner table to a guest again ({owners} owners, tick {ticks})");
    }
}

/// 18. **The host's authority over its own blocks.** Seventh run: the guest's copies of the host's map
///     characters stayed at status 0 / target 0, and the host's "own blocks" set (`MOM+0x18`, size
///     `+0x28`) was 0 all session. Static map: in a session the target decision `0x140400CF0` no longer
///     recomputes a character's near/weather bits (`ChrIns+0x1CC`) locally (the gate `0x140CB0FC0`); only
///     the game with authority (`0x140509950` -> the block in its own set) refreshes them and sends them
///     (packet 0x03), so with no own blocks nobody does and new copies stay unloaded. A block enters the
///     own set at load only if the game is already Host (it loaded its world before hosting).
///     `0x140C96BB0(MOM, &block, &owner)` sets a block's owner and, when the owner is this game's own id
///     (`0x140256000([0x143D814A8], &out)`, a session member), adds it to the own set. The host calls it
///     with its own id for every block in its owner map that is not in its own set; then it resends the
///     owner table to its guests.
const SET_OWNER_OFFSET: usize = 0x1_40c9_6bb0 - 0x1_4000_0000;
const SET_OWNER_PROLOGUE: [u8; 12] = [0x40, 0x57, 0x48, 0x83, 0xEC, 0x40, 0x48, 0xC7, 0x44, 0x24, 0x20, 0xFE];
const LOCAL_ID_OFFSET: usize = 0x1_4025_6000 - 0x1_4000_0000;
const LOCAL_ID_PROLOGUE: [u8; 10] = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x83, 0xC1, 0x78];
const LOCAL_ID_HOLDER_OFFSET: usize = 0x1_43d8_14a8 - 0x1_4000_0000;
static CLAIM_LOGS: AtomicU32 = AtomicU32::new(0);

/// The owner map's (block, owner) pairs: an MSVC `std::map` (head node at `map+0x8`; node `+0x0` left,
/// `+0x8` parent, `+0x10` right, `+0x19` is-nil; key `+0x20` u32, value `+0x28` u64). Bounded walk.
fn owner_pairs(map_head_ptr: usize) -> Vec<(u32, u64)> {
    let head = peek::<usize>(map_head_ptr);
    let mut out = Vec::new();
    if head < 0x10000 {
        return out;
    }
    let mut stack = vec![peek::<usize>(head + 0x8)];
    while let Some(node) = stack.pop() {
        if node < 0x10000 || node == head || peek::<u8>(node + 0x19) != 0 || out.len() >= 256 {
            continue;
        }
        out.push((peek::<u32>(node + 0x20), peek::<u64>(node + 0x28)));
        stack.push(peek::<usize>(node));
        stack.push(peek::<usize>(node + 0x10));
    }
    out
}

/// 21. **This game's own session id.** `0x140256000(holder = [0x143D814A8], &out)` (14 callers: the block
///     owner checks, the base-data sender check, ...) gives this game's network id, 0 on the rig's
///     offline games, while the session's members (and the block owners the guest routes to) are keyed
///     by SteamID64. In a session, a 0 answer becomes this game's SteamID64.
static LOCAL_ID_LIFTS: AtomicU32 = AtomicU32::new(0);

fn gate_local_id(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let out = r.rdx as usize;
        if out < 0x10000 || peek::<u64>(out) != 0 || !live(Live::OwnIdSteam) || !any_session() {
            return;
        }
        let Some(id) = crate::steam::self_steam_id() else {
            return;
        };
        // SAFETY: the getter's 8-byte out slot, which it just wrote (0).
        unsafe { (out as *mut u64).write_volatile(id) };
        let n = LOCAL_ID_LIFTS.fetch_add(1, Ordering::Relaxed) + 1;
        if n <= 3 || n.is_multiple_of(100_000) {
            log::info!("solo_rules: this game's session id read 0 (offline); answered with its Steam id — #{n}");
        }
    }));
    ret as usize
}

/// This game's own session id (the id the owner map uses), or 0.
fn local_session_id(base: usize) -> u64 {
    let getter = base + LOCAL_ID_OFFSET;
    let holder = peek::<usize>(base + LOCAL_ID_HOLDER_OFFSET);
    if holder < 0x10000 || !code_reads(getter, &LOCAL_ID_PROLOGUE) {
        return 0;
    }
    let mut out = 0u64;
    // SAFETY: byte-checked getter (`rcx` = the holder, `rdx` = an 8-byte out slot, returns rdx).
    unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, *mut u64) -> *mut u64>(getter)(holder, &mut out) };
    out
}

/// Host: put every block of the owner map into the own set with this game's id. Returns whether it
/// claimed any.
fn claim_own_blocks(base: usize, mom: usize, own: u32, owners: u32) -> bool {
    if owners == 0 || own >= owners {
        return false;
    }
    // Eighth run: this returned early with no log (the game's own id read 0, or the entry moved).
    let game_id = local_session_id(base);
    let local = if game_id != 0 { game_id } else { crate::steam::self_steam_id().unwrap_or(0) };
    let set_owner = base + SET_OWNER_OFFSET;
    let entry_ok = code_reads(set_owner, &SET_OWNER_PROLOGUE);
    if local == 0 || !entry_ok {
        if CLAIM_LOGS.fetch_add(1, Ordering::Relaxed) < 3 {
            log::warn!(
                "solo_rules: host cannot claim its blocks (game id {}, Steam id {}, set-owner entry {})",
                game_id != 0,
                crate::steam::self_steam_id().is_some(),
                if entry_ok { "ok" } else { "moved" },
            );
        }
        return false;
    }
    if game_id == 0 && CLAIM_LOGS.fetch_add(1, Ordering::Relaxed) < 3 {
        log::warn!("solo_rules: the game's own session id read 0; claiming with the Steam id");
    }
    let pairs = owner_pairs(mom + 0x8);
    let own_blocks: Vec<u32> = owner_pairs(mom + 0x20).into_iter().map(|(b, _)| b).collect();
    let mine = pairs.iter().filter(|(_, o)| *o == local).count();
    let zero = pairs.iter().filter(|(_, o)| *o == 0).count();
    let mut claimed = 0;
    for (block, _) in pairs.iter().filter(|(b, _)| !own_blocks.contains(b)) {
        let block = *block;
        // SAFETY: byte-checked entry; (rcx = the block-owner manager, rdx = &block u32, r8 = &owner id),
        // on the game thread, as the block loader calls it.
        unsafe {
            std::mem::transmute::<usize, extern "win64" fn(usize, *const u32, *const u64)>(set_owner)(mom, &block, &local)
        };
        claimed += 1;
    }
    let own_after = peek::<u32>(mom + 0x28);
    if CLAIM_LOGS.fetch_add(1, Ordering::Relaxed) < 40 {
        log::info!(
            "solo_rules: host claimed {claimed} block(s) (owner map {} entries: {mine} already this game's, {zero} \
             with owner 0, {} another's); own blocks {own} -> {own_after}",
            pairs.len(),
            pairs.len() - mine - zero,
        );
    }
    claimed > 0 && own_after > own
}

/// Whether this game is in any session lobby state (joining, in, or leaving one).
fn any_session() -> bool {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state != LobbyState::None)
        .unwrap_or(false)
}

/// Ticks (of [`tick`]'s ~2/s) the host has hosted alone after a guest was in its session.
static ALONE_TICKS: AtomicU32 = AtomicU32::new(0);
static HAD_GUEST: AtomicBool = AtomicBool::new(false);
/// ~3 s alone (at ~2 ticks a second) ends the host's session.
const ALONE_TICKS_TO_LEAVE: u32 = 6;

/// 9. **The host after its last guest left.** The go-home skip (3) keeps the host in its world, but its
///    session stayed open with nobody in it ("stuck in multiplayer": no grace, no Quit). Once a guest has
///    been in the session and the host has been alone ~3 s, the host leaves the session the same way the
///    leave key does (the session ends; a new one is a new join).
fn host_alone_check(view: Option<(LobbyState, usize)>) {
    let Some((LobbyState::Host, players)) = view else {
        ALONE_TICKS.store(0, Ordering::Relaxed);
        if view.is_some_and(|(l, _)| l == LobbyState::None) {
            HAD_GUEST.store(false, Ordering::Relaxed);
        }
        return;
    };
    if players >= 2 {
        HAD_GUEST.store(true, Ordering::Relaxed);
        ALONE_TICKS.store(0, Ordering::Relaxed);
        return;
    }
    if !HAD_GUEST.load(Ordering::Relaxed) {
        return;
    }
    if ALONE_TICKS.fetch_add(1, Ordering::Relaxed) + 1 == ALONE_TICKS_TO_LEAVE {
        log::info!("solo_rules: the host has been alone since its guest left — ending the session");
        HAD_GUEST.store(false, Ordering::Relaxed);
        crate::features::session_actions::leave_session_now();
    }
}

/// Whether the local player is alive (`None` = no active player).
fn player_alive() -> Option<bool> {
    crate::sdk::with_active_main_player(|p| {
        let data = &p.superclass().modules.data;
        data.max_hp > 0 && data.hp > 0
    })
}

/// 12. **A guest's death keeps the session.** A white phantom's death runs `0x1405A9330` (the phantom
///     go-home: respawn target `0x595BF0`, then this wrapper -> `0x1405F8E70`), and `0x1405F8E70` leaves
///     the session unless the protocol is 7 (WaitReentryToMap). The game's own "reload but stay in the
///     host's world" (`0x1405F3950`, lobby 6 and a Remote world) does `0x140CB2A60(G, 0)` (protocol 7,
///     stay 0) and `0x140CA0FD0(_, 1)` (packet 0x65 to everyone: this member is warping) before
///     `0x1405F8E70`; the same two calls run here for a dead guest, so it reloads at its respawn point in
///     the host's world and the protocol goes back to 6 after the load (static analysis of 2.7.2.0).
const SET_REENTRY_OFFSET: usize = 0x1_40cb_2a60 - 0x1_4000_0000;
const SET_REENTRY_PROLOGUE: [u8; 11] = [0x40, 0x53, 0x55, 0x56, 0x57, 0x41, 0x56, 0x48, 0x83, 0xEC, 0x30];
const SEND_WARPING_OFFSET: usize = 0x1_40ca_0fd0 - 0x1_4000_0000;
const SEND_WARPING_PROLOGUE: [u8; 8] = [0x88, 0x54, 0x24, 0x10, 0x48, 0x83, 0xEC, 0x28];
static DEATH_STAYS: AtomicU32 = AtomicU32::new(0);

/// Whether `len` bytes at `site` read `expected` (a function entry check before calling it).
fn code_reads(site: usize, expected: &[u8]) -> bool {
    // SAFETY: reads of the mapped image's .text at charted function entries.
    (0..expected.len()).all(|i| unsafe { ((site + i) as *const u8).read_volatile() } == expected[i])
}

/// For a dead guest in an Ingame session: switch to the stay-in-session reload (see 12). Returns
/// whether it did.
fn dead_guest_stays() -> bool {
    let base = IMAGE_BASE.load(Ordering::Relaxed);
    let Some(manager) = crate::sdk::with_instance::<CSSessionManager, _>(|s| s as *const CSSessionManager as usize)
    else {
        return false;
    };
    // Lobby Client (6) and protocol Ingame (6), the local player dead.
    if base == 0 || peek::<u32>(manager + 0xc) != 6 || peek::<u32>(manager + 0x10) != 6 || player_alive() != Some(false)
    {
        return false;
    }
    let (set_reentry, send_warping) = (base + SET_REENTRY_OFFSET, base + SEND_WARPING_OFFSET);
    if !code_reads(set_reentry, &SET_REENTRY_PROLOGUE) || !code_reads(send_warping, &SEND_WARPING_PROLOGUE) {
        log::warn!("solo_rules: the stay-in-session reload's functions moved; the guest's death goes home");
        return false;
    }
    type SetReentry = unsafe extern "win64" fn(usize, u8);
    type SendWarping = unsafe extern "win64" fn(*mut u8, u8);
    // SAFETY: byte-checked entries; the same calls (and arguments) the game's own 0x1405F3950 makes on
    // the game thread (this hook runs there, inside the death flow), with a scratch buffer for rcx.
    unsafe {
        std::mem::transmute::<usize, SetReentry>(set_reentry)(manager, 0);
        let mut scratch = [0u8; 16];
        std::mem::transmute::<usize, SendWarping>(send_warping)(scratch.as_mut_ptr(), 1);
    }
    let n = DEATH_STAYS.fetch_add(1, Ordering::Relaxed) + 1;
    log::info!(
        "solo_rules: the guest died — reloading at its respawn point in the host's world (protocol now {}) #{n}",
        peek::<u32>(manager + 0x10)
    );
    true
}

fn gate_go_home(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only); rcx is forwarded by value.
    let r = unsafe { &*regs };
    if ARMED.load(Ordering::Relaxed) {
        let _ = catch_unwind(dead_guest_stays);
    }
    let skip = catch_unwind(AssertUnwindSafe(|| {
        if !ARMED.load(Ordering::Relaxed) || !in_session() || player_alive() != Some(true) {
            return false;
        }
        let caller = if r.rsp != 0 { unsafe { (r.rsp as *const usize).read_volatile() } } else { 0 };
        let n = SKIPPED.fetch_add(1, Ordering::Relaxed) + 1;
        if n <= 20 {
            let base = unsafe { GetModuleHandleA(PCSTR::null()) }.map(|h| h.0 as usize).unwrap_or(0);
            log::info!(
                "solo_rules: skipped a go-home (#{n}, caller rva {:#x}) — alive and in a co-op session",
                caller.wrapping_sub(base)
            );
        }
        true
    }))
    .unwrap_or(false);
    if skip {
        // The wrapper returns `setne al` of the routine's result: report success.
        return 1;
    }
    // SAFETY: `ori` is ilhook's trampoline for the wrapper, which takes one argument (rcx) and returns a
    // bool in al; the extra register arguments are inert under win64.
    let ori_fn: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    ori_fn(r.rcx, r.rdx, r.r8, r.r9) as usize
}

/// 22. **Live switches** (fork, 2026-12-01; owner: "reopening games takes a while"). The riskier session
///     changes can be switched while the game runs: `unseamless-coop/live-switches.txt` next to the logs
///     folder holds `name = on|off` lines (written with the current values when missing) and is read
///     about every 2 s; byte patches are applied or put back, hooks check their switch each call.
#[derive(Clone, Copy)]
enum Live {
    NearBits,
    HostSync,
    ClaimBlocks,
    OwnIdSteam,
    GuestGraceUsable,
    GuestPlayersSolo,
    NoCoopPhantoms,
    CoopCountZero,
    ResendOwners,
}

const LIVE_NAMES: [(&str, &str); 9] = [
    ("near_bits", "each game works out 'near a player' itself in a session (patch 0x140400DC9)"),
    ("host_sync", "a guest skips the host-sync wait for host-synced characters (patch 0x1403F37AD)"),
    ("claim_blocks", "the host claims its owner map's blocks as its own (0x140C96BB0)"),
    ("own_id_steam", "the game's own session id reads the Steam id in a session (0x140256000)"),
    ("guest_grace_usable", "a guest's graces are written usable (after 0x1405AB070)"),
    ("guest_players_solo", "a guest's world reads 'no other players' (MultiplayState 2/3)"),
    ("no_coop_phantoms", "world scripts see no co-op phantoms (ChrType test)"),
    ("coop_count_zero", "the co-op client count reads 0 (0x1409FA050)"),
    ("resend_owners", "the host resends its owner table to guests (0x140C96A20)"),
];

static LIVE_ON: [AtomicBool; 9] = [const { AtomicBool::new(true) }; 9];
static LIVE_TICKS: AtomicU32 = AtomicU32::new(0);
static LIVE_TEXT: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
/// Byte patches under a switch: (switch, site, on bytes, off bytes).
type LivePatch = (usize, usize, Vec<u8>, Vec<u8>);
static LIVE_PATCHES: std::sync::Mutex<Vec<LivePatch>> = std::sync::Mutex::new(Vec::new());

fn live(which: Live) -> bool {
    LIVE_ON[which as usize].load(Ordering::Relaxed)
}

/// Resolve a landmark patch and apply it now (switches start on); kept for [`live_poll`] to toggle.
fn live_patch(which: Live, name: &str, landmark: &[pelite::pattern::Atom], offset: isize, expect: u8, bytes: &[u8]) {
    let Some(site) = crate::patch::resolve_landmark(name, landmark, offset, expect) else {
        return;
    };
    // SAFETY: a landmark-checked .text site of `bytes.len()` bytes.
    match unsafe { crate::patch::apply(site, bytes) } {
        Ok(orig) => {
            log::info!("patched 'solo_rules: {name}' (live switch {}): {orig:02X?} -> {bytes:02X?}", LIVE_NAMES[which as usize].0);
            if let Ok(mut list) = LIVE_PATCHES.lock() {
                list.push((which as usize, site as usize, bytes.to_vec(), orig));
            }
        }
        Err(e) => log::warn!("solo_rules: patch '{name}' failed: {e:?}"),
    }
}

fn live_file() -> Option<std::path::PathBuf> {
    Some(crate::logger::active_log_dir()?.parent()?.join("live-switches.txt"))
}

/// Read the switch file (every ~4th tick) and apply changes; writes it when missing.
fn live_poll() {
    if !LIVE_TICKS.fetch_add(1, Ordering::Relaxed).is_multiple_of(4) {
        return;
    }
    let Some(path) = live_file() else {
        return;
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        let mut out = String::from("# unseamless-coop live switches: name = on|off (read every ~2 s while the game runs)\n");
        for (i, (name, what)) in LIVE_NAMES.iter().enumerate() {
            let on = if LIVE_ON[i].load(Ordering::Relaxed) { "on" } else { "off" };
            out.push_str(&format!("{name} = {on}    # {what}\n"));
        }
        let _ = std::fs::write(&path, out);
        return;
    };
    let Ok(mut last) = LIVE_TEXT.lock() else {
        return;
    };
    if *last == text {
        return;
    }
    *last = text.clone();
    drop(last);
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        let (name, value) = (name.trim(), value.trim());
        let Some(i) = LIVE_NAMES.iter().position(|(n, _)| *n == name) else {
            continue;
        };
        let on = match value {
            "on" | "true" | "1" => true,
            "off" | "false" | "0" => false,
            _ => continue,
        };
        if LIVE_ON[i].swap(on, Ordering::Relaxed) == on {
            continue;
        }
        log::info!("solo_rules: live switch {name} -> {}", if on { "on" } else { "off" });
        if let Ok(list) = LIVE_PATCHES.lock() {
            for (_, site, on_bytes, off_bytes) in list.iter().filter(|(w, ..)| *w == i) {
                let bytes = if on { on_bytes } else { off_bytes };
                // SAFETY: the same resolved .text site, restoring or re-applying its own bytes.
                if let Err(e) = unsafe { crate::patch::apply(*site as *mut u8, bytes) } {
                    log::warn!("solo_rules: live switch {name}: patch write failed: {e:?}");
                }
            }
        }
    }
}
