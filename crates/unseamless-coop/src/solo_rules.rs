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
///    5/6 party / ceremony. NPCs, merchants and some bosses are hidden by events asking 2/3/4. In a mod
///    session, after the original runs, 2 and 3 read false and 4 reads true; Host/Client and 5/6 stay true.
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
        if this < 0x10000 || !in_session() {
            return;
        }
        // SAFETY: the live condition object the game just evaluated; +0x28 state byte, +0x18 flags byte.
        let state = unsafe { ((this + 0x28) as *const u8).read_volatile() };
        let solo = match state {
            2 | 3 => false,
            4 => true,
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
        vtable == base + PLAYER_INS_VTABLE_OFFSET && in_session()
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

/// Whether this game is in a co-op session (lobby Host or Client).
fn in_session() -> bool {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        matches!(crate::session::read(s).lobby_state, LobbyState::Host | LobbyState::Client)
    })
    .unwrap_or(false)
}

/// Whether the local player is alive (`None` = no active player).
fn player_alive() -> Option<bool> {
    crate::sdk::with_active_main_player(|p| {
        let data = &p.superclass().modules.data;
        data.max_hp > 0 && data.hp > 0
    })
}

fn gate_go_home(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only); rcx is forwarded by value.
    let r = unsafe { &*regs };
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
